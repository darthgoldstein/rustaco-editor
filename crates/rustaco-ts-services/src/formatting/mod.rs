//! A port of `services/formatting`: the three formatting methods of the language service.

mod context;
mod indenter;
mod rules;
mod scanner;
mod span;

use rustaco_ts_syntax::ast::{NodeId, Tree};
use rustaco_ts_syntax::chars::{self, is_line_break, is_white_space_single_line};
use rustaco_ts_syntax::kind as k;

use crate::cst::Cst;
pub use context::RequestKind;

/// `FormatCodeSettings`: `None` for a property the caller did not set.
#[derive(Clone, Debug)]
pub struct Settings {
    pub base_indent_size: Option<i64>,
    pub indent_size: i64,
    pub tab_size: i64,
    /// Empty for the host's, a line feed.
    pub new_line_character: String,
    pub convert_tabs_to_spaces: bool,
    pub trim_trailing_whitespace: Option<bool>,
    pub indent_switch_case: Option<bool>,
    pub indent_multi_line_object_literal_beginning_on_blank_line: Option<bool>,
    /// `semicolons`: true to insert them, false to remove them.
    pub semicolons: Option<bool>,
    pub insert_space_after_comma_delimiter: Option<bool>,
    pub insert_space_after_semicolon_in_for_statements: Option<bool>,
    pub insert_space_before_and_after_binary_operators: Option<bool>,
    pub insert_space_after_constructor: Option<bool>,
    pub insert_space_after_keywords_in_control_flow_statements: Option<bool>,
    pub insert_space_after_function_keyword_for_anonymous_functions: Option<bool>,
    pub insert_space_after_opening_and_before_closing_nonempty_parenthesis: Option<bool>,
    pub insert_space_after_opening_and_before_closing_nonempty_brackets: Option<bool>,
    pub insert_space_after_opening_and_before_closing_nonempty_braces: Option<bool>,
    pub insert_space_after_opening_and_before_closing_empty_braces: Option<bool>,
    pub insert_space_after_opening_and_before_closing_template_string_braces: Option<bool>,
    pub insert_space_after_opening_and_before_closing_jsx_expression_braces: Option<bool>,
    pub insert_space_after_type_assertion: Option<bool>,
    pub insert_space_before_function_parenthesis: Option<bool>,
    pub insert_space_before_type_annotation: Option<bool>,
    pub place_open_brace_on_new_line_for_functions: Option<bool>,
    pub place_open_brace_on_new_line_for_control_blocks: Option<bool>,
}

impl Default for Settings {
    /// Nothing set but the sizes.
    fn default() -> Self {
        Settings {
            base_indent_size: None,
            indent_size: 4,
            tab_size: 4,
            new_line_character: String::new(),
            convert_tabs_to_spaces: false,
            trim_trailing_whitespace: None,
            indent_switch_case: None,
            indent_multi_line_object_literal_beginning_on_blank_line: None,
            semicolons: None,
            insert_space_after_comma_delimiter: None,
            insert_space_after_semicolon_in_for_statements: None,
            insert_space_before_and_after_binary_operators: None,
            insert_space_after_constructor: None,
            insert_space_after_keywords_in_control_flow_statements: None,
            insert_space_after_function_keyword_for_anonymous_functions: None,
            insert_space_after_opening_and_before_closing_nonempty_parenthesis: None,
            insert_space_after_opening_and_before_closing_nonempty_brackets: None,
            insert_space_after_opening_and_before_closing_nonempty_braces: None,
            insert_space_after_opening_and_before_closing_empty_braces: None,
            insert_space_after_opening_and_before_closing_template_string_braces: None,
            insert_space_after_opening_and_before_closing_jsx_expression_braces: None,
            insert_space_after_type_assertion: None,
            insert_space_before_function_parenthesis: None,
            insert_space_before_type_annotation: None,
            place_open_brace_on_new_line_for_functions: None,
            place_open_brace_on_new_line_for_control_blocks: None,
        }
    }
}

