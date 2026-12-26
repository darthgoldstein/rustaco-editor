//! Conditional types.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::relations::Relation;
use super::Checker;
use crate::generated::flags::{inference_priority as ip, symbol_flags as sf, type_flags as tf};

/// The fields of a conditional type that do not change once it is created.
#[derive(Clone, Copy)]
struct Parts {
    check: TypeId,
    extends: TypeId,
    mapper: MapperId,
    combined_mapper: MapperId,
}

impl<'p> Checker<'p> {
    pub(crate) fn conditional_check_and_extends(&self, t: TypeId) -> (TypeId, TypeId) {
        let conditional = self.conditional(t);
        (conditional.check_type, conditional.extends_type)
    }

    fn conditional(&self, t: TypeId) -> &ConditionalType {
        match &self.ty(t).data {
            TypeData::Conditional(c) => c,
            _ => unreachable!("a conditional type"),
        }
    }

    fn conditional_mut(&mut self, t: TypeId) -> &mut ConditionalType {
        match &mut self.ty_mut(t).data {
            TypeData::Conditional(c) => c,
            _ => unreachable!("a conditional type"),
        }
    }

    fn conditional_parts(&self, t: TypeId) -> Parts {
        let c = self.conditional(t);
        Parts { check: c.check_type, extends: c.extends_type, mapper: c.mapper, combined_mapper: c.combined_mapper }
    }

    pub(crate) fn conditional_root(&self, t: TypeId) -> Rc<ConditionalRoot> {
        self.conditional(t).root.clone().expect("the root of a conditional type")
    }

    pub(crate) fn conditional_check_type(&self, t: TypeId) -> TypeId {
        self.conditional(t).check_type
    }

    pub(crate) fn conditional_mapper(&self, t: TypeId) -> MapperId {
        self.conditional(t).mapper
    }

    pub(crate) fn conditional_extends_type(&self, t: TypeId) -> TypeId {
        self.conditional(t).extends_type
    }

