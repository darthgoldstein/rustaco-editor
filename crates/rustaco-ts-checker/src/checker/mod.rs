//! A port of TypeScript 5.9.3's type checker (`checker.ts`). One checker reads an immutable
//! [`Program`] and owns every object it makes, so checkers can run over different files in
//! parallel.

pub mod data;
mod access;
mod awaited;
mod binary;
mod calls;
mod check;
mod check_decls;
mod classes;
mod conditional;
mod constraints;
mod contextual;
mod declaration_order;
mod declared;
mod decorators;
mod destructuring;
mod enums;
mod expressions;
mod flow;
mod functions;
mod index_types;
mod inference;
mod intersections;
mod iteration;
mod imports;
mod jsx;
mod flow_refs;
mod flow_types;
mod grammar;
mod names;
mod instantiate;
mod members;
mod modules;
mod statements;
mod late;
mod literals;
mod mapped;
mod nodes;
mod print;
mod properties;
mod resolve;
mod stubs;
mod symbol_types;
mod relations;
mod signatures;
mod symbols;
mod templates;
mod this;
mod tuples;
mod type_nodes;
mod union_members;
mod location;
mod suggestions;
mod unused;
mod widening;
mod types;

use std::collections::{HashMap, HashSet};

use rustaco_ts_syntax::ast::{Atom, Atoms};
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::utilities as u;

use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{object_flags, symbol_flags, type_flags};
use crate::program::Program;
pub use data::*;

/// The names TypeScript's own symbols and members have.
pub struct Names {
    pub empty: Atom,
    pub undefined: Atom,
    pub unknown: Atom,
    pub arguments: Atom,
    pub require: Atom,
    pub global_this: Atom,
    pub resolving: Atom,
    pub default: Atom,
    pub export_equals: Atom,
    pub export_star: Atom,
    pub type_: Atom,
    pub constructor: Atom,
    pub call: Atom,
    pub new: Atom,
    pub index: Atom,
    pub const_: Atom,
    pub exports: Atom,
    pub this: Atom,
    pub length: Atom,
    pub prototype: Atom,
    pub computed: Atom,
}

impl Names {
    fn new(atoms: &mut Atoms) -> Names {
        let mut a = |s: &str| atoms.intern(&s.encode_utf16().collect::<Vec<_>>());
        Names {
            empty: a(""),
            undefined: a("undefined"),
            unknown: a("unknown"),
            arguments: a("arguments"),
            require: a("require"),
            global_this: a("globalThis"),
            resolving: a("__resolving__"),
            default: a("default"),
            export_equals: a("export="),
            export_star: a("__export"),
            type_: a("__type"),
            constructor: a("__constructor"),
            call: a("__call"),
            new: a("__new"),
            index: a("__index"),
            const_: a("const"),
            exports: a("exports"),
            this: a("this"),
            length: a("length"),
            prototype: a("prototype"),
            computed: a("__computed"),
        }
    }
}