impl Settings {
    /// Sets the property `name`, written with either case of its first letter as `toEditorSettings`
    /// takes it, to `value`: `true`, `false`, a number or a string. Unknown names are ignored.
    pub fn set(&mut self, name: &str, value: &str) {
        let mut name = name.to_owned();
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_lowercase();
        }
        let flag = || Some(value == "true");
        let number = || value.parse::<i64>().unwrap_or(0);
        macro_rules! flags {
            ($($key:literal => $field:ident),*) => {
                match name.as_str() {
                    $($key => self.$field = flag(),)*
                    "baseIndentSize" => self.base_indent_size = Some(number()),
                    "indentSize" => self.indent_size = number(),
                    "tabSize" => self.tab_size = number(),
                    "newLineCharacter" => self.new_line_character = value.to_owned(),
                    "convertTabsToSpaces" => self.convert_tabs_to_spaces = value == "true",
                    "semicolons" => self.semicolons = match value { "insert" => Some(true), "remove" => Some(false), _ => None },
                    _ => {}
                }
            };
        }
        flags! {
            "trimTrailingWhitespace" => trim_trailing_whitespace,
            "indentSwitchCase" => indent_switch_case,
            "indentMultiLineObjectLiteralBeginningOnBlankLine" => indent_multi_line_object_literal_beginning_on_blank_line,
            "insertSpaceAfterCommaDelimiter" => insert_space_after_comma_delimiter,
            "insertSpaceAfterSemicolonInForStatements" => insert_space_after_semicolon_in_for_statements,
            "insertSpaceBeforeAndAfterBinaryOperators" => insert_space_before_and_after_binary_operators,
            "insertSpaceAfterConstructor" => insert_space_after_constructor,
            "insertSpaceAfterKeywordsInControlFlowStatements" => insert_space_after_keywords_in_control_flow_statements,
            "insertSpaceAfterFunctionKeywordForAnonymousFunctions" => insert_space_after_function_keyword_for_anonymous_functions,
            "insertSpaceAfterOpeningAndBeforeClosingNonemptyParenthesis" => insert_space_after_opening_and_before_closing_nonempty_parenthesis,
            "insertSpaceAfterOpeningAndBeforeClosingNonemptyBrackets" => insert_space_after_opening_and_before_closing_nonempty_brackets,
            "insertSpaceAfterOpeningAndBeforeClosingNonemptyBraces" => insert_space_after_opening_and_before_closing_nonempty_braces,
            "insertSpaceAfterOpeningAndBeforeClosingEmptyBraces" => insert_space_after_opening_and_before_closing_empty_braces,
            "insertSpaceAfterOpeningAndBeforeClosingTemplateStringBraces" => insert_space_after_opening_and_before_closing_template_string_braces,
            "insertSpaceAfterOpeningAndBeforeClosingJsxExpressionBraces" => insert_space_after_opening_and_before_closing_jsx_expression_braces,
            "insertSpaceAfterTypeAssertion" => insert_space_after_type_assertion,
            "insertSpaceBeforeFunctionParenthesis" => insert_space_before_function_parenthesis,
            "insertSpaceBeforeTypeAnnotation" => insert_space_before_type_annotation,
            "placeOpenBraceOnNewLineForFunctions" => place_open_brace_on_new_line_for_functions,
            "placeOpenBraceOnNewLineForControlBlocks" => place_open_brace_on_new_line_for_control_blocks
        }
    }

    fn new_line(&self) -> Vec<u16> {
        if self.new_line_character.is_empty() {
            vec![10]
        } else {
            self.new_line_character.encode_utf16().collect()
        }
    }
}

/// A `TextChange`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub length: usize,
    pub new_text: Vec<u16>,
}

/// `getFormattingEditsForDocument`
pub fn format_document(tree: &mut Tree, text: &[u16], options: &Settings) -> Vec<Edit> {
    let mut cst = Cst::new(tree, text);
    span::format_span(&mut cst, (0, text.len()), options, RequestKind::Document)
}

/// `getFormattingEditsForRange`
pub fn format_selection(tree: &mut Tree, text: &[u16], start: usize, end: usize, options: &Settings) -> Vec<Edit> {
    let mut cst = Cst::new(tree, text);
    let range = (cst.line_start_of(start), end);
    span::format_span(&mut cst, range, options, RequestKind::Selection)
}

