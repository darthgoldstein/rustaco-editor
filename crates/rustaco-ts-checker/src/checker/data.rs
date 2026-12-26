//! The checker's objects: symbols, types, signatures and type mappers, in arenas indexed by the
//! order TypeScript creates them in (a type's index is its `id`, which orders the constituents of
//! unions).

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use rustaco_ts_syntax::ast::Atom;

/// A node of a file of the program. An `id` of 0 is no node.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug, PartialOrd, Ord)]
pub struct Node {
    pub file: u32,
    pub id: u32,
}

/// The `file` of a node the checker makes up: the element access that stands for a destructured value.
pub(crate) const SYNTHETIC_NODE: u32 = u32::MAX;

impl Node {
    pub const NONE: Node = Node { file: 0, id: 0 };
    pub fn is_none(self) -> bool {
        self.id == 0
    }
    pub fn is_some(self) -> bool {
        self.id != 0
    }
}

/// An index into the checker's symbols; 0 is no symbol.
pub type SymbolId = u32;
/// An index into the checker's symbol tables; 0 is no table.
pub type TableId = u32;
/// An index into the checker's types; 0 is no type.
pub type TypeId = u32;
/// An index into the checker's signatures; 0 is no signature.
pub type SignatureId = u32;
/// An index into the checker's type mappers; 0 is no mapper.
pub type MapperId = u32;
/// An index into the checker's index infos; 0 is none.
pub type IndexInfoId = u32;

/// A list shared by the objects that hold it, as TypeScript shares arrays.
pub type List<T> = Rc<[T]>;

pub fn empty_list<T>() -> List<T> {
    Rc::from(Vec::new())
}

#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    pub entries: IndexMap<Atom, SymbolId>,
}

#[derive(Clone, Debug, Default)]
pub struct Symbol {
    pub flags: u32,
    pub check_flags: u32,
    pub name: Atom,
    pub declarations: Vec<Node>,
    pub value_declaration: Node,
    pub members: TableId,
    pub exports: TableId,
    pub global_exports: TableId,
    pub parent: SymbolId,
    pub export_symbol: SymbolId,
    pub const_enum_only_module: Option<bool>,
    pub is_replaceable_by_method: bool,
    pub assignment_declaration_members: Vec<Node>,
    /// `symbol.mergeId`'s target, or 0.
    pub merged_into: SymbolId,
    pub links: Box<SymbolLinks>,
}

#[derive(Clone, Debug, Default)]
pub struct SymbolLinks {
    pub is_referenced: bool,
    pub exports_checked: bool,
    pub type_parameters_checked: bool,
    pub type_: Option<TypeId>,
    pub write_type: Option<TypeId>,
    pub declared_type: Option<TypeId>,
    pub name_type: Option<TypeId>,
    pub unique_es_symbol_type: Option<TypeId>,
    pub mapper: MapperId,
    pub target: SymbolId,
    pub containing_type: Option<TypeId>,
    pub synthetic_origin: SymbolId,
    pub mapping_type: Option<TypeId>,
    pub constraint_type: Option<TypeId>,
    pub property_type: Option<TypeId>,
    pub key_type: Option<TypeId>,
    /// The mapped type that a mapped property belongs to.
    pub mapped_type: TypeId,
    pub left_spread: SymbolId,
    pub right_spread: SymbolId,
    pub syntheticness: Option<bool>,
    pub is_discriminant_property: Option<bool>,
    pub has_never_type: Option<bool>,
    pub is_reachable: Option<bool>,
    pub late_symbol: SymbolId,
    pub resolved_members: TableId,
    pub resolved_exports: TableId,
    pub type_parameters: Option<List<TypeId>>,
    pub instantiations: Option<HashMap<String, TypeId>>,
    pub interface_checked: bool,
    pub alias_target: SymbolId,
    /// The import that reached an `export =` of a non-module.
    pub originating_import: Node,
    pub alias_resolution_state: u8,
    pub immediate_target: Option<SymbolId>,
    pub type_only_declaration: Option<Node>,
    pub type_only_export_star_name: Atom,
    pub variances: Option<List<u32>>,
    pub exports_some_value: Option<bool>,
    pub export_type_chain: bool,
    pub accessible_chain_cache: Option<Vec<SymbolId>>,
    pub tuple_label_declaration: Node,
    pub deferral_parent: Option<TypeId>,
    pub deferral_constituents: Option<List<TypeId>>,
    pub deferral_write_constituents: Option<List<TypeId>>,
    pub extended_containers: Option<List<SymbolId>>,
    pub cjs_exports_merged: SymbolId,
    pub referenced: u32,
}

