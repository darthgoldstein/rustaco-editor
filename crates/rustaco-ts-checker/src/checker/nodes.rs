//! Reading the program's nodes, across files.

use super::data::SYNTHETIC_NODE;
use rustaco_ts_binder::Bound;
use rustaco_ts_syntax::ast::{flags, Atom, Tree};
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;

impl<'p> Checker<'p> {
    pub(crate) fn tree(&self, n: Node) -> &'p Tree {
        &self.program.files[n.file as usize].tree
    }

    pub(crate) fn bound(&self, n: Node) -> &'p Bound {
        &self.program.files[n.file as usize].bound
    }

    pub(crate) fn source(&self, n: Node) -> &'p [u16] {
        &self.program.files[n.file as usize].text
    }

    pub(crate) fn node(n_file: u32, id: u32) -> Node {
        Node { file: n_file, id }
    }

    pub(crate) fn synthetic_access(&self, n: Node) -> &SyntheticAccess {
        &self.synthetic_accesses[n.id as usize - 1]
    }

    pub(crate) fn is_access(&self, n: Node) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
    }

    /// A node of the same file, by its id there.
    pub(crate) fn at(&self, n: Node, id: u32) -> Node {
        if id == 0 {
            Node::NONE
        } else {
            Node { file: n.file, id }
        }
    }

    pub(crate) fn kind(&self, n: Node) -> u16 {
        if n.is_none() {
            return k::UNKNOWN;
        }
        if n.file == SYNTHETIC_NODE {
            return k::ELEMENT_ACCESS_EXPRESSION;
        }
        self.tree(n).kind(n.id)
    }

    pub(crate) fn node_flags(&self, n: Node) -> u32 {
        if n.is_none() {
            return 0;
        }
        self.tree(n).flags(n.id)
    }

    pub(crate) fn pos(&self, n: Node) -> u32 {
        self.tree(n).node(n.id).pos
    }

    pub(crate) fn end(&self, n: Node) -> u32 {
        self.tree(n).node(n.id).end
    }

    pub(crate) fn parent(&self, n: Node) -> Node {
        if n.is_none() {
            return Node::NONE;
        }
        if n.file == SYNTHETIC_NODE {
            return self.synthetic_access(n).location;
        }
        self.at(n, self.tree(n).node(n.id).parent)
    }

    pub(crate) fn child(&self, n: Node, field: F) -> Node {
        if n.is_none() {
            return Node::NONE;
        }
        if n.file == SYNTHETIC_NODE {
            return if matches!(field, F::Expression) { self.synthetic_access(n).base } else { Node::NONE };
        }
        self.at(n, self.tree(n).child(n.id, field))
    }

    pub(crate) fn elements(&self, n: Node, field: F) -> Vec<Node> {
        if n.is_none() {
            return Vec::new();
        }
        let file = n.file;
        self.tree(n).elements(n.id, field).iter().map(|&id| Node { file, id }).collect()
    }

    pub(crate) fn has_list(&self, n: Node, field: F) -> bool {
        n.is_some() && self.tree(n).slot(n.id, field) != 0
    }

    pub(crate) fn name(&self, n: Node) -> Node {
        self.child(n, F::Name)
    }

    pub(crate) fn expression(&self, n: Node) -> Node {
        self.child(n, F::Expression)
    }

    pub(crate) fn type_node(&self, n: Node) -> Node {
        self.child(n, F::Type)
    }

    pub(crate) fn initializer(&self, n: Node) -> Node {
        self.child(n, F::Initializer)
    }

    pub(crate) fn body(&self, n: Node) -> Node {
        self.child(n, F::Body)
    }

    pub(crate) fn members_of(&self, n: Node) -> Vec<Node> {
        self.elements(n, F::Members)
    }

    pub(crate) fn parameters_of(&self, n: Node) -> Vec<Node> {
        self.elements(n, F::Parameters)
    }

    /// The operator token of a binary expression.
    /// The operator of a binary or unary expression.
    pub(crate) fn operator(&self, n: Node) -> u16 {
        match self.kind(n) {
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION | k::TYPE_OPERATOR => self.tree(n).node(n.id).aux as u16,
            _ => u::binary_operator(self.tree(n), n.id),
        }
    }

    pub(crate) fn source_file_node(&self, file: u32) -> Node {
        Node { file, id: self.program.files[file as usize].tree.root }
    }

    pub(crate) fn source_file_of(&self, n: Node) -> Node {
        self.source_file_node(n.file)
    }

    /// The program's atom for a node's `escapedText` or literal `text`.
    pub(crate) fn text(&self, n: Node) -> Atom {
        let file = &self.program.files[n.file as usize];
        file.atom_map[file.tree.node(n.id).text as usize]
    }

    pub(crate) fn text_u16(&self, n: Node) -> &'p [u16] {
        self.tree(n).text(n.id)
    }

    pub(crate) fn map_atom(&self, file: u32, atom: Atom) -> Atom {
        self.program.files[file as usize].atom_map[atom as usize]
    }

    pub(crate) fn is_in_js_file(&self, n: Node) -> bool {
        self.node_flags(n) & flags::JAVASCRIPT_FILE != 0
    }

    pub(crate) fn find_ancestor(&self, mut n: Node, mut f: impl FnMut(&Self, Node) -> bool) -> Node {
        while n.is_some() {
            if f(self, n) {
                return n;
            }
            n = self.parent(n);
        }
        Node::NONE
    }

    pub(crate) fn has_modifier(&self, n: Node, mask: u32) -> bool {
        u::has_syntactic_modifier(self.tree(n), n.id, mask)
    }

    pub(crate) fn modifier_flags(&self, n: Node) -> u32 {
        u::effective_modifier_flags(self.tree(n), n.id)
    }

    pub(crate) fn name_of_declaration(&self, n: Node) -> Node {
        if n.is_none() {
            return Node::NONE;
        }
        self.at(n, u::name_of_declaration(self.tree(n), n.id))
    }

    pub(crate) fn is_function_like(&self, n: Node) -> bool {
        n.is_some() && u::is_function_like(self.tree(n), n.id)
    }

    pub(crate) fn is_class_like(&self, n: Node) -> bool {
        n.is_some() && u::is_class_like(self.tree(n), n.id)
    }

    pub(crate) fn is_type_node_kind(&self, n: Node) -> bool {
        let kind = self.kind(n);
        (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&kind)
    }

    pub(crate) fn is_external_or_common_js_module(&self, file: u32) -> bool {
        let f = &self.program.files[file as usize];
        f.tree.external_module_indicator != 0 || f.bound.common_js_module_indicator != 0
    }

    pub(crate) fn is_external_module(&self, file: u32) -> bool {
        self.program.files[file as usize].tree.external_module_indicator != 0
    }

    pub(crate) fn is_common_js_module(&self, file: u32) -> bool {
        self.program.files[file as usize].bound.common_js_module_indicator != 0
    }

    pub(crate) fn skip_parentheses(&self, n: Node) -> Node {
        self.at(n, u::skip_parentheses(self.tree(n), n.id))
    }

    pub(crate) fn is_ambient_module(&self, n: Node) -> bool {
        u::is_ambient_module(self.tree(n), n.id)
    }

    pub(crate) fn is_global_scope_augmentation(&self, n: Node) -> bool {
        u::is_global_scope_augmentation(self.tree(n), n.id)
    }

    /// The nodes of a node's `jsDoc`.
    pub(crate) fn js_docs(&self, n: Node) -> Vec<Node> {
        let file = n.file;
        self.tree(n).js_doc(n.id).iter().map(|&id| Node { file, id }).collect()
    }
}
