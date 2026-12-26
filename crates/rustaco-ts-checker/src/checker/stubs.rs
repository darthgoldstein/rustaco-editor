//! What is not ported yet. Each call panics with its name, so the oracle runs say what to port next.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostic::Message;

use super::data::*;
use super::Checker;
use crate::diagnostics::MessageChain;

macro_rules! stubs {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        impl<'p> Checker<'p> {
            $(
                #[allow(clippy::too_many_arguments)]
                pub(crate) fn $name(&mut self, $(_: $arg),*) $(-> $ret)? {
                    self.unported(stringify!($name))
                }
            )*
        }
    };
}

stubs! {
    get_constraint_of_indexed_access(TypeId) -> TypeId;
    get_constraint_of_conditional_type(TypeId) -> TypeId;
    get_constraint_from_conditional_type(TypeId) -> TypeId;
    get_substitution_intersection(TypeId) -> TypeId;
    substitute_indexed_mapped_type(TypeId, TypeId) -> TypeId;
    is_mapped_type_generic_indexed_access(TypeId) -> bool;
    get_indexed_access_type(TypeId, TypeId) -> TypeId;
    get_indexed_access_type_or_undefined(TypeId, TypeId, u32) -> Option<TypeId>;
    get_simplified_indexed_access_type(TypeId, bool) -> TypeId;
    get_simplified_conditional_type(TypeId, bool) -> TypeId;
    get_modifiers_type_from_mapped_type(TypeId) -> TypeId;
    signature_to_string(SignatureId, bool) -> Vec<u16>;
    type_predicate_to_string(&TypePredicate) -> Vec<u16>;
    instantiate_signature_in_context_of(SignatureId, SignatureId) -> SignatureId;
    is_partial_mapped_type(TypeId) -> bool;
    get_index_type_ex(TypeId, u32) -> TypeId;
    should_defer_index_type(TypeId, u32) -> bool;
    create_promise_type(TypeId) -> TypeId;
    has_no_default_lib(Node) -> bool;
    get_type_predicate_from_body(Node) -> Option<std::rc::Rc<TypePredicate>>;
    get_widened_type_for_assignment_declaration(SymbolId, TypeId) -> TypeId;
    get_intersection_type(&[TypeId]) -> TypeId;
    get_intersection_type_ex(&[TypeId], u32, SymbolId, Option<List<TypeId>>) -> TypeId;
    type_to_string(TypeId) -> Vec<u16>;
    type_to_string_ex(TypeId, Node, u32) -> Vec<u16>;
    get_type_for_declaration_from_js_doc_comment(Node) -> Option<TypeId>;
    get_substitution_type(TypeId, TypeId) -> TypeId;
    get_string_mapping_type(SymbolId, TypeId) -> TypeId;
    get_return_type_from_body(Node, u32) -> TypeId;
    get_no_infer_type(TypeId) -> TypeId;
    get_index_type(TypeId) -> TypeId;
    apply_fixing_mapper(u32, TypeId, bool) -> TypeId;
    resolve_union_type_members(TypeId);
    resolve_intersection_type_members(TypeId);
    remove_missing_type(TypeId, bool) -> TypeId;
    is_global_symbol_constructor(Node) -> bool;
    get_type_from_template_type_node(Node) -> TypeId;
    get_type_from_mapped_type_node(Node) -> TypeId;
    get_type_from_infer_type_node(Node) -> TypeId;
    get_type_from_indexed_access_type_node(Node) -> TypeId;
    get_type_from_conditional_type_node(Node) -> TypeId;
    get_template_literal_type(&[Atom], &[TypeId]) -> TypeId;
    get_symbol_of_expando(Node) -> SymbolId;
    get_instantiated_constructors_for_type_arguments(TypeId, &[Node], Node) -> Vec<SignatureId>;
    get_infer_type_parameters(Node) -> Vec<TypeId>;
    get_indexed_access_type_ex(TypeId, TypeId, u32, Node, SymbolId, Option<List<TypeId>>) -> TypeId;
    get_global_es_symbol_type() -> TypeId;
    get_global_big_int_type() -> TypeId;
    get_conditional_type_instantiation(TypeId, MapperId, bool, SymbolId, Option<List<TypeId>>) -> TypeId;
    get_builtin_iterator_return_type() -> TypeId;
    get_base_type_variable_of_class(SymbolId) -> TypeId;
    check_property_assignment(Node, u32) -> TypeId;
    check_object_literal_method(Node, u32) -> TypeId;
    check_jsx_attribute(Node, u32) -> TypeId;
    check_expression_with_type_arguments(Node) -> TypeId;
    check_expression_for_mutable_location(Node, u32, bool) -> TypeId;
    add_optional_type_marker(TypeId) -> TypeId;
    resolve_untyped_call(Node);
    check_with_statement(Node);
    check_while_statement(Node);
    check_try_statement(Node);
    check_throw_statement(Node);
    check_switch_statement(Node);
    check_module_declaration(Node);
    check_labeled_statement(Node);
    check_jsx_self_closing_element_deferred(Node);
    check_jsx_element_deferred(Node);
    check_interface_declaration(Node);
    check_import_type(Node);
    check_import_equals_declaration(Node);
    check_import_declaration(Node);
    check_if_statement(Node);
    check_grammar_binding_element(Node);
    check_function_expression_or_object_literal_method_deferred(Node);
    check_for_statement(Node);
    check_for_of_statement(Node);
    check_for_in_statement(Node);
    check_external_module_exports(Node);
    check_export_declaration(Node);
    check_export_assignment(Node);
    check_enum_member(Node);
    check_enum_declaration(Node);
    check_do_statement(Node);
    check_class_expression_deferred(Node);
    check_class_declaration(Node);
    check_break_or_continue_statement(Node);
    check_assertion_deferred(Node);
    check_alias_symbol(Node);
    resolve_js_doc_member_name(Node);
    check_unused_identifiers(u32);
    get_resolved_signature(Node) -> SignatureId;
    check_right_hand_side_of_for_of(Node) -> TypeId;
    get_regular_type_of_object_literal(TypeId) -> TypeId;
    is_type_strict_subtype_related(TypeId, TypeId) -> bool;
    get_global_record_symbol() -> SymbolId;
    is_function_type(TypeId) -> bool;
    get_widened_type_of_object_literal(TypeId, Option<u32>) -> TypeId;
    create_widening_context(Vec<TypeId>) -> u32;
    should_report_errors_from_widening_with_contextual_signature(Node, u32) -> bool;
    get_contextual_this_parameter_type(Node) -> Option<TypeId>;
    get_contextually_typed_parameter_type(Node) -> Option<TypeId>;
    check_array_literal(Node, u32) -> TypeId;
    check_assertion(Node, u32) -> TypeId;
    check_await_expression(Node) -> TypeId;
    check_binary_expression(Node, u32) -> TypeId;
    check_call_expression(Node, u32) -> TypeId;
    check_class_expression(Node) -> TypeId;
    check_expression_with_contextual_type(Node, TypeId, u32) -> TypeId;
    check_function_expression_or_object_literal_method(Node, u32) -> TypeId;
    check_grammar_regular_expression_literal(Node);
    check_import_call_expression(Node) -> TypeId;
    check_indexed_access(Node, u32) -> TypeId;
    check_jsx_attributes(Node, u32) -> TypeId;
    check_jsx_element(Node) -> TypeId;
    check_jsx_expression(Node, u32) -> TypeId;
    check_jsx_fragment(Node) -> TypeId;
    check_jsx_self_closing_element(Node) -> TypeId;
    check_meta_property(Node) -> TypeId;
    check_non_null_chain(Node) -> TypeId;
    check_object_literal(Node, u32) -> TypeId;
    check_private_identifier_expression(Node) -> TypeId;
    check_property_access_chain(Node, u32) -> TypeId;
    check_property_accessibility(Node, bool, bool, TypeId, SymbolId) -> bool;
    check_property_not_used_before_declaration(SymbolId, Node, Node);
    check_satisfies_expression(Node) -> TypeId;
    check_spread_expression(Node, u32) -> TypeId;
    check_synthetic_expression(Node) -> TypeId;
    check_tagged_template_expression(Node) -> TypeId;
    check_testing_known_truthy_callable_or_awaitable_or_enum_member_type(Node, TypeId, Node);
    check_this_expression(Node) -> TypeId;
    check_yield_expression(Node) -> TypeId;
    evaluate_string(Node) -> Option<Vec<u16>>;
    get_awaited_type(TypeId) -> TypeId;
    get_contextual_type(Node, u32) -> Option<TypeId>;
    get_extract_string_type(TypeId) -> TypeId;
    get_flow_type_in_constructor(SymbolId, Node) -> TypeId;
    get_flow_type_in_static_blocks(SymbolId, Node) -> TypeId;
    get_flow_type_of_property(Node, SymbolId) -> TypeId;
    get_return_type_of_single_non_generic_call_signature(TypeId) -> Option<TypeId>;
    get_return_type_of_single_non_generic_signature_of_call_chain(Node) -> Option<TypeId>;
    get_type_for_binding_element(Node) -> Option<TypeId>;
    get_type_from_binding_pattern(Node, bool, bool) -> TypeId;
    get_type_of_property_in_base_class(SymbolId) -> Option<TypeId>;
    get_write_type_of_symbol(SymbolId) -> TypeId;
    instantiate_contextual_generic_function(Node, TypeId, u32) -> TypeId;
    is_const_context(Node) -> bool;
    is_js_doc_optional_parameter(Node) -> bool;
    is_js_doc_optional_property_like_tag(Node) -> bool;
    is_js_literal_type(TypeId) -> bool;
    is_symbol_or_symbol_for_call(Node) -> bool;
    is_template_literal_context(Node) -> bool;
    is_template_literal_contextual_type(TypeId) -> bool;
    is_this_property_access_in_constructor(Node, SymbolId) -> bool;
    is_this_type_parameter(TypeId) -> bool;
    mark_property_as_referenced(SymbolId, Node, Node, Option<SymbolId>);
    pop_contextual_type();
    push_contextual_type(Node, TypeId, bool);
    report_nonexistent_property(Node, TypeId);
    no_infer_base_type(TypeId) -> TypeId;
    has_contextual_type_with_no_generic_types(Node, u32) -> bool;
    get_symbol_has_instance_method_of_object_type(TypeId) -> Option<TypeId>;
    get_explicit_this_type(Node) -> Option<TypeId>;
    check_super_expression(Node) -> TypeId;
    compute_exhaustive_switch_statement(Node) -> bool;
}
