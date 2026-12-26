//! Contextual typing: the type an expression is expected to have where it stands.

use super::calls::Arg;
use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use rustaco_ts_syntax::ast::Atom;

use super::data::*;
use super::iteration::IterationKind;
use super::Checker;
use crate::generated::flags::check_mode;
use crate::generated::flags::object_flags as of;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

/// `ContextFlags`.
pub(crate) mod context_flags {
    pub const SIGNATURE: u32 = 1;
    pub const NO_CONSTRAINTS: u32 = 2;
    pub const SKIP_BINDING_PATTERNS: u32 = 8;
}

/// The value a property is discriminated by.
#[derive(Clone, Copy)]
pub(crate) enum Discriminator {
    Value(Node),
    /// An attribute without an initializer.
    True,
    /// An optional discriminant the literal leaves out.
    Missing,
}

impl<'p> Checker<'p> {
    pub(crate) fn push_contextual_type(&mut self, node: Node, t: TypeId, is_cache: bool) {
        self.push_contextual_type_opt(node, Some(t), is_cache);
    }

    fn push_contextual_type_opt(&mut self, node: Node, t: Option<TypeId>, is_cache: bool) {
        self.contextual_types.push((node, t, is_cache));
    }

    pub(crate) fn push_cached_contextual_type(&mut self, node: Node) {
        let t = self.get_contextual_type(node, 0);
        self.push_contextual_type_opt(node, t, true);
    }

    pub(crate) fn pop_contextual_type(&mut self) {
        self.contextual_types.pop();
    }

    pub(crate) fn find_contextual_node(&self, node: Node, include_caches: bool) -> Option<usize> {
        self.contextual_types.iter().rposition(|&(n, _, cache)| n == node && (include_caches || !cache))
    }

    pub(crate) fn get_contextual_type(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        if self.node_flags(node) & node_flags::IN_WITH_STATEMENT != 0 {
            return None;
        }
        if let Some(index) = self.find_contextual_node(node, flags == 0) {
            return self.contextual_types[index].1;
        }
        let parent = self.parent(node);
        match self.kind(parent) {
            k::VARIABLE_DECLARATION | k::PARAMETER | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::BINDING_ELEMENT => {
                self.get_contextual_type_for_initializer_expression(node, flags)
            }
            k::ARROW_FUNCTION | k::RETURN_STATEMENT => self.get_contextual_type_for_return_expression(node, flags),
            k::YIELD_EXPRESSION => self.get_contextual_type_for_yield_operand(parent, flags),
            k::AWAIT_EXPRESSION => {
                let contextual = self.get_contextual_type(parent, flags)?;
                let awaited = self.awaited_type_no_alias(contextual, None);
                if awaited == 0 {
                    return None;
                }
                let like = self.create_promise_like_type(awaited);
                Some(self.get_union_type(&[awaited, like]))
            }
            k::CALL_EXPRESSION | k::NEW_EXPRESSION => self.get_contextual_type_for_argument(parent, node),
            k::DECORATOR => self.get_contextual_type_for_decorator(parent),
            k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION => {
                let type_node = self.type_node(parent);
                if self.is_const_type_reference(type_node) {
                    self.get_contextual_type(parent, flags)
                } else {
                    Some(self.get_type_from_type_node(type_node))
                }
            }
            k::BINARY_EXPRESSION => self.get_contextual_type_for_binary_operand(node, flags),
            k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => self.get_contextual_type_for_object_literal_element(parent, flags),
            k::SPREAD_ASSIGNMENT => {
                let object = self.parent(parent);
                self.get_contextual_type(object, flags)
            }
            k::ARRAY_LITERAL_EXPRESSION => {
                let array = parent;
                let t = self.get_apparent_type_of_contextual_type(array, flags);
                let elements = self.elements(array, F::Elements);
                let index = elements.iter().position(|&e| e == node).map_or(-1, |i| i as isize);
                let mut first_spread = None;
                let mut last_spread = None;
                for (i, &e) in elements.iter().enumerate() {
                    if self.kind(e) == k::SPREAD_ELEMENT {
                        first_spread.get_or_insert(i);
                        last_spread = Some(i);
                    }
                }
                self.get_contextual_type_for_element_expression(t, index, Some(elements.len()), first_spread, last_spread)
            }
            k::CONDITIONAL_EXPRESSION => {
                let when_true = self.child(parent, F::WhenTrue);
                let when_false = self.child(parent, F::WhenFalse);
                if node == when_true || node == when_false {
                    self.get_contextual_type(parent, flags)
                } else {
                    None
                }
            }
            k::TEMPLATE_SPAN => {
                let template = self.parent(parent);
                if self.kind(self.parent(template)) == k::TAGGED_TEMPLATE_EXPRESSION {
                    let tagged = self.parent(template);
                    self.get_contextual_type_for_argument(tagged, node)
                } else {
                    None
                }
            }
            k::PARENTHESIZED_EXPRESSION => {
                if self.is_in_js_file(parent) && !self.js_docs(parent).is_empty() {
                    self.unported("JSDoc casts");
                }
                self.get_contextual_type(parent, flags)
            }
            k::NON_NULL_EXPRESSION => self.get_contextual_type(parent, flags),
            k::SATISFIES_EXPRESSION => {
                let type_node = self.type_node(parent);
                Some(self.get_type_from_type_node(type_node))
            }
            k::EXPORT_ASSIGNMENT => self.try_get_type_from_effective_type_node(parent),
            k::JSX_EXPRESSION => self.contextual_type_for_jsx_expression(parent, flags),
            k::JSX_ATTRIBUTE | k::JSX_SPREAD_ATTRIBUTE => self.contextual_type_for_jsx_attribute(parent, flags),
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => self.contextual_jsx_attributes_type(parent, flags),
            k::IMPORT_ATTRIBUTE => self.unported("contextual type of an import attribute"),
            _ => None,
        }
    }