pub struct Checker<'p> {
    pub program: &'p Program,
    /// The program's atoms and those the checker makes.
    pub atoms: Atoms,
    pub names: Names,
    pub symbols: Vec<Symbol>,
    pub tables: Vec<SymbolTable>,
    /// The first checker symbol and table of each file's binder symbols and tables.
    symbol_base: Vec<u32>,
    table_base: Vec<u32>,
    pub types: Vec<Type>,
    pub signatures: Vec<Signature>,
    pub mappers: Vec<TypeMapper>,
    pub index_infos: Vec<IndexInfo>,

    pub globals: TableId,
    pub empty_symbols: TableId,
    pub undefined_symbol: SymbolId,
    pub global_this_symbol: SymbolId,
    pub arguments_symbol: SymbolId,
    pub require_symbol: SymbolId,
    pub unknown_symbol: SymbolId,
    pub resolving_symbol: SymbolId,

    pub intrinsics: types::Intrinsics,
    pub(crate) string_literal_types: HashMap<Atom, TypeId>,
    pub(crate) number_literal_types: HashMap<u64, TypeId>,
    pub(crate) big_int_literal_types: HashMap<(bool, Atom), TypeId>,
    pub(crate) union_types: HashMap<String, TypeId>,
    pub(crate) union_of_union_types: HashMap<String, TypeId>,
    pub(crate) intersection_types: HashMap<String, TypeId>,
    pub(crate) subtype_reductions: HashMap<String, Vec<TypeId>>,
    pub(crate) promised_types: HashMap<TypeId, TypeId>,
    pub(crate) enum_literal_types: HashMap<(SymbolId, bool, u64), TypeId>,
    /// Computed enum type to its (fresh, regular) pair.
    pub(crate) computed_enum_types: HashMap<TypeId, (TypeId, TypeId)>,
    pub(crate) enum_member_origin: HashMap<Node, (bool, bool)>,
    pub(crate) assertion_expression_types: HashMap<Node, TypeId>,
    /// The patterns that contextual types are being made from.
    pub(crate) contextual_binding_patterns: Vec<Node>,
    pub(crate) renamed_binding_elements_in_types: Vec<Node>,
    pub(crate) iteration_types_cache: HashMap<(TypeId, iteration::IterationCache), Option<iteration::IterationTypes>>,
    /// Flow nodes made while checking; their ids start at `flow_types::SYNTHETIC_FLOW`.
    pub(crate) synthetic_flows: Vec<rustaco_ts_binder::FlowNode>,
    pub(crate) synthetic_accesses: Vec<SyntheticAccess>,
    pub(crate) suggestion_diagnostics: Vec<Diagnostic>,
    pub(crate) index_symbol_copies: HashMap<(SymbolId, Vec<Node>), SymbolId>,
    pub(crate) nested_convertible_functions: HashSet<Node>,
    /// The parameter whose variance annotation is being checked, which names the marker types.
    pub(crate) variance_type_parameter: TypeId,
    /// `simplifiedForReading` and `simplifiedForWriting`, by (type, writing).
    pub(crate) simplified_types: HashMap<(TypeId, bool), TypeId>,
    pub(crate) instantiation_expression_types: HashMap<(Node, TypeId), TypeId>,
    pub(crate) reported_properties: HashSet<(Node, TypeId)>,
    pub(crate) awaited_types: HashMap<TypeId, TypeId>,
    pub(crate) awaited_type_stack: Vec<TypeId>,
    pub(crate) inference_contexts: Vec<inference::InferenceContext>,
    pub(crate) inference_context_stack: Vec<(Node, u32)>,
    pub(crate) unknown_signature: SignatureId,
    pub(crate) any_signature: SignatureId,
    /// The narrowed decorator contexts, by `private`, `static` and the name's type.
    /// Template literal types by their placeholders and texts.
    /// String mapping types by mapping and type.
    pub(crate) string_mapping_types: HashMap<(SymbolId, TypeId), TypeId>,
    pub(crate) template_literal_types: HashMap<(Vec<TypeId>, Vec<Atom>), TypeId>,
    pub(crate) substitution_types: HashMap<(TypeId, TypeId), TypeId>,
    pub(crate) reverse_mapped_cache: HashMap<(TypeId, TypeId, TypeId), Option<TypeId>>,
    pub(crate) reverse_homomorphic_mapped: HashMap<(TypeId, TypeId, TypeId), Option<TypeId>>,
    pub(crate) reverse_mapped_source_stack: Vec<TypeId>,
    pub(crate) reverse_mapped_target_stack: Vec<TypeId>,
    pub(crate) reverse_expanding_flags: u32,
    pub(crate) decorator_context_overrides: HashMap<(bool, bool, TypeId), TypeId>,
    pub(crate) resolving_signature: SignatureId,
    pub(crate) silent_never_signature: SignatureId,

    pub(crate) node_links: HashMap<Node, NodeLinks>,
    pub(crate) resolution_targets: Vec<(symbol_types::Target, symbol_types::Resolving)>,
    pub(crate) resolution_results: Vec<bool>,
    pub(crate) resolution_start: usize,
    pub(crate) current_node: Node,
    pub(crate) instantiation_depth: u32,
    pub(crate) instantiation_count: u64,
    pub(crate) total_instantiation_count: u64,
    pub(crate) active_mappers: Vec<(MapperId, HashMap<String, TypeId>)>,
    pub(crate) outofband_variance_marker: Vec<u32>,
    pub(crate) unresolved_symbols: HashMap<Atom, SymbolId>,
    pub(crate) error_types: HashMap<String, TypeId>,
    pub(crate) permissive_mapper: MapperId,
    pub(crate) restrictive_mapper: MapperId,
    pub(crate) report_unreliable_mapper: MapperId,
    pub(crate) report_unmeasurable_mapper: MapperId,
    pub(crate) unique_literal_mapper: MapperId,

    pub(crate) any_array_type: TypeId,
    pub(crate) auto_array_type: TypeId,
    pub(crate) any_readonly_array_type: TypeId,
    pub(crate) any_base_type_index_info: IndexInfoId,
    pub(crate) enum_number_index_info: IndexInfoId,
    pub(crate) global_array_type: TypeId,
    pub(crate) global_readonly_array_type: TypeId,
    pub(crate) global_object_type: TypeId,
    pub(crate) global_function_type: TypeId,
    pub(crate) global_callable_function_type: TypeId,
    pub(crate) global_newable_function_type: TypeId,
    pub(crate) global_string_type: TypeId,
    pub(crate) global_number_type: TypeId,
    pub(crate) global_boolean_type: TypeId,
    pub(crate) global_reg_exp_type: TypeId,
    pub(crate) empty_string_type: TypeId,
    pub(crate) zero_type: TypeId,
    pub(crate) zero_big_int_type: TypeId,
    pub(crate) typeof_type: TypeId,
    pub(crate) global_this_type: TypeId,
    pub(crate) deferred_globals: HashMap<&'static str, TypeId>,

    pub(crate) flow: flow::FlowState,
    pub(crate) tuple_types: HashMap<String, TypeId>,
    /// The contextual types pushed while checking, with whether each was only a cache.
    pub(crate) contextual_types: Vec<(Node, Option<TypeId>, bool)>,
    pub(crate) discriminated_contextual_types: HashMap<(Node, TypeId), TypeId>,
    /// The `JSX` container of each file's automatic runtime, and its fragment type.
    pub(crate) jsx_implicit_imports: HashMap<u32, SymbolId>,
    pub(crate) jsx_fragment_types: HashMap<u32, TypeId>,
    /// The destructuring patterns types were made from (`type.pattern`).
    pub(crate) binding_pattern_types: HashMap<TypeId, Node>,
    pub(crate) widening_contexts: Vec<widening::WideningContext>,
    pub(crate) generic_index_types: HashMap<(TypeId, bool), TypeId>,
    pub(crate) indexed_access_types: HashMap<String, TypeId>,
    pub(crate) undefined_properties: HashMap<rustaco_ts_syntax::ast::Atom, SymbolId>,
    pub(crate) array_literal_types: HashMap<TypeId, TypeId>,
    pub(crate) regular_object_literal_types: HashMap<TypeId, TypeId>,
    /// The results of each relation, by the key of the pair.
    pub(crate) relation_caches: [HashMap<String, u32>; 5],
    /// The types made with marker type arguments to measure variances.
    pub(crate) marker_types: std::collections::HashSet<TypeId>,
    pub(crate) in_variance_computation: bool,
    /// Whether names are being looked up to suggest one.
    pub(crate) suggesting: bool,
    pub(crate) suggestion_count: u32,
    pub(crate) deferred_nodes: HashMap<Node, Vec<Node>>,
    pub(crate) potentially_unused: HashMap<u32, Vec<Node>>,

    pub diagnostics: Vec<Diagnostic>,
}

