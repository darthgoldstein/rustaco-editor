//! The concrete syntax tree that TypeScript's services read: `getChildren`, which adds the tokens
//! between a node's children and a `SyntaxList` around each node array, and the token searches of
//! `services/utilities.ts`.
//!
//! The tokens and lists are allocated in the tree itself and removed when the [`Cst`] is dropped.

use std::collections::HashMap;
use std::rc::Rc;

use rustaco_ts_syntax::ast::{bits, flags, NodeId, Tree, LIST_BIT};
use rustaco_ts_syntax::chars::{self, is_line_break};
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::Scanner;
use rustaco_ts_syntax::schema::{slots, F};
use rustaco_ts_syntax::utilities::{self as u, node_is_missing, token_pos_of_node};

pub struct Cst<'a> {
    pub tree: &'a mut Tree,
    pub text: &'a [u16],
    children: HashMap<NodeId, Rc<Vec<NodeId>>>,
    line_starts: Vec<usize>,
    original: (usize, usize),
}

impl Drop for Cst<'_> {
    fn drop(&mut self) {
        self.tree.nodes.truncate(self.original.0);
        self.tree.slots.truncate(self.original.1);
    }
}

/// `computeLineStarts`
fn line_starts(text: &[u16]) -> Vec<usize> {
    let mut result = Vec::new();
    let (mut pos, mut start) = (0, 0);
    while pos < text.len() {
        let c = text[pos];
        pos += 1;
        if c == 13 && text.get(pos) == Some(&10) {
            pos += 1;
        }
        if c == 13 || c == 10 || c == 0x2028 || c == 0x2029 {
            result.push(start);
            start = pos;
        }
    }
    result.push(start);
    result
}

/// `binarySearchKey` with a comparison of each middle index.
fn search(length: usize, mut compare: impl FnMut(usize) -> std::cmp::Ordering) -> Option<usize> {
    let (mut low, mut high) = (0isize, length as isize - 1);
    while low <= high {
        let middle = (low + high) >> 1;
        match compare(middle as usize) {
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Equal => return Some(middle as usize),
            std::cmp::Ordering::Greater => high = middle - 1,
        }
    }
    None
}

/// `isJSDocCommentContainingNode`: its children are those of `forEachChild` alone.
fn is_js_doc_comment_containing(kind: u16) -> bool {
    matches!(kind, k::JS_DOC | k::JS_DOC_TEXT | k::JS_DOC_TYPE_LITERAL | k::JS_DOC_SIGNATURE)
        || u::is_js_doc_link_like(kind)
        || (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&kind)
}

impl<'a> Cst<'a> {
    pub fn new(tree: &'a mut Tree, text: &'a [u16]) -> Self {
        let original = (tree.nodes.len(), tree.slots.len());
        Cst { tree, text, children: HashMap::new(), line_starts: line_starts(text), original }
    }

    pub fn root(&self) -> NodeId {
        self.tree.root
    }

    pub fn kind(&self, node: NodeId) -> u16 {
        self.tree.kind(node)
    }

    pub fn pos(&self, node: NodeId) -> usize {
        self.tree.node(node).pos as usize
    }

    pub fn end(&self, node: NodeId) -> usize {
        self.tree.node(node).end as usize
    }

    pub fn parent(&self, node: NodeId) -> NodeId {
        self.tree.node(node).parent
    }

    pub fn child(&self, node: NodeId, field: F) -> NodeId {
        self.tree.child(node, field)
    }

    pub fn is_token(&self, node: NodeId) -> bool {
        self.kind(node) <= u::LAST_TOKEN
    }

    pub fn is_missing(&self, node: NodeId) -> bool {
        node_is_missing(self.tree, node)
    }

    /// `node.getStart(sourceFile)`
    pub fn start(&self, node: NodeId) -> usize {
        if self.kind(node) == k::SYNTAX_LIST && !self.is_missing(node) {
            if let Some(&first) = self.children.get(&node).and_then(|c| c.first()) {
                return self.start(first);
            }
        }
        token_pos_of_node(self.tree, self.text, node)
    }

