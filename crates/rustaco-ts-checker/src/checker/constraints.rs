//! Constraints of type parameters and other instantiable types, genericness, and the identities
//! that stop endlessly expanding comparisons.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::symbol_types::{Resolving, Target};
use super::Checker;
use crate::generated::flags::{intersection_flags, object_flags as of, symbol_flags as sf, type_flags as tf};

/// `getRecursionIdentity`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RecursionIdentity {
    Node(Node),
    Symbol(SymbolId),
    Type(TypeId),
    Root(usize),
}

impl<'p> Checker<'p> {
    /// `getBaseConstraintOfType`; 0 is none.
    pub(crate) fn get_base_constraint_of_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & (tf::INSTANTIABLE_NON_PRIMITIVE | tf::UNION_OR_INTERSECTION | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING)
            != 0
            || self.is_generic_tuple_type(t)
        {
            let constraint = self.get_resolved_base_constraint(t);
            return if constraint != self.intrinsics.no_constraint && constraint != self.intrinsics.circular_constraint {
                constraint
            } else {
                0
            };
        }
        if flags & tf::INDEX != 0 {
            self.intrinsics.string_number_symbol
        } else {
            0
        }
    }

    pub(crate) fn has_non_circular_base_constraint(&mut self, t: TypeId) -> bool {
        self.get_resolved_base_constraint(t) != self.intrinsics.circular_constraint
    }

    pub(crate) fn get_resolved_base_constraint(&mut self, t: TypeId) -> TypeId {
        if self.ty(t).resolved_base_constraint != 0 {
            return self.ty(t).resolved_base_constraint;
        }
        let mut stack = Vec::new();
        let result = self.get_immediate_base_constraint(t, &mut stack);
        self.ty_mut(t).resolved_base_constraint = result;
        result
    }

    fn get_immediate_base_constraint(&mut self, t: TypeId, stack: &mut Vec<RecursionIdentity>) -> TypeId {
        if self.ty(t).immediate_base_constraint == 0 {
            if !self.push_type_resolution(Target::Type(t), Resolving::ImmediateBaseConstraint) {
                return self.intrinsics.circular_constraint;
            }
            let mut result = 0;
            let identity = self.get_recursion_identity(t);
            if stack.len() < 10 || stack.len() < 50 && !stack.contains(&identity) {
                stack.push(identity);
                let simplified = self.get_simplified_type(t, false);
                result = self.compute_base_constraint(simplified, stack);
                stack.pop();
            }
            if !self.pop_type_resolution() {
                if self.flags(t) & tf::TYPE_PARAMETER != 0 {
                    if let Some(node) = self.get_constraint_declaration(t) {
                        let name = self.type_to_string(t);
                        let mut diagnostic = self.diagnostic_for_node(node, d::Type_parameter_0_has_a_circular_constraint, &[&name]);
                        let current = self.current_node;
                        if current.is_some() && !self.is_node_descendant_of(node, current) && !self.is_node_descendant_of(current, node) {
                            let related =
                                self.diagnostic_for_node(current, d::Circularity_originates_in_type_at_this_location, &[]);
                            diagnostic.related.push(related);
                        }
                        self.add_diagnostic(diagnostic);
                    }
                }
                result = self.intrinsics.circular_constraint;
            }
            if self.ty(t).immediate_base_constraint == 0 {
                let value = if result != 0 { result } else { self.intrinsics.no_constraint };
                self.ty_mut(t).immediate_base_constraint = value;
            }
        }
        self.ty(t).immediate_base_constraint
    }

    fn inner_base_constraint(&mut self, t: TypeId, stack: &mut Vec<RecursionIdentity>) -> TypeId {
        let c = self.get_immediate_base_constraint(t, stack);
        if c != self.intrinsics.no_constraint && c != self.intrinsics.circular_constraint {
            c
        } else {
            0
        }
    }

    fn compute_base_constraint(&mut self, t: TypeId, stack: &mut Vec<RecursionIdentity>) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::TYPE_PARAMETER != 0 {
            let constraint = self.get_constraint_from_type_parameter(t);
            return match constraint {
                Some(c) if !self.type_parameter(t).is_this_type => self.inner_base_constraint(c, stack),
                Some(c) => c,
                None => 0,
            };
        }
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            let types = self.types_of(t);
            let mut base_types = Vec::new();
            let mut different = false;
            for &part in &types {
                let base = self.inner_base_constraint(part, stack);
                if base != 0 {
                    different |= base != part;
                    base_types.push(base);
                } else {
                    different = true;
                }
            }
            if !different {
                return t;
            }
            return if flags & tf::UNION != 0 && base_types.len() == types.len() {
                self.get_union_type(&base_types)
            } else if flags & tf::INTERSECTION != 0 && !base_types.is_empty() {
                self.get_intersection_type(&base_types)
            } else {
                0
            };
        }
        if flags & tf::INDEX != 0 {
            return self.intrinsics.string_number_symbol;
        }
        if flags & tf::TEMPLATE_LITERAL != 0 {
            let (texts, types) = match &self.ty(t).data {
                TypeData::TemplateLiteral { texts, types } => (texts.clone(), types.clone()),
                _ => unreachable!(),
            };
            let constraints: Vec<TypeId> =
                types.iter().map(|&c| self.inner_base_constraint(c, stack)).filter(|&c| c != 0).collect();
            return if constraints.len() == types.len() {
                self.get_template_literal_type(&texts, &constraints)
            } else {
                self.intrinsics.string
            };
        }
        if flags & tf::STRING_MAPPING != 0 {
            let inner = match self.ty(t).data {
                TypeData::StringMapping { type_ } => type_,
                _ => unreachable!(),
            };
            let constraint = self.inner_base_constraint(inner, stack);
            let symbol = self.ty(t).symbol;
            return if constraint != 0 && constraint != inner {
                self.get_string_mapping_type(symbol, constraint)
            } else {
                self.intrinsics.string
            };
        }
        if flags & tf::INDEXED_ACCESS != 0 {
            let (object_type, index_type, access_flags) = match self.ty(t).data {
                TypeData::IndexedAccess { object_type, index_type, access_flags, .. } => {
                    (object_type, index_type, access_flags)
                }
                _ => unreachable!(),
            };
            if self.is_mapped_type_generic_indexed_access(t) {
                let substituted = self.substitute_indexed_mapped_type(object_type, index_type);
                return self.inner_base_constraint(substituted, stack);
            }
            let base_object = self.inner_base_constraint(object_type, stack);
            let base_index = self.inner_base_constraint(index_type, stack);
            if base_object != 0 && base_index != 0 {
                if let Some(access) = self.get_indexed_access_type_or_undefined(base_object, base_index, access_flags) {
                    return self.inner_base_constraint(access, stack);
                }
            }
            return 0;
        }
        if flags & tf::CONDITIONAL != 0 {
            let constraint = self.get_constraint_from_conditional_type(t);
            return if constraint != 0 { self.inner_base_constraint(constraint, stack) } else { 0 };
        }
        if flags & tf::SUBSTITUTION != 0 {
            let intersection = self.get_substitution_intersection(t);
            return self.inner_base_constraint(intersection, stack);
        }
        if self.is_generic_tuple_type(t) {
            // Map variadic elements to their constraints.
            let elements = self.get_element_types(t);
            let flags = self.tuple_element_flags(t);
            let mapped: Vec<TypeId> = elements
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    if self.flags(v) & tf::TYPE_PARAMETER != 0 && flags[i] & crate::generated::flags::element_flags::VARIADIC != 0 {
                        let constraint = self.inner_base_constraint(v, stack);
                        if constraint != 0 && constraint != v {
                            let every = self.every_type(constraint, |c, m| {
                                c.is_array_or_tuple_type(m) && !c.is_generic_tuple_type(m)
                            });
                            if every {
                                return constraint;
                            }
                        }
                    }
                    v
                })
                .collect();
            let target = self.object(t).target;
            let element_flags = self.tuple_element_flags(t).to_vec();
            let readonly = self.is_tuple_readonly(t);
            let named = self
                .object(target)
                .labeled_element_declarations
                .as_deref()
                .unwrap_or(&[])
                .to_vec();
            return self.create_tuple_type(mapped, Some(element_flags), readonly, named);
        }
        t
    }

    /// `getConstraintOfType`; 0 is none.
    pub(crate) fn get_constraint_of_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::TYPE_PARAMETER != 0 {
            self.get_constraint_of_type_parameter(t).unwrap_or(0)
        } else if flags & tf::INDEXED_ACCESS != 0 {
            self.get_constraint_of_indexed_access(t)
        } else if flags & tf::CONDITIONAL != 0 {
            self.get_constraint_of_conditional_type(t)
        } else {
            self.get_base_constraint_of_type(t)
        }
    }

    pub(crate) fn get_constraint_of_type_parameter(&mut self, t: TypeId) -> Option<TypeId> {
        if self.has_non_circular_base_constraint(t) {
            self.get_constraint_from_type_parameter(t)
        } else {
            None
        }
    }

    pub(crate) fn get_constraint_from_type_parameter(&mut self, t: TypeId) -> Option<TypeId> {
        if self.type_parameter(t).constraint == 0 {
            let target = self.type_parameter(t).target;
            let constraint = if target != 0 {
                match self.get_constraint_of_type_parameter(target) {
                    Some(c) => {
                        let mapper = self.type_parameter(t).mapper;
                        self.instantiate_type(c, mapper)
                    }
                    None => self.intrinsics.no_constraint,
                }
            } else {
                match self.get_constraint_declaration(t) {
                    None => self.get_inferred_type_parameter_constraint(t),
                    Some(node) => {
                        let mut constraint = self.get_type_from_type_node(node);
                        if self.flags(constraint) & tf::ANY != 0 && !self.is_error_type(constraint) {
                            let parent = self.parent(self.parent(node));
                            constraint = if self.kind(parent) == k::MAPPED_TYPE {
                                self.intrinsics.string_number_symbol
                            } else {
                                self.intrinsics.unknown
                            };
                        }
                        constraint
                    }
                }
            };
            self.type_parameter_mut(t).constraint = constraint;
        }
        let constraint = self.type_parameter(t).constraint;
        (constraint != self.intrinsics.no_constraint).then_some(constraint)
    }

    /// `getInferredTypeParameterConstraint`: of `infer T` in type positions.
    pub(crate) fn get_inferred_type_parameter_constraint(&mut self, t: TypeId) -> TypeId {
        let symbol = self.ty(t).symbol;
        let mut inferences = Vec::new();
        if symbol != 0 {
            for declaration in self.symbol(symbol).declarations.clone() {
                if self.kind(self.parent(declaration)) != k::INFER_TYPE {
                    continue;
                }
                // The `infer` type and the position it is written in, outside any parentheses.
                let mut child = self.parent(declaration);
                let mut grand_parent = self.parent(child);
                while self.kind(grand_parent) == k::PARENTHESIZED_TYPE {
                    child = grand_parent;
                    grand_parent = self.parent(grand_parent);
                }
                if let Some(inferred) = self.constraint_from_position(t, declaration, child, grand_parent) {
                    inferences.push(inferred);
                }
            }
        }
        if inferences.is_empty() {
            self.intrinsics.no_constraint
        } else {
            self.get_intersection_type(&inferences)
        }
    }

    fn constraint_from_position(
        &mut self,
        t: TypeId,
        declaration: Node,
        child: Node,
        grand_parent: Node,
    ) -> Option<TypeId> {
        let kind = self.kind(grand_parent);
        let rest = |c: &Self| c.child(grand_parent, F::DotDotDotToken).is_some();
        if kind == k::TYPE_REFERENCE {
            let parameters = self.type_parameters_of_reference_node(grand_parent)?;
            let index = self.elements(grand_parent, F::TypeArguments).iter().position(|&a| a == child)?;
            if index >= parameters.len() {
                return None;
            }
            let declared = self.get_constraint_of_type_parameter(parameters[index])?;
            let targets = (0..parameters.len())
                .map(|i| Thunk::TypeArgument { node: grand_parent, parameters: parameters.clone(), index: i })
                .collect::<Vec<_>>();
            let mapper = self.create_mapper(TypeMapper::Deferred { sources: parameters.clone(), targets: targets.into() });
            let constraint = self.instantiate_type(declared, mapper);
            return (constraint != t).then_some(constraint);
        }
        if kind == k::PARAMETER && rest(self) || kind == k::REST_TYPE || kind == k::NAMED_TUPLE_MEMBER && rest(self) {
            let unknown = self.intrinsics.unknown;
            return Some(self.create_array_type(unknown, false));
        }
        if kind == k::TEMPLATE_LITERAL_TYPE_SPAN {
            return Some(self.intrinsics.string);
        }
        if kind == k::TYPE_PARAMETER && self.kind(self.parent(grand_parent)) == k::MAPPED_TYPE {
            return Some(self.intrinsics.string_number_symbol);
        }
        if kind != k::MAPPED_TYPE {
            return None;
        }
        let template = self.type_node(grand_parent);
        if template.is_none() || self.skip_parentheses(template) != self.parent(declaration) {
            return None;
        }
        let conditional = self.parent(grand_parent);
        if self.kind(conditional) != k::CONDITIONAL_TYPE || self.child(conditional, F::ExtendsType) != grand_parent {
            return None;
        }
        let checked = self.child(conditional, F::CheckType);
        if self.kind(checked) != k::MAPPED_TYPE || self.type_node(checked).is_none() {
            return None;
        }
        let checked_type_node = self.type_node(checked);
        let node_type = self.get_type_from_type_node(checked_type_node);
        let parameter = self.child(checked, F::TypeParameter);
        let symbol = self.get_symbol_of_declaration(parameter);
        let declared = self.get_declared_type_of_type_parameter(symbol);
        let constraint_node = self.child(parameter, F::Constraint);
        let constraint = if constraint_node.is_some() {
            self.get_type_from_type_node(constraint_node)
        } else {
            self.intrinsics.string_number_symbol
        };
        let mapper = self.create_unary_mapper(declared, constraint);
        Some(self.instantiate_type(node_type, mapper))
    }

    /// `getConstraintDeclaration`: the constraint node of a type parameter's declarations.
    pub(crate) fn get_constraint_declaration(&mut self, t: TypeId) -> Option<Node> {
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return None;
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) != k::TYPE_PARAMETER {
                continue;
            }
            let constraint = self.child(declaration, F::Constraint);
            if constraint.is_some() {
                return Some(constraint);
            }
            let parent = self.parent(declaration);
            if self.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
                self.unported("JSDoc template constraints");
            }
        }
        None
    }

    pub(crate) fn get_effective_constraint_of_intersection(&mut self, types: &[TypeId], target_is_union: bool) -> TypeId {
        let mut constraints = Vec::new();
        let mut has_disjoint_domain_type = false;
        for &t in types {
            if self.flags(t) & tf::INSTANTIABLE != 0 {
                let mut constraint = self.get_constraint_of_type(t);
                while constraint != 0 && self.flags(constraint) & (tf::TYPE_PARAMETER | tf::INDEX | tf::CONDITIONAL) != 0 {
                    constraint = self.get_constraint_of_type(constraint);
                }
                if constraint != 0 {
                    constraints.push(constraint);
                    if target_is_union {
                        constraints.push(t);
                    }
                }
            } else if self.flags(t) & tf::DISJOINT_DOMAINS != 0 || self.is_empty_anonymous_object_type(t) {
                has_disjoint_domain_type = true;
            }
        }
        if !constraints.is_empty() && (target_is_union || has_disjoint_domain_type) {
            if has_disjoint_domain_type {
                for &t in types {
                    if self.flags(t) & tf::DISJOINT_DOMAINS != 0 || self.is_empty_anonymous_object_type(t) {
                        constraints.push(t);
                    }
                }
            }
            let intersection = self.get_intersection_type_ex(&constraints, intersection_flags::NO_CONSTRAINT_REDUCTION, 0, None);
            return self.get_normalized_type(intersection, false);
        }
        0
    }

    pub(crate) fn get_simplified_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::INDEXED_ACCESS != 0 {
            self.get_simplified_indexed_access_type(t, writing)
        } else if flags & tf::CONDITIONAL != 0 {
            self.get_simplified_conditional_type(t, writing)
        } else {
            t
        }
    }

    fn get_simplified_indexed_access_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        if let Some(&cached) = self.simplified_types.get(&(t, writing)) {
            return if cached == self.intrinsics.circular_constraint { t } else { cached };
        }
        self.simplified_types.insert((t, writing), self.intrinsics.circular_constraint);
        let result = self.simplify_indexed_access_type(t, writing);
        self.simplified_types.insert((t, writing), result);
        result
    }

    fn simplify_indexed_access_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(t).data else { return t };
        let object = self.get_simplified_type(object_type, writing);
        let index = self.get_simplified_type(index_type, writing);
        // Distribute the object type over a union index type.
        if self.flags(index) & tf::UNION != 0 {
            let types: Vec<TypeId> = self
                .types_of(index)
                .into_iter()
                .map(|part| {
                    let access = self.get_indexed_access_type(object, part);
                    self.get_simplified_type(access, writing)
                })
                .collect();
            return if writing { self.get_intersection_type(&types) } else { self.get_union_type(&types) };
        }
        if self.flags(index) & tf::INSTANTIABLE == 0 {
            // Distribute the index type over a union or intersection object type.
            let flags = self.flags(object);
            if flags & tf::UNION != 0 || flags & tf::INTERSECTION != 0 && !self.should_defer_index_type(object, 0) {
                let types: Vec<TypeId> = self
                    .types_of(object)
                    .into_iter()
                    .map(|part| {
                        let access = self.get_indexed_access_type(part, index);
                        self.get_simplified_type(access, writing)
                    })
                    .collect();
                return if flags & tf::INTERSECTION != 0 || writing {
                    self.get_intersection_type(&types)
                } else {
                    self.get_union_type(&types)
                };
            }
        }
        if self.is_generic_tuple_type(object) && self.flags(index) & tf::NUMBER_LIKE != 0 {
            let fixed = if self.flags(index) & tf::NUMBER != 0 {
                0
            } else {
                let target = self.object(object).target;
                self.tuple_fixed_length(target)
            };
            if let Some(element) = self.get_element_type_of_slice_of_tuple_type(object, fixed, 0, writing, false) {
                return element;
            }
        }
        if self.is_generic_mapped_type(object) && self.get_mapped_type_name_type_kind(object) != super::mapped::NAME_TYPE_REMAPPING {
            let substituted = self.substitute_indexed_mapped_type(object, index_type);
            return self.map_type(substituted, |c, part| c.get_simplified_type(part, writing));
        }
        t
    }

    /// `getConstraintOfIndexedAccess`; 0 when it has none.
    pub(crate) fn get_constraint_of_indexed_access(&mut self, t: TypeId) -> TypeId {
        if !self.has_non_circular_base_constraint(t) {
            return 0;
        }
        let TypeData::IndexedAccess { object_type, index_type, access_flags, .. } = self.ty(t).data else {
            return 0;
        };
        if self.is_mapped_type_generic_indexed_access(t) {
            return self.substitute_indexed_mapped_type(object_type, index_type);
        }
        let index_constraint = self.get_simplified_type_or_constraint(index_type);
        if index_constraint != 0 && index_constraint != index_type {
            if let Some(access) = self.get_indexed_access_type_or_undefined(object_type, index_constraint, access_flags) {
                return access;
            }
        }
        let object_constraint = self.get_simplified_type_or_constraint(object_type);
        if object_constraint != 0 && object_constraint != object_type {
            return self.get_indexed_access_type_or_undefined(object_constraint, index_type, access_flags).unwrap_or(0);
        }
        0
    }

    pub(crate) fn distribute_index_over_object_type(&mut self, object: TypeId, index: TypeId, writing: bool) -> Option<TypeId> {
        let flags = self.flags(object);
        let distributes = flags & tf::UNION != 0 || flags & tf::INTERSECTION != 0 && !self.should_defer_index_type(object, 0);
        if !distributes {
            return None;
        }
        let mut types = Vec::new();
        for part in self.types_of(object) {
            let access = self.get_indexed_access_type(part, index);
            types.push(self.get_simplified_type(access, writing));
        }
        Some(if flags & tf::INTERSECTION != 0 || writing {
            self.get_intersection_type(&types)
        } else {
            self.get_union_type(&types)
        })
    }

    pub(crate) fn get_simplified_type_or_constraint(&mut self, t: TypeId) -> TypeId {
        let simplified = self.get_simplified_type(t, false);
        if simplified != t {
            simplified
        } else {
            self.get_constraint_of_type(t)
        }
    }

    pub(crate) fn is_generic_type(&mut self, t: TypeId) -> bool {
        self.get_generic_object_flags(t) != 0
    }

    pub(crate) fn is_generic_object_type(&mut self, t: TypeId) -> bool {
        self.get_generic_object_flags(t) & of::IS_GENERIC_OBJECT_TYPE != 0
    }

    pub(crate) fn is_generic_index_type(&mut self, t: TypeId) -> bool {
        self.get_generic_object_flags(t) & of::IS_GENERIC_INDEX_TYPE != 0
    }

    fn get_generic_object_flags(&mut self, t: TypeId) -> u32 {
        let flags = self.flags(t);
        if flags & (tf::UNION_OR_INTERSECTION | tf::SUBSTITUTION) != 0 {
            if self.ty(t).object_flags & of::IS_GENERIC_TYPE_COMPUTED == 0 {
                let mut computed = 0;
                if flags & tf::SUBSTITUTION != 0 {
                    let (base, constraint) = match self.ty(t).data {
                        TypeData::Substitution { base_type, constraint } => (base_type, constraint),
                        _ => unreachable!(),
                    };
                    computed = self.get_generic_object_flags(base) | self.get_generic_object_flags(constraint);
                } else {
                    for part in self.types_of(t) {
                        computed |= self.get_generic_object_flags(part);
                    }
                }
                self.ty_mut(t).object_flags |= of::IS_GENERIC_TYPE_COMPUTED | computed;
            }
            return self.ty(t).object_flags & of::IS_GENERIC_TYPE;
        }
        let object = if flags & tf::INSTANTIABLE_NON_PRIMITIVE != 0
            || self.is_generic_mapped_type(t)
            || self.is_generic_tuple_type(t)
        {
            of::IS_GENERIC_OBJECT_TYPE
        } else {
            0
        };
        let index = if flags & (tf::INSTANTIABLE_NON_PRIMITIVE | tf::INDEX) != 0 || self.is_generic_string_like_type(t) {
            of::IS_GENERIC_INDEX_TYPE
        } else {
            0
        };
        object | index
    }

    pub(crate) fn is_generic_string_like_type(&mut self, t: TypeId) -> bool {
        self.flags(t) & (tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0 && !self.is_pattern_literal_type(t)
    }

    pub(crate) fn is_pattern_literal_type(&mut self, t: TypeId) -> bool {
        match &self.ty(t).data {
            TypeData::TemplateLiteral { types, .. } => {
                let types = types.clone();
                types.iter().all(|&c| self.is_pattern_literal_placeholder_type(c))
            }
            TypeData::StringMapping { type_ } => {
                let inner = *type_;
                self.is_pattern_literal_placeholder_type(inner)
            }
            _ => false,
        }
    }

    pub(crate) fn is_pattern_literal_placeholder_type(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::INTERSECTION != 0 {
            let mut seen_placeholder = false;
            for part in self.types_of(t) {
                if self.flags(part) & (tf::LITERAL | tf::NULLABLE) != 0 || self.is_pattern_literal_placeholder_type(part) {
                    seen_placeholder = true;
                } else if self.flags(part) & tf::OBJECT == 0 {
                    return false;
                }
            }
            return seen_placeholder;
        }
        self.flags(t) & (tf::ANY | tf::STRING | tf::NUMBER | tf::BIG_INT) != 0 || self.is_pattern_literal_type(t)
    }

    pub(crate) fn get_recursion_identity(&mut self, mut t: TypeId) -> RecursionIdentity {
        if self.flags(t) & tf::OBJECT != 0 && !self.is_object_or_array_literal_type(t) {
            if self.object_flags(t) & of::REFERENCE != 0 && self.object(t).node.is_some() {
                return RecursionIdentity::Node(self.object(t).node);
            }
            let symbol = self.ty(t).symbol;
            if symbol != 0 && !(self.object_flags(t) & of::ANONYMOUS != 0 && self.symbol(symbol).flags & sf::CLASS != 0) {
                return RecursionIdentity::Symbol(symbol);
            }
            if self.is_tuple_type(t) {
                return RecursionIdentity::Type(self.object(t).target);
            }
        }
        if self.flags(t) & tf::TYPE_PARAMETER != 0 {
            return RecursionIdentity::Symbol(self.ty(t).symbol);
        }
        if self.flags(t) & tf::INDEXED_ACCESS != 0 {
            while let TypeData::IndexedAccess { object_type, .. } = self.ty(t).data {
                t = object_type;
            }
            return RecursionIdentity::Type(t);
        }
        if let TypeData::Conditional(c) = &self.ty(t).data {
            if let Some(root) = &c.root {
                return RecursionIdentity::Root(std::rc::Rc::as_ptr(root) as usize);
            }
        }
        RecursionIdentity::Type(t)
    }

    pub(crate) fn is_object_or_array_literal_type(&self, t: TypeId) -> bool {
        self.object_flags(t) & (of::OBJECT_LITERAL | of::ARRAY_LITERAL) != 0
    }

    pub(crate) fn is_deeply_nested_type(&mut self, mut t: TypeId, stack: &[TypeId], max_depth: usize) -> bool {
        let depth = stack.len();
        if depth >= max_depth {
            if self.object_flags(t) & of::INSTANTIATED_MAPPED == of::INSTANTIATED_MAPPED {
                t = self.get_mapped_target_with_symbol(t);
            }
            if self.flags(t) & tf::INTERSECTION != 0 {
                return self.types_of(t).into_iter().any(|c| self.is_deeply_nested_type(c, stack, max_depth));
            }
            let identity = self.get_recursion_identity(t);
            let mut count = 0;
            let mut last_type_id = 0;
            for &entry in stack {
                if self.has_matching_recursion_identity(entry, identity) {
                    if entry >= last_type_id {
                        count += 1;
                        if count >= max_depth {
                            return true;
                        }
                    }
                    last_type_id = entry;
                }
            }
        }
        false
    }

    fn get_mapped_target_with_symbol(&mut self, mut t: TypeId) -> TypeId {
        while self.object_flags(t) & of::INSTANTIATED_MAPPED == of::INSTANTIATED_MAPPED {
            let target = self.get_modifiers_type_from_mapped_type(t);
            if target == 0 {
                break;
            }
            let has_symbol = self.ty(target).symbol != 0
                || self.flags(target) & tf::INTERSECTION != 0
                    && self.types_of(target).iter().any(|&c| self.ty(c).symbol != 0);
            if !has_symbol {
                break;
            }
            t = target;
        }
        t
    }

    fn has_matching_recursion_identity(&mut self, mut t: TypeId, identity: RecursionIdentity) -> bool {
        if self.object_flags(t) & of::INSTANTIATED_MAPPED == of::INSTANTIATED_MAPPED {
            t = self.get_mapped_target_with_symbol(t);
        }
        if self.flags(t) & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|c| self.has_matching_recursion_identity(c, identity));
        }
        self.get_recursion_identity(t) == identity
    }
}
