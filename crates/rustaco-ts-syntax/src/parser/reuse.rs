//! `IncrementalParser.createSyntaxCursor` and `currentNode`, for the one place a full parse uses
//! them: `reparseTopLevelAwait` takes unaffected nodes from the first parse. Looking a node up
//! also marks the flags of what was looked at, which the tree keeps.

use super::lists::*;
use super::Parser;
use crate::ast::{flags, NodeId, LIST_BIT};
use crate::kind as k;
use crate::schema::F;

/// `NodeFlags.ContextFlags`
const CONTEXT_FLAGS: u32 = flags::DISALLOW_IN_CONTEXT
    | flags::YIELD_CONTEXT
    | flags::DECORATOR_CONTEXT
    | flags::AWAIT_CONTEXT
    | flags::DISALLOW_CONDITIONAL_TYPES_CONTEXT
    | flags::JAVASCRIPT_FILE
    | flags::AMBIENT
    | flags::IN_WITH_STATEMENT;

/// `NodeFlags.ThisNodeOrAnySubNodesHasError` and `NodeFlags.HasAggregatedChildData`
const ANY_ERROR: u32 = 1 << 20;
const AGGREGATED: u32 = 1 << 21;

pub(super) struct SyntaxCursor {
    root: NodeId,
    /// The node array `current` is in, and its index there.
    array: u32,
    index: usize,
    current: NodeId,
    last_queried_position: usize,
}

fn is_reusable_context(context: u32) -> bool {
    [
        CLASS_MEMBERS,
        SWITCH_CLAUSES,
        SOURCE_ELEMENTS,
        BLOCK_STATEMENTS,
        SWITCH_CLAUSE_STATEMENTS,
        ENUM_MEMBERS,
        TYPE_MEMBERS,
        VARIABLE_DECLARATIONS,
        JS_DOC_PARAMETERS,
        PARAMETERS,
    ]
    .contains(&context)
}

