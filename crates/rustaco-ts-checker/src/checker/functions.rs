//! Function expressions, arrow functions and object literal methods, and the return types
//! inferred from function bodies.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::iteration::IterationKind;
use super::relations::Relation;
use super::Checker;
use crate::generated::flags::{
    check_mode, context_flags, inference_flags, object_flags as of, signature_flags as sg, type_flags as tf,
    union_reduction,
};

const ASYNC: u32 = 2;
const GENERATOR: u32 = 1;
const CONTEXT_CHECKED: u32 = 64;

impl<'p> Checker<'p> {
    pub(crate) fn check_function_expression_or_object_literal_method(&mut self, node: Node, mode: u32) -> TypeId {
        self.check_node_deferred(node);
        if self.kind(node) == k::FUNCTION_EXPRESSION {
            let name = self.name(node);
            self.check_collisions_for_declaration_name(node, name);
        }
        if mode & check_mode::SKIP_CONTEXT_SENSITIVE != 0 && self.is_context_sensitive(node) {
            if self.get_effective_return_type_node(node).is_none() && !self.has_context_sensitive_parameters(node) {
                if let Some(contextual) = self.get_contextual_signature(node) {
                    let returned = self.get_return_type_of_signature(contextual);
                    if self.could_contain_type_variables(returned) {
                        if let Some(t) = self.node_links(node).context_free_type {
                            return t;
                        }
                        let return_type = self.get_return_type_from_body(node, mode);
                        let signature = self.create_signature(Signature {
                            flags: sg::IS_NON_INFERRABLE,
                            resolved_return_type: Some(return_type),
                            ..Default::default()
                        });
                        let symbol = self.node_symbol(node);
                        let members = self.empty_symbols;
                        let t = self.create_anonymous_type(
                            symbol,
                            members,
                            vec![signature].into(),
                            empty_list(),
                            empty_list(),
                        );
                        self.ty_mut(t).object_flags |= of::NON_INFERRABLE_TYPE;
                        self.node_links_mut(node).context_free_type = Some(t);
                        return t;
                    }
                }
            }
            return self.intrinsics.any_function;
        }
        let grammar_error = self.check_grammar_function_like_declaration(node);
        if !grammar_error && self.kind(node) == k::FUNCTION_EXPRESSION {
            self.check_grammar_for_generator(node);
        }
        self.contextually_check_function_expression_or_method(node, mode);
        let symbol = self.get_symbol_of_declaration(node);
        self.get_type_of_symbol(symbol)
    }

    fn contextually_check_function_expression_or_method(&mut self, node: Node, mode: u32) {
        if self.node_links(node).flags & CONTEXT_CHECKED != 0 {
            return;
        }
        let contextual = self.get_contextual_signature(node);
        if self.node_links(node).flags & CONTEXT_CHECKED != 0 {
            return;
        }
        self.node_links_mut(node).flags |= CONTEXT_CHECKED;
        let symbol = self.get_symbol_of_declaration(node);
        let t = self.get_type_of_symbol(symbol);
        let Some(&signature) = self.get_signatures_of_type(t, false).first() else { return };
        if self.is_context_sensitive(node) {
            if let Some(contextual) = contextual {
                let context = self.get_inference_context(node);
                let mut instantiated = None;
                if mode & check_mode::INFERENTIAL != 0 {
                    self.infer_from_annotated_parameters_and_return(signature, contextual, context);
                    let rest = self.get_effective_rest_type(contextual);
                    if rest.is_some_and(|t| self.flags(t) & tf::TYPE_PARAMETER != 0) {
                        let mapper = self.inference_contexts[context as usize].non_fixing_mapper;
                        instantiated = Some(self.instantiate_signature(contextual, mapper, false));
                    }
                }
                let instantiated = match instantiated {
                    Some(s) => s,
                    None if context != 0 => {
                        let mapper = self.inference_contexts[context as usize].mapper;
                        self.instantiate_signature(contextual, mapper, false)
                    }
                    None => contextual,
                };
                self.assign_contextual_parameter_types(signature, instantiated);
            } else {
                self.assign_non_contextual_parameter_types(signature);
            }
        } else if let Some(contextual) = contextual {
            let parameters = self.parameters_of(node).len();
            if !self.has_list(node, F::TypeParameters)
                && self.signatures[contextual as usize].parameters.len() > parameters
                && mode & check_mode::INFERENTIAL != 0
            {
                let context = self.get_inference_context(node);
                self.infer_from_annotated_parameters_and_return(signature, contextual, context);
            }
        }
        if contextual.is_some()
            && self.get_return_type_from_annotation(node).is_none()
            && self.signatures[signature as usize].resolved_return_type.is_none()
        {
            let return_type = self.get_return_type_from_body(node, mode);
            let s = &mut self.signatures[signature as usize];
            if s.resolved_return_type.is_none() {
                s.resolved_return_type = Some(return_type);
            }
        }
        self.check_signature_declaration(node);
    }

