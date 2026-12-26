//! `this` expressions and the `this` a function takes from its context.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{context_flags, object_flags as of, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn check_this_expression(&mut self, node: Node) -> TypeId {
        let in_type_query = self.is_in_type_query(node);
        let mut container = self.at(node, u::this_container(self.tree(node), node.id, true, true));
        let mut captured_by_arrow = false;
        let mut in_computed_name = false;
        if self.kind(container) == k::CONSTRUCTOR {
            self.check_this_before_super(node, container);
        }
        loop {
            if self.kind(container) == k::ARROW_FUNCTION {
                container =
                    self.at(container, u::this_container(self.tree(container), container.id, false, !in_computed_name));
                captured_by_arrow = true;
            }
            if self.kind(container) == k::COMPUTED_PROPERTY_NAME {
                container =
                    self.at(container, u::this_container(self.tree(container), container.id, !captured_by_arrow, false));
                in_computed_name = true;
                continue;
            }
            break;
        }
        self.check_this_in_decorated_static_initializer(node, container);
        if in_computed_name {
            self.error(node, d::this_cannot_be_referenced_in_a_computed_property_name, &[]);
        } else if self.kind(container) == k::MODULE_DECLARATION {
            self.error(node, d::this_cannot_be_referenced_in_a_module_or_namespace_body, &[]);
        } else if self.kind(container) == k::ENUM_DECLARATION {
            self.error(node, d::this_cannot_be_referenced_in_current_location, &[]);
        }
        let _ = in_type_query;
        let t = self.try_get_this_type_at(node, true, container);
        if self.program.options.no_implicit_this() {
            let global = self.global_this_symbol;
            let global_type = self.get_type_of_symbol(global);
            if t == Some(global_type) && captured_by_arrow {
                self.error(node, d::The_containing_arrow_function_captures_the_global_value_of_this, &[]);
            } else if t.is_none() {
                let index = self.error(node, d::this_implicitly_has_type_any_because_it_does_not_have_a_type_annotation, &[]);
                if self.kind(container) != k::SOURCE_FILE {
                    let outer = self.at(container, u::this_container(self.tree(container), container.id, false, false));
                    if let Some(outside) = self.try_get_this_type_at(container, true, outer) {
                        if outside != global_type {
                            let related = self.diagnostic_for_node(
                                container,
                                d::An_outer_value_of_this_is_shadowed_by_this_container,
                                &[],
                            );
                            self.diagnostics[index].related.push(related);
                        }
                    }
                }
            }
        }
        t.unwrap_or(self.intrinsics.any)
    }

    pub(crate) fn check_super_access_after_super_call(&mut self, node: Node, container: Node) {
        self.check_before_super(node, container, d::super_must_be_called_before_accessing_a_property_of_super_in_the_constructor_of_a_derived_class);
    }

    fn check_this_before_super(&mut self, node: Node, container: Node) {
        self.check_before_super(node, container, d::super_must_be_called_before_accessing_this_in_the_constructor_of_a_derived_class);
    }

    fn check_before_super(&mut self, node: Node, container: Node, message: rustaco_ts_syntax::diagnostic::Message) {
        let class = self.parent(container);
        if self.get_effective_base_type_node(class).is_some() && !self.class_declaration_extends_null(class) {
            let flow = self.bound(node).node(node.id).flow_node;
            if flow != 0 && !self.is_post_super_flow_node(node.file, flow) {
                self.error(node, message, &[]);
            }
        }
    }

    pub(crate) fn class_declaration_extends_null(&mut self, class: Node) -> bool {
        let symbol = self.get_symbol_of_declaration(class);
        let instance = self.get_declared_type_of_symbol(symbol);
        self.get_base_constructor_type_of_class(instance) == self.intrinsics.null_widening
    }

    fn check_this_in_decorated_static_initializer(&mut self, node: Node, container: Node) {
        if self.kind(container) == k::PROPERTY_DECLARATION
            && u::is_static(self.tree(container), container.id)
            && self.program.options.experimental_decorators
        {
            let initializer = self.initializer(container);
            if initializer.is_some() {
                let range = self.tree(initializer).node(initializer.id);
                let pos = self.tree(node).node(node.id).pos;
                let class = self.parent(container);
                let decorated = self.elements(class, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR);
                if pos >= range.pos && pos <= range.end && decorated {
                    self.error(node, d::Cannot_use_this_in_a_static_property_initializer_of_a_decorated_class, &[]);
                }
            }
        }
    }

    pub(crate) fn try_get_this_type_at(
        &mut self,
        node: Node,
        include_global_this: bool,
        container: Node,
    ) -> Option<TypeId> {
        let in_js = self.is_in_js_file(node);
        if self.is_function_like(container)
            && (!self.is_in_parameter_initializer_before_containing_function(node)
                || self.parameters_of(container).first().is_some_and(|&p| self.is_this_parameter(p)))
        {
            let signature = self.get_signature_from_declaration(container);
            let mut this_type = self.get_this_type_of_signature(signature);
            if this_type.is_none() {
                if in_js {
                    self.unported("this in JavaScript functions");
                }
                this_type = self.get_contextual_this_parameter_type(container);
            }
            if let Some(this_type) = this_type {
                return Some(self.get_flow_type_of_reference(node, this_type, this_type, Node::NONE));
            }
        }
        let parent = self.parent(container);
        if parent.is_some() && u::is_class_like(self.tree(parent), parent.id) {
            let symbol = self.get_symbol_of_declaration(parent);
            let t = if u::is_static(self.tree(container), container.id) {
                self.get_type_of_symbol(symbol)
            } else {
                let declared = self.get_declared_type_of_symbol(symbol);
                self.object(declared).this_type
            };
            return Some(self.get_flow_type_of_reference(node, t, t, Node::NONE));
        }
        if self.kind(container) == k::SOURCE_FILE {
            if in_js {
                self.unported("this in a JavaScript file");
            }
            if self.tree(container).external_module_indicator != 0 {
                return Some(self.intrinsics.undefined);
            } else if include_global_this {
                let global = self.global_this_symbol;
                return Some(self.get_type_of_symbol(global));
            }
        }
        None
    }

    pub(crate) fn is_in_parameter_initializer_before_containing_function(&mut self, mut node: Node) -> bool {
        let mut in_binding_initializer = false;
        loop {
            let parent = self.parent(node);
            if parent.is_none() || self.is_function_like(parent) {
                return false;
            }
            if self.kind(parent) == k::PARAMETER && (in_binding_initializer || self.initializer(parent) == node) {
                return true;
            }
            if self.kind(parent) == k::BINDING_ELEMENT && self.initializer(parent) == node {
                in_binding_initializer = true;
            }
            node = parent;
        }
    }

    fn containing_object_literal(&self, func: Node) -> Node {
        let kind = self.kind(func);
        let parent = self.parent(func);
        if matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
            && self.kind(parent) == k::OBJECT_LITERAL_EXPRESSION
        {
            parent
        } else if kind == k::FUNCTION_EXPRESSION && self.kind(parent) == k::PROPERTY_ASSIGNMENT {
            self.parent(parent)
        } else {
            Node::NONE
        }
    }

    fn get_this_type_argument(&mut self, t: TypeId) -> Option<TypeId> {
        if self.object_flags(t) & of::REFERENCE != 0 && self.get_target_type(t) == self.global_this_type {
            self.get_type_arguments(t).first().copied()
        } else {
            None
        }
    }

    /// The `T` of a `ThisType<T>` marker in a contextual type.
    fn get_this_type_from_contextual_type(&mut self, t: TypeId) -> Option<TypeId> {
        if self.global_this_type == 0 {
            return None;
        }
        let parts = if self.flags(t) & tf::UNION != 0 { self.types_of(t) } else { vec![t] };
        let mut found = Vec::new();
        for part in parts {
            let argument = if self.flags(part) & tf::INTERSECTION != 0 {
                let mut argument = None;
                for member in self.types_of(part) {
                    argument = self.get_this_type_argument(member);
                    if argument.is_some() {
                        break;
                    }
                }
                argument
            } else {
                self.get_this_type_argument(part)
            };
            found.extend(argument);
        }
        match found.len() {
            0 => None,
            1 => Some(found[0]),
            _ => Some(self.get_union_type(&found)),
        }
    }

    pub(crate) fn get_contextual_this_parameter_type(&mut self, func: Node) -> Option<TypeId> {
        if self.kind(func) == k::ARROW_FUNCTION {
            return None;
        }
        if self.is_context_sensitive_function_or_object_literal_method(func) {
            if let Some(signature) = self.get_contextual_signature(func) {
                let this_parameter = self.signatures[signature as usize].this_parameter;
                if this_parameter != 0 {
                    return Some(self.get_type_of_symbol(this_parameter));
                }
            }
        }
        let in_js = self.is_in_js_file(func);
        if !(self.program.options.no_implicit_this() || in_js) {
            return None;
        }
        let containing = self.containing_object_literal(func);
        if containing.is_some() {
            let contextual = self.get_apparent_type_of_contextual_type(containing, context_flags::NONE);
            let mut literal = containing;
            let mut current = contextual;
            while let Some(t) = current {
                if let Some(this_type) = self.get_this_type_from_contextual_type(t) {
                    let context = self.get_inference_context(containing);
                    let mapper = self.mapper_of_context(context);
                    return Some(self.instantiate_type(this_type, mapper));
                }
                let parent = self.parent(literal);
                if self.kind(parent) != k::PROPERTY_ASSIGNMENT {
                    break;
                }
                literal = self.parent(parent);
                current = self.get_apparent_type_of_contextual_type(literal, context_flags::NONE);
            }
            let t = match contextual {
                Some(t) => self.get_non_nullable_type(t),
                None => self.check_expression_cached(containing, 0),
            };
            return Some(self.get_widened_type(t));
        }
        let mut parent = self.parent(func);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            parent = self.parent(parent);
        }
        if parent.is_some() && u::is_assignment_expression(self.tree(parent), parent.id, false) {
            let target = self.child(parent, F::Left);
            if matches!(self.kind(target), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                let expression = self.expression(target);
                if in_js {
                    self.unported("this types in JavaScript assignments");
                }
                let t = self.check_expression_cached(expression, 0);
                return Some(self.get_widened_type(t));
            }
        }
        None
    }
}
