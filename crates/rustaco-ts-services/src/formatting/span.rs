//! `formatSpan` of `formatting.ts`.

use rustaco_ts_syntax::ast::{NodeId, LIST_BIT};
use rustaco_ts_syntax::chars::{self, is_white_space_single_line};
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::{slots, F};
use rustaco_ts_syntax::utilities as u;

use super::context::{Context, Range, RequestKind};
use super::rules::{self, Rule, RulesMap};
use super::scanner::{FormattingScanner, TokenInfo};
use super::{indenter, Edit, Settings};
use crate::cst::Cst;

const NONE: u8 = 0;
const LINE_ADDED: u8 = 1;
const LINE_REMOVED: u8 = 2;

fn is_comment(kind: u16) -> bool {
    kind == k::SINGLE_LINE_COMMENT_TRIVIA || kind == k::MULTI_LINE_COMMENT_TRIVIA
}

fn is_string_regex_or_template(kind: u16) -> bool {
    matches!(kind, k::STRING_LITERAL | k::REGULAR_EXPRESSION_LITERAL) || (k::NO_SUBSTITUTION_TEMPLATE_LITERAL..=k::TEMPLATE_TAIL).contains(&kind)
}

fn overlaps(range: (usize, usize), start: usize, end: usize) -> bool {
    range.0.max(start) < range.1.min(end)
}

fn contains(range: (usize, usize), start: usize, end: usize) -> bool {
    range.0 <= start && range.1 >= end
}

/// `findEnclosingNode`
fn enclosing_node(cst: &Cst, range: (usize, usize)) -> NodeId {
    let mut node = cst.root();
    loop {
        let mut found = 0;
        cst.tree.for_each_child(node, &mut |child| {
            if cst.start(child) <= range.0 && cst.end(child) >= range.1 {
                found = child;
                return true;
            }
            false
        });
        if found == 0 {
            return node;
        }
        node = found;
    }
}

/// `getScanStartPosition`
fn scan_start(cst: &mut Cst, enclosing: NodeId, range: (usize, usize)) -> usize {
    let start = cst.start(enclosing);
    if start == range.0 && cst.end(enclosing) == range.1 {
        return start;
    }
    let Some(preceding) = cst.preceding_token(range.0, None, false) else { return cst.pos(enclosing) };
    if cst.end(preceding) >= range.0 {
        return cst.pos(enclosing);
    }
    cst.end(preceding)
}

/// `getOwnOrInheritedDelta`
fn inherited_delta(cst: &Cst, mut node: NodeId, options: &Settings) -> i64 {
    let mut previous_line = None;
    let mut child = None;
    while node != 0 {
        let line = cst.line(cst.start(node));
        if previous_line.is_some_and(|previous| previous != line) {
            break;
        }
        if indenter::should_indent_child(cst, options, node, child, false) {
            return options.indent_size;
        }
        previous_line = Some(line);
        child = Some(node);
        node = cst.parent(node);
    }
    0
}

/// `prepareRangeContainsErrorFunction`
struct Errors {
    ranges: Vec<(usize, usize)>,
    index: usize,
}

