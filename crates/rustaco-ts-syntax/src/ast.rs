//! The syntax tree: one arena of nodes per source file. A node's children are its TypeScript child
//! properties ([`F`]), in the slots that `forEachChild` visits.

use std::collections::HashMap;

use crate::diagnostic::Diagnostic;
use crate::kind as k;
use crate::scanner::CommentDirective;
use crate::schema::{slots, F};

/// An index into [`Tree::nodes`]. 0 is "no node" (`undefined`).
pub type NodeId = u32;

/// A slot holds nothing, a node, or a node array (with this bit set).
pub const LIST_BIT: u32 = 0x8000_0000;
/// `externalModuleIndicator === true`: a module by the options or its extension, not by its syntax.
pub const FORCED_MODULE: NodeId = u32::MAX;

/// NodeFlags
pub mod flags {
    pub const LET: u32 = 1;
    pub const CONST: u32 = 2;
    pub const USING: u32 = 4;
    pub const NESTED_NAMESPACE: u32 = 8;
    pub const NAMESPACE: u32 = 32;
    pub const OPTIONAL_CHAIN: u32 = 64;
    pub const IDENTIFIER_HAS_EXTENDED_UNICODE_ESCAPE: u32 = 256;
    pub const GLOBAL_AUGMENTATION: u32 = 2048;
    pub const IDENTIFIER_IS_IN_JSDOC_NAMESPACE: u32 = 4096;
    pub const DISALLOW_IN_CONTEXT: u32 = 8192;
    pub const YIELD_CONTEXT: u32 = 16384;
    pub const DECORATOR_CONTEXT: u32 = 32768;
    pub const AWAIT_CONTEXT: u32 = 65536;
    pub const DISALLOW_CONDITIONAL_TYPES_CONTEXT: u32 = 131072;
    pub const THIS_NODE_HAS_ERROR: u32 = 262144;
    pub const JAVASCRIPT_FILE: u32 = 524288;
    pub const POSSIBLY_CONTAINS_DYNAMIC_IMPORT: u32 = 4194304;
    pub const POSSIBLY_CONTAINS_IMPORT_META: u32 = 8388608;
    pub const JSDOC: u32 = 16777216;
    pub const AMBIENT: u32 = 33554432;
    pub const IN_WITH_STATEMENT: u32 = 67108864;
    pub const JSON_FILE: u32 = 134217728;
    pub const DEPRECATED: u32 = 536870912;
    pub const BLOCK_SCOPED: u32 = 7;
}

/// Boolean properties of nodes, in [`Node::bits`].
pub mod bits {
    pub const MULTI_LINE: u16 = 1;
    pub const TYPE_ONLY: u16 = 2;
    pub const EXPORT_EQUALS: u16 = 4;
    pub const TYPE_OF: u16 = 8;
    pub const NAME_FIRST: u16 = 16;
    pub const BRACKETED: u16 = 32;
    pub const ARRAY_TYPE: u16 = 64;
    pub const POSTFIX: u16 = 128;
    pub const ONLY_TRIVIA_WHITE_SPACES: u16 = 256;
    pub const EXTENDED_UNICODE_ESCAPE: u16 = 512;
    pub const UNTERMINATED: u16 = 1024;
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: u16,
    pub bits: u16,
    pub flags: u32,
    pub pos: u32,
    pub end: u32,
    pub parent: NodeId,
    /// Where the node's slots start in [`Tree::slots`]; there are `slots(kind).len()` of them.
    pub slots: u32,
    /// `escapedText` of a name, `text` of a literal, or a string `comment` of JSDoc.
    pub text: Atom,
    /// `rawText` of a template literal part.
    pub raw: Atom,
    /// The operator or keyword token of the node, or its literal flags.
    pub aux: u32,
    /// The node array of the JSDoc comments attached to the node, or 0.
    pub js_doc: u32,
}

#[derive(Clone, Debug, Default)]
pub struct NodeList {
    /// -1 for an array that TypeScript makes without a range.
    pub pos: i32,
    pub end: i32,
    pub has_trailing_comma: bool,
    /// Made by `createMissingList`.
    pub is_missing: bool,
    pub nodes: Vec<NodeId>,
}

