//! `getNavigationTree` of `navigationBar.ts`, which Monaco's outline reads.

use std::collections::{HashMap, HashSet};

use rustaco_ts_syntax::ast::{flags, NodeId, Tree};
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities::{self as u, assignment, modifier};

/// `compareStringsCaseSensitiveUI`: the host's `Intl.Collator` with `{usage: "sort", sensitivity:
/// "variant", numeric: true}`. Its order depends on the browser's ICU data, so the host provides it.
pub type Collator<'a> = dyn Fn(&[u16], &[u16]) -> std::cmp::Ordering + 'a;

/// A `TextSpan` as (start, length). The start of the name of a class that the tree makes up is -1.
pub type Span = (i64, i64);

#[derive(Debug)]
pub struct NavigationTree {
    pub text: Vec<u16>,
    pub kind: &'static str,
    pub kind_modifiers: String,
    pub spans: Vec<Span>,
    pub name_span: Option<Span>,
    pub child_items: Option<Vec<NavigationTree>>,
}

const MAX_LENGTH: usize = 150;
/// `NodeFlags.Synthesized`
const SYNTHESIZED: u32 = 16;

#[derive(Clone)]
struct Item {
    node: NodeId,
    name: NodeId,
    additional: Vec<NodeId>,
    children: Option<Vec<usize>>,
}

/// The navigation tree of a parsed file. `tree` is borrowed mutably for the nodes TypeScript makes
/// while it merges the members of ES5 classes; they are removed again before returning.
pub fn navigation_tree(tree: &mut Tree, text: &[u16], file_name: &str, collator: &Collator) -> NavigationTree {
    let (nodes, slots) = (tree.nodes.len(), tree.slots.len());
    let mut builder =
        Builder { tree, text, file_name, collator, items: Vec::new(), parents: Vec::new(), parent: 0, es5_stack: Vec::new(), es5: None, moved_ends: Vec::new() };
    let result = builder.build();
    for (node, end) in builder.moved_ends.drain(..).rev() {
        builder.tree.node_mut(node).end = end;
    }
    tree.nodes.truncate(nodes);
    tree.slots.truncate(slots);
    result
}

struct Builder<'a, 'c> {
    tree: &'a mut Tree,
    text: &'a [u16],
    file_name: &'a str,
    collator: &'a Collator<'c>,
    items: Vec<Item>,
    parents: Vec<usize>,
    parent: usize,
    es5_stack: Vec<Option<HashSet<Vec<u16>>>>,
    es5: Option<HashSet<Vec<u16>>>,
    moved_ends: Vec<(NodeId, u32)>,
}

impl Builder<'_, '_> {
    fn build(&mut self) -> NavigationTree {
        let root = self.tree.root;
        self.items.push(Item { node: root, name: 0, additional: Vec::new(), children: None });
        for statement in self.tree.elements(root, F::Statements).to_vec() {
            self.add_children(statement);
        }
        self.end_node();
        self.convert(0)
    }

    // ---- building ----------------------------------------------------------------------------

    fn kind(&self, node: NodeId) -> u16 {
        self.tree.kind(node)
    }

    fn child(&self, node: NodeId, field: F) -> NodeId {
        self.tree.child(node, field)
    }

    fn parent_of(&self, node: NodeId) -> NodeId {
        self.tree.node(node).parent
    }

    fn elements(&self, node: NodeId, field: F) -> Vec<NodeId> {
        self.tree.elements(node, field).to_vec()
    }

    fn empty_item(&mut self, node: NodeId, name: NodeId) -> usize {
        let name = if name != 0 {
            name
        } else if u::is_declaration(self.tree, node) || u::is_expression(self.tree, node) {
            u::name_of_declaration(self.tree, node)
        } else {
            0
        };
        self.items.push(Item { node, name, additional: Vec::new(), children: None });
        self.items.len() - 1
    }

    fn push_child(&mut self, item: usize) {
        self.items[self.parent].children.get_or_insert_with(Vec::new).push(item);
    }

    fn add_leaf(&mut self, node: NodeId, name: NodeId) {
        let item = self.empty_item(node, name);
        self.push_child(item);
    }

    fn start_node(&mut self, node: NodeId, name: NodeId) {
        let item = self.empty_item(node, name);
        self.push_child(item);
        self.parents.push(self.parent);
        self.es5_stack.push(self.es5.take());
        self.parent = item;
    }

    fn end_node(&mut self) {
        if self.items[self.parent].children.is_some() {
            self.merge_children(self.parent);
            self.sort_children(self.parent);
        }
        self.parent = self.parents.pop().unwrap_or(usize::MAX);
        self.es5 = self.es5_stack.pop().flatten();
    }

    fn add_with_child(&mut self, node: NodeId, child: NodeId, name: NodeId) {
        self.start_node(node, name);
        self.add_children(child);
        self.end_node();
    }

    fn add_with_initializer(&mut self, node: NodeId) {
        let initializer = self.child(node, F::Initializer);
        if initializer != 0 && matches!(self.kind(initializer), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION) {
            self.start_node(node, 0);
            self.add_each_child(initializer);
            self.end_node();
        } else {
            self.add_with_child(node, initializer, 0);
        }
    }