    pub(crate) fn check_function_expression_or_object_literal_method_deferred(&mut self, node: Node) {
        let flags = self.function_flags(node);
        let annotated = self.get_return_type_from_annotation(node);
        self.check_all_code_paths_in_non_void_function_return_or_throw(node, annotated);
        let body = self.child(node, F::Body);
        if body.is_none() {
            return;
        }
        if self.get_effective_return_type_node(node).is_none() {
            let signature = self.get_signature_from_declaration(node);
            self.get_return_type_of_signature(signature);
        }
        if self.kind(body) == k::BLOCK {
            self.check_source_element(body);
        } else {
            let t = self.check_expression(body, 0);
            if let Some(annotated) = annotated {
                let unwrapped = self.unwrap_return_type(annotated, flags);
                if unwrapped != 0 {
                    self.check_return_expression(node, unwrapped, body, body, t, false);
                }
            }
        }
    }

    fn infer_from_annotated_parameters_and_return(
        &mut self,
        signature: SignatureId,
        contextual: SignatureId,
        context: u32,
    ) {
        if context == 0 {
            return;
        }
        let parameters = self.signatures[signature as usize].parameters.clone();
        let rest = usize::from(self.has_rest_parameter_flag(signature));
        for i in 0..parameters.len() - rest {
            let declaration = self.symbol(parameters[i]).value_declaration;
            let type_node = self.get_effective_type_annotation_node(declaration);
            if type_node.is_some() {
                let t = self.get_type_from_type_node(type_node);
                let optional = self.is_optional_declaration(declaration);
                let source = self.add_optionality(t, false, optional);
                let target = self.get_type_at_position(contextual, i);
                self.infer_types(context, source, target, 0, false);
            }
        }
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_some() {
            let type_node = self.get_effective_return_type_node(declaration);
            if type_node.is_some() {
                let source = self.get_type_from_type_node(type_node);
                let target = self.get_return_type_of_signature(contextual);
                self.infer_types(context, source, target, 0, false);
            }
        }
    }

    fn assign_contextual_parameter_types(&mut self, signature: SignatureId, context: SignatureId) {
        if self.signatures[context as usize].type_parameters.is_some() {
            if self.signatures[signature as usize].type_parameters.is_some() {
                return;
            }
            self.signatures[signature as usize].type_parameters =
                self.signatures[context as usize].type_parameters.clone();
        }
        let context_this = self.signatures[context as usize].this_parameter;
        if context_this != 0 {
            let parameter = self.signatures[signature as usize].this_parameter;
            let untyped = parameter == 0 || {
                let declaration = self.symbol(parameter).value_declaration;
                declaration.is_some() && self.type_node(declaration).is_none()
            };
            if untyped {
                if parameter == 0 {
                    let flags = self.symbol(context_this).flags;
                    let name = self.symbol(context_this).name;
                    let symbol = self.create_symbol_with(flags, name, 0);
                    let declarations = self.symbol(context_this).declarations.clone();
                    let parent = self.symbol(context_this).parent;
                    let value = self.symbol(context_this).value_declaration;
                    let s = self.sym(symbol);
                    s.declarations = declarations;
                    s.parent = parent;
                    s.value_declaration = value;
                    self.links_mut(symbol).target = context_this;
                    self.signatures[signature as usize].this_parameter = symbol;
                }
                let this = self.signatures[signature as usize].this_parameter;
                let t = self.get_type_of_symbol(context_this);
                self.assign_parameter_type(this, Some(t));
            }
        }
        let parameters = self.signatures[signature as usize].parameters.clone();
        let rest = self.has_rest_parameter_flag(signature);
        let length = parameters.len() - usize::from(rest);
        for i in 0..length {
            let parameter = parameters[i];
            let declaration = self.symbol(parameter).value_declaration;
            if self.get_effective_type_annotation_node(declaration).is_none() {
                let mut t = self.try_get_type_at_position(context, i);
                if let Some(expected) = t {
                    if self.initializer(declaration).is_some() {
                        let mut initializer = self.check_declaration_initializer(declaration, check_mode::NORMAL, None);
                        if !self.is_type_assignable_to(initializer, expected) {
                            initializer = self.widen_type_inferred_from_initializer(declaration, initializer);
                            if self.is_type_assignable_to(expected, initializer) {
                                t = Some(initializer);
                            }
                        }
                    }
                }
                self.assign_parameter_type(parameter, t);
            }
        }
        if rest {
            let parameter = parameters[parameters.len() - 1];
            let declaration = self.symbol(parameter).value_declaration;
            let untyped = if declaration.is_some() {
                self.get_effective_type_annotation_node(declaration).is_none()
            } else {
                self.get_check_flags(parameter) & crate::generated::flags::check_flags::DEFERRED_TYPE != 0
            };
            if untyped {
                let t = self.get_rest_type_at_position(context, length, false);
                self.assign_parameter_type(parameter, Some(t));
            }
        }
    }

