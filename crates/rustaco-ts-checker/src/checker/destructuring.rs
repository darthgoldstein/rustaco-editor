//! Binding patterns and destructuring assignments.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::index_types::access;
use super::iteration::iteration_use as iu;
use super::Checker;
use crate::generated::flags::{
    check_mode as cm, element_flags as ef, object_flags as of, symbol_flags as sf, type_facts as facts, type_flags as tf,
    union_reduction,
};

impl<'p> Checker<'p> {
    fn is_binding_pattern_node(&self, node: Node) -> bool {
        node.is_some() && matches!(self.kind(node), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
    }

    pub(crate) fn get_type_for_binding_element_parent(&mut self, node: Node, check_mode: u32) -> Option<TypeId> {
        if check_mode == 0 {
            let symbol = self.get_symbol_of_declaration(node);
            if symbol != 0 {
                if let Some(t) = self.links(symbol).type_ {
                    return Some(t);
                }
            }
        }
        self.get_type_for_variable_like_declaration(node, false, check_mode)
    }

    fn get_rest_type(&mut self, source: TypeId, omitted: &[Node], symbol: SymbolId) -> TypeId {
        let source = self.filter_type(source, |c, t| c.flags(t) & tf::NULLABLE == 0);
        if self.flags(source) & tf::NEVER != 0 {
            return self.intrinsics.empty_object;
        }
        if self.flags(source) & tf::UNION != 0 {
            return self.map_type(source, |c, t| c.get_rest_type(t, omitted, symbol));
        }
        let names: Vec<TypeId> = omitted.iter().map(|&n| self.get_literal_type_from_property_name(n)).collect();
        let mut omit_key = self.get_union_type(&names);
        let mut spreadable = Vec::new();
        let mut unspreadable_keys = Vec::new();
        for &property in self.get_properties_of_type(source).iter() {
            let key = self.get_literal_type_from_property(property, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
            if !self.is_type_assignable_to(key, omit_key)
                && self.get_declaration_modifier_flags_from_symbol(property, false)
                    & crate::generated::flags::modifier_flags::NON_PUBLIC_ACCESSIBILITY_MODIFIER
                    == 0
                && self.is_spreadable_property(property)
            {
                spreadable.push(property);
            } else {
                unspreadable_keys.push(key);
            }
        }
        if self.is_generic_object_type(source) || self.is_generic_index_type(omit_key) {
            if !unspreadable_keys.is_empty() {
                let mut types = vec![omit_key];
                types.extend(unspreadable_keys);
                omit_key = self.get_union_type(&types);
            }
            if self.flags(omit_key) & tf::NEVER != 0 {
                return source;
            }
            let omit = self.get_global_type_alias_symbol("Omit", 2);
            if omit == 0 {
                return self.intrinsics.error;
            }
            return self.get_type_alias_instantiation(omit, Some(vec![source, omit_key]), 0, None);
        }
        let members = self.create_symbol_table();
        for property in spreadable {
            let spread = self.get_spread_symbol(property, false);
            let name = self.symbol(property).name;
            self.table_set(members, name, spread);
        }
        let infos = self.get_index_infos_of_type(source);
        let result = self.create_anonymous_type(symbol, members, empty_list(), empty_list(), infos);
        self.ty_mut(result).object_flags |= of::OBJECT_REST_TYPE;
        result
    }

    /// `getFlowTypeOfDestructuring`: the declared type, unless the value the pattern takes apart could be
    /// narrowed where it is written.
    fn get_flow_type_of_destructuring(&mut self, node: Node, declared: TypeId) -> TypeId {
        if self.flags(declared) & (tf::UNION | tf::UNKNOWN | tf::INSTANTIABLE) == 0 {
            return declared;
        }
        let reference = self.synthetic_element_access(node);
        if reference.is_none() {
            return declared;
        }
        self.get_flow_type_of_reference(reference, declared, declared, Node::NONE)
    }

    /// `getSyntheticElementAccess`: `value["name"]` for the value a pattern element takes out of `value`.
    fn synthetic_element_access(&mut self, node: Node) -> Node {
        let base = self.parent_element_access(node);
        if base.is_none() {
            return Node::NONE;
        }
        let flow = self.flow_node_of(base);
        if flow == 0 {
            return Node::NONE;
        }
        let parent = self.parent(node);
        let name = if self.kind(node) == k::BINDING_ELEMENT && self.kind(parent) == k::OBJECT_BINDING_PATTERN {
            let name = self.child(node, F::PropertyName);
            Some(if name.is_some() { name } else { self.name(node) })
        } else if matches!(self.kind(node), k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT) {
            Some(self.name(node))
        } else {
            None
        };
        let name = match name {
            Some(name) => {
                let t = self.get_literal_type_from_property_name(name);
                if self.flags(t) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) == 0 {
                    return Node::NONE;
                }
                let atom = self.get_property_name_from_type(t);
                self.atoms.get(atom).to_vec()
            }
            None => {
                let index = self.elements(parent, F::Elements).iter().position(|&e| e == node).unwrap_or(0);
                super::declared::utf16(&index.to_string())
            }
        };
        if name.is_empty() {
            return Node::NONE;
        }
        self.synthetic_accesses.push(SyntheticAccess { base, name, flow, location: node });
        Node { file: super::data::SYNTHETIC_NODE, id: self.synthetic_accesses.len() as u32 }
    }

    fn parent_element_access(&mut self, node: Node) -> Node {
        let ancestor = self.parent(self.parent(node));
        match self.kind(ancestor) {
            k::BINDING_ELEMENT | k::PROPERTY_ASSIGNMENT => self.synthetic_element_access(ancestor),
            k::ARRAY_LITERAL_EXPRESSION => {
                let parent = self.parent(node);
                self.synthetic_element_access(parent)
            }
            k::VARIABLE_DECLARATION => self.initializer(ancestor),
            k::BINARY_EXPRESSION => self.child(ancestor, F::Right),
            _ => Node::NONE,
        }
    }

    pub(crate) fn get_type_for_binding_element(&mut self, declaration: Node) -> Option<TypeId> {
        let check_mode =
            if self.child(declaration, F::DotDotDotToken).is_some() { cm::REST_BINDING_ELEMENT } else { 0 };
        let container = self.parent(self.parent(declaration));
        let parent_type = self.get_type_for_binding_element_parent(container, check_mode)?;
        Some(self.get_binding_element_type_from_parent_type(declaration, parent_type, false))
    }

    fn is_generic_type_with_undefined_constraint(&mut self, t: TypeId) -> bool {
        self.flags(t) & tf::INSTANTIABLE != 0 && {
            let constraint = match self.get_base_constraint_of_type(t) {
                0 => self.intrinsics.unknown,
                c => c,
            };
            self.maybe_type_of_kind(constraint, tf::UNDEFINED)
        }
    }

    pub(crate) fn get_non_undefined_type(&mut self, t: TypeId) -> TypeId {
        let mut source = t;
        if self.some_type(t, |c, t| c.is_generic_type_with_undefined_constraint(t)) {
            source = self.map_type(t, |c, t| {
                if c.flags(t) & tf::INSTANTIABLE != 0 {
                    c.get_base_constraint_or_type(t)
                } else {
                    t
                }
            });
        }
        self.get_type_with_facts(source, facts::NE_UNDEFINED)
    }

    fn type_of_initializer(&mut self, node: Node) -> TypeId {
        match self.node_links(node).resolved_type {
            Some(t) => t,
            None => self.get_type_of_expression(node),
        }
    }

    pub(crate) fn get_binding_element_type_from_parent_type(
        &mut self,
        declaration: Node,
        parent_type: TypeId,
        no_tuple_bounds_check: bool,
    ) -> TypeId {
        if self.flags(parent_type) & tf::ANY != 0 {
            return parent_type;
        }
        let mut parent_type = parent_type;
        let pattern = self.parent(declaration);
        let strict = self.strict_null_checks();
        let root = self.walk_up_binding_elements_and_patterns(declaration);
        if strict && self.node_flags(declaration) & node_flags::AMBIENT != 0 && self.kind(root) == k::PARAMETER {
            parent_type = self.get_non_nullable_type(parent_type);
        } else {
            let container = self.parent(pattern);
            let initializer = if strict && self.has_only_expression_initializer(container) {
                self.initializer(container)
            } else {
                Node::NONE
            };
            if initializer.is_some() {
                let t = self.type_of_initializer(initializer);
                if !self.has_type_facts(t, facts::EQ_UNDEFINED) {
                    parent_type = self.get_type_with_facts(parent_type, facts::NE_UNDEFINED);
                }
            }
        }
        let access_flags = access::EXPRESSION_POSITION
            | if no_tuple_bounds_check || self.has_default_value(declaration) { access::ALLOW_MISSING } else { 0 };
        let dot_dot_dot = self.child(declaration, F::DotDotDotToken).is_some();
        let t = if self.kind(pattern) == k::OBJECT_BINDING_PATTERN {
            if dot_dot_dot {
                parent_type = self.get_reduced_type(parent_type);
                if self.flags(parent_type) & tf::UNKNOWN != 0 || !self.is_valid_spread_type(parent_type) {
                    self.error(declaration, d::Rest_types_may_only_be_created_from_object_types, &[]);
                    return self.intrinsics.error;
                }
                let mut members = Vec::new();
                for element in self.elements(pattern, F::Elements) {
                    if self.child(element, F::DotDotDotToken).is_none() {
                        let property_name = self.child(element, F::PropertyName);
                        members.push(if property_name.is_some() { property_name } else { self.name(element) });
                    }
                }
                let symbol = self.node_symbol(declaration);
                self.get_rest_type(parent_type, &members, symbol)
            } else {
                let property_name = self.child(declaration, F::PropertyName);
                let name = if property_name.is_some() { property_name } else { self.name(declaration) };
                let index_type = self.get_literal_type_from_property_name(name);
                let declared = self
                    .get_indexed_access_type_at(parent_type, index_type, access_flags, name)
                    .unwrap_or(self.intrinsics.error);
                self.get_flow_type_of_destructuring(declaration, declared)
            }
        } else {
            let use_ = iu::ALLOWS_SYNC_ITERABLES
                | iu::DESTRUCTURING
                | if dot_dot_dot { 0 } else { iu::POSSIBLY_OUT_OF_BOUNDS };
            let undefined = self.intrinsics.undefined;
            let element_type = self.check_iterated_type_or_element_type(use_, parent_type, undefined, pattern);
            let index = self.elements(pattern, F::Elements).iter().position(|&e| e == declaration).unwrap_or(0);
            if dot_dot_dot {
                let constraint = self.map_type(parent_type, |c, t| {
                    if c.flags(t) & tf::INSTANTIABLE != 0 {
                        c.get_base_constraint_or_type(t)
                    } else {
                        t
                    }
                });
                if self.every_type(constraint, |c, t| c.is_tuple_type(t)) {
                    self.map_type(constraint, |c, t| c.slice_tuple_type(t, index, 0))
                } else {
                    self.create_array_type(element_type, false)
                }
            } else if self.is_array_like_type(parent_type) {
                let index_type = self.get_number_literal_type(index as f64);
                let name = self.name(declaration);
                let declared = self
                    .get_indexed_access_type_at(parent_type, index_type, access_flags, name)
                    .unwrap_or(self.intrinsics.error);
                self.get_flow_type_of_destructuring(declaration, declared)
            } else {
                element_type
            }
        };
        if self.initializer(declaration).is_none() {
            return t;
        }
        let root = self.walk_up_binding_elements_and_patterns(declaration);
        if self.get_effective_type_annotation_node(root).is_some() {
            return if strict && {
                let initialized = self.check_declaration_initializer(declaration, 0, None);
                !self.has_type_facts(initialized, facts::IS_UNDEFINED)
            } {
                self.get_non_undefined_type(t)
            } else {
                t
            };
        }
        let defined = self.get_non_undefined_type(t);
        let initialized = self.check_declaration_initializer(declaration, 0, None);
        let union = self.get_union_type_ex(&[defined, initialized], union_reduction::SUBTYPE, 0, None, 0);
        self.widen_type_inferred_from_initializer(declaration, union)
    }

    fn get_type_from_binding_element(&mut self, element: Node, include_pattern: bool, report: bool) -> TypeId {
        let name = self.name(element);
        if self.initializer(element).is_some() {
            let contextual = if self.is_binding_pattern_node(name) {
                self.get_type_from_binding_pattern(name, true, false)
            } else {
                self.intrinsics.unknown
            };
            let initialized = self.check_declaration_initializer(element, 0, Some(contextual));
            let widened = self.get_widened_literal_type_for_initializer(element, initialized);
            return self.add_optionality(widened, false, true);
        }
        if self.is_binding_pattern_node(name) {
            return self.get_type_from_binding_pattern(name, include_pattern, report);
        }
        if report && !self.declaration_belongs_to_private_ambient_member(element) {
            let any = self.intrinsics.any;
            self.report_implicit_any(element, any, None);
        }
        if include_pattern {
            self.intrinsics.non_inferrable_any
        } else {
            self.intrinsics.any
        }
    }

    fn get_type_from_object_binding_pattern(&mut self, pattern: Node, include_pattern: bool, report: bool) -> TypeId {
        let members = self.create_symbol_table();
        let mut string_index = None;
        let mut object_flags = of::OBJECT_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        for element in self.elements(pattern, F::Elements) {
            let property_name = self.child(element, F::PropertyName);
            let name = if property_name.is_some() { property_name } else { self.name(element) };
            if self.child(element, F::DotDotDotToken).is_some() {
                let (string, any) = (self.intrinsics.string, self.intrinsics.any);
                string_index = Some(self.create_index_info(string, any, false, Node::NONE, 0));
                continue;
            }
            let name_type = self.get_literal_type_from_property_name(name);
            if !self.is_type_usable_as_property_name(name_type) {
                object_flags |= of::OBJECT_LITERAL_PATTERN_WITH_COMPUTED_PROPERTIES;
                continue;
            }
            let text = self.get_property_name_from_type(name_type);
            let flags = sf::PROPERTY | if self.initializer(element).is_some() { sf::OPTIONAL } else { 0 };
            let symbol = self.create_symbol(flags, text);
            let t = self.get_type_from_binding_element(element, include_pattern, report);
            self.links_mut(symbol).type_ = Some(t);
            self.table_set(members, text, symbol);
        }
        let infos: Vec<IndexInfoId> = string_index.into_iter().collect();
        let result = self.create_anonymous_type(0, members, empty_list(), empty_list(), infos.into());
        self.ty_mut(result).object_flags |= object_flags;
        if include_pattern {
            self.binding_pattern_types.insert(result, pattern);
            self.ty_mut(result).object_flags |= of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        }
        result
    }

    fn get_type_from_array_binding_pattern(&mut self, pattern: Node, include_pattern: bool, report: bool) -> TypeId {
        let elements = self.elements(pattern, F::Elements);
        let rest = elements
            .last()
            .copied()
            .filter(|&e| self.kind(e) == k::BINDING_ELEMENT && self.child(e, F::DotDotDotToken).is_some());
        if elements.is_empty() || elements.len() == 1 && rest.is_some() {
            let any = self.intrinsics.any;
            return if self.program.options.emit_script_target() >= 2 {
                self.create_iterable_type(any)
            } else {
                self.any_array_type
            };
        }
        let mut element_types = Vec::with_capacity(elements.len());
        for &element in &elements {
            element_types.push(if self.kind(element) == k::OMITTED_EXPRESSION {
                self.intrinsics.any
            } else {
                self.get_type_from_binding_element(element, include_pattern, report)
            });
        }
        let mut min_length = 0;
        for (i, &element) in elements.iter().enumerate().rev() {
            if !(Some(element) == rest || self.kind(element) == k::OMITTED_EXPRESSION || self.has_default_value(element)) {
                min_length = i + 1;
                break;
            }
        }
        let flags: Vec<u32> = elements
            .iter()
            .enumerate()
            .map(|(i, &e)| if Some(e) == rest { ef::REST } else if i >= min_length { ef::OPTIONAL } else { ef::REQUIRED })
            .collect();
        let mut result = self.create_tuple_type(element_types, Some(flags), false, Vec::new());
        if include_pattern {
            result = self.clone_type_reference(result);
            self.binding_pattern_types.insert(result, pattern);
            self.ty_mut(result).object_flags |= of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        }
        result
    }

    pub(crate) fn create_iterable_type(&mut self, iterated: TypeId) -> TypeId {
        let mut iterable = self.get_global_type_or_zero("Iterable", 3);
        if iterable == 0 {
            iterable = self.get_global_type("Iterable", 3, true);
        }
        let (void, undefined) = (self.intrinsics.void, self.intrinsics.undefined);
        self.create_type_from_generic_global_type(iterable, vec![iterated, void, undefined])
    }

    pub(crate) fn get_type_from_binding_pattern(&mut self, pattern: Node, include_pattern: bool, report: bool) -> TypeId {
        if include_pattern {
            self.contextual_binding_patterns.push(pattern);
        }
        let result = if self.kind(pattern) == k::OBJECT_BINDING_PATTERN {
            self.get_type_from_object_binding_pattern(pattern, include_pattern, report)
        } else {
            self.get_type_from_array_binding_pattern(pattern, include_pattern, report)
        };
        if include_pattern {
            self.contextual_binding_patterns.pop();
        }
        result
    }

    /// `assignBindingElementTypes`: of a contextually typed parameter that is a pattern.
    pub(crate) fn assign_binding_element_types(&mut self, pattern: Node, parent_type: TypeId) {
        for element in self.elements(pattern, F::Elements) {
            if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            }
            let t = self.get_binding_element_type_from_parent_type(element, parent_type, false);
            let name = self.name(element);
            if self.kind(name) == k::IDENTIFIER {
                let symbol = self.get_symbol_of_declaration(element);
                self.links_mut(symbol).type_ = Some(t);
            } else {
                self.assign_binding_element_types(name, t);
            }
        }
    }