/// `NodeLinks`.
#[derive(Default)]
pub(crate) struct NodeLinks {
    /// `decoratorSignature` of a decorated declaration; the any signature stands for none.
    pub decorator_signature: Option<SignatureId>,
    pub flags: u32,
    pub resolved_type: Option<TypeId>,
    pub resolved_symbol: Option<SymbolId>,
    pub effects_signature: Option<Option<SignatureId>>,
    pub is_exhaustive: Option<u8>,

    pub switch_types: Option<List<TypeId>>,
    pub resolved_signature: Option<SignatureId>,
    pub outer_type_parameters: Option<List<TypeId>>,
    pub parameter_initializer_contains_undefined: Option<bool>,
    pub context_free_type: Option<TypeId>,
    pub enum_member_value: Option<LiteralValue>,
    pub is_visible: Option<bool>,
    pub has_reported_statement_in_ambient_context: bool,
    pub skip_direct_inference: bool,
    /// How an intrinsic element's name resolved, and its attributes type.
    pub jsx_flags: u8,
    pub jsx_attributes_type: Option<TypeId>,
}

impl<'p> Checker<'p> {
    pub fn new(program: &'p Program) -> Checker<'p> {
        let mut atoms = program.atoms.clone();
        let names = Names::new(&mut atoms);
        let mut checker = Checker {
            program,
            atoms,
            names,
            symbols: vec![Symbol::default()],
            tables: vec![SymbolTable::default()],
            symbol_base: Vec::new(),
            table_base: Vec::new(),
            types: Vec::new(),
            signatures: vec![Signature::default()],
            mappers: vec![TypeMapper::Array { sources: empty_list(), targets: None }],
            index_infos: vec![IndexInfo { key_type: 0, type_: 0, is_readonly: false, declaration: Node::NONE, components: 0 }],
            globals: 0,
            empty_symbols: 0,
            undefined_symbol: 0,
            global_this_symbol: 0,
            arguments_symbol: 0,
            require_symbol: 0,
            unknown_symbol: 0,
            resolving_symbol: 0,
            intrinsics: types::Intrinsics::default(),
            string_literal_types: HashMap::new(),
            number_literal_types: HashMap::new(),
            big_int_literal_types: HashMap::new(),
            union_types: HashMap::new(),
            union_of_union_types: HashMap::new(),
            intersection_types: HashMap::new(),
            subtype_reductions: HashMap::new(),
            promised_types: HashMap::new(),
            enum_literal_types: HashMap::new(),
            computed_enum_types: HashMap::new(),
            enum_member_origin: HashMap::new(),
            assertion_expression_types: HashMap::new(),
            contextual_binding_patterns: Vec::new(),
            renamed_binding_elements_in_types: Vec::new(),
            iteration_types_cache: HashMap::new(),
            synthetic_flows: Vec::new(),
            synthetic_accesses: Vec::new(),
            suggestion_diagnostics: Vec::new(),
            index_symbol_copies: Default::default(),
            nested_convertible_functions: Default::default(),
            variance_type_parameter: 0,
            simplified_types: HashMap::new(),
            instantiation_expression_types: HashMap::new(),
            reported_properties: Default::default(),
            awaited_types: HashMap::new(),
            awaited_type_stack: Vec::new(),
            // Context 0 stands for none.
            inference_contexts: vec![inference::InferenceContext::none()],
            inference_context_stack: Vec::new(),
            unknown_signature: 0,
            any_signature: 0,
            string_mapping_types: HashMap::new(),
            template_literal_types: HashMap::new(),
            substitution_types: HashMap::new(),
            reverse_mapped_cache: HashMap::new(),
            reverse_homomorphic_mapped: HashMap::new(),
            reverse_mapped_source_stack: Vec::new(),
            reverse_mapped_target_stack: Vec::new(),
            reverse_expanding_flags: 0,
            decorator_context_overrides: HashMap::new(),
            resolving_signature: 0,
            silent_never_signature: 0,
            node_links: HashMap::new(),
            resolution_targets: Vec::new(),
            resolution_results: Vec::new(),
            resolution_start: 0,
            current_node: Node::NONE,
            instantiation_depth: 0,
            instantiation_count: 0,
            total_instantiation_count: 0,
            active_mappers: Vec::new(),
            outofband_variance_marker: Vec::new(),
            unresolved_symbols: HashMap::new(),
            error_types: HashMap::new(),
            permissive_mapper: 0,
            restrictive_mapper: 0,
            unique_literal_mapper: 0,
            report_unreliable_mapper: 0,
            report_unmeasurable_mapper: 0,
            any_array_type: 0,
            auto_array_type: 0,
            any_readonly_array_type: 0,
            any_base_type_index_info: 0,
            enum_number_index_info: 0,
            global_array_type: 0,
            global_readonly_array_type: 0,
            global_object_type: 0,
            global_function_type: 0,
            global_callable_function_type: 0,
            global_newable_function_type: 0,
            global_string_type: 0,
            global_number_type: 0,
            global_boolean_type: 0,
            global_reg_exp_type: 0,
            empty_string_type: 0,
            zero_type: 0,
            zero_big_int_type: 0,
            typeof_type: 0,
            global_this_type: 0,
            deferred_globals: HashMap::new(),
            flow: Default::default(),
            contextual_types: Vec::new(),
            discriminated_contextual_types: HashMap::new(),
            jsx_implicit_imports: HashMap::new(),
            jsx_fragment_types: HashMap::new(),
            binding_pattern_types: HashMap::new(),
            widening_contexts: Vec::new(),
            generic_index_types: HashMap::new(),
            indexed_access_types: HashMap::new(),
            undefined_properties: HashMap::new(),
            array_literal_types: HashMap::new(),
            regular_object_literal_types: HashMap::new(),
            tuple_types: HashMap::new(),
            relation_caches: Default::default(),
            marker_types: Default::default(),
            in_variance_computation: false,
            suggesting: false,
            suggestion_count: 0,
            deferred_nodes: HashMap::new(),
            potentially_unused: HashMap::new(),
            diagnostics: Vec::new(),
        };
        checker.load_symbols();
        checker.create_builtin_symbols();
        checker.create_intrinsic_types();
        checker.create_mappers_and_index_infos();
        checker.create_literal_constants();
        checker.initialize_globals();
        checker
    }

    pub fn atom(&mut self, text: &str) -> Atom {
        let units: Vec<u16> = text.encode_utf16().collect();
        self.atoms.intern(&units)
    }

    pub fn atom_text(&self, atom: Atom) -> String {
        String::from_utf16_lossy(self.atoms.get(atom))
    }

    pub(crate) fn unported(&self, what: &str) -> ! {
        panic!("unported: {what}")
    }

    /// `createDiagnosticForNode`.
    pub(crate) fn diagnostic_for_node(&mut self, node: Node, message: Message, args: &[&[u16]]) -> Diagnostic {
        let chain = MessageChain::new(message, args);
        self.diagnostic_for_node_from_chain(node, chain)
    }

    pub(crate) fn diagnostic_for_node_from_chain(&mut self, node: Node, chain: MessageChain) -> Diagnostic {
        if node.is_none() {
            return Diagnostic::new(None, 0, 0, chain);
        }
        let (start, length) = u::error_span_for_node(self.tree(node), self.source(node), node.id);
        Diagnostic::new(Some(node.file as usize), start as u32, length as u32, chain)
    }

    /// `error`: adds a diagnostic for a node.
    pub(crate) fn error(&mut self, node: Node, message: Message, args: &[&[u16]]) -> usize {
        let diagnostic = self.diagnostic_for_node(node, message, args);
        self.add_diagnostic(diagnostic)
    }

    pub(crate) fn add_diagnostic(&mut self, diagnostic: Diagnostic) -> usize {
        self.diagnostics.push(diagnostic);
        self.diagnostics.len() - 1
    }

    pub(crate) fn symbol(&self, s: SymbolId) -> &Symbol {
        &self.symbols[s as usize]
    }

    pub(crate) fn sym(&mut self, s: SymbolId) -> &mut Symbol {
        &mut self.symbols[s as usize]
    }

    pub(crate) fn links(&self, s: SymbolId) -> &SymbolLinks {
        &self.symbols[s as usize].links
    }

    pub(crate) fn links_mut(&mut self, s: SymbolId) -> &mut SymbolLinks {
        &mut self.symbols[s as usize].links
    }

    pub(crate) fn ty(&self, t: TypeId) -> &Type {
        &self.types[t as usize - 1]
    }

    pub(crate) fn ty_mut(&mut self, t: TypeId) -> &mut Type {
        &mut self.types[t as usize - 1]
    }

    pub(crate) fn flags(&self, t: TypeId) -> u32 {
        self.ty(t).flags
    }

    pub(crate) fn object_flags(&self, t: TypeId) -> u32 {
        let ty = self.ty(t);
        if ty.flags & (type_flags::UNION_OR_INTERSECTION | type_flags::OBJECT) != 0 || ty.flags & 0 != 0 {
            ty.object_flags
        } else {
            0
        }
    }

    pub(crate) fn symbol_flags_of(&self, s: SymbolId) -> u32 {
        self.symbol(s).flags
    }

    pub(crate) fn has_object_flags(&self, t: TypeId, flags: u32) -> bool {
        self.ty(t).object_flags & flags != 0
    }

    pub(crate) fn is_reference_type(&self, t: TypeId) -> bool {
        self.flags(t) & type_flags::OBJECT != 0 && self.ty(t).object_flags & object_flags::REFERENCE != 0
    }

    pub(crate) fn is_alias_symbol(&self, s: SymbolId) -> bool {
        self.symbol(s).flags & symbol_flags::ALIAS != 0
    }
}

impl<'p> Checker<'p> {
    fn create_literal_constants(&mut self) {
        let empty = self.names.empty;
        self.empty_string_type = self.get_string_literal_type(empty);
        self.zero_type = self.get_number_literal_type(0.0);
        let zero = self.atom("0");
        self.zero_big_int_type = self.get_big_int_literal_type(false, zero);
        let mut names = Vec::new();
        for name in ["string", "number", "bigint", "boolean", "symbol", "undefined", "object", "function"] {
            let atom = self.atom(name);
            names.push(self.get_string_literal_type(atom));
        }
        self.typeof_type = self.get_union_type(&names);
    }

