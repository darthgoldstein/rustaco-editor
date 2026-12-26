//! The parts of `smartIndenter.ts` the formatter uses.

use rustaco_ts_syntax::ast::{flags, NodeId, LIST_BIT};
use rustaco_ts_syntax::chars::is_white_space_single_line;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::Settings;
use crate::cst::Cst;

/// A node array and the field that holds it.
pub struct List {
    pub pos: usize,
    pub end: usize,
    pub nodes: Vec<NodeId>,
}

fn list(cst: &Cst, node: NodeId, field: F) -> Option<List> {
    let slot = cst.tree.slot(node, field);
    (slot & LIST_BIT != 0).then(|| {
        let list = cst.tree.list_of(slot);
        List { pos: list.pos.max(0) as usize, end: list.end.max(0) as usize, nodes: list.nodes.clone() }
    })
}

/// (column, character) of the first unit that is not a space or tab.
pub fn first_non_white_space(cst: &Cst, start: usize, end: usize, options: &Settings) -> (i64, usize) {
    let (mut column, mut character) = (0, 0);
    let mut pos = start;
    while pos < end {
        let c = cst.text.get(pos).copied().unwrap_or(0);
        if !is_white_space_single_line(i32::from(c)) {
            break;
        }
        if c == 9 {
            column += options.tab_size + column % options.tab_size;
        } else {
            column += 1;
        }
        character += 1;
        pos += 1;
    }
    (column, character)
}

pub fn first_column(cst: &Cst, start: usize, end: usize, options: &Settings) -> i64 {
    first_non_white_space(cst, start, end, options).0
}

pub fn base_indentation(options: &Settings) -> i64 {
    options.base_indent_size.unwrap_or(0)
}

/// The column of the first non-blank of the line of `position`, looking no further than it.
fn column_of_line_at(cst: &Cst, position: usize, options: &Settings) -> i64 {
    first_column(cst, cst.line_start_of(position), position, options)
}

fn start_line(cst: &Cst, node: NodeId) -> usize {
    cst.line(cst.start(node))
}

/// `getListByRange`
fn list_by_range(cst: &mut Cst, start: usize, end: usize, node: NodeId) -> Option<List> {
    let fields: &[F] = match cst.kind(node) {
        k::TYPE_REFERENCE => &[F::TypeArguments],
        k::OBJECT_LITERAL_EXPRESSION => &[F::Properties],
        k::ARRAY_LITERAL_EXPRESSION => &[F::Elements],
        k::TYPE_LITERAL => &[F::Members],
        k::FUNCTION_DECLARATION
        | k::FUNCTION_EXPRESSION
        | k::ARROW_FUNCTION
        | k::METHOD_DECLARATION
        | k::METHOD_SIGNATURE
        | k::CALL_SIGNATURE
        | k::CONSTRUCTOR
        | k::CONSTRUCTOR_TYPE
        | k::CONSTRUCT_SIGNATURE => &[F::TypeParameters, F::Parameters],
        k::GET_ACCESSOR => &[F::Parameters],
        k::CLASS_DECLARATION
        | k::CLASS_EXPRESSION
        | k::INTERFACE_DECLARATION
        | k::TYPE_ALIAS_DECLARATION
        | k::JS_DOC_TEMPLATE_TAG => &[F::TypeParameters],
        k::NEW_EXPRESSION | k::CALL_EXPRESSION => &[F::TypeArguments, F::Arguments],
        k::VARIABLE_DECLARATION_LIST => &[F::Declarations],
        k::NAMED_IMPORTS | k::NAMED_EXPORTS | k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => &[F::Elements],
        _ => &[],
    };
    for &field in fields {
        let Some(found) = list(cst, node, field) else { continue };
        // `getVisualListRange`
        let children = cst.children(node);
        let (mut from, mut to) = (found.pos, found.end);
        for i in 1..children.len().saturating_sub(1) {
            if cst.pos(children[i]) == found.pos && cst.end(children[i]) == found.end {
                from = cst.end(children[i - 1]);
                to = cst.start(children[i + 1]);
                break;
            }
        }
        if from <= start && to >= end {
            return Some(found);
        }
    }
    None
}

