//! `namespace JSDocParser`: the doc comments, parsed with the tags and types they hold.

use super::lists::JS_DOC_COMMENT_CONTEXT;
use super::Parser;
use crate::ast::{bits, flags, NodeId};
use crate::chars;
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{token_is_identifier_or_keyword, token_to_string};
use crate::schema::F;

/// `JSDocState`
const BEGINNING_OF_LINE: u8 = 0;
const SAW_ASTERISK: u8 = 1;
const SAVING_COMMENTS: u8 = 2;
const SAVING_BACKTICKS: u8 = 3;

/// `PropertyLikeParse`
const PROPERTY: u8 = 1;
const PARAMETER: u8 = 2;
const CALLBACK_PARAMETER: u8 = 4;

/// A tag's comment: plain text, or a node array of text and links.
enum Comment {
    Text(Vec<u16>),
    Parts(u32),
}

/// The comment text being collected, with the margin its lines are cut at.
struct Collector {
    pieces: Vec<Vec<u16>>,
    margin: Option<usize>,
    indent: usize,
}

impl Collector {
    fn new(indent: usize) -> Self {
        Collector { pieces: Vec::new(), margin: None, indent }
    }

    fn push(&mut self, text: Vec<u16>) {
        if self.margin.is_none_or(|margin| margin == 0) {
            self.margin = Some(self.indent);
        }
        self.indent += text.len();
        self.pieces.push(text);
    }

    /// Whitespace after a line's `*`: only what lies past the margin is kept.
    fn whitespace(&mut self, text: &[u16]) -> bool {
        let mut kept = false;
        if let Some(margin) = self.margin {
            if self.indent + text.len() > margin {
                // As `String.prototype.slice`, where a negative start counts from the end.
                let start = margin as isize - self.indent as isize;
                let start = if start < 0 { (text.len() as isize + start).max(0) } else { start } as usize;
                self.pieces.push(text[start.min(text.len())..].to_vec());
                kept = true;
            }
        }
        self.indent += text.len();
        kept
    }

    fn remove_leading_newlines(&mut self) {
        let is_newline = |piece: &Vec<u16>| piece.len() == 1 && (piece[0] == 10 || piece[0] == 13);
        let count = self.pieces.iter().take_while(|piece| is_newline(piece)).count();
        self.pieces.drain(..count);
    }

    fn remove_trailing_whitespace(&mut self) {
        while let Some(last) = self.pieces.last_mut() {
            let length = chars::trim_end(last).len();
            if length == 0 {
                self.pieces.pop();
            } else {
                last.truncate(length);
                break;
            }
        }
    }

    fn trimmed(&self) -> Vec<u16> {
        let joined = self.pieces.concat();
        chars::trim_end(&joined).to_vec()
    }
}