pub struct Alias {
    pub symbol: SymbolId,
    pub type_arguments: Option<List<TypeId>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiteralValue {
    String(Atom),
    Number(f64),
    /// `{ negative, base10Value }`.
    BigInt(bool, Atom),
}

pub struct Type {
    pub flags: u32,
    pub object_flags: u32,
    pub symbol: SymbolId,
    pub alias: Option<Rc<Alias>>,
    pub data: TypeData,
    /// `widened`, `immediateBaseConstraint` and the like, computed lazily.
    pub widened: TypeId,
    pub resolved_base_constraint: TypeId,
    pub immediate_base_constraint: TypeId,
    pub restrictive_instantiation: TypeId,
    pub permissive_instantiation: TypeId,
    pub unique_literal_filled_instantiation: TypeId,
    pub constraint_cache: TypeId,
}

pub enum TypeData {
    Intrinsic { name: &'static str, debug_name: &'static str },
    Literal { value: LiteralValue, fresh: TypeId, regular: TypeId },
    UniqueSymbol { escaped_name: Atom },
    Object(Box<ObjectType>),
    Union(Box<UnionType>),
    Intersection(Box<IntersectionType>),
    TypeParameter(Box<TypeParameter>),
    Index { type_: TypeId, index_flags: u32 },
    IndexedAccess { object_type: TypeId, index_type: TypeId, access_flags: u32, constraint: TypeId, simplified_read: TypeId, simplified_write: TypeId },
    Conditional(Box<ConditionalType>),
    Substitution { base_type: TypeId, constraint: TypeId },
    TemplateLiteral { texts: List<Atom>, types: List<TypeId> },
    StringMapping { type_: TypeId },
}

/// The members of a resolved structured type.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub members: TableId,
    pub properties: List<SymbolId>,
    pub call_signatures: List<SignatureId>,
    pub construct_signatures: List<SignatureId>,
    pub index_infos: List<IndexInfoId>,
}

#[derive(Default)]
pub struct ObjectType {
    // Type references, and generic types as references to themselves.
    pub target: TypeId,
    pub node: Node,
    pub mapper: MapperId,
    pub resolved_type_arguments: Option<List<TypeId>>,
    // Interfaces and classes.
    pub type_parameters: Option<List<TypeId>>,
    pub outer_type_parameters: Option<List<TypeId>>,
    pub local_type_parameters: Option<List<TypeId>>,
    pub this_type: TypeId,
    pub instantiations: Option<HashMap<String, TypeId>>,
    pub variances: Option<List<u32>>,
    // Declared members.
    pub declared: Option<Box<DeclaredMembers>>,
    pub resolved_base_constructor_type: TypeId,
    pub resolved_base_types: Option<List<TypeId>>,
    pub base_types_resolved: bool,
    // Resolved members.
    pub resolved: Option<Rc<Resolved>>,
    pub apparent_types: Option<HashMap<TypeId, TypeId>>,
    // Mapped types.
    pub declaration: Node,
    pub type_parameter: TypeId,
    pub constraint_type: TypeId,
    pub name_type: Option<TypeId>,
    pub template_type: TypeId,
    pub modifiers_type: TypeId,
    pub resolved_apparent_type: TypeId,
    pub contains_error: bool,
    // Reverse mapped types.
    pub source: TypeId,
    pub mapped_type: TypeId,
    pub index_type: TypeId,
    // Tuple targets.
    pub element_flags: Option<List<u32>>,
    pub min_length: u32,
    pub fixed_length: u32,
    pub has_rest_element: bool,
    pub combined_flags: u32,
    pub readonly: bool,
    pub labeled_element_declarations: Option<List<Node>>,
    // Evolving arrays.
    pub element_type: TypeId,
    pub final_array_type: TypeId,
    // Caches.
    pub literal_type_of_keys: Option<TypeId>,
    pub cached_equivalent_base_type: TypeId,
    pub normalized: TypeId,
}

#[derive(Clone, Debug)]
pub struct DeclaredMembers {
    pub properties: List<SymbolId>,
    pub call_signatures: List<SignatureId>,
    pub construct_signatures: List<SignatureId>,
    pub index_infos: List<IndexInfoId>,
}

#[derive(Default)]
pub struct UnionType {
    pub types: Vec<TypeId>,
    pub origin: TypeId,
    pub resolved_properties: Option<List<SymbolId>>,
    pub resolved_index_type: TypeId,
    pub resolved_string_index_type: TypeId,
    pub resolved_reduced_type: TypeId,
    pub regular_type: TypeId,
    pub array_fallback_signatures: Option<List<SignatureId>>,
    pub property_cache: TableId,
    pub property_cache_without_object_function_property_augment: TableId,
    pub resolved: Option<Rc<Resolved>>,
    pub key_property_name: Option<Atom>,
    pub constituent_map: Option<HashMap<TypeId, TypeId>>,
    pub common_properties: Option<List<SymbolId>>,
}

