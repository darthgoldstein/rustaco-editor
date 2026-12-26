//! The types type syntax stands for.

use rustaco_ts_syntax::ast::{Atom, flags as node_flags};
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use rustaco_ts_syntax::scanner::number_to_string;
use super::Checker;
use crate::generated::flags::{
    element_flags as ef,
    check_flags as cf, object_flags as of, symbol_flags as sf, type_flags as tf, type_format_flags as tff, union_reduction,
};

impl<'p> Checker<'p> {
    pub(crate) fn get_type_from_type_node(&mut self, node: Node) -> TypeId {
        let t = self.get_type_from_type_node_worker(node);
        self.get_conditional_flow_type_of_type(t, node)
    }

    pub(crate) fn get_type_from_type_node_worker(&mut self, node: Node) -> TypeId {
        match self.kind(node) {
            k::ANY_KEYWORD | k::JS_DOC_ALL_TYPE | k::JS_DOC_UNKNOWN_TYPE => self.intrinsics.any,
            k::UNKNOWN_KEYWORD => self.intrinsics.unknown,
            k::STRING_KEYWORD => self.intrinsics.string,
            k::NUMBER_KEYWORD => self.intrinsics.number,
            k::BIG_INT_KEYWORD => self.intrinsics.bigint,
            k::BOOLEAN_KEYWORD => self.intrinsics.boolean,
            k::SYMBOL_KEYWORD => self.intrinsics.es_symbol,
            k::VOID_KEYWORD => self.intrinsics.void,
            k::UNDEFINED_KEYWORD => self.intrinsics.undefined,
            k::NULL_KEYWORD => self.intrinsics.null,
            k::NEVER_KEYWORD => self.intrinsics.never,
            k::OBJECT_KEYWORD => {
                if self.node_flags(node) & node_flags::JAVASCRIPT_FILE != 0 && !self.program.options.no_implicit_any() {
                    self.intrinsics.any
                } else {
                    self.intrinsics.non_primitive
                }
            }
            k::INTRINSIC_KEYWORD => self.intrinsics.intrinsic_marker,
            k::THIS_TYPE | k::THIS_KEYWORD => self.get_type_from_this_type_node(node),
            k::LITERAL_TYPE => self.get_type_from_literal_type_node(node),
            k::TYPE_REFERENCE | k::EXPRESSION_WITH_TYPE_ARGUMENTS => self.get_type_from_type_reference(node),
            k::TYPE_PREDICATE => {
                if self.child(node, F::AssertsModifier).is_some() {
                    self.intrinsics.void
                } else {
                    self.intrinsics.boolean
                }
            }
            k::TYPE_QUERY => self.get_type_from_type_query_node(node),
            k::ARRAY_TYPE | k::TUPLE_TYPE => self.get_type_from_array_or_tuple_type_node(node),
            k::OPTIONAL_TYPE => {
                let inner = self.get_type_from_type_node(self.type_node(node));
                self.add_optionality(inner, false, true)
            }
            k::UNION_TYPE => self.get_type_from_union_type_node(node),
            k::INTERSECTION_TYPE => self.get_type_from_intersection_type_node(node),
            k::JS_DOC_NULLABLE_TYPE => {
                let inner = self.get_type_from_type_node(self.type_node(node));
                if self.program.options.strict_null_checks() && self.flags(inner) & tf::NULL == 0 {
                    let null = self.intrinsics.null;
                    self.get_union_type(&[inner, null])
                } else {
                    inner
                }
            }
            k::JS_DOC_OPTIONAL_TYPE => {
                let inner = self.get_type_from_type_node(self.type_node(node));
                self.add_optionality(inner, false, true)
            }
            k::NAMED_TUPLE_MEMBER => self.get_type_from_named_tuple_type_node(node),
            k::PARENTHESIZED_TYPE | k::JS_DOC_NON_NULLABLE_TYPE | k::JS_DOC_TYPE_EXPRESSION => {
                self.get_type_from_type_node(self.type_node(node))
            }
            k::REST_TYPE => self.get_type_from_rest_type_node(node),
            k::JS_DOC_VARIADIC_TYPE => self.unported("JSDoc variadic type"),
            k::FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
            | k::TYPE_LITERAL
            | k::JS_DOC_TYPE_LITERAL
            | k::JS_DOC_FUNCTION_TYPE
            | k::JS_DOC_SIGNATURE => self.get_type_from_type_literal_or_function_or_constructor_type_node(node),
            k::TYPE_OPERATOR => self.get_type_from_type_operator_node(node),
            k::INDEXED_ACCESS_TYPE => self.get_type_from_indexed_access_type_node(node),
            k::MAPPED_TYPE => self.get_type_from_mapped_type_node(node),
            k::CONDITIONAL_TYPE => self.get_type_from_conditional_type_node(node),
            k::INFER_TYPE => self.get_type_from_infer_type_node(node),
            k::TEMPLATE_LITERAL_TYPE => self.get_type_from_template_type_node(node),
            k::IMPORT_TYPE => self.get_type_from_import_type_node(node),
            k::IDENTIFIER | k::QUALIFIED_NAME | k::PROPERTY_ACCESS_EXPRESSION => {
                let symbol = self.resolve_entity_name(node, sf::TYPE, true, false, Node::NONE);
                if symbol != 0 {
                    self.get_declared_type_of_symbol(symbol)
                } else {
                    self.intrinsics.error
                }
            }
            _ => self.intrinsics.error,
        }
    }

    /// `getSubstitutionType`: a type as it is inside the branch a constraint is known to hold in.
    pub(crate) fn get_substitution_type(&mut self, base_type: TypeId, constraint: TypeId) -> TypeId {
        if self.flags(constraint) & tf::ANY_OR_UNKNOWN != 0 || constraint == base_type || self.flags(base_type) & tf::ANY != 0 {
            return base_type;
        }
        self.get_or_create_substitution_type(base_type, constraint)
    }

