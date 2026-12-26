//! `checkExpression`: the type of each expression, with the errors found on the way.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::{parse_pseudo_big_int, string_to_number, token_to_string};
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::index_types::access;
use super::declared::utf16;
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{
    check_mode as cm, modifier_flags as mf, node_check_flags as ncf, object_flags as of, symbol_flags as sf, type_facts as facts,
    type_flags as tf, union_reduction,
};

impl<'p> Checker<'p> {
    pub(crate) fn check_expression(&mut self, node: Node, mode: u32) -> TypeId {
        self.check_expression_force_tuple(node, mode, false)
    }

    /// As `check_expression`; `force_tuple` makes an array literal a tuple.
    pub(crate) fn check_expression_force_tuple(&mut self, node: Node, mode: u32, force_tuple: bool) -> TypeId {
        let save = self.current_node;
        self.current_node = node;
        self.instantiation_count = 0;
        let uninstantiated = if force_tuple && self.kind(node) == k::ARRAY_LITERAL_EXPRESSION {
            self.check_array_literal(node, mode, true)
        } else {
            self.check_expression_worker(node, mode)
        };
        let t = self.instantiate_type_with_single_generic_call_signature(node, uninstantiated, mode);
        if self.is_const_enum_object_type(t) {
            self.check_const_enum_access(node, t);
        }
        self.current_node = save;
        t
    }

    pub(crate) fn instantiate_type_with_single_generic_call_signature(&mut self, node: Node, t: TypeId, mode: u32) -> TypeId {
        if mode & (cm::INFERENTIAL | cm::SKIP_GENERIC_FUNCTIONS) != 0 && self.kind(node) != k::QUALIFIED_NAME {
            return self.instantiate_contextual_generic_function(node, t, mode);
        }
        t
    }

    pub(crate) fn is_const_enum_object_type(&self, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        self.object_flags(t) & of::ANONYMOUS != 0 && symbol != 0 && self.symbol(symbol).flags & sf::CONST_ENUM != 0
    }

    fn check_const_enum_access(&mut self, node: Node, _t: TypeId) {
        let parent = self.parent(node);
        let kind = self.kind(node);
        let ok = self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.expression(parent) == node
            || self.kind(parent) == k::ELEMENT_ACCESS_EXPRESSION && self.expression(parent) == node
            || (kind == k::IDENTIFIER || kind == k::QUALIFIED_NAME) && self.is_in_right_side_of_import_or_export_assignment(node)
            || self.kind(parent) == k::TYPE_QUERY && self.child(parent, F::ExprName) == node
            || self.kind(parent) == k::EXPORT_SPECIFIER;
        if !ok {
            self.error(
                node,
                d::const_enums_can_only_be_used_in_property_or_index_access_expressions_or_the_right_hand_side_of_an_import_declaration_or_export_assignment_or_type_query,
                &[],
            );
        }
        if self.program.options.isolated_modules || self.program.options.verbatim_module_syntax {
            self.unported("const enum access under isolatedModules");
        }
    }

    fn is_in_right_side_of_import_or_export_assignment(&self, mut node: Node) -> bool {
        while self.kind(self.parent(node)) == k::QUALIFIED_NAME {
            node = self.parent(node);
        }
        let parent = self.parent(node);
        self.kind(parent) == k::IMPORT_EQUALS_DECLARATION && self.child(parent, F::ModuleReference) == node
            || self.kind(parent) == k::EXPORT_ASSIGNMENT && self.expression(parent) == node
    }

    pub(crate) fn check_expression_cached(&mut self, node: Node, mode: u32) -> TypeId {
        if mode != 0 {
            return self.check_expression(node, mode);
        }
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let save_start = self.flow.loop_start;
        let save_cache = self.flow.type_cache.take();
        self.flow.loop_start = self.flow.loops.len();
        let t = self.check_expression(node, mode);
        self.node_links_mut(node).resolved_type = Some(t);
        self.flow.type_cache = save_cache;
        self.flow.loop_start = save_start;
        t
    }

    pub(crate) fn get_type_of_expression(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.get_quick_type_of_expression(node) {
            return t;
        }
        if let Some(&t) = self.flow.type_cache.as_ref().and_then(|c| c.get(&node)) {
            return t;
        }
        let start = self.flow.invocation_count;
        let t = self.check_expression(node, cm::TYPE_ONLY);
        if self.flow.invocation_count != start {
            self.flow.type_cache.get_or_insert_with(Default::default).insert(node, t);
        }
        t
    }

    pub(crate) fn get_quick_type_of_expression(&mut self, node: Node) -> Option<TypeId> {
        if self.is_in_js_file(node) && !self.js_docs(self.skip_parentheses(node)).is_empty() {
            self.unported("JSDoc type assertions");
        }
        let expression = self.skip_parentheses(node);
        let kind = self.kind(expression);
        if kind == k::AWAIT_EXPRESSION {
            let operand = self.expression(expression);
            return match self.get_quick_type_of_expression(operand) {
                Some(t) => Some(self.get_awaited_type(t)),
                None => None,
            };
        }
        if kind == k::CALL_EXPRESSION
            && self.kind(self.expression(expression)) != k::SUPER_KEYWORD
            && !self.is_require_call(expression, true)
            && !self.is_symbol_or_symbol_for_call(expression)
            && !self.is_import_call(expression)
        {
            return if u::is_optional_chain(self.tree(expression), expression.id) {
                self.get_return_type_of_single_non_generic_signature_of_call_chain(expression)
            } else {
                let callee = self.expression(expression);
                let callee_type = self.check_non_null_expression(callee);
                self.get_return_type_of_single_non_generic_call_signature(callee_type)
            };
        }
        if matches!(kind, k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION) {
            let type_node = self.type_node(expression);
            if !self.is_const_type_reference(type_node) {
                return Some(self.get_type_from_type_node(type_node));
            }
        }
        let original = self.kind(node);
        if matches!(
            original,
            k::NUMERIC_LITERAL
                | k::BIG_INT_LITERAL
                | k::STRING_LITERAL
                | k::REGULAR_EXPRESSION_LITERAL
                | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | k::TRUE_KEYWORD
                | k::FALSE_KEYWORD
        ) {
            return Some(self.check_expression(node, 0));
        }
        None
    }

    pub(crate) fn is_import_call(&self, node: Node) -> bool {
        if self.kind(node) != k::CALL_EXPRESSION {
            return false;
        }
        let expression = self.expression(node);
        // `import.defer(...)` is an import call too.
        self.kind(expression) == k::IMPORT_KEYWORD
            || self.kind(expression) == k::META_PROPERTY
                && self.tree(expression).node(expression.id).aux == u32::from(k::IMPORT_KEYWORD)
                && self.text_u16(self.name(expression)).iter().copied().eq("defer".encode_utf16())
    }