    /// `node.getStart(sourceFile, true)`: at its JSDoc comment if it has one.
    pub fn start_with_js_doc(&self, node: NodeId) -> usize {
        if self.kind(node) == k::SYNTAX_LIST && !self.is_missing(node) {
            if let Some(&first) = self.children.get(&node).and_then(|c| c.first()) {
                return self.start_with_js_doc(first);
            }
        }
        if !self.is_missing(node) && !u::is_js_doc_node_kind(self.kind(node)) && self.kind(node) != k::JSX_TEXT {
            if let Some(&first) = self.tree.js_doc(node).first() {
                return self.start(first);
            }
        }
        self.start(node)
    }

    // ---- lines -------------------------------------------------------------------------------

    /// The zero-based line of a position.
    pub fn line(&self, position: usize) -> usize {
        match self.line_starts.binary_search(&position) {
            Ok(line) => line,
            Err(next) => next.saturating_sub(1),
        }
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts[line.min(self.line_starts.len() - 1)]
    }

    pub fn line_start_of(&self, position: usize) -> usize {
        self.line_start(self.line(position))
    }

    /// `getEndLinePosition`: the last unit of the line before its break.
    pub fn end_line_position(&self, line: usize) -> isize {
        if line + 1 >= self.line_starts.len() {
            return self.text.len() as isize - 1;
        }
        let start = self.line_starts[line] as isize;
        let mut pos = self.line_starts[line + 1] as isize - 1;
        while start <= pos && is_line_break(i32::from(self.text[pos as usize])) {
            pos -= 1;
        }
        pos
    }

    // ---- children ----------------------------------------------------------------------------

    /// `node.getChildren(sourceFile)`
    pub fn children(&mut self, node: NodeId) -> Rc<Vec<NodeId>> {
        if let Some(children) = self.children.get(&node) {
            return children.clone();
        }
        let children = Rc::new(self.create_children(node));
        self.children.insert(node, children.clone());
        children
    }

    fn create_children(&mut self, node: NodeId) -> Vec<NodeId> {
        let kind = self.kind(node);
        let mut out = Vec::new();
        // Tokens have no children but the doc comments at the end of the file; a syntax list got its
        // own when it was made.
        if kind == k::END_OF_FILE_TOKEN {
            return self.tree.js_doc(node).to_vec();
        }
        if kind <= u::LAST_TOKEN || kind == k::SYNTAX_LIST {
            return out;
        }
        if is_js_doc_comment_containing(kind) {
            self.tree.for_each_child(node, &mut |child| {
                out.push(child);
                false
            });
            return out;
        }
        let mut pos = self.pos(node);
        for doc in self.tree.js_doc(node).to_vec() {
            self.add_tokens(&mut out, pos, self.pos(doc), node);
            out.push(doc);
            pos = self.end(doc);
        }
        pos = self.pos(node);
        let fields: Vec<(F, u32)> = slots(kind).iter().copied().zip(self.tree.slot_values(node).iter().copied()).collect();
        // Two JSDoc tags order their children by their contents, but they were handled above.
        for (_, value) in fields {
            if value == 0 {
                continue;
            }
            if value & LIST_BIT == 0 {
                self.add_tokens(&mut out, pos, self.pos(value), node);
                out.push(value);
                pos = self.end(value);
            } else {
                let list = self.tree.list_of(value);
                let (start, end, nodes) = (list.pos.max(0) as usize, list.end.max(0) as usize, list.nodes.clone());
                self.add_tokens(&mut out, pos, start, node);
                let syntax_list = self.syntax_list(node, start, end, &nodes);
                out.push(syntax_list);
                pos = end;
            }
        }
        self.add_tokens(&mut out, pos, self.end(node), node);
        out
    }

    fn token(&mut self, kind: u16, pos: usize, end: usize, parent: NodeId) -> NodeId {
        let inherited = self.tree.flags(parent) & (flags::JSDOC | flags::JAVASCRIPT_FILE);
        let id = self.tree.alloc(kind);
        let node = self.tree.node_mut(id);
        node.pos = pos as u32;
        node.end = end as u32;
        node.parent = parent;
        node.flags = inherited;
        id
    }