    fn get_or_create_substitution_type(&mut self, base_type: TypeId, constraint: TypeId) -> TypeId {
        if let Some(&t) = self.substitution_types.get(&(base_type, constraint)) {
            return t;
        }
        let t = self.create_type(tf::SUBSTITUTION);
        self.ty_mut(t).data = TypeData::Substitution { base_type, constraint };
        self.substitution_types.insert((base_type, constraint), t);
        t
    }

    pub(crate) fn get_no_infer_type(&mut self, t: TypeId) -> TypeId {
        if self.is_no_infer_target_type(t) {
            let unknown = self.intrinsics.unknown;
            self.get_or_create_substitution_type(t, unknown)
        } else {
            t
        }
    }

    fn is_no_infer_target_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            return self.types_of(t).iter().any(|&part| self.is_no_infer_target_type(part));
        }
        if let TypeData::Substitution { base_type, .. } = self.ty(t).data {
            return !self.is_no_infer_type(t) && self.is_no_infer_target_type(base_type);
        }
        flags & tf::OBJECT != 0 && !self.is_empty_anonymous_object_type(t)
            || flags & (tf::INSTANTIABLE & !tf::SUBSTITUTION) != 0 && !self.is_pattern_literal_type(t)
    }

    /// The type itself, without a `NoInfer` around it.
    pub(crate) fn no_infer_base_type(&mut self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::Substitution { base_type, constraint } if self.flags(constraint) & tf::UNKNOWN != 0 => base_type,
            _ => t,
        }
    }

    fn get_conditional_flow_type_of_type(&mut self, t: TypeId, node: Node) -> TypeId {
        let mut node = node;
        let mut covariant = true;
        let mut constraints = Vec::new();
        while node.is_some() && !u::is_statement(self.tree(node), node.id) && self.kind(node) != k::JS_DOC {
            let parent = self.parent(node);
            if parent.is_none() {
                break;
            }
            if self.kind(parent) == k::PARAMETER {
                covariant = !covariant;
            }
            if (covariant || self.flags(t) & tf::TYPE_VARIABLE != 0)
                && self.kind(parent) == k::CONDITIONAL_TYPE
                && node == self.child(parent, F::TrueType)
            {
                let check = self.child(parent, F::CheckType);
                let extends = self.child(parent, F::ExtendsType);
                if let Some(constraint) = self.get_implied_constraint(t, check, extends) {
                    constraints.push(constraint);
                }
            }
            if self.flags(t) & tf::TYPE_PARAMETER != 0
                && self.kind(parent) == k::MAPPED_TYPE
                && self.child(parent, F::NameType).is_none()
                && node == self.type_node(parent)
            {
                let mapped = self.get_type_from_type_node(parent);
                if self.get_type_parameter_from_mapped_type(mapped) == self.get_actual_type_variable(t) {
                    if let Some(parameter) = self.get_homomorphic_type_variable(mapped) {
                        if let Some(constraint) = self.get_constraint_of_type_parameter(parameter) {
                            if self.every_type(constraint, |c, p| c.is_array_or_tuple_type(p)) {
                                let number = self.intrinsics.number;
                                let numeric = self.intrinsics.numeric_string;
                                constraints.push(self.get_union_type(&[number, numeric]));
                            }
                        }
                    }
                }
            }
            node = parent;
        }
        if constraints.is_empty() {
            return t;
        }
        let constraint = self.get_intersection_type(&constraints);
        self.get_substitution_type(t, constraint)
    }

    fn get_implied_constraint(&mut self, t: TypeId, check: Node, extends: Node) -> Option<TypeId> {
        let unary = |c: &Self, n: Node| c.kind(n) == k::TUPLE_TYPE && c.elements(n, F::Elements).len() == 1;
        if unary(self, check) && unary(self, extends) {
            let check = self.elements(check, F::Elements)[0];
            let extends = self.elements(extends, F::Elements)[0];
            return self.get_implied_constraint(t, check, extends);
        }
        let checked = self.get_type_from_type_node(check);
        if self.get_actual_type_variable(checked) == self.get_actual_type_variable(t) {
            Some(self.get_type_from_type_node(extends))
        } else {
            None
        }
    }

    fn get_type_from_this_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let t = self.get_this_type(node);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    pub(crate) fn get_this_type(&mut self, node: Node) -> TypeId {
        let container = self.at(node, u::this_container(self.tree(node), node.id, false, false));
        let parent = self.parent(container);
        if parent.is_some()
            && (self.is_class_like(parent) || self.kind(parent) == k::INTERFACE_DECLARATION)
            && !u::is_static(self.tree(container), container.id)
            && (self.kind(container) != k::CONSTRUCTOR || self.is_node_descendant_of(node, self.body(container)))
        {
            let symbol = self.get_symbol_of_declaration(parent);
            let declared = self.get_declared_type_of_class_or_interface(symbol);
            return self.object(declared).this_type;
        }
        if self.is_in_js_file(node) {
            self.unported("this type in JavaScript");
        }
        self.error(node, d::A_this_type_is_available_only_in_a_non_static_member_of_a_class_or_interface, &[]);
        self.intrinsics.error
    }

    fn get_type_from_literal_type_node(&mut self, node: Node) -> TypeId {
        let literal = self.child(node, F::Literal);
        if self.kind(literal) == k::NULL_KEYWORD {
            return self.intrinsics.null;
        }
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let checked = self.check_expression(literal, 0);
        let t = self.get_regular_type_of_literal_type(checked);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_type_reference(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        if self.is_const_type_reference(node) && matches!(self.kind(self.parent(node)), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) {
            let unknown = self.unknown_symbol;
            self.node_links_mut(node).resolved_symbol = Some(unknown);
            let expression = self.expression(self.parent(node));
            let t = self.check_expression_cached(expression, 0);
            self.node_links_mut(node).resolved_type = Some(t);
            return t;
        }
        let meaning = sf::TYPE;
        if self.is_in_js_file(node) || self.node_flags(node) & node_flags::JSDOC != 0 {
            self.unported("JSDoc type references");
        }
        let symbol = self.resolve_type_reference_name(node, meaning, false);
        let t = self.get_type_reference_type(node, symbol);
        let links = self.node_links_mut(node);
        links.resolved_symbol = Some(symbol);
        links.resolved_type = Some(t);
        t
    }

    pub(crate) fn get_type_reference_name(&self, node: Node) -> Node {
        match self.kind(node) {
            k::TYPE_REFERENCE => self.child(node, F::TypeName),
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                let expression = self.expression(node);
                if u::is_entity_name_expression(self.tree(expression), expression.id) {
                    expression
                } else {
                    Node::NONE
                }
            }
            _ => Node::NONE,
        }
    }

    pub(crate) fn resolve_type_reference_name(&mut self, node: Node, meaning: u32, ignore_errors: bool) -> SymbolId {
        let name = self.get_type_reference_name(node);
        if name.is_none() {
            return self.unknown_symbol;
        }
        let symbol = self.resolve_entity_name(name, meaning, ignore_errors, false, Node::NONE);
        if symbol != 0 && symbol != self.unknown_symbol {
            symbol
        } else if ignore_errors {
            self.unknown_symbol
        } else {
            self.get_unresolved_symbol_for_entity_name(name)
        }
    }

    fn symbol_path(&self, s: SymbolId) -> Vec<u16> {
        let symbol = self.symbol(s);
        let name = self.atoms.get(symbol.name).to_vec();
        if symbol.parent != 0 {
            let mut path = self.symbol_path(symbol.parent);
            path.push(u16::from(b'.'));
            path.extend(name);
            path
        } else {
            name
        }
    }

    fn get_unresolved_symbol_for_entity_name(&mut self, name: Node) -> SymbolId {
        let identifier = match self.kind(name) {
            k::QUALIFIED_NAME => self.child(name, F::Right),
            k::PROPERTY_ACCESS_EXPRESSION => self.name(name),
            _ => name,
        };
        let text = self.text(identifier);
        if !self.atoms.get(text).is_empty() {
            let parent = match self.kind(name) {
                k::QUALIFIED_NAME => {
                    let left = self.child(name, F::Left);
                    self.get_unresolved_symbol_for_entity_name(left)
                }
                k::PROPERTY_ACCESS_EXPRESSION => {
                    let left = self.expression(name);
                    self.get_unresolved_symbol_for_entity_name(left)
                }
                _ => 0,
            };
            let path = if parent != 0 {
                let mut p = self.symbol_path(parent);
                p.push(u16::from(b'.'));
                p.extend_from_slice(self.atoms.get(text));
                p
            } else {
                self.atoms.get(text).to_vec()
            };
            let key = self.atoms.intern(&path);
            if let Some(&s) = self.unresolved_symbols.get(&key) {
                return s;
            }
            let symbol = self.create_symbol_with(sf::TYPE_ALIAS, text, cf::UNRESOLVED);
            self.unresolved_symbols.insert(key, symbol);
            self.sym(symbol).parent = parent;
            self.links_mut(symbol).declared_type = Some(self.intrinsics.unresolved);
            return symbol;
        }
        self.unknown_symbol
    }

    pub(crate) fn get_type_reference_type(&mut self, node: Node, symbol: SymbolId) -> TypeId {
        if symbol == self.unknown_symbol {
            return self.intrinsics.error;
        }
        let flags = self.symbol(symbol).flags;
        if flags & (sf::CLASS | sf::INTERFACE) != 0 {
            return self.get_type_from_class_or_interface_reference(node, symbol);
        }
        if flags & sf::TYPE_ALIAS != 0 {
            return self.get_type_from_type_alias_reference(node, symbol);
        }
        let result = self.try_get_declared_type_of_symbol(symbol);
        if result != 0 {
            return if self.check_no_type_arguments(node, symbol) {
                self.get_regular_type_of_literal_type(result)
            } else {
                self.intrinsics.error
            };
        }
        self.intrinsics.error
    }

    fn check_no_type_arguments(&mut self, node: Node, symbol: SymbolId) -> bool {
        if self.has_list(node, F::TypeArguments) && !self.elements(node, F::TypeArguments).is_empty() {
            let name = if symbol != 0 {
                self.symbol_to_string(symbol)
            } else {
                let type_name = self.child(node, F::TypeName);
                if type_name.is_some() {
                    self.declaration_name_to_string(type_name)
                } else {
                    super::declared::utf16("(anonymous)")
                }
            };
            self.error(node, d::Type_0_is_not_generic, &[&name]);
            return false;
        }
        true
    }

    fn type_arguments_from_type_reference_node(&mut self, node: Node) -> Vec<TypeId> {
        self.elements(node, F::TypeArguments).into_iter().map(|a| self.get_type_from_type_node(a)).collect()
    }

    pub(crate) fn get_type_from_class_or_interface_reference(&mut self, node: Node, symbol: SymbolId) -> TypeId {
        let merged = self.get_merged_symbol(symbol);
        let t = self.get_declared_type_of_symbol(merged);
        let type_parameters = if self.flags(t) & tf::OBJECT != 0 { self.object(t).local_type_parameters.clone() } else { None };
        if let Some(type_parameters) = type_parameters {
            let count = self.elements(node, F::TypeArguments).len();
            let min = self.get_min_type_argument_count(&type_parameters);
            let is_js = self.is_in_js_file(node);
            let js_implicit_any = !self.program.options.no_implicit_any() && is_js;
            if !js_implicit_any && (count < min || count > type_parameters.len()) {
                let missing_augments = is_js && self.kind(node) == k::EXPRESSION_WITH_TYPE_ARGUMENTS
                    && self.kind(self.parent(node)) != k::JS_DOC_AUGMENTS_TAG;
                let message = if min == type_parameters.len() {
                    if missing_augments {
                        d::Expected_0_type_arguments_provide_these_with_an_extends_tag
                    } else {
                        d::Generic_type_0_requires_1_type_argument_s
                    }
                } else if missing_augments {
                    d::Expected_0_1_type_arguments_provide_these_with_an_extends_tag
                } else {
                    d::Generic_type_0_requires_between_1_and_2_type_arguments
                };
                let text = self.type_to_string_ex(t, Node::NONE, tff::WRITE_ARRAY_AS_GENERIC_TYPE);
                let min_text = super::declared::utf16(&min.to_string());
                let max_text = super::declared::utf16(&type_parameters.len().to_string());
                self.error(node, message, &[&text, &min_text, &max_text]);
                if !is_js {
                    return self.intrinsics.error;
                }
            }
            if self.kind(node) == k::TYPE_REFERENCE && self.is_deferred_type_reference_node(node, count != type_parameters.len()) {
                return self.create_deferred_type_reference(t, node, 0, 0, None);
            }
            let supplied = self.type_arguments_from_type_reference_node(node);
            let filled = self.fill_missing_type_arguments(Some(supplied), &type_parameters, min, is_js);
            let mut arguments: Vec<TypeId> = self.object(t).outer_type_parameters.as_deref().unwrap_or(&[]).to_vec();
            arguments.extend(filled);
            return self.create_type_reference(t, Some(arguments.into()));
        }
        if self.check_no_type_arguments(node, symbol) {
            t
        } else {
            self.intrinsics.error
        }
    }

    pub(crate) fn get_min_type_argument_count(&mut self, type_parameters: &[TypeId]) -> usize {
        let mut min = 0;
        for (i, &tp) in type_parameters.iter().enumerate() {
            if !self.has_type_parameter_default(tp) {
                min = i + 1;
            }
        }
        min
    }

    fn has_type_parameter_default(&mut self, tp: TypeId) -> bool {
        let symbol = self.ty(tp).symbol;
        symbol != 0
            && self
                .symbol(symbol)
                .declarations
                .iter()
                .any(|&d| self.kind(d) == k::TYPE_PARAMETER && self.child(d, F::Default).is_some())
    }

    pub(crate) fn fill_missing_type_arguments(
        &mut self,
        type_arguments: Option<Vec<TypeId>>,
        type_parameters: &[TypeId],
        min: usize,
        js_implicit_any: bool,
    ) -> Vec<TypeId> {
        let parameters = type_parameters.len();
        if parameters == 0 {
            return Vec::new();
        }
        let count = type_arguments.as_ref().map_or(0, |a| a.len());
        if js_implicit_any || count >= min && count <= parameters {
            let mut result = type_arguments.unwrap_or_default();
            for _ in count..parameters {
                result.push(self.intrinsics.error);
            }
            let base_default = if js_implicit_any { self.intrinsics.any } else { self.intrinsics.unknown };
            for i in count..parameters {
                let mut default_type = self.get_default_from_type_parameter(type_parameters[i]);
                if js_implicit_any && default_type != 0 {
                    let unknown = self.intrinsics.unknown;
                    let empty = self.intrinsics.empty_object;
                    if self.is_type_identical_to(default_type, unknown) || self.is_type_identical_to(default_type, empty) {
                        default_type = self.intrinsics.any;
                    }
                }
                result[i] = if default_type != 0 {
                    let mapper = self.create_type_mapper(type_parameters.to_vec().into(), Some(result.clone().into()));
                    self.instantiate_type(default_type, mapper)
                } else {
                    base_default
                };
            }
            result.truncate(parameters);
            return result;
        }
        type_arguments.unwrap_or_default()
    }

    pub(crate) fn get_default_from_type_parameter(&mut self, tp: TypeId) -> TypeId {
        let resolved = self.get_resolved_type_parameter_default(tp);
        if resolved == self.intrinsics.no_constraint || resolved == self.intrinsics.circular_constraint {
            0
        } else {
            resolved
        }
    }

    fn get_resolved_type_parameter_default(&mut self, tp: TypeId) -> TypeId {
        if self.type_parameter(tp).resolved_default_type == 0 {
            let target = self.type_parameter(tp).target;
            if target != 0 {
                let target_default = self.get_resolved_type_parameter_default(target);
                let value = if target_default != 0 {
                    let mapper = self.type_parameter(tp).mapper;
                    self.instantiate_type(target_default, mapper)
                } else {
                    self.intrinsics.no_constraint
                };
                self.type_parameter_mut(tp).resolved_default_type = value;
            } else {
                self.type_parameter_mut(tp).resolved_default_type = self.intrinsics.resolving_default;
                let symbol = self.ty(tp).symbol;
                let declaration = if symbol != 0 {
                    self.symbol(symbol)
                        .declarations
                        .iter()
                        .copied()
                        .find(|&d| self.kind(d) == k::TYPE_PARAMETER && self.child(d, F::Default).is_some())
                        .unwrap_or(Node::NONE)
                } else {
                    Node::NONE
                };
                let value = if declaration.is_some() {
                    let node = self.child(declaration, F::Default);
                    self.get_type_from_type_node(node)
                } else {
                    self.intrinsics.no_constraint
                };
                if self.type_parameter(tp).resolved_default_type == self.intrinsics.resolving_default {
                    self.type_parameter_mut(tp).resolved_default_type = value;
                }
            }
        } else if self.type_parameter(tp).resolved_default_type == self.intrinsics.resolving_default {
            self.type_parameter_mut(tp).resolved_default_type = self.intrinsics.circular_constraint;
        }
        self.type_parameter(tp).resolved_default_type
    }

    pub(crate) fn get_type_alias_instantiation(
        &mut self,
        symbol: SymbolId,
        type_arguments: Option<Vec<TypeId>>,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let t = self.get_declared_type_of_symbol(symbol);
        if t == self.intrinsics.intrinsic_marker {
            if let Some(args) = &type_arguments {
                if args.len() == 1 {
                    let name = String::from_utf16_lossy(self.atoms.get(self.symbol(symbol).name));
                    match name.as_str() {
                        "NoInfer" => return self.get_no_infer_type(args[0]),
                        "Uppercase" | "Lowercase" | "Capitalize" | "Uncapitalize" => {
                            return self.get_string_mapping_type(symbol, args[0]);
                        }
                        _ => {}
                    }
                }
            }
        }
        let type_parameters = self.links(symbol).type_parameters.clone().expect("generic alias");
        let id = Self::type_list_id(type_arguments.as_deref().unwrap_or(&[]))
            + &Self::alias_id(alias_symbol, alias_type_arguments.as_deref());
        if let Some(&instantiation) = self.links(symbol).instantiations.as_ref().and_then(|m| m.get(&id)) {
            return instantiation;
        }
        let min = self.get_min_type_argument_count(&type_parameters);
        let value = self.symbol(symbol).value_declaration;
        let is_js = value.is_some() && self.is_in_js_file(value);
        let filled = self.fill_missing_type_arguments(type_arguments, &type_parameters, min, is_js);
        let mapper = self.create_type_mapper(type_parameters, Some(filled.into()));
        let instantiation = self.instantiate_type_with_alias(t, mapper, alias_symbol, alias_type_arguments);
        self.links_mut(symbol).instantiations.get_or_insert_with(Default::default).insert(id, instantiation);
        instantiation
    }

    fn get_type_from_type_alias_reference(&mut self, node: Node, symbol: SymbolId) -> TypeId {
        if self.get_check_flags(symbol) & cf::UNRESOLVED != 0 {
            let type_arguments = self.type_arguments_from_type_reference_node(node);
            let id = Self::alias_id(symbol, Some(&type_arguments));
            if let Some(&t) = self.error_types.get(&id) {
                return t;
            }
            let t = self.create_type(tf::ANY);
            let ty = self.ty_mut(t);
            ty.data = TypeData::Intrinsic { name: "error", debug_name: "" };
            ty.object_flags = of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED;
            ty.alias = Some(std::rc::Rc::new(Alias {
                symbol,
                type_arguments: if type_arguments.is_empty() { None } else { Some(type_arguments.into()) },
            }));
            self.error_types.insert(id, t);
            return t;
        }
        let t = self.get_declared_type_of_symbol(symbol);
        if let Some(type_parameters) = self.links(symbol).type_parameters.clone() {
            let count = self.elements(node, F::TypeArguments).len();
            let min = self.get_min_type_argument_count(&type_parameters);
            if count < min || count > type_parameters.len() {
                let message = if min == type_parameters.len() {
                    d::Generic_type_0_requires_1_type_argument_s
                } else {
                    d::Generic_type_0_requires_between_1_and_2_type_arguments
                };
                let name = self.symbol_to_string(symbol);
                let min_text = super::declared::utf16(&min.to_string());
                let max_text = super::declared::utf16(&type_parameters.len().to_string());
                self.error(node, message, &[&name, &min_text, &max_text]);
                return self.intrinsics.error;
            }
            let alias_symbol = self.get_alias_symbol_for_type_node(node);
            let mut new_alias = if alias_symbol != 0 && (self.is_local_type_alias(symbol) || !self.is_local_type_alias(alias_symbol)) {
                alias_symbol
            } else {
                0
            };
            let mut alias_type_arguments = None;
            if new_alias != 0 {
                alias_type_arguments = self.get_type_arguments_for_alias_symbol(new_alias);
            } else if matches!(self.kind(node), k::TYPE_REFERENCE | k::EXPRESSION_WITH_TYPE_ARGUMENTS) {
                let alias2 = self.resolve_type_reference_name(node, sf::ALIAS, true);
                if alias2 != 0 && alias2 != self.unknown_symbol {
                    let resolved = self.resolve_alias(alias2);
                    if resolved != 0 && self.symbol(resolved).flags & sf::TYPE_ALIAS != 0 {
                        new_alias = resolved;
                        let arguments = self.type_arguments_from_type_reference_node(node);
                        alias_type_arguments = Some(arguments.into());
                    }
                }
            }
            let arguments = self.type_arguments_from_type_reference_node(node);
            let arguments = if self.has_list(node, F::TypeArguments) { Some(arguments) } else { None };
            return self.get_type_alias_instantiation(symbol, arguments, new_alias, alias_type_arguments);
        }
        if self.check_no_type_arguments(node, symbol) {
            t
        } else {
            self.intrinsics.error
        }
    }

    fn is_local_type_alias(&mut self, symbol: SymbolId) -> bool {
        let declaration = self.symbol(symbol).declarations.iter().copied().find(|&d| {
            matches!(self.kind(d), k::TYPE_ALIAS_DECLARATION | k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG)
        });
        match declaration {
            Some(d) => {
                let parent = self.parent(d);
                self.find_ancestor(parent, |c, n| c.is_function_like(n)).is_some()
            }
            None => false,
        }
    }

    pub(crate) fn get_alias_symbol_for_type_node(&mut self, node: Node) -> SymbolId {
        let mut host = self.parent(node);
        while matches!(self.kind(host), k::PARENTHESIZED_TYPE | k::JS_DOC_TYPE_EXPRESSION)
            || self.kind(host) == k::TYPE_OPERATOR && self.tree(host).node(host.id).aux == u32::from(k::READONLY_KEYWORD)
        {
            host = self.parent(host);
        }
        if matches!(
            self.kind(host),
            k::TYPE_ALIAS_DECLARATION | k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG
        ) {
            self.get_symbol_of_declaration(host)
        } else {
            0
        }
    }

    pub(crate) fn get_type_arguments_for_alias_symbol(&mut self, symbol: SymbolId) -> Option<List<TypeId>> {
        if symbol != 0 {
            self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol)
        } else {
            None
        }
    }

    fn get_type_from_type_query_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let checked = self.check_expression_with_type_arguments(node);
        let widened = self.get_widened_type(checked);
        let t = self.get_regular_type_of_literal_type(widened);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_union_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let alias = self.get_alias_symbol_for_type_node(node);
        let types: Vec<TypeId> =
            self.elements(node, F::Types).into_iter().map(|n| self.get_type_from_type_node(n)).collect();
        let arguments = self.get_type_arguments_for_alias_symbol(alias);
        let t = self.get_union_type_ex(&types, union_reduction::LITERAL, alias, arguments, 0);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_intersection_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let alias = self.get_alias_symbol_for_type_node(node);
        let types: Vec<TypeId> =
            self.elements(node, F::Types).into_iter().map(|n| self.get_type_from_type_node(n)).collect();
        let empty_index = if types.len() == 2 {
            types.iter().position(|&t| t == self.intrinsics.empty_type_literal)
        } else {
            None
        };
        let other = empty_index.map_or(self.intrinsics.unknown, |i| types[1 - i]);
        let flags = self.flags(other);
        let no_supertype_reduction = flags & (tf::STRING | tf::NUMBER | tf::BIG_INT) != 0
            || flags & tf::TEMPLATE_LITERAL != 0 && self.is_pattern_literal_type(other);
        let arguments = self.get_type_arguments_for_alias_symbol(alias);
        let t = self.get_intersection_type_ex(&types, u32::from(no_supertype_reduction), alias, arguments);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    pub(crate) fn get_array_element_type_node(&self, mut node: Node) -> Node {
        loop {
            match self.kind(node) {
                k::PARENTHESIZED_TYPE => node = self.type_node(node),
                k::TUPLE_TYPE => {
                    let elements = self.elements(node, F::Elements);
                    if elements.len() == 1 {
                        let element = elements[0];
                        if self.kind(element) == k::REST_TYPE
                            || self.kind(element) == k::NAMED_TUPLE_MEMBER && self.child(element, F::DotDotDotToken).is_some()
                        {
                            node = self.type_node(element);
                            continue;
                        }
                    }
                    return Node::NONE;
                }
                k::ARRAY_TYPE => return self.child(node, F::ElementType),
                _ => return Node::NONE,
            }
        }
    }

    fn get_type_from_array_or_tuple_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let readonly = {
            let parent = self.parent(node);
            self.kind(parent) == k::TYPE_OPERATOR && self.tree(parent).node(parent.id).aux == u32::from(k::READONLY_KEYWORD)
        };
        let target = if self.get_array_element_type_node(node).is_some() {
            if readonly { self.global_readonly_array_type } else { self.global_array_type }
        } else {
            let members = self.elements(node, F::Elements);
            let flags: Vec<u32> = members.iter().map(|&e| self.get_tuple_element_flags(e)).collect();
            let named: Vec<Node> = members
                .iter()
                .map(|&m| if matches!(self.kind(m), k::NAMED_TUPLE_MEMBER | k::PARAMETER) { m } else { Node::NONE })
                .collect();
            self.get_tuple_target_type(&flags, readonly, &named)
        };
        let variadic = self.kind(node) == k::TUPLE_TYPE && {
            let members = self.elements(node, F::Elements);
            members.iter().any(|&e| self.get_tuple_element_flags(e) & ef::VARIADIC != 0)
        };
        let t = if target == self.intrinsics.empty_generic {
            self.intrinsics.empty_object
        } else if !variadic && self.is_deferred_type_reference_node(node, false) {
            if self.kind(node) == k::TUPLE_TYPE && self.elements(node, F::Elements).is_empty() {
                target
            } else {
                self.create_deferred_type_reference(target, node, 0, 0, None)
            }
        } else {
            let elements = if self.kind(node) == k::ARRAY_TYPE {
                let element = self.child(node, F::ElementType);
                vec![self.get_type_from_type_node(element)]
            } else {
                self.elements(node, F::Elements).into_iter().map(|n| self.get_type_from_type_node(n)).collect()
            };
            self.create_normalized_type_reference(target, elements)
        };
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_named_tuple_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let inner = self.type_node(node);
        let t = if self.child(node, F::DotDotDotToken).is_some() {
            self.get_type_from_rest_type_node(node)
        } else {
            let t = self.get_type_from_type_node(inner);
            let optional = self.child(node, F::QuestionToken).is_some();
            self.add_optionality(t, true, optional)
        };
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_rest_type_node(&mut self, node: Node) -> TypeId {
        let inner = self.type_node(node);
        let element = self.get_array_element_type_node(inner);
        let at = if element.is_some() { element } else { inner };
        self.get_type_from_type_node(at)
    }

    pub(crate) fn create_normalized_type_reference(&mut self, target: TypeId, type_arguments: Vec<TypeId>) -> TypeId {
        if self.object_flags(target) & of::TUPLE != 0 {
            return self.create_normalized_tuple_type(target, type_arguments);
        }
        self.create_type_reference(target, Some(type_arguments.into()))
    }

    pub(crate) fn create_array_type(&mut self, element_type: TypeId, readonly: bool) -> TypeId {
        let target = if readonly { self.global_readonly_array_type } else { self.global_array_type };
        self.create_type_from_generic_global_type(target, vec![element_type])
    }

    pub(crate) fn get_template_literal_type(&mut self, texts: &[Atom], types: &[TypeId]) -> TypeId {
        if let Some(union) = types.iter().position(|&t| self.flags(t) & (tf::NEVER | tf::UNION) != 0) {
            if !self.check_cross_product_union(types) {
                return self.intrinsics.error;
            }
            return self.map_type(types[union], |c, t| {
                let mut replaced = types.to_vec();
                replaced[union] = t;
                c.get_template_literal_type(texts, &replaced)
            });
        }
        if types.contains(&self.intrinsics.wildcard) {
            return self.intrinsics.wildcard;
        }
        let mut new_types = Vec::new();
        let mut new_texts = Vec::new();
        let mut text = self.atoms.get(texts[0]).to_vec();
        if !self.add_template_spans(texts, types, &mut new_texts, &mut new_types, &mut text) {
            return self.intrinsics.string;
        }
        if new_types.is_empty() {
            let atom = self.atoms.intern(&text);
            return self.get_string_literal_type(atom);
        }
        new_texts.push(self.atoms.intern(&text));
        if new_texts.iter().all(|&t| self.atoms.get(t).is_empty()) {
            if new_types.iter().all(|&t| self.flags(t) & tf::STRING != 0) {
                return self.intrinsics.string;
            }
            if new_types.len() == 1 && self.is_pattern_literal_type(new_types[0]) {
                return new_types[0];
            }
        }
        let key = (new_types, new_texts);
        if let Some(&t) = self.template_literal_types.get(&key) {
            return t;
        }
        let t = self.create_type(tf::TEMPLATE_LITERAL);
        self.ty_mut(t).data = TypeData::TemplateLiteral { texts: key.1.clone().into(), types: key.0.clone().into() };
        self.template_literal_types.insert(key, t);
        t
    }

    /// Joins the literal placeholders into the text around them; false for one a template cannot
    /// hold.
    fn add_template_spans(
        &mut self,
        texts: &[Atom],
        types: &[TypeId],
        new_texts: &mut Vec<Atom>,
        new_types: &mut Vec<TypeId>,
        text: &mut Vec<u16>,
    ) -> bool {
        for (i, &t) in types.iter().enumerate() {
            let flags = self.flags(t);
            if flags & (tf::LITERAL | tf::NULL | tf::UNDEFINED) != 0 {
                let written = self.template_string_for_type(t);
                text.extend(written);
                text.extend_from_slice(self.atoms.get(texts[i + 1]));
            } else if let TypeData::TemplateLiteral { texts: inner_texts, types: inner_types } = &self.ty(t).data {
                let (inner_texts, inner_types) = (inner_texts.clone(), inner_types.clone());
                text.extend_from_slice(self.atoms.get(inner_texts[0]));
                if !self.add_template_spans(&inner_texts, &inner_types, new_texts, new_types, text) {
                    return false;
                }
                text.extend_from_slice(self.atoms.get(texts[i + 1]));
            } else if self.is_generic_index_type(t) || self.is_pattern_literal_placeholder_type(t) {
                new_types.push(t);
                new_texts.push(self.atoms.intern(text));
                *text = self.atoms.get(texts[i + 1]).to_vec();
            } else {
                return false;
            }
        }
        true
    }

    pub(crate) fn template_string_for_type(&mut self, t: TypeId) -> Vec<u16> {
        match self.literal_value(t) {
            Some(&LiteralValue::String(value)) => self.atoms.get(value).to_vec(),
            Some(&LiteralValue::Number(value)) => number_to_string(value),
            Some(&LiteralValue::BigInt(negative, digits)) => {
                let mut out = Vec::new();
                if negative && self.atoms.get(digits) != [u16::from(b'0')] {
                    out.push(u16::from(b'-'));
                }
                out.extend_from_slice(self.atoms.get(digits));
                out
            }
            None => self.intrinsic_name(t).encode_utf16().collect(),
        }
    }

    fn get_type_from_template_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let head = self.child(node, F::Head);
        let mut texts = vec![self.text(head)];
        let mut types = Vec::new();
        let spans = self.elements(node, F::TemplateSpans);
        for &span in &spans {
            let literal = self.child(span, F::Literal);
            texts.push(self.text(literal));
        }
        for span in spans {
            let type_node = self.type_node(span);
            types.push(self.get_type_from_type_node(type_node));
        }
        let t = self.get_template_literal_type(&texts, &types);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    pub(crate) fn create_type_from_generic_global_type(&mut self, target: TypeId, arguments: Vec<TypeId>) -> TypeId {
        if target != self.intrinsics.empty_generic {
            self.create_type_reference(target, Some(arguments.into()))
        } else {
            self.intrinsics.empty_object
        }
    }

    pub(crate) fn is_deferred_type_reference_node(&mut self, node: Node, has_default_type_arguments: bool) -> bool {
        self.get_alias_symbol_for_type_node(node) != 0
            || self.is_resolved_by_type_alias(node)
                && match self.kind(node) {
                    k::ARRAY_TYPE => self.may_resolve_type_alias(self.child(node, F::ElementType)),
                    k::TUPLE_TYPE => self.elements(node, F::Elements).into_iter().any(|e| self.may_resolve_type_alias(e)),
                    _ => {
                        has_default_type_arguments
                            || self.elements(node, F::TypeArguments).into_iter().any(|e| self.may_resolve_type_alias(e))
                    }
                }
    }

    fn is_resolved_by_type_alias(&self, node: Node) -> bool {
        let mut node = node;
        loop {
            let parent = self.parent(node);
            match self.kind(parent) {
                k::PARENTHESIZED_TYPE
                | k::NAMED_TUPLE_MEMBER
                | k::TYPE_REFERENCE
                | k::UNION_TYPE
                | k::INTERSECTION_TYPE
                | k::INDEXED_ACCESS_TYPE
                | k::TYPE_OPERATOR
                | k::CONDITIONAL_TYPE => node = parent,
                k::TYPE_ALIAS_DECLARATION => return true,
                _ => return false,
            }
        }
    }

    fn may_resolve_type_alias(&self, node: Node) -> bool {
        match self.kind(node) {
            k::TYPE_QUERY | k::IMPORT_TYPE => true,
            k::TYPE_REFERENCE => !self.is_in_js_file(node) || self.unported("JSDoc alias reference"),
            k::TYPE_OPERATOR => {
                self.tree(node).node(node.id).aux != u32::from(k::UNIQUE_KEYWORD)
                    && self.may_resolve_type_alias(self.type_node(node))
            }
            k::PARENTHESIZED_TYPE | k::OPTIONAL_TYPE | k::NAMED_TUPLE_MEMBER | k::JS_DOC_OPTIONAL_TYPE
            | k::JS_DOC_NULLABLE_TYPE | k::JS_DOC_NON_NULLABLE_TYPE | k::JS_DOC_TYPE_EXPRESSION => {
                self.may_resolve_type_alias(self.type_node(node))
            }
            k::REST_TYPE => {
                let inner = self.type_node(node);
                self.kind(inner) != k::ARRAY_TYPE || self.may_resolve_type_alias(self.child(inner, F::ElementType))
            }
            k::UNION_TYPE | k::INTERSECTION_TYPE => {
                self.elements(node, F::Types).into_iter().any(|t| self.may_resolve_type_alias(t))
            }
            k::INDEXED_ACCESS_TYPE => {
                self.may_resolve_type_alias(self.child(node, F::ObjectType))
                    || self.may_resolve_type_alias(self.child(node, F::IndexType))
            }
            k::CONDITIONAL_TYPE => {
                self.may_resolve_type_alias(self.child(node, F::CheckType))
                    || self.may_resolve_type_alias(self.child(node, F::ExtendsType))
                    || self.may_resolve_type_alias(self.child(node, F::TrueType))
                    || self.may_resolve_type_alias(self.child(node, F::FalseType))
            }
            _ => false,
        }
    }

    pub(crate) fn create_deferred_type_reference(
        &mut self,
        target: TypeId,
        node: Node,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let (mut alias_symbol, mut alias_type_arguments) = (alias_symbol, alias_type_arguments);
        if alias_symbol == 0 {
            alias_symbol = self.get_alias_symbol_for_type_node(node);
            let local = self.get_type_arguments_for_alias_symbol(alias_symbol);
            alias_type_arguments = if mapper != 0 { self.instantiate_type_list(local, mapper) } else { local };
        }
        let symbol = self.ty(target).symbol;
        let t = self.create_object_type(of::REFERENCE, symbol);
        if alias_symbol != 0 {
            self.ty_mut(t).alias = Some(std::rc::Rc::new(Alias { symbol: alias_symbol, type_arguments: alias_type_arguments }));
        }
        let o = self.object_mut(t);
        o.target = target;
        o.node = node;
        o.mapper = mapper;
        t
    }

    fn get_type_from_type_literal_or_function_or_constructor_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let alias = self.get_alias_symbol_for_type_node(node);
        let symbol = self.node_symbol(node);
        let empty = symbol == 0 || {
            let members = self.get_members_of_symbol(symbol);
            self.table_len(members) == 0 && alias == 0
        };
        let t = if empty {
            self.intrinsics.empty_type_literal
        } else {
            let mut t = self.create_object_type(of::ANONYMOUS, symbol);
            if alias != 0 {
                let type_arguments = self.get_type_arguments_for_alias_symbol(alias);
                self.ty_mut(t).alias = Some(std::rc::Rc::new(Alias { symbol: alias, type_arguments }));
            }
            if self.kind(node) == k::JS_DOC_TYPE_LITERAL {
                if self.tree(node).node(node.id).bits & rustaco_ts_syntax::ast::bits::ARRAY_TYPE != 0 {
                    t = self.create_array_type(t, false);
                }
            }
            t
        };
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn get_type_from_type_operator_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let operator = self.tree(node).node(node.id).aux;
        let inner = self.type_node(node);
        let t = if operator == u32::from(k::KEY_OF_KEYWORD) {
            let from = self.get_type_from_type_node(inner);
            self.get_index_type(from)
        } else if operator == u32::from(k::UNIQUE_KEYWORD) {
            if self.kind(inner) == k::SYMBOL_KEYWORD {
                let mut parent = self.parent(node);
                while self.kind(parent) == k::PARENTHESIZED_TYPE {
                    parent = self.parent(parent);
                }
                self.get_es_symbol_like_type_for_node(parent)
            } else {
                self.intrinsics.error
            }
        } else {
            self.get_type_from_type_node(inner)
        };
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    pub(crate) fn get_es_symbol_like_type_for_node(&mut self, node: Node) -> TypeId {
        if self.is_in_js_file(node) && self.kind(node) == k::JS_DOC_TYPE_EXPRESSION {
            self.unported("JSDoc unique symbol");
        }
        if self.is_valid_es_symbol_declaration(node) {
            let symbol = self.get_symbol_of_declaration(node);
            if symbol != 0 {
                if let Some(t) = self.links(symbol).unique_es_symbol_type {
                    return t;
                }
                let name = {
                    let mut name = super::declared::utf16("__@");
                    name.extend_from_slice(self.atoms.get(self.symbol(symbol).name));
                    name.extend(super::declared::utf16(&format!("@{symbol}")));
                    self.atoms.intern(&name)
                };
                let t = self.create_type(tf::UNIQUE_ES_SYMBOL);
                let ty = self.ty_mut(t);
                ty.symbol = symbol;
                ty.data = TypeData::UniqueSymbol { escaped_name: name };
                self.links_mut(symbol).unique_es_symbol_type = Some(t);
                return t;
            }
        }
        self.intrinsics.es_symbol
    }

    fn is_valid_es_symbol_declaration(&self, node: Node) -> bool {
        match self.kind(node) {
            k::VARIABLE_DECLARATION => {
                self.kind(self.name(node)) == k::IDENTIFIER
                    && self.kind(self.parent(node)) == k::VARIABLE_DECLARATION_LIST
                    && self.kind(self.parent(self.parent(node))) == k::VARIABLE_STATEMENT
                    && self.node_flags(self.parent(node)) & node_flags::CONST != 0
            }
            k::PROPERTY_DECLARATION => u::has_syntactic_modifier(self.tree(node), node.id, 8) && u::is_static(self.tree(node), node.id),
            k::PROPERTY_SIGNATURE => u::has_syntactic_modifier(self.tree(node), node.id, 8),
            _ => false,
        }
    }

    pub(crate) fn get_type_from_index_access(&mut self, _a: TypeId, _b: Atom) -> TypeId {
        self.unported("indexed access by name")
    }
}