    fn assign_non_contextual_parameter_types(&mut self, signature: SignatureId) {
        let this = self.signatures[signature as usize].this_parameter;
        if this != 0 {
            self.assign_parameter_type(this, None);
        }
        for &parameter in self.signatures[signature as usize].parameters.clone().iter() {
            self.assign_parameter_type(parameter, None);
        }
    }

    fn assign_parameter_type(&mut self, parameter: SymbolId, contextual: Option<TypeId>) {
        if self.links(parameter).type_.is_some() {
            return;
        }
        let declaration = self.symbol(parameter).value_declaration;
        let t = match contextual {
            Some(t) => t,
            None if declaration.is_some() => self.get_widened_type_for_variable_like_declaration(declaration, true),
            None => self.get_type_of_symbol(parameter),
        };
        let optional = declaration.is_some()
            && self.initializer(declaration).is_none()
            && self.is_optional_declaration(declaration);
        let t = self.add_optionality(t, false, optional);
        // Resolving the declaration may have settled the type already.
        if self.links(parameter).type_.is_none() {
            self.links_mut(parameter).type_ = Some(t);
        }
        if declaration.is_some() {
            let name = self.name(declaration);
            if self.kind(name) != k::IDENTIFIER {
                if self.links(parameter).type_ == Some(self.intrinsics.unknown) {
                    let from_pattern = self.get_type_from_binding_pattern(name, false, false);
                    self.links_mut(parameter).type_ = Some(from_pattern);
                }
                let t = self.links(parameter).type_.expect("the type of the parameter");
                self.assign_binding_element_types(name, t);
            }
        }
    }