    fn add_each_child(&mut self, node: NodeId) {
        let mut children = Vec::new();
        self.tree.for_each_child(node, &mut |child| {
            children.push(child);
            false
        });
        for child in children {
            self.add_children(child);
        }
    }

    /// Opens a node for each name before the last of `a.b.c`; returns their number and the last name.
    fn start_nested(&mut self, target: NodeId, mut entity: NodeId) -> (usize, NodeId) {
        let mut names = Vec::new();
        while !u::is_property_name_literal(self.tree, entity) {
            if !u::is_access_expression(self.tree, entity) {
                break;
            }
            let name = u::access_argument_or_name(self.tree, entity);
            let name_text = u::element_or_property_access_name(self.tree, entity);
            entity = self.child(entity, F::Expression);
            if name_text.is_some_and(|t| u::text_is(&t, "prototype")) || self.kind(name) == k::PRIVATE_IDENTIFIER {
                continue;
            }
            names.push(name);
        }
        names.push(entity);
        for i in (1..names.len()).rev() {
            self.start_node(target, names[i]);
        }
        (names.len() - 1, names[0])
    }

    fn end_nested(&mut self, depth: usize) {
        for _ in 0..depth {
            self.end_node();
        }
    }

    fn track_es5_class(&mut self, name: NodeId) {
        let text = self.tree.text(name).to_vec();
        self.es5.get_or_insert_with(HashSet::new).insert(text);
    }

