//! Promises: awaited types, `await` expressions and the return types of async functions.

use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::relations::Relation;
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{symbol_flags as sf, type_facts, type_flags as tf, union_reduction};

/// Where an error about a type that cannot be awaited goes.
#[derive(Clone, Copy)]
pub(crate) struct AwaitError {
    pub node: Node,
    pub message: Message,
}

impl<'p> Checker<'p> {
    fn global_promise_type(&mut self, report: bool) -> TypeId {
        let t = self.get_global_type_or_zero("Promise", 1);
        if t == 0 && report {
            self.get_global_type("Promise", 1, true);
        }
        t
    }

    fn global_awaited_symbol(&mut self) -> SymbolId {
        self.get_global_type_alias_symbol("Awaited", 1)
    }

    pub(crate) fn get_promised_type_of_promise(&mut self, t: TypeId, error_node: Node) -> Option<TypeId> {
        self.promised_type_of_promise(t, error_node, &mut 0)
    }

    fn promised_type_of_promise(&mut self, t: TypeId, error_node: Node, this_type_for_error: &mut TypeId) -> Option<TypeId> {
        if self.flags(t) & tf::ANY != 0 {
            return None;
        }
        if let Some(&cached) = self.promised_types.get(&t) {
            return Some(cached);
        }
        let promise = self.global_promise_type(false);
        if promise != 0 && self.object_flags(t) & crate::generated::flags::object_flags::REFERENCE != 0 && self.get_target_type(t) == promise {
            let argument = self.get_type_arguments(t)[0];
            self.promised_types.insert(t, argument);
            return Some(argument);
        }
        let base = self.get_base_constraint_or_type(t);
        if self.all_types_assignable_to_kind(base, tf::PRIMITIVE | tf::NEVER) {
            return None;
        }
        let then = self.atom("then");
        let then_function = self.get_type_of_property_of_type(t, then);
        if then_function.is_some_and(|f| self.flags(f) & tf::ANY != 0) {
            return None;
        }
        let signatures = match then_function {
            Some(f) => self.get_signatures_of_type(f, false),
            None => empty_list(),
        };
        if signatures.is_empty() {
            if error_node.is_some() {
                self.error(error_node, d::A_promise_must_have_a_then_method, &[]);
            }
            return None;
        }
        let mut candidates = Vec::new();
        let void = self.intrinsics.void;
        for &signature in signatures.iter() {
            match self.get_this_type_of_signature(signature) {
                Some(this) if this != void && !self.is_type_related_to(t, this, Relation::Subtype) => {
                    *this_type_for_error = this;
                }
                _ => candidates.push(signature),
            }
        }
        if candidates.is_empty() {
            if error_node.is_some() {
                let a = self.type_to_string(t);
                let b = self.type_to_string(*this_type_for_error);
                self.error(
                    error_node,
                    d::The_this_context_of_type_0_is_not_assignable_to_method_s_this_of_type_1,
                    &[&a, &b],
                );
            }
            return None;
        }
        let parameters: Vec<TypeId> = candidates.iter().map(|&s| self.type_of_first_parameter(s)).collect();
        let union = self.get_union_type(&parameters);
        let on_fulfilled = self.get_type_with_facts(union, type_facts::NE_UNDEFINED_OR_NULL);
        if self.flags(on_fulfilled) & tf::ANY != 0 {
            return None;
        }
        let signatures = self.get_signatures_of_type(on_fulfilled, false);
        if signatures.is_empty() {
            if error_node.is_some() {
                self.error(error_node, d::The_first_parameter_of_the_then_method_of_a_promise_must_be_a_callback, &[]);
            }
            return None;
        }
        let values: Vec<TypeId> = signatures.iter().map(|&s| self.type_of_first_parameter(s)).collect();
        let result = self.get_union_type_ex(&values, union_reduction::SUBTYPE, 0, None, 0);
        self.promised_types.insert(t, result);
        Some(result)
    }

    fn type_of_first_parameter(&mut self, signature: SignatureId) -> TypeId {
        if self.signatures[signature as usize].parameters.is_empty() {
            self.intrinsics.never
        } else {
            self.get_type_at_position(signature, 0)
        }
    }

    pub(crate) fn get_awaited_type_of_promise(&mut self, t: TypeId) -> Option<TypeId> {
        let promised = self.get_promised_type_of_promise(t, Node::NONE)?;
        let awaited = self.get_awaited_type(promised);
        (awaited != 0).then_some(awaited)
    }