    fn add_tokens(&mut self, out: &mut Vec<NodeId>, mut pos: usize, end: usize, parent: NodeId) {
        if pos >= end {
            return;
        }
        let mut scanner = Scanner::new(self.text, 99, false);
        scanner.reset_token_state(pos);
        let mut found = Vec::new();
        while pos < end {
            let token = scanner.scan();
            let token_end = scanner.pos;
            if token_end <= end {
                if token == k::IDENTIFIER {
                    continue;
                }
                found.push((token, pos, token_end));
            }
            pos = token_end;
            if token == k::END_OF_FILE_TOKEN {
                break;
            }
        }
        for (token, pos, token_end) in found {
            let id = self.token(token, pos, token_end, parent);
            out.push(id);
        }
    }

    fn syntax_list(&mut self, parent: NodeId, pos: usize, end: usize, nodes: &[NodeId]) -> NodeId {
        let list = self.token(k::SYNTAX_LIST, pos, end, parent);
        let mut children = Vec::new();
        let mut at = pos;
        for &node in nodes {
            self.add_tokens(&mut children, at, self.pos(node), parent);
            children.push(node);
            at = self.end(node);
        }
        self.add_tokens(&mut children, at, end, parent);
        self.children.insert(list, Rc::new(children));
        list
    }

    // ---- searches ----------------------------------------------------------------------------

    pub fn child_of_kind(&mut self, node: NodeId, kind: u16) -> Option<NodeId> {
        self.children(node).iter().copied().find(|&c| self.kind(c) == kind)
    }

    pub fn first_token(&mut self, node: NodeId) -> Option<NodeId> {
        let children = self.children(node);
        let child = children.iter().copied().find(|&c| !(k::JS_DOC_TYPE_EXPRESSION..=k::JS_DOC_IMPORT_TAG).contains(&self.kind(c)))?;
        if self.is_token(child) {
            Some(child)
        } else {
            self.first_token(child)
        }
    }

    pub fn last_token(&mut self, node: NodeId) -> Option<NodeId> {
        let child = self.children(node).last().copied()?;
        if self.is_token(child) {
            Some(child)
        } else {
            self.last_token(child)
        }
    }

    fn is_white_space_jsx_text(&self, node: NodeId) -> bool {
        self.kind(node) == k::JSX_TEXT && self.tree.node(node).bits & bits::ONLY_TRIVIA_WHITE_SPACES != 0
            || self.kind(node) == k::JSX_TEXT_ALL_WHITE_SPACES
    }

    fn is_non_white_space_token(&self, node: NodeId) -> bool {
        self.is_token(node) && !self.is_white_space_jsx_text(node)
    }

    /// `nodeHasTokens`
    pub fn has_tokens(&self, node: NodeId) -> bool {
        if self.kind(node) == k::END_OF_FILE_TOKEN {
            !self.tree.js_doc(node).is_empty()
        } else {
            self.end(node) != self.start(node)
        }
    }

    /// `getTokenAtPosition`
    pub fn token_at(&mut self, position: usize) -> NodeId {
        use std::cmp::Ordering::*;
        let mut current = self.root();
        loop {
            let children = self.children(current);
            let found = search(children.len(), |middle| {
                let child = children[middle];
                let end = self.end(child);
                if end < position {
                    return Less;
                }
                if self.pos(child) > position {
                    return Greater;
                }
                let contains = |this: &Self, node: NodeId| {
                    let end = this.end(node);
                    this.pos(node) <= position && (position < end || position == end && this.kind(node) == k::END_OF_FILE_TOKEN)
                };
                if contains(self, child) {
                    if middle > 0 && contains(self, children[middle - 1]) {
                        return Greater;
                    }
                    return Equal;
                }
                Less
            });
            match found {
                Some(i) => current = children[i],
                None => return current,
            }
        }
    }

    fn rightmost_child_with_tokens(&self, children: &[NodeId], before: usize) -> Option<NodeId> {
        children[..before].iter().rev().copied().find(|&c| !self.is_white_space_jsx_text(c) && self.has_tokens(c))
    }