    fn get_contextual_type_for_initializer_expression(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let declaration = self.parent(node);
        if self.initializer(declaration) == node {
            if let Some(t) = self.get_contextual_type_for_variable_like_declaration(declaration, flags) {
                return Some(t);
            }
            let name = self.name(declaration);
            if flags & context_flags::SKIP_BINDING_PATTERNS == 0
                && u::is_binding_pattern(self.tree(name), name.id)
                && !self.elements(name, F::Elements).is_empty()
            {
                return Some(self.get_type_from_binding_pattern(name, true, false));
            }
        }
        None
    }

    pub(crate) fn get_contextual_type_for_variable_like_declaration(&mut self, declaration: Node, flags: u32) -> Option<TypeId> {
        let type_node = self.get_effective_type_annotation_node(declaration);
        if type_node.is_some() {
            return Some(self.get_type_from_type_node(type_node));
        }
        match self.kind(declaration) {
            k::PARAMETER => self.get_contextually_typed_parameter_type(declaration),
            k::BINDING_ELEMENT => self.get_contextual_type_for_binding_element(declaration, flags),
            k::PROPERTY_DECLARATION => {
                if u::is_static(self.tree(declaration), declaration.id) {
                    let class = self.parent(declaration);
                    if self.kind(class) == k::CLASS_EXPRESSION {
                        let t = self.get_contextual_type(class, flags)?;
                        let symbol = self.get_symbol_of_declaration(declaration);
                        let name = self.symbol(symbol).name;
                        return self.get_type_of_property_of_contextual_type(t, name, None);
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn get_contextually_typed_parameter_type(&mut self, parameter: Node) -> Option<TypeId> {
        let func = self.parent(parameter);
        if !self.is_context_sensitive_function_or_object_literal_method(func) {
            return None;
        }
        let iife = self.immediately_invoked_function_expression(func);
        if iife.is_some() {
            let arguments = self.get_effective_call_arguments(iife);
            let index = self.parameters_of(func).iter().position(|&p| p == parameter).unwrap_or(0);
            if self.child(parameter, F::DotDotDotToken).is_some() {
                let any = self.intrinsics.any;
                return Some(self.get_spread_argument_type(&arguments, index, any, 0, 0));
            }
            let cached = self.node_links(iife).resolved_signature;
            self.node_links_mut(iife).resolved_signature = Some(self.any_signature);
            let t = match arguments.get(index) {
                Some(&argument) => {
                    let t = match argument {
                        Arg::Node(n) => self.check_expression(n, 0),
                        Arg::Synthetic { type_, .. } => type_,
                    };
                    Some(self.get_widened_literal_type(t))
                }
                None if self.initializer(parameter).is_some() => None,
                None => Some(self.intrinsics.undefined_widening),
            };
            self.node_links_mut(iife).resolved_signature = cached;
            return t;
        }
        let signature = self.get_contextual_signature(func)?;
        let parameters = self.parameters_of(func);
        let this = usize::from(parameters.first().is_some_and(|&p| self.is_this_parameter(p)));
        let index = parameters.iter().position(|&p| p == parameter).unwrap_or(0) - this;
        if self.child(parameter, F::DotDotDotToken).is_some() && parameters.last() == Some(&parameter) {
            Some(self.get_rest_type_at_position(signature, index, false))
        } else {
            self.try_get_type_at_position(signature, index)
        }
    }

    fn immediately_invoked_function_expression(&self, func: Node) -> Node {
        if !matches!(self.kind(func), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
            return Node::NONE;
        }
        let mut previous = func;
        let mut parent = self.parent(func);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            previous = parent;
            parent = self.parent(parent);
        }
        if self.kind(parent) == k::CALL_EXPRESSION && self.expression(parent) == previous {
            parent
        } else {
            Node::NONE
        }
    }


    fn get_contextual_type_for_return_expression(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let func = u::containing_function(self.tree(node), node.id);
        if func == 0 {
            return None;
        }
        let func = self.at(node, func);
        let mut contextual = self.get_contextual_return_type(func, flags)?;
        let function_flags = self.function_flags(func);
        let is_async = function_flags & 2 != 0;
        if function_flags & 1 != 0 {
            if self.flags(contextual) & tf::UNION != 0 {
                contextual = self.filter_type(contextual, |c, t| {
                    c.get_iteration_type_of_generator_function_return_type(IterationKind::Return, t, is_async).is_some()
                });
            }
            contextual = self.get_iteration_type_of_generator_function_return_type(IterationKind::Return, contextual, is_async)?;
        }
        if is_async {
            let awaited = self.map_type(contextual, |c, t| c.awaited_type_no_alias(t, None));
            if awaited == 0 {
                return None;
            }
            let like = self.create_promise_like_type(awaited);
            return Some(self.get_union_type(&[awaited, like]));
        }
        Some(contextual)
    }

    pub(crate) fn get_contextual_return_type(&mut self, func: Node, flags: u32) -> Option<TypeId> {
        if let Some(t) = self.get_return_type_from_annotation(func) {
            return Some(t);
        }
        let kind = self.kind(func);
        let signature = if matches!(kind, k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            || kind == k::METHOD_DECLARATION && self.kind(self.parent(func)) == k::OBJECT_LITERAL_EXPRESSION
        {
            self.get_contextual_signature(func)
        } else {
            None
        };
        if let Some(signature) = signature {
            if !self.is_resolving_return_type_of_signature(signature) {
                let return_type = self.get_return_type_of_signature(signature);
                let flags = self.function_flags(func);
                if flags & 1 != 0 {
                    return Some(self.filter_type(return_type, |c, t| {
                        c.flags(t) & (tf::ANY_OR_UNKNOWN | tf::VOID | tf::INSTANTIABLE_NON_PRIMITIVE) != 0
                            || c.check_generator_instantiation_assignability_to_return_type(t, flags, Node::NONE)
                    }));
                }
                if flags & 2 != 0 {
                    return Some(self.filter_type(return_type, |c, t| {
                        c.flags(t) & (tf::ANY_OR_UNKNOWN | tf::VOID | tf::INSTANTIABLE_NON_PRIMITIVE) != 0
                            || c.get_awaited_type_of_promise(t).is_some()
                    }));
                }
                return Some(return_type);
            }
        }
        let iife = self.immediately_invoked_function_expression(func);
        if iife.is_some() {
            return self.get_contextual_type(iife, flags);
        }
        None
    }

    fn get_contextual_type_for_argument(&mut self, call: Node, argument: Node) -> Option<TypeId> {
        if self.kind(call) == k::CALL_EXPRESSION && self.kind(self.expression(call)) == k::IMPORT_KEYWORD {
            let index = self.elements(call, F::Arguments).iter().position(|&a| a == argument)?;
            return Some(match index {
                0 => self.intrinsics.string,
                1 => self.get_global_type("ImportCallOptions", 0, false),
                _ => self.intrinsics.any,
            });
        }
        let index = self.effective_argument_index(call, argument)?;
        // While the call is being resolved its arguments have the resolving signature.
        let resolving = self.resolving_signature;
        let signature = if self.node_links(call).resolved_signature == Some(resolving) {
            resolving
        } else {
            self.get_resolved_signature(call)
        };
        let parameters = self.signatures[signature as usize].parameters.clone();
        if parameters.is_empty() {
            return Some(self.get_type_at_position(signature, index));
        }
        let rest = parameters.len() - 1;
        if self.has_rest_parameter_flag(signature) && index >= rest {
            let array = self.get_type_of_symbol(parameters[rest]);
            let number = self.get_number_literal_type((index - rest) as f64);
            Some(self.get_indexed_access_type(array, number))
        } else {
            Some(self.get_type_at_position(signature, index))
        }
    }

    fn get_contextual_type_for_binary_operand(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let binary = self.parent(node);
        let left = self.child(binary, F::Left);
        let right = self.child(binary, F::Right);
        match self.operator(binary) {
            k::EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN => {
                if node == right {
                    self.get_contextual_type_for_assignment(binary)
                } else {
                    None
                }
            }
            k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN => {
                let t = self.get_contextual_type(binary, flags);
                let pattern = t.is_some_and(|t| self.has_pattern(t));
                if node == right && (pattern || t.is_none()) {
                    Some(self.get_type_of_expression(left))
                } else {
                    t
                }
            }
            k::AMPERSAND_AMPERSAND_TOKEN | k::COMMA_TOKEN => {
                if node == right {
                    self.get_contextual_type(binary, flags)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Whether a type was made from a destructuring pattern.
    pub(crate) fn has_pattern(&self, t: TypeId) -> bool {
        self.object_flags(t) & of::OBJECT_LITERAL_PATTERN_WITH_COMPUTED_PROPERTIES != 0 || self.binding_pattern_types.contains_key(&t)
    }

    fn get_contextual_type_for_assignment(&mut self, binary: Node) -> Option<TypeId> {
        if self.is_in_js_file(binary) {
            self.unported("contextual types of JavaScript assignment declarations");
        }
        let left = self.child(binary, F::Left);
        let symbol = self.get_symbol_for_expression(left);
        if symbol != 0 {
            let declaration = self.symbol(symbol).value_declaration;
            if declaration.is_some() && matches!(self.kind(declaration), k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE) {
                let annotation = self.get_effective_type_annotation_node(declaration);
                if annotation.is_some() {
                    let t = self.get_type_from_type_node(annotation);
                    let mapper = self.links(symbol).mapper;
                    return Some(self.instantiate_type(t, mapper));
                }
                if self.kind(declaration) == k::PROPERTY_DECLARATION && self.initializer(declaration).is_some() {
                    return Some(self.get_type_of_expression(left));
                }
                return None;
            }
        }
        Some(self.get_type_of_expression(left))
    }

    fn get_symbol_for_expression(&mut self, e: Node) -> SymbolId {
        match self.kind(e) {
            k::IDENTIFIER => self.get_resolved_symbol(e),
            k::PROPERTY_ACCESS_EXPRESSION => {
                let expression = self.expression(e);
                let left = self.get_type_of_expression(expression);
                let name = self.name(e);
                if self.kind(name) == k::PRIVATE_IDENTIFIER {
                    let lexical = self.lookup_symbol_for_private_identifier(name);
                    if lexical == 0 {
                        return 0;
                    }
                    let member = self.symbol(lexical).name;
                    return self.get_property_of_type(left, member);
                }
                let text = self.text(name);
                self.get_property_of_type(left, text)
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let argument = self.child(e, F::ArgumentExpression);
                let t = self.check_expression_cached(argument, 0);
                if !self.is_type_usable_as_property_name(t) {
                    return 0;
                }
                let expression = self.expression(e);
                let left = self.get_type_of_expression(expression);
                let name = self.get_property_name_from_type(t);
                self.get_property_of_type(left, name)
            }
            _ => 0,
        }
    }

    pub(crate) fn get_contextual_type_for_object_literal_element(&mut self, element: Node, flags: u32) -> Option<TypeId> {
        let object = self.parent(element);
        if self.kind(element) == k::PROPERTY_ASSIGNMENT {
            if let Some(t) = self.get_contextual_type_for_variable_like_declaration(element, flags) {
                return Some(t);
            }
        }
        let t = self.get_apparent_type_of_contextual_type(object, flags)?;
        if self.has_bindable_name(element) {
            let symbol = self.get_symbol_of_declaration(element);
            let name = self.symbol(symbol).name;
            let name_type = self.links(symbol).name_type;
            return self.get_type_of_property_of_contextual_type(t, name, name_type);
        }
        if u::has_dynamic_name(self.tree(element), element.id) {
            let name = self.name_of_declaration(element);
            if name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                let expression = self.expression(name);
                let expr_type = self.check_expression(expression, 0);
                if self.is_type_usable_as_property_name(expr_type) {
                    let property = self.get_property_name_from_type(expr_type);
                    if let Some(found) = self.get_type_of_property_of_contextual_type(t, property, None) {
                        return Some(found);
                    }
                }
            }
        }
        let name = self.name(element);
        if name.is_some() {
            let name_type = self.get_literal_type_from_property_name(name);
            let mapped = self.map_type_worker(
                t,
                &mut |c, t| {
                    let infos = c.index_infos_of_structured_type(t);
                    c.find_applicable_index_info(&infos, name_type).map_or(0, |i| c.index_infos[i as usize].type_)
                },
                true,
            );
            return (mapped != 0).then_some(mapped);
        }
        None
    }

    pub(crate) fn index_infos_of_structured_type(&mut self, t: TypeId) -> List<IndexInfoId> {
        if self.flags(t) & tf::STRUCTURED_TYPE != 0 {
            self.resolve_structured_type_members(t).index_infos.clone()
        } else {
            empty_list()
        }
    }

    pub(crate) fn get_contextual_type_for_element_expression(
        &mut self,
        t: Option<TypeId>,
        index: isize,
        length: Option<usize>,
        first_spread: Option<usize>,
        last_spread: Option<usize>,
    ) -> Option<TypeId> {
        let t = t?;
        let mapped = self.map_type_worker(
            t,
            &mut |c, t| {
                if c.is_tuple_type(t) {
                    let target = c.object(t).target;
                    let fixed = c.object(target).fixed_length as isize;
                    if first_spread.is_none_or(|f| index < f as isize) && index < fixed {
                        let flags = c.object(target).element_flags.as_ref().map_or(0, |f| f[index as usize]);
                        let argument = c.get_type_arguments(t)[index as usize];
                        return c.remove_missing_type(argument, flags & 2 != 0);
                    }
                    let offset = match length {
                        Some(length) if last_spread.is_none_or(|l| index > l as isize) => length as isize - index,
                        _ => 0,
                    };
                    let fixed_end = if offset > 0 && c.tuple_combined_flags(t) & 12 != 0 { c.get_end_element_count(target, 3) as isize } else { 0 };
                    if offset > 0 && offset <= fixed_end {
                        let arity = c.get_type_reference_arity(t);
                        return c.get_type_arguments(t)[arity - offset as usize];
                    }
                    let from = match first_spread {
                        Some(f) => (fixed as usize).min(f),
                        None => fixed as usize,
                    };
                    let skip = match (length, last_spread) {
                        (Some(length), Some(l)) => (fixed_end as usize).min(length - l),
                        _ => fixed_end as usize,
                    };
                    return c.get_element_type_of_slice_of_tuple_type(t, from, skip, false, true).unwrap_or(0);
                }
                if first_spread.is_none_or(|f| f == 0 || index < f as isize) {
                    let name = c.atom(&index.to_string());
                    if let Some(found) = c.get_type_of_property_of_contextual_type(t, name, None) {
                        return found;
                    }
                }
                let undefined = c.intrinsics.undefined;
                c.get_iterated_type_or_element_type(1, t, undefined, Node::NONE, false).unwrap_or(0)
            },
            true,
        );
        (mapped != 0).then_some(mapped)
    }

    pub(crate) fn get_type_of_property_of_contextual_type(&mut self, t: TypeId, name: Atom, name_type: Option<TypeId>) -> Option<TypeId> {
        let mapped = self.map_type_worker(
            t,
            &mut |c, t| {
                if c.flags(t) & tf::INTERSECTION != 0 {
                    let mut types: Vec<TypeId> = Vec::new();
                    let mut candidates: Vec<TypeId> = Vec::new();
                    let mut ignore_index_infos = false;
                    for constituent in c.types_of(t) {
                        if c.flags(constituent) & tf::OBJECT == 0 {
                            continue;
                        }
                        if c.is_generic_mapped_type(constituent) {
                            c.unported("contextual types of mapped type members");
                        }
                        let Some(property) = c.get_type_of_concrete_property_of_contextual_type(constituent, name) else {
                            if !ignore_index_infos {
                                candidates.push(constituent);
                            }
                            continue;
                        };
                        ignore_index_infos = true;
                        candidates.clear();
                        types.push(c.any_as_unknown(property));
                    }
                    for candidate in candidates {
                        if let Some(found) = c.get_type_from_index_infos_of_contextual_type(candidate, name, name_type) {
                            types.push(c.any_as_unknown(found));
                        }
                    }
                    return match types.len() {
                        0 => 0,
                        1 => types[0],
                        _ => c.get_intersection_type(&types),
                    };
                }
                if c.flags(t) & tf::OBJECT == 0 {
                    return 0;
                }
                if c.is_generic_mapped_type(t) {
                    c.unported("contextual types of mapped type members");
                }
                match c.get_type_of_concrete_property_of_contextual_type(t, name) {
                    Some(found) => found,
                    None => c.get_type_from_index_infos_of_contextual_type(t, name, name_type).unwrap_or(0),
                }
            },
            true,
        );
        (mapped != 0).then_some(mapped)
    }

    fn any_as_unknown(&self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::ANY != 0 {
            self.intrinsics.unknown
        } else {
            t
        }
    }

    fn get_type_of_concrete_property_of_contextual_type(&mut self, t: TypeId, name: Atom) -> Option<TypeId> {
        let property = self.get_property_of_type(t, name);
        if property == 0 || self.is_circular_mapped_property(property) {
            return None;
        }
        let optional = self.symbol(property).flags & sf::OPTIONAL != 0;
        let type_ = self.get_type_of_symbol(property);
        Some(self.remove_missing_type(type_, optional))
    }

    fn is_circular_mapped_property(&mut self, symbol: SymbolId) -> bool {
        self.get_check_flags(symbol) & crate::generated::flags::check_flags::MAPPED != 0
            && self.links(symbol).type_.is_none()
            && self.find_resolution_cycle_start_index(super::symbol_types::Target::Symbol(symbol), super::symbol_types::Resolving::Type).is_some()
    }

    fn get_type_from_index_infos_of_contextual_type(&mut self, t: TypeId, name: Atom, name_type: Option<TypeId>) -> Option<TypeId> {
        let text = self.atom_text(name);
        if self.is_tuple_type(t) && super::properties::is_numeric_literal_name(&text.encode_utf16().collect::<Vec<_>>()) && !text.starts_with('-') {
            let target = self.object(t).target;
            let fixed = self.object(target).fixed_length as usize;
            if let Some(rest) = self.get_element_type_of_slice_of_tuple_type(t, fixed, 0, false, true) {
                return Some(rest);
            }
        }
        let infos = self.index_infos_of_structured_type(t);
        let key = match name_type {
            Some(t) => t,
            None => self.get_string_literal_type(name),
        };
        self.find_applicable_index_info(&infos, key).map(|i| self.index_infos[i as usize].type_)
    }

    pub(crate) fn get_apparent_type_of_contextual_type(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let object_method = self.kind(node) == k::METHOD_DECLARATION && self.kind(self.parent(node)) == k::OBJECT_LITERAL_EXPRESSION;
        let contextual = if object_method {
            if self.node_flags(node) & node_flags::IN_WITH_STATEMENT != 0 {
                None
            } else {
                self.get_contextual_type_for_object_literal_element(node, flags)
            }
        } else {
            self.get_contextual_type(node, flags)
        };
        let instantiated = self.instantiate_contextual_type(contextual, node, flags)?;
        if flags & context_flags::NO_CONSTRAINTS != 0 && self.flags(instantiated) & tf::TYPE_VARIABLE != 0 {
            return None;
        }
        let apparent = self.map_type_worker(
            instantiated,
            &mut |c, t| if c.object_flags(t) & of::MAPPED != 0 { t } else { c.get_apparent_type(t) },
            true,
        );
        if apparent == 0 {
            return None;
        }
        if self.flags(apparent) & tf::UNION != 0 && self.kind(node) == k::OBJECT_LITERAL_EXPRESSION {
            return Some(self.discriminate_contextual_type_by_object_members(node, apparent));
        }
        if self.flags(apparent) & tf::UNION != 0 && self.kind(node) == k::JSX_ATTRIBUTES {
            return Some(self.discriminate_contextual_type_by_jsx_attributes(node, apparent));
        }
        Some(apparent)
    }

    pub(crate) fn is_possibly_discriminant_value(&self, node: Node) -> bool {
        match self.kind(node) {
            k::STRING_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::TEMPLATE_EXPRESSION
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::NULL_KEYWORD
            | k::IDENTIFIER
            | k::UNDEFINED_KEYWORD => true,
            k::PROPERTY_ACCESS_EXPRESSION | k::PARENTHESIZED_EXPRESSION => self.is_possibly_discriminant_value(self.expression(node)),
            k::JSX_EXPRESSION => {
                let expression = self.expression(node);
                expression.is_none() || self.is_possibly_discriminant_value(expression)
            }
            _ => false,
        }
    }

    fn discriminate_contextual_type_by_object_members(&mut self, node: Node, contextual: TypeId) -> TypeId {
        if let Some(&t) = self.discriminated_contextual_types.get(&(node, contextual)) {
            return t;
        }
        let properties = self.elements(node, F::Properties);
        if let Some(key) = self.get_key_property_name(contextual) {
            let found = properties.iter().copied().find(|&p| {
                self.kind(p) == k::PROPERTY_ASSIGNMENT && {
                    let symbol = self.node_symbol(p);
                    symbol != 0 && self.symbol(symbol).name == key && self.is_possibly_discriminant_value(self.initializer(p))
                }
            });
            if let Some(property) = found {
                let initializer = self.initializer(property);
                let t = self.get_context_free_type_of_expression(initializer);
                if let Some(constituent) = self.get_constituent_type_for_key_type(contextual, t) {
                    self.discriminated_contextual_types.insert((node, contextual), constituent);
                    return constituent;
                }
            }
        }
        let mut discriminators: Vec<(Node, Atom)> = Vec::new();
        for &p in &properties {
            let symbol = self.node_symbol(p);
            if symbol == 0 {
                continue;
            }
            let name = self.symbol(symbol).name;
            let value = match self.kind(p) {
                k::PROPERTY_ASSIGNMENT => {
                    let initializer = self.initializer(p);
                    if !(self.is_possibly_discriminant_value(initializer) && self.is_discriminant_property(contextual, name)) {
                        continue;
                    }
                    initializer
                }
                k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                    if !self.is_discriminant_property(contextual, name) {
                        continue;
                    }
                    self.name(p)
                }
                _ => continue,
            };
            discriminators.push((value, name));
        }
        let members = self.node_symbol(node);
        let members = if members != 0 { self.symbol(members).members } else { 0 };
        let mut missing: Vec<Atom> = Vec::new();
        if members != 0 {
            for &s in self.get_properties_of_type(contextual).iter() {
                let name = self.symbol(s).name;
                if self.symbol(s).flags & sf::OPTIONAL != 0
                    && self.table_get(members, name) == 0
                    && self.is_discriminant_property(contextual, name)
                {
                    missing.push(name);
                }
            }
        }
        let all = discriminators
            .into_iter()
            .map(|(n, a)| (Discriminator::Value(n), a))
            .chain(missing.into_iter().map(|a| (Discriminator::Missing, a)))
            .collect();
        let result = self.discriminate_by_values(contextual, all);
        self.discriminated_contextual_types.insert((node, contextual), result);
        result
    }

    /// `discriminateTypeByDiscriminableItems` with the values a literal writes.
    pub(crate) fn discriminate_by_values(&mut self, contextual: TypeId, all: Vec<(Discriminator, Atom)>) -> TypeId {
        let types = self.types_of(contextual);
        // 1 keeps a constituent, 0 drops it, 2 is undecided.
        let mut include: Vec<u8> = types.iter().map(|&t| u8::from(self.flags(t) & tf::PRIMITIVE == 0)).collect();
        for (value, name) in all {
            let mut matched = false;
            for i in 0..types.len() {
                if include[i] == 0 {
                    continue;
                }
                if let Some(target_type) = self.get_type_of_property_or_index_signature_of_type(types[i], name) {
                    let t = match value {
                        Discriminator::Value(value) => self.get_context_free_type_of_expression(value),
                        Discriminator::True => self.intrinsics.true_,
                        Discriminator::Missing => self.intrinsics.undefined,
                    };
                    if self.some_type(t, |c, t| c.is_type_assignable_to(t, target_type)) {
                        matched = true;
                    } else {
                        include[i] = 2;
                    }
                }
            }
            for flag in include.iter_mut() {
                if *flag == 2 {
                    *flag = u8::from(!matched);
                }
            }
        }
        if include.contains(&0) {
            let kept: Vec<TypeId> = types.iter().zip(&include).filter(|(_, &f)| f != 0).map(|(&t, _)| t).collect();
            let filtered = self.get_union_type_ex(&kept, crate::generated::flags::union_reduction::NONE, 0, None, 0);
            if self.flags(filtered) & tf::NEVER != 0 {
                contextual
            } else {
                filtered
            }
        } else {
            contextual
        }
    }

    pub(crate) fn instantiate_contextual_type(&mut self, contextual: Option<TypeId>, node: Node, flags: u32) -> Option<TypeId> {
        let t = contextual?;
        if self.maybe_type_of_kind(t, tf::INSTANTIABLE) {
            let context = self.get_inference_context(node);
            if context != 0 {
                if flags & context_flags::SIGNATURE != 0 && self.context_has_inference_candidates_or_default(context) {
                    let mapper = self.inference_contexts[context as usize].non_fixing_mapper;
                    return Some(self.instantiate_instantiable_types(t, mapper));
                }
                let return_mapper = self.inference_contexts[context as usize].return_mapper;
                if return_mapper != 0 {
                    let instantiated = self.instantiate_instantiable_types(t, return_mapper);
                    let (no, yes) = (self.intrinsics.regular_false, self.intrinsics.regular_true);
                    if self.flags(instantiated) & tf::UNION != 0 {
                        let parts = self.types_of(instantiated);
                        if parts.contains(&no) && parts.contains(&yes) {
                            return Some(self.filter_type(instantiated, |_, t| t != no && t != yes));
                        }
                    }
                    return Some(instantiated);
                }
            }
        }
        Some(t)
    }

    fn instantiate_instantiable_types(&mut self, t: TypeId, mapper: MapperId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::INSTANTIABLE != 0 {
            return self.instantiate_type(t, mapper);
        }
        if flags & tf::UNION != 0 {
            let types: Vec<TypeId> =
                self.types_of(t).into_iter().map(|t| self.instantiate_instantiable_types(t, mapper)).collect();
            return self.get_union_type_ex(&types, crate::generated::flags::union_reduction::NONE, 0, None, 0);
        }
        if flags & tf::INTERSECTION != 0 {
            let types: Vec<TypeId> =
                self.types_of(t).into_iter().map(|t| self.instantiate_instantiable_types(t, mapper)).collect();
            return self.get_intersection_type(&types);
        }
        t
    }

    pub(crate) fn get_contextual_signature(&mut self, node: Node) -> Option<SignatureId> {
        if self.is_in_js_file(node) && !self.js_docs(node).is_empty() {
            self.unported("signatures of type tags");
        }
        let t = self.get_apparent_type_of_contextual_type(node, context_flags::SIGNATURE)?;
        if self.flags(t) & tf::UNION == 0 {
            return self.get_contextual_call_signature(t, node);
        }
        let mut list: Vec<SignatureId> = Vec::new();
        for current in self.types_of(t) {
            if let Some(signature) = self.get_contextual_call_signature(current, node) {
                if !list.is_empty() && !self.compare_signatures_identical_partial(list[0], signature) {
                    return None;
                }
                list.push(signature);
            }
        }
        match list.len() {
            0 => None,
            1 => Some(list[0]),
            _ => self.unported("union signatures for contextual typing"),
        }
    }

    fn get_contextual_call_signature(&mut self, t: TypeId, node: Node) -> Option<SignatureId> {
        let signatures = self.get_signatures_of_type(t, false);
        let applicable: Vec<SignatureId> = signatures.iter().copied().filter(|&s| !self.is_arity_smaller(s, node)).collect();
        match applicable.len() {
            0 => None,
            1 => Some(applicable[0]),
            _ => {
                if self.program.options.no_implicit_any() {
                    self.unported("intersected contextual signatures");
                }
                None
            }
        }
    }

    fn is_arity_smaller(&mut self, signature: SignatureId, target: Node) -> bool {
        let parameters = self.parameters_of(target);
        let mut count: isize = 0;
        for &param in &parameters {
            if self.initializer(param).is_some()
                || self.child(param, F::QuestionToken).is_some()
                || self.child(param, F::DotDotDotToken).is_some()
                || self.is_in_js_file(param) && self.is_js_doc_optional_parameter(param)
            {
                break;
            }
            count += 1;
        }
        if parameters.first().is_some_and(|&p| self.is_this_parameter(p)) {
            count -= 1;
        }
        !self.has_effective_rest_parameter(signature) && (self.get_parameter_count(signature) as isize) < count
    }

    pub(crate) fn is_const_context(&mut self, node: Node) -> bool {
        let parent = self.parent(node);
        let kind = self.kind(parent);
        if matches!(kind, k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) && self.is_const_type_reference(self.type_node(parent)) {
            return true;
        }
        if self.is_valid_const_assertion_argument(node) {
            if let Some(t) = self.get_contextual_type(node, 0) {
                if self.is_const_type_variable(t, 0) {
                    return true;
                }
            }
        }
        if matches!(kind, k::PARENTHESIZED_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION | k::SPREAD_ELEMENT) && self.is_const_context(parent) {
            return true;
        }
        matches!(kind, k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT | k::TEMPLATE_SPAN) && {
            let grandparent = self.parent(parent);
            self.is_const_context(grandparent)
        }
    }

    pub(crate) fn is_valid_const_assertion_argument(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::STRING_LITERAL
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::ARRAY_LITERAL_EXPRESSION
            | k::OBJECT_LITERAL_EXPRESSION
            | k::TEMPLATE_EXPRESSION => true,
            k::PARENTHESIZED_EXPRESSION => {
                let expression = self.expression(node);
                self.is_valid_const_assertion_argument(expression)
            }
            k::PREFIX_UNARY_EXPRESSION => {
                let operator = self.operator(node);
                let operand = self.kind(self.child(node, F::Operand));
                operator == k::MINUS_TOKEN && matches!(operand, k::NUMERIC_LITERAL | k::BIG_INT_LITERAL)
                    || operator == k::PLUS_TOKEN && operand == k::NUMERIC_LITERAL
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                let object = self.skip_parentheses(self.expression(node));
                if !u::is_entity_name_expression(self.tree(object), object.id) {
                    return false;
                }
                let symbol = self.resolve_entity_name(object, sf::VALUE, true, false, Node::NONE);
                symbol != 0 && self.symbol(symbol).flags & sf::ENUM != 0
            }
            _ => false,
        }
    }

    pub(crate) fn is_const_type_variable(&mut self, t: TypeId, depth: u32) -> bool {
        if depth >= 5 {
            return false;
        }
        let flags = self.flags(t);
        if flags & tf::TYPE_PARAMETER != 0 {
            return self.get_type_parameter_modifiers(t) & crate::generated::flags::modifier_flags::CONST != 0;
        }
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|c| self.is_const_type_variable(c, depth));
        }
        if let TypeData::IndexedAccess { object_type, .. } = self.ty(t).data {
            return self.is_const_type_variable(object_type, depth + 1);
        }
        if flags & tf::CONDITIONAL != 0 {
            let constraint = self.get_constraint_of_conditional_type(t);
            return constraint != 0 && self.is_const_type_variable(constraint, depth + 1);
        }
        if let TypeData::Substitution { base_type, .. } = self.ty(t).data {
            return self.is_const_type_variable(base_type, depth);
        }
        if self.object_flags(t) & of::MAPPED != 0 {
            return self.get_homomorphic_type_variable(t).is_some_and(|v| self.is_const_type_variable(v, depth));
        }
        if self.is_generic_tuple_type(t) {
            let flags = self.tuple_element_flags(t);
            let elements = self.get_element_types(t);
            for (i, &element) in elements.iter().enumerate() {
                if flags[i] & crate::generated::flags::element_flags::VARIADIC != 0 && self.is_const_type_variable(element, depth) {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn check_expression_for_mutable_location(&mut self, node: Node, mode: u32, force_tuple: bool) -> TypeId {
        let t = if force_tuple && self.kind(node) == k::ARRAY_LITERAL_EXPRESSION {
            self.check_array_literal(node, mode, true)
        } else {
            self.check_expression(node, mode)
        };
        if self.is_const_context(node) || self.is_common_js_exported_expression(node) {
            return self.get_regular_type_of_literal_type(t);
        }
        if matches!(self.kind(node), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) {
            return t;
        }
        let contextual = self.get_contextual_type(node, 0);
        let contextual = self.instantiate_contextual_type(contextual, node, 0);
        self.get_widened_literal_like_type_for_contextual_type(t, contextual)
    }

    fn is_common_js_exported_expression(&self, node: Node) -> bool {
        if !self.is_in_js_file(node) {
            return false;
        }
        self.unported("CommonJS exports");
    }

    pub(crate) fn get_widened_literal_like_type_for_contextual_type(&mut self, t: TypeId, contextual: Option<TypeId>) -> TypeId {
        let mut t = t;
        if !self.is_literal_of_contextual_type(t, contextual) {
            let widened = self.get_widened_literal_type(t);
            t = self.get_widened_unique_es_symbol_type(widened);
        }
        self.get_regular_type_of_literal_type(t)
    }

    pub(crate) fn is_literal_of_contextual_type(&mut self, candidate: TypeId, contextual: Option<TypeId>) -> bool {
        let Some(contextual) = contextual else { return false };
        let flags = self.flags(contextual);
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            return self.types_of(contextual).into_iter().any(|t| self.is_literal_of_contextual_type(candidate, Some(t)));
        }
        if flags & tf::INSTANTIABLE_NON_PRIMITIVE != 0 {
            let constraint = self.get_base_constraint_of_type(contextual);
            let constraint = if constraint != 0 { constraint } else { self.intrinsics.unknown };
            return self.maybe_type_of_kind(constraint, tf::STRING) && self.maybe_type_of_kind(candidate, tf::STRING_LITERAL)
                || self.maybe_type_of_kind(constraint, tf::NUMBER) && self.maybe_type_of_kind(candidate, tf::NUMBER_LITERAL)
                || self.maybe_type_of_kind(constraint, tf::BIG_INT) && self.maybe_type_of_kind(candidate, tf::BIG_INT_LITERAL)
                || self.maybe_type_of_kind(constraint, tf::ES_SYMBOL) && self.maybe_type_of_kind(candidate, tf::UNIQUE_ES_SYMBOL)
                || self.is_literal_of_contextual_type(candidate, Some(constraint));
        }
        flags & (tf::STRING_LITERAL | tf::INDEX | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
            && self.maybe_type_of_kind(candidate, tf::STRING_LITERAL)
            || flags & tf::NUMBER_LITERAL != 0 && self.maybe_type_of_kind(candidate, tf::NUMBER_LITERAL)
            || flags & tf::BIG_INT_LITERAL != 0 && self.maybe_type_of_kind(candidate, tf::BIG_INT_LITERAL)
            || flags & tf::BOOLEAN_LITERAL != 0 && self.maybe_type_of_kind(candidate, tf::BOOLEAN_LITERAL)
            || flags & tf::UNIQUE_ES_SYMBOL != 0 && self.maybe_type_of_kind(candidate, tf::UNIQUE_ES_SYMBOL)
    }

    pub(crate) fn check_expression_with_contextual_type(&mut self, node: Node, contextual: TypeId, mode: u32) -> TypeId {
        self.check_expression_in_inference(node, contextual, 0, mode)
    }

    /// `checkExpressionWithContextualType` under the inference of context `context`, if not 0.
    pub(crate) fn check_expression_in_inference(
        &mut self,
        node: Node,
        contextual: TypeId,
        context: u32,
        mode: u32,
    ) -> TypeId {
        self.push_contextual_type(node, contextual, false);
        self.push_inference_context(node, context);
        let inferential = if context != 0 { check_mode::INFERENTIAL } else { 0 };
        let t = self.check_expression(node, mode | check_mode::CONTEXTUAL | inferential);
        if context != 0 {
            self.inference_contexts[context as usize].intra_expression_sites.clear();
        }
        let literal = self.maybe_type_of_kind(t, tf::LITERAL) && {
            let contextual = self.instantiate_contextual_type(Some(contextual), node, 0);
            self.is_literal_of_contextual_type(t, contextual)
        };
        let result = if literal { self.get_regular_type_of_literal_type(t) } else { t };
        self.pop_inference_context();
        self.pop_contextual_type();
        result
    }
}