    fn is_thenable_type(&mut self, t: TypeId) -> bool {
        let base = self.get_base_constraint_or_type(t);
        if self.all_types_assignable_to_kind(base, tf::PRIMITIVE | tf::NEVER) {
            return false;
        }
        let then = self.atom("then");
        self.get_type_of_property_of_type(t, then).is_some_and(|f| {
            let callable = self.get_type_with_facts(f, type_facts::NE_UNDEFINED_OR_NULL);
            !self.get_signatures_of_type(callable, false).is_empty()
        })
    }

    fn is_awaited_type_instantiation(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::CONDITIONAL == 0 {
            return false;
        }
        let Some(alias) = self.ty(t).alias.clone() else { return false };
        let awaited = self.global_awaited_symbol();
        awaited != 0 && alias.symbol == awaited && alias.type_arguments.as_ref().is_some_and(|a| a.len() == 1)
    }

    pub(crate) fn unwrap_awaited_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::UNION != 0 {
            return self.map_type(t, |c, t| c.unwrap_awaited_type(t));
        }
        if self.is_awaited_type_instantiation(t) {
            if let Some(argument) = self.ty(t).alias.as_ref().and_then(|a| a.type_arguments.as_ref()).map(|a| a[0]) {
                return argument;
            }
        }
        t
    }

    fn is_awaited_type_needed(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::ANY != 0 || self.is_awaited_type_instantiation(t) {
            return false;
        }
        if self.is_generic_object_type(t) {
            let constraint = self.get_base_constraint_of_type(t);
            if constraint != 0 {
                return self.flags(constraint) & tf::ANY_OR_UNKNOWN != 0
                    || self.is_empty_object_type(constraint)
                    || self.some_type(constraint, |c, t| c.is_thenable_type(t));
            }
            return self.maybe_type_of_kind(t, tf::TYPE_VARIABLE);
        }
        false
    }

    /// `getAwaitedType`; 0 where the type cannot be awaited.
    pub(crate) fn get_awaited_type(&mut self, t: TypeId) -> TypeId {
        self.awaited_type(t, None)
    }

    pub(crate) fn awaited_type(&mut self, t: TypeId, error: Option<AwaitError>) -> TypeId {
        let awaited = self.awaited_type_no_alias(t, error);
        if awaited == 0 || !self.is_awaited_type_needed(awaited) {
            return awaited;
        }
        let symbol = self.global_awaited_symbol();
        if symbol == 0 {
            return awaited;
        }
        let argument = self.unwrap_awaited_type(awaited);
        self.get_type_alias_instantiation(symbol, Some(vec![argument]), 0, None)
    }

    /// 0 where the type cannot be awaited.
    pub(crate) fn awaited_type_no_alias(&mut self, t: TypeId, error: Option<AwaitError>) -> TypeId {
        if self.flags(t) & tf::ANY != 0 || self.is_awaited_type_instantiation(t) {
            return t;
        }
        if let Some(&cached) = self.awaited_types.get(&t) {
            return cached;
        }
        let circular = |c: &mut Self| {
            if let Some(error) = error {
                c.error(
                    error.node,
                    d::Type_is_referenced_directly_or_indirectly_in_the_fulfillment_callback_of_its_own_then_method,
                    &[],
                );
            }
        };
        if self.flags(t) & tf::UNION != 0 {
            if self.awaited_type_stack.contains(&t) {
                circular(self);
                return 0;
            }
            self.awaited_type_stack.push(t);
            let mut mapped = Vec::new();
            let mut changed = false;
            for part in self.types_of(t) {
                let awaited = self.awaited_type_no_alias(part, error);
                changed |= awaited != part;
                if awaited != 0 {
                    mapped.push(awaited);
                }
            }
            self.awaited_type_stack.pop();
            let result = if !changed {
                t
            } else if mapped.is_empty() {
                0
            } else {
                self.get_union_type(&mapped)
            };
            if result != 0 {
                self.awaited_types.insert(t, result);
            }
            return result;
        }
        if self.is_awaited_type_needed(t) {
            self.awaited_types.insert(t, t);
            return t;
        }
        let mut this_type_for_error = 0;
        if let Some(promised) = self.promised_type_of_promise(t, Node::NONE, &mut this_type_for_error) {
            if t == promised || self.awaited_type_stack.contains(&promised) {
                circular(self);
                return 0;
            }
            self.awaited_type_stack.push(t);
            let awaited = self.awaited_type_no_alias(promised, error);
            self.awaited_type_stack.pop();
            if awaited != 0 {
                self.awaited_types.insert(t, awaited);
            }
            return awaited;
        }
        if self.is_thenable_type(t) {
            if let Some(error) = error {
                let mut chain = None;
                if this_type_for_error != 0 {
                    let a = self.type_to_string(t);
                    let b = self.type_to_string(this_type_for_error);
                    chain = Some(MessageChain::new(
                        d::The_this_context_of_type_0_is_not_assignable_to_method_s_this_of_type_1,
                        &[&a, &b],
                    ));
                }
                let chain = MessageChain::chain(chain, error.message, &[]);
                let diagnostic: Diagnostic = self.diagnostic_for_node_from_chain(error.node, chain);
                self.add_diagnostic(diagnostic);
            }
            return 0;
        }
        self.awaited_types.insert(t, t);
        t
    }

    /// `checkAwaitedType`: the awaited type, or the error type.
    pub(crate) fn check_awaited_type(&mut self, t: TypeId, with_alias: bool, node: Node, message: Message) -> TypeId {
        let error = Some(AwaitError { node, message });
        let awaited = if with_alias { self.awaited_type(t, error) } else { self.awaited_type_no_alias(t, error) };
        if awaited != 0 {
            awaited
        } else {
            self.intrinsics.error
        }
    }

    /// `createPromiseType`; the unknown type without a global `Promise`.
    pub(crate) fn create_promise_type(&mut self, promised: TypeId) -> TypeId {
        let promise = self.global_promise_type(true);
        if promise == 0 {
            return self.intrinsics.unknown;
        }
        let unwrapped = self.unwrap_awaited_type(promised);
        let awaited = self.awaited_type_no_alias(unwrapped, None);
        let argument = if awaited != 0 { awaited } else { self.intrinsics.unknown };
        self.create_type_reference(promise, Some(vec![argument].into()))
    }

    pub(crate) fn create_promise_like_type(&mut self, promised: TypeId) -> TypeId {
        let mut promise_like = self.get_global_type_or_zero("PromiseLike", 1);
        if promise_like == 0 {
            promise_like = self.get_global_type("PromiseLike", 1, true);
            if promise_like == self.intrinsics.empty_generic || promise_like == 0 {
                return self.intrinsics.unknown;
            }
        }
        let unwrapped = self.unwrap_awaited_type(promised);
        let awaited = self.awaited_type_no_alias(unwrapped, None);
        let argument = if awaited != 0 { awaited } else { self.intrinsics.unknown };
        self.create_type_reference(promise_like, Some(vec![argument].into()))
    }

    pub(crate) fn create_promise_return_type(&mut self, func: Node, promised: TypeId) -> TypeId {
        let promise = self.create_promise_type(promised);
        if promise == self.intrinsics.unknown {
            self.error(
                func,
                d::An_async_function_or_method_must_return_a_Promise_Make_sure_you_have_a_declaration_for_Promise_or_include_ES2015_in_your_lib_option,
                &[],
            );
            return self.intrinsics.error;
        }
        if self.get_global_symbol("Promise", sf::VALUE, true) == 0 {
            self.error(
                func,
                d::An_async_function_or_method_in_ES5_requires_the_Promise_constructor_Make_sure_you_have_a_declaration_for_the_Promise_constructor_or_include_ES2015_in_your_lib_option,
                &[],
            );
        }
        promise
    }

    pub(crate) fn check_await_expression(&mut self, node: Node) -> TypeId {
        self.check_await_grammar(node);
        let expression = self.expression(node);
        let operand = self.check_expression(expression, 0);
        let awaited = self.check_awaited_type(
            operand,
            true,
            node,
            d::Type_of_await_operand_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
        );
        if awaited == operand && !self.is_error_type(awaited) && self.flags(operand) & tf::ANY_OR_UNKNOWN == 0 {
            self.suggestion(node, d::await_has_no_effect_on_the_type_of_this_expression, &[]);
        }
        awaited
    }

    pub(crate) fn check_await_grammar(&mut self, node: Node) -> bool {
        let mut has_error = false;
        let mut container = self.parent(node);
        while container.is_some()
            && !(self.is_function_like(container) || self.kind(container) == k::CLASS_STATIC_BLOCK_DECLARATION)
        {
            container = self.parent(container);
        }
        let is_await = self.kind(node) == k::AWAIT_EXPRESSION;
        if container.is_some() && self.kind(container) == k::CLASS_STATIC_BLOCK_DECLARATION {
            let message = if is_await {
                d::await_expression_cannot_be_used_inside_a_class_static_block
            } else {
                d::await_using_statements_cannot_be_used_inside_a_class_static_block
            };
            self.error(node, message, &[]);
            has_error = true;
        } else if self.tree(node).node(node.id).flags & rustaco_ts_syntax::ast::flags::AWAIT_CONTEXT == 0 {
            let top = self.at(node, u::this_container(self.tree(node), node.id, true, false));
            if self.kind(top) == k::SOURCE_FILE {
                if !self.has_parse_diagnostics(node.file) {
                    let source = &self.program.files[node.file as usize].text;
                    let pos = self.tree(node).node(node.id).pos as usize;
                    let (start, end) = u::span_of_token_at(self.tree(node), source, pos);
                    let length = end - start;
                    if self.tree(node).external_module_indicator == 0 {
                        let message = if is_await {
                            d::await_expressions_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module
                        } else {
                            d::await_using_statements_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module
                        };
                        self.grammar_error_at(node, start, length, message);
                        has_error = true;
                    }
                    let module_kind = self.program.options.emit_module_kind();
                    if matches!(module_kind, 100..=102 | 199) {
                        self.unported("top level await in Node modules");
                    }
                    let allowed = matches!(module_kind, 7 | 99 | 200 | 4)
                        && self.program.options.emit_script_target() >= 4;
                    if !allowed {
                        let message = if is_await {
                            d::Top_level_await_expressions_are_only_allowed_when_the_module_option_is_set_to_es2022_esnext_system_node16_node18_node20_nodenext_or_preserve_and_the_target_option_is_set_to_es2017_or_higher
                        } else {
                            d::Top_level_await_using_statements_are_only_allowed_when_the_module_option_is_set_to_es2022_esnext_system_node16_node18_node20_nodenext_or_preserve_and_the_target_option_is_set_to_es2017_or_higher
                        };
                        self.grammar_error_at(node, start, length, message);
                        has_error = true;
                    }
                }
            } else if !self.has_parse_diagnostics(node.file) {
                let source = &self.program.files[node.file as usize].text;
                let pos = self.tree(node).node(node.id).pos as usize;
                let (start, end) = u::span_of_token_at(self.tree(node), source, pos);
                let message = if is_await {
                    d::await_expressions_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules
                } else {
                    d::await_using_statements_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules
                };
                let mut diagnostic = self.diagnostic_for_node(node, message, &[]);
                diagnostic.start = start as u32;
                diagnostic.length = (end - start) as u32;
                if container.is_some()
                    && self.kind(container) != k::CONSTRUCTOR
                    && self.function_flags(container) & 2 == 0
                {
                    let related = self.diagnostic_for_node(container, d::Did_you_mean_to_mark_this_function_as_async, &[]);
                    diagnostic.related.push(related);
                }
                self.add_diagnostic(diagnostic);
                has_error = true;
            }
        }
        if is_await && self.is_in_parameter_initializer_before_containing_function(node) {
            self.error(node, d::await_expressions_cannot_be_used_in_a_parameter_initializer, &[]);
            has_error = true;
        }
        has_error
    }

    pub(crate) fn check_async_function_return_type(&mut self, node: Node, type_node: Node, error_location: Node) {
        let return_type = self.get_type_from_type_node(type_node);
        if self.program.options.emit_script_target() < 2 {
            self.unported("async return types before ES2015");
        }
        if self.is_error_type(return_type) {
            return;
        }
        let promise = self.global_promise_type(true);
        let is_promise = promise != 0
            && self.object_flags(return_type) & crate::generated::flags::object_flags::REFERENCE != 0
            && self.get_target_type(return_type) == promise;
        if promise != 0 && !is_promise {
            let awaited = self.awaited_type_no_alias(return_type, None);
            let shown = if awaited != 0 { awaited } else { self.intrinsics.void };
            let text = self.type_to_string(shown);
            let message = d::The_return_type_of_an_async_function_or_method_must_be_the_global_Promise_T_type_Did_you_mean_to_write_Promise_0;
            if type_node == error_location {
                self.error(error_location, message, &[&text]);
            } else {
                let index = self.error(
                    error_location,
                    d::The_return_type_of_an_async_function_or_method_must_be_the_global_Promise_T_type,
                    &[],
                );
                let related = self.diagnostic_for_node(type_node, message, &[&text]);
                self.diagnostics[index].related.push(related);
            }
            return;
        }
        let _ = (node, F::Body);
        self.check_awaited_type(
            return_type,
            false,
            node,
            d::The_return_type_of_an_async_function_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
        );
    }
}