impl Parser<'_> {
    pub(super) fn parse_js_doc_comment(&mut self, start: usize, length: usize) -> NodeId {
        let save_token = self.token;
        let diagnostics_length = self.tree.parse_diagnostics.len();
        let save_parse_error = self.parse_error_before_next_finished_node;
        let comment = self.inside(flags::JSDOC, |p| p.parse_js_doc_comment_worker(start, length));
        if self.context_flags & flags::JAVASCRIPT_FILE != 0 {
            let added = self.tree.parse_diagnostics[diagnostics_length..].to_vec();
            self.tree.js_doc_diagnostics.extend(added);
        }
        self.token = save_token;
        self.tree.parse_diagnostics.truncate(diagnostics_length);
        self.parse_error_before_next_finished_node = save_parse_error;
        comment
    }

    fn token_text(&self) -> Vec<u16> {
        self.scan.token_text().to_vec()
    }

    fn set_comment(&mut self, node: NodeId, comment: Option<Comment>) {
        match comment {
            Some(Comment::Text(text)) => self.set_text(node, &text),
            Some(Comment::Parts(list)) => self.tree.set(node, F::Comment, list),
            None => {}
        }
    }

    fn js_doc_text(&mut self, text: &[u16], pos: usize, end: Option<usize>) -> NodeId {
        let node = self.tree.alloc(k::JS_DOC_TEXT);
        self.set_text(node, text);
        let end = end.unwrap_or_else(|| self.node_pos());
        self.finish_end(node, pos, end)
    }

    fn parse_js_doc_comment_worker(&mut self, start: usize, length: usize) -> NodeId {
        let end = start + length;
        let content = self.text;
        if !(chars::at(content, start + 1) == chars::u(b'*')
            && chars::at(content, start + 2) == chars::u(b'*')
            && chars::at(content, start + 3) != chars::u(b'/'))
        {
            return 0;
        }
        let saved_tags = std::mem::take(&mut self.doc_tags);
        let saved_context = self.parsing_context;
        self.parsing_context |= 1 << JS_DOC_COMMENT_CONTEXT;
        let range = self.scan.enter_range(start + 3, length.saturating_sub(5));
        let result = self.do_js_doc_scan(start, end);
        self.scan.leave_range(range);
        self.parsing_context = saved_context;
        self.doc_tags = saved_tags;
        result
    }

    fn do_js_doc_scan(&mut self, start: usize, end: usize) -> NodeId {
        let line_start = self.text[..=start].iter().rposition(|&c| c == 10).map_or(0, |i| i + 1);
        let mut state = SAW_ASTERISK;
        let mut comments = Collector::new(start - line_start + 4);
        let mut comments_pos: Option<usize> = None;
        let mut parts = Vec::new();
        let mut link_end: Option<usize> = None;

        self.next_token_js_doc();
        while self.parse_optional_jsdoc(k::WHITESPACE_TRIVIA) {}
        if self.parse_optional_jsdoc(k::NEW_LINE_TRIVIA) {
            state = BEGINNING_OF_LINE;
            comments.indent = 0;
        }
        loop {
            match self.token {
                k::AT_TOKEN => {
                    comments.remove_trailing_whitespace();
                    if comments_pos.is_none() {
                        comments_pos = Some(self.node_pos());
                    }
                    let tag = self.parse_tag(comments.indent);
                    if tag != 0 {
                        self.doc_tags.push(tag);
                    }
                    state = BEGINNING_OF_LINE;
                    comments.margin = None;
                }
                k::NEW_LINE_TRIVIA => {
                    comments.pieces.push(self.token_text());
                    state = BEGINNING_OF_LINE;
                    comments.indent = 0;
                }
                k::ASTERISK_TOKEN => {
                    let asterisk = self.token_text();
                    if state == SAW_ASTERISK {
                        state = SAVING_COMMENTS;
                        comments.push(asterisk);
                    } else {
                        state = SAW_ASTERISK;
                        comments.indent += asterisk.len();
                    }
                }
                k::WHITESPACE_TRIVIA => {
                    let whitespace = self.token_text();
                    comments.whitespace(&whitespace);
                }
                k::END_OF_FILE_TOKEN => break,
                k::JS_DOC_COMMENT_TEXT_TOKEN => {
                    state = SAVING_COMMENTS;
                    let value = self.scan.token_value.clone();
                    comments.push(value);
                }
                k::OPEN_BRACE_TOKEN => {
                    state = SAVING_COMMENTS;
                    let comment_end = self.scan.full_start_pos;
                    let link_start = self.scan.pos - 1;
                    let link = self.parse_js_doc_link(link_start);
                    if link != 0 {
                        if link_end.is_none() {
                            comments.remove_leading_newlines();
                        }
                        let text = comments.pieces.concat();
                        let text = self.js_doc_text(&text, link_end.unwrap_or(start), Some(comment_end));
                        parts.push(text);
                        parts.push(link);
                        comments.pieces.clear();
                        link_end = Some(self.scan.pos);
                    } else {
                        let text = self.token_text();
                        comments.push(text);
                    }
                }
                _ => {
                    state = SAVING_COMMENTS;
                    let text = self.token_text();
                    comments.push(text);
                }
            }
            if state == SAVING_COMMENTS {
                self.next_js_doc_comment_text_token(false);
            } else {
                self.next_token_js_doc();
            }
        }
        let trimmed = comments.trimmed();
        if !parts.is_empty() && !trimmed.is_empty() {
            let text = self.js_doc_text(&trimmed, link_end.unwrap_or(start), comments_pos);
            parts.push(text);
        }
        let tags = self.doc_tags.clone();
        let tags_array = match (tags.first(), tags.last()) {
            (Some(&first), Some(&last)) => {
                let (pos, tags_end) = (self.tree.node(first).pos, self.tree.node(last).end);
                self.node_array_range(tags, pos as i32, tags_end as i32, false)
            }
            _ => 0,
        };
        let comment = if !parts.is_empty() {
            let parts_end = comments_pos.unwrap_or_else(|| self.node_pos());
            Some(Comment::Parts(self.node_array_range(parts, start as i32, parts_end as i32, false)))
        } else {
            (!trimmed.is_empty()).then_some(Comment::Text(trimmed))
        };
        let node = self.make(k::JS_DOC, &[(F::Tags, tags_array)]);
        self.set_comment(node, comment);
        self.finish_end(node, start, end)
    }

    fn is_next_nonwhitespace_token_end_of_file(&mut self) -> bool {
        loop {
            self.next_token_js_doc();
            if self.token == k::END_OF_FILE_TOKEN {
                return true;
            }
            if !(self.token == k::WHITESPACE_TRIVIA || self.token == k::NEW_LINE_TRIVIA) {
                return false;
            }
        }
    }

    fn is_js_doc_blank(&self) -> bool {
        self.token == k::WHITESPACE_TRIVIA || self.token == k::NEW_LINE_TRIVIA
    }

    fn skip_whitespace(&mut self) {
        if self.is_js_doc_blank() && self.look_ahead(Self::is_next_nonwhitespace_token_end_of_file) {
            return;
        }
        while self.is_js_doc_blank() {
            self.next_token_js_doc();
        }
    }

    /// Returns the indentation after the last line break that was skipped.
    fn skip_whitespace_or_asterisk(&mut self) -> Vec<u16> {
        if self.is_js_doc_blank() && self.look_ahead(Self::is_next_nonwhitespace_token_end_of_file) {
            return Vec::new();
        }
        let mut preceding_line_break = self.scan.has_preceding_line_break();
        let mut seen_line_break = false;
        let mut indent_text = Vec::new();
        while preceding_line_break && self.token == k::ASTERISK_TOKEN || self.is_js_doc_blank() {
            indent_text.extend_from_slice(self.scan.token_text());
            if self.token == k::NEW_LINE_TRIVIA {
                preceding_line_break = true;
                seen_line_break = true;
                indent_text.clear();
            } else if self.token == k::ASTERISK_TOKEN {
                preceding_line_break = false;
            }
            self.next_token_js_doc();
        }
        if seen_line_break {
            indent_text
        } else {
            Vec::new()
        }
    }

    fn parse_tag(&mut self, margin: usize) -> NodeId {
        let start = self.scan.token_start;
        self.next_token_js_doc();
        let tag_name = self.parse_js_doc_identifier_name(None);
        let indent_text = self.skip_whitespace_or_asterisk();
        let indent = Some((margin, indent_text.as_slice()));
        let name = String::from_utf16_lossy(self.tree.text(tag_name));
        match name.as_str() {
            "author" => self.parse_author_tag(start, tag_name, margin, &indent_text),
            "implements" => self.parse_augments_tag(start, tag_name, margin, &indent_text, k::JS_DOC_IMPLEMENTS_TAG),
            "augments" | "extends" => self.parse_augments_tag(start, tag_name, margin, &indent_text, k::JS_DOC_AUGMENTS_TAG),
            "class" | "constructor" => self.parse_simple_tag(start, k::JS_DOC_CLASS_TAG, tag_name, indent),
            "public" => self.parse_simple_tag(start, k::JS_DOC_PUBLIC_TAG, tag_name, indent),
            "private" => self.parse_simple_tag(start, k::JS_DOC_PRIVATE_TAG, tag_name, indent),
            "protected" => self.parse_simple_tag(start, k::JS_DOC_PROTECTED_TAG, tag_name, indent),
            "readonly" => self.parse_simple_tag(start, k::JS_DOC_READONLY_TAG, tag_name, indent),
            "override" => self.parse_simple_tag(start, k::JS_DOC_OVERRIDE_TAG, tag_name, indent),
            "deprecated" => {
                self.has_deprecated_tag = true;
                self.parse_simple_tag(start, k::JS_DOC_DEPRECATED_TAG, tag_name, indent)
            }
            "this" => self.parse_this_or_enum_tag(start, tag_name, margin, &indent_text, k::JS_DOC_THIS_TAG),
            "enum" => self.parse_this_or_enum_tag(start, tag_name, margin, &indent_text, k::JS_DOC_ENUM_TAG),
            "arg" | "argument" | "param" => self.parse_parameter_or_property_tag(start, tag_name, PARAMETER, margin),
            "return" | "returns" => self.parse_return_tag(start, tag_name, margin, &indent_text),
            "template" => self.parse_template_tag(start, tag_name, margin, &indent_text),
            "type" => self.parse_type_tag(start, tag_name, indent),
            "typedef" => self.parse_typedef_tag(start, tag_name, margin, &indent_text),
            "callback" => self.parse_callback_tag(start, tag_name, margin, &indent_text),
            "overload" => self.parse_overload_tag(start, tag_name, margin, &indent_text),
            "satisfies" => self.parse_satisfies_tag(start, tag_name, indent),
            "see" => self.parse_see_tag(start, tag_name, indent),
            "exception" | "throws" => self.parse_throws_tag(start, tag_name, margin, &indent_text),
            "import" => self.parse_import_tag(start, tag_name, indent),
            _ => self.parse_simple_tag(start, k::JS_DOC_TAG, tag_name, indent),
        }
    }

    /// `parseTrailingTagComments`, with the node position that TypeScript passes as its end.
    fn parse_trailing_tag_comments(&mut self, pos: usize, end: usize, mut margin: usize, indent_text: &[u16]) -> Option<Comment> {
        if indent_text.is_empty() {
            margin += end.saturating_sub(pos);
        }
        let initial = indent_text[margin.min(indent_text.len())..].to_vec();
        self.parse_tag_comments(margin, Some(initial))
    }

    fn trailing_comments_here(&mut self, start: usize, margin: usize, indent_text: &[u16]) -> Option<Comment> {
        let end = self.node_pos();
        self.parse_trailing_tag_comments(start, end, margin, indent_text)
    }

    fn parse_tag_comments(&mut self, indent: usize, initial_margin: Option<Vec<u16>>) -> Option<Comment> {
        let comments_pos = self.node_pos();
        let mut comments = Collector::new(indent);
        let mut parts = Vec::new();
        let mut link_end: Option<usize> = None;
        let mut state = BEGINNING_OF_LINE;
        if let Some(initial) = initial_margin {
            if !initial.is_empty() {
                comments.push(initial);
            }
            state = SAW_ASTERISK;
        }
        let mut token = self.token;
        loop {
            match token {
                k::NEW_LINE_TRIVIA => {
                    state = BEGINNING_OF_LINE;
                    comments.pieces.push(self.token_text());
                    comments.indent = 0;
                }
                k::AT_TOKEN => {
                    let position = self.scan.pos - 1;
                    self.scan.reset_token_state(position);
                    break;
                }
                k::END_OF_FILE_TOKEN => break,
                k::WHITESPACE_TRIVIA => {
                    let whitespace = self.token_text();
                    if comments.whitespace(&whitespace) {
                        state = SAVING_COMMENTS;
                    }
                }
                k::OPEN_BRACE_TOKEN => {
                    state = SAVING_COMMENTS;
                    let comment_end = self.scan.full_start_pos;
                    let link_start = self.scan.pos - 1;
                    let link = self.parse_js_doc_link(link_start);
                    if link != 0 {
                        let text = comments.pieces.concat();
                        let text = self.js_doc_text(&text, link_end.unwrap_or(comments_pos), Some(comment_end));
                        parts.push(text);
                        parts.push(link);
                        comments.pieces.clear();
                        link_end = Some(self.scan.pos);
                    } else {
                        let text = self.token_text();
                        comments.push(text);
                    }
                }
                k::BACKTICK_TOKEN => {
                    state = if state == SAVING_BACKTICKS { SAVING_COMMENTS } else { SAVING_BACKTICKS };
                    let text = self.token_text();
                    comments.push(text);
                }
                k::JS_DOC_COMMENT_TEXT_TOKEN => {
                    if state != SAVING_BACKTICKS {
                        state = SAVING_COMMENTS;
                    }
                    let value = self.scan.token_value.clone();
                    comments.push(value);
                }
                k::ASTERISK_TOKEN if state == BEGINNING_OF_LINE => {
                    state = SAW_ASTERISK;
                    comments.indent += 1;
                }
                _ => {
                    if state != SAVING_BACKTICKS {
                        state = SAVING_COMMENTS;
                    }
                    let text = self.token_text();
                    comments.push(text);
                }
            }
            token = if state == SAVING_COMMENTS || state == SAVING_BACKTICKS {
                self.next_js_doc_comment_text_token(state == SAVING_BACKTICKS)
            } else {
                self.next_token_js_doc()
            };
        }
        comments.remove_leading_newlines();
        let trimmed = comments.trimmed();
        if !parts.is_empty() {
            if !trimmed.is_empty() {
                let text = self.js_doc_text(&trimmed, link_end.unwrap_or(comments_pos), None);
                parts.push(text);
            }
            let end = self.scan.pos;
            Some(Comment::Parts(self.node_array_range(parts, comments_pos as i32, end as i32, false)))
        } else {
            (!trimmed.is_empty()).then_some(Comment::Text(trimmed))
        }
    }

    // ---- links ----

    fn parse_js_doc_link(&mut self, start: usize) -> NodeId {
        let Some(kind) = self.try_parse(Self::parse_js_doc_link_prefix) else {
            return 0;
        };
        self.next_token_js_doc();
        self.skip_whitespace();
        let name = self.parse_js_doc_link_name();
        let mut text = Vec::new();
        while !matches!(self.token, k::CLOSE_BRACE_TOKEN | k::NEW_LINE_TRIVIA | k::END_OF_FILE_TOKEN) {
            text.extend_from_slice(self.scan.token_text());
            self.next_token_js_doc();
        }
        let node = self.make(kind, &[(F::Name, name)]);
        self.set_text(node, &text);
        let end = self.scan.pos;
        self.finish_end(node, start, end)
    }

    fn parse_js_doc_link_name(&mut self) -> NodeId {
        if !token_is_identifier_or_keyword(self.token) {
            return 0;
        }
        let pos = self.node_pos();
        let mut name = self.parse_identifier_name();
        while self.parse_optional(k::DOT_TOKEN) {
            let right = if self.token == k::PRIVATE_IDENTIFIER {
                self.create_missing_node(k::IDENTIFIER, false, None, &[])
            } else {
                self.parse_identifier_name()
            };
            let node = self.make(k::QUALIFIED_NAME, &[(F::Left, name), (F::Right, right)]);
            name = self.finish(node, pos);
        }
        self.parse_js_doc_member_names(name, pos)
    }

    /// The `#member` parts after an entity name.
    fn parse_js_doc_member_names(&mut self, mut name: NodeId, pos: usize) -> NodeId {
        while self.token == k::PRIVATE_IDENTIFIER {
            self.re_scan_hash_token();
            self.next_token_js_doc();
            let right = self.parse_identifier();
            let node = self.make(k::JS_DOC_MEMBER_NAME, &[(F::Left, name), (F::Right, right)]);
            name = self.finish(node, pos);
        }
        name
    }

    fn parse_js_doc_link_prefix(&mut self) -> Option<u16> {
        self.skip_whitespace_or_asterisk();
        if self.token == k::OPEN_BRACE_TOKEN && self.next_token_js_doc() == k::AT_TOKEN {
            let next = self.next_token_js_doc();
            if token_is_identifier_or_keyword(next) {
                return self.js_doc_link_tag();
            }
        }
        None
    }

    fn js_doc_link_tag(&self) -> Option<u16> {
        match String::from_utf16_lossy(&self.scan.token_value).as_str() {
            "link" => Some(k::JS_DOC_LINK),
            "linkcode" => Some(k::JS_DOC_LINK_CODE),
            "linkplain" => Some(k::JS_DOC_LINK_PLAIN),
            _ => None,
        }
    }

    // ---- types and names in tags ----

    fn parse_js_doc_type_expression(&mut self, may_omit_braces: bool) -> NodeId {
        let pos = self.node_pos();
        let has_brace = if may_omit_braces {
            self.parse_optional(k::OPEN_BRACE_TOKEN)
        } else {
            self.parse_expected(k::OPEN_BRACE_TOKEN)
        };
        let type_ = self.inside(flags::JSDOC, Self::parse_js_doc_type);
        if !may_omit_braces || has_brace {
            self.parse_expected_js_doc(k::CLOSE_BRACE_TOKEN);
        }
        let node = self.make(k::JS_DOC_TYPE_EXPRESSION, &[(F::Type, type_)]);
        self.finish(node, pos)
    }

    fn parse_expected_js_doc(&mut self, kind: u16) -> bool {
        if self.token == kind {
            self.next_token_js_doc();
            return true;
        }
        self.error_expected(kind);
        false
    }

    fn parse_js_doc_name_reference(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_brace = self.parse_optional(k::OPEN_BRACE_TOKEN);
        let name_pos = self.node_pos();
        let entity = self.parse_entity_name(false, None);
        let entity = self.parse_js_doc_member_names(entity, name_pos);
        if has_brace {
            self.parse_expected_js_doc(k::CLOSE_BRACE_TOKEN);
        }
        let node = self.make(k::JS_DOC_NAME_REFERENCE, &[(F::Name, entity)]);
        self.finish(node, pos)
    }

    fn try_parse_type_expression(&mut self) -> NodeId {
        self.skip_whitespace_or_asterisk();
        if self.token == k::OPEN_BRACE_TOKEN {
            self.parse_js_doc_type_expression(false)
        } else {
            0
        }
    }

    fn parse_optional_jsdoc(&mut self, token: u16) -> bool {
        if self.token == token {
            self.next_token_js_doc();
            return true;
        }
        false
    }

    /// Returns (name, is bracketed).
    fn parse_bracket_name_in_property_and_param_tag(&mut self) -> (NodeId, bool) {
        let is_bracketed = self.parse_optional_jsdoc(k::OPEN_BRACKET_TOKEN);
        if is_bracketed {
            self.skip_whitespace();
        }
        let is_backquoted = self.parse_optional_jsdoc(k::BACKTICK_TOKEN);
        let name = self.parse_js_doc_entity_name();
        if is_backquoted && !self.parse_optional_jsdoc(k::BACKTICK_TOKEN) {
            let text = crate::utf16(token_to_string(k::BACKTICK_TOKEN));
            self.create_missing_node(k::BACKTICK_TOKEN, false, Some(d::_0_expected), &[&text]);
        }
        if is_bracketed {
            self.skip_whitespace();
            if self.parse_optional_token(k::EQUALS_TOKEN) != 0 {
                self.parse_expression();
            }
            self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        }
        (name, is_bracketed)
    }

    fn is_object_or_object_array_type_reference(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            k::OBJECT_KEYWORD => true,
            k::ARRAY_TYPE => self.is_object_or_object_array_type_reference(self.tree.child(node, F::ElementType)),
            k::TYPE_REFERENCE => {
                let name = self.tree.child(node, F::TypeName);
                self.tree.kind(name) == k::IDENTIFIER
                    && crate::scanner::eq_str(self.tree.text(name), "Object")
                    && self.tree.slot(node, F::TypeArguments) == 0
            }
            _ => false,
        }
    }

    fn parse_parameter_or_property_tag(&mut self, start: usize, tag_name: NodeId, target: u8, indent: usize) -> NodeId {
        let mut type_expression = self.try_parse_type_expression();
        let mut is_name_first = type_expression == 0;
        self.skip_whitespace_or_asterisk();
        let (name, is_bracketed) = self.parse_bracket_name_in_property_and_param_tag();
        let indent_text = self.skip_whitespace_or_asterisk();
        if is_name_first && self.look_ahead(Self::parse_js_doc_link_prefix).is_none() {
            type_expression = self.try_parse_type_expression();
        }
        let comment = self.trailing_comments_here(start, indent, &indent_text);
        let nested = self.parse_nested_type_literal(type_expression, name, target, indent);
        if nested != 0 {
            type_expression = nested;
            is_name_first = true;
        }
        let kind = if target == PROPERTY { k::JS_DOC_PROPERTY_TAG } else { k::JS_DOC_PARAMETER_TAG };
        let node = self.make(kind, &[(F::TagName, tag_name), (F::Name, name), (F::TypeExpression, type_expression)]);
        self.set_bits(node, bits::BRACKETED, is_bracketed);
        self.set_bits(node, bits::NAME_FIRST, is_name_first);
        self.set_comment(node, comment);
        self.finish(node, start)
    }

    fn parse_nested_type_literal(&mut self, type_expression: NodeId, name: NodeId, target: u8, indent: usize) -> NodeId {
        if type_expression == 0 {
            return 0;
        }
        let type_ = self.tree.child(type_expression, F::Type);
        if !self.is_object_or_object_array_type_reference(type_) {
            return 0;
        }
        let pos = self.node_pos();
        let mut children = Vec::new();
        while let Some(child) = self.try_parse(|p| p.parse_child_parameter_or_property_tag(target, indent, name)) {
            match self.tree.kind(child) {
                k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG => children.push(child),
                k::JS_DOC_TEMPLATE_TAG => self.template_tag_may_not_follow(child),
                _ => {}
            }
        }
        if children.is_empty() {
            return 0;
        }
        let is_array = self.tree.kind(type_) == k::ARRAY_TYPE;
        let list = self.synthetic_array(children);
        let literal = self.make(k::JS_DOC_TYPE_LITERAL, &[(F::JsDocPropertyTags, list)]);
        self.set_bits(literal, bits::ARRAY_TYPE, is_array);
        let literal = self.finish(literal, pos);
        let node = self.make(k::JS_DOC_TYPE_EXPRESSION, &[(F::Type, literal)]);
        self.finish(node, pos)
    }

    fn template_tag_may_not_follow(&mut self, tag: NodeId) {
        let tag_name = self.tree.child(tag, F::TagName);
        self.parse_error_at_node(tag_name, d::A_JSDoc_template_tag_may_not_follow_a_typedef_callback_or_overload_tag, &[]);
    }

    fn report_duplicate_tag(&mut self, tag_name: NodeId, kind: u16) {
        if self.doc_tags.iter().any(|&tag| self.tree.kind(tag) == kind) {
            let start = self.tree.node(tag_name).pos as usize;
            let end = self.scan.token_start;
            let name = self.tree.text(tag_name);
            let mut name = name.to_vec();
            if name.len() >= 3 && name[..3].iter().all(|&c| c == u16::from(b'_')) {
                name.remove(0);
            }
            self.parse_error_at(start, end, d::_0_tag_already_specified, &[&name]);
        }
    }

    fn parse_return_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        self.report_duplicate_tag(tag_name, k::JS_DOC_RETURN_TAG);
        let type_expression = self.try_parse_type_expression();
        let comment = self.trailing_comments_here(start, indent, indent_text);
        self.finish_tag(k::JS_DOC_RETURN_TAG, start, tag_name, &[(F::TypeExpression, type_expression)], comment)
    }

    fn finish_tag(&mut self, kind: u16, start: usize, tag_name: NodeId, children: &[(F, u32)], comment: Option<Comment>) -> NodeId {
        let node = self.make(kind, &[(F::TagName, tag_name)]);
        for &(field, value) in children {
            self.tree.set(node, field, value);
        }
        self.set_comment(node, comment);
        self.finish(node, start)
    }

    fn optional_comments(&mut self, start: usize, indent: Option<(usize, &[u16])>) -> Option<Comment> {
        match indent {
            Some((margin, indent_text)) => self.trailing_comments_here(start, margin, indent_text),
            None => None,
        }
    }

    fn parse_type_tag(&mut self, start: usize, tag_name: NodeId, indent: Option<(usize, &[u16])>) -> NodeId {
        self.report_duplicate_tag(tag_name, k::JS_DOC_TYPE_TAG);
        let type_expression = self.parse_js_doc_type_expression(true);
        let comment = self.optional_comments(start, indent);
        self.finish_tag(k::JS_DOC_TYPE_TAG, start, tag_name, &[(F::TypeExpression, type_expression)], comment)
    }

    fn parse_see_tag(&mut self, start: usize, tag_name: NodeId, indent: Option<(usize, &[u16])>) -> NodeId {
        let is_link = self.token == k::OPEN_BRACKET_TOKEN
            || self.look_ahead(|p| {
                if p.next_token_js_doc() != k::AT_TOKEN {
                    return false;
                }
                let next = p.next_token_js_doc();
                token_is_identifier_or_keyword(next) && p.js_doc_link_tag().is_some()
            });
        let name = if is_link { 0 } else { self.parse_js_doc_name_reference() };
        let comment = self.optional_comments(start, indent);
        self.finish_tag(k::JS_DOC_SEE_TAG, start, tag_name, &[(F::Name, name)], comment)
    }

    fn parse_throws_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        let type_expression = self.try_parse_type_expression();
        let comment = self.trailing_comments_here(start, indent, indent_text);
        self.finish_tag(k::JS_DOC_THROWS_TAG, start, tag_name, &[(F::TypeExpression, type_expression)], comment)
    }

    fn parse_author_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        let comment_start = self.node_pos();
        let text = self.parse_author_name_and_email();
        let mut comment_end = self.scan.full_start_pos;
        let comments = self.parse_trailing_tag_comments(start, comment_end, indent, indent_text);
        if comments.is_none() {
            comment_end = self.scan.full_start_pos;
        }
        let comment = match comments {
            Some(Comment::Text(rest)) => {
                let mut joined = text;
                joined.extend(rest);
                Comment::Text(joined)
            }
            other => {
                let first = self.js_doc_text(&text, comment_start, Some(comment_end));
                let mut nodes = vec![first];
                if let Some(Comment::Parts(list)) = other {
                    nodes.extend_from_slice(&self.tree.list_of(list).nodes);
                }
                let end = self.node_pos();
                Comment::Parts(self.node_array_range(nodes, comment_start as i32, end as i32, false))
            }
        };
        self.finish_tag(k::JS_DOC_AUTHOR_TAG, start, tag_name, &[], Some(comment))
    }

    fn parse_author_name_and_email(&mut self) -> Vec<u16> {
        let mut comments = Vec::new();
        let mut in_email = false;
        let mut token = self.token;
        while token != k::END_OF_FILE_TOKEN && token != k::NEW_LINE_TRIVIA {
            if token == k::LESS_THAN_TOKEN {
                in_email = true;
            } else if token == k::AT_TOKEN && !in_email {
                break;
            } else if token == k::GREATER_THAN_TOKEN && in_email {
                comments.extend_from_slice(self.scan.token_text());
                let position = self.scan.pos;
                self.scan.reset_token_state(position);
                break;
            }
            comments.extend_from_slice(self.scan.token_text());
            token = self.next_token_js_doc();
        }
        comments
    }

    fn parse_augments_tag(&mut self, start: usize, tag_name: NodeId, margin: usize, indent_text: &[u16], kind: u16) -> NodeId {
        let class_name = self.parse_expression_with_type_arguments_for_augments();
        let comment = self.trailing_comments_here(start, margin, indent_text);
        self.finish_tag(kind, start, tag_name, &[(F::Class, class_name)], comment)
    }

    fn parse_satisfies_tag(&mut self, start: usize, tag_name: NodeId, indent: Option<(usize, &[u16])>) -> NodeId {
        let type_expression = self.parse_js_doc_type_expression(false);
        let comment = self.optional_comments(start, indent);
        self.finish_tag(k::JS_DOC_SATISFIES_TAG, start, tag_name, &[(F::TypeExpression, type_expression)], comment)
    }

    fn parse_import_tag(&mut self, start: usize, tag_name: NodeId, indent: Option<(usize, &[u16])>) -> NodeId {
        let after_import_tag_pos = self.scan.full_start_pos;
        let identifier = if self.is_identifier() { self.parse_identifier() } else { 0 };
        let import_clause = self.try_parse_import_clause(identifier, after_import_tag_pos, k::TYPE_KEYWORD, true);
        let module_specifier = self.parse_module_specifier();
        let attributes = self.try_parse_import_attributes();
        let comment = self.optional_comments(start, indent);
        self.finish_tag(
            k::JS_DOC_IMPORT_TAG,
            start,
            tag_name,
            &[(F::ImportClause, import_clause), (F::ModuleSpecifier, module_specifier), (F::Attributes, attributes)],
            comment,
        )
    }

    fn parse_expression_with_type_arguments_for_augments(&mut self) -> NodeId {
        let used_brace = self.parse_optional(k::OPEN_BRACE_TOKEN);
        let pos = self.node_pos();
        let expression = self.parse_property_access_entity_name_expression();
        self.scan.set_skip_js_doc_leading_asterisks(true);
        let type_arguments = self.try_parse_type_arguments();
        self.scan.set_skip_js_doc_leading_asterisks(false);
        let node = self.make(
            k::EXPRESSION_WITH_TYPE_ARGUMENTS,
            &[(F::Expression, expression), (F::TypeArguments, type_arguments)],
        );
        let result = self.finish(node, pos);
        if used_brace {
            self.skip_whitespace();
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
        }
        result
    }

    fn parse_property_access_entity_name_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut node = self.parse_js_doc_identifier_name(None);
        while self.parse_optional(k::DOT_TOKEN) {
            let name = self.parse_js_doc_identifier_name(None);
            let access = self.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, node), (F::Name, name)]);
            node = self.finish(access, pos);
        }
        node
    }

    fn parse_simple_tag(&mut self, start: usize, kind: u16, tag_name: NodeId, indent: Option<(usize, &[u16])>) -> NodeId {
        let comment = self.optional_comments(start, indent);
        self.finish_tag(kind, start, tag_name, &[], comment)
    }

    fn parse_this_or_enum_tag(&mut self, start: usize, tag_name: NodeId, margin: usize, indent_text: &[u16], kind: u16) -> NodeId {
        let type_expression = self.parse_js_doc_type_expression(true);
        self.skip_whitespace();
        let comment = self.trailing_comments_here(start, margin, indent_text);
        self.finish_tag(kind, start, tag_name, &[(F::TypeExpression, type_expression)], comment)
    }

    fn parse_typedef_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        let mut type_expression = self.try_parse_type_expression();
        self.skip_whitespace_or_asterisk();
        let full_name = self.parse_js_doc_type_name_with_namespace(false);
        self.skip_whitespace();
        let mut comment = self.parse_tag_comments(indent, None);
        let mut end = 0;
        if type_expression == 0 || self.is_object_or_object_array_type_reference(self.tree.child(type_expression, F::Type)) {
            let mut child_type_tag = 0;
            let mut property_tags = Vec::new();
            let mut has_children = false;
            while let Some(child) = self.try_parse(|p| p.parse_child_parameter_or_property_tag(PROPERTY, indent, 0)) {
                if self.tree.kind(child) == k::JS_DOC_TEMPLATE_TAG {
                    break;
                }
                has_children = true;
                if self.tree.kind(child) == k::JS_DOC_TYPE_TAG {
                    if child_type_tag != 0 {
                        let last_error = self.parse_error_at_current_token(
                            d::A_JSDoc_typedef_comment_may_not_contain_multiple_type_tags,
                            &[],
                        );
                        if last_error.is_some() {
                            let related = self.detached_diagnostic(0, 0, d::The_tag_was_first_specified_here, &[]);
                            self.add_related(last_error, related);
                        }
                        break;
                    }
                    child_type_tag = child;
                } else {
                    property_tags.push(child);
                }
            }
            if has_children {
                let is_array = type_expression != 0 && self.tree.kind(self.tree.child(type_expression, F::Type)) == k::ARRAY_TYPE;
                let list = if property_tags.is_empty() { 0 } else { self.synthetic_array(property_tags) };
                let literal = self.make(k::JS_DOC_TYPE_LITERAL, &[(F::JsDocPropertyTags, list)]);
                self.set_bits(literal, bits::ARRAY_TYPE, is_array);
                let child_expression =
                    if child_type_tag != 0 { self.tree.child(child_type_tag, F::TypeExpression) } else { 0 };
                type_expression = if child_expression != 0
                    && !self.is_object_or_object_array_type_reference(self.tree.child(child_expression, F::Type))
                {
                    child_expression
                } else {
                    self.finish(literal, start)
                };
                end = self.tree.node(type_expression).end as usize;
            }
        }
        let end = if end != 0 || comment.is_some() {
            self.node_pos()
        } else {
            let last = if full_name != 0 {
                full_name
            } else if type_expression != 0 {
                type_expression
            } else {
                tag_name
            };
            self.tree.node(last).end as usize
        };
        if comment.is_none() {
            comment = self.parse_trailing_tag_comments(start, end, indent, indent_text);
        }
        let node = self.make(
            k::JS_DOC_TYPEDEF_TAG,
            &[(F::TagName, tag_name), (F::TypeExpression, type_expression), (F::FullName, full_name)],
        );
        self.set_comment(node, comment);
        self.finish_end(node, start, end)
    }

    fn parse_js_doc_type_name_with_namespace(&mut self, nested: bool) -> NodeId {
        let start = self.scan.token_start;
        if !token_is_identifier_or_keyword(self.token) {
            return 0;
        }
        let name = self.parse_js_doc_identifier_name(None);
        if self.parse_optional(k::DOT_TOKEN) {
            let body = self.parse_js_doc_type_name_with_namespace(true);
            let node = self.make(k::MODULE_DECLARATION, &[(F::Name, name), (F::Body, body)]);
            if nested {
                self.add_flags(node, flags::NESTED_NAMESPACE);
            }
            return self.finish(node, start);
        }
        if nested {
            self.add_flags(name, flags::IDENTIFIER_IS_IN_JSDOC_NAMESPACE);
        }
        name
    }

    fn parse_callback_tag_parameters(&mut self, indent: usize) -> u32 {
        let pos = self.node_pos();
        let mut parameters = Vec::new();
        while let Some(child) = self.try_parse(|p| p.parse_child_parameter_or_property_tag(CALLBACK_PARAMETER, indent, 0)) {
            if self.tree.kind(child) == k::JS_DOC_TEMPLATE_TAG {
                self.template_tag_may_not_follow(child);
                break;
            }
            parameters.push(child);
        }
        self.node_array(parameters, pos)
    }

    fn parse_js_doc_signature(&mut self, start: usize, indent: usize) -> NodeId {
        let parameters = self.parse_callback_tag_parameters(indent);
        let return_tag = self
            .try_parse(|p| {
                if p.parse_optional_jsdoc(k::AT_TOKEN) {
                    let tag = p.parse_tag(indent);
                    if tag != 0 && p.tree.kind(tag) == k::JS_DOC_RETURN_TAG {
                        return Some(tag);
                    }
                }
                None
            })
            .unwrap_or(0);
        let node = self.make(k::JS_DOC_SIGNATURE, &[(F::Parameters, parameters), (F::Type, return_tag)]);
        self.finish(node, start)
    }

    fn parse_callback_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        let full_name = self.parse_js_doc_type_name_with_namespace(false);
        self.skip_whitespace();
        self.finish_signature_tag(k::JS_DOC_CALLBACK_TAG, start, tag_name, full_name, indent, indent_text)
    }

    fn parse_overload_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        self.skip_whitespace();
        self.finish_signature_tag(k::JS_DOC_OVERLOAD_TAG, start, tag_name, 0, indent, indent_text)
    }

    fn finish_signature_tag(
        &mut self,
        kind: u16,
        start: usize,
        tag_name: NodeId,
        full_name: NodeId,
        indent: usize,
        indent_text: &[u16],
    ) -> NodeId {
        let mut comment = self.parse_tag_comments(indent, None);
        let type_expression = self.parse_js_doc_signature(start, indent);
        if comment.is_none() {
            comment = self.trailing_comments_here(start, indent, indent_text);
        }
        let end = if comment.is_some() { self.node_pos() } else { self.tree.node(type_expression).end as usize };
        let node = self.make(kind, &[(F::TagName, tag_name), (F::TypeExpression, type_expression)]);
        if full_name != 0 {
            self.tree.set(node, F::FullName, full_name);
        }
        self.set_comment(node, comment);
        self.finish_end(node, start, end)
    }

    fn escaped_texts_equal(&self, mut a: NodeId, mut b: NodeId) -> bool {
        while self.tree.kind(a) != k::IDENTIFIER || self.tree.kind(b) != k::IDENTIFIER {
            if self.tree.kind(a) != k::IDENTIFIER
                && self.tree.kind(b) != k::IDENTIFIER
                && self.tree.node(self.tree.child(a, F::Right)).text == self.tree.node(self.tree.child(b, F::Right)).text
            {
                a = self.tree.child(a, F::Left);
                b = self.tree.child(b, F::Left);
            } else {
                return false;
            }
        }
        self.tree.node(a).text == self.tree.node(b).text
    }

    /// `name` is 0 when any name may follow.
    fn parse_child_parameter_or_property_tag(&mut self, target: u8, indent: usize, name: NodeId) -> Option<NodeId> {
        let mut can_parse_tag = true;
        let mut seen_asterisk = false;
        loop {
            match self.next_token_js_doc() {
                k::AT_TOKEN => {
                    if can_parse_tag {
                        let child = self.try_parse_child_tag(target, indent);
                        if child != 0
                            && matches!(self.tree.kind(child), k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG)
                            && name != 0
                        {
                            let child_name = self.tree.child(child, F::Name);
                            if self.tree.kind(child_name) == k::IDENTIFIER
                                || !self.escaped_texts_equal(name, self.tree.child(child_name, F::Left))
                            {
                                return None;
                            }
                        }
                        return (child != 0).then_some(child);
                    }
                    seen_asterisk = false;
                }
                k::NEW_LINE_TRIVIA => {
                    can_parse_tag = true;
                    seen_asterisk = false;
                }
                k::ASTERISK_TOKEN => {
                    if seen_asterisk {
                        can_parse_tag = false;
                    }
                    seen_asterisk = true;
                }
                k::IDENTIFIER => can_parse_tag = false,
                k::END_OF_FILE_TOKEN => return None,
                _ => {}
            }
        }
    }

    fn try_parse_child_tag(&mut self, target: u8, indent: usize) -> NodeId {
        let start = self.scan.full_start_pos;
        self.next_token_js_doc();
        let tag_name = self.parse_js_doc_identifier_name(None);
        let indent_text = self.skip_whitespace_or_asterisk();
        let wanted = match String::from_utf16_lossy(self.tree.text(tag_name)).as_str() {
            "type" => {
                return if target == PROPERTY { self.parse_type_tag(start, tag_name, None) } else { 0 };
            }
            "prop" | "property" => PROPERTY,
            "arg" | "argument" | "param" => PARAMETER | CALLBACK_PARAMETER,
            "template" => return self.parse_template_tag(start, tag_name, indent, &indent_text),
            "this" => return self.parse_this_or_enum_tag(start, tag_name, indent, &indent_text, k::JS_DOC_THIS_TAG),
            _ => return 0,
        };
        if target & wanted == 0 {
            return 0;
        }
        self.parse_parameter_or_property_tag(start, tag_name, target, indent)
    }

    fn parse_template_tag_type_parameter(&mut self) -> NodeId {
        let pos = self.node_pos();
        let is_bracketed = self.parse_optional_jsdoc(k::OPEN_BRACKET_TOKEN);
        if is_bracketed {
            self.skip_whitespace();
        }
        let modifiers = self.parse_modifiers(false, true, false);
        let name = self.parse_js_doc_identifier_name(Some(d::Unexpected_token_A_type_parameter_name_was_expected_without_curly_braces));
        let mut default = 0;
        if is_bracketed {
            self.skip_whitespace();
            self.parse_expected(k::EQUALS_TOKEN);
            default = self.inside(flags::JSDOC, Self::parse_js_doc_type);
            self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        }
        if self.node_is_missing(name) {
            return 0;
        }
        let node = self.make(k::TYPE_PARAMETER, &[(F::Modifiers, modifiers), (F::Name, name), (F::Default, default)]);
        self.finish(node, pos)
    }

    fn parse_template_tag_type_parameters(&mut self) -> u32 {
        let pos = self.node_pos();
        let mut type_parameters = Vec::new();
        loop {
            self.skip_whitespace();
            let node = self.parse_template_tag_type_parameter();
            if node != 0 {
                type_parameters.push(node);
            }
            self.skip_whitespace_or_asterisk();
            if !self.parse_optional_jsdoc(k::COMMA_TOKEN) {
                break;
            }
        }
        self.node_array(type_parameters, pos)
    }

    fn parse_template_tag(&mut self, start: usize, tag_name: NodeId, indent: usize, indent_text: &[u16]) -> NodeId {
        let constraint = if self.token == k::OPEN_BRACE_TOKEN { self.parse_js_doc_type_expression(false) } else { 0 };
        let type_parameters = self.parse_template_tag_type_parameters();
        let comment = self.trailing_comments_here(start, indent, indent_text);
        self.finish_tag(
            k::JS_DOC_TEMPLATE_TAG,
            start,
            tag_name,
            &[(F::Constraint, constraint), (F::TypeParameters, type_parameters)],
            comment,
        )
    }

    fn parse_js_doc_entity_name(&mut self) -> NodeId {
        let mut entity = self.parse_js_doc_identifier_name(None);
        if self.parse_optional(k::OPEN_BRACKET_TOKEN) {
            self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        }
        while self.parse_optional(k::DOT_TOKEN) {
            let name = self.parse_js_doc_identifier_name(None);
            if self.parse_optional(k::OPEN_BRACKET_TOKEN) {
                self.parse_expected(k::CLOSE_BRACKET_TOKEN);
            }
            let node = self.make(k::QUALIFIED_NAME, &[(F::Left, entity), (F::Right, name)]);
            let pos = self.tree.node(entity).pos as usize;
            entity = self.finish(node, pos);
        }
        entity
    }

    fn parse_js_doc_identifier_name(&mut self, message: Option<crate::diagnostic::Message>) -> NodeId {
        if !token_is_identifier_or_keyword(self.token) {
            return self.create_missing_node(
                k::IDENTIFIER,
                message.is_none(),
                Some(message.unwrap_or(d::Identifier_expected)),
                &[],
            );
        }
        let start = self.scan.token_start;
        let end = self.scan.pos;
        let text = self.scan.token_value.clone();
        let node = self.new_identifier(&text);
        let node = self.finish_end(node, start, end);
        self.next_token_js_doc();
        node
    }
}