    fn rightmost_token(&mut self, node: NodeId) -> Option<NodeId> {
        if self.is_non_white_space_token(node) {
            return Some(node);
        }
        let children = self.children(node);
        if children.is_empty() {
            return Some(node);
        }
        let candidate = self.rightmost_child_with_tokens(&children, children.len())?;
        self.rightmost_token(candidate)
    }

    /// `findPrecedingToken`
    pub fn preceding_token(&mut self, position: usize, start_node: Option<NodeId>, exclude_js_doc: bool) -> Option<NodeId> {
        let start = start_node.unwrap_or_else(|| self.root());
        self.preceding_in(start, position, exclude_js_doc)
    }

    fn preceding_in(&mut self, node: NodeId, position: usize, exclude_js_doc: bool) -> Option<NodeId> {
        use std::cmp::Ordering::*;
        if self.is_non_white_space_token(node) && self.kind(node) != k::END_OF_FILE_TOKEN {
            return Some(node);
        }
        let children = self.children(node);
        let found = search(children.len(), |middle| {
            if position < self.end(children[middle]) {
                if middle == 0 || position >= self.end(children[middle - 1]) {
                    Equal
                } else {
                    Greater
                }
            } else {
                Less
            }
        });
        if let Some(i) = found {
            let child = children[i];
            if position < self.end(child) {
                let start = if exclude_js_doc { self.start(child) } else { self.start_with_js_doc(child) };
                let look_in_previous = start >= position || !self.has_tokens(child) || self.is_white_space_jsx_text(child);
                if look_in_previous {
                    let candidate = self.rightmost_child_with_tokens(&children, i)?;
                    if !exclude_js_doc && is_js_doc_comment_containing(self.kind(candidate)) && !self.children(candidate).is_empty() {
                        return self.preceding_in(candidate, position, exclude_js_doc);
                    }
                    return self.rightmost_token(candidate);
                }
                return self.preceding_in(child, position, exclude_js_doc);
            }
        }
        let candidate = self.rightmost_child_with_tokens(&children, children.len())?;
        self.rightmost_token(candidate)
    }