fn containing_list(cst: &mut Cst, node: NodeId) -> Option<List> {
    let parent = cst.parent(node);
    if parent == 0 {
        return None;
    }
    let (start, end) = (cst.start(node), cst.end(node));
    list_by_range(cst, start, end, parent)
}

/// `findColumnForFirstNonWhitespaceCharacterInLine` of the line and character of `position`.
fn column_in_line(cst: &Cst, position: usize, options: &Settings) -> i64 {
    column_of_line_at(cst, position, options)
}

fn derive_from_list(cst: &Cst, list: &[NodeId], index: usize, options: &Settings) -> i64 {
    let mut position = cst.start(list[index]);
    for &node in list[..index].iter().rev() {
        if cst.kind(node) == k::COMMA_TOKEN {
            continue;
        }
        if cst.line(cst.end(node)) != cst.line(position) {
            return column_in_line(cst, position, options);
        }
        position = cst.start(node);
    }
    -1
}

fn actual_for_list_item(cst: &mut Cst, node: NodeId, options: &Settings, list_indents_child: bool) -> i64 {
    let parent = cst.parent(node);
    if parent != 0 && cst.kind(parent) == k::VARIABLE_DECLARATION_LIST {
        return -1;
    }
    let Some(list) = containing_list(cst, node) else { return -1 };
    if let Some(index) = list.nodes.iter().position(|&n| n == node) {
        let result = derive_from_list(cst, &list.nodes, index, options);
        if result != -1 {
            return result;
        }
    }
    column_in_line(cst, list.pos, options) + if list_indents_child { options.indent_size } else { 0 }
}

/// `getIndentationForNode`
pub fn indentation_for_node(cst: &mut Cst, node: NodeId, ignore: (usize, usize), options: &Settings) -> i64 {
    let mut current = node;
    let mut current_start = cst.start(node);
    let mut delta = 0;
    let mut parent = cst.parent(current);
    while parent != 0 {
        let start = cst.start(current);
        let use_actual = start < ignore.0 || start > ignore.1;
        let containing_start = match containing_list(cst, current) {
            Some(list) => list.pos,
            None => cst.start(parent),
        };
        let current_line = cst.line(current_start);
        let share_line = cst.line(containing_start) == current_line || on_same_line_as_else(cst, parent, current, current_line);
        if use_actual {
            let indents_child = containing_list(cst, current)
                .and_then(|list| list.nodes.first().copied())
                .is_some_and(|first| start_line(cst, first) > cst.line(containing_start));
            let actual = actual_for_list_item(cst, current, options, indents_child);
            if actual != -1 {
                return actual + delta;
            }
            // `getActualIndentationForNode`
            let declares = u::is_declaration(cst.tree, current) || is_statement_but_not_declaration(cst, current);
            if declares && (cst.kind(parent) == k::SOURCE_FILE || !share_line) {
                let actual = column_in_line(cst, current_start, options);
                if actual != -1 {
                    return actual + delta;
                }
            }
        }
        if should_indent_child(cst, options, parent, Some(current), false) && !share_line {
            delta += options.indent_size;
        }
        let use_true_start = argument_overlaps_called(cst, parent, current, cst.line(current_start));
        current = parent;
        parent = cst.parent(current);
        current_start = if use_true_start { cst.start(current) } else { containing_start };
    }
    delta + base_indentation(options)
}

fn is_statement_but_not_declaration(cst: &Cst, node: NodeId) -> bool {
    u::is_statement_kind_but_not_declaration(cst.kind(node))
}

