//! Decorators: the signatures the runtime calls them with, resolving them and checking them.

use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::calls::Arg;
use super::data::*;
use super::Checker;
use crate::diagnostics::MessageChain;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn check_decorators(&mut self, node: Node) {
        if !self.elements(node, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR)
            || !self.node_can_be_decorated(node)
        {
            return;
        }
        let modifiers = self.elements(node, F::Modifiers);
        let Some(&first) = modifiers.iter().find(|&&m| self.kind(m) == k::DECORATOR) else { return };
        if self.program.options.experimental_decorators {
            self.check_external_emit_helpers(first);
            if self.program.options.emit_decorator_metadata {
                self.unported("decorator metadata references");
            }
        } else if self.program.options.emit_script_target() < 99 {
            self.check_external_emit_helpers(first);
        }
        for modifier in modifiers {
            if self.kind(modifier) == k::DECORATOR {
                self.check_decorator(modifier);
            }
        }
    }

    fn check_decorator(&mut self, node: Node) {
        self.check_grammar_decorator(node);
        let signature = self.get_resolved_signature(node);
        self.check_deprecated_signature(signature, node);
        let return_type = self.get_return_type_of_signature(signature);
        if self.flags(return_type) & tf::ANY != 0 {
            return;
        }
        let Some(decorator_signature) = self.decorator_call_signature(node) else { return };
        let Some(expected) = self.signatures[decorator_signature as usize].resolved_return_type else { return };
        let message = match self.kind(self.parent(node)) {
            k::PARAMETER => d::Decorator_function_return_type_is_0_but_is_expected_to_be_void_or_any,
            k::PROPERTY_DECLARATION if self.program.options.experimental_decorators => {
                d::Decorator_function_return_type_is_0_but_is_expected_to_be_void_or_any
            }
            _ => d::Decorator_function_return_type_0_is_not_assignable_to_type_1,
        };
        let expression = self.expression(node);
        self.check_type_assignable_to(return_type, expected, expression, Some(message));
    }

    fn check_grammar_decorator(&mut self, decorator: Node) -> bool {
        if self.has_parse_diagnostics(decorator.file) {
            return false;
        }
        let expression = self.expression(decorator);
        let mut node = expression;
        if self.kind(node) == k::PARENTHESIZED_EXPRESSION {
            return false;
        }
        let mut can_have_call = true;
        let mut error_node = Node::NONE;
        loop {
            match self.kind(node) {
                k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::NON_NULL_EXPRESSION => node = self.expression(node),
                k::CALL_EXPRESSION => {
                    if !can_have_call {
                        error_node = node;
                    }
                    let question = self.child(node, F::QuestionDotToken);
                    if question.is_some() {
                        error_node = question;
                    }
                    node = self.expression(node);
                    can_have_call = false;
                }
                k::PROPERTY_ACCESS_EXPRESSION => {
                    let question = self.child(node, F::QuestionDotToken);
                    if question.is_some() {
                        error_node = question;
                    }
                    node = self.expression(node);
                    can_have_call = false;
                }
                kind => {
                    if kind != k::IDENTIFIER {
                        error_node = node;
                    }
                    break;
                }
            }
        }
        if error_node.is_none() {
            return false;
        }
        let index = self.error(expression, d::Expression_must_be_enclosed_in_parentheses_to_be_used_as_a_decorator, &[]);
        let related = self.diagnostic_for_node(error_node, d::Invalid_syntax_in_decorator, &[]);
        self.diagnostics[index].related.push(related);
        true
    }

    pub(crate) fn resolve_decorator(&mut self, node: Node) -> SignatureId {
        let expression = self.expression(node);
        let function = self.check_expression(expression, 0);
        let apparent = self.get_apparent_type(function);
        if self.is_error_type(apparent) {
            return self.resolve_error_call(node);
        }
        let calls = self.get_signatures_of_type(apparent, false).to_vec();
        let constructs = self.get_signatures_of_type(apparent, true).len();
        if self.is_untyped_function_call(function, apparent, calls.len(), constructs) {
            return self.untyped_call(node);
        }
        let uncalled = !calls.is_empty()
            && calls.iter().all(|&s| {
                self.signatures[s as usize].min_argument_count == 0
                    && !self.has_rest_parameter_flag(s)
                    && self.signatures[s as usize].parameters.len() < self.decorator_argument_count(node, s)
            });
        if uncalled && self.kind(expression) != k::PARENTHESIZED_EXPRESSION {
            let source = &self.program.files[expression.file as usize].text;
            let start = rustaco_ts_syntax::chars::skip_trivia(source, self.pos(expression) as usize);
            let end = self.tree(expression).node(expression.id).end as usize;
            let text = source[start..end].to_vec();
            self.error(
                node,
                d::_0_accepts_too_few_arguments_to_be_used_as_a_decorator_here_Did_you_mean_to_call_it_first_and_write_0,
                &[&text],
            );
            return self.resolve_error_call(node);
        }
        let head = self.decorator_head_message(node);
        if calls.is_empty() {
            self.invocation_error(expression, apparent, false, None, Some(head));
            return self.resolve_error_call(node);
        }
        self.resolve_call(node, calls, 0, 0, Some(head))
    }

    fn decorator_head_message(&self, node: Node) -> Message {
        match self.kind(self.parent(node)) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                d::Unable_to_resolve_signature_of_class_decorator_when_called_as_an_expression
            }
            k::PARAMETER => d::Unable_to_resolve_signature_of_parameter_decorator_when_called_as_an_expression,
            k::PROPERTY_DECLARATION => d::Unable_to_resolve_signature_of_property_decorator_when_called_as_an_expression,
            _ => d::Unable_to_resolve_signature_of_method_decorator_when_called_as_an_expression,
        }
    }

    /// How many arguments the runtime passes a decorator that has `signature`.
    pub(crate) fn decorator_argument_count(&mut self, node: Node, signature: SignatureId) -> usize {
        if !self.program.options.experimental_decorators {
            return self.get_parameter_count(signature).clamp(1, 2);
        }
        let parent = self.parent(node);
        match self.kind(parent) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => 1,
            k::PROPERTY_DECLARATION => {
                if self.has_modifier(parent, mf::ACCESSOR) {
                    3
                } else {
                    2
                }
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                if self.signatures[signature as usize].parameters.len() <= 2 {
                    2
                } else {
                    3
                }
            }
            _ => 3,
        }
    }

    pub(crate) fn get_effective_decorator_arguments(&mut self, node: Node) -> Vec<Arg> {
        let expression = self.expression(node);
        let Some(signature) = self.decorator_call_signature(node) else { self.unported("decorator without a call signature") };
        let parameters = self.signatures[signature as usize].parameters.clone();
        parameters
            .iter()
            .map(|&parameter| {
                let type_ = self.get_type_of_symbol(parameter);
                Arg::Synthetic { at: expression, type_, spread: false, name: Node::NONE }
            })
            .collect()
    }

    pub(crate) fn get_contextual_type_for_decorator(&mut self, decorator: Node) -> Option<TypeId> {
        let signature = self.decorator_call_signature(decorator)?;
        Some(self.get_or_create_type_from_signature(signature))
    }

    fn decorator_call_signature(&mut self, decorator: Node) -> Option<SignatureId> {
        let parent = self.parent(decorator);
        if self.node_links(parent).decorator_signature.is_none() {
            self.node_links_mut(parent).decorator_signature = Some(self.any_signature);
            let signature = if self.program.options.experimental_decorators {
                self.legacy_decorator_signature(parent)
            } else {
                self.es_decorator_signature(parent)
            };
            if let Some(signature) = signature {
                self.node_links_mut(parent).decorator_signature = Some(signature);
            }
        }
        self.node_links(parent).decorator_signature.filter(|&s| s != self.any_signature)
    }

    /// A call signature the compiler makes up, not one a declaration writes.
    fn synthetic_signature(&mut self, this: SymbolId, parameters: Vec<SymbolId>, return_type: TypeId) -> SignatureId {
        let signature = self.create_signature(Signature {
            min_argument_count: parameters.len() as u32,
            this_parameter: this,
            parameters: parameters.into(),
            resolved_return_type: Some(return_type),
            resolved_type_predicate: Some(None),
            ..Default::default()
        });
        // Without a declaration the type would be taken for a constructor's.
        let members = self.empty_symbols;
        let t = self.create_anonymous_type(0, members, vec![signature].into(), empty_list(), empty_list());
        self.signatures[signature as usize].isolated_signature_type = t;
        signature
    }

    fn synthetic_parameter(&mut self, name: &str, t: TypeId) -> SymbolId {
        let name = self.atom(name);
        let symbol = self.create_symbol(sf::FUNCTION_SCOPED_VARIABLE, name);
        self.links_mut(symbol).type_ = Some(t);
        symbol
    }

    fn function_type_of(&mut self, this: Option<TypeId>, parameters: &[(&str, TypeId)], return_type: TypeId) -> TypeId {
        let this = this.map_or(0, |t| self.synthetic_parameter("this", t));
        let parameters = parameters.iter().map(|&(name, t)| self.synthetic_parameter(name, t)).collect();
        let signature = self.synthetic_signature(this, parameters, return_type);
        self.get_or_create_type_from_signature(signature)
    }

    fn global_type_of(&mut self, name: &str, arguments: Vec<TypeId>) -> TypeId {
        let target = self.get_global_type(name, arguments.len(), true);
        self.create_type_from_generic_global_type(target, arguments)
    }

    fn class_of_element(&mut self, node: Node) -> TypeId {
        let class = self.parent(node);
        let symbol = self.get_symbol_of_declaration(class);
        if self.has_modifier(node, mf::STATIC) {
            self.get_type_of_symbol(symbol)
        } else {
            self.get_declared_type_of_class_or_interface(symbol)
        }
    }

    fn class_element_key_type(&mut self, element: Node) -> TypeId {
        let name = self.name(element);
        match self.kind(name) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::NUMERIC_LITERAL | k::STRING_LITERAL => {
                let text = self.text(name);
                self.get_string_literal_type(text)
            }
            k::COMPUTED_PROPERTY_NAME => {
                let name_type = self.check_computed_property_name(name);
                if self.is_type_assignable_to_kind(name_type, tf::ES_SYMBOL_LIKE) {
                    name_type
                } else {
                    self.intrinsics.string
                }
            }
            _ => self.unported("unsupported property name"),
        }
    }

    fn type_of_declaration(&mut self, node: Node) -> TypeId {
        let symbol = self.get_symbol_of_declaration(node);
        self.get_type_of_symbol(symbol)
    }

    fn es_decorator_signature(&mut self, node: Node) -> Option<SignatureId> {
        let kind = self.kind(node);
        let (target, context, return_type) = match kind {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                let target = self.type_of_declaration(node);
                let context = self.global_type_of("ClassDecoratorContext", vec![target]);
                (target, context, target)
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION => {
                let class = self.parent(node);
                if !self.is_class_like(class) {
                    return None;
                }
                let value = if kind == k::METHOD_DECLARATION {
                    let signature = self.get_signature_from_declaration(node);
                    self.get_or_create_type_from_signature(signature)
                } else {
                    self.type_of_declaration(node)
                };
                let symbol = self.get_symbol_of_declaration(class);
                let this = if self.has_modifier(node, mf::STATIC) {
                    self.get_type_of_symbol(symbol)
                } else {
                    self.get_declared_type_of_class_or_interface(symbol)
                };
                let accessor = self.has_modifier(node, mf::ACCESSOR);
                let undefined = self.intrinsics.undefined;
                let void = self.intrinsics.void;
                let (target, return_type) = match kind {
                    k::METHOD_DECLARATION => (value, value),
                    k::GET_ACCESSOR => {
                        let getter = self.function_type_of(None, &[], value);
                        (getter, self.function_type_of(None, &[], value))
                    }
                    k::SET_ACCESSOR => {
                        let setter = self.function_type_of(None, &[("value", value)], void);
                        (setter, self.function_type_of(None, &[("value", value)], void))
                    }
                    _ if accessor => {
                        let target = self.global_type_of("ClassAccessorDecoratorTarget", vec![this, value]);
                        (target, self.global_type_of("ClassAccessorDecoratorResult", vec![this, value]))
                    }
                    _ => (undefined, self.function_type_of(Some(this), &[("value", value)], value)),
                };
                let context_name = match kind {
                    k::METHOD_DECLARATION => "ClassMethodDecoratorContext",
                    k::GET_ACCESSOR => "ClassGetterDecoratorContext",
                    k::SET_ACCESSOR => "ClassSetterDecoratorContext",
                    _ if accessor => "ClassAccessorDecoratorContext",
                    _ => "ClassFieldDecoratorContext",
                };
                let context = self.global_type_of(context_name, vec![this, value]);
                let override_type = self.decorator_context_override(node);
                (target, self.get_intersection_type(&[context, override_type]), return_type)
            }
            _ => return None,
        };
        let target = self.synthetic_parameter("target", target);
        let context = self.synthetic_parameter("context", context);
        let void = self.intrinsics.void;
        let return_type = self.get_union_type(&[return_type, void]);
        Some(self.synthetic_signature(0, vec![target, context], return_type))
    }

    /// The `name`, `private` and `static` a member's decorator context is narrowed to.
    fn decorator_context_override(&mut self, node: Node) -> TypeId {
        let name = self.name(node);
        let is_private = self.kind(name) == k::PRIVATE_IDENTIFIER;
        let is_static = self.has_modifier(node, mf::STATIC);
        let name_type = if is_private {
            let text = self.text(name);
            self.get_string_literal_type(text)
        } else {
            self.get_literal_type_from_property_name(name)
        };
        let key = (is_private, is_static, name_type);
        if let Some(&known) = self.decorator_context_overrides.get(&key) {
            return known;
        }
        let members = self.create_symbol_table();
        let truth = self.intrinsics.true_;
        let falsity = self.intrinsics.false_;
        for (name, t) in [
            ("name", name_type),
            ("private", if is_private { truth } else { falsity }),
            ("static", if is_static { truth } else { falsity }),
        ] {
            let atom = self.atom(name);
            let symbol = self.create_symbol(sf::PROPERTY, atom);
            self.links_mut(symbol).type_ = Some(t);
            self.table_set(members, atom, symbol);
        }
        let t = self.create_anonymous_type(0, members, empty_list(), empty_list(), empty_list());
        self.decorator_context_overrides.insert(key, t);
        t
    }

    fn legacy_decorator_signature(&mut self, node: Node) -> Option<SignatureId> {
        match self.kind(node) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                let target = self.type_of_declaration(node);
                let parameter = self.synthetic_parameter("target", target);
                let void = self.intrinsics.void;
                let return_type = self.get_union_type(&[target, void]);
                Some(self.synthetic_signature(0, vec![parameter], return_type))
            }
            k::PARAMETER => {
                let function = self.parent(node);
                let constructor = self.kind(function) == k::CONSTRUCTOR;
                if !constructor
                    && !(self.kind(function) == k::METHOD_DECLARATION
                        || self.kind(function) == k::SET_ACCESSOR && self.is_class_like(self.parent(function)))
                {
                    return None;
                }
                let parameters = self.elements(function, F::Parameters);
                let has_this = parameters.first().is_some_and(|&p| {
                    let name = self.name(p);
                    self.kind(name) == k::IDENTIFIER && self.text_u16(name) == "this".encode_utf16().collect::<Vec<_>>()
                });
                if has_this && parameters[0] == node {
                    return None;
                }
                let index = parameters.iter().position(|&p| p == node)? - usize::from(has_this);
                let (target, key) = if constructor {
                    let class = self.parent(function);
                    (self.type_of_declaration(class), self.intrinsics.undefined)
                } else {
                    (self.class_of_element(function), self.class_element_key_type(function))
                };
                let index_type = self.get_number_literal_type(index as f64);
                let parameters = vec![
                    self.synthetic_parameter("target", target),
                    self.synthetic_parameter("propertyKey", key),
                    self.synthetic_parameter("parameterIndex", index_type),
                ];
                let void = self.intrinsics.void;
                Some(self.synthetic_signature(0, parameters, void))
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION => {
                if !self.is_class_like(self.parent(node)) {
                    return None;
                }
                let property = self.kind(node) == k::PROPERTY_DECLARATION;
                let target = self.class_of_element(node);
                let target = self.synthetic_parameter("target", target);
                let key = self.class_element_key_type(node);
                let key = self.synthetic_parameter("propertyKey", key);
                let void = self.intrinsics.void;
                let value = self.type_of_declaration(node);
                let return_type =
                    if property { void } else { self.global_type_of("TypedPropertyDescriptor", vec![value]) };
                let mut parameters = vec![target, key];
                if !property || self.has_modifier(node, mf::ACCESSOR) {
                    let descriptor = self.global_type_of("TypedPropertyDescriptor", vec![value]);
                    parameters.push(self.synthetic_parameter("descriptor", descriptor));
                }
                let return_type = self.get_union_type(&[return_type, void]);
                Some(self.synthetic_signature(0, parameters, return_type))
            }
            _ => None,
        }
    }
}
