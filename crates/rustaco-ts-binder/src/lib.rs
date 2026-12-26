//! A port of the binder of TypeScript 5.9.3 (`binder.ts`): the symbols a file declares, its symbol
//! tables, and the control flow graph the checker narrows types with.
//!
//! [`bind_source_file`] takes a parsed tree and returns a [`Bound`]. Everything TypeScript keeps
//! as a property of a node or a symbol is in side arenas here, so a bound file is plain data
//! (`Send + Sync`) and files can be bound in parallel.
//! `tests/conformance/ts-bind-run.cjs` compares the result with the pinned compiler.

mod binder;
pub mod dump;

use std::collections::HashMap;

use rustaco_ts_syntax::ast::{Atom, NodeId, Tree};
use rustaco_ts_syntax::diagnostic::Diagnostic;

pub use binder::{bind_source_file, module_instance_state};

/// An index into [`Bound::symbols`]; 0 is no symbol.
pub type SymbolId = u32;
/// An index into [`Bound::tables`]; 0 is no table.
pub type TableId = u32;
/// An index into [`Bound::flow_nodes`]; 0 is no flow node.
pub type FlowId = u32;

/// SymbolFlags
pub mod symbol {
    pub const NONE: u32 = 0;
    pub const FUNCTION_SCOPED_VARIABLE: u32 = 1;
    pub const BLOCK_SCOPED_VARIABLE: u32 = 2;
    pub const PROPERTY: u32 = 4;
    pub const ENUM_MEMBER: u32 = 8;
    pub const FUNCTION: u32 = 16;
    pub const CLASS: u32 = 32;
    pub const INTERFACE: u32 = 64;
    pub const CONST_ENUM: u32 = 128;
    pub const REGULAR_ENUM: u32 = 256;
    pub const VALUE_MODULE: u32 = 512;
    pub const NAMESPACE_MODULE: u32 = 1024;
    pub const TYPE_LITERAL: u32 = 2048;
    pub const OBJECT_LITERAL: u32 = 4096;
    pub const METHOD: u32 = 8192;
    pub const CONSTRUCTOR: u32 = 16384;
    pub const GET_ACCESSOR: u32 = 32768;
    pub const SET_ACCESSOR: u32 = 65536;
    pub const SIGNATURE: u32 = 131072;
    pub const TYPE_PARAMETER: u32 = 262144;
    pub const TYPE_ALIAS: u32 = 524288;
    pub const EXPORT_VALUE: u32 = 1048576;
    pub const ALIAS: u32 = 2097152;
    pub const PROTOTYPE: u32 = 4194304;
    pub const EXPORT_STAR: u32 = 8388608;
    pub const OPTIONAL: u32 = 16777216;
    pub const TRANSIENT: u32 = 33554432;
    pub const ASSIGNMENT: u32 = 67108864;
    pub const MODULE_EXPORTS: u32 = 134217728;
    pub const ALL: u32 = u32::MAX;

    pub const ENUM: u32 = REGULAR_ENUM | CONST_ENUM;
    pub const VARIABLE: u32 = FUNCTION_SCOPED_VARIABLE | BLOCK_SCOPED_VARIABLE;
    pub const VALUE: u32 = 111551;
    pub const TYPE: u32 = 788968;
    pub const NAMESPACE: u32 = 1920;
    pub const MODULE: u32 = VALUE_MODULE | NAMESPACE_MODULE;

    pub const FUNCTION_SCOPED_VARIABLE_EXCLUDES: u32 = 111550;
    pub const BLOCK_SCOPED_VARIABLE_EXCLUDES: u32 = VALUE;
    pub const PARAMETER_EXCLUDES: u32 = VALUE;
    pub const PROPERTY_EXCLUDES: u32 = NONE;
    pub const ENUM_MEMBER_EXCLUDES: u32 = 900095;
    pub const FUNCTION_EXCLUDES: u32 = 110991;
    pub const CLASS_EXCLUDES: u32 = 899503;
    pub const INTERFACE_EXCLUDES: u32 = 788872;
    pub const REGULAR_ENUM_EXCLUDES: u32 = 899327;
    pub const CONST_ENUM_EXCLUDES: u32 = 899967;
    pub const VALUE_MODULE_EXCLUDES: u32 = 110735;
    pub const NAMESPACE_MODULE_EXCLUDES: u32 = NONE;
    pub const METHOD_EXCLUDES: u32 = 103359;
    pub const GET_ACCESSOR_EXCLUDES: u32 = 46015;
    pub const SET_ACCESSOR_EXCLUDES: u32 = 78783;
    pub const ACCESSOR_EXCLUDES: u32 = 13247;
    pub const TYPE_PARAMETER_EXCLUDES: u32 = 526824;
    pub const TYPE_ALIAS_EXCLUDES: u32 = TYPE;
    pub const ALIAS_EXCLUDES: u32 = ALIAS;

    pub const CLASSIFIABLE: u32 = 2885600;
}

/// FlowFlags
pub mod flow {
    pub const UNREACHABLE: u32 = 1;
    pub const START: u32 = 2;
    pub const BRANCH_LABEL: u32 = 4;
    pub const LOOP_LABEL: u32 = 8;
    pub const ASSIGNMENT: u32 = 16;
    pub const TRUE_CONDITION: u32 = 32;
    pub const FALSE_CONDITION: u32 = 64;
    pub const SWITCH_CLAUSE: u32 = 128;
    pub const ARRAY_MUTATION: u32 = 256;
    pub const CALL: u32 = 512;
    pub const REDUCE_LABEL: u32 = 1024;
    pub const REFERENCED: u32 = 2048;
    pub const SHARED: u32 = 4096;
    pub const LABEL: u32 = BRANCH_LABEL | LOOP_LABEL;
    pub const CONDITION: u32 = TRUE_CONDITION | FALSE_CONDITION;
}