fn argument_overlaps_called(cst: &Cst, parent: NodeId, child: NodeId, child_line: usize) -> bool {
    if cst.kind(parent) != k::CALL_EXPRESSION || !cst.tree.elements(parent, F::Arguments).contains(&child) {
        return false;
    }
    cst.line(cst.end(cst.child(parent, F::Expression))) == child_line
}

/// `childStartsOnTheSameLineWithElseInIfStatement`
pub fn on_same_line_as_else(cst: &mut Cst, parent: NodeId, child: NodeId, child_line: usize) -> bool {
    if cst.kind(parent) == k::IF_STATEMENT && cst.child(parent, F::ElseStatement) == child {
        if let Some(keyword) = cst.child_of_kind(parent, k::ELSE_KEYWORD) {
            return start_line(cst, keyword) == child_line;
        }
    }
    false
}

/// `childIsUnindentedBranchOfConditionalExpression`
pub fn unindented_branch(cst: &Cst, parent: NodeId, child: NodeId, child_line: usize) -> bool {
    if cst.kind(parent) != k::CONDITIONAL_EXPRESSION {
        return false;
    }
    let (when_true, when_false) = (cst.child(parent, F::WhenTrue), cst.child(parent, F::WhenFalse));
    if child != when_true && child != when_false {
        return false;
    }
    let condition_end = cst.line(cst.end(cst.child(parent, F::Condition)));
    if child == when_true {
        child_line == condition_end
    } else {
        let true_start = start_line(cst, when_true);
        let true_end = cst.line(cst.end(when_true));
        condition_end == true_start && true_end == child_line
    }
}

/// `argumentStartsOnSameLineAsPreviousArgument`
pub fn same_line_as_previous_argument(cst: &Cst, parent: NodeId, child: NodeId, child_line: usize) -> bool {
    if !matches!(cst.kind(parent), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
        return false;
    }
    let arguments = cst.tree.elements(parent, F::Arguments);
    let pos = cst.pos(child);
    let Some(index) = arguments.iter().position(|&a| cst.pos(a) == pos) else { return false };
    index != 0 && cst.line(cst.end(arguments[index - 1])) == child_line
}

fn range_on_one_line(cst: &Cst, node: NodeId) -> bool {
    cst.line(cst.skip_trivia(cst.pos(node))) == cst.line(cst.end(node))
}