impl Errors {
    fn contains(&mut self, range: Range) -> bool {
        while let Some(&(start, end)) = self.ranges.get(self.index) {
            if range.end <= start {
                return false;
            }
            if overlaps((range.pos, range.end), start, end) {
                return true;
            }
            self.index += 1;
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Indentation {
    node: NodeId,
    node_start_line: usize,
    indentation: i64,
    delta: i64,
}

struct Formatter<'w, 'a, 'o> {
    cst: &'w mut Cst<'a>,
    options: &'o Settings,
    request: RequestKind,
    range: (usize, usize),
    scanner: FormattingScanner<'a>,
    errors: Errors,
    previous_range: Option<Range>,
    previous_parent: NodeId,
    previous_start_line: usize,
    previous_trivia_end: Option<usize>,
    last_indented_line: Option<usize>,
    indentation_on_last_line: i64,
    indentations: Vec<Indentation>,
    edits: Vec<Edit>,
}

/// The state of one `processNode`.
struct Frame {
    node: NodeId,
    child_context: NodeId,
}

/// `formatSpan`
pub fn format_span(cst: &mut Cst, range: (usize, usize), options: &Settings, request: RequestKind) -> Vec<Edit> {
    let enclosing = enclosing_node(cst, range);
    let start = scan_start(cst, enclosing, range);
    let initial = indenter::indentation_for_node(cst, enclosing, range, options);
    let delta = inherited_delta(cst, enclosing, options);
    let mut errors: Vec<(usize, usize)> = cst
        .tree
        .parse_diagnostics
        .iter()
        .map(|d| (d.start as usize, (d.start + d.length) as usize))
        .filter(|&(start, end)| overlaps(range, start, end))
        .collect();
    errors.sort_by_key(|e| e.0);
    let jsx = u::is_jsx_variant(cst.tree.script_kind);
    let scanner = FormattingScanner::new(cst.text, jsx, start, range.1);
    let mut formatter = Formatter {
        cst,
        options,
        request,
        range,
        scanner,
        errors: Errors { ranges: errors, index: 0 },
        previous_range: None,
        previous_parent: 0,
        previous_start_line: 0,
        previous_trivia_end: None,
        last_indented_line: None,
        indentation_on_last_line: -1,
        indentations: Vec::new(),
        edits: Vec::new(),
    };
    formatter.run(enclosing, initial, delta);
    formatter.edits
}

impl Formatter<'_, '_, '_> {
    fn run(&mut self, enclosing: NodeId, initial: i64, delta: i64) {
        self.scanner.advance();
        if self.scanner.is_on_token() {
            let start_line = self.cst.line(self.cst.start(enclosing));
            let undecorated = self.undecorated_line(enclosing, start_line);
            self.process_node(enclosing, enclosing, start_line, undecorated, initial, delta);
        }
        if let Some(remaining) = self.scanner.current_leading_trivia() {
            let indentation = if indenter::will_indent_child(self.cst, self.options, enclosing, None, false) {
                initial + self.options.indent_size
            } else {
                initial
            };
            self.indent_trivia(&remaining, indentation, true, &mut |this, item| {
                this.process_range(item, this.cst.line(item.pos), enclosing, enclosing, None);
                this.insert_indentation(item.pos, indentation, false);
            });
            if self.options.trim_trailing_whitespace != Some(false) {
                self.trim_remaining(&remaining);
            }
        }
        if let Some(previous) = self.previous_range {
            if self.scanner.token_full_start() >= self.range.1 {
                let token = if self.scanner.is_on_eof() {
                    Some(self.scanner.read_eof_token_range())
                } else if self.scanner.is_on_token() {
                    Some(self.scanner.read_token_info(self.cst, enclosing).token)
                } else {
                    None
                };
                if let Some(token) = token.filter(|t| Some(t.pos) == self.previous_trivia_end) {
                    let parent = self
                        .cst
                        .preceding_token(token.end, Some(enclosing), false)
                        .map(|t| self.cst.parent(t))
                        .filter(|&p| p != 0)
                        .unwrap_or(self.previous_parent);
                    let line = self.cst.line(token.pos);
                    self.process_pair(token, line, parent, previous, self.previous_start_line, self.previous_parent, parent, None);
                }
            }
        }
    }

    fn modifiers_of(&self, node: NodeId) -> &[NodeId] {
        if u::can_have_modifiers(self.cst.kind(node)) {
            self.cst.tree.elements(node, F::Modifiers)
        } else {
            &[]
        }
    }

    fn has_decorators(&self, node: NodeId) -> bool {
        u::has_syntactic_modifier(self.cst.tree, node, u::modifier::DECORATOR)
    }

    /// The line of `getNonDecoratorTokenPosOfNode`.
    fn undecorated_line(&self, node: NodeId, line: usize) -> usize {
        if !self.has_decorators(node) {
            return line;
        }
        let last = self.modifiers_of(node).iter().rev().copied().find(|&m| self.cst.kind(m) == k::DECORATOR);
        match last {
            Some(decorator) if !self.cst.is_missing(node) => self.cst.line(chars::skip_trivia(self.cst.text, self.cst.end(decorator))),
            _ => self.cst.line(self.cst.start(node)),
        }
    }

    // ---- indentation -------------------------------------------------------------------------

    fn new_indentation(&mut self, node: NodeId, node_start_line: usize, indentation: i64, delta: i64) -> usize {
        self.indentations.push(Indentation { node, node_start_line, indentation, delta });
        self.indentations.len() - 1
    }

    fn delta_of(&self, at: usize, child: NodeId) -> i64 {
        let own = self.indentations[at];
        if indenter::will_indent_child(self.cst, self.options, own.node, Some(child), true) {
            own.delta
        } else {
            0
        }
    }

    /// `getFirstNonDecoratorTokenOfNode`
    fn first_non_decorator_token(&self, node: NodeId) -> u16 {
        let modifiers = self.modifiers_of(node);
        if let Some(first) = modifiers.iter().position(|&m| self.cst.kind(m) == k::DECORATOR) {
            if let Some(&modifier) = modifiers[first..].iter().find(|&&m| crate::syntactic::is_modifier_kind(self.cst.kind(m))) {
                return self.cst.kind(modifier);
            }
        }
        let name_kind = |this: &Self| {
            let name = u::name_of_declaration(this.cst.tree, node);
            if name == 0 {
                0
            } else {
                this.cst.kind(name)
            }
        };
        match self.cst.kind(node) {
            k::CLASS_DECLARATION => k::CLASS_KEYWORD,
            k::INTERFACE_DECLARATION => k::INTERFACE_KEYWORD,
            k::FUNCTION_DECLARATION => k::FUNCTION_KEYWORD,
            k::ENUM_DECLARATION => k::ENUM_DECLARATION,
            k::GET_ACCESSOR => k::GET_KEYWORD,
            k::SET_ACCESSOR => k::SET_KEYWORD,
            k::METHOD_DECLARATION if self.cst.child(node, F::AsteriskToken) != 0 => k::ASTERISK_TOKEN,
            k::METHOD_DECLARATION | k::PROPERTY_DECLARATION | k::PARAMETER => name_kind(self),
            _ => 0,
        }
    }

    fn indentation_for_token(&self, at: usize, line: usize, kind: u16, container: NodeId, suppress: bool) -> i64 {
        let own = self.indentations[at];
        let add = !suppress
            && match kind {
                k::OPEN_BRACE_TOKEN
                | k::CLOSE_BRACE_TOKEN
                | k::CLOSE_PAREN_TOKEN
                | k::ELSE_KEYWORD
                | k::WHILE_KEYWORD
                | k::AT_TOKEN => false,
                _ => {
                    let excluded = match kind {
                        k::SLASH_TOKEN | k::GREATER_THAN_TOKEN => matches!(
                            self.cst.kind(container),
                            k::JSX_OPENING_ELEMENT | k::JSX_CLOSING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT
                        ),
                        k::OPEN_BRACKET_TOKEN | k::CLOSE_BRACKET_TOKEN => self.cst.kind(container) != k::MAPPED_TYPE,
                        _ => false,
                    };
                    !excluded
                        && own.node_start_line != line
                        && !(self.has_decorators(own.node) && kind == self.first_non_decorator_token(own.node))
                }
            };
        if add {
            own.indentation + self.delta_of(at, container)
        } else {
            own.indentation
        }
    }

    fn indentation_for_comment(&self, at: usize, kind: u16, token_indentation: i64, container: NodeId) -> i64 {
        let own = self.indentations[at];
        match kind {
            k::CLOSE_BRACE_TOKEN | k::CLOSE_BRACKET_TOKEN | k::CLOSE_PAREN_TOKEN => own.indentation + self.delta_of(at, container),
            _ => {
                if token_indentation != -1 {
                    token_indentation
                } else {
                    own.indentation
                }
            }
        }
    }

    fn recompute_indentation(&mut self, at: usize, line_added: bool, parent: NodeId) {
        let node = self.indentations[at].node;
        if indenter::should_indent_child(self.cst, self.options, parent, Some(node), false) {
            let indent = self.options.indent_size;
            let delta = if indenter::should_indent_child(self.cst, self.options, node, None, false) { indent } else { 0 };
            let own = &mut self.indentations[at];
            own.indentation += if line_added { indent } else { -indent };
            own.delta = delta;
        }
    }

    // ---- nodes -------------------------------------------------------------------------------

    fn process_node(&mut self, node: NodeId, context: NodeId, start_line: usize, undecorated_line: usize, indentation: i64, delta: i64) {
        if !overlaps(self.range, self.cst.start(node), self.cst.end(node)) {
            return;
        }
        let dynamic = self.new_indentation(node, start_line, indentation, delta);
        let mut frame = Frame { node, child_context: context };
        let fields: Vec<(F, u32)> =
            slots(self.cst.kind(node)).iter().copied().zip(self.cst.tree.slot_values(node).iter().copied()).collect();
        // The two JSDoc tags with their own child order are never formatted.
        for (field, value) in fields {
            if value == 0 {
                continue;
            }
            if value & LIST_BIT == 0 {
                self.process_child(&mut frame, value, -1, dynamic, start_line, undecorated_line, false, false);
            } else {
                self.process_list(&mut frame, field, value, start_line, dynamic);
            }
        }
        while self.scanner.is_on_token() && self.scanner.token_full_start() < self.range.1 {
            let info = self.scanner.read_token_info(self.cst, node);
            if info.token.end > self.cst.end(node).min(self.range.1) {
                break;
            }
            self.consume(&mut frame, info, node, dynamic, node, false);
        }
    }

    /// `computeIndentation`, as (indentation, delta).
    fn compute_indentation(
        &mut self,
        node: NodeId,
        start_line: usize,
        inherited: i64,
        parent: NodeId,
        dynamic: usize,
        parent_start_line: usize,
    ) -> (i64, i64) {
        let own = if indenter::should_indent_child(self.cst, self.options, node, None, false) { self.options.indent_size } else { 0 };
        let parent_indentation = self.indentations[dynamic].indentation;
        if parent_start_line == start_line {
            let indentation =
                if Some(start_line) == self.last_indented_line { self.indentation_on_last_line } else { parent_indentation };
            (indentation, self.options.indent_size.min(self.delta_of(dynamic, node) + own))
        } else if inherited == -1 {
            if self.cst.kind(node) == k::OPEN_PAREN_TOKEN && Some(start_line) == self.last_indented_line {
                (self.indentation_on_last_line, self.delta_of(dynamic, node))
            } else if indenter::on_same_line_as_else(self.cst, parent, node, start_line)
                || indenter::unindented_branch(self.cst, parent, node, start_line)
                || indenter::same_line_as_previous_argument(self.cst, parent, node, start_line)
            {
                (parent_indentation, own)
            } else {
                (parent_indentation + self.delta_of(dynamic, node), own)
            }
        } else {
            (inherited, own)
        }
    }

    /// `isGrammarError`
    fn is_grammar_error(&self, parent: NodeId, child: NodeId) -> bool {
        let is = |field: F| self.cst.child(parent, field) == child;
        let element = |field: F, test: fn(u16) -> bool| {
            self.cst.tree.elements(parent, field).contains(&child) && test(self.cst.kind(child))
        };
        let modifier_like: fn(u16) -> bool = |kind| kind == k::DECORATOR || crate::syntactic::is_modifier_kind(kind);
        let type_parameter: fn(u16) -> bool = |kind| kind == k::TYPE_PARAMETER;
        match self.cst.kind(parent) {
            k::TYPE_PARAMETER => is(F::Expression),
            k::PROPERTY_SIGNATURE => is(F::Initializer),
            k::PROPERTY_DECLARATION => {
                is(F::QuestionToken) && self.cst.tree.elements(parent, F::Modifiers).iter().any(|&m| self.cst.kind(m) == k::ACCESSOR_KEYWORD)
            }
            k::PROPERTY_ASSIGNMENT => is(F::QuestionToken) || is(F::ExclamationToken) || element(F::Modifiers, modifier_like),
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                is(F::EqualsToken) || is(F::QuestionToken) || is(F::ExclamationToken) || element(F::Modifiers, modifier_like)
            }
            k::METHOD_DECLARATION => is(F::ExclamationToken),
            k::CONSTRUCTOR | k::SET_ACCESSOR => is(F::Type) || element(F::TypeParameters, type_parameter),
            k::GET_ACCESSOR => element(F::TypeParameters, type_parameter),
            k::NAMESPACE_EXPORT_DECLARATION => element(F::Modifiers, modifier_like),
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_child(
        &mut self,
        frame: &mut Frame,
        child: NodeId,
        mut inherited: i64,
        dynamic: usize,
        parent_start_line: usize,
        undecorated_parent_line: usize,
        is_list_item: bool,
        is_first_item: bool,
    ) -> i64 {
        let node = frame.node;
        if self.cst.is_missing(child) || self.is_grammar_error(node, child) {
            return inherited;
        }
        let child_start = self.cst.start(child);
        let child_line = self.cst.line(child_start);
        let undecorated = self.undecorated_line(child, child_line);
        let mut amount = -1;
        if is_list_item && contains(self.range, self.cst.pos(node), self.cst.end(node)) {
            amount = self.list_item_indentation(child_start, self.cst.end(child), parent_start_line, inherited);
            if amount != -1 {
                inherited = amount;
            }
        }
        let (pos, end) = (self.cst.pos(child), self.cst.end(child));
        if !overlaps(self.range, pos, end) {
            if end < self.range.0 {
                self.scanner.skip_to_end_of(end);
            }
            return inherited;
        }
        if end == pos {
            return inherited;
        }
        while self.scanner.is_on_token() && self.scanner.token_full_start() < self.range.1 {
            let info = self.scanner.read_token_info(self.cst, node);
            if info.token.end > self.range.1 {
                return inherited;
            }
            if info.token.end > child_start {
                if info.token.pos > child_start {
                    self.scanner.skip_to_start_of(pos);
                }
                break;
            }
            self.consume(frame, info, node, dynamic, node, false);
        }
        if !self.scanner.is_on_token() || self.scanner.token_full_start() >= self.range.1 {
            return inherited;
        }
        if self.cst.is_token(child) {
            let info = self.scanner.read_token_info(self.cst, child);
            if self.cst.kind(child) != k::JSX_TEXT {
                self.consume(frame, info, node, dynamic, child, false);
                return inherited;
            }
        }
        let effective = if self.cst.kind(child) == k::DECORATOR { child_line } else { undecorated_parent_line };
        let (indentation, delta) = self.compute_indentation(child, child_line, amount, node, dynamic, effective);
        self.process_node(child, frame.child_context, child_line, undecorated, indentation, delta);
        frame.child_context = node;
        if is_first_item && self.cst.kind(node) == k::ARRAY_LITERAL_EXPRESSION && inherited == -1 {
            inherited = indentation;
        }
        inherited
    }

    /// `tryComputeIndentationForListItem`
    fn list_item_indentation(&self, start: usize, end: usize, parent_line: usize, inherited: i64) -> i64 {
        // `rangeOverlapsWithStartEnd` or `rangeContainsStartEnd`
        if overlaps(self.range, start, end) || contains(self.range, start, end) {
            if inherited != -1 {
                return inherited;
            }
        } else {
            let line = self.cst.line(start);
            let column = indenter::first_column(self.cst, self.cst.line_start_of(start), start, self.options);
            if line != parent_line || start as i64 == column {
                return indenter::base_indentation(self.options).max(column);
            }
        }
        -1
    }

    /// `getOpenTokenForList`, or 0.
    fn open_token(&self, node: NodeId, field: F) -> u16 {
        match self.cst.kind(node) {
            k::CONSTRUCTOR
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::ARROW_FUNCTION
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR => match field {
                F::TypeParameters => k::LESS_THAN_TOKEN,
                F::Parameters => k::OPEN_PAREN_TOKEN,
                _ => 0,
            },
            k::CALL_EXPRESSION | k::NEW_EXPRESSION => match field {
                F::TypeArguments => k::LESS_THAN_TOKEN,
                F::Arguments => k::OPEN_PAREN_TOKEN,
                _ => 0,
            },
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => {
                if field == F::TypeParameters {
                    k::LESS_THAN_TOKEN
                } else {
                    0
                }
            }
            k::TYPE_REFERENCE | k::TAGGED_TEMPLATE_EXPRESSION | k::TYPE_QUERY | k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::IMPORT_TYPE => {
                if field == F::TypeArguments {
                    k::LESS_THAN_TOKEN
                } else {
                    0
                }
            }
            k::TYPE_LITERAL => k::OPEN_BRACE_TOKEN,
            _ => 0,
        }
    }

    fn process_list(&mut self, frame: &mut Frame, field: F, slot: u32, parent_start_line: usize, parent_dynamic: usize) {
        let parent = frame.node;
        let list = self.cst.tree.list_of(slot);
        let (pos, end, nodes) = (list.pos.max(0) as usize, list.end.max(0) as usize, list.nodes.clone());
        let open = self.open_token(parent, field);
        let mut dynamic = parent_dynamic;
        let mut start_line = parent_start_line;
        if !overlaps(self.range, pos, end) {
            if end < self.range.0 {
                self.scanner.skip_to_end_of(end);
            }
            return;
        }
        if open != 0 {
            while self.scanner.is_on_token() && self.scanner.token_full_start() < self.range.1 {
                let info = self.scanner.read_token_info(self.cst, parent);
                if info.token.end > pos {
                    break;
                } else if info.token.kind == open {
                    let token_pos = info.token.pos;
                    start_line = self.cst.line(token_pos);
                    self.consume(frame, info, parent, parent_dynamic, parent, false);
                    let indentation = if self.indentation_on_last_line != -1 {
                        self.indentation_on_last_line
                    } else {
                        indenter::first_column(self.cst, self.cst.line_start_of(token_pos), token_pos, self.options)
                    };
                    dynamic = self.new_indentation(parent, parent_start_line, indentation, self.options.indent_size);
                } else {
                    self.consume(frame, info, parent, parent_dynamic, parent, false);
                }
            }
        }
        let mut inherited = -1;
        for (i, &child) in nodes.iter().enumerate() {
            inherited = self.process_child(frame, child, inherited, dynamic, start_line, start_line, true, i == 0);
        }
        let close = match open {
            k::OPEN_PAREN_TOKEN => k::CLOSE_PAREN_TOKEN,
            k::LESS_THAN_TOKEN => k::GREATER_THAN_TOKEN,
            k::OPEN_BRACE_TOKEN => k::CLOSE_BRACE_TOKEN,
            _ => 0,
        };
        if close != 0 && self.scanner.is_on_token() && self.scanner.token_full_start() < self.range.1 {
            let mut info = Some(self.scanner.read_token_info(self.cst, parent));
            if info.as_ref().is_some_and(|i| i.token.kind == k::COMMA_TOKEN) {
                let comma = info.take().expect("comma");
                self.consume(frame, comma, parent, dynamic, parent, false);
                if self.scanner.is_on_token() {
                    info = Some(self.scanner.read_token_info(self.cst, parent));
                }
            }
            if let Some(info) = info {
                if info.token.kind == close && contains((self.cst.pos(parent), self.cst.end(parent)), info.token.pos, info.token.end) {
                    self.consume(frame, info, parent, dynamic, parent, true);
                }
            }
        }
    }

    fn consume(&mut self, frame: &mut Frame, info: TokenInfo, parent: NodeId, dynamic: usize, container: NodeId, is_list_end: bool) {
        let last_was_new_line = self.scanner.last_trailing_trivia_was_new_line();
        let mut indent_token = false;
        if let Some(leading) = &info.leading {
            self.process_trivia(leading, parent, frame.child_context, dynamic);
        }
        let mut action = NONE;
        let token = info.token;
        let in_range = contains(self.range, token.pos, token.end);
        let token_line = self.cst.line(token.pos);
        if in_range {
            let has_error = self.errors.contains(token);
            let saved = self.previous_range;
            action = self.process_range(token, token_line, parent, frame.child_context, Some(dynamic));
            if !has_error {
                if action == NONE {
                    let previous_end_line = saved.map(|r| self.cst.line(r.end));
                    indent_token = last_was_new_line && Some(token_line) != previous_end_line;
                } else {
                    indent_token = action == LINE_ADDED;
                }
            }
        }
        if let Some(trailing) = &info.trailing {
            self.previous_trivia_end = trailing.last().map(|t| t.end);
            self.process_trivia(trailing, parent, frame.child_context, dynamic);
        }
        if indent_token {
            let token_indentation = if in_range && !self.errors.contains(token) {
                self.indentation_for_token(dynamic, token_line, token.kind, container, is_list_end)
            } else {
                -1
            };
            let mut indent_next = true;
            if let Some(leading) = &info.leading {
                let comment = self.indentation_for_comment(dynamic, token.kind, token_indentation, container);
                indent_next = self.indent_trivia(leading, comment, indent_next, &mut |this, item| {
                    this.insert_indentation(item.pos, comment, false);
                });
            }
            if token_indentation != -1 && indent_next {
                self.insert_indentation(token.pos, token_indentation, action == LINE_ADDED);
                self.last_indented_line = Some(token_line);
                self.indentation_on_last_line = token_indentation;
            }
        }
        self.scanner.advance();
        frame.child_context = parent;
    }

    // ---- trivia and pairs --------------------------------------------------------------------

    fn indent_trivia(
        &mut self,
        trivia: &[Range],
        comment_indentation: i64,
        mut indent_next: bool,
        single_line: &mut dyn FnMut(&mut Self, Range),
    ) -> bool {
        for &item in trivia {
            let in_range = contains(self.range, item.pos, item.end);
            match item.kind {
                k::MULTI_LINE_COMMENT_TRIVIA => {
                    if in_range {
                        self.indent_multiline_comment(item, comment_indentation, !indent_next);
                    }
                    indent_next = false;
                }
                k::SINGLE_LINE_COMMENT_TRIVIA => {
                    if indent_next && in_range {
                        single_line(self, item);
                    }
                    indent_next = false;
                }
                k::NEW_LINE_TRIVIA => indent_next = true,
                _ => {}
            }
        }
        indent_next
    }

    fn process_trivia(&mut self, trivia: &[Range], parent: NodeId, context: NodeId, dynamic: usize) {
        for &item in trivia {
            if is_comment(item.kind) && contains(self.range, item.pos, item.end) {
                let line = self.cst.line(item.pos);
                self.process_range(item, line, parent, context, Some(dynamic));
            }
        }
    }

    fn process_range(&mut self, range: Range, start_line: usize, parent: NodeId, context: NodeId, dynamic: Option<usize>) -> u8 {
        let has_error = self.errors.contains(range);
        let mut action = NONE;
        if !has_error {
            match self.previous_range {
                None => {
                    let original = self.cst.line(self.range.0);
                    self.trim_lines(original, start_line, None);
                }
                Some(previous) => {
                    action = self.process_pair(
                        range,
                        start_line,
                        parent,
                        previous,
                        self.previous_start_line,
                        self.previous_parent,
                        context,
                        dynamic,
                    );
                }
            }
        }
        self.previous_range = Some(range);
        self.previous_trivia_end = Some(range.end);
        self.previous_parent = parent;
        self.previous_start_line = start_line;
        action
    }

    #[allow(clippy::too_many_arguments)]
    fn process_pair(
        &mut self,
        current: Range,
        current_line: usize,
        current_parent: NodeId,
        previous: Range,
        previous_line: usize,
        previous_parent: NodeId,
        context_node: NodeId,
        dynamic: Option<usize>,
    ) -> u8 {
        let matched = {
            let mut context = Context::new(
                self.cst,
                self.options,
                self.request,
                previous,
                previous_parent,
                current,
                current_parent,
                context_node,
            );
            RulesMap::get().matching(&mut context)
        };
        let mut trim = self.options.trim_trailing_whitespace != Some(false);
        let mut action = NONE;
        if matched.is_empty() {
            trim = trim && current.kind != k::END_OF_FILE_TOKEN;
        } else {
            for rule in matched.into_iter().rev() {
                action = self.apply(rule, previous, previous_line, current, current_line);
                if let Some(dynamic) = dynamic {
                    if (action == LINE_ADDED || action == LINE_REMOVED) && self.cst.start(current_parent) == current.pos {
                        self.recompute_indentation(dynamic, action == LINE_ADDED, context_node);
                    }
                }
                trim = trim && rule.action & rules::DELETE_SPACE == 0 && rule.flags != rules::CAN_DELETE_NEW_LINES;
            }
        }
        if current_line != previous_line && trim {
            self.trim_lines(previous_line, current_line, Some(previous));
        }
        action
    }

    fn apply(&mut self, rule: &Rule, previous: Range, previous_line: usize, current: Range, current_line: usize) -> u8 {
        let later = current_line != previous_line;
        match rule.action {
            rules::STOP_PROCESSING_SPACE_ACTIONS => return NONE,
            rules::DELETE_SPACE => {
                if previous.end != current.pos {
                    self.delete(previous.end, current.pos - previous.end);
                    return if later { LINE_REMOVED } else { NONE };
                }
            }
            rules::DELETE_TOKEN => self.delete(previous.pos, previous.end - previous.pos),
            rules::INSERT_NEW_LINE => {
                if rule.flags != rules::CAN_DELETE_NEW_LINES && previous_line != current_line {
                    return NONE;
                }
                if current_line as i64 - previous_line as i64 != 1 {
                    let new_line = self.options.new_line();
                    self.replace(previous.end, current.pos - previous.end, new_line);
                    return if later { NONE } else { LINE_ADDED };
                }
            }
            rules::INSERT_SPACE => {
                if rule.flags != rules::CAN_DELETE_NEW_LINES && previous_line != current_line {
                    return NONE;
                }
                if current.pos as i64 - previous.end as i64 != 1 || self.cst.text.get(previous.end) != Some(&32) {
                    self.replace(previous.end, current.pos - previous.end, vec![32]);
                    return if later { LINE_REMOVED } else { NONE };
                }
            }
            rules::INSERT_TRAILING_SEMICOLON => self.edits.push(Edit { start: previous.end, length: 0, new_text: vec![u16::from(b';')] }),
            _ => {}
        }
        NONE
    }

    // ---- edits -------------------------------------------------------------------------------

    fn delete(&mut self, start: usize, length: usize) {
        if length != 0 {
            self.edits.push(Edit { start, length, new_text: Vec::new() });
        }
    }

    fn replace(&mut self, start: usize, length: usize, new_text: Vec<u16>) {
        if length != 0 || !new_text.is_empty() {
            self.edits.push(Edit { start, length, new_text });
        }
    }

    /// `getIndentationString`. A negative indentation, which a removed line can leave, still gives
    /// the spaces of the remainder when tabs are written.
    fn indentation_string(&self, indentation: i64) -> Vec<u16> {
        let repeat = |unit: u16, count: i64| vec![unit; usize::try_from(count).unwrap_or(0)];
        if !self.options.convert_tabs_to_spaces {
            let tab = self.options.tab_size.max(1);
            let tabs = indentation.div_euclid(tab);
            let mut out = repeat(9, tabs);
            out.extend(repeat(32, indentation - tabs * tab));
            out
        } else {
            let size = self.options.indent_size.max(1);
            let mut out = repeat(32, size * indentation.div_euclid(size));
            out.extend(repeat(32, indentation % size));
            out
        }
    }

    fn insert_indentation(&mut self, pos: usize, indentation: i64, line_added: bool) {
        let text = self.indentation_string(indentation);
        if line_added {
            self.replace(pos, 0, text);
        } else {
            let line = self.cst.line(pos);
            let line_start = self.cst.line_start(line);
            let character = pos - line_start;
            // `characterToColumn`
            let mut column = 0;
            for i in 0..character {
                if self.cst.text[line_start + i] == 9 {
                    column += self.options.tab_size - column % self.options.tab_size;
                } else {
                    column += 1;
                }
            }
            let end = (line_start + text.len()).min(self.cst.text.len());
            if indentation != column || text[..] != self.cst.text[line_start..end] {
                self.replace(line_start, character, text);
            }
        }
    }

    fn indent_multiline_comment(&mut self, comment: Range, indentation: i64, first_line_indented: bool) {
        let mut start_line = self.cst.line(comment.pos);
        let end_line = self.cst.line(comment.end);
        if start_line == end_line {
            if !first_line_indented {
                self.insert_indentation(comment.pos, indentation, false);
            }
            return;
        }
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let mut start = comment.pos;
        for line in start_line..end_line {
            parts.push((start, self.cst.end_line_position(line).max(0) as usize));
            start = self.cst.line_start(line + 1);
        }
        parts.push((start, comment.end));
        let first_line_start = self.cst.line_start(start_line);
        let first = indenter::first_non_white_space(self.cst, first_line_start, parts[0].0, self.options);
        let mut index = 0;
        if first_line_indented {
            index = 1;
            start_line += 1;
        }
        let delta = indentation - first.0;
        for (i, &(part_start, part_end)) in parts.iter().enumerate().skip(index) {
            let line_start = self.cst.line_start(start_line);
            let (column, character) = if i == 0 {
                first
            } else {
                indenter::first_non_white_space(self.cst, part_start, part_end, self.options)
            };
            let new_indentation = column + delta;
            if new_indentation > 0 {
                let text = self.indentation_string(new_indentation);
                self.replace(line_start, character, text);
            } else {
                self.delete(line_start, character);
            }
            start_line += 1;
        }
    }

    fn trim_lines(&mut self, from: usize, to: usize, range: Option<Range>) {
        for line in from..to {
            let start = self.cst.line_start(line);
            let end = self.cst.end_line_position(line);
            if let Some(range) = range {
                if (is_comment(range.kind) || is_string_regex_or_template(range.kind))
                    && range.pos as isize <= end
                    && range.end as isize > end
                {
                    continue;
                }
            }
            // `getTrailingWhitespaceStartPosition`
            let mut pos = end;
            while pos >= start as isize && is_white_space_single_line(i32::from(self.cst.text[pos as usize])) {
                pos -= 1;
            }
            if pos != end {
                let whitespace = (pos + 1) as usize;
                self.delete(whitespace, (end + 1) as usize - whitespace);
            }
        }
    }

    fn trim_remaining(&mut self, trivia: &[Range]) {
        let mut start = self.previous_range.map_or(self.range.0, |r| r.end);
        for item in trivia {
            if is_comment(item.kind) {
                if start < item.pos {
                    self.trim_positions(start, item.pos - 1);
                }
                start = item.end + 1;
            }
        }
        if start < self.range.1 {
            self.trim_positions(start, self.range.1);
        }
    }

    fn trim_positions(&mut self, start: usize, end: usize) {
        let (first, last) = (self.cst.line(start), self.cst.line(end));
        self.trim_lines(first, last + 1, self.previous_range);
    }
}