    pub(crate) fn get_context_free_type_of_expression(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).context_free_type {
            return t;
        }
        let any = self.intrinsics.any;
        self.push_contextual_type(node, any, false);
        let t = self.check_expression(node, cm::SKIP_CONTEXT_SENSITIVE);
        self.node_links_mut(node).context_free_type = Some(t);
        self.pop_contextual_type();
        t
    }

    fn check_expression_worker(&mut self, node: Node, mode: u32) -> TypeId {
        match self.kind(node) {
            k::IDENTIFIER => self.check_identifier(node, mode),
            k::PRIVATE_IDENTIFIER => self.check_private_identifier_expression(node),
            k::THIS_KEYWORD => self.check_this_expression(node),
            k::SUPER_KEYWORD => self.check_super_expression(node),
            k::NULL_KEYWORD => self.intrinsics.null_widening,
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::STRING_LITERAL => {
                if self.has_skip_direct_inference_flag(node) {
                    return self.intrinsics.blocked_string;
                }
                let text = self.text(node);
                let literal = self.get_string_literal_type(text);
                self.get_fresh_type_of_literal_type(literal)
            }
            k::NUMERIC_LITERAL => {
                self.check_grammar_numeric_literal(node);
                let value = string_to_number(self.text_u16(node));
                let literal = self.get_number_literal_type(value);
                self.get_fresh_type_of_literal_type(literal)
            }
            k::BIG_INT_LITERAL => {
                self.check_grammar_big_int_literal(node);
                let literal = self.big_int_literal_of(node, false);
                self.get_fresh_type_of_literal_type(literal)
            }
            k::TRUE_KEYWORD => self.intrinsics.true_,
            k::FALSE_KEYWORD => self.intrinsics.false_,
            k::TEMPLATE_EXPRESSION => self.check_template_expression(node),
            k::REGULAR_EXPRESSION_LITERAL => self.check_regular_expression_literal(node),
            k::ARRAY_LITERAL_EXPRESSION => self.check_array_literal(node, mode, false),
            k::OBJECT_LITERAL_EXPRESSION => self.check_object_literal(node, mode),
            k::PROPERTY_ACCESS_EXPRESSION => self.check_property_access_expression(node, mode, false),
            k::QUALIFIED_NAME => self.check_qualified_name(node, mode),
            k::ELEMENT_ACCESS_EXPRESSION => self.check_indexed_access(node, mode),
            k::CALL_EXPRESSION => {
                if self.is_import_call(node) {
                    self.check_import_call_expression(node)
                } else {
                    self.check_call_expression(node, mode)
                }
            }
            k::NEW_EXPRESSION => self.check_call_expression(node, mode),
            k::TAGGED_TEMPLATE_EXPRESSION => self.check_tagged_template_expression(node),
            k::PARENTHESIZED_EXPRESSION => {
                if self.is_in_js_file(node) && !self.js_docs(node).is_empty() {
                    self.unported("JSDoc assertions on parentheses");
                }
                let expression = self.expression(node);
                self.check_expression(expression, mode)
            }
            k::CLASS_EXPRESSION => self.check_class_expression(node),
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => self.check_function_expression_or_object_literal_method(node, mode),
            k::TYPE_OF_EXPRESSION => {
                let expression = self.expression(node);
                self.check_expression(expression, 0);
                self.typeof_type
            }
            k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION => self.check_assertion(node, mode),
            k::NON_NULL_EXPRESSION => {
                if u::is_optional_chain(self.tree(node), node.id) {
                    self.check_non_null_chain(node)
                } else {
                    let expression = self.expression(node);
                    let t = self.check_expression(expression, 0);
                    self.get_non_nullable_type(t)
                }
            }
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => self.check_expression_with_type_arguments(node),
            k::SATISFIES_EXPRESSION => self.check_satisfies_expression(node),
            k::META_PROPERTY => self.check_meta_property(node),
            k::DELETE_EXPRESSION => self.check_delete_expression(node),
            k::VOID_EXPRESSION => {
                self.check_node_deferred(node);
                self.intrinsics.undefined_widening
            }
            k::AWAIT_EXPRESSION => self.check_await_expression(node),
            k::PREFIX_UNARY_EXPRESSION => self.check_prefix_unary_expression(node),
            k::POSTFIX_UNARY_EXPRESSION => self.check_postfix_unary_expression(node),
            k::BINARY_EXPRESSION => self.check_binary_expression(node, mode),
            k::CONDITIONAL_EXPRESSION => self.check_conditional_expression(node, mode),
            k::SPREAD_ELEMENT => self.check_spread_expression(node, mode),
            k::OMITTED_EXPRESSION => self.intrinsics.undefined_widening,
            k::YIELD_EXPRESSION => self.check_yield_expression(node),
            k::SYNTHETIC_EXPRESSION => self.check_synthetic_expression(node),
            k::JSX_EXPRESSION => self.check_jsx_expression(node, mode),
            k::JSX_ELEMENT => self.check_jsx_element(node),
            k::JSX_SELF_CLOSING_ELEMENT => self.check_jsx_self_closing_element(node),
            k::JSX_FRAGMENT => self.check_jsx_fragment(node),
            k::JSX_ATTRIBUTES => self.check_jsx_attributes(node, mode),
            _ => self.intrinsics.error,
        }
    }

    fn big_int_literal_of(&mut self, node: Node, negative: bool) -> TypeId {
        let base10 = parse_pseudo_big_int(self.text_u16(node));
        let atom = self.atom(&base10);
        self.get_big_int_literal_type(negative, atom)
    }

    pub(crate) fn check_grammar_numeric_literal(&mut self, node: Node) {
        let source = u::source_text_of_node(self.tree(node), self.source(node), node.id);
        let fractional = source.contains(&u16::from(b'.'));
        let scientific = self.tree(node).node(node.id).aux & 16 != 0;
        if fractional || scientific {
            return;
        }
        if string_to_number(self.text_u16(node)) <= 9007199254740991.0 {
            return;
        }
        self.suggestion(
            node,
            d::Numeric_literals_with_absolute_values_equal_to_2_53_or_greater_are_too_large_to_be_represented_accurately_as_integers,
            &[],
        );
    }

    fn check_grammar_big_int_literal(&mut self, node: Node) {
        let parent = self.parent(node);
        let literal_type = self.kind(parent) == k::LITERAL_TYPE
            || self.kind(parent) == k::PREFIX_UNARY_EXPRESSION && self.kind(self.parent(parent)) == k::LITERAL_TYPE;
        if !literal_type && self.node_flags(node) & node_flags::AMBIENT == 0 && self.program.options.emit_script_target() < 7 {
            self.grammar_error_on_node(node, d::BigInt_literals_are_not_available_when_targeting_lower_than_ES2020, &[]);
        }
    }

    fn check_regular_expression_literal(&mut self, node: Node) -> TypeId {
        if self.node_links(node).flags & ncf::TYPE_CHECKED == 0 {
            self.node_links_mut(node).flags |= ncf::TYPE_CHECKED;
            self.check_grammar_regular_expression_literal(node);
        }
        self.global_reg_exp_type
    }

    fn check_tagged_template_expression(&mut self, node: Node) -> TypeId {
        // `checkGrammarTaggedTemplateChain`.
        let chain = self.child(node, F::QuestionDotToken).is_some()
            || self.node_flags(node) & node_flags::OPTIONAL_CHAIN != 0;
        if chain {
            let template = self.child(node, F::Template);
            self.grammar_error_on_node(template, d::Tagged_template_expressions_are_not_permitted_in_an_optional_chain, &[]);
        }
        if !chain {
            self.check_grammar_type_arguments(node);
        }
        if self.program.options.emit_script_target() < 2 {
            self.check_external_emit_helpers(node);
        }
        let signature = self.get_resolved_signature(node);
        self.check_deprecated_signature(signature, node);
        self.get_return_type_of_signature(signature)
    }

    fn is_template_literal_context(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(parent) == k::PARENTHESIZED_EXPRESSION && self.is_template_literal_context(parent)
            || self.kind(parent) == k::ELEMENT_ACCESS_EXPRESSION && self.child(parent, F::ArgumentExpression) == node
    }

    fn is_template_literal_contextual_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        flags & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL) != 0
            || flags & tf::INSTANTIABLE_NON_PRIMITIVE != 0 && {
                let mut constraint = self.get_base_constraint_of_type(t);
                if constraint == 0 {
                    constraint = self.intrinsics.unknown;
                }
                self.maybe_type_of_kind(constraint, tf::STRING_LIKE)
            }
    }

    fn check_template_expression(&mut self, node: Node) -> TypeId {
        let head = self.child(node, F::Head);
        let mut texts = vec![self.text(head)];
        let mut types = Vec::new();
        for span in self.elements(node, F::TemplateSpans) {
            let expression = self.expression(span);
            let t = self.check_expression(expression, 0);
            if self.maybe_type_of_kind_considering_base_constraint(t, tf::ES_SYMBOL_LIKE) {
                self.error(
                    expression,
                    d::Implicit_conversion_of_a_symbol_to_a_string_will_fail_at_runtime_Consider_wrapping_this_expression_in_String,
                    &[],
                );
            }
            let literal = self.child(span, F::Literal);
            texts.push(self.text(literal));
            let constraint = self.intrinsics.template_constraint;
            types.push(if self.is_type_assignable_to(t, constraint) { t } else { self.intrinsics.string });
        }
        if self.kind(self.parent(node)) != k::TAGGED_TEMPLATE_EXPRESSION {
            if let Some(value) = self.evaluate_string(node) {
                if !value.is_empty() {
                    let atom = self.atoms.intern(&value);
                    let literal = self.get_string_literal_type(atom);
                    return self.get_fresh_type_of_literal_type(literal);
                }
            }
        }
        if self.is_const_context(node) || self.is_template_literal_context(node) || {
            let contextual = self.get_contextual_type(node, 0).unwrap_or(self.intrinsics.unknown);
            let constituents = self.constituents(contextual);
            constituents.into_iter().any(|c| self.is_template_literal_contextual_type(c))
        } {
            return self.get_template_literal_type(&texts, &types);
        }
        self.intrinsics.string
    }

    pub(crate) fn maybe_type_of_kind_considering_base_constraint(&mut self, t: TypeId, kind: u32) -> bool {
        if self.maybe_type_of_kind(t, kind) {
            return true;
        }
        let constraint = self.get_base_constraint_or_type(t);
        self.maybe_type_of_kind(constraint, kind)
    }

    // ---- identifiers -----------------------------------------------------------------------

    fn check_identifier(&mut self, node: Node, mode: u32) -> TypeId {
        if self.is_this_in_type_query(node) {
            return self.check_this_expression(node);
        }
        let symbol = self.get_resolved_symbol(node);
        if symbol == self.unknown_symbol {
            return self.intrinsics.error;
        }
        self.check_identifier_calculate_node_check_flags(node, symbol);
        if symbol == self.arguments_symbol {
            if self.is_in_property_initializer_or_class_static_block(node) {
                return self.intrinsics.error;
            }
            return self.get_type_of_symbol(symbol);
        }
        let local = self.get_export_symbol_of_value_symbol_if_exported(symbol);
        let target = self.resolve_alias_with_deprecation_check(local, node);
        let written = self.text_u16(node).to_vec();
        self.check_deprecated_mention(target, node, node, &written);
        let mut declaration = self.symbol(local).value_declaration;
        let immediate = declaration;
        if declaration.is_some() && self.kind(declaration) == k::BINDING_ELEMENT {
            let pattern = self.parent(declaration);
            if self.contextual_binding_patterns.contains(&pattern) {
                let mut ancestor = node;
                while ancestor.is_some() && ancestor != pattern {
                    ancestor = self.parent(ancestor);
                }
                if ancestor == pattern {
                    return self.intrinsics.non_inferrable_any;
                }
            }
        }
        let mut t = self.get_narrowed_type_of_symbol(local, node);
        let assignment = self.assignment_target_kind(node);
        let flags = self.symbol(local).flags;
        if assignment != 0 {
            if flags & sf::VARIABLE == 0 && !(self.is_in_js_file(node) && flags & sf::VALUE_MODULE != 0) {
                let message = if flags & sf::ENUM != 0 {
                    d::Cannot_assign_to_0_because_it_is_an_enum
                } else if flags & sf::CLASS != 0 {
                    d::Cannot_assign_to_0_because_it_is_a_class
                } else if flags & sf::MODULE != 0 {
                    d::Cannot_assign_to_0_because_it_is_a_namespace
                } else if flags & sf::FUNCTION != 0 {
                    d::Cannot_assign_to_0_because_it_is_a_function
                } else if flags & sf::ALIAS != 0 {
                    d::Cannot_assign_to_0_because_it_is_an_import
                } else {
                    d::Cannot_assign_to_0_because_it_is_not_a_variable
                };
                let text = self.symbol_to_string(symbol);
                self.error(node, message, &[&text]);
                return self.intrinsics.error;
            }
            if self.is_readonly_symbol(local) {
                let message = if flags & sf::VARIABLE != 0 {
                    d::Cannot_assign_to_0_because_it_is_a_constant
                } else {
                    d::Cannot_assign_to_0_because_it_is_a_read_only_property
                };
                let text = self.symbol_to_string(symbol);
                self.error(node, message, &[&text]);
                return self.intrinsics.error;
            }
        }
        let is_alias = flags & sf::ALIAS != 0;
        if flags & sf::VARIABLE != 0 {
            if assignment == 1 {
                return if self.is_in_compound_like_assignment(node) { self.get_base_type_of_literal_type(t) } else { t };
            }
        } else if is_alias {
            declaration = self.get_declaration_of_alias_symbol(symbol);
        } else {
            return t;
        }
        if declaration.is_none() {
            return t;
        }
        t = self.get_narrowable_type_for_reference(t, node, mode);
        let root = self.at(declaration, u::root_declaration(self.tree(declaration), declaration.id));
        let is_parameter = self.kind(root) == k::PARAMETER;
        let declaration_container = self.get_control_flow_container(declaration);
        let mut flow_container = self.get_control_flow_container(node);
        let is_outer_variable = flow_container != declaration_container;
        let parent = self.parent(node);
        let spread_target = parent.is_some() && self.parent(parent).is_some() && self.kind(parent) == k::SPREAD_ASSIGNMENT && {
            let pattern = self.parent(parent);
            let outer = self.parent(pattern);
            self.kind(outer) == k::BINARY_EXPRESSION && self.child(outer, F::Left) == pattern
                || self.kind(outer) == k::FOR_OF_STATEMENT && self.initializer(outer) == pattern
        };
        let is_module_exports = self.symbol(symbol).flags & sf::MODULE_EXPORTS != 0;
        let type_is_automatic = t == self.intrinsics.auto || t == self.auto_array_type;
        let automatic_in_non_null = type_is_automatic && self.kind(parent) == k::NON_NULL_EXPRESSION;
        while flow_container != declaration_container
            && (matches!(self.kind(flow_container), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
                || self.is_object_literal_or_class_expression_method_or_accessor(flow_container))
            && (self.is_constant_variable(local) && t != self.auto_array_type
                || self.is_parameter_or_mutable_local_variable(local) && self.is_past_last_assignment(local, node))
        {
            flow_container = self.get_control_flow_container(flow_container);
        }
        let never_initialized = immediate.is_some()
            && self.kind(immediate) == k::VARIABLE_DECLARATION
            && self.initializer(immediate).is_none()
            && self.child(immediate, F::ExclamationToken).is_none()
            && self.is_mutable_local_variable_declaration(immediate)
            && !self.is_symbol_assigned_definitely(symbol);
        let assume_initialized = is_parameter
            || is_alias
            || is_outer_variable && !never_initialized
            || spread_target
            || is_module_exports
            || t != self.intrinsics.auto
                && t != self.auto_array_type
                && (!self.strict_null_checks()
                    || self.flags(t) & (tf::ANY_OR_UNKNOWN | tf::VOID) != 0
                    || self.is_in_type_query(node)
                    || self.is_in_ambient_or_type_node(node)
                    || self.kind(parent) == k::EXPORT_SPECIFIER)
            || self.kind(parent) == k::NON_NULL_EXPRESSION
            || self.kind(declaration) == k::VARIABLE_DECLARATION && self.child(declaration, F::ExclamationToken).is_some()
            || self.node_flags(declaration) & node_flags::AMBIENT != 0;
        let initial = if automatic_in_non_null {
            self.intrinsics.undefined
        } else if assume_initialized {
            if is_parameter {
                self.remove_optionality_from_declared_type(t, declaration)
            } else {
                t
            }
        } else if type_is_automatic {
            self.intrinsics.undefined
        } else {
            self.get_optional_type(t, false)
        };
        let mut flow_type = self.get_flow_type_of_reference(node, t, initial, flow_container);
        if automatic_in_non_null {
            flow_type = self.get_non_nullable_type(flow_type);
        }
        if !self.is_evolving_array_operation_target(node) && (t == self.intrinsics.auto || t == self.auto_array_type) {
            if flow_type == self.intrinsics.auto || flow_type == self.auto_array_type {
                if self.program.options.no_implicit_any() {
                    let name = self.name_of_declaration(declaration);
                    let symbol_text = self.symbol_to_string(symbol);
                    let type_text = self.type_to_string(flow_type);
                    self.error(
                        name,
                        d::Variable_0_implicitly_has_type_1_in_some_locations_where_its_type_cannot_be_determined,
                        &[&symbol_text, &type_text],
                    );
                    self.error(node, d::Variable_0_implicitly_has_an_1_type, &[&symbol_text, &type_text]);
                }
                return self.convert_auto_to_any(flow_type);
            }
        } else if !assume_initialized && !self.contains_undefined_type(t) && self.contains_undefined_type(flow_type) {
            let text = self.symbol_to_string(symbol);
            self.error(node, d::Variable_0_is_used_before_being_assigned, &[&text]);
            return t;
        }
        if assignment != 0 {
            self.get_base_type_of_literal_type(flow_type)
        } else {
            flow_type
        }
    }

    /// A sibling of a destructured union may narrow it; that is not ported.
    fn check_narrowing_of_destructured_symbol(&mut self, declaration: Node) {
        let parent = self.parent(self.parent(declaration));
        let root = self.walk_up_binding_elements_and_patterns(parent);
        let constant = self.kind(root) == k::VARIABLE_DECLARATION && self.combined_node_flags(root) & 6 != 0;
        if !(constant || self.kind(root) == k::PARAMETER) {
            return;
        }
        if self.node_links(parent).flags & ncf::IN_CHECK_IDENTIFIER != 0 {
            return;
        }
        self.node_links_mut(parent).flags |= ncf::IN_CHECK_IDENTIFIER;
        let parent_type = self.get_type_for_binding_element_parent(parent, 0);
        let constraint = parent_type.map(|t| self.map_type(t, |c, t| c.get_base_constraint_or_type(t)));
        self.node_links_mut(parent).flags &= !ncf::IN_CHECK_IDENTIFIER;
        if constraint.is_some_and(|t| self.flags(t) & tf::UNION != 0) {
            self.unported("narrowing a destructured symbol");
        }
    }

    fn get_narrowed_type_of_symbol(&mut self, symbol: SymbolId, _location: Node) -> TypeId {
        let t = self.get_type_of_symbol(symbol);
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_some() {
            if self.kind(declaration) == k::BINDING_ELEMENT
                && self.initializer(declaration).is_none()
                && self.child(declaration, F::DotDotDotToken).is_none()
                && self.elements(self.parent(declaration), F::Elements).len() >= 2
            {
                self.check_narrowing_of_destructured_symbol(declaration);
            }
            if self.kind(declaration) == k::PARAMETER
                && self.type_node(declaration).is_none()
                && self.initializer(declaration).is_none()
                && self.child(declaration, F::DotDotDotToken).is_none()
            {
                let function = self.parent(declaration);
                if self.parameters_of(function).len() >= 2
                    && self.is_context_sensitive_function_or_object_literal_method(function)
                    && self.has_contextual_rest_tuple_union(function)
                {
                    self.unported("narrowing parameters of a contextual rest tuple");
                }
            }
        }
        t
    }

    /// Whether the parameters are the elements of one rest parameter typed as a union of tuples,
    /// which narrows them together.
    fn has_contextual_rest_tuple_union(&mut self, function: Node) -> bool {
        let Some(contextual) = self.get_contextual_signature(function) else { return false };
        let parameters = self.signatures[contextual as usize].parameters.clone();
        if parameters.len() != 1 || !self.has_rest_parameter_flag(contextual) {
            return false;
        }
        let rest = self.get_type_of_symbol(parameters[0]);
        let context = self.get_inference_context(function);
        let rest = if context != 0 {
            let mapper = self.inference_contexts[context as usize].non_fixing_mapper;
            self.instantiate_type(rest, mapper)
        } else {
            rest
        };
        let rest = self.get_reduced_apparent_type(rest);
        self.flags(rest) & tf::UNION != 0 && self.every_type(rest, |c, t| c.is_tuple_type(t))
    }

    fn check_identifier_calculate_node_check_flags(&mut self, node: Node, symbol: SymbolId) {
        if self.is_this_in_type_query(node) {
            return;
        }
        if symbol == self.arguments_symbol {
            if self.is_in_property_initializer_or_class_static_block(node) {
                self.error(node, d::arguments_cannot_be_referenced_in_property_initializers_or_class_static_initialization_blocks, &[]);
                return;
            }
            let container = u::containing_function(self.tree(node), node.id);
            let mut container = self.at(node, container);
            if container.is_some() {
                if self.program.options.emit_script_target() < 2 {
                    if self.kind(container) == k::ARROW_FUNCTION {
                        self.error(
                            node,
                            d::The_arguments_object_cannot_be_referenced_in_an_arrow_function_in_ES5_Consider_using_a_standard_function_expression,
                            &[],
                        );
                    } else if self.has_modifier(container, mf::ASYNC) {
                        self.error(
                            node,
                            d::The_arguments_object_cannot_be_referenced_in_an_async_function_or_method_in_ES5_Consider_using_a_standard_function_or_method,
                            &[],
                        );
                    }
                }
                self.node_links_mut(container).flags |= ncf::CAPTURE_ARGUMENTS;
                while container.is_some() && self.kind(container) == k::ARROW_FUNCTION {
                    let outer = u::containing_function(self.tree(container), container.id);
                    container = self.at(container, outer);
                    if container.is_some() {
                        self.node_links_mut(container).flags |= ncf::CAPTURE_ARGUMENTS;
                    }
                }
            }
        }
    }

    pub(crate) fn is_in_property_initializer_or_class_static_block(&self, node: Node) -> bool {
        let mut current = node;
        while current.is_some() {
            match self.kind(current) {
                k::PROPERTY_DECLARATION | k::CLASS_STATIC_BLOCK_DECLARATION => return true,
                k::TYPE_QUERY | k::JSX_CLOSING_ELEMENT => return false,
                k::ARROW_FUNCTION => {}
                k::BLOCK => {
                    let parent = self.parent(current);
                    if self.is_function_like(parent) && self.kind(parent) != k::ARROW_FUNCTION {
                        return false;
                    }
                }
                _ => {}
            }
            current = self.parent(current);
        }
        false
    }

    pub(crate) fn is_object_literal_or_class_expression_method_or_accessor(&self, node: Node) -> bool {
        matches!(self.kind(node), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
            && matches!(self.kind(self.parent(node)), k::OBJECT_LITERAL_EXPRESSION | k::CLASS_EXPRESSION)
    }

    pub(crate) fn is_in_ambient_or_type_node(&self, node: Node) -> bool {
        if self.node_flags(node) & node_flags::AMBIENT != 0 {
            return true;
        }
        let mut current = node;
        while current.is_some() {
            if matches!(self.kind(current), k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::TYPE_LITERAL) {
                return true;
            }
            current = self.parent(current);
        }
        false
    }

    fn remove_optionality_from_declared_type(&mut self, t: TypeId, declaration: Node) -> TypeId {
        let remove = self.strict_null_checks()
            && self.kind(declaration) == k::PARAMETER
            && self.initializer(declaration).is_some()
            && self.has_type_facts(t, facts::IS_UNDEFINED)
            && !self.parameter_initializer_contains_undefined(declaration);
        if remove {
            self.get_type_with_facts(t, facts::NE_UNDEFINED)
        } else {
            t
        }
    }

    fn parameter_initializer_contains_undefined(&mut self, declaration: Node) -> bool {
        if let Some(contains) = self.node_links(declaration).parameter_initializer_contains_undefined {
            return contains;
        }
        if !self.push_type_resolution(
            super::symbol_types::Target::Node(declaration),
            super::symbol_types::Resolving::ParameterInitializerContainsUndefined,
        ) {
            let symbol = self.node_symbol(declaration);
            self.report_circularity_error(symbol);
            return true;
        }
        let initializer_type = self.check_declaration_initializer(declaration, 0, None);
        let contains = self.has_type_facts(initializer_type, facts::IS_UNDEFINED);
        if !self.pop_type_resolution() {
            let symbol = self.node_symbol(declaration);
            self.report_circularity_error(symbol);
            return true;
        }
        self.node_links_mut(declaration).parameter_initializer_contains_undefined.get_or_insert(contains);
        contains
    }

    // ---- null checks -----------------------------------------------------------------------

    pub(crate) fn check_non_null_expression(&mut self, node: Node) -> TypeId {
        let t = self.check_expression(node, 0);
        self.check_non_null_type(t, node)
    }

    fn entity_name_text(&self, node: Node) -> Option<Vec<u16>> {
        u::is_entity_name_expression(self.tree(node), node.id).then(|| self.entity_name_to_string(node))
    }

    pub(crate) fn entity_name_to_string(&self, node: Node) -> Vec<u16> {
        match self.kind(node) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                let mut text = self.entity_name_to_string(self.expression(node));
                text.push(u16::from(b'.'));
                text.extend(self.entity_name_to_string(self.name(node)));
                text
            }
            k::QUALIFIED_NAME => {
                let mut text = self.entity_name_to_string(self.child(node, F::Left));
                text.push(u16::from(b'.'));
                text.extend(self.entity_name_to_string(self.child(node, F::Right)));
                text
            }
            k::THIS_KEYWORD => utf16("this"),
            _ => {
                if self.pos(node) == self.end(node) && self.pos(node) != 0 {
                    self.text_u16(node).to_vec()
                } else {
                    u::source_text_of_node(self.tree(node), self.source(node), node.id).to_vec()
                }
            }
        }
    }

    fn report_object_possibly_null_or_undefined_error(&mut self, node: Node, found: u32) {
        if self.kind(node) == k::NULL_KEYWORD {
            self.error(node, d::The_value_0_cannot_be_used_here, &[&utf16("null")]);
            return;
        }
        let undefined = found & facts::IS_UNDEFINED != 0;
        let null = found & facts::IS_NULL != 0;
        match self.entity_name_text(node).filter(|t| t.len() < 100) {
            Some(text) => {
                if self.kind(node) == k::IDENTIFIER && text == utf16("undefined") {
                    self.error(node, d::The_value_0_cannot_be_used_here, &[&text]);
                    return;
                }
                let message = match (undefined, null) {
                    (true, true) => d::_0_is_possibly_null_or_undefined,
                    (true, false) => d::_0_is_possibly_undefined,
                    _ => d::_0_is_possibly_null,
                };
                self.error(node, message, &[&text]);
            }
            None => {
                let message = match (undefined, null) {
                    (true, true) => d::Object_is_possibly_null_or_undefined,
                    (true, false) => d::Object_is_possibly_undefined,
                    _ => d::Object_is_possibly_null,
                };
                self.error(node, message, &[]);
            }
        }
    }

    pub(crate) fn report_cannot_invoke_possibly_null_or_undefined_error(&mut self, node: Node, found: u32) {
        let message = match (found & facts::IS_UNDEFINED != 0, found & facts::IS_NULL != 0) {
            (true, true) => d::Cannot_invoke_an_object_which_is_possibly_null_or_undefined,
            (true, false) => d::Cannot_invoke_an_object_which_is_possibly_undefined,
            _ => d::Cannot_invoke_an_object_which_is_possibly_null,
        };
        self.error(node, message, &[]);
    }

    pub(crate) fn check_non_null_type_with_reporter(&mut self, t: TypeId, node: Node, invoke: bool) -> TypeId {
        if self.strict_null_checks() && self.flags(t) & tf::UNKNOWN != 0 {
            if let Some(text) = self.entity_name_text(node).filter(|t| t.len() < 100) {
                self.error(node, d::_0_is_of_type_unknown, &[&text]);
                return self.intrinsics.error;
            }
            self.error(node, d::Object_is_of_type_unknown, &[]);
            return self.intrinsics.error;
        }
        let found = self.get_type_facts(t, facts::IS_UNDEFINED_OR_NULL);
        if found & facts::IS_UNDEFINED_OR_NULL != 0 {
            if invoke {
                self.report_cannot_invoke_possibly_null_or_undefined_error(node, found);
            } else {
                self.report_object_possibly_null_or_undefined_error(node, found);
            }
            let non_null = self.get_non_nullable_type(t);
            return if self.flags(non_null) & (tf::NULLABLE | tf::NEVER) != 0 { self.intrinsics.error } else { non_null };
        }
        t
    }

    pub(crate) fn check_non_null_type(&mut self, t: TypeId, node: Node) -> TypeId {
        self.check_non_null_type_with_reporter(t, node, false)
    }

    pub(crate) fn check_non_null_non_void_type(&mut self, t: TypeId, node: Node) -> TypeId {
        let non_null = self.check_non_null_type(t, node);
        if self.flags(non_null) & tf::VOID != 0 {
            if let Some(text) = self.entity_name_text(node) {
                if self.kind(node) == k::IDENTIFIER && text == utf16("undefined") {
                    self.error(node, d::The_value_0_cannot_be_used_here, &[&text]);
                    return non_null;
                }
                if text.len() < 100 {
                    self.error(node, d::_0_is_possibly_undefined, &[&text]);
                    return non_null;
                }
            }
            self.error(node, d::Object_is_possibly_undefined, &[]);
        }
        non_null
    }

    // ---- property access -------------------------------------------------------------------

    pub(crate) fn check_property_access_expression(&mut self, node: Node, mode: u32, write_only: bool) -> TypeId {
        if u::is_optional_chain(self.tree(node), node.id) {
            return self.check_property_access_chain(node, mode);
        }
        let left = self.expression(node);
        let left_type = self.check_non_null_expression(left);
        let right = self.name(node);
        self.check_property_access_expression_or_qualified_name(node, left, left_type, right, mode, write_only)
    }

    pub(crate) fn check_qualified_name(&mut self, node: Node, mode: u32) -> TypeId {
        let left = self.child(node, F::Left);
        let left_type = if self.is_part_of_type_query(node) && self.kind(left) == k::IDENTIFIER && self.text_u16(left) == utf16("this") {
            let this = self.check_this_expression(left);
            self.check_non_null_type(this, left)
        } else {
            self.check_non_null_expression(left)
        };
        let right = self.child(node, F::Right);
        self.check_property_access_expression_or_qualified_name(node, left, left_type, right, mode, false)
    }

    pub(crate) fn is_part_of_type_query(&self, node: Node) -> bool {
        let mut current = node;
        while matches!(self.kind(current), k::QUALIFIED_NAME | k::IDENTIFIER) {
            current = self.parent(current);
        }
        self.kind(current) == k::TYPE_QUERY
    }

    fn is_method_access_for_call(&self, mut node: Node) -> bool {
        while self.kind(self.parent(node)) == k::PARENTHESIZED_EXPRESSION {
            node = self.parent(node);
        }
        let parent = self.parent(node);
        matches!(self.kind(parent), k::CALL_EXPRESSION | k::NEW_EXPRESSION) && self.expression(parent) == node
    }

    fn check_property_access_expression_or_qualified_name(
        &mut self,
        node: Node,
        left: Node,
        left_type: TypeId,
        right: Node,
        mode: u32,
        write_only: bool,
    ) -> TypeId {
        let parent_symbol = self.node_links(left).resolved_symbol;
        let assignment = self.assignment_target_kind(node);
        let source = if assignment != 0 || self.is_method_access_for_call(node) { self.get_widened_type(left_type) } else { left_type };
        let apparent = self.get_apparent_type(source);
        let any_like = self.flags(apparent) & tf::ANY != 0 || apparent == self.intrinsics.silent_never;
        let private = self.kind(right) == k::PRIVATE_IDENTIFIER;
        if private
            && (self.program.options.emit_script_target() < 9
                || self.program.options.emit_script_target() < 99
                || !self.program.options.use_define_for_class_fields())
        {
            self.check_external_emit_helpers(node);
        }
        // The member the name stands for, from the classes around it.
        let mut lexical = 0;
        if private {
            lexical = self.lookup_symbol_for_private_identifier(right);
            if assignment != 0 && lexical != 0 {
                let declaration = self.symbol(lexical).value_declaration;
                if declaration.is_some() && self.kind(declaration) == k::METHOD_DECLARATION {
                    let text = self.text_u16(right).to_vec();
                    self.grammar_error_on_node(right, d::Cannot_assign_to_private_method_0_Private_methods_are_not_writable, &[&text]);
                }
            }
            if any_like {
                if lexical != 0 {
                    return if self.is_error_type(apparent) { self.intrinsics.error } else { apparent };
                }
                if self.containing_class_excluding_class_decorators(right).is_none() {
                    self.grammar_error_on_node(right, d::Private_identifiers_are_not_allowed_outside_class_bodies, &[]);
                    return self.intrinsics.any;
                }
            }
        }
        if any_like && !private {
            return if self.is_error_type(apparent) { self.intrinsics.error } else { apparent };
        }
        let name = self.text(right);
        let const_enum = self.is_const_enum_object_type(apparent);
        let is_qualified = self.kind(node) == k::QUALIFIED_NAME;
        let property = if private {
            let member = if lexical != 0 {
                let member_name = self.symbol(lexical).name;
                self.get_property_of_type(apparent, member_name)
            } else {
                0
            };
            if member == 0 {
                if self.check_private_identifier_property_access(left_type, right, lexical) {
                    return self.intrinsics.error;
                }
                let class = self.containing_class_excluding_class_decorators(right);
                if class.is_some() && self.is_plain_js_file(class.file) {
                    let text = self.text_u16(right).to_vec();
                    self.grammar_error_on_node(right, d::Private_field_0_must_be_declared_in_an_enclosing_class, &[&text]);
                }
            } else {
                let flags = self.symbol(member).flags;
                if flags & sf::SET_ACCESSOR != 0 && flags & sf::GET_ACCESSOR == 0 && assignment != 1 {
                    self.error(node, d::Private_accessor_was_defined_without_a_getter, &[]);
                }
            }
            member
        } else {
            self.get_property_of_type_ex(apparent, name, const_enum, is_qualified)
        };
        let property_type;
        if property == 0 {
            let index_info = if assignment == 0 || !self.is_generic_object_type(left_type) || self.is_this_type_parameter(left_type) {
                self.get_applicable_index_info_for_name(apparent, name)
            } else {
                None
            };
            let Some(info) = index_info else {
                let left_symbol = self.ty(left_type).symbol;
                if self.is_js_literal_type(left_type) {
                    return self.intrinsics.any;
                }
                if left_symbol == self.global_this_symbol && left_symbol != 0 {
                    let exports = self.symbol(left_symbol).exports;
                    let found = self.table_get(exports, name);
                    let right_text = self.declaration_name_to_string(right);
                    if found != 0 && self.symbol(found).flags & sf::BLOCK_SCOPED != 0 {
                        let type_text = self.type_to_string(left_type);
                        self.error(right, d::Property_0_does_not_exist_on_type_1, &[&right_text, &type_text]);
                    } else if self.program.options.no_implicit_any() {
                        let type_text = self.type_to_string(left_type);
                        self.error(right, d::Element_implicitly_has_an_any_type_because_type_0_has_no_index_signature, &[&type_text]);
                    }
                    return self.intrinsics.any;
                }
                if !self.text_u16(right).is_empty() && !self.check_and_report_error_for_extending_interface(node) {
                    let containing = if self.is_this_type_parameter(left_type) { apparent } else { left_type };
                    self.report_nonexistent_property(right, containing);
                }
                return self.intrinsics.error;
            };
            let info = self.index_infos[info as usize];
            if info.is_readonly && (self.assignment_target(node).is_some() || self.is_delete_target(node)) {
                let text = self.type_to_string(apparent);
                self.error(node, d::Index_signature_in_type_0_only_permits_reading, &[&text]);
            }
            let mut value_type = info.type_;
            if self.program.options.no_unchecked_indexed_access && self.assignment_target_kind(node) != 1 {
                let missing = self.intrinsics.missing;
                value_type = self.get_union_type(&[value_type, missing]);
            }
            if self.program.options.no_property_access_from_index_signature && self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
                let text = self.declaration_name_to_string(right);
                self.error(right, d::Property_0_comes_from_an_index_signature_so_it_must_be_accessed_with_0, &[&text]);
            }
            if info.declaration.is_some() && self.is_deprecated_declaration(info.declaration) {
                let text = self.text_u16(right).to_vec();
                self.add_deprecated_suggestion(right, &[info.declaration], &text);
            }
            property_type = value_type;
        } else {
            let target = self.resolve_alias_with_deprecation_check(property, right);
            let text = self.text_u16(right).to_vec();
            self.check_deprecated_mention(target, node, right, &text);
            self.check_property_not_used_before_declaration(property, node, right);
            self.mark_property_as_referenced(property, node, left, parent_symbol);
            self.node_links_mut(node).resolved_symbol = Some(property);
            let is_super = self.kind(left) == k::SUPER_KEYWORD;
            let is_write = self.access_kind(node) != 0;
            self.check_property_accessibility(node, is_super, is_write, apparent, property);
            if self.is_assignment_to_readonly_entity(node, property, assignment) {
                let text = self.text_u16(right).to_vec();
                self.error(right, d::Cannot_assign_to_0_because_it_is_a_read_only_property, &[&text]);
                return self.intrinsics.error;
            }
            property_type = if self.is_this_property_access_in_constructor(node, property) {
                self.intrinsics.auto
            } else if write_only || self.is_write_only_access(node) {
                self.get_write_type_of_symbol(property)
            } else {
                self.get_type_of_symbol(property)
            };
        }
        self.get_flow_type_of_access_expression(node, property, property_type, right, mode)
    }

    fn containing_class_excluding_class_decorators(&self, node: Node) -> Node {
        let mut current = self.parent(node);
        while current.is_some() && !self.is_class_like(current) {
            if self.kind(current) == k::DECORATOR {
                let parent = self.parent(current);
                return self.containing_class(if self.is_class_like(parent) { parent } else { current });
            }
            current = self.parent(current);
        }
        self.containing_class(node)
    }

    pub(crate) fn lookup_symbol_for_private_identifier(&mut self, location: Node) -> SymbolId {
        // The binder names a private member `__#<class>@#name`.
        let mut suffix = vec![u16::from(b'@')];
        suffix.extend_from_slice(self.text_u16(location));
        let prefix: Vec<u16> = "__#".encode_utf16().collect();
        let mut class = self.containing_class_excluding_class_decorators(location);
        while class.is_some() {
            let symbol = self.node_symbol(class);
            for table in [self.symbol(symbol).members, self.symbol(symbol).exports] {
                if table == 0 {
                    continue;
                }
                for (name, member) in self.table_entries(table) {
                    let text = self.atoms.get(name);
                    if text.starts_with(&prefix) && text.ends_with(&suffix) {
                        return member;
                    }
                }
            }
            class = self.containing_class(class);
        }
        0
    }

    /// The error for a private name that the type has under another class's spelling of it.
    fn check_private_identifier_property_access(&mut self, left_type: TypeId, right: Node, lexical: SymbolId) -> bool {
        let text = self.text_u16(right).to_vec();
        let mut on_type = Node::NONE;
        for property in self.get_properties_of_type(left_type).to_vec() {
            let declaration = self.symbol(property).value_declaration;
            if declaration.is_none() {
                continue;
            }
            let name = self.name(declaration);
            if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER && self.text_u16(name) == &text[..] {
                on_type = declaration;
                break;
            }
        }
        if on_type.is_none() {
            return false;
        }
        let type_class = self.containing_class(on_type);
        if lexical != 0 {
            let lexical_declaration = self.symbol(lexical).value_declaration;
            if lexical_declaration.is_some() {
                let mut current = self.containing_class(lexical_declaration);
                while current.is_some() {
                    if current == type_class {
                        let type_text = self.type_to_string(left_type);
                        let index = self.error(
                            right,
                            d::The_property_0_cannot_be_accessed_on_type_1_within_this_class_because_it_is_shadowed_by_another_private_identifier_with_the_same_spelling,
                            &[&text, &type_text],
                        );
                        let shadowing =
                            self.diagnostic_for_node(lexical_declaration, d::The_shadowing_declaration_of_0_is_defined_here, &[&text]);
                        let intended = self.diagnostic_for_node(
                            on_type,
                            d::The_declaration_of_0_that_you_probably_intended_to_use_is_defined_here,
                            &[&text],
                        );
                        self.diagnostics[index].related.push(shadowing);
                        self.diagnostics[index].related.push(intended);
                        return true;
                    }
                    current = self.parent(current);
                }
            }
        }
        let class_name = self.name(type_class);
        let class_text =
            if class_name.is_some() { self.declaration_name_to_string(class_name) } else { "(anonymous)".encode_utf16().collect() };
        self.error(
            right,
            d::Property_0_is_not_accessible_outside_class_1_because_it_has_a_private_identifier,
            &[&text, &class_text],
        );
        true
    }

    /// A `#name` used by itself, as on the left of `in`.
    pub(crate) fn check_private_identifier_expression(&mut self, node: Node) -> TypeId {
        let is_expression = u::is_expression_node(self.tree(node), node.id);
        let symbol = if is_expression {
            match self.node_links(node).resolved_symbol {
                Some(known) => known,
                None => {
                    let found = self.lookup_symbol_for_private_identifier(node);
                    if found != 0 {
                        self.node_links_mut(node).resolved_symbol = Some(found);
                    }
                    found
                }
            }
        } else {
            0
        };
        let parent = self.parent(node);
        if self.containing_class(node).is_none() {
            self.grammar_error_on_node(node, d::Private_identifiers_are_not_allowed_outside_class_bodies, &[]);
        } else if self.kind(parent) != k::FOR_IN_STATEMENT {
            if !is_expression {
                self.grammar_error_on_node(node, d::Private_identifiers_are_only_allowed_in_class_bodies_and_may_only_be_used_as_part_of_a_class_member_declaration_property_access_or_on_the_left_hand_side_of_an_in_expression, &[]);
            } else {
                let in_operation = self.kind(parent) == k::BINARY_EXPRESSION && self.operator(parent) == k::IN_KEYWORD;
                if symbol == 0 && !in_operation {
                    let text = self.text_u16(node).to_vec();
                    self.grammar_error_on_node(node, d::Cannot_find_name_0, &[&text]);
                }
            }
        }
        if symbol != 0 {
            self.mark_property_as_referenced(symbol, Node::NONE, Node::NONE, None);
        }
        self.intrinsics.any
    }

    pub(crate) fn is_delete_target(&self, node: Node) -> bool {
        if !u::is_access_expression(self.tree(node), node.id) {
            return false;
        }
        let mut current = self.parent(node);
        while self.kind(current) == k::PARENTHESIZED_EXPRESSION {
            current = self.parent(current);
        }
        self.kind(current) == k::DELETE_EXPRESSION
    }

    pub(crate) fn is_assignment_to_readonly_entity(&mut self, expression: Node, symbol: SymbolId, assignment: u8) -> bool {
        if assignment == 0 {
            return false;
        }
        let access = u::is_access_expression(self.tree(expression), expression.id);
        if self.is_readonly_symbol(symbol) {
            if self.symbol(symbol).flags & sf::PROPERTY != 0 && access && self.kind(self.expression(expression)) == k::THIS_KEYWORD {
                let constructor = self.get_control_flow_container(expression);
                if !(constructor.is_some() && (self.kind(constructor) == k::CONSTRUCTOR || self.is_js_constructor(constructor))) {
                    return true;
                }
                let declaration = self.symbol(symbol).value_declaration;
                if declaration.is_some() {
                    let assignment_declaration = self.kind(declaration) == k::BINARY_EXPRESSION;
                    let parent_declaration = self.symbol(symbol).parent;
                    let parent_value =
                        if parent_declaration != 0 { self.symbol(parent_declaration).value_declaration } else { Node::NONE };
                    let writeable = self.parent(constructor) == self.parent(declaration)
                        || constructor == self.parent(declaration)
                        || assignment_declaration && parent_value == self.parent(constructor)
                        || assignment_declaration && parent_value == constructor;
                    return !writeable;
                }
            }
            return true;
        }
        if access {
            let object = self.expression(expression);
            let object = self.skip_parentheses(object);
            if self.kind(object) == k::IDENTIFIER {
                if let Some(resolved) = self.node_links(object).resolved_symbol {
                    if self.symbol(resolved).flags & sf::ALIAS != 0 {
                        let declaration = self.get_declaration_of_alias_symbol(resolved);
                        return declaration.is_some() && self.kind(declaration) == k::NAMESPACE_IMPORT;
                    }
                }
            }
        }
        false
    }

    fn get_flow_type_of_access_expression(
        &mut self,
        node: Node,
        property: SymbolId,
        mut property_type: TypeId,
        error_node: Node,
        mode: u32,
    ) -> TypeId {
        let assignment = self.assignment_target_kind(node);
        if assignment == 1 {
            let optional = property != 0 && self.symbol(property).flags & sf::OPTIONAL != 0;
            return self.remove_missing_type(property_type, optional);
        }
        if property != 0 {
            let flags = self.symbol(property).flags;
            if flags & (sf::VARIABLE | sf::PROPERTY | sf::ACCESSOR) == 0
                && !(flags & sf::METHOD != 0 && self.flags(property_type) & tf::UNION != 0)
            {
                return property_type;
            }
        }
        if property_type == self.intrinsics.auto {
            return self.get_flow_type_of_property(node, property);
        }
        property_type = self.get_narrowable_type_for_reference(property_type, node, mode);
        let mut assume_uninitialized = false;
        let access = u::is_access_expression(self.tree(node), node.id);
        let declaration = if property != 0 { self.symbol(property).value_declaration } else { Node::NONE };
        if self.strict_null_checks() && self.program.options.strict_property_initialization() && access && self.kind(self.expression(node)) == k::THIS_KEYWORD {
            if declaration.is_some() && self.is_property_without_initializer(declaration) && !self.has_modifier(declaration, mf::STATIC) {
                let container = self.get_control_flow_container(node);
                if self.kind(container) == k::CONSTRUCTOR
                    && self.parent(container) == self.parent(declaration)
                    && self.node_flags(declaration) & node_flags::AMBIENT == 0
                {
                    assume_uninitialized = true;
                }
            }
        } else if self.strict_null_checks() && declaration.is_some() && self.kind(declaration) == k::PROPERTY_ACCESS_EXPRESSION {
            if self.is_in_js_file(declaration) {
                self.unported("expando property initialization in JavaScript");
            }
        }
        let initial = if assume_uninitialized { self.get_optional_type(property_type, false) } else { property_type };
        let flow_type = self.get_flow_type_of_reference(node, property_type, initial, Node::NONE);
        if assume_uninitialized && !self.contains_undefined_type(property_type) && self.contains_undefined_type(flow_type) {
            let text = self.symbol_to_string(property);
            self.error(error_node, d::Property_0_is_used_before_being_assigned, &[&text]);
            return property_type;
        }
        if assignment != 0 {
            self.get_base_type_of_literal_type(flow_type)
        } else {
            flow_type
        }
    }

    pub(crate) fn is_property_without_initializer(&self, node: Node) -> bool {
        self.kind(node) == k::PROPERTY_DECLARATION
            && !self.has_modifier(node, mf::ABSTRACT)
            && self.child(node, F::ExclamationToken).is_none()
            && self.initializer(node).is_none()
    }

    // ---- optional chains and element access ----------------------------------------------

    pub(crate) fn add_optional_type_marker(&mut self, t: TypeId) -> TypeId {
        if self.strict_null_checks() {
            let optional = self.intrinsics.optional;
            self.get_union_type(&[t, optional])
        } else {
            t
        }
    }

    pub(crate) fn remove_optional_type_marker(&mut self, t: TypeId) -> TypeId {
        if self.strict_null_checks() {
            let optional = self.intrinsics.optional;
            self.remove_type(t, optional)
        } else {
            t
        }
    }

    pub(crate) fn propagate_optional_type_marker(&mut self, t: TypeId, node: Node, was_optional: bool) -> TypeId {
        if !was_optional {
            t
        } else if u::is_outermost_optional_chain(self.tree(node), node.id) {
            self.get_optional_type(t, false)
        } else {
            self.add_optional_type_marker(t)
        }
    }

    pub(crate) fn get_optional_expression_type(&mut self, t: TypeId, expression: Node) -> TypeId {
        let parent = self.parent(expression);
        if u::is_optional_chain_root(self.tree(parent), parent.id) && self.expression(parent) == expression {
            self.get_non_nullable_type(t)
        } else if u::is_optional_chain(self.tree(expression), expression.id) {
            self.remove_optional_type_marker(t)
        } else {
            t
        }
    }

    pub(crate) fn check_property_access_chain(&mut self, node: Node, mode: u32) -> TypeId {
        let expression = self.expression(node);
        let left_type = self.check_expression(expression, 0);
        let non_optional = self.get_optional_expression_type(left_type, expression);
        let non_null = self.check_non_null_type(non_optional, expression);
        let right = self.name(node);
        let t = self.check_property_access_expression_or_qualified_name(node, expression, non_null, right, mode, false);
        self.propagate_optional_type_marker(t, node, non_optional != left_type)
    }

    pub(crate) fn check_non_null_chain(&mut self, node: Node) -> TypeId {
        let expression = self.expression(node);
        let left_type = self.check_expression(expression, 0);
        let non_optional = self.get_optional_expression_type(left_type, expression);
        let t = self.get_non_nullable_type(non_optional);
        self.propagate_optional_type_marker(t, node, non_optional != left_type)
    }

    pub(crate) fn check_indexed_access(&mut self, node: Node, mode: u32) -> TypeId {
        let expression = self.expression(node);
        if self.node_flags(node) & node_flags::OPTIONAL_CHAIN != 0 {
            let expression_type = self.check_expression(expression, 0);
            let non_optional = self.get_optional_expression_type(expression_type, expression);
            let non_null = self.check_non_null_type(non_optional, expression);
            let t = self.check_element_access_expression(node, non_null, mode);
            self.propagate_optional_type_marker(t, node, non_optional != expression_type)
        } else {
            let expression_type = self.check_non_null_expression(expression);
            self.check_element_access_expression(node, expression_type, mode)
        }
    }

    fn check_element_access_expression(&mut self, node: Node, expression_type: TypeId, mode: u32) -> TypeId {
        let assignment = self.assignment_target_kind(node);
        let object = if assignment != 0 || self.is_method_access_for_call(node) {
            self.get_widened_type(expression_type)
        } else {
            expression_type
        };
        let index_expression = self.child(node, F::ArgumentExpression);
        let index_type = self.check_expression(index_expression, 0);
        if self.is_error_type(object) || object == self.intrinsics.silent_never {
            return object;
        }
        if self.is_const_enum_object_type(object)
            && !matches!(self.kind(index_expression), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
        {
            self.error(index_expression, d::A_const_enum_member_can_only_be_accessed_using_a_string_literal, &[]);
            return self.intrinsics.error;
        }
        let effective = if self.is_for_in_variable_for_numeric_property_names(index_expression) {
            self.intrinsics.number
        } else {
            index_type
        };
        let flags = if assignment == 0 {
            access::EXPRESSION_POSITION
        } else {
            let mut flags = access::WRITING;
            if self.is_generic_object_type(object) && !self.is_this_type_parameter(object) {
                flags |= access::NO_INDEX_SIGNATURES;
            }
            if assignment == 2 {
                flags |= access::EXPRESSION_POSITION;
            }
            flags
        };
        let indexed = self.get_indexed_access_type_at(object, effective, flags, node).unwrap_or(self.intrinsics.error);
        let property = self.node_links(node).resolved_symbol.unwrap_or(0);
        let flow = self.get_flow_type_of_access_expression(node, property, indexed, index_expression, mode);
        self.check_indexed_access_index_type(flow, node)
    }

    fn is_for_in_variable_for_numeric_property_names(&mut self, expression: Node) -> bool {
        let inner = self.skip_parentheses(expression);
        if self.kind(inner) != k::IDENTIFIER {
            return false;
        }
        let symbol = self.get_resolved_symbol(inner);
        if self.symbol(symbol).flags & sf::VARIABLE == 0 {
            return false;
        }
        let mut child = expression;
        let mut node = self.parent(expression);
        while node.is_some() {
            if self.kind(node) == k::FOR_IN_STATEMENT && child == self.child(node, F::Statement) {
                let initializer = self.initializer(node);
                let variable = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
                    match self.elements(initializer, F::Declarations).first().copied() {
                        Some(declaration) if !matches!(self.kind(self.name(declaration)), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) => {
                            self.get_symbol_of_declaration(declaration)
                        }
                        _ => 0,
                    }
                } else if self.kind(initializer) == k::IDENTIFIER {
                    self.get_resolved_symbol(initializer)
                } else {
                    0
                };
                if variable == symbol {
                    let right = self.expression(node);
                    let t = self.get_type_of_expression(right);
                    let number = self.intrinsics.number;
                    if self.get_index_infos_of_type(t).len() == 1 && self.get_index_info_of_type(t, number).is_some() {
                        return true;
                    }
                }
            }
            child = node;
            node = self.parent(node);
        }
        false
    }

    pub(crate) fn check_indexed_access_index_type(&mut self, t: TypeId, access_node: Node) -> TypeId {
        let TypeData::IndexedAccess { object_type: object, index_type: index, .. } = self.ty(t).data else {
            return t;
        };
        let flags = crate::generated::flags::index_flags::NO_INDEX_SIGNATURES;
        let object_index_type = if self.is_generic_mapped_type(object)
            && self.get_mapped_type_name_type_kind(object) == super::mapped::NAME_TYPE_REMAPPING
        {
            self.get_index_type_for_mapped_type(object, flags)
        } else {
            self.get_index_type_ex(object, flags)
        };
        let number = self.intrinsics.number;
        let has_number_index = self.get_index_info_of_type(object, number).is_some();
        if self.every_type(index, |c, t| {
            c.is_type_assignable_to(t, object_index_type) || has_number_index && c.is_applicable_index_type(t, number)
        }) {
            if self.kind(access_node) == k::ELEMENT_ACCESS_EXPRESSION
                && self.assignment_target(access_node).is_some()
                && self.object_flags(object) & crate::generated::flags::object_flags::MAPPED != 0
                && self.get_mapped_type_modifiers(object) & super::mapped::modifiers::INCLUDE_READONLY != 0
            {
                let text = self.type_to_string(object);
                self.error(access_node, d::Index_signature_in_type_0_only_permits_reading, &[&text]);
            }
            return t;
        }
        if self.is_generic_object_type(object) {
            if let Some(name) = self.get_property_name_from_index(index) {
                let apparent = self.get_apparent_type(object);
                let parts = if self.flags(apparent) & tf::UNION != 0 { self.types_of(apparent) } else { vec![apparent] };
                let mut property = 0;
                for part in parts {
                    property = self.get_property_of_type(part, name);
                    if property != 0 {
                        break;
                    }
                }
                if property != 0 && self.get_declaration_modifier_flags_from_symbol(property, false) & (mf::PRIVATE | mf::PROTECTED) != 0 {
                    let text = self.atoms.get(name).to_vec();
                    self.error(access_node, d::Private_or_protected_member_0_cannot_be_accessed_on_a_type_parameter, &[&text]);
                    return self.intrinsics.error;
                }
            }
        }
        let index_text = self.type_to_string(index);
        let object_text = self.type_to_string(object);
        self.error(access_node, d::Type_0_cannot_be_used_to_index_type_1, &[&index_text, &object_text]);
        self.intrinsics.error
    }

    pub(crate) fn check_expression_with_type_arguments(&mut self, node: Node) -> TypeId {
        let is_with_arguments = self.kind(node) == k::EXPRESSION_WITH_TYPE_ARGUMENTS;
        if is_with_arguments
            && self.kind(self.expression(node)) == k::IMPORT_KEYWORD
            && self.has_list(node, F::TypeArguments)
        {
            self.grammar_error_on_node(
                node,
                d::This_use_of_import_is_invalid_import_calls_can_be_written_but_they_must_have_parentheses_and_cannot_have_type_arguments,
                &[],
            );
        } else {
            self.check_grammar_type_arguments(node);
        }
        for argument in self.elements(node, F::TypeArguments) {
            self.check_source_element(argument);
        }
        if is_with_arguments {
            let mut parent = self.parent(node);
            while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
                parent = self.parent(parent);
            }
            if self.kind(parent) == k::BINARY_EXPRESSION && self.operator(parent) == k::INSTANCE_OF_KEYWORD {
                let right = self.child(parent, F::Right);
                if self.is_node_descendant_of(node, right) {
                    self.error(node, d::The_right_hand_side_of_an_instanceof_expression_must_not_be_an_instantiation_expression, &[]);
                }
            }
        }
        let expression = if is_with_arguments { self.expression(node) } else { self.child(node, F::ExprName) };
        let is_this = !is_with_arguments && self.kind(expression) == k::IDENTIFIER && self.text_u16(expression) == utf16("this");
        let expression_type = if is_this { self.check_this_expression(expression) } else { self.check_expression(expression, 0) };
        self.get_instantiation_expression_type(expression_type, node)
    }

    pub(crate) fn get_instantiation_expression_type(&mut self, expression_type: TypeId, node: Node) -> TypeId {
        let arguments = self.elements(node, F::TypeArguments);
        if expression_type == self.intrinsics.silent_never || self.is_error_type(expression_type) || arguments.is_empty() {
            return expression_type;
        }
        if let Some(&t) = self.instantiation_expression_types.get(&(node, expression_type)) {
            return t;
        }
        let mut applicable = false;
        let mut non_applicable = None;
        let result = self.instantiated_expression_type(expression_type, node, &arguments, &mut applicable, &mut non_applicable);
        self.instantiation_expression_types.insert((node, expression_type), result);
        if let Some(bad) = if applicable { non_applicable } else { Some(expression_type) } {
            let text = self.type_to_string(bad);
            let (pos, end, _) = self.list_info(node, F::TypeArguments).unwrap_or((0, 0, false));
            let start = rustaco_ts_syntax::chars::skip_trivia(&self.program.files[node.file as usize].text, pos);
            let mut diagnostic = self.diagnostic_for_node(
                node,
                d::Type_0_has_no_signatures_for_which_the_type_argument_list_is_applicable,
                &[&text],
            );
            diagnostic.start = start as u32;
            diagnostic.length = (end.max(start) - start) as u32;
            self.add_diagnostic(diagnostic);
        }
        result
    }

    fn instantiated_expression_type(
        &mut self,
        t: TypeId,
        node: Node,
        arguments: &[Node],
        applicable: &mut bool,
        non_applicable: &mut Option<TypeId>,
    ) -> TypeId {
        let mut has_signatures = false;
        let mut has_applicable = false;
        let result = self.instantiated_expression_part(t, node, arguments, &mut has_signatures, &mut has_applicable, applicable, non_applicable);
        *applicable |= has_applicable;
        if has_signatures && !has_applicable {
            non_applicable.get_or_insert(t);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn instantiated_expression_part(
        &mut self,
        t: TypeId,
        node: Node,
        arguments: &[Node],
        has_signatures: &mut bool,
        has_applicable: &mut bool,
        applicable: &mut bool,
        non_applicable: &mut Option<TypeId>,
    ) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            let resolved = self.resolve_structured_type_members(t);
            let calls = self.instantiated_expression_signatures(&resolved.call_signatures, arguments);
            let constructs = self.instantiated_expression_signatures(&resolved.construct_signatures, arguments);
            *has_signatures |= !resolved.call_signatures.is_empty() || !resolved.construct_signatures.is_empty();
            *has_applicable |= !calls.is_empty() || !constructs.is_empty();
            if calls[..] != resolved.call_signatures[..] || constructs[..] != resolved.construct_signatures[..] {
                let name = self.atom("__instantiationExpression");
                let symbol = self.create_symbol(0, name);
                let result = self.create_anonymous_type(symbol, resolved.members, calls.into(), constructs.into(), resolved.index_infos.clone());
                self.ty_mut(result).object_flags |= of::INSTANTIATION_EXPRESSION_TYPE;
                self.object_mut(result).node = node;
                return result;
            }
        } else if flags & tf::INSTANTIABLE_NON_PRIMITIVE != 0 {
            let constraint = self.get_base_constraint_of_type(t);
            if constraint != 0 {
                let instantiated = self.instantiated_expression_part(
                    constraint,
                    node,
                    arguments,
                    has_signatures,
                    has_applicable,
                    applicable,
                    non_applicable,
                );
                if instantiated != constraint {
                    return instantiated;
                }
            }
        } else if flags & tf::UNION != 0 {
            return self.map_type(t, |c, part| c.instantiated_expression_type(part, node, arguments, applicable, non_applicable));
        } else if flags & tf::INTERSECTION != 0 {
            let types: Vec<TypeId> = self
                .types_of(t)
                .into_iter()
                .map(|part| {
                    self.instantiated_expression_part(
                        part,
                        node,
                        arguments,
                        has_signatures,
                        has_applicable,
                        applicable,
                        non_applicable,
                    )
                })
                .collect();
            return self.get_intersection_type(&types);
        }
        t
    }

    fn instantiated_expression_signatures(&mut self, signatures: &[SignatureId], arguments: &[Node]) -> Vec<SignatureId> {
        let mut result = Vec::new();
        for &signature in signatures {
            if self.signatures[signature as usize].type_parameters.is_none()
                || !self.has_correct_type_argument_arity(signature, arguments.len())
            {
                continue;
            }
            match self.check_type_arguments(signature, arguments, true, None) {
                Some(types) => {
                    let declaration = self.signatures[signature as usize].declaration;
                    let js = declaration.is_some() && self.is_in_js_file(declaration);
                    result.push(self.get_signature_instantiation(signature, types, js));
                }
                None => result.push(signature),
            }
        }
        result
    }

    pub(crate) fn check_satisfies_expression(&mut self, node: Node) -> TypeId {
        let target = self.type_node(node);
        self.check_source_element(target);
        let expression = self.expression(node);
        let expression_type = self.check_expression(expression, 0);
        let target_type = self.get_type_from_type_node(target);
        if self.is_error_type(target_type) {
            return target_type;
        }
        let mut error_node = self.parent(target);
        while error_node.is_some() && !matches!(self.kind(error_node), k::SATISFIES_EXPRESSION | k::JS_DOC_SATISFIES_TAG) {
            error_node = self.parent(error_node);
        }
        self.check_type_assignable_to_and_optionally_elaborate(
            expression_type,
            target_type,
            error_node,
            expression,
            Some(d::Type_0_does_not_satisfy_the_expected_type_1),
        );
        expression_type
    }

    // ---- assertions --------------------------------------------------------------------------

    pub(crate) fn check_assertion(&mut self, node: Node, mode: u32) -> TypeId {
        if self.kind(node) == k::TYPE_ASSERTION_EXPRESSION {
            let name = &self.program.files[node.file as usize].file_name;
            if name.ends_with(".cts") || name.ends_with(".mts") {
                self.grammar_error_on_node(
                    node,
                    d::This_syntax_is_reserved_in_files_with_the_mts_or_cts_extension_Use_an_as_expression_instead,
                    &[],
                );
            }
            if self.program.options.erasable_syntax_only {
                let start = rustaco_ts_syntax::chars::skip_trivia(
                    &self.program.files[node.file as usize].text,
                    self.tree(node).node(node.id).pos as usize,
                );
                let expression = self.expression(node);
                let end = self.tree(expression).node(expression.id).pos as usize;
                let mut diagnostic =
                    self.diagnostic_for_node(node, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
                diagnostic.start = start as u32;
                diagnostic.length = end.saturating_sub(start) as u32;
                self.add_diagnostic(diagnostic);
            }
        }
        let type_node = self.type_node(node);
        let expression = self.expression(node);
        let expression_type = self.check_expression(expression, mode);
        if self.is_const_type_reference(type_node) {
            if !self.is_valid_const_assertion_argument(expression) {
                self.error(
                    expression,
                    d::A_const_assertions_can_only_be_applied_to_references_to_enum_members_or_string_number_boolean_array_or_object_literals,
                    &[],
                );
            }
            return self.get_regular_type_of_literal_type(expression_type);
        }
        self.assertion_expression_types.insert(node, expression_type);
        self.check_source_element(type_node);
        self.check_node_deferred(node);
        self.get_type_from_type_node(type_node)
    }

    pub(crate) fn check_assertion_deferred(&mut self, node: Node) {
        let type_node = self.type_node(node);
        let error_node = if self.kind(node) == k::PARENTHESIZED_EXPRESSION { type_node } else { node };
        let Some(&asserted) = self.assertion_expression_types.get(&node) else { return };
        let base = self.get_base_type_of_literal_type(asserted);
        let expression_type = self.get_regular_type_of_object_literal(base);
        let target = self.get_type_from_type_node(type_node);
        if !self.is_error_type(target) {
            let widened = self.get_widened_type(expression_type);
            if !self.is_type_comparable_to(target, widened) {
                self.check_type_comparable_to(
                    expression_type,
                    target,
                    error_node,
                    Some(d::Conversion_of_type_0_to_type_1_may_be_a_mistake_because_neither_type_sufficiently_overlaps_with_the_other_If_this_was_intentional_convert_the_expression_to_unknown_first),
                );
            }
        }
    }

    // ---- unary and conditional --------------------------------------------------------------

    fn check_delete_expression(&mut self, node: Node) -> TypeId {
        let operand = self.expression(node);
        self.check_expression(operand, 0);
        let expression = self.skip_parentheses(operand);
        let boolean = self.intrinsics.boolean;
        if !u::is_access_expression(self.tree(expression), expression.id) {
            self.error(expression, d::The_operand_of_a_delete_operator_must_be_a_property_reference, &[]);
            return boolean;
        }
        if self.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION && self.kind(self.name(expression)) == k::PRIVATE_IDENTIFIER {
            self.error(expression, d::The_operand_of_a_delete_operator_cannot_be_a_private_identifier, &[]);
        }
        if let Some(resolved) = self.node_links(expression).resolved_symbol {
            let symbol = self.get_export_symbol_of_value_symbol_if_exported(resolved);
            if symbol != 0 {
                if self.is_readonly_symbol(symbol) {
                    self.error(expression, d::The_operand_of_a_delete_operator_cannot_be_a_read_only_property, &[]);
                } else {
                    let t = self.get_type_of_symbol(symbol);
                    let optional = if self.program.options.exact_optional_property_types {
                        self.symbol(symbol).flags & sf::OPTIONAL != 0
                    } else {
                        self.has_type_facts(t, facts::IS_UNDEFINED)
                    };
                    if self.strict_null_checks() && self.flags(t) & (tf::ANY_OR_UNKNOWN | tf::NEVER) == 0 && !optional {
                        self.error(expression, d::The_operand_of_a_delete_operator_must_be_optional, &[]);
                    }
                }
            }
        }
        boolean
    }

    fn check_prefix_unary_expression(&mut self, node: Node) -> TypeId {
        let operand = self.child(node, F::Operand);
        let operand_type = self.check_expression(operand, 0);
        if operand_type == self.intrinsics.silent_never {
            return operand_type;
        }
        let operator = self.operator(node);
        match self.kind(operand) {
            k::NUMERIC_LITERAL => {
                if matches!(operator, k::MINUS_TOKEN | k::PLUS_TOKEN) {
                    let mut value = string_to_number(self.text_u16(operand));
                    if operator == k::MINUS_TOKEN {
                        value = -value;
                    }
                    let literal = self.get_number_literal_type(value);
                    return self.get_fresh_type_of_literal_type(literal);
                }
            }
            k::BIG_INT_LITERAL => {
                if operator == k::MINUS_TOKEN {
                    let literal = self.big_int_literal_of(operand, true);
                    return self.get_fresh_type_of_literal_type(literal);
                }
            }
            _ => {}
        }
        match operator {
            k::PLUS_TOKEN | k::MINUS_TOKEN | k::TILDE_TOKEN => {
                self.check_non_null_type(operand_type, operand);
                if self.maybe_type_of_kind_considering_base_constraint(operand_type, tf::ES_SYMBOL_LIKE) {
                    let text = utf16(token_to_string(operator));
                    self.error(operand, d::The_0_operator_cannot_be_applied_to_type_symbol, &[&text]);
                }
                if operator == k::PLUS_TOKEN {
                    if self.maybe_type_of_kind_considering_base_constraint(operand_type, tf::BIG_INT_LIKE) {
                        let base = self.get_base_type_of_literal_type(operand_type);
                        let base_text = self.type_to_string(base);
                        let text = utf16(token_to_string(operator));
                        self.error(operand, d::Operator_0_cannot_be_applied_to_type_1, &[&text, &base_text]);
                    }
                    return self.intrinsics.number;
                }
                self.get_unary_result_type(operand_type)
            }
            k::EXCLAMATION_TOKEN => {
                self.check_truthiness_of_type(operand_type, operand);
                let found = self.get_type_facts(operand_type, facts::TRUTHY | facts::FALSY);
                if found == facts::TRUTHY {
                    self.intrinsics.false_
                } else if found == facts::FALSY {
                    self.intrinsics.true_
                } else {
                    self.intrinsics.boolean
                }
            }
            k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN => {
                self.check_increment_operand(operand, operand_type);
                self.get_unary_result_type(operand_type)
            }
            _ => self.intrinsics.error,
        }
    }

    fn check_increment_operand(&mut self, operand: Node, operand_type: TypeId) {
        let non_null = self.check_non_null_type(operand_type, operand);
        let ok = self.check_arithmetic_operand_type(
            operand,
            non_null,
            d::An_arithmetic_operand_must_be_of_type_any_number_bigint_or_an_enum_type,
        );
        if ok {
            self.check_reference_expression(
                operand,
                d::The_operand_of_an_increment_or_decrement_operator_must_be_a_variable_or_a_property_access,
                d::The_operand_of_an_increment_or_decrement_operator_may_not_be_an_optional_property_access,
            );
        }
    }

    fn check_postfix_unary_expression(&mut self, node: Node) -> TypeId {
        let operand = self.child(node, F::Operand);
        let operand_type = self.check_expression(operand, 0);
        if operand_type == self.intrinsics.silent_never {
            return operand_type;
        }
        self.check_increment_operand(operand, operand_type);
        self.get_unary_result_type(operand_type)
    }

    fn get_unary_result_type(&mut self, operand_type: TypeId) -> TypeId {
        if self.maybe_type_of_kind(operand_type, tf::BIG_INT_LIKE) {
            return if self.is_type_assignable_to_kind(operand_type, tf::ANY_OR_UNKNOWN)
                || self.maybe_type_of_kind(operand_type, tf::NUMBER_LIKE)
            {
                self.intrinsics.number_or_big_int
            } else {
                self.intrinsics.bigint
            };
        }
        self.intrinsics.number
    }

    pub(crate) fn check_arithmetic_operand_type(&mut self, operand: Node, t: TypeId, message: Message) -> bool {
        let number_or_big_int = self.intrinsics.number_or_big_int;
        if !self.is_type_assignable_to(t, number_or_big_int) {
            self.error(operand, message, &[]);
            return false;
        }
        true
    }

    pub(crate) fn check_reference_expression(&mut self, expression: Node, invalid: Message, optional: Message) -> bool {
        let id = u::skip_outer_expressions(self.tree(expression), expression.id, u::outer::ASSERTIONS | u::outer::PARENTHESES);
        let node = self.at(expression, id);
        if self.kind(node) != k::IDENTIFIER && !u::is_access_expression(self.tree(node), node.id) {
            self.error(expression, invalid, &[]);
            return false;
        }
        if self.node_flags(node) & node_flags::OPTIONAL_CHAIN != 0 {
            self.error(expression, optional, &[]);
            return false;
        }
        true
    }

    fn check_conditional_expression(&mut self, node: Node, mode: u32) -> TypeId {
        let condition = self.child(node, F::Condition);
        let t = self.check_truthiness_expression(condition, mode);
        let when_true = self.child(node, F::WhenTrue);
        self.check_testing_known_truthy_callable_or_awaitable_or_enum_member_type(condition, t, when_true);
        let a = self.check_expression(when_true, mode);
        let when_false = self.child(node, F::WhenFalse);
        let b = self.check_expression(when_false, mode);
        self.get_union_type_ex(&[a, b], union_reduction::SUBTYPE, 0, None, 0)
    }

    pub(crate) fn check_truthiness_expression(&mut self, node: Node, mode: u32) -> TypeId {
        let t = self.check_expression(node, mode);
        self.check_truthiness_of_type(t, node);
        t
    }

    pub(crate) fn check_truthiness_of_type(&mut self, t: TypeId, node: Node) {
        if self.flags(t) & tf::VOID != 0 {
            self.error(node, d::An_expression_of_type_void_cannot_be_tested_for_truthiness, &[]);
        } else {
            let semantics = self.get_syntactic_truthy_semantics(node);
            if semantics != 3 {
                let message = if semantics == 1 {
                    d::This_kind_of_expression_is_always_truthy
                } else {
                    d::This_kind_of_expression_is_always_falsy
                };
                self.error(node, message, &[]);
            }
        }
    }

    /// 1 is always truthy, 2 always falsy, 3 either.
    fn get_syntactic_truthy_semantics(&mut self, node: Node) -> u8 {
        let id = u::skip_outer_expressions(self.tree(node), node.id, u::outer::ALL);
        let node = self.at(node, id);
        match self.kind(node) {
            k::NUMERIC_LITERAL => {
                let text = self.text_u16(node);
                if text == [u16::from(b'0')] || text == [u16::from(b'1')] {
                    3
                } else {
                    1
                }
            }
            k::ARRAY_LITERAL_EXPRESSION
            | k::ARROW_FUNCTION
            | k::BIG_INT_LITERAL
            | k::CLASS_EXPRESSION
            | k::FUNCTION_EXPRESSION
            | k::JSX_ELEMENT
            | k::JSX_SELF_CLOSING_ELEMENT
            | k::OBJECT_LITERAL_EXPRESSION
            | k::REGULAR_EXPRESSION_LITERAL => 1,
            k::VOID_EXPRESSION | k::NULL_KEYWORD => 2,
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::STRING_LITERAL => {
                if self.text_u16(node).is_empty() {
                    2
                } else {
                    1
                }
            }
            k::CONDITIONAL_EXPRESSION => {
                let a = self.child(node, F::WhenTrue);
                let b = self.child(node, F::WhenFalse);
                self.get_syntactic_truthy_semantics(a) | self.get_syntactic_truthy_semantics(b)
            }
            k::IDENTIFIER => {
                if self.get_resolved_symbol(node) == self.undefined_symbol {
                    2
                } else {
                    3
                }
            }
            _ => 3,
        }
    }

    // ---- declarations' initializers ---------------------------------------------------------

    pub(crate) fn check_declaration_initializer(&mut self, declaration: Node, mode: u32, contextual: Option<TypeId>) -> TypeId {
        let initializer = self.get_effective_initializer(declaration);
        if self.is_in_js_file(declaration) && !self.js_docs(declaration).is_empty() {
            self.unported("satisfies tags on declarations");
        }
        let t = match self.get_quick_type_of_expression(initializer) {
            Some(t) => t,
            None => match contextual {
                Some(contextual) => self.check_expression_with_contextual_type(initializer, contextual, mode),
                None => self.check_expression_cached(initializer, mode),
            },
        };
        let root = if self.kind(declaration) == k::BINDING_ELEMENT { self.walk_up_binding_elements_and_patterns(declaration) } else { declaration };
        if self.kind(root) == k::PARAMETER {
            let name = self.name(declaration);
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                self.unported("padding a destructured parameter's type");
            }
        }
        t
    }

    pub(crate) fn widen_type_inferred_from_initializer(&mut self, declaration: Node, t: TypeId) -> TypeId {
        let widened = self.get_widened_literal_type_for_initializer(declaration, t);
        if self.is_in_js_file(declaration) {
            if self.is_empty_literal_type(widened) {
                let any = self.intrinsics.any;
                self.report_implicit_any(declaration, any, None);
                return any;
            }
            if self.is_empty_array_literal_type(widened) {
                let any_array = self.any_array_type;
                self.report_implicit_any(declaration, any_array, None);
                return any_array;
            }
        }
        widened
    }

    pub(crate) fn get_widened_literal_type_for_initializer(&mut self, declaration: Node, t: TypeId) -> TypeId {
        if self.combined_node_flags(declaration) & 6 != 0 || self.is_declaration_readonly(declaration) {
            t
        } else {
            self.get_widened_literal_type(t)
        }
    }

    pub(crate) fn is_declaration_readonly(&self, declaration: Node) -> bool {
        u::combined_modifier_flags(self.tree(declaration), declaration.id) & mf::READONLY != 0
            && !(self.kind(declaration) == k::PARAMETER && self.parent(declaration).is_some() && self.kind(self.parent(declaration)) == k::CONSTRUCTOR)
    }

    pub(crate) fn grammar_error_at(&mut self, node: Node, start: usize, length: usize, message: Message) -> bool {
        if self.has_parse_diagnostics(node.file) {
            return false;
        }
        let diagnostic = Diagnostic::new(Some(node.file as usize), start as u32, length as u32, MessageChain::new(message, &[]));
        self.add_diagnostic(diagnostic);
        true
    }
}