impl Parser<'_> {
    pub(super) fn start_reuse(&mut self, root: NodeId) {
        let array = self.tree.slot(root, F::Statements);
        let current = self.tree.list_of(array).nodes.first().copied().unwrap_or(0);
        self.cursor = Some(SyntaxCursor { root, array, index: 0, current, last_queried_position: usize::MAX });
    }

    /// The next list element: a node of the first parse if it can be reused.
    pub(super) fn parse_list_element(&mut self, context: u32, element: impl FnOnce(&mut Self) -> NodeId) -> NodeId {
        match self.reusable_node(context, None) {
            Some(node) => self.consume_node(node),
            None => element(self),
        }
    }

    pub(super) fn consume_node(&mut self, node: NodeId) -> NodeId {
        let end = self.tree.node(node).end as usize;
        self.scan.reset_token_state(end);
        self.next_token();
        node
    }

    /// `currentNode`
    pub(super) fn reusable_node(&mut self, context: u32, position: Option<usize>) -> Option<NodeId> {
        if self.cursor.is_none() || !is_reusable_context(context) || self.parse_error_before_next_finished_node {
            return None;
        }
        let node = self.cursor_node(position.unwrap_or(self.scan.full_start_pos));
        if node == 0 {
            return None;
        }
        if self.top_level && self.tree.flags(node) & flags::AWAIT_CONTEXT == 0 && self.contains_await(node) {
            self.intersecting.insert(node);
        }
        if self.node_is_missing(node) || self.intersecting.contains(&node) || self.contains_parse_error(node) {
            return None;
        }
        if self.tree.flags(node) & CONTEXT_FLAGS != self.context_flags {
            return None;
        }
        self.can_reuse_node(node, context).then_some(node)
    }

    fn cursor_node(&mut self, position: usize) -> NodeId {
        let Some(mut cursor) = self.cursor.take() else {
            return 0;
        };
        if position != cursor.last_queried_position {
            if cursor.current != 0 && self.tree.node(cursor.current).end as usize == position {
                let nodes = &self.tree.list_of(cursor.array).nodes;
                if cursor.index + 1 < nodes.len() {
                    cursor.index += 1;
                    cursor.current = nodes[cursor.index];
                }
            }
            if cursor.current == 0 || self.tree.node(cursor.current).pos as usize != position {
                cursor.current = 0;
                let root = cursor.root;
                self.find_list_element_at(&mut cursor, root, position);
            }
        }
        cursor.last_queried_position = position;
        let current = cursor.current;
        self.cursor = Some(cursor);
        current
    }

    /// `forEachChild(node, visitNode, visitArray)` of `findHighestListElementThatStartsAtPosition`;
    /// true stops the search.
    fn find_list_element_at(&self, cursor: &mut SyntaxCursor, node: NodeId, position: usize) -> bool {
        for &slot in self.tree.slot_values(node) {
            if slot == 0 {
                continue;
            }
            if slot & LIST_BIT == 0 {
                let child = self.tree.node(slot);
                if position >= child.pos as usize && position < child.end as usize {
                    self.find_list_element_at(cursor, slot, position);
                    return true;
                }
                continue;
            }
            let list = self.tree.list_of(slot);
            if (position as i64) < i64::from(list.pos) || (position as i64) >= i64::from(list.end) {
                continue;
            }
            for (i, &id) in list.nodes.iter().enumerate() {
                let child = self.tree.node(id);
                if child.pos as usize == position {
                    cursor.array = slot;
                    cursor.index = i;
                    cursor.current = id;
                    return true;
                }
                if (child.pos as usize) < position && position < child.end as usize {
                    self.find_list_element_at(cursor, id, position);
                    return true;
                }
            }
        }
        false
    }

    /// `containsParseError`
    fn contains_parse_error(&mut self, node: NodeId) -> bool {
        if self.tree.flags(node) & AGGREGATED == 0 {
            let mut has_error = self.tree.flags(node) & flags::THIS_NODE_HAS_ERROR != 0;
            if !has_error {
                let mut children = Vec::new();
                self.tree.for_each_child(node, &mut |child| {
                    children.push(child);
                    false
                });
                has_error = children.into_iter().any(|child| self.contains_parse_error(child));
            }
            if has_error {
                self.add_flags(node, ANY_ERROR);
            }
            self.add_flags(node, AGGREGATED);
        }
        self.tree.flags(node) & ANY_ERROR != 0
    }

    fn can_reuse_node(&self, node: NodeId, context: u32) -> bool {
        let kind = self.tree.kind(node);
        match context {
            CLASS_MEMBERS => match kind {
                k::CONSTRUCTOR
                | k::INDEX_SIGNATURE
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::PROPERTY_DECLARATION
                | k::SEMICOLON_CLASS_ELEMENT => true,
                k::METHOD_DECLARATION => {
                    let name = self.tree.child(node, F::Name);
                    !(self.tree.kind(name) == k::IDENTIFIER && crate::scanner::eq_str(self.tree.text(name), "constructor"))
                }
                _ => false,
            },
            SWITCH_CLAUSES => kind == k::CASE_CLAUSE || kind == k::DEFAULT_CLAUSE,
            SOURCE_ELEMENTS | BLOCK_STATEMENTS | SWITCH_CLAUSE_STATEMENTS => matches!(
                kind,
                k::FUNCTION_DECLARATION
                    | k::VARIABLE_STATEMENT
                    | k::BLOCK
                    | k::IF_STATEMENT
                    | k::EXPRESSION_STATEMENT
                    | k::THROW_STATEMENT
                    | k::RETURN_STATEMENT
                    | k::SWITCH_STATEMENT
                    | k::BREAK_STATEMENT
                    | k::CONTINUE_STATEMENT
                    | k::FOR_IN_STATEMENT
                    | k::FOR_OF_STATEMENT
                    | k::FOR_STATEMENT
                    | k::WHILE_STATEMENT
                    | k::WITH_STATEMENT
                    | k::EMPTY_STATEMENT
                    | k::TRY_STATEMENT
                    | k::LABELED_STATEMENT
                    | k::DO_STATEMENT
                    | k::DEBUGGER_STATEMENT
                    | k::IMPORT_DECLARATION
                    | k::IMPORT_EQUALS_DECLARATION
                    | k::EXPORT_DECLARATION
                    | k::EXPORT_ASSIGNMENT
                    | k::MODULE_DECLARATION
                    | k::CLASS_DECLARATION
                    | k::INTERFACE_DECLARATION
                    | k::ENUM_DECLARATION
                    | k::TYPE_ALIAS_DECLARATION
            ),
            ENUM_MEMBERS => kind == k::ENUM_MEMBER,
            TYPE_MEMBERS => matches!(
                kind,
                k::CONSTRUCT_SIGNATURE | k::METHOD_SIGNATURE | k::INDEX_SIGNATURE | k::PROPERTY_SIGNATURE | k::CALL_SIGNATURE
            ),
            VARIABLE_DECLARATIONS => kind == k::VARIABLE_DECLARATION && self.tree.child(node, F::Initializer) == 0,
            JS_DOC_PARAMETERS | PARAMETERS => kind == k::PARAMETER && self.tree.child(node, F::Initializer) == 0,
            _ => false,
        }
    }
}