/// `getFormattingEditsAfterKeystroke`
pub fn format_after_keystroke(tree: &mut Tree, text: &[u16], position: usize, key: &str, options: &Settings) -> Vec<Edit> {
    let mut cst = Cst::new(tree, text);
    if is_in_comment(&mut cst, position) {
        return Vec::new();
    }
    match key {
        "{" => on_opening_curly(&mut cst, position, options),
        "}" => on_lines_of(&mut cst, position, k::CLOSE_BRACE_TOKEN, options, RequestKind::OnClosingCurly),
        ";" => on_lines_of(&mut cst, position, k::SEMICOLON_TOKEN, options, RequestKind::OnSemicolon),
        "\n" => on_enter(&mut cst, position, options),
        _ => Vec::new(),
    }
}

/// `formatOnEnter`
fn on_enter(cst: &mut Cst, position: usize, options: &Settings) -> Vec<Edit> {
    let line = cst.line(position);
    if line == 0 {
        return Vec::new();
    }
    let unit = |cst: &Cst, at: isize| usize::try_from(at).ok().and_then(|at| cst.text.get(at)).map_or(-1, |&c| i32::from(c));
    let mut end = cst.end_line_position(line);
    while is_white_space_single_line(unit(cst, end)) {
        end -= 1;
    }
    if is_line_break(unit(cst, end)) {
        end -= 1;
    }
    let range = (cst.line_start(line - 1), (end + 1).max(0) as usize);
    span::format_span(cst, range, options, RequestKind::OnEnter)
}

/// `findImmediatelyPrecedingTokenOfKind`
fn preceding_of_kind(cst: &mut Cst, end: usize, kind: u16) -> Option<NodeId> {
    let token = cst.preceding_token(end, None, false)?;
    (cst.kind(token) == kind && cst.end(token) == end).then_some(token)
}

/// `findOutermostNodeWithinListLevel`
fn outermost_within_list_level(cst: &Cst, node: NodeId) -> NodeId {
    let mut current = node;
    loop {
        let parent = cst.parent(current);
        if parent == 0 || cst.end(parent) != cst.end(node) || is_list_element(cst, parent, current) {
            return current;
        }
        current = parent;
    }
}

fn is_list_element(cst: &Cst, parent: NodeId, node: NodeId) -> bool {
    use rustaco_ts_syntax::schema::F;
    let within = |owner: NodeId, field: F| {
        let slot = cst.tree.slot(owner, field);
        slot != 0 && {
            let list = cst.tree.list_of(slot);
            i64::from(list.pos) <= cst.pos(node) as i64 && i64::from(list.end) >= cst.end(node) as i64
        }
    };
    match cst.kind(parent) {
        k::CLASS_DECLARATION | k::INTERFACE_DECLARATION => within(parent, F::Members),
        k::MODULE_DECLARATION => {
            let body = cst.child(parent, F::Body);
            body != 0 && cst.kind(body) == k::MODULE_BLOCK && within(body, F::Statements)
        }
        k::SOURCE_FILE | k::BLOCK | k::MODULE_BLOCK => within(parent, F::Statements),
        k::CATCH_CLAUSE => within(cst.child(parent, F::Block), F::Statements),
        _ => false,
    }
}

/// `formatOnSemicolon` and `formatOnClosingCurly`, through `formatNodeLines`.
fn on_lines_of(cst: &mut Cst, position: usize, kind: u16, options: &Settings, request: RequestKind) -> Vec<Edit> {
    let Some(token) = preceding_of_kind(cst, position, kind) else { return Vec::new() };
    let node = outermost_within_list_level(cst, token);
    let range = (cst.line_start_of(cst.start(node)), cst.end(node));
    span::format_span(cst, range, options, request)
}

/// `formatOnOpeningCurly`
fn on_opening_curly(cst: &mut Cst, position: usize, options: &Settings) -> Vec<Edit> {
    let Some(token) = preceding_of_kind(cst, position, k::OPEN_BRACE_TOKEN) else { return Vec::new() };
    let node = outermost_within_list_level(cst, cst.parent(token));
    let range = (cst.line_start_of(cst.start(node)), position);
    span::format_span(cst, range, options, RequestKind::OnOpeningCurly)
}