    pub(crate) fn get_contextual_type_for_binding_element(&mut self, declaration: Node, flags: u32) -> Option<TypeId> {
        let container = self.parent(self.parent(declaration));
        let property_name = self.child(declaration, F::PropertyName);
        let name = if property_name.is_some() { property_name } else { self.name(declaration) };
        let mut parent_type = self.get_contextual_type_for_variable_like_declaration(container, flags);
        if parent_type.is_none() && self.kind(container) != k::BINDING_ELEMENT && self.initializer(container).is_some() {
            let mode = if self.child(declaration, F::DotDotDotToken).is_some() { cm::REST_BINDING_ELEMENT } else { 0 };
            parent_type = Some(self.check_declaration_initializer(container, mode, None));
        }
        let parent_type = parent_type?;
        let computed = self.kind(name) == k::COMPUTED_PROPERTY_NAME && {
            let expression = self.expression(name);
            !matches!(self.kind(expression), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
        };
        if self.is_binding_pattern_node(name) || computed {
            return None;
        }
        let container_name = self.name(container);
        if self.kind(container_name) == k::ARRAY_BINDING_PATTERN {
            let pattern = self.parent(declaration);
            let index = self.elements(pattern, F::Elements).iter().position(|&e| e == declaration)?;
            return self.get_contextual_type_for_element_expression(Some(parent_type), index as isize, None, None, None);
        }
        let name_type = self.get_literal_type_from_property_name(name);
        if self.is_type_usable_as_property_name(name_type) {
            let text = self.get_property_name_from_type(name_type);
            return self.get_type_of_property_of_type(parent_type, text);
        }
        None
    }

    // ---- assignment patterns ------------------------------------------------------------------

    pub(crate) fn check_destructuring_assignment(
        &mut self,
        expression_or_assignment: Node,
        source: TypeId,
        mode: u32,
    ) -> TypeId {
        let mut source = source;
        let mut target = expression_or_assignment;
        if self.kind(expression_or_assignment) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
            let initializer = self.child(expression_or_assignment, F::ObjectAssignmentInitializer);
            let name = self.name(expression_or_assignment);
            if initializer.is_some() {
                if self.strict_null_checks() {
                    let t = self.check_expression(initializer, 0);
                    if !self.has_type_facts(t, facts::IS_UNDEFINED) {
                        source = self.get_type_with_facts(source, facts::NE_UNDEFINED);
                    }
                }
                let token = self.child(expression_or_assignment, F::EqualsToken);
                self.check_binary_like_expression(name, token, initializer, mode, Node::NONE);
            }
            target = name;
        }
        if self.kind(target) == k::BINARY_EXPRESSION && self.operator(target) == k::EQUALS_TOKEN {
            self.check_binary_expression(target, mode);
            target = self.child(target, F::Left);
            if self.strict_null_checks() {
                source = self.get_type_with_facts(source, facts::NE_UNDEFINED);
            }
        }
        match self.kind(target) {
            k::OBJECT_LITERAL_EXPRESSION => self.check_object_literal_assignment(target, source),
            k::ARRAY_LITERAL_EXPRESSION => self.check_array_literal_assignment(target, source, mode),
            _ => self.check_reference_assignment(target, source, mode),
        }
    }