    fn has_navigation_name(&self, node: NodeId) -> bool {
        let name = u::name_of_declaration(self.tree, node);
        if name == 0 {
            return false;
        }
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.child(name, F::Expression);
            return u::is_entity_name_expression(self.tree, expression) || u::is_string_or_numeric_literal_like(self.tree, expression);
        }
        true
    }

    /// `addChildrenRecursively`
    fn add_children(&mut self, node: NodeId) {
        if node == 0 || self.kind(node) <= u::LAST_TOKEN {
            return;
        }
        match self.kind(node) {
            k::CONSTRUCTOR => {
                let body = self.child(node, F::Body);
                self.add_with_child(node, body, 0);
                for param in self.elements(node, F::Parameters) {
                    if u::is_parameter_property_declaration(self.tree, param, node) {
                        self.add_leaf(param, 0);
                    }
                }
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_SIGNATURE => {
                if self.has_navigation_name(node) {
                    let body = self.child(node, F::Body);
                    self.add_with_child(node, body, 0);
                }
            }
            k::PROPERTY_DECLARATION => {
                if self.has_navigation_name(node) {
                    self.add_with_initializer(node);
                }
            }
            k::PROPERTY_SIGNATURE => {
                if self.has_navigation_name(node) {
                    self.add_leaf(node, 0);
                }
            }
            k::IMPORT_CLAUSE => {
                let name = self.child(node, F::Name);
                if name != 0 {
                    self.add_leaf(name, 0);
                }
                let bindings = self.child(node, F::NamedBindings);
                if bindings != 0 {
                    if self.kind(bindings) == k::NAMESPACE_IMPORT {
                        self.add_leaf(bindings, 0);
                    } else {
                        for element in self.elements(bindings, F::Elements) {
                            self.add_leaf(element, 0);
                        }
                    }
                }
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let name = self.child(node, F::Name);
                self.add_with_child(node, name, 0);
            }
            k::SPREAD_ASSIGNMENT => {
                let expression = self.child(node, F::Expression);
                let name = if self.kind(expression) == k::IDENTIFIER { expression } else { 0 };
                self.add_leaf(node, name);
            }
            k::BINDING_ELEMENT | k::PROPERTY_ASSIGNMENT | k::VARIABLE_DECLARATION => {
                let name = self.child(node, F::Name);
                if name != 0 && u::is_binding_pattern(self.tree, name) {
                    self.add_children(name);
                } else {
                    self.add_with_initializer(node);
                }
            }
            k::FUNCTION_DECLARATION => {
                let name = self.child(node, F::Name);
                if name != 0 && self.kind(name) == k::IDENTIFIER {
                    self.track_es5_class(name);
                }
                let body = self.child(node, F::Body);
                self.add_with_child(node, body, 0);
            }
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => {
                let body = self.child(node, F::Body);
                self.add_with_child(node, body, 0);
            }
            k::ENUM_DECLARATION => {
                self.start_node(node, 0);
                for member in self.elements(node, F::Members) {
                    let name = self.child(member, F::Name);
                    if name != 0 && self.kind(name) != k::COMPUTED_PROPERTY_NAME {
                        self.add_leaf(member, 0);
                    }
                }
                self.end_node();
            }
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION => {
                self.start_node(node, 0);
                for member in self.elements(node, F::Members) {
                    self.add_children(member);
                }
                self.end_node();
            }
            k::MODULE_DECLARATION => {
                let mut interior = node;
                loop {
                    let body = self.child(interior, F::Body);
                    if body == 0 || self.kind(body) != k::MODULE_DECLARATION {
                        break;
                    }
                    interior = body;
                }
                let body = self.child(interior, F::Body);
                self.add_with_child(node, body, 0);
            }
            k::EXPORT_ASSIGNMENT => {
                let expression = self.child(node, F::Expression);
                let child = match self.kind(expression) {
                    k::OBJECT_LITERAL_EXPRESSION | k::CALL_EXPRESSION => expression,
                    k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => self.child(expression, F::Body),
                    _ => 0,
                };
                if child != 0 {
                    self.start_node(node, 0);
                    self.add_children(child);
                    self.end_node();
                } else {
                    self.add_leaf(node, 0);
                }
            }
            k::EXPORT_SPECIFIER
            | k::IMPORT_EQUALS_DECLARATION
            | k::INDEX_SIGNATURE
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::TYPE_ALIAS_DECLARATION => self.add_leaf(node, 0),
            k::CALL_EXPRESSION | k::BINARY_EXPRESSION => {
                if !self.add_assignment_declaration(node) {
                    self.add_others(node);
                }
            }
            _ => self.add_others(node),
        }
    }

    fn add_others(&mut self, node: NodeId) {
        let mut aliases = Vec::new();
        for &doc in self.tree.js_doc(node) {
            for &tag in self.tree.elements(doc, F::Tags) {
                if matches!(self.kind(tag), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG) {
                    aliases.push(tag);
                }
            }
        }
        for tag in aliases {
            self.add_leaf(tag, 0);
        }
        self.add_each_child(node);
    }

    /// The members an assignment or `Object.defineProperty` gives an ES5 class or an export.
    fn add_assignment_declaration(&mut self, node: NodeId) -> bool {
        match u::assignment_declaration_kind(self.tree, node) {
            assignment::EXPORTS_PROPERTY | assignment::MODULE_EXPORTS => {
                let right = self.child(node, F::Right);
                self.add_with_child(node, right, 0);
                true
            }
            special @ (assignment::PROTOTYPE | assignment::PROTOTYPE_PROPERTY) => {
                let target = self.child(node, F::Left);
                let right = self.child(node, F::Right);
                let prototype = if special == assignment::PROTOTYPE_PROPERTY { self.child(target, F::Expression) } else { target };
                let expression = self.child(prototype, F::Expression);
                let (depth, class_name) = if self.kind(expression) == k::IDENTIFIER {
                    self.track_es5_class(expression);
                    (0, expression)
                } else {
                    self.start_nested(node, expression)
                };
                if special == assignment::PROTOTYPE {
                    if self.kind(right) == k::OBJECT_LITERAL_EXPRESSION && !self.tree.elements(right, F::Properties).is_empty() {
                        self.start_node(node, class_name);
                        self.add_each_child(right);
                        self.end_node();
                    }
                } else if matches!(self.kind(right), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                    self.add_with_child(node, right, class_name);
                } else {
                    self.start_node(node, class_name);
                    let name = if self.kind(target) == k::PROPERTY_ACCESS_EXPRESSION { self.child(target, F::Name) } else { 0 };
                    self.add_with_child(node, right, name);
                    self.end_node();
                }
                self.end_nested(depth);
                true
            }
            special @ (assignment::OBJECT_DEFINE_PROPERTY_VALUE | assignment::OBJECT_DEFINE_PROTOTYPE_PROPERTY) => {
                let arguments = self.elements(node, F::Arguments);
                let class_name = if special == assignment::OBJECT_DEFINE_PROPERTY_VALUE {
                    arguments[0]
                } else {
                    self.child(arguments[0], F::Expression)
                };
                let member = arguments[1];
                let (depth, identifier) = self.start_nested(node, class_name);
                self.start_node(node, identifier);
                // `createIdentifier(memberName.text)`
                let escaped = u::escaped_text_of_identifier_or_literal(self.tree, member);
                let atom = self.tree.atoms.intern(&escaped);
                let name = self.identifier(atom, self.tree.node(member).pos, self.tree.node(member).end);
                self.start_node(node, name);
                self.add_children(arguments[2]);
                self.end_node();
                self.end_node();
                self.end_nested(depth);
                true
            }
            assignment::PROPERTY => {
                let target = self.child(node, F::Left);
                let right = self.child(node, F::Right);
                let function = self.child(target, F::Expression);
                let tracked = self.kind(function) == k::IDENTIFIER
                    && !u::element_or_property_access_name(self.tree, target).is_some_and(|t| u::text_is(&t, "prototype"))
                    && self.es5.as_ref().is_some_and(|classes| classes.contains(self.tree.text(function)));
                if !tracked {
                    return false;
                }
                if matches!(self.kind(right), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                    self.add_with_child(node, right, function);
                } else if u::is_bindable_static_access_expression(self.tree, target, false) {
                    self.start_node(node, function);
                    let name = u::access_argument_or_name(self.tree, target);
                    self.add_with_child(target, right, name);
                    self.end_node();
                }
                true
            }
            _ => false,
        }
    }

    // ---- made-up nodes -----------------------------------------------------------------------

    fn identifier(&mut self, text: u32, pos: u32, end: u32) -> NodeId {
        let id = self.tree.alloc(k::IDENTIFIER);
        let node = self.tree.node_mut(id);
        node.text = text;
        node.pos = pos;
        node.end = end;
        node.flags = SYNTHESIZED;
        id
    }

    fn made_class(&mut self, name: NodeId, range: NodeId) -> NodeId {
        let name = if name != 0 {
            name
        } else {
            let atom = self.tree.atoms.intern(&"__class__".encode_utf16().collect::<Vec<_>>());
            self.identifier(atom, 0, 0)
        };
        let (pos, end) = (self.tree.node(range).pos, self.tree.node(range).end);
        let id = self.tree.alloc(k::CLASS_DECLARATION);
        self.tree.set(id, F::Name, name);
        let node = self.tree.node_mut(id);
        node.pos = pos;
        node.end = end;
        node.flags = SYNTHESIZED;
        id
    }

    // ---- merging -----------------------------------------------------------------------------

    fn source(&self, node: NodeId) -> &[u16] {
        if u::node_is_missing(self.tree, node) {
            return &[];
        }
        let n = self.tree.node(node);
        let start = u::token_pos_of_node(self.tree, self.text, node);
        &self.text[start.min(n.end as usize)..n.end as usize]
    }

    /// `nodeText`
    fn node_text(&self, node: NodeId) -> Vec<u16> {
        clean_text(self.source(node))
    }

    fn merge_children(&mut self, owner: usize) {
        let mut by_name: HashMap<Vec<u16>, Vec<usize>> = HashMap::new();
        let count = self.items[owner].children.as_ref().map_or(0, Vec::len);
        let mut kept = 0;
        for index in 0..count {
            let child = self.items[owner].children.as_ref().expect("children")[index];
            let item = &self.items[child];
            let declaration = if item.name != 0 { item.name } else { u::name_of_declaration(self.tree, item.node) };
            let name = if declaration != 0 { self.node_text(declaration) } else { Vec::new() };
            let mut keep = true;
            if !name.is_empty() {
                let same = by_name.get(&name).cloned().unwrap_or_default();
                if same.iter().any(|&other| self.try_merge(other, child, index, owner)) {
                    keep = false;
                } else {
                    by_name.entry(name).or_default().push(child);
                }
            }
            if keep {
                self.items[owner].children.as_mut().expect("children")[kept] = child;
                kept += 1;
            }
        }
        self.items[owner].children.as_mut().expect("children").truncate(kept);
    }

    fn try_merge(&mut self, a: usize, b: usize, b_index: usize, owner: usize) -> bool {
        if let Some(merged) = self.try_merge_es5_class(a, b, b_index, owner) {
            return merged;
        }
        if self.should_really_merge(self.items[a].node, self.items[b].node, owner) {
            self.merge(a, b);
            return true;
        }
        false
    }

    /// `tryMergeEs5Class`, with `None` for its `false`, after which the ordinary merge is tried.
    fn try_merge_es5_class(&mut self, a: usize, b: usize, b_index: usize, owner: usize) -> Option<bool> {
        let declaration_kind = |this: &Self, node: NodeId| {
            if matches!(this.kind(node), k::BINARY_EXPRESSION | k::CALL_EXPRESSION) {
                u::assignment_declaration_kind(this.tree, node)
            } else {
                assignment::NONE
            }
        };
        let is_member = |kind: u8| {
            matches!(
                kind,
                assignment::PROPERTY
                    | assignment::PROTOTYPE_PROPERTY
                    | assignment::OBJECT_DEFINE_PROPERTY_VALUE
                    | assignment::OBJECT_DEFINE_PROTOTYPE_PROPERTY
                    | assignment::PROTOTYPE
            )
        };
        let possible_constructor =
            |this: &Self, node: NodeId| matches!(this.kind(node), k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::VARIABLE_DECLARATION);
        let synthesized = |this: &Self, node: NodeId| this.tree.flags(node) & SYNTHESIZED != 0;
        let class = |this: &Self, node: NodeId| this.kind(node) == k::CLASS_DECLARATION;

        let (a_node, b_node) = (self.items[a].node, self.items[b].node);
        let b_kind = declaration_kind(self, b_node);
        let a_kind = declaration_kind(self, a_node);
        let applies = is_member(b_kind) && is_member(a_kind)
            || possible_constructor(self, a_node) && is_member(b_kind)
            || possible_constructor(self, b_node) && is_member(a_kind)
            || class(self, a_node) && synthesized(self, a_node) && is_member(b_kind)
            || class(self, b_node) && is_member(a_kind)
            || class(self, a_node) && synthesized(self, a_node) && possible_constructor(self, b_node)
            || class(self, b_node) && possible_constructor(self, a_node) && synthesized(self, a_node);
        if !applies {
            return if b_kind == assignment::NONE { None } else { Some(true) };
        }

        let mut last = self.items[a].additional.last().copied().unwrap_or(a_node);
        if !class(self, a_node) && !class(self, b_node) || possible_constructor(self, a_node) || possible_constructor(self, b_node) {
            let constructor = if possible_constructor(self, a_node) {
                Some(a_node)
            } else if possible_constructor(self, b_node) {
                Some(b_node)
            } else {
                None
            };
            if let Some(function) = constructor {
                let (pos, end) = (self.tree.node(function).pos, self.tree.node(function).end);
                let made = self.tree.alloc(k::CONSTRUCTOR);
                let node = self.tree.node_mut(made);
                node.pos = pos;
                node.end = end;
                node.flags = SYNTHESIZED;
                let item = self.empty_item(made, 0);
                let a_is_function = a_node == function;
                self.items[item].children = self.items[if a_is_function { a } else { b }].children.clone();
                if a_is_function {
                    let mut children = vec![item];
                    match &self.items[b].children {
                        Some(list) => children.extend_from_slice(list),
                        None => children.push(b),
                    }
                    self.items[a].children = Some(children);
                } else {
                    let mut children = match &self.items[a].children {
                        Some(list) => list.clone(),
                        None => {
                            self.items.push(self.items[a].clone());
                            vec![self.items.len() - 1]
                        }
                    };
                    children.push(item);
                    self.items[a].children = Some(children);
                }
            } else if self.items[a].children.is_some() || self.items[b].children.is_some() {
                let mut children = match &self.items[a].children {
                    Some(list) => list.clone(),
                    None => {
                        self.items.push(self.items[a].clone());
                        vec![self.items.len() - 1]
                    }
                };
                match &self.items[b].children {
                    Some(list) => children.extend_from_slice(list),
                    None => children.push(b),
                }
                self.items[a].children = Some(children);
                self.merge_children(a);
                self.sort_children(a);
            }
            let made = self.made_class(self.items[a].name, self.items[a].node);
            self.items[a].node = made;
            last = made;
        } else {
            self.concatenate_children(a, b);
            if self.items[a].children.is_some() {
                self.merge_children(a);
            }
        }

        let b_node = self.items[b].node;
        let previous = self.items[owner].children.as_ref().expect("children")[b_index - 1];
        if self.tree.node(self.items[previous].node).end == self.tree.node(last).end {
            let end = self.tree.node(b_node).end;
            self.moved_ends.push((last, self.tree.node(last).end));
            self.tree.node_mut(last).end = end;
        } else {
            let made = self.made_class(self.items[a].name, b_node);
            self.items[a].additional.push(made);
        }
        Some(true)
    }

    fn concatenate_children(&mut self, a: usize, b: usize) {
        if let Some(more) = self.items[b].children.clone() {
            self.items[a].children.get_or_insert_with(Vec::new).extend(more);
        }
    }

    fn should_really_merge(&self, a: NodeId, b: NodeId, owner: usize) -> bool {
        if self.kind(a) != self.kind(b)
            || self.parent_of(a) != self.parent_of(b) && !(self.is_own_child(a, owner) && self.is_own_child(b, owner))
        {
            return false;
        }
        match self.kind(a) {
            k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                u::is_static(self.tree, a) == u::is_static(self.tree, b)
            }
            k::MODULE_DECLARATION => self.are_same_module(a, b) && self.qualified_module_name(a) == self.qualified_module_name(b),
            _ => true,
        }
    }

    fn is_own_child(&self, node: NodeId, owner: usize) -> bool {
        let parent = self.parent_of(node);
        if parent == 0 {
            return false;
        }
        let parent = if self.kind(parent) == k::MODULE_BLOCK { self.parent_of(parent) } else { parent };
        parent == self.items[owner].node || self.items[owner].additional.contains(&parent)
    }

    fn are_same_module(&self, a: NodeId, b: NodeId) -> bool {
        let (a_body, b_body) = (self.child(a, F::Body), self.child(b, F::Body));
        if a_body == 0 || b_body == 0 {
            return a_body == b_body;
        }
        self.kind(a_body) == self.kind(b_body) && (self.kind(a_body) != k::MODULE_DECLARATION || self.are_same_module(a_body, b_body))
    }

    fn merge(&mut self, target: usize, source: usize) {
        let node = self.items[source].node;
        let more = self.items[source].additional.clone();
        self.items[target].additional.push(node);
        self.items[target].additional.extend(more);
        self.concatenate_children(target, source);
        if self.items[target].children.is_some() {
            self.merge_children(target);
            self.sort_children(target);
        }
    }

    fn sort_children(&mut self, owner: usize) {
        let Some(children) = self.items[owner].children.take() else { return };
        let mut keyed: Vec<(Option<Vec<u16>>, u16, usize)> = children
            .into_iter()
            .map(|child| {
                let node = self.items[child].node;
                (self.sort_name(node), self.kind(node), child)
            })
            .collect();
        let collator = self.collator;
        // `undefined` sorts first.
        keyed.sort_by(|a, b| {
            let names = match (&a.0, &b.0) {
                (Some(x), Some(y)) if x != y => collator(x, y),
                (x, y) => x.is_some().cmp(&y.is_some()),
            };
            names.then(a.1.cmp(&b.1))
        });
        self.items[owner].children = Some(keyed.into_iter().map(|(_, _, child)| child).collect());
    }

    /// `tryGetName`
    fn sort_name(&self, node: NodeId) -> Option<Vec<u16>> {
        if self.kind(node) == k::MODULE_DECLARATION {
            return Some(self.module_name(node));
        }
        let name = u::name_of_declaration(self.tree, node);
        if name != 0
            && matches!(
                self.kind(name),
                k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::COMPUTED_PROPERTY_NAME
            )
        {
            return self.property_name_text(name);
        }
        match self.kind(node) {
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION => Some(self.function_or_class_name(node)),
            _ => None,
        }
    }

    /// `getPropertyNameForPropertyNameNode`, unescaped.
    fn property_name_text(&self, name: NodeId) -> Option<Vec<u16>> {
        match self.kind(name) {
            k::COMPUTED_PROPERTY_NAME => {
                let expression = self.child(name, F::Expression);
                if u::is_string_or_numeric_literal_like(self.tree, expression) {
                    Some(self.tree.text(expression).to_vec())
                } else if u::is_signed_numeric_literal(self.tree, expression) {
                    let operand = self.child(expression, F::Operand);
                    let mut out = Vec::new();
                    if self.tree.node(expression).aux == u32::from(k::MINUS_TOKEN) {
                        out.push(u16::from(b'-'));
                    }
                    out.extend_from_slice(self.tree.text(operand));
                    Some(out)
                } else {
                    None
                }
            }
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => Some(unescape(self.tree.text(name)).to_vec()),
            _ => Some(self.tree.text(name).to_vec()),
        }
    }

    // ---- names, kinds and spans --------------------------------------------------------------

    /// The `text` of a name or literal.
    fn id_text(&self, node: NodeId) -> &[u16] {
        match self.kind(node) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => unescape(self.tree.text(node)),
            _ => self.tree.text(node),
        }
    }

    fn module_name(&self, node: NodeId) -> Vec<u16> {
        if u::is_ambient_module(self.tree, node) {
            u::source_text_of_node(self.tree, self.text, self.child(node, F::Name)).to_vec()
        } else {
            self.qualified_module_name(node)
        }
    }

    fn qualified_module_name(&self, mut node: NodeId) -> Vec<u16> {
        let mut out = self.id_text(self.child(node, F::Name)).to_vec();
        loop {
            let body = self.child(node, F::Body);
            if body == 0 || self.kind(body) != k::MODULE_DECLARATION {
                return out;
            }
            node = body;
            out.push(u16::from(b'.'));
            out.extend_from_slice(self.id_text(self.child(node, F::Name)));
        }
    }

    fn item_name(&self, node: NodeId, name: NodeId) -> Vec<u16> {
        if self.kind(node) == k::MODULE_DECLARATION {
            return clean_text(&self.module_name(node));
        }
        if name != 0 {
            let text = match self.kind(name) {
                k::IDENTIFIER => self.id_text(name).to_vec(),
                k::ELEMENT_ACCESS_EXPRESSION => {
                    let mut out = vec![u16::from(b'[')];
                    out.extend(self.node_text(self.child(name, F::ArgumentExpression)));
                    out.push(u16::from(b']'));
                    out
                }
                _ => self.node_text(name),
            };
            if !text.is_empty() {
                return clean_text(&text);
            }
        }
        let word = match self.kind(node) {
            k::SOURCE_FILE => {
                if self.tree.external_module_indicator == 0 {
                    "<global>"
                } else {
                    let mut out = vec![u16::from(b'"')];
                    escape_string(&mut out, &base_name(self.file_name));
                    out.push(u16::from(b'"'));
                    return out;
                }
            }
            k::EXPORT_ASSIGNMENT => {
                if self.tree.node(node).bits & rustaco_ts_syntax::ast::bits::EXPORT_EQUALS != 0 {
                    "export="
                } else {
                    "default"
                }
            }
            k::ARROW_FUNCTION | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                if u::syntactic_modifier_flags(self.tree, node) & modifier::DEFAULT != 0 {
                    "default"
                } else {
                    return self.function_or_class_name(node);
                }
            }
            k::CONSTRUCTOR => "constructor",
            k::CONSTRUCT_SIGNATURE => "new()",
            k::CALL_SIGNATURE => "()",
            k::INDEX_SIGNATURE => "[]",
            _ => "<unknown>",
        };
        word.encode_utf16().collect()
    }

    fn function_or_class_name(&self, node: NodeId) -> Vec<u16> {
        let parent = self.parent_of(node);
        let parent_kind = if parent == 0 { 0 } else { self.kind(parent) };
        let name = if self.kind(node) == k::ARROW_FUNCTION { 0 } else { self.child(node, F::Name) };
        // `declarationNameToString`
        let declaration_name = |name: NodeId| {
            if name == 0 || self.tree.node(name).end == self.tree.node(name).pos {
                "(Missing)".encode_utf16().collect()
            } else {
                u::source_text_of_node(self.tree, self.text, name).to_vec()
            }
        };
        if name != 0 && self.tree.node(name).end > self.tree.node(name).pos {
            return clean_text(&declaration_name(name));
        } else if parent_kind == k::VARIABLE_DECLARATION {
            return clean_text(&declaration_name(self.child(parent, F::Name)));
        } else if parent_kind == k::BINARY_EXPRESSION && u::binary_operator(self.tree, parent) == k::EQUALS_TOKEN {
            let mut out = self.node_text(self.child(parent, F::Left));
            out.retain(|&c| !is_regex_space(c));
            return out;
        } else if parent_kind == k::PROPERTY_ASSIGNMENT {
            return self.node_text(self.child(parent, F::Name));
        } else if u::syntactic_modifier_flags(self.tree, node) & modifier::DEFAULT != 0 {
            return "default".encode_utf16().collect();
        } else if u::is_class_like(self.tree, node) {
            return "<class>".encode_utf16().collect();
        } else if parent_kind == k::CALL_EXPRESSION {
            if let Some(called) = self.called_name(self.child(parent, F::Expression)) {
                let mut out = clean_text(&called);
                if out.len() <= MAX_LENGTH {
                    let mut arguments = Vec::new();
                    let mut first = true;
                    for &argument in self.tree.elements(parent, F::Arguments) {
                        if matches!(
                            self.kind(argument),
                            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_EXPRESSION
                        ) {
                            if !first {
                                arguments.extend(", ".encode_utf16());
                            }
                            first = false;
                            arguments.extend_from_slice(self.source(argument));
                        }
                    }
                    out.push(u16::from(b'('));
                    out.extend(clean_text(&arguments));
                    out.push(u16::from(b')'));
                }
                out.extend(" callback".encode_utf16());
                return out;
            }
        }
        "<function>".encode_utf16().collect()
    }

    fn called_name(&self, expression: NodeId) -> Option<Vec<u16>> {
        match self.kind(expression) {
            k::IDENTIFIER => Some(self.id_text(expression).to_vec()),
            k::PROPERTY_ACCESS_EXPRESSION => {
                let right = self.id_text(self.child(expression, F::Name)).to_vec();
                Some(match self.called_name(self.child(expression, F::Expression)) {
                    Some(mut left) => {
                        left.push(u16::from(b'.'));
                        left.extend(right);
                        left
                    }
                    None => right,
                })
            }
            _ => None,
        }
    }

    /// `getNodeKind`
    fn node_kind(&self, node: NodeId) -> &'static str {
        let variable = |node: NodeId| match u::combined_node_flags(self.tree, node) & flags::BLOCK_SCOPED {
            2 => "const",
            1 => "let",
            _ => "var",
        };
        match self.kind(node) {
            k::SOURCE_FILE => {
                if self.tree.external_module_indicator != 0 {
                    "module"
                } else {
                    "script"
                }
            }
            k::MODULE_DECLARATION => "module",
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => "class",
            k::INTERFACE_DECLARATION => "interface",
            k::TYPE_ALIAS_DECLARATION | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_TYPEDEF_TAG => "type",
            k::ENUM_DECLARATION => "enum",
            k::VARIABLE_DECLARATION => variable(node),
            k::BINDING_ELEMENT => variable(u::root_declaration(self.tree, node)),
            k::ARROW_FUNCTION | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => "function",
            k::GET_ACCESSOR => "getter",
            k::SET_ACCESSOR => "setter",
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE => "method",
            k::PROPERTY_ASSIGNMENT => {
                let initializer = self.child(node, F::Initializer);
                if initializer != 0 && u::is_function_like(self.tree, initializer) {
                    "method"
                } else {
                    "property"
                }
            }
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::SHORTHAND_PROPERTY_ASSIGNMENT | k::SPREAD_ASSIGNMENT => "property",
            k::INDEX_SIGNATURE => "index",
            k::CONSTRUCT_SIGNATURE => "construct",
            k::CALL_SIGNATURE => "call",
            k::CONSTRUCTOR | k::CLASS_STATIC_BLOCK_DECLARATION => "constructor",
            k::TYPE_PARAMETER => "type parameter",
            k::ENUM_MEMBER => "enum member",
            k::PARAMETER => {
                let property = modifier::PUBLIC | modifier::PRIVATE | modifier::PROTECTED | modifier::READONLY | modifier::OVERRIDE;
                if u::has_syntactic_modifier(self.tree, node, property) {
                    "property"
                } else {
                    "parameter"
                }
            }
            k::IMPORT_EQUALS_DECLARATION | k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER | k::NAMESPACE_IMPORT | k::NAMESPACE_EXPORT => "alias",
            k::BINARY_EXPRESSION => {
                let right = self.child(node, F::Right);
                let function = self.kind(right) == k::FUNCTION_EXPRESSION;
                match u::assignment_declaration_kind(self.tree, node) {
                    assignment::EXPORTS_PROPERTY | assignment::MODULE_EXPORTS => {
                        let kind = self.node_kind(right);
                        if kind.is_empty() {
                            "const"
                        } else {
                            kind
                        }
                    }
                    assignment::PROTOTYPE_PROPERTY | assignment::PROPERTY => {
                        if function {
                            "method"
                        } else {
                            "property"
                        }
                    }
                    assignment::THIS_PROPERTY => "property",
                    assignment::PROTOTYPE => "local class",
                    _ => "",
                }
            }
            k::IDENTIFIER => {
                let parent = self.parent_of(node);
                if parent != 0 && self.kind(parent) == k::IMPORT_CLAUSE {
                    "alias"
                } else {
                    ""
                }
            }
            k::EXPORT_ASSIGNMENT => {
                let kind = self.node_kind(self.child(node, F::Expression));
                if kind.is_empty() {
                    "const"
                } else {
                    kind
                }
            }
            _ => "",
        }
    }

    /// `getNodeModifiers`
    fn modifiers(&self, mut node: NodeId) -> String {
        let parent = self.parent_of(node);
        if parent != 0 && self.kind(parent) == k::VARIABLE_DECLARATION {
            node = parent;
        }
        let flags = if u::is_declaration(self.tree, node) { self.combined_flags_with_js_doc(node) } else { 0 };
        let mut out = Vec::new();
        let mut add = |when: bool, word: &'static str| {
            if when {
                out.push(word);
            }
        };
        add(flags & modifier::PRIVATE != 0, "private");
        add(flags & modifier::PROTECTED != 0, "protected");
        add(flags & modifier::PUBLIC != 0, "public");
        add(flags & modifier::STATIC != 0 || self.kind(node) == k::CLASS_STATIC_BLOCK_DECLARATION, "static");
        add(flags & modifier::ABSTRACT != 0, "abstract");
        add(flags & modifier::EXPORT != 0, "export");
        add(flags & DEPRECATED != 0, "deprecated");
        add(self.tree.flags(node) & flags::AMBIENT != 0, "declare");
        add(self.kind(node) == k::EXPORT_ASSIGNMENT, "export");
        out.join(",")
    }

    /// `getCombinedNodeFlagsAlwaysIncludeJSDoc`, with `@deprecated` as [`DEPRECATED`].
    fn combined_flags_with_js_doc(&self, mut node: NodeId) -> u32 {
        let get = |node: NodeId| {
            let n = self.tree.node(node);
            if n.kind <= u::LAST_TOKEN {
                return 0;
            }
            let mut out = u::effective_modifier_flags(self.tree, node);
            if n.parent != 0
                && n.kind != k::PARAMETER
                && u::js_doc_tags(self.tree, node).iter().any(|&tag| self.kind(tag) == k::JS_DOC_DEPRECATED_TAG)
            {
                out |= DEPRECATED;
            }
            out
        };
        if self.kind(node) == k::BINDING_ELEMENT {
            while self.kind(node) == k::BINDING_ELEMENT {
                node = self.parent_of(self.parent_of(node));
            }
        }
        let mut out = get(node);
        if self.kind(node) == k::VARIABLE_DECLARATION {
            node = self.parent_of(node);
        }
        if node != 0 && self.kind(node) == k::VARIABLE_DECLARATION_LIST {
            out |= get(node);
            node = self.parent_of(node);
        }
        if node != 0 && self.kind(node) == k::VARIABLE_STATEMENT {
            out |= get(node);
        }
        out
    }

    fn span(&self, node: NodeId) -> Span {
        let n = self.tree.node(node);
        if n.kind == k::SOURCE_FILE {
            return (i64::from(n.pos), i64::from(n.end - n.pos));
        }
        if n.kind == k::IDENTIFIER && n.flags & SYNTHESIZED != 0 && n.end == 0 {
            return (-1, 0);
        }
        let start = u::token_pos_of_node(self.tree, self.text, node) as i64;
        (start, i64::from(n.end) - start)
    }

    fn convert(&self, index: usize) -> NavigationTree {
        let item = &self.items[index];
        let mut spans = vec![self.span(item.node)];
        spans.extend(item.additional.iter().map(|&node| self.span(node)));
        NavigationTree {
            text: self.item_name(item.node, item.name),
            kind: self.node_kind(item.node),
            kind_modifiers: self.modifiers(item.node),
            spans,
            name_span: (item.name != 0).then(|| self.span(item.name)),
            child_items: item.children.as_ref().map(|children| children.iter().map(|&child| self.convert(child)).collect()),
        }
    }
}