/// `isInComment`, which is `getRangeOfEnclosingComment`.
fn is_in_comment(cst: &mut Cst, position: usize) -> bool {
    let mut token = cst.token_at(position);
    let mut ancestor = token;
    while ancestor != 0 {
        if cst.kind(ancestor) == k::JS_DOC {
            token = cst.parent(ancestor);
            break;
        }
        ancestor = cst.parent(ancestor);
    }
    let start = cst.start(token);
    if start <= position && position < cst.end(token) {
        return false;
    }
    let mut ranges = match cst.preceding_token(position, None, false) {
        Some(preceding) => chars::trailing_comment_ranges(cst.text, cst.end(preceding)),
        None => Vec::new(),
    };
    if cst.kind(token) != k::JSX_TEXT {
        ranges.extend(chars::leading_comment_ranges(cst.text, cst.pos(token)));
    }
    ranges.iter().any(|range| {
        range.pos < position && position < range.end
            || position == range.end && (range.kind == k::SINGLE_LINE_COMMENT_TRIVIA || position == cst.text.len())
    })
}

/// `positionIsASICandidate`
fn position_is_asi_candidate(cst: &mut Cst, position: usize, context: NodeId) -> bool {
    let mut node = context;
    loop {
        if node == 0 || cst.end(node) != position {
            return false;
        }
        if may_be_asi_candidate(cst.kind(node)) {
            break;
        }
        node = cst.parent(node);
    }
    node_is_asi_candidate(cst, node)
}

fn comma_or_semicolon(kind: u16) -> bool {
    matches!(
        kind,
        k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE | k::PROPERTY_SIGNATURE | k::METHOD_SIGNATURE
    )
}

fn function_block_or_semicolon(kind: u16) -> bool {
    matches!(
        kind,
        k::FUNCTION_DECLARATION | k::CONSTRUCTOR | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR
    )
}

fn semicolon_only(kind: u16) -> bool {
    matches!(
        kind,
        k::VARIABLE_STATEMENT
            | k::EXPRESSION_STATEMENT
            | k::DO_STATEMENT
            | k::CONTINUE_STATEMENT
            | k::BREAK_STATEMENT
            | k::RETURN_STATEMENT
            | k::THROW_STATEMENT
            | k::DEBUGGER_STATEMENT
            | k::PROPERTY_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::IMPORT_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::EXPORT_DECLARATION
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::EXPORT_ASSIGNMENT
    )
}

fn may_be_asi_candidate(kind: u16) -> bool {
    comma_or_semicolon(kind) || function_block_or_semicolon(kind) || kind == k::MODULE_DECLARATION || semicolon_only(kind)
}

fn node_is_asi_candidate(cst: &mut Cst, node: NodeId) -> bool {
    let last = cst.last_token(node);
    if last.is_some_and(|t| cst.kind(t) == k::SEMICOLON_TOKEN) {
        return false;
    }
    let kind = cst.kind(node);
    if comma_or_semicolon(kind) {
        if last.is_some_and(|t| cst.kind(t) == k::COMMA_TOKEN) {
            return false;
        }
    } else if kind == k::MODULE_DECLARATION {
        if cst.children(node).last().copied().is_some_and(|c| cst.kind(c) == k::MODULE_BLOCK) {
            return false;
        }
    } else if function_block_or_semicolon(kind) {
        let block = cst.children(node).last().copied().is_some_and(|c| {
            let parent = cst.parent(c);
            cst.kind(c) == k::BLOCK && parent != 0 && rustaco_ts_syntax::utilities::is_function_like(cst.tree, parent)
        });
        if block {
            return false;
        }
    } else if !semicolon_only(kind) {
        return false;
    }
    if kind == k::DO_STATEMENT {
        return true;
    }
    let root = cst.root();
    let Some(next) = cst.next_token(node, root) else { return true };
    if cst.kind(next) == k::CLOSE_BRACE_TOKEN {
        return true;
    }
    cst.line(cst.end(node)) != cst.line(cst.start(next))
}
