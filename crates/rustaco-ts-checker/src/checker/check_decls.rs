//! The checks of declarations: functions and signatures, parameters and type parameters, merged
//! declarations and the names they may not take, members and type syntax.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::chars::skip_trivia;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::modifier_flags as mf;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

pub(crate) mod function_flags {
    pub const GENERATOR: u32 = 1;
    pub const ASYNC: u32 = 2;
    pub const INVALID: u32 = 4;
}

const HAS_EXPLICIT_RETURN: u32 = 1024;

impl<'p> Checker<'p> {
    /// The position, end and trailing comma of a node list.
    pub(crate) fn list_info(&self, node: Node, field: F) -> Option<(usize, usize, bool)> {
        if !self.has_list(node, field) {
            return None;
        }
        let tree = self.tree(node);
        let list = tree.list_of(tree.slot(node.id, field));
        Some((list.pos as usize, list.end as usize, list.has_trailing_comma))
    }

    pub(crate) fn check_grammar_for_disallowed_trailing_comma(&mut self, node: Node, field: F, message: Message) -> bool {
        match self.list_info(node, field) {
            Some((_, end, true)) => {
                let first = self.elements(node, field).first().copied().unwrap_or(node);
                self.grammar_error_at(first, end - 1, 1, message)
            }
            _ => false,
        }
    }

    pub(crate) fn check_grammar_type_arguments(&mut self, node: Node) -> bool {
        if self.check_grammar_for_disallowed_trailing_comma(node, F::TypeArguments, d::Trailing_comma_not_allowed) {
            return true;
        }
        if let Some((pos, end, _)) = self.list_info(node, F::TypeArguments) {
            if self.elements(node, F::TypeArguments).is_empty() {
                let start = pos - 1;
                let end = skip_trivia(self.source(node), end) + 1;
                return self.grammar_error_at(node, start, end - start, d::Type_argument_list_cannot_be_empty);
            }
        }
        false
    }

    pub(crate) fn function_flags(&self, node: Node) -> u32 {
        use function_flags::*;
        if node.is_none() {
            return INVALID;
        }
        let mut flags = 0;
        let kind = self.kind(node);
        if matches!(kind, k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION) && self.child(node, F::AsteriskToken).is_some() {
            flags |= GENERATOR;
        }
        if matches!(kind, k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION | k::ARROW_FUNCTION)
            && self.has_modifier(node, mf::ASYNC)
        {
            flags |= ASYNC;
        }
        if self.body(node).is_none() {
            flags |= INVALID;
        }
        flags
    }