/// The one flow node of code that cannot run.
pub const UNREACHABLE_FLOW: FlowId = 1;
/// The one flow node of code that cannot run and has been reported.
pub const REPORTED_UNREACHABLE_FLOW: FlowId = 2;

#[derive(Clone, Debug, Default)]
pub struct Symbol {
    pub flags: u32,
    pub name: Atom,
    pub declarations: Vec<NodeId>,
    pub value_declaration: NodeId,
    pub members: TableId,
    pub exports: TableId,
    pub global_exports: TableId,
    pub parent: SymbolId,
    pub export_symbol: SymbolId,
    pub const_enum_only_module: Option<bool>,
    pub is_replaceable_by_method: bool,
    /// Declarations like `this[x] = y`, whose names the checker works out.
    pub assignment_declaration_members: Vec<NodeId>,
}

/// A `Map` from names to symbols that keeps the order in which the names were added.
#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    pub entries: Vec<(Atom, SymbolId)>,
    index: HashMap<Atom, u32>,
}

impl SymbolTable {
    pub fn get(&self, name: Atom) -> SymbolId {
        self.index.get(&name).map_or(0, |&i| self.entries[i as usize].1)
    }

    pub fn set(&mut self, name: Atom, symbol: SymbolId) {
        match self.index.get(&name) {
            Some(&i) => self.entries[i as usize].1 = symbol,
            None => {
                self.index.insert(name, self.entries.len() as u32);
                self.entries.push((name, symbol));
            }
        }
    }
}

/// What a flow node is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FlowData {
    #[default]
    None,
    Node(NodeId),
    /// The clauses `start..end` of a switch statement.
    Switch { statement: NodeId, start: u32, end: u32 },
    /// While following this, the label `target` has only these antecedents.
    Reduce { target: FlowId, antecedents: Vec<FlowId> },
}

#[derive(Clone, Debug, Default)]
pub struct FlowNode {
    pub flags: u32,
    pub data: FlowData,
    /// The antecedent of a node that is not a label.
    pub antecedent: FlowId,
    /// The antecedents of a label.
    pub antecedents: Vec<FlowId>,
}

/// The properties the binder gives a node.
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeBinding {
    pub symbol: SymbolId,
    pub local_symbol: SymbolId,
    pub locals: TableId,
    pub flow_node: FlowId,
    pub end_flow_node: FlowId,
    pub return_flow_node: FlowId,
    pub fallthrough_flow_node: FlowId,
    pub next_container: NodeId,
    /// A switch statement whose clauses may cover every case.
    pub possibly_exhaustive: bool,
}

/// An ambient module whose name has a `*`.
#[derive(Clone, Debug)]
pub struct PatternAmbientModule {
    pub prefix: Vec<u16>,
    pub suffix: Vec<u16>,
    pub symbol: SymbolId,
}

#[derive(Clone, Debug, Default)]
pub struct Bound {
    pub symbols: Vec<Symbol>,
    pub tables: Vec<SymbolTable>,
    pub flow_nodes: Vec<FlowNode>,
    /// Indexed by [`NodeId`].
    pub nodes: Vec<NodeBinding>,
    /// `flowNodeWhenTrue` and `flowNodeWhenFalse` of conditional expressions.
    pub conditional_flows: HashMap<NodeId, (FlowId, FlowId)>,
    pub symbol_count: u32,
    pub classifiable_names: Vec<Atom>,
    pub common_js_module_indicator: NodeId,
    pub pattern_ambient_modules: Vec<PatternAmbientModule>,
    pub js_global_augmentations: TableId,
    pub bind_diagnostics: Vec<Diagnostic>,
    pub bind_suggestion_diagnostics: Vec<Diagnostic>,
}

impl Bound {
    pub fn symbol(&self, id: SymbolId) -> &Symbol {
        &self.symbols[id as usize]
    }

    pub fn table(&self, id: TableId) -> &SymbolTable {
        &self.tables[id as usize]
    }

    pub fn node(&self, id: NodeId) -> &NodeBinding {
        &self.nodes[id as usize]
    }

    /// The symbol of `name` in a table, or 0.
    pub fn lookup(&self, table: TableId, name: Atom) -> SymbolId {
        match table {
            0 => 0,
            id => self.table(id).get(name),
        }
    }
}

/// The compiler options the binder reads.
#[derive(Clone, Copy, Debug)]
pub struct BindOptions {
    /// The emit target; 99 is ESNext.
    pub target: u32,
    /// `alwaysStrict`, or `strict` when that is not set.
    pub always_strict: bool,
    pub allow_unreachable_code: Option<bool>,
    pub allow_unused_labels: Option<bool>,
    /// `preserveConstEnums` or `isolatedModules`.
    pub preserve_const_enums: bool,
    pub no_fallthrough_cases_in_switch: bool,
}

impl Default for BindOptions {
    fn default() -> Self {
        BindOptions {
            target: 99,
            always_strict: false,
            allow_unreachable_code: None,
            allow_unused_labels: None,
            preserve_const_enums: false,
            no_fallthrough_cases_in_switch: false,
        }
    }
}

/// A tree together with what binding it found.
#[derive(Clone, Debug, Default)]
pub struct BoundFile {
    pub tree: Tree,
    pub text: Vec<u16>,
    pub bound: Bound,
}