    fn create_mappers_and_index_infos(&mut self) {
        self.restrictive_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::Restrictive));
        self.permissive_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::Permissive));
        self.unique_literal_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::UniqueLiteral));
        self.report_unreliable_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::ReportUnreliable));
        self.report_unmeasurable_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::ReportUnmeasurable));
        let (number, string, any) = (self.intrinsics.number, self.intrinsics.string, self.intrinsics.any);
        self.enum_number_index_info = self.create_index_info(number, string, true, Node::NONE, 0);
        self.any_base_type_index_info = self.create_index_info(string, any, false, Node::NONE, 0);
    }

    pub(crate) fn create_index_info(
        &mut self,
        key_type: TypeId,
        type_: TypeId,
        is_readonly: bool,
        declaration: Node,
        components: u32,
    ) -> IndexInfoId {
        self.index_infos.push(IndexInfo { key_type, type_, is_readonly, declaration, components });
        (self.index_infos.len() - 1) as IndexInfoId
    }

    pub(crate) fn node_links(&mut self, node: Node) -> &mut NodeLinks {
        self.node_links.entry(node).or_default()
    }

    pub(crate) fn node_links_mut(&mut self, node: Node) -> &mut NodeLinks {
        self.node_links.entry(node).or_default()
    }

    /// The global types of `initializeTypeChecker`, in its order.
    pub(crate) fn initialize_global_types(&mut self) {
        let error = self.intrinsics.error;
        self.unknown_signature =
            self.create_signature(Signature { resolved_return_type: Some(error), ..Default::default() });
        let any = self.intrinsics.any;
        self.any_signature = self.create_signature(Signature { resolved_return_type: Some(any), ..Default::default() });
        self.resolving_signature =
            self.create_signature(Signature { resolved_return_type: Some(any), ..Default::default() });
        let silent = self.intrinsics.silent_never;
        self.silent_never_signature =
            self.create_signature(Signature { resolved_return_type: Some(silent), ..Default::default() });
        let undefined = self.undefined_symbol;
        self.links_mut(undefined).type_ = Some(self.intrinsics.undefined_widening);
        let arguments = self.arguments_symbol;
        let i_arguments = self.get_global_type("IArguments", 0, true);
        self.links_mut(arguments).type_ = Some(i_arguments);
        let unknown = self.unknown_symbol;
        self.links_mut(unknown).type_ = Some(self.intrinsics.error);
        let global_this = self.global_this_symbol;
        let this_type = self.create_object_type(crate::generated::flags::object_flags::ANONYMOUS, global_this);
        self.links_mut(global_this).type_ = Some(this_type);
        self.global_array_type = self.get_global_type("Array", 1, true);
        self.global_object_type = self.get_global_type("Object", 0, true);
        self.global_function_type = self.get_global_type("Function", 0, true);
        let strict = self.program.options.strict_bind_call_apply();
        let callable = if strict { self.get_global_type("CallableFunction", 0, true) } else { 0 };
        self.global_callable_function_type = if callable != 0 { callable } else { self.global_function_type };
        let newable = if strict { self.get_global_type("NewableFunction", 0, true) } else { 0 };
        self.global_newable_function_type = if newable != 0 { newable } else { self.global_function_type };
        self.global_string_type = self.get_global_type("String", 0, true);
        self.global_number_type = self.get_global_type("Number", 0, true);
        self.global_boolean_type = self.get_global_type("Boolean", 0, true);
        self.global_reg_exp_type = self.get_global_type("RegExp", 0, true);
        self.any_array_type = self.create_array_type(self.intrinsics.any, false);
        self.auto_array_type = self.create_array_type(self.intrinsics.auto, false);
        if self.auto_array_type == self.intrinsics.empty_object {
            let empty = self.empty_symbols;
            self.auto_array_type = self.create_anonymous_type(0, empty, empty_list(), empty_list(), empty_list());
        }
        let readonly = self.get_global_type_or_zero("ReadonlyArray", 1);
        self.global_readonly_array_type = if readonly != 0 { readonly } else { self.global_array_type };
        self.any_readonly_array_type = if self.global_readonly_array_type != 0 {
            let any = self.intrinsics.any;
            self.create_type_from_generic_global_type(self.global_readonly_array_type, vec![any])
        } else {
            self.any_array_type
        };
        self.global_this_type = self.get_global_type_or_zero("ThisType", 1);
    }

    pub(crate) fn get_global_symbol(&mut self, name: &str, meaning: u32, report: bool) -> SymbolId {
        let name = self.atom(name);
        let message = if report {
            Some(if meaning == symbol_flags::VALUE {
                rustaco_ts_syntax::diagnostics::Cannot_find_global_value_0
            } else {
                rustaco_ts_syntax::diagnostics::Cannot_find_global_type_0
            })
        } else {
            None
        };
        self.resolve_name(Node::NONE, name, meaning, message, false, false)
    }

    pub(crate) fn get_global_type(&mut self, name: &str, arity: usize, report: bool) -> TypeId {
        let symbol = self.get_global_symbol(name, symbol_flags::TYPE, report);
        if symbol != 0 || report {
            self.get_type_of_global_symbol(symbol, arity)
        } else {
            0
        }
    }

    pub(crate) fn is_global_symbol_constructor(&mut self, node: Node) -> bool {
        let symbol = self.node_symbol(node);
        let global = self.get_global_symbol("SymbolConstructor", symbol_flags::TYPE, false);
        global != 0 && symbol != 0 && symbol == global
    }

    pub(crate) fn get_global_record_symbol(&mut self) -> SymbolId {
        self.get_global_type_alias_symbol("Record", 2)
    }

    pub(crate) fn get_global_type_alias_symbol(&mut self, name: &str, arity: usize) -> SymbolId {
        let symbol = self.get_global_symbol(name, symbol_flags::TYPE_ALIAS, true);
        if symbol == 0 {
            return 0;
        }
        self.get_declared_type_of_symbol(symbol);
        let count = self.links(symbol).type_parameters.as_ref().map_or(0, |p| p.len());
        if count != arity {
            let declaration = self.get_declaration_of_kind(symbol, rustaco_ts_syntax::kind::TYPE_ALIAS_DECLARATION);
            let text = self.symbol_name(symbol);
            let expected = declared::utf16(&arity.to_string());
            self.error(declaration, rustaco_ts_syntax::diagnostics::Global_type_0_must_have_1_type_parameter_s, &[&text, &expected]);
            return 0;
        }
        symbol
    }

    pub(crate) fn get_global_type_or_zero(&mut self, name: &str, arity: usize) -> TypeId {
        self.get_global_type(name, arity, false)
    }

    fn get_type_of_global_symbol(&mut self, symbol: SymbolId, arity: usize) -> TypeId {
        let fallback = if arity != 0 { self.intrinsics.empty_generic } else { self.intrinsics.empty_object };
        if symbol == 0 {
            return fallback;
        }
        let t = self.get_declared_type_of_symbol(symbol);
        let declaration = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&d| {
                matches!(
                    self.kind(d),
                    rustaco_ts_syntax::kind::CLASS_DECLARATION
                        | rustaco_ts_syntax::kind::INTERFACE_DECLARATION
                        | rustaco_ts_syntax::kind::ENUM_DECLARATION
                )
            })
            .unwrap_or(Node::NONE);
        if self.flags(t) & type_flags::OBJECT == 0 {
            let name = self.atoms.get(self.symbol(symbol).name).to_vec();
            self.error(declaration, rustaco_ts_syntax::diagnostics::Global_type_0_must_be_a_class_or_interface_type, &[&name]);
            return fallback;
        }
        if self.object(t).type_parameters.as_ref().map_or(0, |p| p.len()) != arity {
            let name = self.atoms.get(self.symbol(symbol).name).to_vec();
            let count = arity.to_string().encode_utf16().collect::<Vec<_>>();
            self.error(declaration, rustaco_ts_syntax::diagnostics::Global_type_0_must_have_1_type_parameter_s, &[&name, &count]);
            return fallback;
        }
        t
    }
}