    /// `getCombinedModifierFlags` with the ambient and export rules of the declaration's container.
    fn get_effective_declaration_flags(&mut self, n: Node, flags_to_check: u32) -> u32 {
        let mut flags = u::combined_modifier_flags(self.tree(n), n.id);
        let parent = self.parent(n);
        let parent_kind = self.kind(parent);
        if !matches!(parent_kind, k::INTERFACE_DECLARATION | k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
            && self.node_flags(n) & node_flags::AMBIENT != 0
        {
            let container = self.enclosing_container(n);
            if container.is_some()
                && self.node_flags(container) & 128 != 0
                && flags & mf::AMBIENT == 0
                && !(parent_kind == k::MODULE_BLOCK
                    && self.kind(self.parent(parent)) == k::MODULE_DECLARATION
                    && self.is_global_scope_augmentation(self.parent(parent)))
            {
                flags |= mf::EXPORT;
            }
            flags |= mf::AMBIENT;
        }
        flags & flags_to_check
    }

    fn enclosing_container(&self, node: Node) -> Node {
        self.find_ancestor(self.parent(node), |c, n| {
            matches!(
                c.kind(n),
                k::SOURCE_FILE
                    | k::MODULE_DECLARATION
                    | k::CLASS_DECLARATION
                    | k::CLASS_EXPRESSION
                    | k::INTERFACE_DECLARATION
                    | k::TYPE_LITERAL
                    | k::ENUM_DECLARATION
                    | k::OBJECT_LITERAL_EXPRESSION
            ) || c.is_function_like(n)
                || c.kind(n) == k::TYPE_ALIAS_DECLARATION
                || c.kind(n) == k::MAPPED_TYPE
                || c.kind(n) == k::CONDITIONAL_TYPE
        })
    }

    pub(crate) fn containing_function_or_class_static_block(&self, node: Node) -> Node {
        self.find_ancestor(self.parent(node), |c, n| c.is_function_like(n) || c.kind(n) == k::CLASS_STATIC_BLOCK_DECLARATION)
    }

    pub(crate) fn walk_up_parenthesized_types(&self, mut node: Node) -> Node {
        while node.is_some() && self.kind(node) == k::PARENTHESIZED_TYPE {
            node = self.parent(node);
        }
        node
    }

    // Type parameters and parameters.

    pub(crate) fn check_type_parameters(&mut self, declarations: &[Node]) {
        let mut seen_default = false;
        for (i, &node) in declarations.iter().enumerate() {
            self.check_type_parameter(node);
            let default = self.child(node, F::Default);
            if default.is_some() {
                seen_default = true;
                self.check_type_parameters_not_referenced(default, declarations, i);
            } else if seen_default {
                self.error(node, d::Required_type_parameters_may_not_follow_optional_type_parameters, &[]);
            }
            let symbol = self.node_symbol(node);
            for j in 0..i {
                if self.node_symbol(declarations[j]) == symbol {
                    let name = self.name(node);
                    let text = self.declaration_name_to_string(name);
                    self.error(name, d::Duplicate_identifier_0, &[&text]);
                }
            }
        }
    }

    fn check_type_parameters_not_referenced(&mut self, root: Node, type_parameters: &[Node], index: usize) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if self.kind(node) == k::TYPE_REFERENCE {
                let t = self.get_type_from_type_node(node);
                if self.flags(t) & tf::TYPE_PARAMETER != 0 {
                    for &declaration in &type_parameters[index..] {
                        let symbol = self.get_symbol_of_declaration(declaration);
                        if self.ty(t).symbol == symbol {
                            self.error(node, d::Type_parameter_defaults_can_only_reference_previously_declared_type_parameters, &[]);
                        }
                    }
                }
            }
            let mut children = Vec::new();
            self.tree(node).for_each_child(node.id, &mut |c| {
                children.push(c);
                false
            });
            stack.extend(children.into_iter().rev().map(|c| self.at(node, c)));
        }
    }

    pub(crate) fn check_type_parameter(&mut self, node: Node) {
        self.check_grammar_modifiers(node);
        let expression = self.expression(node);
        if expression.is_some() {
            self.grammar_error_on_first_token(expression, d::Type_expected);
        }
        let constraint_node = self.child(node, F::Constraint);
        self.check_source_element(constraint_node);
        let default_node = self.child(node, F::Default);
        self.check_source_element(default_node);
        let symbol = self.get_symbol_of_declaration(node);
        let type_parameter = self.get_declared_type_of_type_parameter(symbol);
        self.get_base_constraint_of_type(type_parameter);
        if !self.has_non_circular_type_parameter_default(type_parameter) {
            let text = self.type_to_string(type_parameter);
            self.error(default_node, d::Type_parameter_0_has_a_circular_default, &[&text]);
        }
        let constraint = self.get_constraint_of_type_parameter(type_parameter);
        let default = self.get_default_from_type_parameter(type_parameter);
        if let Some(constraint) = constraint {
            if default != 0 {
                let mapper = self.create_type_mapper(vec![type_parameter].into(), Some(vec![default].into()));
                let instantiated = self.instantiate_type(constraint, mapper);
                let target = self.get_type_with_this_argument(instantiated, default, false);
                self.check_type_assignable_to(default, target, default_node, Some(d::Type_0_does_not_satisfy_the_constraint_1));
            }
        }
        self.check_node_deferred(node);
        let name = self.name(node);
        self.check_type_name_is_reserved(name, d::Type_parameter_name_cannot_be_0);
    }

    pub(crate) fn check_type_parameter_deferred(&mut self, node: Node) {
        let parent = self.parent(node);
        if self.kind(parent) == k::INTERFACE_DECLARATION || self.is_class_like(parent) || self.kind(parent) == k::TYPE_ALIAS_DECLARATION {
            let symbol = self.get_symbol_of_declaration(node);
            let type_parameter = self.get_declared_type_of_type_parameter(symbol);
            let modifiers = self.get_type_parameter_modifiers(type_parameter) & (mf::IN | mf::OUT);
            if modifiers != 0 {
                let parent_symbol = self.get_symbol_of_declaration(parent);
                let declared = self.get_declared_type_of_symbol(parent_symbol);
                if self.kind(parent) == k::TYPE_ALIAS_DECLARATION && self.object_flags(declared) & (16 | 32) == 0 {
                    self.error(node, d::Variance_annotations_are_only_supported_in_type_aliases_for_object_function_constructor_and_mapped_types, &[]);
                } else if modifiers == mf::IN || modifiers == mf::OUT {
                    let out = modifiers == mf::OUT;
                    let sub = self.intrinsics.marker_sub_for_check;
                    let sup = self.intrinsics.marker_super_for_check;
                    let source = self.create_marker_type(parent_symbol, type_parameter, if out { sub } else { sup });
                    let target = self.create_marker_type(parent_symbol, type_parameter, if out { sup } else { sub });
                    let saved = std::mem::replace(&mut self.variance_type_parameter, type_parameter);
                    self.check_type_assignable_to(source, target, node, Some(d::Type_0_is_not_assignable_to_type_1_as_implied_by_variance_annotation));
                    self.variance_type_parameter = saved;
                }
            }
        }
    }

    pub(crate) fn check_parameter(&mut self, node: Node) {
        self.check_grammar_modifiers(node);
        self.check_variable_like_declaration(node);
        let func = u::containing_function(self.tree(node), node.id);
        let func = self.at(node, func);
        let name = self.name(node);
        let is_identifier = name.is_some() && self.kind(name) == k::IDENTIFIER;
        let name_text = if is_identifier { String::from_utf16_lossy(self.text_u16(name)) } else { String::new() };
        let func_kind = self.kind(func);
        if self.has_modifier(node, mf::PARAMETER_PROPERTY_MODIFIER) {
            if self.program.options.erasable_syntax_only {
                self.error(node, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
            }
            if !(func_kind == k::CONSTRUCTOR && !self.node_is_missing(self.body(func))) {
                self.error(node, d::A_parameter_property_is_only_allowed_in_a_constructor_implementation, &[]);
            }
            if func_kind == k::CONSTRUCTOR && name_text == "constructor" {
                self.error(name, d::constructor_cannot_be_used_as_a_parameter_property_name, &[]);
            }
        }
        if self.initializer(node).is_none()
            && self.is_optional_declaration(node)
            && u::is_binding_pattern(self.tree(node), name.id)
            && self.body(func).is_some()
        {
            self.error(node, d::A_binding_pattern_parameter_cannot_be_optional_in_an_implementation_signature, &[]);
        }
        if name_text == "this" || name_text == "new" {
            let text = utf16(&name_text);
            if self.parameters_of(func).first() != Some(&node) {
                self.error(node, d::A_0_parameter_must_be_the_first_parameter, &[&text]);
            }
            if matches!(func_kind, k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CONSTRUCTOR_TYPE) {
                self.error(node, d::A_constructor_cannot_have_a_this_parameter, &[]);
            }
            if func_kind == k::ARROW_FUNCTION {
                self.error(node, d::An_arrow_function_cannot_have_a_this_parameter, &[]);
            }
            if matches!(func_kind, k::GET_ACCESSOR | k::SET_ACCESSOR) {
                self.error(node, d::get_and_set_accessors_cannot_declare_this_parameters, &[]);
            }
        }
        if self.child(node, F::DotDotDotToken).is_some() && !u::is_binding_pattern(self.tree(node), name.id) {
            let symbol = self.node_symbol(node);
            let t = self.get_type_of_symbol(symbol);
            let reduced = self.get_reduced_type(t);
            let readonly_array = self.any_readonly_array_type;
            if !self.is_type_assignable_to(reduced, readonly_array) {
                self.error(node, d::A_rest_parameter_must_be_of_an_array_type, &[]);
            }
        }
    }

    // Signatures and functions.

    pub(crate) fn check_signature_declaration(&mut self, node: Node) {
        let kind = self.kind(node);
        if kind == k::INDEX_SIGNATURE {
            self.check_grammar_index_signature(node);
        } else if matches!(
            kind,
            k::FUNCTION_TYPE | k::FUNCTION_DECLARATION | k::CONSTRUCTOR_TYPE | k::CALL_SIGNATURE | k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE
        ) {
            self.check_grammar_function_like_declaration(node);
        }
        let flags = self.function_flags(node);
        if flags & function_flags::INVALID == 0 {
            let target = self.program.options.emit_script_target();
            let both = function_flags::ASYNC | function_flags::GENERATOR;
            if flags & both == both && target < 5 || flags & both == function_flags::ASYNC && target < 4 || flags & both != 0 && target < 2 {
                self.check_external_emit_helpers(node);
            }
        }
        let type_parameters = self.get_effective_type_parameter_declarations(node);
        self.check_type_parameters(&type_parameters);
        self.check_unmatched_js_doc_parameters(node);
        for parameter in self.parameters_of(node) {
            self.check_parameter(parameter);
        }
        let type_node = self.type_node(node);
        if type_node.is_some() {
            self.check_source_element(type_node);
        }
        self.check_collision_with_arguments_in_generated_code(node);
        let return_type_node = self.get_effective_return_type_node(node);
        if self.program.options.no_implicit_any() && return_type_node.is_none() {
            if kind == k::CONSTRUCT_SIGNATURE {
                self.error(node, d::Construct_signature_which_lacks_return_type_annotation_implicitly_has_an_any_return_type, &[]);
            } else if kind == k::CALL_SIGNATURE {
                self.error(node, d::Call_signature_which_lacks_return_type_annotation_implicitly_has_an_any_return_type, &[]);
            }
        }
        if return_type_node.is_some() {
            let flags = self.function_flags(node);
            if flags & (function_flags::INVALID | function_flags::GENERATOR) == function_flags::GENERATOR {
                let return_type = self.get_type_from_type_node(return_type_node);
                if return_type == self.intrinsics.void {
                    self.error(return_type_node, d::A_generator_cannot_have_a_void_type_annotation, &[]);
                } else {
                    self.check_generator_instantiation_assignability_to_return_type(return_type, flags, return_type_node);
                }
            } else if flags & 3 == function_flags::ASYNC {
                self.check_async_function_return_type(node, return_type_node, return_type_node);
            }
        }
        if kind != k::INDEX_SIGNATURE && kind != k::JS_DOC_FUNCTION_TYPE {
            self.register_for_unused_identifiers_check(node);
        }
    }

    fn check_unmatched_js_doc_parameters(&mut self, node: Node) {
        if self.is_in_js_file(node) && !self.js_docs(node).is_empty() {
            self.unported("checkUnmatchedJSDocParameters");
        }
    }

    fn check_collision_with_arguments_in_generated_code(&mut self, node: Node) {
        if self.program.options.emit_script_target() >= 2
            || !self.parameters_of(node).iter().any(|&p| self.child(p, F::DotDotDotToken).is_some())
            || self.node_flags(node) & node_flags::AMBIENT != 0
            || self.node_is_missing(self.body(node))
        {
            return;
        }
        for p in self.parameters_of(node) {
            let name = self.name(p);
            if name.is_some() && self.kind(name) == k::IDENTIFIER && self.text_u16(name) == utf16("arguments").as_slice() {
                self.error(p, d::Duplicate_identifier_arguments_Compiler_uses_arguments_to_initialize_rest_parameters, &[]);
            }
        }
    }

    pub(crate) fn check_function_declaration(&mut self, node: Node) {
        self.check_function_or_method_declaration(node);
        self.check_grammar_for_generator(node);
        let name = self.name(node);
        self.check_collisions_for_declaration_name(node, name);
    }

    pub(crate) fn check_function_or_method_declaration(&mut self, node: Node) {
        self.check_decorators(node);
        self.check_signature_declaration(node);
        let flags = self.function_flags(node);
        let name = self.name(node);
        if name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name);
        }
        if self.has_bindable_name(node) {
            let symbol = self.get_symbol_of_declaration(node);
            let local = self.node_local_symbol(node);
            let local = if local != 0 { local } else { symbol };
            let kind = self.kind(node);
            let first = self.symbol(local).declarations.iter().copied().find(|&declaration| {
                self.kind(declaration) == kind && self.node_flags(declaration) & node_flags::JAVASCRIPT_FILE == 0
            });
            if first == Some(node) {
                self.check_function_or_constructor_symbol(local);
            }
            if self.symbol(symbol).parent != 0 {
                self.check_function_or_constructor_symbol(symbol);
            }
        }
        let body = if self.kind(node) == k::METHOD_SIGNATURE { Node::NONE } else { self.body(node) };
        self.check_source_element(body);
        let annotated = self.get_return_type_from_annotation(node);
        self.check_all_code_paths_in_non_void_function_return_or_throw(node, annotated);
        if self.get_effective_return_type_node(node).is_none() {
            if self.node_is_missing(body) && !self.is_private_within_ambient(node) {
                let any = self.intrinsics.any;
                self.report_implicit_any(node, any, None);
            }
            if flags & function_flags::GENERATOR != 0 && !self.node_is_missing(body) {
                let signature = self.get_signature_from_declaration(node);
                self.get_return_type_of_signature(signature);
            }
        }
        if self.is_in_js_file(node) && !self.js_docs(node).is_empty() {
            self.unported("JSDoc type tags on functions");
        }
    }

    pub(crate) fn check_grammar_for_generator(&mut self, node: Node) -> bool {
        let asterisk = self.child(node, F::AsteriskToken);
        if asterisk.is_some() {
            if self.node_flags(node) & node_flags::AMBIENT != 0 {
                return self.grammar_error_on_node(asterisk, d::Generators_are_not_allowed_in_an_ambient_context, &[]);
            }
            if self.body(node).is_none() {
                return self.grammar_error_on_node(asterisk, d::An_overload_signature_cannot_be_declared_as_a_generator, &[]);
            }
        }
        false
    }

    pub(crate) fn check_all_code_paths_in_non_void_function_return_or_throw(&mut self, func: Node, return_type: Option<TypeId>) {
        let flags = self.function_flags(func);
        let t = match return_type {
            Some(t) => Some(self.unwrap_return_type(t, flags)),
            None => None,
        };
        if let Some(t) = t {
            if self.maybe_type_of_kind(t, tf::VOID) || self.flags(t) & (tf::ANY | tf::UNDEFINED) != 0 {
                return;
            }
        }
        let body = self.body(func);
        if self.kind(func) == k::METHOD_SIGNATURE || self.node_is_missing(body) || self.kind(body) != k::BLOCK {
            return;
        }
        if !self.function_has_implicit_return(func) {
            return;
        }
        let explicit = self.node_flags(func) & HAS_EXPLICIT_RETURN != 0;
        let type_node = self.get_effective_return_type_node(func);
        let error_node = if type_node.is_some() { type_node } else { func };
        let undefined = self.intrinsics.undefined;
        match t {
            Some(t) if self.flags(t) & tf::NEVER != 0 => {
                self.error(error_node, d::A_function_returning_never_cannot_have_a_reachable_end_point, &[]);
            }
            Some(_) if !explicit => {
                self.error(error_node, d::A_function_whose_declared_type_is_neither_undefined_void_nor_any_must_return_a_value, &[]);
            }
            Some(t) if self.strict_null_checks() && !self.is_type_assignable_to(undefined, t) => {
                self.error(error_node, d::Function_lacks_ending_return_statement_and_return_type_does_not_include_undefined, &[]);
            }
            _ if self.program.options.no_implicit_returns => {
                if t.is_none() {
                    if !explicit {
                        return;
                    }
                    let signature = self.get_signature_from_declaration(func);
                    let inferred = self.get_return_type_of_signature(signature);
                    if self.is_unwrapped_return_type_undefined_void_or_any(func, inferred) {
                        return;
                    }
                }
                self.error(error_node, d::Not_all_code_paths_return_a_value, &[]);
            }
            _ => {}
        }
    }

    pub(crate) fn function_has_implicit_return(&mut self, func: Node) -> bool {
        let flow = self.bound(func).node(func.id).end_flow_node;
        flow != 0 && self.is_reachable_flow_node(func.file, flow)
    }

    pub(crate) fn unwrap_return_type(&mut self, return_type: TypeId, flags: u32) -> TypeId {
        let is_async = flags & function_flags::ASYNC != 0;
        if flags & function_flags::GENERATOR != 0 {
            let Some(returned) = self.get_iteration_type_of_generator_function_return_type(
                super::iteration::IterationKind::Return,
                return_type,
                is_async,
            ) else {
                return self.intrinsics.error;
            };
            return if is_async {
                let unwrapped = self.unwrap_awaited_type(returned);
                self.awaited_type_no_alias(unwrapped, None)
            } else {
                returned
            };
        }
        if is_async {
            let awaited = self.awaited_type_no_alias(return_type, None);
            if awaited != 0 {
                awaited
            } else {
                self.intrinsics.error
            }
        } else {
            return_type
        }
    }

    fn is_unwrapped_return_type_undefined_void_or_any(&mut self, func: Node, return_type: TypeId) -> bool {
        let flags = self.function_flags(func);
        let t = self.unwrap_return_type(return_type, flags);
        self.maybe_type_of_kind(t, tf::VOID) || self.flags(t) & (tf::ANY | tf::UNDEFINED) != 0
    }

    pub(crate) fn check_return_statement(&mut self, node: Node) {
        if self.check_grammar_statement_in_ambient_context(node) {
            return;
        }
        let container = self.containing_function_or_class_static_block(node);
        if container.is_some() && self.kind(container) == k::CLASS_STATIC_BLOCK_DECLARATION {
            self.grammar_error_on_first_token(node, d::A_return_statement_cannot_be_used_inside_a_class_static_block);
            return;
        }
        if container.is_none() {
            self.grammar_error_on_first_token(node, d::A_return_statement_can_only_be_used_within_a_function_body);
            return;
        }
        let signature = self.get_signature_from_declaration(container);
        let return_type = self.get_return_type_of_signature(signature);
        let expression = self.expression(node);
        let undefined = self.intrinsics.undefined;
        let kind = self.kind(container);
        if self.strict_null_checks() || expression.is_some() || self.flags(return_type) & tf::NEVER != 0 {
            let expr_type = if expression.is_some() { self.check_expression_cached(expression, 0) } else { undefined };
            if kind == k::SET_ACCESSOR {
                if expression.is_some() {
                    self.error(node, d::Setters_cannot_return_a_value, &[]);
                }
            } else if kind == k::CONSTRUCTOR {
                if expression.is_some()
                    && !self.check_type_assignable_to_and_optionally_elaborate(expr_type, return_type, node, expression, None)
                {
                    self.error(node, d::Return_type_of_constructor_signature_must_be_assignable_to_the_instance_type_of_the_class, &[]);
                }
            } else if self.get_return_type_from_annotation(container).is_some() {
                let flags = self.function_flags(container);
                let unwrapped = self.unwrap_return_type(return_type, flags);
                self.check_return_expression(container, unwrapped, node, expression, expr_type, false);
            }
        } else if kind != k::CONSTRUCTOR
            && self.program.options.no_implicit_returns
            && !self.is_unwrapped_return_type_undefined_void_or_any(container, return_type)
        {
            self.error(node, d::Not_all_code_paths_return_a_value, &[]);
        }
    }

    pub(crate) fn check_return_expression(
        &mut self,
        container: Node,
        unwrapped_return_type: TypeId,
        node: Node,
        expr: Node,
        expr_type: TypeId,
        in_conditional: bool,
    ) {
        let exclude_js_doc = self.is_in_js_file(node);
        let flags = self.function_flags(container);
        if expr.is_some() {
            let kinds = if exclude_js_doc { u::outer::PARENTHESES | u::outer::EXCLUDE_JSDOC_TYPE_ASSERTION } else { u::outer::PARENTHESES };
            let unwrapped = u::skip_outer_expressions(self.tree(expr), expr.id, kinds);
            let unwrapped = self.at(expr, unwrapped);
            if self.kind(unwrapped) == k::CONDITIONAL_EXPRESSION {
                let when_true = self.child(unwrapped, F::WhenTrue);
                let true_type = self.check_expression(when_true, 0);
                self.check_return_expression(container, unwrapped_return_type, node, when_true, true_type, true);
                let when_false = self.child(unwrapped, F::WhenFalse);
                let false_type = self.check_expression(when_false, 0);
                self.check_return_expression(container, unwrapped_return_type, node, when_false, false_type, true);
                return;
            }
        }
        let in_return_statement = self.kind(node) == k::RETURN_STATEMENT;
        let expr_type = if flags & function_flags::ASYNC != 0 {
            self.check_awaited_type(
                expr_type,
                false,
                node,
                d::The_return_type_of_an_async_function_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
            )
        } else {
            expr_type
        };
        let effective = if expr.is_some() { self.get_effective_check_node(expr) } else { Node::NONE };
        let error_node = if in_return_statement && !in_conditional { node } else { effective };
        self.check_type_assignable_to_and_optionally_elaborate(expr_type, unwrapped_return_type, error_node, effective, None);
    }

    pub(crate) fn check_function_or_constructor_symbol(&mut self, symbol: SymbolId) {
        const FLAGS: u32 = mf::EXPORT | mf::AMBIENT | mf::PRIVATE | mf::PROTECTED | mf::ABSTRACT;
        let mut some_flags = 0;
        let mut all_flags = FLAGS;
        let mut some_question = false;
        let mut all_question = true;
        let mut has_overloads = false;
        let mut body_declaration = Node::NONE;
        let mut last_seen_non_ambient = Node::NONE;
        let mut previous = Node::NONE;
        let declarations = self.symbol(symbol).declarations.clone();
        let is_constructor = self.symbol(symbol).flags & sf::CONSTRUCTOR != 0;
        let mut duplicate_function = false;
        let mut multiple_constructors = false;
        let mut has_non_ambient_class = false;
        let mut functions: Vec<Node> = Vec::new();
        for &node in &declarations {
            let kind = self.kind(node);
            let in_ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
            let parent = self.parent(node);
            let in_ambient_or_interface =
                parent.is_some() && matches!(self.kind(parent), k::INTERFACE_DECLARATION | k::TYPE_LITERAL) || in_ambient;
            if in_ambient_or_interface {
                previous = Node::NONE;
            }
            if matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION) && !in_ambient {
                has_non_ambient_class = true;
            }
            if matches!(kind, k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::CONSTRUCTOR) {
                functions.push(node);
                let flags = self.get_effective_declaration_flags(node, FLAGS);
                some_flags |= flags;
                all_flags &= flags;
                let question = self.has_question_token(node);
                some_question |= question;
                all_question &= question;
                let body_present = !self.node_is_missing(self.body(node));
                if body_present && body_declaration.is_some() {
                    if is_constructor {
                        multiple_constructors = true;
                    } else {
                        duplicate_function = true;
                    }
                } else if previous.is_some() && self.parent(previous) == parent && self.end(previous) != self.pos(node) {
                    self.report_implementation_expected(previous, is_constructor);
                }
                if body_present {
                    if body_declaration.is_none() {
                        body_declaration = node;
                    }
                } else {
                    has_overloads = true;
                }
                previous = node;
                if !in_ambient_or_interface {
                    last_seen_non_ambient = node;
                }
            }
            if self.is_in_js_file(node) && self.is_function_like(node) && !self.js_docs(node).is_empty() {
                self.unported("JSDoc overload tags");
            }
        }
        if multiple_constructors {
            for &declaration in &functions {
                self.error(declaration, d::Multiple_constructor_implementations_are_not_allowed, &[]);
            }
        }
        if duplicate_function {
            for &declaration in &functions {
                let name = self.name_of_declaration(declaration);
                let at = if name.is_some() { name } else { declaration };
                self.error(at, d::Duplicate_function_implementation, &[]);
            }
        }
        if has_non_ambient_class && !is_constructor && self.symbol(symbol).flags & sf::FUNCTION != 0 {
            let mut related: Vec<Diagnostic> = Vec::new();
            for &declaration in &declarations {
                if self.kind(declaration) == k::CLASS_DECLARATION {
                    related.push(self.diagnostic_for_node(declaration, d::Consider_adding_a_declare_modifier_to_this_class, &[]));
                }
            }
            for &declaration in &declarations {
                let message = match self.kind(declaration) {
                    k::CLASS_DECLARATION => d::Class_declaration_cannot_implement_overload_list_for_0,
                    k::FUNCTION_DECLARATION => d::Function_with_bodies_can_only_merge_with_classes_that_are_ambient,
                    _ => continue,
                };
                let name = self.name_of_declaration(declaration);
                let at = if name.is_some() { name } else { declaration };
                let symbol_name = self.symbol_name(symbol);
                let index = self.error(at, message, &[&symbol_name]);
                self.diagnostics[index].related.extend(related.iter().cloned());
            }
        }
        if last_seen_non_ambient.is_some()
            && self.body(last_seen_non_ambient).is_none()
            && !self.has_modifier(last_seen_non_ambient, mf::ABSTRACT)
            && !self.has_question_token(last_seen_non_ambient)
        {
            self.report_implementation_expected(last_seen_non_ambient, is_constructor);
        }
        if has_overloads {
            self.check_flag_agreement_between_overloads(&declarations, body_declaration, FLAGS, some_flags, all_flags);
            if some_question != all_question {
                let canonical = self.canonical_overload(&declarations, body_declaration);
                let canonical_question = self.has_question_token(canonical);
                for &o in &declarations {
                    if self.has_question_token(o) != canonical_question {
                        let name = self.name_of_declaration(o);
                        self.error(name, d::Overload_signatures_must_all_be_optional_or_required, &[]);
                    }
                }
            }
            if body_declaration.is_some() {
                let signatures = self.get_signatures_of_symbol(symbol);
                let body_signature = self.get_signature_from_declaration(body_declaration);
                for &signature in signatures.iter() {
                    if !self.is_implementation_compatible_with_overload(body_signature, signature) {
                        let error_node = self.signatures[signature as usize].declaration;
                        let related =
                            self.diagnostic_for_node(body_declaration, d::The_implementation_signature_is_declared_here, &[]);
                        let index = self.error(error_node, d::This_overload_signature_is_not_compatible_with_its_implementation_signature, &[]);
                        self.diagnostics[index].related.push(related);
                        break;
                    }
                }
            }
        }
    }

    fn canonical_overload(&self, overloads: &[Node], implementation: Node) -> Node {
        if implementation.is_some() && self.parent(implementation) == self.parent(overloads[0]) {
            implementation
        } else {
            overloads[0]
        }
    }

    fn check_flag_agreement_between_overloads(&mut self, overloads: &[Node], implementation: Node, flags: u32, some: u32, all: u32) {
        if some ^ all == 0 {
            return;
        }
        let canonical = self.canonical_overload(overloads, implementation);
        let canonical_flags = self.get_effective_declaration_flags(canonical, flags);
        let mut files: Vec<(u32, Vec<Node>)> = Vec::new();
        for &o in overloads {
            match files.iter_mut().find(|(f, _)| *f == o.file) {
                Some((_, list)) => list.push(o),
                None => files.push((o.file, vec![o])),
            }
        }
        for (_, in_file) in files {
            let canonical = self.canonical_overload(&in_file, implementation);
            let canonical_for_file = self.get_effective_declaration_flags(canonical, flags);
            for &o in &in_file {
                let own = self.get_effective_declaration_flags(o, flags);
                let deviation = own ^ canonical_flags;
                let deviation_in_file = own ^ canonical_for_file;
                let name = self.name_of_declaration(o);
                if deviation_in_file & mf::EXPORT != 0 {
                    self.error(name, d::Overload_signatures_must_all_be_exported_or_non_exported, &[]);
                } else if deviation_in_file & mf::AMBIENT != 0 {
                    self.error(name, d::Overload_signatures_must_all_be_ambient_or_non_ambient, &[]);
                } else if deviation & (mf::PRIVATE | mf::PROTECTED) != 0 {
                    let at = if name.is_some() { name } else { o };
                    self.error(at, d::Overload_signatures_must_all_be_public_private_or_protected, &[]);
                } else if deviation & mf::ABSTRACT != 0 {
                    self.error(name, d::Overload_signatures_must_all_be_abstract_or_non_abstract, &[]);
                }
            }
        }
    }

    fn report_implementation_expected(&mut self, node: Node, is_constructor: bool) {
        let name = self.name(node);
        if name.is_some() && self.node_is_missing(name) {
            return;
        }
        let parent = self.parent(node);
        let mut children = Vec::new();
        self.tree(parent).for_each_child(parent.id, &mut |c| {
            children.push(c);
            false
        });
        let subsequent = children.iter().position(|&c| c == node.id).and_then(|i| children.get(i + 1)).map(|&c| self.at(parent, c));
        if let Some(next) = subsequent {
            if self.pos(next) == self.end(node) && self.kind(next) == self.kind(node) {
                let next_name = self.name(next);
                let error_node = if next_name.is_some() { next_name } else { next };
                if name.is_some() && next_name.is_some() && self.same_declaration_name(name, next_name) {
                    let kind = self.kind(node);
                    let report = matches!(kind, k::METHOD_DECLARATION | k::METHOD_SIGNATURE) && self.is_static_member(node) != self.is_static_member(next);
                    if report {
                        let message = if self.is_static_member(node) {
                            d::Function_overload_must_be_static
                        } else {
                            d::Function_overload_must_not_be_static
                        };
                        self.error(error_node, message, &[]);
                    }
                    return;
                }
                if !self.node_is_missing(self.body(next)) {
                    let text = self.declaration_name_to_string(name);
                    self.error(error_node, d::Function_implementation_name_must_be_0, &[&text]);
                    return;
                }
            }
        }
        let error_node = if name.is_some() { name } else { node };
        let message = if is_constructor {
            d::Constructor_implementation_is_missing
        } else if self.has_modifier(node, mf::ABSTRACT) {
            d::All_declarations_of_an_abstract_method_must_be_consecutive
        } else {
            d::Function_implementation_is_missing_or_not_immediately_following_the_declaration
        };
        self.error(error_node, message, &[]);
    }

    fn is_static_member(&self, node: Node) -> bool {
        u::is_static(self.tree(node), node.id)
    }

    fn same_declaration_name(&mut self, name: Node, next: Node) -> bool {
        let (a, b) = (self.kind(name), self.kind(next));
        if a == k::PRIVATE_IDENTIFIER && b == k::PRIVATE_IDENTIFIER {
            return self.text(name) == self.text(next);
        }
        if a == k::COMPUTED_PROPERTY_NAME && b == k::COMPUTED_PROPERTY_NAME {
            let first = self.check_computed_property_name(name);
            let second = self.check_computed_property_name(next);
            return self.is_type_identical_to(first, second);
        }
        u::is_property_name_literal(self.tree(name), name.id)
            && u::is_property_name_literal(self.tree(next), next.id)
            && self.text_u16(name) == self.text_u16(next)
    }

    fn is_implementation_compatible_with_overload(&mut self, implementation: SignatureId, overload: SignatureId) -> bool {
        let source = self.get_erased_signature(implementation);
        let target = self.get_erased_signature(overload);
        let source_return = self.get_return_type_of_signature(source);
        let target_return = self.get_return_type_of_signature(target);
        if target_return == self.intrinsics.void
            || self.is_type_assignable_to(target_return, source_return)
            || self.is_type_assignable_to(source_return, target_return)
        {
            return self.is_signature_assignable_to(source, target);
        }
        false
    }

    // Merged declarations and reserved names.

    pub(crate) fn check_exports_on_merged_declarations(&mut self, node: Node) {
        let mut symbol = self.node_local_symbol(node);
        if symbol == 0 {
            symbol = self.get_symbol_of_declaration(node);
            if self.symbol(symbol).export_symbol == 0 {
                return;
            }
        }
        if self.get_declaration_of_kind(symbol, self.kind(node)) != node {
            return;
        }
        let mut exported = 0;
        let mut non_exported = 0;
        let mut default_exported = 0;
        let declarations = self.symbol(symbol).declarations.clone();
        for &declaration in &declarations {
            let spaces = self.get_declaration_spaces(declaration);
            let flags = self.get_effective_declaration_flags(declaration, mf::EXPORT | mf::DEFAULT);
            if flags & mf::EXPORT != 0 {
                if flags & mf::DEFAULT != 0 {
                    default_exported |= spaces;
                } else {
                    exported |= spaces;
                }
            } else {
                non_exported |= spaces;
            }
        }
        let common_local = exported & non_exported;
        let common_default = default_exported & (exported | non_exported);
        if common_local != 0 || common_default != 0 {
            for &declaration in &declarations {
                let spaces = self.get_declaration_spaces(declaration);
                let name = self.name_of_declaration(declaration);
                let text = self.declaration_name_to_string(name);
                if spaces & common_default != 0 {
                    self.error(name, d::Merged_declaration_0_cannot_include_a_default_export_declaration_Consider_adding_a_separate_export_default_0_declaration_instead, &[&text]);
                } else if spaces & common_local != 0 {
                    self.error(name, d::Individual_declarations_in_merged_declaration_0_must_be_all_exported_or_all_local, &[&text]);
                }
            }
        }
    }

    /// Which of the type (2), namespace (4) and value (1) spaces a declaration occupies.
    fn get_declaration_spaces(&mut self, mut node: Node) -> u32 {
        const VALUE: u32 = 1;
        const TYPE: u32 = 2;
        const NAMESPACE: u32 = 4;
        match self.kind(node) {
            k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG => TYPE,
            k::MODULE_DECLARATION => {
                if self.is_ambient_module(node) || rustaco_ts_binder::module_instance_state(self.tree(node), node.id) != 0 {
                    NAMESPACE | VALUE
                } else {
                    NAMESPACE
                }
            }
            k::CLASS_DECLARATION | k::ENUM_DECLARATION | k::ENUM_MEMBER => TYPE | VALUE,
            k::SOURCE_FILE => TYPE | VALUE | NAMESPACE,
            k::EXPORT_ASSIGNMENT | k::BINARY_EXPRESSION | k::IMPORT_EQUALS_DECLARATION | k::NAMESPACE_IMPORT | k::IMPORT_CLAUSE => {
                if matches!(self.kind(node), k::EXPORT_ASSIGNMENT | k::BINARY_EXPRESSION) {
                    let expression = if self.kind(node) == k::EXPORT_ASSIGNMENT { self.expression(node) } else { self.child(node, F::Right) };
                    if !u::is_entity_name_expression(self.tree(expression), expression.id) {
                        return VALUE;
                    }
                    node = expression;
                }
                let symbol = self.get_symbol_of_declaration(node);
                let target = self.resolve_alias(symbol);
                let mut result = 0;
                for declaration in self.symbol(target).declarations.clone() {
                    result |= self.get_declaration_spaces(declaration);
                }
                result
            }
            k::VARIABLE_DECLARATION | k::BINDING_ELEMENT | k::FUNCTION_DECLARATION | k::IMPORT_SPECIFIER | k::IDENTIFIER => VALUE,
            k::METHOD_SIGNATURE | k::PROPERTY_SIGNATURE => TYPE,
            _ => self.unported("getDeclarationSpaces"),
        }
    }

    pub(crate) fn check_collisions_for_declaration_name(&mut self, node: Node, name: Node) {
        if name.is_none() {
            return;
        }
        self.check_collision_with_require_exports(node, name);
        self.check_collision_with_global_promise(node, name);
        let target = self.program.options.emit_script_target();
        if target <= 8 && (self.needs_collision_check(node, name, "WeakMap") || self.needs_collision_check(node, name, "WeakSet")) {
            self.unported("WeakMap collisions");
        }
        if (2..=8).contains(&target) && self.needs_collision_check(node, name, "Reflect") {
            self.unported("Reflect collisions");
        }
        if self.is_class_like(node) {
            self.check_type_name_is_reserved(name, d::Class_name_cannot_be_0);
            if self.node_flags(node) & node_flags::AMBIENT == 0 {
                self.check_class_name_collision_with_object(name);
            }
        } else if self.kind(node) == k::ENUM_DECLARATION {
            self.check_type_name_is_reserved(name, d::Enum_name_cannot_be_0);
        }
    }

    fn needs_collision_check(&mut self, node: Node, identifier: Node, name: &str) -> bool {
        if self.kind(identifier) != k::IDENTIFIER || self.text_u16(identifier) != utf16(name).as_slice() {
            return false;
        }
        if matches!(
            self.kind(node),
            k::PROPERTY_DECLARATION
                | k::PROPERTY_SIGNATURE
                | k::METHOD_DECLARATION
                | k::METHOD_SIGNATURE
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::PROPERTY_ASSIGNMENT
        ) {
            return false;
        }
        if self.node_flags(node) & node_flags::AMBIENT != 0 {
            return false;
        }
        if matches!(self.kind(node), k::IMPORT_CLAUSE | k::IMPORT_EQUALS_DECLARATION | k::IMPORT_SPECIFIER) && self.is_type_only_import_or_export(node)
        {
            return false;
        }
        let root = u::root_declaration(self.tree(node), node.id);
        let root = self.at(node, root);
        !(self.kind(root) == k::PARAMETER && self.node_is_missing(self.body(self.parent(root))))
    }

    fn is_type_only_import_or_export(&mut self, node: Node) -> bool {
        let type_only = |c: &Checker, n: Node| c.tree(n).node(n.id).bits & rustaco_ts_syntax::ast::bits::TYPE_ONLY != 0;
        match self.kind(node) {
            k::IMPORT_SPECIFIER => type_only(self, node) || type_only(self, self.parent(self.parent(node))),
            _ => type_only(self, node),
        }
    }

    fn check_collision_with_require_exports(&mut self, node: Node, name: Node) {
        if self.program.options.emit_module_kind() >= 5 {
            return;
        }
        if !self.needs_collision_check(node, name, "require") && !self.needs_collision_check(node, name, "exports") {
            return;
        }
        if self.kind(node) == k::MODULE_DECLARATION && rustaco_ts_binder::module_instance_state(self.tree(node), node.id) != 1 {
            return;
        }
        if self.is_top_level_of_module(node) {
            let text = self.declaration_name_to_string(name);
            self.error(name, d::Duplicate_identifier_0_Compiler_reserves_name_1_in_top_level_scope_of_a_module, &[&text, &text]);
        }
    }

    fn check_collision_with_global_promise(&mut self, node: Node, name: Node) {
        if self.program.options.emit_script_target() >= 4 || !self.needs_collision_check(node, name, "Promise") {
            return;
        }
        if self.kind(node) == k::MODULE_DECLARATION && rustaco_ts_binder::module_instance_state(self.tree(node), node.id) != 1 {
            return;
        }
        if self.is_top_level_of_module(node) && self.node_flags(self.source_file_of(node)) & 4096 != 0 {
            let text = self.declaration_name_to_string(name);
            self.error(name, d::Duplicate_identifier_0_Compiler_reserves_name_1_in_top_level_scope_of_a_module_containing_async_functions, &[&text, &text]);
        }
    }

    /// Whether the declaration's container is a module file.
    fn is_top_level_of_module(&mut self, node: Node) -> bool {
        let mut declaration = u::root_declaration(self.tree(node), node.id);
        let tree = self.tree(node);
        loop {
            let parent = tree.node(declaration).parent;
            if matches!(
                tree.node(declaration).kind,
                k::VARIABLE_DECLARATION | k::VARIABLE_DECLARATION_LIST | k::IMPORT_SPECIFIER | k::NAMED_IMPORTS | k::NAMESPACE_IMPORT | k::IMPORT_CLAUSE
            ) {
                declaration = parent;
                continue;
            }
            let container = self.at(node, parent);
            return self.kind(container) == k::SOURCE_FILE && self.is_external_or_common_js_module(container.file);
        }
    }

    fn check_class_name_collision_with_object(&mut self, name: Node) {
        if self.program.options.emit_script_target() >= 1
            && self.text_u16(name) == utf16("Object").as_slice()
            && self.program.options.emit_module_kind() < 5
        {
            let module = utf16(self.module_kind_name());
            self.error(name, d::Class_name_cannot_be_Object_when_targeting_ES5_and_above_with_module_0, &[&module]);
        }
    }

    pub(crate) fn check_var_declared_names_not_shadowed(&mut self, node: Node) {
        if self.combined_node_flags(node) & 7 != 0 || u::is_part_of_parameter_declaration(self.tree(node), node.id) {
            return;
        }
        let symbol = self.get_symbol_of_declaration(node);
        if self.symbol(symbol).flags & sf::FUNCTION_SCOPED_VARIABLE == 0 {
            return;
        }
        let name = self.name(node);
        let text = self.text(name);
        let local = self.resolve_name(node, text, sf::VARIABLE, None, false, false);
        if local == 0 || local == symbol || self.symbol(local).flags & sf::BLOCK_SCOPED_VARIABLE == 0 {
            return;
        }
        if self.declaration_node_flags_from_symbol(local) & 7 == 0 {
            return;
        }
        let value_declaration = self.symbol(local).value_declaration;
        let list = self.find_ancestor(value_declaration, |c, n| c.kind(n) == k::VARIABLE_DECLARATION_LIST);
        let list_parent = self.parent(list);
        let container = if self.kind(list_parent) == k::VARIABLE_STATEMENT { self.parent(list_parent) } else { Node::NONE };
        let share = container.is_some()
            && (self.kind(container) == k::BLOCK && self.is_function_like(self.parent(container))
                || matches!(self.kind(container), k::MODULE_BLOCK | k::MODULE_DECLARATION | k::SOURCE_FILE));
        if !share {
            let name = self.symbol_to_string(local);
            self.error(node, d::Cannot_initialize_outer_scoped_variable_0_in_the_same_scope_as_block_scoped_declaration_1, &[&name, &name]);
        }
    }

    // Members of classes, interfaces and type literals.

    pub(crate) fn check_computed_property_name(&mut self, node: Node) -> TypeId {
        let expression = self.expression(node);
        if let Some(t) = self.node_links(expression).resolved_type {
            return t;
        }
        let parent = self.parent(node);
        let grandparent = self.parent(parent);
        if (self.kind(grandparent) == k::TYPE_LITERAL || self.is_class_like(grandparent) || self.kind(grandparent) == k::INTERFACE_DECLARATION)
            && self.kind(expression) == k::BINARY_EXPRESSION
            && self.operator(expression) == k::IN_KEYWORD
            && !matches!(self.kind(parent), k::GET_ACCESSOR | k::SET_ACCESSOR)
        {
            let error = self.intrinsics.error;
            self.node_links_mut(expression).resolved_type = Some(error);
            return error;
        }
        let t = self.check_expression(expression, 0);
        self.node_links_mut(expression).resolved_type = Some(t);
        if self.kind(parent) == k::PROPERTY_DECLARATION && !self.has_modifier(parent, mf::STATIC) && self.kind(grandparent) == k::CLASS_EXPRESSION {
            self.unported("computed names in class expressions in loops");
        }
        let symbol_like = tf::ES_SYMBOL | tf::UNIQUE_ES_SYMBOL;
        let string_number_symbol = self.intrinsics.string_number_symbol;
        if self.flags(t) & tf::NULLABLE != 0
            || !self.is_type_assignable_to_kind(t, tf::STRING_LIKE | tf::NUMBER_LIKE | symbol_like) && !self.is_type_assignable_to(t, string_number_symbol)
        {
            self.error(node, d::A_computed_property_name_must_be_of_type_string_number_symbol_or_any, &[]);
        }
        t
    }

    pub(crate) fn check_property_declaration(&mut self, node: Node) {
        if !self.check_grammar_modifiers(node) && !self.check_grammar_property(node) {
            let name = self.name(node);
            self.check_grammar_computed_property_name(name);
        }
        self.check_variable_like_declaration(node);
        self.set_node_links_for_private_identifier_scope(node);
        if self.has_modifier(node, mf::ABSTRACT) && self.kind(node) == k::PROPERTY_DECLARATION && self.initializer(node).is_some() {
            let name = self.name(node);
            let text = self.declaration_name_to_string(name);
            self.error(node, d::Property_0_cannot_have_an_initializer_because_it_is_marked_abstract, &[&text]);
        }
    }

    pub(crate) fn check_property_signature(&mut self, node: Node) {
        let name = self.name(node);
        if self.kind(name) == k::PRIVATE_IDENTIFIER {
            self.error(node, d::Private_identifiers_are_not_allowed_outside_class_bodies, &[]);
        }
        self.check_property_declaration(node);
    }

    fn set_node_links_for_private_identifier_scope(&mut self, node: Node) {
        let name = self.name(node);
        if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
            let target = self.program.options.emit_script_target();
            if target < 9 || !self.program.options.use_define_for_class_fields() {
                self.unported("private identifier emit helpers");
            }
        }
    }

    pub(crate) fn check_method_declaration(&mut self, node: Node) {
        let name = self.name(node);
        if !self.check_grammar_method(node) {
            self.check_grammar_computed_property_name(name);
        }
        if self.kind(node) == k::METHOD_DECLARATION
            && self.child(node, F::AsteriskToken).is_some()
            && self.kind(name) == k::IDENTIFIER
            && self.text_u16(name) == utf16("constructor").as_slice()
        {
            self.error(name, d::Class_constructor_may_not_be_a_generator, &[]);
        }
        self.check_function_or_method_declaration(node);
        if self.has_modifier(node, mf::ABSTRACT) && self.kind(node) == k::METHOD_DECLARATION && self.body(node).is_some() {
            let text = self.declaration_name_to_string(name);
            self.error(node, d::Method_0_cannot_have_an_implementation_because_it_is_marked_abstract, &[&text]);
        }
        if self.kind(name) == k::PRIVATE_IDENTIFIER && u::containing_class(self.tree(node), node.id) == 0 {
            self.error(node, d::Private_identifiers_are_not_allowed_outside_class_bodies, &[]);
        }
        self.set_node_links_for_private_identifier_scope(node);
    }

    pub(crate) fn check_class_static_block_declaration(&mut self, node: Node) {
        self.check_grammar_modifiers(node);
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let child = self.at(node, child);
            self.check_source_element(child);
        }
    }

    pub(crate) fn check_constructor_declaration(&mut self, node: Node) {
        self.check_signature_declaration(node);
        if !self.check_grammar_constructor_type_parameters(node) {
            self.check_grammar_constructor_type_annotation(node);
        }
        let body = self.body(node);
        self.check_source_element(body);
        let symbol = self.get_symbol_of_declaration(node);
        if self.get_declaration_of_kind(symbol, k::CONSTRUCTOR) == node {
            self.check_function_or_constructor_symbol(symbol);
        }
        if self.node_is_missing(body) {
            return;
        }
        self.check_super_call_in_constructor(node);
    }

    fn check_grammar_constructor_type_parameters(&mut self, node: Node) -> bool {
        if let Some((pos, end, _)) = self.list_info(node, F::TypeParameters) {
            let pos = if pos == end { pos } else { skip_trivia(self.source(node), pos) };
            return self.grammar_error_at(node, pos, end - pos, d::Type_parameters_cannot_appear_on_a_constructor_declaration);
        }
        false
    }

    fn check_grammar_constructor_type_annotation(&mut self, node: Node) -> bool {
        let t = self.get_effective_return_type_node(node);
        let t = if self.type_node(node).is_some() { self.type_node(node) } else { t };
        if t.is_some() {
            return self.grammar_error_on_node(t, d::Type_annotation_cannot_appear_on_a_constructor_declaration, &[]);
        }
        false
    }

    pub(crate) fn check_accessor_declaration(&mut self, node: Node) {
        let name = self.name(node);
        if self.kind(name) == k::IDENTIFIER && self.text_u16(name) == utf16("constructor").as_slice() && self.is_class_like(self.parent(node)) {
            self.error(name, d::Class_constructor_may_not_be_an_accessor, &[]);
        }
        if !self.check_grammar_function_like_declaration(node) && !self.check_grammar_accessor(node) {
            self.check_grammar_computed_property_name(name);
        }
        self.check_decorators(node);
        self.check_signature_declaration(node);
        let body = self.body(node);
        if self.kind(node) == k::GET_ACCESSOR
            && self.node_flags(node) & node_flags::AMBIENT == 0
            && !self.node_is_missing(body)
            && self.node_flags(node) & 512 != 0
            && self.node_flags(node) & HAS_EXPLICIT_RETURN == 0
        {
            self.error(name, d::A_get_accessor_must_return_a_value, &[]);
        }
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name);
        }
        if self.has_bindable_name(node) {
            let symbol = self.get_symbol_of_declaration(node);
            let getter = self.get_declaration_of_kind(symbol, k::GET_ACCESSOR);
            let setter = self.get_declaration_of_kind(symbol, k::SET_ACCESSOR);
            if getter.is_some() && setter.is_some() && self.node_links(getter).flags & 1 == 0 {
                self.node_links_mut(getter).flags |= 1;
                let getter_flags = self.modifier_flags(getter);
                let setter_flags = self.modifier_flags(setter);
                let getter_name = self.name(getter);
                let setter_name = self.name(setter);
                if getter_flags & mf::ABSTRACT != setter_flags & mf::ABSTRACT {
                    self.error(getter_name, d::Accessors_must_both_be_abstract_or_non_abstract, &[]);
                    self.error(setter_name, d::Accessors_must_both_be_abstract_or_non_abstract, &[]);
                }
                if getter_flags & mf::PROTECTED != 0 && setter_flags & (mf::PROTECTED | mf::PRIVATE) == 0
                    || getter_flags & mf::PRIVATE != 0 && setter_flags & mf::PRIVATE == 0
                {
                    self.error(getter_name, d::A_get_accessor_must_be_at_least_as_accessible_as_the_setter, &[]);
                    self.error(setter_name, d::A_get_accessor_must_be_at_least_as_accessible_as_the_setter, &[]);
                }
            }
        }
        let symbol = self.get_symbol_of_declaration(node);
        let return_type = self.get_type_of_accessors(symbol);
        if self.kind(node) == k::GET_ACCESSOR {
            self.check_all_code_paths_in_non_void_function_return_or_throw(node, Some(return_type));
        }
        self.check_source_element(body);
        self.set_node_links_for_private_identifier_scope(node);
    }

    // Grammar of functions, signatures and members.

    pub(crate) fn check_grammar_type_parameter_list(&mut self, node: Node) -> bool {
        if let Some((pos, end, _)) = self.list_info(node, F::TypeParameters) {
            if self.elements(node, F::TypeParameters).is_empty() {
                let start = pos - 1;
                let end = skip_trivia(self.source(node), end) + 1;
                return self.grammar_error_at(node, start, end - start, d::Type_parameter_list_cannot_be_empty);
            }
        }
        false
    }

    fn check_grammar_parameter_list(&mut self, node: Node) -> bool {
        let mut seen_optional = false;
        let parameters = self.parameters_of(node);
        let count = parameters.len();
        for (i, &parameter) in parameters.iter().enumerate() {
            let dot_dot_dot = self.child(parameter, F::DotDotDotToken);
            let question = self.child(parameter, F::QuestionToken);
            let initializer = self.initializer(parameter);
            let name = self.name(parameter);
            if dot_dot_dot.is_some() {
                if i != count - 1 {
                    return self.grammar_error_on_node(dot_dot_dot, d::A_rest_parameter_must_be_last_in_a_parameter_list, &[]);
                }
                if self.node_flags(parameter) & node_flags::AMBIENT == 0 {
                    self.check_grammar_for_disallowed_trailing_comma(node, F::Parameters, d::A_rest_parameter_or_binding_pattern_may_not_have_a_trailing_comma);
                }
                if question.is_some() {
                    return self.grammar_error_on_node(question, d::A_rest_parameter_cannot_be_optional, &[]);
                }
                if initializer.is_some() {
                    return self.grammar_error_on_node(name, d::A_rest_parameter_cannot_have_an_initializer, &[]);
                }
            } else if self.has_effective_question_token(parameter) {
                seen_optional = true;
                if question.is_some() && initializer.is_some() {
                    return self.grammar_error_on_node(name, d::Parameter_cannot_have_question_mark_and_initializer, &[]);
                }
            } else if seen_optional && initializer.is_none() {
                return self.grammar_error_on_node(name, d::A_required_parameter_cannot_follow_an_optional_parameter, &[]);
            }
        }
        false
    }

    fn has_effective_question_token(&mut self, node: Node) -> bool {
        if self.has_question_token(node) {
            return true;
        }
        if self.is_in_js_file(node) {
            self.unported("JSDoc optional parameters");
        }
        false
    }

    fn check_grammar_for_use_strict_simple_parameter_list(&mut self, node: Node) -> bool {
        if self.program.options.emit_script_target() < 3 {
            return false;
        }
        let body = self.body(node);
        if body.is_none() || self.kind(body) != k::BLOCK {
            return false;
        }
        let mut directive = Node::NONE;
        for statement in self.elements(body, F::Statements) {
            if self.kind(statement) != k::EXPRESSION_STATEMENT {
                break;
            }
            let expression = self.expression(statement);
            if self.kind(expression) != k::STRING_LITERAL {
                break;
            }
            let (start, end) = (skip_trivia(self.source(expression), self.pos(expression) as usize), self.end(expression) as usize);
            let raw = String::from_utf16_lossy(&self.source(expression)[start..end]);
            if raw == "\"use strict\"" || raw == "'use strict'" {
                directive = statement;
                break;
            }
        }
        if directive.is_none() {
            return false;
        }
        let parameters: Vec<Node> = self
            .parameters_of(node)
            .into_iter()
            .filter(|&p| {
                let name = self.name(p);
                self.initializer(p).is_some()
                    || u::is_binding_pattern(self.tree(p), name.id)
                    || self.child(p, F::DotDotDotToken).is_some()
            })
            .collect();
        if parameters.is_empty() {
            return false;
        }
        for &parameter in &parameters {
            let related = self.diagnostic_for_node(directive, d::use_strict_directive_used_here, &[]);
            let index = self.error(parameter, d::This_parameter_is_not_allowed_with_use_strict_directive, &[]);
            self.diagnostics[index].related.push(related);
        }
        let mut related = Vec::new();
        for (i, &parameter) in parameters.iter().enumerate() {
            let message = if i == 0 { d::Non_simple_parameter_declared_here } else { d::and_here };
            related.push(self.diagnostic_for_node(parameter, message, &[]));
        }
        let index = self.error(directive, d::use_strict_directive_cannot_be_used_with_non_simple_parameter_list, &[]);
        self.diagnostics[index].related.extend(related);
        true
    }

    pub(crate) fn check_grammar_function_like_declaration(&mut self, node: Node) -> bool {
        self.check_grammar_modifiers(node)
            || self.check_grammar_type_parameter_list(node)
            || self.check_grammar_parameter_list(node)
            || self.check_grammar_arrow_function(node)
            || self.is_function_like_declaration(node) && self.check_grammar_for_use_strict_simple_parameter_list(node)
    }

    pub(crate) fn is_function_like_declaration(&self, node: Node) -> bool {
        u::is_function_like_declaration_kind(self.kind(node))
    }

    fn check_grammar_arrow_function(&mut self, node: Node) -> bool {
        if self.kind(node) != k::ARROW_FUNCTION {
            return false;
        }
        if let Some((_, _, trailing)) = self.list_info(node, F::TypeParameters) {
            let type_parameters = self.elements(node, F::TypeParameters);
            if !(type_parameters.len() > 1 || trailing || type_parameters.first().is_some_and(|&p| self.child(p, F::Constraint).is_some())) {
                let file = &self.program.files[node.file as usize].file_name;
                if file.ends_with(".mts") || file.ends_with(".cts") {
                    self.grammar_error_on_node(type_parameters[0], d::This_syntax_is_reserved_in_files_with_the_mts_or_cts_extension_Add_a_trailing_comma_or_explicit_constraint, &[]);
                }
            }
        }
        let arrow = self.child(node, F::EqualsGreaterThanToken);
        let source = self.source(node);
        let from = self.pos(arrow) as usize;
        let to = self.end(arrow) as usize;
        if source[from..to].iter().any(|&c| c == 10 || c == 13 || c == 0x2028 || c == 0x2029) {
            return self.grammar_error_on_node(arrow, d::Line_terminator_not_permitted_before_arrow, &[]);
        }
        false
    }

    fn check_grammar_index_signature_parameters(&mut self, node: Node) -> bool {
        let parameters = self.parameters_of(node);
        if parameters.len() != 1 {
            let at = match parameters.first() {
                Some(&p) => self.name(p),
                None => node,
            };
            return self.grammar_error_on_node(at, d::An_index_signature_must_have_exactly_one_parameter, &[]);
        }
        let parameter = parameters[0];
        self.check_grammar_for_disallowed_trailing_comma(node, F::Parameters, d::An_index_signature_cannot_have_a_trailing_comma);
        let dot_dot_dot = self.child(parameter, F::DotDotDotToken);
        if dot_dot_dot.is_some() {
            return self.grammar_error_on_node(dot_dot_dot, d::An_index_signature_cannot_have_a_rest_parameter, &[]);
        }
        let name = self.name(parameter);
        if self.modifier_flags(parameter) != 0 {
            return self.grammar_error_on_node(name, d::An_index_signature_parameter_cannot_have_an_accessibility_modifier, &[]);
        }
        let question = self.child(parameter, F::QuestionToken);
        if question.is_some() {
            return self.grammar_error_on_node(question, d::An_index_signature_parameter_cannot_have_a_question_mark, &[]);
        }
        if self.initializer(parameter).is_some() {
            return self.grammar_error_on_node(name, d::An_index_signature_parameter_cannot_have_an_initializer, &[]);
        }
        let type_node = self.type_node(parameter);
        if type_node.is_none() {
            return self.grammar_error_on_node(name, d::An_index_signature_parameter_must_have_a_type_annotation, &[]);
        }
        let t = self.get_type_from_type_node(type_node);
        if self.some_type(t, |c, t| c.flags(t) & tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE != 0) || self.is_generic_type(t) {
            return self.grammar_error_on_node(name, d::An_index_signature_parameter_type_cannot_be_a_literal_type_or_generic_type_Consider_using_a_mapped_object_type_instead, &[]);
        }
        if !self.every_type(t, |c, t| c.is_valid_index_key_type(t)) {
            return self.grammar_error_on_node(name, d::An_index_signature_parameter_type_must_be_string_number_symbol_or_a_template_literal_type, &[]);
        }
        if self.type_node(node).is_none() {
            return self.grammar_error_on_node(node, d::An_index_signature_must_have_a_type_annotation, &[]);
        }
        false
    }

    fn check_grammar_index_signature(&mut self, node: Node) -> bool {
        self.check_grammar_modifiers(node) || self.check_grammar_index_signature_parameters(node)
    }

    pub(crate) fn check_grammar_computed_property_name(&mut self, node: Node) -> bool {
        if node.is_none() || self.kind(node) != k::COMPUTED_PROPERTY_NAME {
            return false;
        }
        let expression = self.expression(node);
        if self.kind(expression) == k::BINARY_EXPRESSION && self.operator(expression) == k::COMMA_TOKEN {
            return self.grammar_error_on_node(expression, d::A_comma_expression_is_not_allowed_in_a_computed_property_name, &[]);
        }
        false
    }

    pub(crate) fn check_grammar_for_invalid_question_mark(&mut self, token: Node, message: Message) -> bool {
        token.is_some() && self.grammar_error_on_node(token, message, &[])
    }

    fn check_grammar_for_invalid_dynamic_name(&mut self, node: Node, message: Message) -> bool {
        if !u::is_dynamic_name(self.tree(node), node.id) {
            return false;
        }
        let expression = if self.kind(node) == k::ELEMENT_ACCESS_EXPRESSION {
            let argument = self.child(node, F::ArgumentExpression);
            self.skip_parentheses(argument)
        } else {
            self.expression(node)
        };
        if !u::is_entity_name_expression(self.tree(expression), expression.id) {
            self.unported("late-bindable dynamic names");
        }
        let _ = message;
        false
    }

    pub(crate) fn check_grammar_method(&mut self, node: Node) -> bool {
        if self.check_grammar_function_like_declaration(node) {
            return true;
        }
        let parent = self.parent(node);
        let name = self.name(node);
        let body = self.body(node);
        if self.kind(node) == k::METHOD_DECLARATION {
            if self.kind(parent) == k::OBJECT_LITERAL_EXPRESSION {
                let modifiers = self.elements(node, F::Modifiers);
                if !modifiers.is_empty() && !(modifiers.len() == 1 && self.kind(modifiers[0]) == k::ASYNC_KEYWORD) {
                    return self.grammar_error_on_first_token(node, d::Modifiers_cannot_appear_here);
                }
                let question = self.child(node, F::QuestionToken);
                if self.check_grammar_for_invalid_question_mark(question, d::An_object_member_cannot_be_declared_optional) {
                    return true;
                }
                let exclamation = self.child(node, F::ExclamationToken);
                if self.check_grammar_for_invalid_question_mark(exclamation, d::A_definite_assignment_assertion_is_not_permitted_in_this_context) {
                    return true;
                }
                if body.is_none() {
                    let end = self.end(node) as usize;
                    return self.grammar_error_at_with(node, end - 1, 1, d::_0_expected, &[&utf16("{")]);
                }
            }
            if self.check_grammar_for_generator(node) {
                return true;
            }
        }
        if self.is_class_like(parent) {
            if self.program.options.emit_script_target() < 2 && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return self.grammar_error_on_node(name, d::Private_identifiers_are_only_available_when_targeting_ECMAScript_2015_and_higher, &[]);
            }
            if self.node_flags(node) & node_flags::AMBIENT != 0 {
                return self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_an_ambient_context_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type);
            } else if self.kind(node) == k::METHOD_DECLARATION && body.is_none() {
                return self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_a_method_overload_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type);
            }
        } else if self.kind(parent) == k::INTERFACE_DECLARATION {
            return self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_an_interface_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type);
        } else if self.kind(parent) == k::TYPE_LITERAL {
            return self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_a_type_literal_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type);
        }
        false
    }

    fn check_grammar_property(&mut self, node: Node) -> bool {
        let name = self.name(node);
        let parent = self.parent(node);
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.expression(name);
            if self.kind(expression) == k::BINARY_EXPRESSION && self.operator(expression) == k::IN_KEYWORD {
                let first = self.members_of(parent)[0];
                return self.grammar_error_on_node(first, d::A_mapped_type_may_not_declare_properties_or_methods, &[]);
            }
        }
        let target = self.program.options.emit_script_target();
        let is_accessor = self.kind(node) == k::PROPERTY_DECLARATION && self.has_modifier(node, mf::ACCESSOR);
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        if self.is_class_like(parent) {
            if self.kind(name) == k::STRING_LITERAL && self.text_u16(name) == utf16("constructor").as_slice() {
                return self.grammar_error_on_node(name, d::Classes_may_not_have_a_field_named_constructor, &[]);
            }
            if self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_a_class_property_declaration_must_have_a_simple_literal_type_or_a_unique_symbol_type) {
                return true;
            }
            if target < 2 && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return self.grammar_error_on_node(name, d::Private_identifiers_are_only_available_when_targeting_ECMAScript_2015_and_higher, &[]);
            }
            if target < 2 && is_accessor && !ambient {
                return self.grammar_error_on_node(name, d::Properties_with_the_accessor_modifier_are_only_available_when_targeting_ECMAScript_2015_and_higher, &[]);
            }
            if is_accessor {
                let question = self.child(node, F::QuestionToken);
                if self.check_grammar_for_invalid_question_mark(question, d::An_accessor_property_cannot_be_declared_optional) {
                    return true;
                }
            }
        } else if self.kind(parent) == k::INTERFACE_DECLARATION {
            if self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_an_interface_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type) {
                return true;
            }
            let initializer = self.initializer(node);
            if initializer.is_some() {
                return self.grammar_error_on_node(initializer, d::An_interface_property_cannot_have_an_initializer, &[]);
            }
        } else if self.kind(parent) == k::TYPE_LITERAL {
            if self.check_grammar_for_invalid_dynamic_name(name, d::A_computed_property_name_in_a_type_literal_must_refer_to_an_expression_whose_type_is_a_literal_type_or_a_unique_symbol_type) {
                return true;
            }
            let initializer = self.initializer(node);
            if initializer.is_some() {
                return self.grammar_error_on_node(initializer, d::A_type_literal_property_cannot_have_an_initializer, &[]);
            }
        }
        if ambient {
            self.check_ambient_initializer(node);
        }
        let exclamation = if self.kind(node) == k::PROPERTY_DECLARATION { self.child(node, F::ExclamationToken) } else { Node::NONE };
        if exclamation.is_some() {
            let type_node = self.type_node(node);
            let initializer = self.initializer(node);
            if !self.is_class_like(parent)
                || type_node.is_none()
                || initializer.is_some()
                || ambient
                || self.is_static_member(node)
                || self.has_modifier(node, mf::ABSTRACT)
            {
                let message = if initializer.is_some() {
                    d::Declarations_with_initializers_cannot_also_have_definite_assignment_assertions
                } else if type_node.is_none() {
                    d::Declarations_with_definite_assignment_assertions_must_also_have_type_annotations
                } else {
                    d::A_definite_assignment_assertion_is_not_permitted_in_this_context
                };
                return self.grammar_error_on_node(exclamation, message, &[]);
            }
        }
        false
    }

    // Type syntax.

    pub(crate) fn check_type_reference_node(&mut self, node: Node) {
        self.check_grammar_type_arguments(node);
        if self.kind(node) == k::TYPE_REFERENCE && !self.is_in_js_file(node) && self.has_list(node, F::TypeArguments) {
            let name = self.child(node, F::TypeName);
            let end = self.end(name) as usize;
            let pos = self.list_info(node, F::TypeArguments).map_or(end, |(p, _, _)| p);
            if end != pos {
                let source = self.source(node);
                let at = skip_trivia(source, end);
                if source.get(at) == Some(&('.' as u16)) && self.node_flags(node) & node_flags::JSDOC == 0 {
                    self.grammar_error_at(node, at, 1, d::JSDoc_types_can_only_be_used_inside_documentation_comments);
                }
            }
        }
        for argument in self.elements(node, F::TypeArguments) {
            self.check_source_element(argument);
        }
        self.check_type_reference_or_import(node);
        if self.kind(node) == k::TYPE_REFERENCE {
            self.check_deprecated_type_reference(node);
        }
    }

    fn check_deprecated_type_reference(&mut self, node: Node) {
        let Some(symbol) = self.node_links(node).resolved_symbol.filter(|&s| s != 0) else {
            return;
        };
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.iter().any(|&d| self.is_type_declaration(d) && self.is_deprecated_declaration(d)) {
            let at = self.deprecated_suggestion_node(node);
            let name = self.atoms.get(self.symbol(symbol).name).to_vec();
            self.add_deprecated_suggestion(at, &declarations, &name);
        }
    }

    pub(crate) fn check_type_reference_or_import(&mut self, node: Node) {
        let t = self.get_type_from_type_node(node);
        if self.is_error_type(t) || !self.has_list(node, F::TypeArguments) {
            return;
        }
        if let Some(type_parameters) = self.get_type_parameters_for_type_reference(node, t) {
            self.check_type_argument_constraints(node, &type_parameters);
        }
    }

    /// `getTypeParametersForTypeReferenceOrImport`.
    pub(crate) fn type_parameters_of_reference_node(&mut self, node: Node) -> Option<List<TypeId>> {
        let t = self.get_type_from_type_node(node);
        if self.is_error_type(t) {
            return None;
        }
        self.get_type_parameters_for_type_reference(node, t)
    }

    /// `getEffectiveTypeArgumentAtIndex`.
    pub(crate) fn effective_type_argument_at(&mut self, node: Node, parameters: &[TypeId], index: usize) -> TypeId {
        let arguments = self.elements(node, F::TypeArguments);
        if index < arguments.len() {
            return self.get_type_from_type_node(arguments[index]);
        }
        let written: Vec<TypeId> = arguments.into_iter().map(|n| self.get_type_from_type_node(n)).collect();
        let min = self.get_min_type_argument_count(parameters);
        let js = self.is_in_js_file(node);
        self.fill_missing_type_arguments(Some(written), parameters, min, js)[index]
    }

    fn get_type_parameters_for_type_reference(&mut self, node: Node, t: TypeId) -> Option<List<TypeId>> {
        let symbol = self.node_links(node).resolved_symbol?;
        if self.symbol(symbol).flags & sf::TYPE_ALIAS != 0 {
            if let Some(parameters) = self.links(symbol).type_parameters.clone() {
                return Some(parameters);
            }
        }
        if self.object_flags(t) & 4 != 0 {
            let target = self.object(t).target;
            return self.object(target).local_type_parameters.clone();
        }
        None
    }

    pub(crate) fn check_type_argument_constraints(&mut self, node: Node, type_parameters: &[TypeId]) -> bool {
        let mut arguments: Option<(Vec<TypeId>, MapperId)> = None;
        let nodes = self.elements(node, F::TypeArguments);
        let mut result = true;
        for (i, &parameter) in type_parameters.iter().enumerate() {
            let Some(constraint) = self.get_constraint_of_type_parameter(parameter) else { continue };
            if arguments.is_none() {
                let given: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
                let min = self.get_min_type_argument_count(type_parameters);
                let filled = self.fill_missing_type_arguments(Some(given), type_parameters, min, self.is_in_js_file(node));
                let sources: List<TypeId> = type_parameters.to_vec().into();
                let mapper = self.create_type_mapper(sources, Some(filled.clone().into()));
                arguments = Some((filled, mapper));
            }
            let (filled, mapper) = arguments.as_ref().map(|(f, m)| (f[i], *m)).unwrap_or((0, 0));
            if result {
                let target = self.instantiate_type(constraint, mapper);
                let error_node = nodes.get(i).copied().unwrap_or(Node::NONE);
                result = self.check_type_assignable_to(filled, target, error_node, Some(d::Type_0_does_not_satisfy_the_constraint_1));
            }
        }
        result
    }

    pub(crate) fn check_type_query(&mut self, node: Node) {
        self.get_type_from_type_node(node);
    }

    pub(crate) fn check_type_literal(&mut self, node: Node) {
        for member in self.members_of(node) {
            self.check_source_element(member);
        }
        let t = self.get_type_from_type_node(node);
        let symbol = self.ty(t).symbol;
        self.check_index_constraints(t, symbol, false);
        self.check_type_for_duplicate_index_signatures(node);
        self.check_object_type_for_duplicate_declarations(node);
    }

    pub(crate) fn check_array_type(&mut self, node: Node) {
        let element = self.child(node, F::ElementType);
        self.check_source_element(element);
    }

    pub(crate) fn check_tuple_type(&mut self, node: Node) {
        let mut seen_optional = false;
        let mut seen_rest = false;
        for e in self.elements(node, F::Elements) {
            let mut flags = self.get_tuple_element_flags(e);
            if flags & 8 != 0 {
                let type_node = self.type_node(e);
                let t = self.get_type_from_type_node(type_node);
                if !self.is_array_like_type(t) {
                    self.error(e, d::A_rest_element_type_must_be_an_array_type, &[]);
                    break;
                }
                if self.is_array_type(t) || self.is_tuple_type(t) && self.tuple_combined_flags(t) & 4 != 0 {
                    flags |= 4;
                }
            }
            if flags & 4 != 0 {
                if seen_rest {
                    self.grammar_error_on_node(e, d::A_rest_element_cannot_follow_another_rest_element, &[]);
                    break;
                }
                seen_rest = true;
            } else if flags & 2 != 0 {
                if seen_rest {
                    self.grammar_error_on_node(e, d::An_optional_element_cannot_follow_a_rest_element, &[]);
                    break;
                }
                seen_optional = true;
            } else if flags & 1 != 0 && seen_optional {
                self.grammar_error_on_node(e, d::A_required_element_cannot_follow_an_optional_element, &[]);
                break;
            }
        }
        for e in self.elements(node, F::Elements) {
            self.check_source_element(e);
        }
        self.get_type_from_type_node(node);
    }

    pub(crate) fn check_union_or_intersection_type(&mut self, node: Node) {
        for t in self.elements(node, F::Types) {
            self.check_source_element(t);
        }
        self.get_type_from_type_node(node);
    }

    pub(crate) fn check_type_operator(&mut self, node: Node) {
        self.check_grammar_type_operator_node(node);
        let t = self.type_node(node);
        self.check_source_element(t);
    }

    fn check_grammar_type_operator_node(&mut self, node: Node) -> bool {
        let operator = self.operator(node);
        let type_node = self.type_node(node);
        if operator == k::UNIQUE_KEYWORD {
            if self.kind(type_node) != k::SYMBOL_KEYWORD {
                return self.grammar_error_on_node(type_node, d::_0_expected, &[&utf16("symbol")]);
            }
            let parent = self.walk_up_parenthesized_types(self.parent(node));
            if self.is_in_js_file(parent) {
                self.unported("unique symbol in JSDoc");
            }
            match self.kind(parent) {
                k::VARIABLE_DECLARATION => {
                    let name = self.name(parent);
                    if self.kind(name) != k::IDENTIFIER {
                        return self.grammar_error_on_node(node, d::unique_symbol_types_may_not_be_used_on_a_variable_declaration_with_a_binding_name, &[]);
                    }
                    let list = self.parent(parent);
                    if !(self.kind(list) == k::VARIABLE_DECLARATION_LIST && self.kind(self.parent(list)) == k::VARIABLE_STATEMENT) {
                        return self.grammar_error_on_node(node, d::unique_symbol_types_are_only_allowed_on_variables_in_a_variable_statement, &[]);
                    }
                    if self.node_flags(list) & node_flags::CONST == 0 {
                        return self.grammar_error_on_node(name, d::A_variable_whose_type_is_a_unique_symbol_type_must_be_const, &[]);
                    }
                }
                k::PROPERTY_DECLARATION => {
                    if !self.is_static_member(parent) || !self.has_modifier(parent, mf::READONLY) {
                        let name = self.name(parent);
                        return self.grammar_error_on_node(name, d::A_property_of_a_class_whose_type_is_a_unique_symbol_type_must_be_both_static_and_readonly, &[]);
                    }
                }
                k::PROPERTY_SIGNATURE => {
                    if !self.has_modifier(parent, mf::READONLY) {
                        let name = self.name(parent);
                        return self.grammar_error_on_node(name, d::A_property_of_an_interface_or_type_literal_whose_type_is_a_unique_symbol_type_must_be_readonly, &[]);
                    }
                }
                _ => return self.grammar_error_on_node(node, d::unique_symbol_types_are_not_allowed_here, &[]),
            }
        } else if operator == k::READONLY_KEYWORD && !matches!(self.kind(type_node), k::ARRAY_TYPE | k::TUPLE_TYPE) {
            if !self.has_parse_diagnostics(node.file) {
                let (start, end) = u::span_of_token_at(self.tree(node), self.source(node), self.pos(node) as usize);
                let chain = MessageChain::new(d::readonly_type_modifier_is_only_permitted_on_array_and_tuple_literal_types, &[&utf16("symbol")]);
                self.add_diagnostic(Diagnostic::new(Some(node.file as usize), start as u32, (end - start) as u32, chain));
                return true;
            }
        }
        false
    }

    pub(crate) fn check_named_tuple_member(&mut self, node: Node) {
        if self.child(node, F::DotDotDotToken).is_some() && self.child(node, F::QuestionToken).is_some() {
            self.grammar_error_on_node(node, d::A_tuple_member_cannot_be_both_optional_and_rest, &[]);
        }
        let type_node = self.type_node(node);
        if self.kind(type_node) == k::OPTIONAL_TYPE {
            self.grammar_error_on_node(type_node, d::A_labeled_tuple_element_is_declared_as_optional_with_a_question_mark_after_the_name_and_before_the_colon_rather_than_after_the_type, &[]);
        }
        if self.kind(type_node) == k::REST_TYPE {
            self.grammar_error_on_node(type_node, d::A_labeled_tuple_element_is_declared_as_rest_with_a_before_the_name_rather_than_before_the_type, &[]);
        }
        self.check_source_element(type_node);
        self.get_type_from_type_node(node);
    }

    fn get_type_predicate_parent(&self, node: Node) -> Node {
        let parent = self.parent(node);
        if matches!(
            self.kind(parent),
            k::ARROW_FUNCTION | k::CALL_SIGNATURE | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::FUNCTION_TYPE | k::METHOD_DECLARATION | k::METHOD_SIGNATURE
        ) && self.type_node(parent) == node
        {
            return parent;
        }
        Node::NONE
    }

    pub(crate) fn check_type_predicate(&mut self, node: Node) {
        let parent = self.get_type_predicate_parent(node);
        if parent.is_none() {
            self.error(node, d::A_type_predicate_is_only_allowed_in_return_type_position_for_functions_and_methods, &[]);
            return;
        }
        let signature = self.get_signature_from_declaration(parent);
        let Some(predicate) = self.get_type_predicate_of_signature(signature) else { return };
        let type_node = self.type_node(node);
        self.check_source_element(type_node);
        let parameter_name = self.child(node, F::ParameterName);
        if predicate.kind != 0 && predicate.kind != 2 {
            if predicate.parameter_index >= 0 {
                let parameters = self.signatures[signature as usize].parameters.clone();
                if self.has_rest_parameter_flag(signature) && predicate.parameter_index as usize == parameters.len() - 1 {
                    self.error(parameter_name, d::A_type_predicate_cannot_reference_a_rest_parameter, &[]);
                } else if let Some(t) = predicate.type_ {
                    let parameter_type = self.get_type_of_symbol(parameters[predicate.parameter_index as usize]);
                    let chain = MessageChain::new(d::A_type_predicate_s_type_must_be_assignable_to_its_parameter_s_type, &[]);
                    self.check_type_related_to(t, parameter_type, super::relations::Relation::Assignable, type_node, None, Some(&chain), None);
                }
            } else if parameter_name.is_some() {
                for parameter in self.parameters_of(parent) {
                    let name = self.name(parameter);
                    if u::is_binding_pattern(self.tree(name), name.id) {
                        self.unported("type predicates over binding patterns");
                    }
                }
                let text = self.atoms.get(predicate.parameter_name).to_vec();
                self.error(parameter_name, d::Cannot_find_parameter_0, &[&text]);
            }
        }
    }

    pub(crate) fn check_infer_type(&mut self, node: Node) {
        let inside = self
            .find_ancestor(node, |c, n| {
                let parent = c.parent(n);
                parent.is_some() && c.kind(parent) == k::CONDITIONAL_TYPE && c.child(parent, F::ExtendsType) == n
            })
            .is_some();
        if !inside {
            self.grammar_error_on_node(node, d::infer_declarations_are_only_permitted_in_the_extends_clause_of_a_conditional_type, &[]);
        }
        let type_parameter = self.child(node, F::TypeParameter);
        self.check_source_element(type_parameter);
        let symbol = self.get_symbol_of_declaration(type_parameter);
        if self.symbol(symbol).declarations.len() > 1 && !self.links(symbol).type_parameters_checked {
            self.links_mut(symbol).type_parameters_checked = true;
            self.unported("duplicate infer declarations");
        }
        self.register_for_unused_identifiers_check(node);
    }

    pub(crate) fn check_enum_member(&mut self, node: Node) {
        if self.kind(self.name(node)) == k::PRIVATE_IDENTIFIER {
            self.error(node, d::An_enum_member_cannot_be_named_with_a_private_identifier, &[]);
        }
        let initializer = self.initializer(node);
        if initializer.is_some() {
            self.check_expression(initializer, 0);
        }
    }

    pub(crate) fn check_indexed_access_type(&mut self, node: Node) {
        let object = self.child(node, F::ObjectType);
        self.check_source_element(object);
        let index = self.child(node, F::IndexType);
        self.check_source_element(index);
        let t = self.get_type_from_type_node(node);
        self.check_indexed_access_index_type(t, node);
    }

    pub(crate) fn check_conditional_type(&mut self, node: Node) {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let child = self.at(node, child);
            self.check_source_element(child);
        }
    }

    pub(crate) fn check_template_literal_type(&mut self, node: Node) {
        for span in self.elements(node, F::TemplateSpans) {
            let type_node = self.type_node(span);
            self.check_source_element(type_node);
            let t = self.get_type_from_type_node(type_node);
            let constraint = self.intrinsics.template_constraint;
            self.check_type_assignable_to(t, constraint, type_node, None);
        }
        self.get_type_from_type_node(node);
    }

    // Index signatures and duplicate members.

    pub(crate) fn check_index_constraints(&mut self, t: TypeId, symbol: SymbolId, is_static: bool) {
        let infos = self.get_index_infos_of_type(t);
        if infos.is_empty() {
            return;
        }
        for &prop in self.get_properties_of_object_type(t).iter() {
            if !(is_static && self.symbol(prop).flags & sf::PROTOTYPE != 0) {
                let name_type = self.get_literal_type_from_property(prop, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, true);
                let prop_type = self.get_non_missing_type_of_symbol(prop);
                self.check_index_constraint_for_property(t, prop, name_type, prop_type);
            }
        }
        let type_declaration = self.symbol(symbol).value_declaration;
        if type_declaration.is_some() && self.is_class_like(type_declaration) {
            for member in self.members_of(type_declaration) {
                if (!is_static && !self.is_static_member(member) || is_static && self.is_static_member(member)) && !self.has_bindable_name(member) {
                    let member_symbol = self.get_symbol_of_declaration(member);
                    let name = self.name(member);
                    let expression = self.expression(name);
                    let name_type = self.get_type_of_expression(expression);
                    let prop_type = self.get_non_missing_type_of_symbol(member_symbol);
                    self.check_index_constraint_for_property(t, member_symbol, name_type, prop_type);
                }
            }
        }
        if infos.len() > 1 {
            for &info in infos.iter() {
                self.check_index_constraint_for_index_signature(t, info);
            }
        }
    }

    fn interface_declaration_of_type(&mut self, t: TypeId) -> Node {
        if self.object_flags(t) & 2 != 0 {
            let symbol = self.ty(t).symbol;
            self.get_declaration_of_kind(symbol, k::INTERFACE_DECLARATION)
        } else {
            Node::NONE
        }
    }

    fn check_index_constraint_for_property(&mut self, t: TypeId, prop: SymbolId, name_type: TypeId, prop_type: TypeId) {
        let declaration = self.symbol(prop).value_declaration;
        let name = if declaration.is_some() { self.name_of_declaration(declaration) } else { Node::NONE };
        if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
            return;
        }
        let infos = self.get_applicable_index_infos(t, name_type);
        let interface_declaration = self.interface_declaration_of_type(t);
        let prop_declaration = if declaration.is_some() && self.kind(declaration) == k::BINARY_EXPRESSION
            || name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME
        {
            declaration
        } else {
            Node::NONE
        };
        let type_symbol = self.ty(t).symbol;
        let local_prop = if self.get_parent_of_symbol(prop) == type_symbol { declaration } else { Node::NONE };
        for info in infos {
            let IndexInfo { key_type, type_, declaration: info_declaration, .. } = self.index_infos[info as usize];
            let local_index = self.local_index_declaration(info_declaration, type_symbol);
            let mut error_node = if local_prop.is_some() { local_prop } else { local_index };
            if error_node.is_none() && interface_declaration.is_some() {
                let prop_name = self.symbol(prop).name;
                let inherited = self.get_base_types(t).iter().any(|&base| {
                    self.get_property_of_object_type(base, prop_name) != 0 && self.get_index_type_of_type(base, key_type).is_some()
                });
                if !inherited {
                    error_node = interface_declaration;
                }
            }
            if error_node.is_some() && !self.is_type_assignable_to(prop_type, type_) {
                let a = self.symbol_to_string(prop);
                let b = self.type_to_string(prop_type);
                let c = self.type_to_string(key_type);
                let e = self.type_to_string(type_);
                let index = self.error(error_node, d::Property_0_of_type_1_is_not_assignable_to_2_index_type_3, &[&a, &b, &c, &e]);
                if prop_declaration.is_some() && error_node != prop_declaration {
                    let related = self.diagnostic_for_node(prop_declaration, d::_0_is_declared_here, &[&a]);
                    self.diagnostics[index].related.push(related);
                }
            }
        }
    }

    fn local_index_declaration(&mut self, declaration: Node, type_symbol: SymbolId) -> Node {
        if declaration.is_none() {
            return Node::NONE;
        }
        let symbol = self.get_symbol_of_declaration(declaration);
        if self.get_parent_of_symbol(symbol) == type_symbol {
            declaration
        } else {
            Node::NONE
        }
    }

    fn check_index_constraint_for_index_signature(&mut self, t: TypeId, check: IndexInfoId) {
        let IndexInfo { key_type: check_key, type_: check_type, declaration, .. } = self.index_infos[check as usize];
        let infos = self.get_applicable_index_infos(t, check_key);
        let interface_declaration = self.interface_declaration_of_type(t);
        let type_symbol = self.ty(t).symbol;
        let local_check = self.local_index_declaration(declaration, type_symbol);
        for info in infos {
            if info == check {
                continue;
            }
            let IndexInfo { key_type, type_, declaration: info_declaration, .. } = self.index_infos[info as usize];
            let local_index = self.local_index_declaration(info_declaration, type_symbol);
            let mut error_node = if local_check.is_some() { local_check } else { local_index };
            if error_node.is_none() && interface_declaration.is_some() {
                let inherited = self.get_base_types(t).iter().any(|&base| {
                    self.get_index_info_of_type(base, check_key).is_some() && self.get_index_type_of_type(base, key_type).is_some()
                });
                if !inherited {
                    error_node = interface_declaration;
                }
            }
            if error_node.is_some() && !self.is_type_assignable_to(check_type, type_) {
                let a = self.type_to_string(check_key);
                let b = self.type_to_string(check_type);
                let c = self.type_to_string(key_type);
                let e = self.type_to_string(type_);
                self.error(error_node, d::_0_index_type_1_is_not_assignable_to_2_index_type_3, &[&a, &b, &c, &e]);
            }
        }
    }

    pub(crate) fn check_object_type_for_duplicate_declarations(&mut self, node: Node) {
        let mut names: Vec<Vec<u16>> = Vec::new();
        for member in self.members_of(node) {
            if self.kind(member) != k::PROPERTY_SIGNATURE {
                continue;
            }
            let name = self.name(member);
            let text = match self.kind(name) {
                k::STRING_LITERAL | k::NUMERIC_LITERAL | k::IDENTIFIER => self.text_u16(name).to_vec(),
                _ => continue,
            };
            if names.contains(&text) {
                let symbol = self.node_symbol(member);
                let declaration = self.symbol(symbol).value_declaration;
                let first = self.name_of_declaration(declaration);
                self.error(first, d::Duplicate_identifier_0, &[&text]);
                self.error(name, d::Duplicate_identifier_0, &[&text]);
            } else {
                names.push(text);
            }
        }
    }

    pub(crate) fn check_type_for_duplicate_index_signatures(&mut self, node: Node) {
        if self.kind(node) == k::INTERFACE_DECLARATION {
            let symbol = self.get_symbol_of_declaration(node);
            if self.symbol(symbol).declarations.first().is_some_and(|&d| d != node) {
                return;
            }
        }
        let symbol = self.get_symbol_of_declaration(node);
        let index_symbol = self.get_index_symbol(symbol);
        if index_symbol == 0 {
            return;
        }
        let mut entries: Vec<(TypeId, Vec<Node>)> = Vec::new();
        for declaration in self.symbol(index_symbol).declarations.clone() {
            if self.kind(declaration) != k::INDEX_SIGNATURE {
                continue;
            }
            let parameters = self.parameters_of(declaration);
            if parameters.len() == 1 && self.type_node(parameters[0]).is_some() {
                let type_node = self.type_node(parameters[0]);
                let t = self.get_type_from_type_node(type_node);
                for t in self.types_of_type(t) {
                    match entries.iter_mut().find(|(e, _)| *e == t) {
                        Some((_, list)) => list.push(declaration),
                        None => entries.push((t, vec![declaration])),
                    }
                }
            }
        }
        for (t, declarations) in entries {
            if declarations.len() > 1 {
                for declaration in declarations {
                    let text = self.type_to_string(t);
                    self.error(declaration, d::Duplicate_index_signature_for_type_0, &[&text]);
                }
            }
        }
    }

    // Smaller checks the declarations share.

    fn has_non_circular_type_parameter_default(&mut self, tp: TypeId) -> bool {
        self.get_default_from_type_parameter(tp);
        self.type_parameter(tp).resolved_default_type != self.intrinsics.circular_constraint
    }

    pub(crate) fn module_kind_name(&self) -> &'static str {
        match self.program.options.emit_module_kind() {
            0 => "None",
            1 => "CommonJS",
            2 => "AMD",
            3 => "UMD",
            4 => "System",
            5 => "ES2015",
            6 => "ES2020",
            7 => "ES2022",
            99 => "ESNext",
            100 => "Node16",
            101 => "Node18",
            102 => "Node20",
            199 => "NodeNext",
            200 => "Preserve",
            _ => "",
        }
    }

    pub(crate) fn get_effective_check_node(&mut self, argument: Node) -> Node {
        let mut kinds = u::outer::PARENTHESES | u::outer::SATISFIES;
        if self.is_in_js_file(argument) {
            kinds |= u::outer::EXCLUDE_JSDOC_TYPE_ASSERTION;
        }
        let inner = u::skip_outer_expressions(self.tree(argument), argument.id, kinds);
        self.at(argument, inner)
    }

    pub(crate) fn declaration_node_flags_from_symbol(&self, s: SymbolId) -> u32 {
        let declaration = self.symbol(s).value_declaration;
        if declaration.is_some() {
            self.combined_node_flags(declaration)
        } else {
            0
        }
    }

    /// The name of a symbol without the underscore that keeps names starting with two of them apart.
    pub(crate) fn symbol_name(&self, s: SymbolId) -> Vec<u16> {
        let name = self.atoms.get(self.symbol(s).name);
        if name.starts_with(&[95, 95, 95]) {
            name[1..].to_vec()
        } else {
            name.to_vec()
        }
    }

    pub(crate) fn types_of_type(&self, t: TypeId) -> Vec<TypeId> {
        if self.flags(t) & tf::UNION != 0 {
            self.types_of(t)
        } else {
            vec![t]
        }
    }

    pub(crate) fn get_applicable_index_infos(&mut self, t: TypeId, key_type: TypeId) -> Vec<IndexInfoId> {
        let infos = self.get_index_infos_of_type(t);
        infos
            .iter()
            .copied()
            .filter(|&i| {
                let key = self.index_infos[i as usize].key_type;
                self.is_applicable_index_type(key_type, key)
            })
            .collect()
    }

    pub(crate) fn is_valid_index_key_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        flags & (tf::STRING | tf::NUMBER | tf::ES_SYMBOL) != 0
            || self.is_pattern_literal_type(t)
            || flags & tf::INTERSECTION != 0
                && !self.is_generic_type(t)
                && self.types_of(t).into_iter().any(|c| self.is_valid_index_key_type(c))
    }

    pub(crate) fn is_type_assignable_to_kind(&mut self, source: TypeId, kind: u32) -> bool {
        self.is_type_assignable_to_kind_strict(source, kind, false)
    }

    pub(crate) fn is_type_assignable_to_kind_strict(&mut self, source: TypeId, kind: u32, strict: bool) -> bool {
        if self.flags(source) & kind != 0 {
            return true;
        }
        if strict && self.flags(source) & (tf::ANY | tf::UNKNOWN | tf::VOID | tf::UNDEFINED | tf::NULL) != 0 {
            return false;
        }
        let i = &self.intrinsics;
        let targets = [
            (tf::NUMBER_LIKE, i.number),
            (tf::BIG_INT_LIKE, i.bigint),
            (tf::STRING_LIKE, i.string),
            (tf::BOOLEAN_LIKE, i.boolean),
            (tf::VOID, i.void),
            (tf::NEVER, i.never),
            (tf::NULL, i.null),
            (tf::UNDEFINED, i.undefined),
            (tf::ES_SYMBOL, i.es_symbol),
            (tf::NON_PRIMITIVE, i.non_primitive),
        ];
        for (mask, target) in targets {
            if kind & mask != 0 && self.is_type_assignable_to(source, target) {
                return true;
            }
        }
        false
    }

    pub(crate) fn check_external_emit_helpers(&mut self, _location: Node) {
        if self.program.options.import_helpers {
            self.unported("external emit helpers");
        }
    }

    pub(crate) fn check_ambient_initializer(&mut self, node: Node) -> bool {
        let initializer = self.initializer(node);
        if initializer.is_none() {
            return false;
        }
        let kind = self.kind(initializer);
        let is_big_int = kind == k::BIG_INT_LITERAL
            || kind == k::PREFIX_UNARY_EXPRESSION
                && self.operator(initializer) == k::MINUS_TOKEN
                && self.kind(self.child(initializer, F::Operand)) == k::BIG_INT_LITERAL;
        let invalid = !(self.is_string_or_number_literal_expression(initializer)
            || self.is_simple_literal_enum_reference(initializer)
            || kind == k::TRUE_KEYWORD
            || kind == k::FALSE_KEYWORD
            || is_big_int);
        let const_or_readonly = self.is_declaration_readonly(node)
            || self.kind(node) == k::VARIABLE_DECLARATION && self.combined_node_flags(node) & 7 == node_flags::CONST;
        if const_or_readonly && self.type_node(node).is_none() {
            if invalid {
                return self.grammar_error_on_node(initializer, d::A_const_initializer_in_an_ambient_context_must_be_a_string_or_numeric_literal_or_literal_enum_reference, &[]);
            }
        } else {
            return self.grammar_error_on_node(initializer, d::Initializers_are_not_allowed_in_ambient_contexts, &[]);
        }
        false
    }

    fn is_string_or_number_literal_expression(&self, expr: Node) -> bool {
        matches!(self.kind(expr), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
            || self.kind(expr) == k::PREFIX_UNARY_EXPRESSION
                && self.operator(expr) == k::MINUS_TOKEN
                && self.kind(self.child(expr, F::Operand)) == k::NUMERIC_LITERAL
    }

    fn is_simple_literal_enum_reference(&mut self, expr: Node) -> bool {
        let kind = self.kind(expr);
        if kind != k::PROPERTY_ACCESS_EXPRESSION
            && !(kind == k::ELEMENT_ACCESS_EXPRESSION && {
                let argument = self.child(expr, F::ArgumentExpression);
                self.is_string_or_number_literal_expression(argument)
            })
        {
            return false;
        }
        let object = self.expression(expr);
        if !u::is_entity_name_expression(self.tree(object), object.id) {
            return false;
        }
        let t = self.check_expression_cached(expr, 0);
        self.flags(t) & tf::ENUM_LIKE != 0
    }

    fn check_grammar_accessor(&mut self, accessor: Node) -> bool {
        let parent = self.parent(accessor);
        let parent_kind = self.kind(parent);
        let name = self.name(accessor);
        let body = self.body(accessor);
        let in_type = matches!(parent_kind, k::TYPE_LITERAL | k::INTERFACE_DECLARATION);
        if self.node_flags(accessor) & node_flags::AMBIENT == 0 && !in_type {
            if self.program.options.emit_script_target() < 2 && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return self.grammar_error_on_node(name, d::Private_identifiers_are_only_available_when_targeting_ECMAScript_2015_and_higher, &[]);
            }
            if body.is_none() && !self.has_modifier(accessor, mf::ABSTRACT) {
                let end = self.end(accessor) as usize;
                return self.grammar_error_at_with(accessor, end - 1, 1, d::_0_expected, &[&utf16("{")]);
            }
        }
        if body.is_some() {
            if self.has_modifier(accessor, mf::ABSTRACT) {
                return self.grammar_error_on_node(accessor, d::An_abstract_accessor_cannot_have_an_implementation, &[]);
            }
            if in_type {
                return self.grammar_error_on_node(body, d::An_implementation_cannot_be_declared_in_ambient_contexts, &[]);
            }
        }
        if self.has_list(accessor, F::TypeParameters) {
            return self.grammar_error_on_node(name, d::An_accessor_cannot_have_type_parameters, &[]);
        }
        let parameters = self.parameters_of(accessor);
        let wanted = if self.kind(accessor) == k::GET_ACCESSOR { 0 } else { 1 };
        let this_parameters = usize::from(parameters.first().is_some_and(|&p| self.is_this_parameter(p)) && parameters.len() == wanted + 1);
        if parameters.len() - this_parameters != wanted {
            let message = if self.kind(accessor) == k::GET_ACCESSOR {
                d::A_get_accessor_cannot_have_parameters
            } else {
                d::A_set_accessor_must_have_exactly_one_parameter
            };
            return self.grammar_error_on_node(name, message, &[]);
        }
        if self.kind(accessor) == k::SET_ACCESSOR {
            if self.type_node(accessor).is_some() {
                return self.grammar_error_on_node(name, d::A_set_accessor_cannot_have_a_return_type_annotation, &[]);
            }
            let parameter = parameters[this_parameters];
            let dot_dot_dot = self.child(parameter, F::DotDotDotToken);
            if dot_dot_dot.is_some() {
                return self.grammar_error_on_node(dot_dot_dot, d::A_set_accessor_cannot_have_rest_parameter, &[]);
            }
            let question = self.child(parameter, F::QuestionToken);
            if question.is_some() {
                return self.grammar_error_on_node(question, d::A_set_accessor_cannot_have_an_optional_parameter, &[]);
            }
            if self.initializer(parameter).is_some() {
                return self.grammar_error_on_node(name, d::A_set_accessor_parameter_cannot_have_an_initializer, &[]);
            }
        }
        false
    }

    fn check_super_call_in_constructor(&mut self, node: Node) {
        let class = self.parent(node);
        if self.get_heritage_clause_element(class, k::EXTENDS_KEYWORD).is_none() {
            return;
        }
        let symbol = self.get_symbol_of_declaration(class);
        let class_type = self.get_declared_type_of_symbol(symbol);
        let base = self.get_base_constructor_type_of_class(class_type);
        let extends_null = base == self.intrinsics.null_widening;
        let body = self.body(node);
        let super_call = self.find_first_super_call(body);
        if super_call.is_some() {
            if extends_null {
                self.error(super_call, d::A_constructor_cannot_contain_a_super_call_when_its_class_extends_null, &[]);
            }
            let standard_fields = self.program.options.emit_standard_class_fields();
            let needs_root = !standard_fields
                && (self.members_of(class).iter().any(|&m| {
                    self.is_private_identifier_class_element_declaration(m)
                        || self.kind(m) == k::PROPERTY_DECLARATION && !self.is_static_member(m) && self.initializer(m).is_some()
                }) || self.parameters_of(node).iter().any(|&p| self.has_modifier(p, mf::PARAMETER_PROPERTY_MODIFIER)));
            if needs_root {
                let mut outer = self.parent(super_call);
                while self.kind(outer) == k::PARENTHESIZED_EXPRESSION {
                    outer = self.parent(outer);
                }
                if !(self.kind(outer) == k::EXPRESSION_STATEMENT && self.parent(outer) == body) {
                    self.error(super_call, d::A_super_call_must_be_a_root_level_statement_within_a_constructor_of_a_derived_class_that_contains_initialized_properties_parameter_properties_or_private_identifiers, &[]);
                } else {
                    let mut found = false;
                    for statement in self.elements(body, F::Statements) {
                        if self.kind(statement) == k::EXPRESSION_STATEMENT {
                            let expression = self.expression(statement);
                            let inner = u::skip_outer_expressions(self.tree(expression), expression.id, u::outer::ALL);
                            if self.is_super_call(self.at(expression, inner)) {
                                found = true;
                                break;
                            }
                        }
                        if self.immediately_references_super_or_this(statement) {
                            break;
                        }
                    }
                    if !found {
                        self.error(node, d::A_super_call_must_be_the_first_statement_in_the_constructor_to_refer_to_super_or_this_when_a_derived_class_contains_initialized_properties_parameter_properties_or_private_identifiers, &[]);
                    }
                }
            }
        } else if !extends_null {
            self.error(node, d::Constructors_for_derived_classes_must_contain_a_super_call, &[]);
        }
    }

    fn get_heritage_clause_element(&self, node: Node, token: u16) -> Node {
        let clause = self.get_heritage_clause(node, token);
        if clause.is_none() {
            return Node::NONE;
        }
        self.elements(clause, F::Types).first().copied().unwrap_or(Node::NONE)
    }

    fn is_super_call(&self, node: Node) -> bool {
        self.kind(node) == k::CALL_EXPRESSION && self.kind(self.expression(node)) == k::SUPER_KEYWORD
    }

    fn find_first_super_call(&self, node: Node) -> Node {
        if self.is_super_call(node) {
            return node;
        }
        if self.is_function_like(node) {
            return Node::NONE;
        }
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let found = self.find_first_super_call(self.at(node, child));
            if found.is_some() {
                return found;
            }
        }
        Node::NONE
    }

    fn immediately_references_super_or_this(&self, node: Node) -> bool {
        let kind = self.kind(node);
        if kind == k::SUPER_KEYWORD || kind == k::THIS_KEYWORD {
            return true;
        }
        let function_block = kind == k::BLOCK && self.is_function_like(self.parent(node));
        if function_block
            || matches!(
                kind,
                k::FUNCTION_DECLARATION
                    | k::FUNCTION_EXPRESSION
                    | k::PROPERTY_DECLARATION
                    | k::METHOD_DECLARATION
                    | k::CONSTRUCTOR
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
                    | k::CLASS_STATIC_BLOCK_DECLARATION
            )
        {
            return false;
        }
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        children.into_iter().any(|c| self.immediately_references_super_or_this(self.at(node, c)))
    }
}