    pub(crate) fn get_type_from_conditional_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let check_node = self.child(node, F::CheckType);
        let check_type = self.get_type_from_type_node(check_node);
        let alias_symbol = self.get_alias_symbol_for_type_node(node);
        let alias_type_arguments = self.get_type_arguments_for_alias_symbol(alias_symbol);
        let all_outer = self.get_outer_type_parameters(node, true);
        let outer_type_parameters = if alias_type_arguments.is_some() {
            all_outer
        } else {
            all_outer.and_then(|all| {
                let used: Vec<TypeId> =
                    all.iter().copied().filter(|&tp| self.is_type_parameter_possibly_referenced(tp, node)).collect();
                (!used.is_empty()).then(|| used.into())
            })
        };
        let extends_node = self.child(node, F::ExtendsType);
        let extends_type = self.get_type_from_type_node(extends_node);
        let infer_type_parameters = self.get_infer_type_parameters(node);
        let root = Rc::new(ConditionalRoot {
            node,
            check_type,
            extends_type,
            is_distributive: self.flags(check_type) & tf::TYPE_PARAMETER != 0,
            infer_type_parameters,
            outer_type_parameters: outer_type_parameters.clone(),
            instantiations: RefCell::new(HashMap::new()),
            alias_symbol,
            alias_type_arguments,
        });
        let result = self.get_conditional_type(root.clone(), 0, false, 0, None);
        self.node_links_mut(node).resolved_type = Some(result);
        if let Some(outer) = outer_type_parameters {
            root.instantiations.borrow_mut().insert(Self::type_list_id(&outer), result);
        }
        result
    }

    pub(crate) fn get_type_from_infer_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let declaration = self.child(node, F::TypeParameter);
        let symbol = self.get_symbol_of_declaration(declaration);
        let t = self.get_declared_type_of_type_parameter(symbol);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    pub(crate) fn get_infer_type_parameters(&mut self, node: Node) -> Option<List<TypeId>> {
        let locals = self.node_locals(node);
        let mut result = Vec::new();
        for (_, symbol) in self.table_entries(locals) {
            if self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 {
                result.push(self.get_declared_type_of_symbol(symbol));
            }
        }
        (!result.is_empty()).then(|| result.into())
    }

    fn is_simple_tuple_type_node(&self, node: Node) -> bool {
        if self.kind(node) != k::TUPLE_TYPE {
            return false;
        }
        let elements = self.elements(node, F::Elements);
        !elements.is_empty()
            && !elements.iter().any(|&e| {
                matches!(self.kind(e), k::OPTIONAL_TYPE | k::REST_TYPE)
                    || self.kind(e) == k::NAMED_TUPLE_MEMBER
                        && (self.child(e, F::QuestionToken).is_some() || self.child(e, F::DotDotDotToken).is_some())
            })
    }

    fn skip_type_parentheses(&self, mut node: Node) -> Node {
        while self.kind(node) == k::PARENTHESIZED_TYPE {
            node = self.type_node(node);
        }
        node
    }

    fn is_deferred_type(&mut self, t: TypeId, check_tuples: bool) -> bool {
        if self.is_generic_type(t) {
            return true;
        }
        if check_tuples && self.is_tuple_type(t) {
            let elements = self.get_element_types(t);
            return elements.iter().any(|&e| self.is_generic_type(e));
        }
        false
    }

    pub(crate) fn get_conditional_type(
        &mut self,
        root: Rc<ConditionalRoot>,
        mapper: MapperId,
        for_constraint: bool,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let mut root = root;
        let mut mapper = mapper;
        let mut alias_symbol = alias_symbol;
        let mut alias_type_arguments = alias_type_arguments;
        let mut extra_types = Vec::new();
        let mut tail_count = 0;
        let result = loop {
            if tail_count == 1000 {
                let node = self.current_node;
                self.error(node, d::Type_instantiation_is_excessively_deep_and_possibly_infinite, &[]);
                return self.intrinsics.error;
            }
            let actual = self.get_actual_type_variable(root.check_type);
            let check_type = self.instantiate_type(actual, mapper);
            let extends_type = self.instantiate_type(root.extends_type, mapper);
            let error = self.intrinsics.error;
            if check_type == error || extends_type == error {
                return error;
            }
            let wildcard = self.intrinsics.wildcard;
            if check_type == wildcard || extends_type == wildcard {
                return wildcard;
            }
            let check_node = self.child(root.node, F::CheckType);
            let check_node = self.skip_type_parentheses(check_node);
            let extends_node = self.child(root.node, F::ExtendsType);
            let extends_node = self.skip_type_parentheses(extends_node);
            let check_tuples = self.is_simple_tuple_type_node(check_node)
                && self.is_simple_tuple_type_node(extends_node)
                && self.elements(check_node, F::Elements).len() == self.elements(extends_node, F::Elements).len();
            let check_deferred = self.is_deferred_type(check_type, check_tuples);
            let mut combined_mapper = 0;
            if let Some(parameters) = root.infer_type_parameters.clone() {
                let context = self.create_inference_context(&parameters, 0, 0, Relation::Assignable);
                if mapper != 0 {
                    let non_fixing = self.inference_contexts[context as usize].non_fixing_mapper;
                    let combined = self.combine_type_mappers(non_fixing, mapper);
                    self.inference_contexts[context as usize].non_fixing_mapper = combined;
                }
                if !check_deferred {
                    self.infer_types(context, check_type, extends_type, ip::NO_CONSTRAINTS | ip::ALWAYS_STRICT, false);
                }
                let context_mapper = self.inference_contexts[context as usize].mapper;
                combined_mapper =
                    if mapper != 0 { self.combine_type_mappers(context_mapper, mapper) } else { context_mapper };
            }
            let inferred_extends = if combined_mapper != 0 {
                self.instantiate_type(root.extends_type, combined_mapper)
            } else {
                extends_type
            };
            if !check_deferred && !self.is_deferred_type(inferred_extends, check_tuples) {
                let assignable = self.flags(inferred_extends) & tf::ANY_OR_UNKNOWN != 0
                    || self.flags(check_type) & tf::ANY == 0 && {
                        let a = self.get_permissive_instantiation(check_type);
                        let b = self.get_permissive_instantiation(inferred_extends);
                        self.is_type_assignable_to(a, b)
                    };
                if !assignable {
                    let possibly_true = self.flags(check_type) & tf::ANY != 0
                        || for_constraint && self.flags(inferred_extends) & tf::NEVER == 0 && {
                            let permissive_extends = self.get_permissive_instantiation(inferred_extends);
                            let permissive_check = self.get_permissive_instantiation(check_type);
                            self.some_type(permissive_extends, |c, t| c.is_type_assignable_to(t, permissive_check))
                        };
                    if possibly_true {
                        let true_node = self.child(root.node, F::TrueType);
                        let true_type = self.get_type_from_type_node(true_node);
                        let used = if combined_mapper != 0 { combined_mapper } else { mapper };
                        extra_types.push(self.instantiate_type(true_type, used));
                    }
                    let false_node = self.child(root.node, F::FalseType);
                    let false_type = self.get_type_from_type_node(false_node);
                    if self.flags(false_type) & tf::CONDITIONAL != 0 {
                        let new_root = self.conditional_root(false_type);
                        if self.parent(new_root.node) == root.node
                            && (!new_root.is_distributive || new_root.check_type == root.check_type)
                        {
                            root = new_root;
                            continue;
                        }
                        if self.can_tail_recurse(
                            false_type,
                            mapper,
                            &mut root,
                            &mut mapper,
                            &mut alias_symbol,
                            &mut alias_type_arguments,
                            &mut tail_count,
                        ) {
                            continue;
                        }
                    }
                    break self.instantiate_type(false_type, mapper);
                }
                let definitely_true = self.flags(inferred_extends) & tf::ANY_OR_UNKNOWN != 0 || {
                    let a = self.get_restrictive_instantiation(check_type);
                    let b = self.get_restrictive_instantiation(inferred_extends);
                    self.is_type_assignable_to(a, b)
                };
                if definitely_true {
                    let true_node = self.child(root.node, F::TrueType);
                    let true_type = self.get_type_from_type_node(true_node);
                    let true_mapper = if combined_mapper != 0 { combined_mapper } else { mapper };
                    if self.can_tail_recurse(
                        true_type,
                        true_mapper,
                        &mut root,
                        &mut mapper,
                        &mut alias_symbol,
                        &mut alias_type_arguments,
                        &mut tail_count,
                    ) {
                        continue;
                    }
                    break self.instantiate_type(true_type, true_mapper);
                }
            }
            let result = self.create_type(tf::CONDITIONAL);
            let instantiated_check = self.instantiate_type(root.check_type, mapper);
            let instantiated_extends = self.instantiate_type(root.extends_type, mapper);
            self.ty_mut(result).data = TypeData::Conditional(Box::new(ConditionalType {
                root: Some(root.clone()),
                check_type: instantiated_check,
                extends_type: instantiated_extends,
                mapper,
                combined_mapper,
                ..Default::default()
            }));
            let symbol = if alias_symbol != 0 { alias_symbol } else { root.alias_symbol };
            let arguments = if alias_symbol != 0 {
                alias_type_arguments.clone()
            } else {
                self.instantiate_type_list(root.alias_type_arguments.clone(), mapper)
            };
            if symbol != 0 {
                self.ty_mut(result).alias = Some(Rc::new(Alias { symbol, type_arguments: arguments }));
            }
            break result;
        };
        if extra_types.is_empty() {
            result
        } else {
            extra_types.push(result);
            self.get_union_type(&extra_types)
        }
    }

    /// Continues with `new_type` in the same loop if it is a conditional type that does not distribute.
    #[allow(clippy::too_many_arguments)]
    fn can_tail_recurse(
        &mut self,
        new_type: TypeId,
        new_mapper: MapperId,
        root: &mut Rc<ConditionalRoot>,
        mapper: &mut MapperId,
        alias_symbol: &mut SymbolId,
        alias_type_arguments: &mut Option<List<TypeId>>,
        tail_count: &mut u32,
    ) -> bool {
        if self.flags(new_type) & tf::CONDITIONAL == 0 || new_mapper == 0 {
            return false;
        }
        let new_root = self.conditional_root(new_type);
        let Some(outer) = new_root.outer_type_parameters.clone() else { return false };
        let inner = self.conditional(new_type).mapper;
        let parameter_mapper = self.combine_type_mappers(inner, new_mapper);
        let arguments: Vec<TypeId> = outer.iter().map(|&t| self.get_mapped_type(t, parameter_mapper)).collect();
        let root_mapper = self.create_type_mapper(outer, Some(arguments.into()));
        if new_root.is_distributive {
            let check = self.get_mapped_type(new_root.check_type, root_mapper);
            if check != new_root.check_type && self.flags(check) & (tf::UNION | tf::NEVER) != 0 {
                return false;
            }
        }
        if new_root.alias_symbol != 0 {
            *tail_count += 1;
        }
        *root = new_root;
        *mapper = root_mapper;
        *alias_symbol = 0;
        *alias_type_arguments = None;
        true
    }

    pub(crate) fn get_conditional_type_instantiation(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        for_constraint: bool,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let root = self.conditional_root(t);
        let Some(outer) = root.outer_type_parameters.clone() else { return t };
        let arguments: Vec<TypeId> = outer.iter().map(|&t| self.get_mapped_type(t, mapper)).collect();
        let id = format!(
            "{}{}{}",
            if for_constraint { "C" } else { "" },
            Self::type_list_id(&arguments),
            Self::alias_id(alias_symbol, alias_type_arguments.as_deref())
        );
        let cached = root.instantiations.borrow().get(&id).copied();
        if let Some(result) = cached {
            return result;
        }
        let new_mapper = self.create_type_mapper(outer, Some(arguments.into()));
        let check_type = root.check_type;
        let distribution = if root.is_distributive {
            let mapped = self.get_mapped_type(check_type, new_mapper);
            Some(self.get_reduced_type(mapped))
        } else {
            None
        };
        let result = match distribution {
            Some(distribution)
                if check_type != distribution && self.flags(distribution) & (tf::UNION | tf::NEVER) != 0 =>
            {
                let each = |c: &mut Self, part: TypeId| {
                    let part_mapper = c.prepend_type_mapping(check_type, part, new_mapper);
                    c.get_conditional_type(root.clone(), part_mapper, for_constraint, 0, None)
                };
                self.map_type_with_alias(distribution, each, alias_symbol, alias_type_arguments)
            }
            _ => self.get_conditional_type(root.clone(), new_mapper, for_constraint, alias_symbol, alias_type_arguments),
        };
        root.instantiations.borrow_mut().insert(id, result);
        result
    }

    pub(crate) fn get_true_type_from_conditional_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.conditional(t).resolved_true_type;
        if cached != 0 {
            return cached;
        }
        let root = self.conditional_root(t);
        let mapper = self.conditional(t).mapper;
        let node = self.child(root.node, F::TrueType);
        let declared = self.get_type_from_type_node(node);
        let result = self.instantiate_type(declared, mapper);
        self.conditional_mut(t).resolved_true_type = result;
        result
    }

    pub(crate) fn get_false_type_from_conditional_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.conditional(t).resolved_false_type;
        if cached != 0 {
            return cached;
        }
        let root = self.conditional_root(t);
        let mapper = self.conditional(t).mapper;
        let node = self.child(root.node, F::FalseType);
        let declared = self.get_type_from_type_node(node);
        let result = self.instantiate_type(declared, mapper);
        self.conditional_mut(t).resolved_false_type = result;
        result
    }

    fn get_inferred_true_type_from_conditional_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.conditional(t).resolved_inferred_true_type;
        if cached != 0 {
            return cached;
        }
        let combined = self.conditional(t).combined_mapper;
        let result = if combined != 0 {
            let root = self.conditional_root(t);
            let node = self.child(root.node, F::TrueType);
            let declared = self.get_type_from_type_node(node);
            self.instantiate_type(declared, combined)
        } else {
            self.get_true_type_from_conditional_type(t)
        };
        self.conditional_mut(t).resolved_inferred_true_type = result;
        result
    }

    pub(crate) fn get_default_constraint_of_conditional_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.conditional(t).resolved_default_constraint;
        if cached != 0 {
            return cached;
        }
        let true_constraint = self.get_inferred_true_type_from_conditional_type(t);
        let false_constraint = self.get_false_type_from_conditional_type(t);
        let result = if self.flags(true_constraint) & tf::ANY != 0 {
            false_constraint
        } else if self.flags(false_constraint) & tf::ANY != 0 {
            true_constraint
        } else {
            self.get_union_type(&[true_constraint, false_constraint])
        };
        self.conditional_mut(t).resolved_default_constraint = result;
        result
    }

    /// 0 where there is none.
    pub(crate) fn get_constraint_of_distributive_conditional_type(&mut self, t: TypeId) -> TypeId {
        if let Some(cached) = self.conditional(t).resolved_constraint_of_distributive {
            return cached;
        }
        let root = self.conditional_root(t);
        if root.is_distributive && self.ty(t).restrictive_instantiation != t {
            let parts = self.conditional_parts(t);
            let simplified = self.get_simplified_type(parts.check, false);
            let constraint = if simplified == parts.check { self.get_constraint_of_type(simplified) } else { simplified };
            if constraint != 0 && constraint != parts.check {
                let mapper = self.prepend_type_mapping(root.check_type, constraint, parts.mapper);
                let instantiated = self.get_conditional_type_instantiation(t, mapper, true, 0, None);
                if self.flags(instantiated) & tf::NEVER == 0 {
                    self.conditional_mut(t).resolved_constraint_of_distributive = Some(instantiated);
                    return instantiated;
                }
            }
        }
        self.conditional_mut(t).resolved_constraint_of_distributive = Some(0);
        0
    }

    pub(crate) fn get_constraint_from_conditional_type(&mut self, t: TypeId) -> TypeId {
        let distributive = self.get_constraint_of_distributive_conditional_type(t);
        if distributive != 0 {
            distributive
        } else {
            self.get_default_constraint_of_conditional_type(t)
        }
    }

    pub(crate) fn get_constraint_of_conditional_type(&mut self, t: TypeId) -> TypeId {
        if self.has_non_circular_base_constraint(t) {
            self.get_constraint_from_conditional_type(t)
        } else {
            0
        }
    }

    pub(crate) fn is_distribution_dependent(&mut self, root: &ConditionalRoot) -> bool {
        if !root.is_distributive {
            return false;
        }
        let true_node = self.child(root.node, F::TrueType);
        let false_node = self.child(root.node, F::FalseType);
        self.is_type_parameter_possibly_referenced(root.check_type, true_node)
            || self.is_type_parameter_possibly_referenced(root.check_type, false_node)
    }

    fn is_intersection_empty(&mut self, a: TypeId, b: TypeId) -> bool {
        let both = self.get_intersection_type(&[a, b]);
        let never = self.intrinsics.never;
        let union = self.get_union_type(&[both, never]);
        self.flags(union) & tf::NEVER != 0
    }

    pub(crate) fn get_simplified_conditional_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        let parts = self.conditional_parts(t);
        let true_type = self.get_true_type_from_conditional_type(t);
        let false_type = self.get_false_type_from_conditional_type(t);
        if self.flags(false_type) & tf::NEVER != 0
            && self.get_actual_type_variable(true_type) == self.get_actual_type_variable(parts.check)
        {
            if self.flags(parts.check) & tf::ANY != 0 || {
                let a = self.get_restrictive_instantiation(parts.check);
                let b = self.get_restrictive_instantiation(parts.extends);
                self.is_type_assignable_to(a, b)
            } {
                return self.get_simplified_type(true_type, writing);
            } else if self.is_intersection_empty(parts.check, parts.extends) {
                return self.intrinsics.never;
            }
        } else if self.flags(true_type) & tf::NEVER != 0
            && self.get_actual_type_variable(false_type) == self.get_actual_type_variable(parts.check)
        {
            if self.flags(parts.check) & tf::ANY == 0 && {
                let a = self.get_restrictive_instantiation(parts.check);
                let b = self.get_restrictive_instantiation(parts.extends);
                self.is_type_assignable_to(a, b)
            } {
                return self.intrinsics.never;
            } else if self.flags(parts.check) & tf::ANY != 0 || self.is_intersection_empty(parts.check, parts.extends) {
                return self.get_simplified_type(false_type, writing);
            }
        }
        t
    }
}