/// `nodeWillIndentChild`, always with the source file.
pub fn will_indent_child(cst: &Cst, options: &Settings, parent: NodeId, child: Option<NodeId>, by_default: bool) -> bool {
    let child_kind = child.map_or(0, |c| cst.kind(c));
    let parent_kind = cst.kind(parent);
    match parent_kind {
        k::EXPRESSION_STATEMENT
        | k::CLASS_DECLARATION
        | k::CLASS_EXPRESSION
        | k::INTERFACE_DECLARATION
        | k::ENUM_DECLARATION
        | k::TYPE_ALIAS_DECLARATION
        | k::ARRAY_LITERAL_EXPRESSION
        | k::BLOCK
        | k::MODULE_BLOCK
        | k::OBJECT_LITERAL_EXPRESSION
        | k::TYPE_LITERAL
        | k::MAPPED_TYPE
        | k::TUPLE_TYPE
        | k::PARENTHESIZED_EXPRESSION
        | k::PROPERTY_ACCESS_EXPRESSION
        | k::CALL_EXPRESSION
        | k::NEW_EXPRESSION
        | k::VARIABLE_STATEMENT
        | k::EXPORT_ASSIGNMENT
        | k::RETURN_STATEMENT
        | k::CONDITIONAL_EXPRESSION
        | k::ARRAY_BINDING_PATTERN
        | k::OBJECT_BINDING_PATTERN
        | k::JSX_OPENING_ELEMENT
        | k::JSX_OPENING_FRAGMENT
        | k::JSX_SELF_CLOSING_ELEMENT
        | k::JSX_EXPRESSION
        | k::METHOD_SIGNATURE
        | k::CALL_SIGNATURE
        | k::CONSTRUCT_SIGNATURE
        | k::PARAMETER
        | k::FUNCTION_TYPE
        | k::CONSTRUCTOR_TYPE
        | k::PARENTHESIZED_TYPE
        | k::TAGGED_TEMPLATE_EXPRESSION
        | k::AWAIT_EXPRESSION
        | k::NAMED_EXPORTS
        | k::NAMED_IMPORTS
        | k::EXPORT_SPECIFIER
        | k::IMPORT_SPECIFIER
        | k::PROPERTY_DECLARATION
        | k::CASE_CLAUSE
        | k::DEFAULT_CLAUSE => true,
        k::CASE_BLOCK => options.indent_switch_case.unwrap_or(true),
        k::VARIABLE_DECLARATION | k::PROPERTY_ASSIGNMENT | k::BINARY_EXPRESSION => {
            if options.indent_multi_line_object_literal_beginning_on_blank_line != Some(true) && child_kind == k::OBJECT_LITERAL_EXPRESSION
            {
                return range_on_one_line(cst, child.expect("child"));
            }
            if parent_kind == k::BINARY_EXPRESSION && child_kind == k::JSX_ELEMENT {
                let parent_line = cst.line(cst.skip_trivia(cst.pos(parent)));
                let child_line = cst.line(cst.skip_trivia(cst.pos(child.expect("child"))));
                return parent_line != child_line;
            }
            if parent_kind != k::BINARY_EXPRESSION {
                return true;
            }
            by_default
        }
        k::DO_STATEMENT
        | k::WHILE_STATEMENT
        | k::FOR_IN_STATEMENT
        | k::FOR_OF_STATEMENT
        | k::FOR_STATEMENT
        | k::IF_STATEMENT
        | k::FUNCTION_DECLARATION
        | k::FUNCTION_EXPRESSION
        | k::METHOD_DECLARATION
        | k::CONSTRUCTOR
        | k::GET_ACCESSOR
        | k::SET_ACCESSOR => child_kind != k::BLOCK,
        k::ARROW_FUNCTION => {
            if child_kind == k::PARENTHESIZED_EXPRESSION {
                return range_on_one_line(cst, child.expect("child"));
            }
            child_kind != k::BLOCK
        }
        k::EXPORT_DECLARATION => child_kind != k::NAMED_EXPORTS,
        k::IMPORT_DECLARATION => {
            child_kind != k::IMPORT_CLAUSE || {
                let bindings = cst.child(child.expect("child"), F::NamedBindings);
                bindings != 0 && cst.kind(bindings) != k::NAMED_IMPORTS
            }
        }
        k::JSX_ELEMENT => child_kind != k::JSX_CLOSING_ELEMENT,
        k::JSX_FRAGMENT => child_kind != k::JSX_CLOSING_FRAGMENT,
        k::INTERSECTION_TYPE | k::UNION_TYPE | k::SATISFIES_EXPRESSION => {
            !matches!(child_kind, k::TYPE_LITERAL | k::TUPLE_TYPE | k::MAPPED_TYPE) && by_default
        }
        k::TRY_STATEMENT => child_kind != k::BLOCK && by_default,
        _ => by_default,
    }
}

/// `shouldIndentChildNode`
pub fn should_indent_child(cst: &Cst, options: &Settings, parent: NodeId, child: Option<NodeId>, is_next_child: bool) -> bool {
    will_indent_child(cst, options, parent, child, false)
        && !(is_next_child
            && child.is_some_and(|child| {
                matches!(cst.kind(child), k::RETURN_STATEMENT | k::THROW_STATEMENT | k::CONTINUE_STATEMENT | k::BREAK_STATEMENT)
                    && cst.kind(parent) != k::BLOCK
            }))
}

// Keeps the flag names of `token_pos_of_node` next to their use.
const _: u32 = flags::JSDOC;