    fn check_object_literal_assignment(&mut self, node: Node, source: TypeId) -> TypeId {
        let properties = self.elements(node, F::Properties);
        if self.strict_null_checks() && properties.is_empty() {
            return self.check_non_null_type(source, node);
        }
        for i in 0..properties.len() {
            self.check_object_literal_destructuring_property(node, source, i, &properties);
        }
        source
    }

    fn check_object_literal_destructuring_property(
        &mut self,
        node: Node,
        object: TypeId,
        index: usize,
        properties: &[Node],
    ) {
        let property = properties[index];
        match self.kind(property) {
            k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let name = self.name(property);
                let name_type = self.get_literal_type_from_property_name(name);
                if self.is_type_usable_as_property_name(name_type) {
                    let text = self.get_property_name_from_type(name_type);
                    let found = self.get_property_of_type(object, text);
                    if found != 0 {
                        self.mark_property_as_referenced(found, property, Node::NONE, None);
                        self.check_property_accessibility(property, false, true, object, found);
                    }
                }
                let flags = access::EXPRESSION_POSITION
                    | if self.has_default_value(property) { access::ALLOW_MISSING } else { 0 };
                let element = self
                    .get_indexed_access_type_at(object, name_type, flags, name)
                    .unwrap_or(self.intrinsics.unknown);
                let t = self.get_flow_type_of_destructuring(property, element);
                let next = if self.kind(property) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
                    property
                } else {
                    self.initializer(property)
                };
                self.check_destructuring_assignment(next, t, 0);
            }
            k::SPREAD_ASSIGNMENT => {
                if index + 1 < properties.len() {
                    self.error(property, d::A_rest_element_must_be_last_in_a_destructuring_pattern, &[]);
                } else {
                    if self.program.options.emit_script_target() < 5 {
                        self.check_external_emit_helpers(property);
                    }
                    let mut names = Vec::new();
                    for &other in properties {
                        if self.kind(other) != k::SPREAD_ASSIGNMENT {
                            names.push(self.name(other));
                        }
                    }
                    let symbol = self.ty(object).symbol;
                    let t = self.get_rest_type(object, &names, symbol);
                    self.check_grammar_for_disallowed_trailing_comma(
                        node,
                        F::Properties,
                        d::A_rest_parameter_or_binding_pattern_may_not_have_a_trailing_comma,
                    );
                    let expression = self.expression(property);
                    self.check_destructuring_assignment(expression, t, 0);
                }
            }
            _ => {
                self.error(property, d::Property_assignment_expected, &[]);
            }
        }
    }

    fn check_array_literal_assignment(&mut self, node: Node, source: TypeId, mode: u32) -> TypeId {
        let elements = self.elements(node, F::Elements);
        if self.program.options.emit_script_target() < 2 && self.program.options.downlevel_iteration {
            self.check_external_emit_helpers(node);
        }
        let undefined = self.intrinsics.undefined;
        let base_use = iu::ALLOWS_SYNC_ITERABLES | iu::DESTRUCTURING;
        let possibly_out_of_bounds =
            self.check_iterated_type_or_element_type(base_use | iu::POSSIBLY_OUT_OF_BOUNDS, source, undefined, node);
        let mut in_bounds =
            (!self.program.options.no_unchecked_indexed_access).then_some(possibly_out_of_bounds);
        for i in 0..elements.len() {
            let mut t = possibly_out_of_bounds;
            if self.kind(elements[i]) == k::SPREAD_ELEMENT {
                t = match in_bounds {
                    Some(t) => t,
                    None => self.check_iterated_type_or_element_type(base_use, source, undefined, node),
                };
                in_bounds = Some(t);
            }
            self.check_array_literal_destructuring_element(node, source, i, &elements, t, mode);
        }
        source
    }

    fn check_array_literal_destructuring_element(
        &mut self,
        node: Node,
        source: TypeId,
        index: usize,
        elements: &[Node],
        element_type: TypeId,
        mode: u32,
    ) {
        let element = elements[index];
        if self.kind(element) == k::OMITTED_EXPRESSION {
            return;
        }
        if self.kind(element) != k::SPREAD_ELEMENT {
            let index_type = self.get_number_literal_type(index as f64);
            if self.is_array_like_type(source) {
                let has_default = self.has_default_value(element);
                let flags = access::EXPRESSION_POSITION | if has_default { access::ALLOW_MISSING } else { 0 };
                let accessed = self
                    .get_indexed_access_type_at(source, index_type, flags, element)
                    .unwrap_or(self.intrinsics.error);
                let assigned =
                    if has_default { self.get_type_with_facts(accessed, facts::NE_UNDEFINED) } else { accessed };
                let t = self.get_flow_type_of_destructuring(element, assigned);
                self.check_destructuring_assignment(element, t, mode);
            } else {
                self.check_destructuring_assignment(element, element_type, mode);
            }
            return;
        }
        if index + 1 < elements.len() {
            self.error(element, d::A_rest_element_must_be_last_in_a_destructuring_pattern, &[]);
            return;
        }
        let rest = self.expression(element);
        if self.kind(rest) == k::BINARY_EXPRESSION && self.operator(rest) == k::EQUALS_TOKEN {
            let token = self.child(rest, F::OperatorToken);
            self.error(token, d::A_rest_element_cannot_have_an_initializer, &[]);
            return;
        }
        self.check_grammar_for_disallowed_trailing_comma(
            node,
            F::Elements,
            d::A_rest_parameter_or_binding_pattern_may_not_have_a_trailing_comma,
        );
        let t = if self.every_type(source, |c, t| c.is_tuple_type(t)) {
            self.map_type(source, |c, t| c.slice_tuple_type(t, index, 0))
        } else {
            self.create_array_type(element_type, false)
        };
        self.check_destructuring_assignment(rest, t, mode);
    }

    fn check_reference_assignment(&mut self, target: Node, source: TypeId, mode: u32) -> TypeId {
        let target_type = self.check_expression(target, mode);
        let rest = self.kind(self.parent(target)) == k::SPREAD_ASSIGNMENT;
        let (invalid, optional) = if rest {
            (
                d::The_target_of_an_object_rest_assignment_must_be_a_variable_or_a_property_access,
                d::The_target_of_an_object_rest_assignment_may_not_be_an_optional_property_access,
            )
        } else {
            (
                d::The_left_hand_side_of_an_assignment_expression_must_be_a_variable_or_a_property_access,
                d::The_left_hand_side_of_an_assignment_expression_may_not_be_an_optional_property_access,
            )
        };
        if self.check_reference_expression(target, invalid, optional) {
            self.check_type_assignable_to_and_optionally_elaborate(source, target_type, target, target, None);
        }
        if self.kind(target) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.name(target);
            if self.kind(name) == k::PRIVATE_IDENTIFIER {
                let parent = self.parent(target);
                self.check_external_emit_helpers(parent);
            }
        }
        source
    }
}