    pub(crate) fn get_return_type_from_body(&mut self, func: Node, mode: u32) -> TypeId {
        let body = self.child(func, F::Body);
        if body.is_none() {
            return self.intrinsics.error;
        }
        let flags = self.function_flags(func);
        let is_async = flags & ASYNC != 0;
        let is_generator = flags & GENERATOR != 0;
        let mut fallback = self.intrinsics.void;
        let mut yield_type = 0;
        let mut next_type = 0;
        let return_type = if self.kind(body) != k::BLOCK {
            let t = self.check_expression_cached(body, mode & !check_mode::SKIP_GENERIC_FUNCTIONS);
            if is_async {
                let awaited = self.check_awaited_type(
                    t,
                    false,
                    func,
                    d::The_return_type_of_an_async_function_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
                );
                self.unwrap_awaited_type(awaited)
            } else {
                t
            }
        } else if is_generator {
            let types = self.check_and_aggregate_return_expression_types(func, mode);
            let returned = match types {
                None => {
                    fallback = self.intrinsics.never;
                    0
                }
                Some(types) if !types.is_empty() => self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0),
                Some(_) => 0,
            };
            let (yields, nexts) = self.check_and_aggregate_yield_operand_types(func, mode);
            if !yields.is_empty() {
                yield_type = self.get_union_type_ex(&yields, union_reduction::SUBTYPE, 0, None, 0);
            }
            if !nexts.is_empty() {
                next_type = self.get_intersection_type(&nexts);
            }
            returned
        } else {
            let Some(types) = self.check_and_aggregate_return_expression_types(func, mode) else {
                let never = self.intrinsics.never;
                return if is_async { self.create_promise_return_type(func, never) } else { never };
            };
            if types.is_empty() {
                let contextual = self.get_contextual_return_type(func, 0);
                let undefined = contextual.is_some_and(|t| {
                    let unwrapped = self.unwrap_return_type(t, flags);
                    let unwrapped = if unwrapped != 0 { unwrapped } else { self.intrinsics.void };
                    self.flags(unwrapped) & tf::UNDEFINED != 0
                });
                let t = if undefined { self.intrinsics.undefined } else { self.intrinsics.void };
                return if is_async { self.create_promise_return_type(func, t) } else { t };
            }
            self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0)
        };
        let mut return_type = return_type;
        if return_type != 0 || yield_type != 0 || next_type != 0 {
            if yield_type != 0 {
                self.report_errors_from_widening_kind(func, yield_type, Some(3));
            }
            if return_type != 0 {
                self.report_errors_from_widening_kind(func, return_type, Some(1));
            }
            if next_type != 0 {
                self.report_errors_from_widening_kind(func, next_type, Some(2));
            }
            if [return_type, yield_type, next_type].iter().any(|&t| t != 0 && self.flags(t) & tf::UNIT != 0) {
                let signature = self.get_contextual_signature_for_function_like_declaration(func);
                let contextual = match signature {
                    Some(signature) if signature == self.get_signature_from_declaration(func) => {
                        (!is_generator && return_type != 0).then_some(return_type)
                    }
                    Some(signature) => {
                        let returned = self.get_return_type_of_signature(signature);
                        Some(self.instantiate_contextual_type(Some(returned), func, 0).unwrap_or(returned))
                    }
                    None => None,
                };
                if is_generator {
                    yield_type = self.widen_literal_for_contextual_iteration(yield_type, contextual, IterationKind::Yield, is_async);
                    return_type = self.widen_literal_for_contextual_iteration(return_type, contextual, IterationKind::Return, is_async);
                    next_type = self.widen_literal_for_contextual_iteration(next_type, contextual, IterationKind::Next, is_async);
                } else {
                    let contextual = if is_async {
                        contextual.and_then(|t| self.get_promised_type_of_promise(t, Node::NONE))
                    } else {
                        contextual
                    };
                    return_type = self.get_widened_literal_like_type_for_contextual_type(return_type, contextual);
                }
            }
            if yield_type != 0 {
                yield_type = self.get_widened_type(yield_type);
            }
            if return_type != 0 {
                return_type = self.get_widened_type(return_type);
            }
            if next_type != 0 {
                next_type = self.get_widened_type(next_type);
            }
        }
        let result = if return_type != 0 { return_type } else { fallback };
        if is_generator {
            let never = self.intrinsics.never;
            if next_type == 0 {
                next_type = self
                    .get_contextual_iteration_type(IterationKind::Next, func)
                    .unwrap_or(self.intrinsics.unknown);
            }
            self.create_generator_type(if yield_type != 0 { yield_type } else { never }, result, next_type, is_async)
        } else if is_async {
            self.create_promise_type(result)
        } else {
            result
        }
    }

    fn get_contextual_signature_for_function_like_declaration(&mut self, node: Node) -> Option<SignatureId> {
        let kind = self.kind(node);
        let object_literal_method = kind == k::METHOD_DECLARATION && {
            let parent = self.parent(node);
            self.kind(parent) == k::OBJECT_LITERAL_EXPRESSION
        };
        if matches!(kind, k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) || object_literal_method {
            self.get_contextual_signature(node)
        } else {
            None
        }
    }

    pub(crate) fn should_report_errors_from_widening_with_contextual_signature(
        &mut self,
        declaration: Node,
        widening_kind: u32,
    ) -> bool {
        let Some(signature) = self.get_contextual_signature_for_function_like_declaration(declaration) else {
            return true;
        };
        let return_type = self.get_return_type_of_signature(signature);
        let flags = self.function_flags(declaration);
        let is_async = flags & ASYNC != 0;
        match widening_kind {
            1 => {
                let mut returned = return_type;
                if flags & GENERATOR != 0 {
                    returned = self
                        .get_iteration_type_of_generator_function_return_type(IterationKind::Return, returned, is_async)
                        .unwrap_or(returned);
                } else if is_async {
                    let awaited = self.awaited_type_no_alias(returned, None);
                    if awaited != 0 {
                        returned = awaited;
                    }
                }
                self.is_generic_type(returned)
            }
            3 => self
                .get_iteration_type_of_generator_function_return_type(IterationKind::Yield, return_type, is_async)
                .is_some_and(|t| self.is_generic_type(t)),
            2 => self
                .get_iteration_type_of_generator_function_return_type(IterationKind::Next, return_type, is_async)
                .is_some_and(|t| self.is_generic_type(t)),
            _ => false,
        }
    }

    pub(crate) fn instantiate_contextual_generic_function(&mut self, node: Node, t: TypeId, mode: u32) -> TypeId {
        if mode & (check_mode::INFERENTIAL | check_mode::SKIP_GENERIC_FUNCTIONS) == 0 {
            return t;
        }
        let call = self.get_single_signature(t, false, true);
        let construct = self.get_single_signature(t, true, true);
        let Some(signature) = call.or(construct) else { return t };
        if self.signatures[signature as usize].type_parameters.is_none() {
            return t;
        }
        let Some(contextual) = self.get_apparent_type_of_contextual_type(node, context_flags::NONE) else {
            return t;
        };
        let contextual = self.get_non_nullable_type(contextual);
        let Some(contextual_signature) = self.get_single_signature(contextual, call.is_none(), false) else {
            return t;
        };
        if self.signatures[contextual_signature as usize].type_parameters.is_some() {
            return t;
        }
        let context = self.get_inference_context(node);
        if mode & check_mode::SKIP_GENERIC_FUNCTIONS != 0 {
            if mode & check_mode::INFERENTIAL != 0 && context != 0 {
                self.inference_contexts[context as usize].flags |= inference_flags::SKIPPED_GENERIC_FUNCTION;
            }
            return self.intrinsics.any_function;
        }
        if context == 0 {
            return t;
        }
        let outer = self.inference_contexts[context as usize].signature;
        if outer != 0 {
            let returned = self.get_return_type_of_signature(outer);
            let returned_signature = self
                .get_single_signature(returned, false, false)
                .or_else(|| self.get_single_signature(returned, true, false));
            if returned_signature.is_some_and(|s| self.signatures[s as usize].type_parameters.is_none())
                && !self.inference_contexts[context as usize]
                    .inferences
                    .iter()
                    .all(|i| i.candidates.is_some() || i.contra_candidates.is_some())
            {
                self.unported("higher order function type inference");
            }
        }
        let instantiated = self.instantiate_signature_in_context_of_ex(
            signature,
            contextual_signature,
            context,
            Relation::Assignable,
        );
        self.get_or_create_type_from_signature(instantiated)
    }

    pub(crate) fn get_or_create_type_from_signature(&mut self, signature: SignatureId) -> TypeId {
        let cached = self.signatures[signature as usize].isolated_signature_type;
        if cached != 0 {
            return cached;
        }
        let declaration = self.signatures[signature as usize].declaration;
        let constructor = declaration.is_none()
            || matches!(self.kind(declaration), k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CONSTRUCTOR_TYPE);
        let symbol = if declaration.is_some() { self.node_symbol(declaration) } else { 0 };
        let calls: List<SignatureId> = if constructor { empty_list() } else { vec![signature].into() };
        let constructs: List<SignatureId> = if constructor { vec![signature].into() } else { empty_list() };
        let members = self.empty_symbols;
        let t = self.create_anonymous_type(symbol, members, calls, constructs, empty_list());
        self.ty_mut(t).object_flags |= of::SINGLE_SIGNATURE_TYPE;
        self.signatures[signature as usize].isolated_signature_type = t;
        t
    }

    /// `None` where the function never returns.
    fn widen_literal_for_contextual_iteration(
        &mut self,
        t: TypeId,
        contextual_return: Option<TypeId>,
        kind: IterationKind,
        is_async: bool,
    ) -> TypeId {
        if t == 0 || self.flags(t) & tf::UNIT == 0 {
            return t;
        }
        let contextual =
            contextual_return.and_then(|c| self.get_iteration_type_of_generator_function_return_type(kind, c, is_async));
        self.get_widened_literal_like_type_for_contextual_type(t, contextual)
    }

    /// The function's `yield` expressions, in the order they are checked in.
    fn yield_expressions(&self, body: Node) -> Vec<Node> {
        let mut result = Vec::new();
        let mut stack = vec![body];
        while let Some(node) = stack.pop() {
            let kind = self.kind(node);
            if kind == k::YIELD_EXPRESSION {
                result.push(node);
                let operand = self.expression(node);
                if operand.is_some() {
                    stack.push(operand);
                }
                continue;
            }
            if matches!(
                kind,
                k::ENUM_DECLARATION | k::INTERFACE_DECLARATION | k::MODULE_DECLARATION | k::TYPE_ALIAS_DECLARATION
            ) {
                continue;
            }
            if rustaco_ts_syntax::utilities::is_function_like_declaration_kind(kind) {
                let name = self.name(node);
                if name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                    stack.push(self.expression(name));
                }
                continue;
            }
            if rustaco_ts_syntax::utilities::is_part_of_type_node(self.tree(node), node.id) {
                continue;
            }
            let mut children = Vec::new();
            self.tree(node).for_each_child(node.id, &mut |c| {
                children.push(c);
                false
            });
            for child in children.into_iter().rev() {
                stack.push(self.at(node, child));
            }
        }
        result
    }

    fn check_and_aggregate_yield_operand_types(&mut self, func: Node, mode: u32) -> (Vec<TypeId>, Vec<TypeId>) {
        let is_async = self.function_flags(func) & ASYNC != 0;
        let mut yields: Vec<TypeId> = Vec::new();
        let mut nexts: Vec<TypeId> = Vec::new();
        let body = self.child(func, F::Body);
        for node in self.yield_expressions(body) {
            let operand = self.expression(node);
            let operand_type = if operand.is_some() {
                self.check_expression(operand, mode)
            } else {
                self.intrinsics.undefined_widening
            };
            let any = self.intrinsics.any;
            let yielded = self.get_yielded_type_of_yield_expression(node, operand_type, any, is_async);
            if yielded != 0 && !yields.contains(&yielded) {
                yields.push(yielded);
            }
            let next = if self.child(node, F::AsteriskToken).is_some() {
                let use_ = if is_async { 19 } else { 17 };
                self.get_iteration_types_of_iterable(operand_type, use_, operand).map(|t| t.next_type)
            } else {
                self.get_contextual_type(node, 0)
            };
            if let Some(next) = next {
                if !nexts.contains(&next) {
                    nexts.push(next);
                }
            }
        }
        (yields, nexts)
    }

    fn check_and_aggregate_return_expression_types(&mut self, func: Node, mode: u32) -> Option<Vec<TypeId>> {
        let flags = self.function_flags(func);
        let mut types: Vec<TypeId> = Vec::new();
        let mut with_no_expression = self.function_has_implicit_return(func);
        let mut of_type_never = false;
        let body = self.child(func, F::Body);
        for statement in self.return_statements(body) {
            let expression = self.expression(statement);
            if expression.is_none() {
                with_no_expression = true;
                continue;
            }
            let mut expression = self.skip_parentheses(expression);
            if flags & ASYNC != 0 && self.kind(expression) == k::AWAIT_EXPRESSION {
                let inner = self.expression(expression);
                expression = self.skip_parentheses(inner);
            }
            if self.kind(expression) == k::CALL_EXPRESSION {
                let callee = self.expression(expression);
                let symbol = self.node_symbol(func);
                if self.kind(callee) == k::IDENTIFIER && symbol != 0 {
                    let callee_type = self.check_expression_cached(callee, 0);
                    let merged = self.get_merged_symbol(symbol);
                    if self.ty(callee_type).symbol == merged {
                        let value = self.symbol(symbol).value_declaration;
                        let is_expression = value.is_some()
                            && matches!(self.kind(value), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION);
                        if !is_expression || self.is_constant_reference(callee) {
                            of_type_never = true;
                            continue;
                        }
                    }
                }
            }
            let mut t = self.check_expression_cached(expression, mode & !check_mode::SKIP_GENERIC_FUNCTIONS);
            if flags & ASYNC != 0 {
                let awaited = self.check_awaited_type(
                    t,
                    false,
                    func,
                    d::The_return_type_of_an_async_function_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
                );
                t = self.unwrap_awaited_type(awaited);
            }
            if self.flags(t) & tf::NEVER != 0 {
                of_type_never = true;
            }
            if !types.contains(&t) {
                types.push(t);
            }
        }
        let may_return_never = match self.kind(func) {
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => true,
            k::METHOD_DECLARATION => {
                let parent = self.parent(func);
                self.kind(parent) == k::OBJECT_LITERAL_EXPRESSION
            }
            _ => false,
        };
        if types.is_empty() && !with_no_expression && (of_type_never || may_return_never) {
            return None;
        }
        if self.program.options.strict_null_checks() && !types.is_empty() && with_no_expression {
            let undefined = self.intrinsics.undefined;
            if !types.contains(&undefined) {
                types.push(undefined);
            }
        }
        Some(types)
    }
}