#[derive(Default)]
pub struct IntersectionType {
    pub types: Vec<TypeId>,
    pub resolved_properties: Option<List<SymbolId>>,
    pub resolved_index_type: TypeId,
    pub resolved_string_index_type: TypeId,
    pub resolved_apparent_type: TypeId,
    pub unique_literal_instantiation: TypeId,
    pub property_cache: TableId,
    pub property_cache_without_object_function_property_augment: TableId,
    pub resolved: Option<Rc<Resolved>>,
}

#[derive(Default)]
pub struct TypeParameter {
    pub constraint: TypeId,
    pub default: TypeId,
    pub resolved_default_type: TypeId,
    pub target: TypeId,
    pub mapper: MapperId,
    pub is_this_type: bool,
    pub resolved_index_type: TypeId,
    pub resolved_string_index_type: TypeId,
}

pub struct ConditionalRoot {
    pub node: Node,
    pub check_type: TypeId,
    pub extends_type: TypeId,
    pub is_distributive: bool,
    pub infer_type_parameters: Option<List<TypeId>>,
    pub outer_type_parameters: Option<List<TypeId>>,
    pub instantiations: std::cell::RefCell<HashMap<String, TypeId>>,
    pub alias_symbol: SymbolId,
    pub alias_type_arguments: Option<List<TypeId>>,
}

#[derive(Default)]
pub struct ConditionalType {
    pub root: Option<Rc<ConditionalRoot>>,
    pub check_type: TypeId,
    pub extends_type: TypeId,
    pub mapper: MapperId,
    pub combined_mapper: MapperId,
    pub resolved_true_type: TypeId,
    pub resolved_false_type: TypeId,
    pub resolved_inferred_true_type: TypeId,
    pub resolved_default_constraint: TypeId,
    pub resolved_constraint_of_distributive: Option<TypeId>,
}

#[derive(Clone, Debug, Default)]
pub struct Signature {
    pub flags: u32,
    pub declaration: Node,
    pub type_parameters: Option<List<TypeId>>,
    pub parameters: List<SymbolId>,
    pub this_parameter: SymbolId,
    pub resolved_return_type: Option<TypeId>,
    pub resolved_type_predicate: Option<Option<Rc<TypePredicate>>>,
    pub min_argument_count: u32,
    pub resolved_min_argument_count: Option<u32>,
    pub target: SignatureId,
    pub mapper: MapperId,
    pub composite_signatures: Option<List<SignatureId>>,
    /// Whether the composite is a union (else an intersection).
    pub composite_is_union: bool,
    pub mapper_of_composite: MapperId,
    pub erased_signature_cache: SignatureId,
    pub canonical_signature_cache: SignatureId,
    pub base_signature_cache: SignatureId,
    pub implementation_signature_cache: SignatureId,
    pub instantiations: Option<HashMap<String, SignatureId>>,
    pub isolated_signature_type: TypeId,
    pub optional_call_signature_cache: (SignatureId, SignatureId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypePredicate {
    pub kind: u32,
    pub parameter_name: Atom,
    pub parameter_index: i32,
    pub type_: Option<TypeId>,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexInfo {
    pub key_type: TypeId,
    pub type_: TypeId,
    pub is_readonly: bool,
    pub declaration: Node,
    /// `components`: the index of a list in the checker, or 0.
    pub components: u32,
}

/// The functions TypeScript builds mappers from.
#[derive(Clone, Debug)]
pub enum FunctionMapper {
    Restrictive,
    Permissive,
    UniqueLiteral,
    ReportUnreliable,
    ReportUnmeasurable,
    /// `makeFunctionTypeMapper` over a list of type parameters being fixed by inference.
    Fixing(u32),
    NonFixing(u32),
    ReturnMapper(u32),
}

#[derive(Clone, Debug)]
pub enum Thunk {
    Type(TypeId),
    /// The declared type of a symbol, instantiated.
    InstantiatedType(TypeId, MapperId),
    /// The type argument that a type reference has, written or defaulted, for one of its parameters.
    TypeArgument { node: Node, parameters: List<TypeId>, index: usize },
}

#[derive(Clone, Debug)]
pub enum TypeMapper {
    Simple { source: TypeId, target: TypeId },
    Array { sources: List<TypeId>, targets: Option<List<TypeId>> },
    Deferred { sources: List<TypeId>, targets: List<Thunk> },
    Function(FunctionMapper),
    Composite { first: MapperId, second: MapperId },
    Merged { first: MapperId, second: MapperId },
}

/// The element access `base["name"]` as the flow analysis of a destructured value sees it.
pub(crate) struct SyntheticAccess {
    pub base: Node,
    pub name: Vec<u16>,
    pub flow: rustaco_ts_binder::FlowId,
    /// The pattern element the value is taken into.
    pub location: Node,
}