    /// `findNextToken`
    pub fn next_token(&mut self, previous: NodeId, parent: NodeId) -> Option<NodeId> {
        if self.is_token(parent) && self.pos(parent) == self.end(previous) {
            return Some(parent);
        }
        for &child in self.children(parent).iter() {
            let dive = self.pos(child) <= self.pos(previous) && self.end(child) > self.end(previous) || self.pos(child) == self.end(previous);
            if dive && self.has_tokens(child) {
                if let Some(found) = self.next_token(previous, child) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// `findContainingList`
    pub fn containing_list(&mut self, node: NodeId) -> Option<NodeId> {
        let parent = self.parent(node);
        if parent == 0 {
            return None;
        }
        let (pos, end) = (self.pos(node), self.end(node));
        self.children(parent).iter().copied().find(|&c| self.kind(c) == k::SYNTAX_LIST && self.pos(c) <= pos && self.end(c) >= end)
    }

    // ---- completeness ------------------------------------------------------------------------

    fn ends_with(&mut self, node: NodeId, token: u16) -> bool {
        let children = self.children(node);
        let Some(&last) = children.last() else { return false };
        if self.kind(last) == token {
            true
        } else {
            self.kind(last) == k::SEMICOLON_TOKEN && children.len() != 1 && self.kind(children[children.len() - 2]) == token
        }
    }

    /// `isCompletedNode`
    pub fn is_completed(&mut self, node: NodeId) -> bool {
        if node == 0 || self.is_missing(node) {
            return false;
        }
        match self.kind(node) {
            k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::ENUM_DECLARATION
            | k::OBJECT_LITERAL_EXPRESSION
            | k::OBJECT_BINDING_PATTERN
            | k::TYPE_LITERAL
            | k::BLOCK
            | k::MODULE_BLOCK
            | k::CASE_BLOCK
            | k::NAMED_IMPORTS
            | k::NAMED_EXPORTS => self.ends_with(node, k::CLOSE_BRACE_TOKEN),
            k::CATCH_CLAUSE => self.is_completed(self.child(node, F::Block)),
            k::NEW_EXPRESSION if self.tree.slot(node, F::Arguments) == 0 => true,
            k::NEW_EXPRESSION | k::CALL_EXPRESSION | k::PARENTHESIZED_EXPRESSION | k::PARENTHESIZED_TYPE => {
                self.ends_with(node, k::CLOSE_PAREN_TOKEN)
            }
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => self.is_completed(self.child(node, F::Type)),
            k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::CALL_SIGNATURE
            | k::ARROW_FUNCTION => {
                if self.child(node, F::Body) != 0 {
                    self.is_completed(self.child(node, F::Body))
                } else if self.child(node, F::Type) != 0 {
                    self.is_completed(self.child(node, F::Type))
                } else {
                    self.child_of_kind(node, k::CLOSE_PAREN_TOKEN).is_some()
                }
            }
            k::MODULE_DECLARATION => self.child(node, F::Body) != 0 && self.is_completed(self.child(node, F::Body)),
            k::IF_STATEMENT => {
                let otherwise = self.child(node, F::ElseStatement);
                if otherwise != 0 {
                    self.is_completed(otherwise)
                } else {
                    self.is_completed(self.child(node, F::ThenStatement))
                }
            }
            k::EXPRESSION_STATEMENT => {
                self.is_completed(self.child(node, F::Expression)) || self.child_of_kind(node, k::SEMICOLON_TOKEN).is_some()
            }
            k::ARRAY_LITERAL_EXPRESSION
            | k::ARRAY_BINDING_PATTERN
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::COMPUTED_PROPERTY_NAME
            | k::TUPLE_TYPE => self.ends_with(node, k::CLOSE_BRACKET_TOKEN),
            k::INDEX_SIGNATURE => {
                if self.child(node, F::Type) != 0 {
                    self.is_completed(self.child(node, F::Type))
                } else {
                    self.child_of_kind(node, k::CLOSE_BRACKET_TOKEN).is_some()
                }
            }
            k::CASE_CLAUSE | k::DEFAULT_CLAUSE => false,
            k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT => {
                self.is_completed(self.child(node, F::Statement))
            }
            k::DO_STATEMENT => {
                if self.child_of_kind(node, k::WHILE_KEYWORD).is_some() {
                    self.ends_with(node, k::CLOSE_PAREN_TOKEN)
                } else {
                    self.is_completed(self.child(node, F::Statement))
                }
            }
            k::TYPE_QUERY => self.is_completed(self.child(node, F::ExprName)),
            k::TYPE_OF_EXPRESSION | k::DELETE_EXPRESSION | k::VOID_EXPRESSION | k::YIELD_EXPRESSION | k::SPREAD_ELEMENT => {
                self.is_completed(self.child(node, F::Expression))
            }
            k::TAGGED_TEMPLATE_EXPRESSION => self.is_completed(self.child(node, F::Template)),
            k::TEMPLATE_EXPRESSION => {
                let last = self.tree.elements(node, F::TemplateSpans).last().copied().unwrap_or(0);
                self.is_completed(last)
            }
            k::TEMPLATE_SPAN => {
                let literal = self.child(node, F::Literal);
                literal != 0 && !self.is_missing(literal)
            }
            k::EXPORT_DECLARATION | k::IMPORT_DECLARATION => {
                let specifier = self.child(node, F::ModuleSpecifier);
                specifier != 0 && !self.is_missing(specifier)
            }
            k::PREFIX_UNARY_EXPRESSION => self.is_completed(self.child(node, F::Operand)),
            k::BINARY_EXPRESSION => self.is_completed(self.child(node, F::Right)),
            k::CONDITIONAL_EXPRESSION => self.is_completed(self.child(node, F::WhenFalse)),
            _ => true,
        }
    }

    /// `positionBelongsToNode`
    pub fn position_belongs(&mut self, node: NodeId, position: usize) -> bool {
        position < self.end(node) || !self.is_completed(node)
    }

    pub fn skip_trivia(&self, position: usize) -> usize {
        chars::skip_trivia(self.text, position)
    }
}