/// An interned UTF-16 string. 0 is `undefined`.
pub type Atom = u32;

#[derive(Clone, Debug, Default)]
pub struct Atoms {
    strings: Vec<Box<[u16]>>,
    ids: HashMap<Box<[u16]>, Atom>,
}

impl Atoms {
    pub fn intern(&mut self, text: &[u16]) -> Atom {
        if let Some(&id) = self.ids.get(text) {
            return id;
        }
        self.strings.push(text.into());
        let id = self.strings.len() as Atom;
        self.ids.insert(text.into(), id);
        id
    }

    pub fn get(&self, atom: Atom) -> &[u16] {
        match atom {
            0 => &[],
            n => &self.strings[n as usize - 1],
        }
    }

    /// [`Atoms::get`], or `None` for an atom that was never interned.
    pub fn try_get(&self, atom: Atom) -> Option<&[u16]> {
        match atom {
            0 => Some(&[]),
            n => self.strings.get(n as usize - 1).map(|s| &s[..]),
        }
    }

    pub fn len(&self) -> usize {
        self.strings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// The atom of an interned string.
    pub fn find(&self, text: &[u16]) -> Option<Atom> {
        self.ids.get(text).copied()
    }
}

#[derive(Clone, Debug)]
pub struct FileReference {
    pub pos: u32,
    pub end: u32,
    pub file_name: Vec<u16>,
    /// 99 is `import`, 1 is `require`.
    pub resolution_mode: Option<u32>,
    pub preserve: bool,
}

#[derive(Clone, Debug)]
pub struct AmdDependency {
    pub name: Option<Vec<u16>>,
    pub path: Option<Vec<u16>>,
}

#[derive(Clone, Copy, Debug)]
pub struct CheckJsDirective {
    pub enabled: bool,
    pub pos: u32,
    pub end: u32,
}

/// A parsed source file.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub slots: Vec<u32>,
    pub lists: Vec<NodeList>,
    pub atoms: Atoms,
    pub root: NodeId,
    pub script_kind: u8,
    pub language_version: u32,
    pub is_declaration_file: bool,
    pub parse_diagnostics: Vec<Diagnostic>,
    pub js_doc_diagnostics: Vec<Diagnostic>,
    pub comment_directives: Vec<CommentDirective>,
    /// A node, [`FORCED_MODULE`] for TypeScript's `true`, or 0.
    pub external_module_indicator: NodeId,
    pub referenced_files: Vec<FileReference>,
    pub type_reference_directives: Vec<FileReference>,
    pub lib_reference_directives: Vec<FileReference>,
    pub amd_dependencies: Vec<AmdDependency>,
    pub module_name: Option<Vec<u16>>,
    pub has_no_default_lib: bool,
    pub check_js_directive: Option<CheckJsDirective>,
    /// The `@jsx` family of pragmas, as (name, factory).
    pub jsx_pragmas: Vec<(&'static str, Option<Vec<u16>>)>,
}

impl Tree {
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub fn kind(&self, id: NodeId) -> u16 {
        self.nodes[id as usize].kind
    }

    pub fn flags(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].flags
    }

    pub fn alloc(&mut self, kind: u16) -> NodeId {
        if self.nodes.is_empty() {
            // Node 0 stands for `undefined`.
            self.nodes.push(Node { kind: k::UNKNOWN, bits: 0, flags: 0, pos: 0, end: 0, parent: 0, slots: 0, text: 0, raw: 0, aux: 0, js_doc: 0 });
            self.lists.push(NodeList::default());
        }
        let start = self.slots.len() as u32;
        self.slots.resize(self.slots.len() + slots(kind).len(), 0);
        self.nodes.push(Node { kind, bits: 0, flags: 0, pos: 0, end: 0, parent: 0, slots: start, text: 0, raw: 0, aux: 0, js_doc: 0 });
        (self.nodes.len() - 1) as NodeId
    }

    pub fn add_list(&mut self, list: NodeList) -> u32 {
        if self.lists.is_empty() {
            self.lists.push(NodeList::default());
        }
        self.lists.push(list);
        (self.lists.len() - 1) as u32 | LIST_BIT
    }