const DEPRECATED: u32 = 1 << 16;

/// `\s` of a JavaScript regular expression.
fn is_regex_space(c: u16) -> bool {
    matches!(c, 9..=13 | 32 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

/// `unescapeLeadingUnderscores`
fn unescape(escaped: &[u16]) -> &[u16] {
    let under = u16::from(b'_');
    if escaped.starts_with(&[under, under, under]) {
        &escaped[1..]
    } else {
        escaped
    }
}

/// `cleanText`: at most 150 units, without line breaks and the backslashes before them.
fn clean_text(text: &[u16]) -> Vec<u16> {
    let mut cut = text.to_vec();
    if cut.len() > MAX_LENGTH {
        cut.truncate(MAX_LENGTH);
        cut.extend("...".encode_utf16());
    }
    let is_break = |c: u16| matches!(c, 10 | 13 | 0x2028 | 0x2029);
    let mut out = Vec::with_capacity(cut.len());
    let mut i = 0;
    while i < cut.len() {
        let c = cut[i];
        if c == u16::from(b'\\') && cut.get(i + 1).is_some_and(|&n| is_break(n)) {
            i += 1;
        } else if is_break(c) {
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// `getBaseFileName(removeFileExtension(normalizePath(fileName)))`
fn base_name(file_name: &str) -> Vec<u16> {
    let path = file_name.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut base = parts.last().copied().unwrap_or("");
    for extension in [".d.ts", ".d.mts", ".d.cts", ".mjs", ".mts", ".cjs", ".cts", ".ts", ".js", ".tsx", ".jsx", ".json"] {
        if let Some(stripped) = base.strip_suffix(extension) {
            base = stripped;
            break;
        }
    }
    base.encode_utf16().collect()
}

/// `escapeString` for a double-quoted string.
fn escape_string(out: &mut Vec<u16>, text: &[u16]) {
    for (i, &c) in text.iter().enumerate() {
        let escaped = match c {
            9 => "\\t".into(),
            11 => "\\v".into(),
            12 => "\\f".into(),
            8 => "\\b".into(),
            13 => "\\r".into(),
            10 => "\\n".into(),
            34 => "\\\"".into(),
            92 => "\\\\".into(),
            0 => {
                if text.get(i + 1).is_some_and(|n| (48..=57).contains(n)) {
                    "\\x00".into()
                } else {
                    "\\0".into()
                }
            }
            1..=31 | 0x85 | 0x2028 | 0x2029 => format!("\\u{c:04X}"),
            _ => {
                out.push(c);
                continue;
            }
        };
        out.extend(escaped.encode_utf16());
    }
}