    pub fn slot_values(&self, id: NodeId) -> &[u32] {
        let node = &self.nodes[id as usize];
        &self.slots[node.slots as usize..node.slots as usize + slots(node.kind).len()]
    }

    fn slot_index(&self, id: NodeId, field: F) -> Option<usize> {
        let node = &self.nodes[id as usize];
        slots(node.kind).iter().position(|&f| f == field).map(|i| node.slots as usize + i)
    }

    /// The raw slot value of a property, 0 when the node has no such property.
    pub fn slot(&self, id: NodeId, field: F) -> u32 {
        self.slot_index(id, field).map_or(0, |i| self.slots[i])
    }

    pub fn set(&mut self, id: NodeId, field: F, value: u32) {
        match self.slot_index(id, field) {
            Some(i) => self.slots[i] = value,
            None => debug_assert!(value == 0, "{} has no property {:?}", k::NAMES[self.kind(id) as usize], field),
        }
    }

    /// A child node, or 0.
    pub fn child(&self, id: NodeId, field: F) -> NodeId {
        let value = self.slot(id, field);
        if value & LIST_BIT == 0 {
            value
        } else {
            0
        }
    }

    /// A child node array.
    pub fn list(&self, id: NodeId, field: F) -> Option<&NodeList> {
        let value = self.slot(id, field);
        (value & LIST_BIT != 0).then(|| &self.lists[(value & !LIST_BIT) as usize])
    }

    /// The nodes of a child array, empty when it is `undefined`.
    pub fn elements(&self, id: NodeId, field: F) -> &[NodeId] {
        self.list(id, field).map_or(&[], |l| &l.nodes)
    }

    pub fn list_of(&self, slot: u32) -> &NodeList {
        &self.lists[(slot & !LIST_BIT) as usize]
    }

    pub fn text(&self, id: NodeId) -> &[u16] {
        self.atoms.get(self.nodes[id as usize].text)
    }

    pub fn js_doc(&self, id: NodeId) -> &[NodeId] {
        match self.nodes[id as usize].js_doc {
            0 => &[],
            slot => &self.list_of(slot).nodes,
        }
    }

    /// Calls `visit` for each child, in `forEachChild` order, until it returns true.
    pub fn for_each_child(&self, id: NodeId, visit: &mut dyn FnMut(NodeId) -> bool) -> bool {
        let node = &self.nodes[id as usize];
        let fields = slots(node.kind);
        let values = self.slot_values(id);
        let mut one = |value: u32| -> bool {
            if value == 0 {
                false
            } else if value & LIST_BIT == 0 {
                visit(value)
            } else {
                self.list_of(value).nodes.iter().any(|&n| visit(n))
            }
        };
        // Two JSDoc tags visit their children in an order that depends on the node.
        let by = |field: F| fields.iter().position(|&f| f == field).map_or(0, |i| values[i]);
        match node.kind {
            k::JS_DOC_PARAMETER_TAG | k::JS_DOC_PROPERTY_TAG => {
                let (first, second) = if node.bits & bits::NAME_FIRST != 0 { (F::Name, F::TypeExpression) } else { (F::TypeExpression, F::Name) };
                one(by(F::TagName)) || one(by(first)) || one(by(second)) || one(by(F::Comment))
            }
            k::JS_DOC_TYPEDEF_TAG => {
                let type_expression = by(F::TypeExpression);
                let type_first = type_expression != 0 && self.kind(type_expression) == k::JS_DOC_TYPE_EXPRESSION;
                let (first, second) = if type_first { (F::TypeExpression, F::FullName) } else { (F::FullName, F::TypeExpression) };
                one(by(F::TagName)) || one(by(first)) || one(by(second)) || one(by(F::Comment))
            }
            _ => values.iter().any(|&v| one(v)),
        }
    }

    /// `setParentRecursive` from the root, JSDoc included.
    pub fn set_parents(&mut self) {
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let mut children = Vec::new();
            self.for_each_child(id, &mut |child| {
                children.push(child);
                false
            });
            children.extend_from_slice(self.js_doc(id));
            for child in children {
                self.nodes[child as usize].parent = id;
                stack.push(child);
            }
        }
    }
}
