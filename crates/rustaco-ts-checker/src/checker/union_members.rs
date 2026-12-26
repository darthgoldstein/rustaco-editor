//! The members of union types: which signatures and index signatures every constituent shares,
//! and the subtype reduction of a union's constituents.

use rustaco_ts_syntax::diagnostics as d;

use super::data::*;
use super::relations::Relation;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, object_flags as of, signature_flags as sg, symbol_flags as sf, type_flags as tf,
};

pub(crate) type CompareTypes<'a, 'p> = dyn FnMut(&mut Checker<'p>, TypeId, TypeId) -> i32 + 'a;

const TRUE: i32 = -1;
const FALSE: i32 = 0;

impl<'p> Checker<'p> {
    pub(crate) fn compare_signatures_identical(
        &mut self,
        source: SignatureId,
        target: SignatureId,
        partial_match: bool,
        ignore_this_types: bool,
        ignore_return_types: bool,
        compare: &mut CompareTypes<'_, 'p>,
    ) -> i32 {
        if source == target {
            return TRUE;
        }
        if !self.is_matching_signature(source, target, partial_match) {
            return FALSE;
        }
        let source_parameters = self.signatures[source as usize].type_parameters.clone();
        let target_parameters = self.signatures[target as usize].type_parameters.clone();
        if source_parameters.as_ref().map_or(0, |p| p.len()) != target_parameters.as_ref().map_or(0, |p| p.len()) {
            return FALSE;
        }
        let mut source = source;
        if let (Some(sp), Some(tp)) = (source_parameters, target_parameters) {
            let mapper = self.create_type_mapper(sp.clone(), Some(tp.clone()));
            for (&s, &t) in sp.iter().zip(tp.iter()) {
                if s == t {
                    continue;
                }
                let unknown = self.intrinsics.unknown;
                let a = match self.get_constraint_from_type_parameter(s) {
                    Some(c) => self.instantiate_type(c, mapper),
                    None => unknown,
                };
                let b = self.get_constraint_from_type_parameter(t).unwrap_or(unknown);
                if compare(self, a, b) == FALSE {
                    return FALSE;
                }
                let a = match self.get_default_from_type_parameter(s) {
                    0 => unknown,
                    c => self.instantiate_type(c, mapper),
                };
                let b = match self.get_default_from_type_parameter(t) {
                    0 => unknown,
                    c => c,
                };
                if compare(self, a, b) == FALSE {
                    return FALSE;
                }
            }
            source = self.instantiate_signature(source, mapper, true);
        }
        let mut result = TRUE;
        if !ignore_this_types {
            if let Some(source_this) = self.get_this_type_of_signature(source) {
                if let Some(target_this) = self.get_this_type_of_signature(target) {
                    let related = compare(self, source_this, target_this);
                    if related == FALSE {
                        return FALSE;
                    }
                    result &= related;
                }
            }
        }
        let count = self.get_parameter_count(target);
        for i in 0..count {
            let s = self.get_type_at_position(source, i);
            let t = self.get_type_at_position(target, i);
            let related = compare(self, t, s);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        if !ignore_return_types {
            let source_predicate = self.get_type_predicate_of_signature(source);
            let target_predicate = self.get_type_predicate_of_signature(target);
            result &= if source_predicate.is_none() && target_predicate.is_none() {
                let a = self.get_return_type_of_signature(source);
                let b = self.get_return_type_of_signature(target);
                compare(self, a, b)
            } else {
                match (source_predicate, target_predicate) {
                    (Some(a), Some(b)) if a.kind == b.kind && a.parameter_index == b.parameter_index => {
                        if a.type_ == b.type_ {
                            TRUE
                        } else {
                            match (a.type_, b.type_) {
                                (Some(a), Some(b)) => compare(self, a, b),
                                _ => FALSE,
                            }
                        }
                    }
                    _ => FALSE,
                }
            };
        }
        result
    }

    fn is_matching_signature(&mut self, source: SignatureId, target: SignatureId, partial_match: bool) -> bool {
        let source_count = self.get_parameter_count(source);
        let target_count = self.get_parameter_count(target);
        let source_min = self.get_min_argument_count(source, 0);
        let target_min = self.get_min_argument_count(target, 0);
        let source_rest = self.has_effective_rest_parameter(source);
        let target_rest = self.has_effective_rest_parameter(target);
        source_count == target_count && source_min == target_min && source_rest == target_rest
            || partial_match && source_min <= target_min
    }

    /// `compareSignaturesIdentical` as contextual signatures of a union use it.
    pub(crate) fn compare_signatures_identical_partial(&mut self, a: SignatureId, b: SignatureId) -> bool {
        self.compare_signatures_identical(a, b, true, true, true, &mut |c, a, b| c.compare_types_identical(a, b)) != 0
    }

    pub(crate) fn resolve_union_type_members(&mut self, t: TypeId) {
        let types = self.types_of(t);
        let mut calls: Vec<Vec<SignatureId>> = Vec::with_capacity(types.len());
        for &member in &types {
            calls.push(if member == self.global_function_type {
                vec![self.unknown_signature]
            } else {
                self.get_signatures_of_type(member, false).to_vec()
            });
        }
        let call_signatures = self.get_union_signatures(&calls);
        let constructs: Vec<Vec<SignatureId>> =
            types.iter().map(|&t| self.get_signatures_of_type(t, true).to_vec()).collect();
        let construct_signatures = self.get_union_signatures(&constructs);
        let index_infos = self.get_union_index_infos(&types);
        let members = self.empty_symbols;
        self.set_structured_type_members(
            t,
            members,
            call_signatures.into(),
            construct_signatures.into(),
            index_infos.into(),
        );
    }

    fn find_matching_signature(
        &mut self,
        list: &[SignatureId],
        signature: SignatureId,
        partial_match: bool,
        ignore_this_types: bool,
        ignore_return_types: bool,
    ) -> Option<SignatureId> {
        for &s in list {
            let identical = self.compare_signatures_identical(
                s,
                signature,
                partial_match,
                ignore_this_types,
                ignore_return_types,
                &mut |c, a, b| {
                    if !partial_match {
                        c.compare_types_identical(a, b)
                    } else if c.is_type_related_to(a, b, Relation::Subtype) {
                        TRUE
                    } else {
                        FALSE
                    }
                },
            );
            if identical != FALSE {
                return Some(s);
            }
        }
        None
    }

    fn find_matching_signatures(
        &mut self,
        lists: &[Vec<SignatureId>],
        signature: SignatureId,
        list_index: usize,
    ) -> Option<Vec<SignatureId>> {
        if self.signatures[signature as usize].type_parameters.is_some() {
            if list_index > 0 {
                return None;
            }
            for list in &lists[1..] {
                self.find_matching_signature(list, signature, false, false, false)?;
            }
            return Some(vec![signature]);
        }
        let mut result: Vec<SignatureId> = Vec::new();
        for (i, list) in lists.iter().enumerate() {
            let found = if i == list_index {
                signature
            } else {
                match self.find_matching_signature(list, signature, false, false, true) {
                    Some(s) => s,
                    None => self.find_matching_signature(list, signature, true, false, true)?,
                }
            };
            if !result.contains(&found) {
                result.push(found);
            }
        }
        Some(result)
    }

    pub(crate) fn get_union_signatures(&mut self, lists: &[Vec<SignatureId>]) -> Vec<SignatureId> {
        let mut result: Option<Vec<SignatureId>> = None;
        let mut index_with_length_over_one: Option<isize> = None;
        for (i, list) in lists.iter().enumerate() {
            if list.is_empty() {
                return Vec::new();
            }
            if list.len() > 1 {
                index_with_length_over_one =
                    Some(if index_with_length_over_one.is_none() { i as isize } else { -1 });
            }
            for &signature in list {
                if let Some(found) = &result {
                    let found = found.clone();
                    if self.find_matching_signature(&found, signature, false, false, true).is_some() {
                        continue;
                    }
                }
                let Some(union) = self.find_matching_signatures(lists, signature, i) else {
                    continue;
                };
                let mut s = signature;
                if union.len() > 1 {
                    let mut this_parameter = self.signatures[signature as usize].this_parameter;
                    let first = union
                        .iter()
                        .map(|&sig| self.signatures[sig as usize].this_parameter)
                        .find(|&p| p != 0);
                    if let Some(first) = first {
                        let mut types = Vec::new();
                        for &sig in &union {
                            let p = self.signatures[sig as usize].this_parameter;
                            if p != 0 {
                                types.push(self.get_type_of_symbol(p));
                            }
                        }
                        let this_type = self.get_intersection_type(&types);
                        this_parameter = self.create_symbol_with_type(first, this_type);
                    }
                    s = self.create_union_signature(signature, &union);
                    self.signatures[s as usize].this_parameter = this_parameter;
                }
                result.get_or_insert_with(Vec::new).push(s);
            }
        }
        if result.as_ref().is_none_or(|r| r.is_empty()) && index_with_length_over_one != Some(-1) {
            let master = index_with_length_over_one.unwrap_or(0) as usize;
            let mut results = Some(lists[master].clone());
            for (i, list) in lists.iter().enumerate() {
                if i == master {
                    continue;
                }
                let signature = list[0];
                let type_parameters = self.signatures[signature as usize].type_parameters.clone();
                let current = results.take().expect("broken off below");
                let conflicting = match &type_parameters {
                    None => false,
                    Some(params) => current.iter().any(|&s| {
                        let other = self.signatures[s as usize].type_parameters.clone();
                        other.is_some_and(|other| !self.compare_type_parameters_identical(params, &other))
                    }),
                };
                if conflicting {
                    break;
                }
                results = Some(
                    current.into_iter().map(|s| self.combine_signatures_of_union_members(s, signature)).collect(),
                );
            }
            result = results;
        }
        result.unwrap_or_default()
    }

    fn create_union_signature(&mut self, signature: SignatureId, union: &[SignatureId]) -> SignatureId {
        let result = self.clone_signature(signature);
        let s = &mut self.signatures[result as usize];
        s.composite_signatures = Some(union.to_vec().into());
        s.composite_is_union = true;
        s.target = 0;
        s.mapper = 0;
        result
    }

    fn compare_type_parameters_identical(&mut self, source: &[TypeId], target: &[TypeId]) -> bool {
        if source.len() != target.len() {
            return false;
        }
        let mapper = self.create_type_mapper(target.to_vec().into(), Some(source.to_vec().into()));
        for (&s, &t) in source.iter().zip(target) {
            if s == t {
                continue;
            }
            let unknown = self.intrinsics.unknown;
            let a = self.get_constraint_from_type_parameter(s).unwrap_or(unknown);
            let b = self.get_constraint_from_type_parameter(t).unwrap_or(unknown);
            let b = self.instantiate_type(b, mapper);
            if !self.is_type_identical_to(a, b) {
                return false;
            }
        }
        true
    }

    fn combine_union_parameters(&mut self, left: SignatureId, right: SignatureId, mapper: MapperId) -> Vec<SymbolId> {
        let left_count = self.get_parameter_count(left);
        let right_count = self.get_parameter_count(right);
        let longest = if left_count >= right_count { left } else { right };
        let shorter = if longest == left { right } else { left };
        let longest_count = if longest == left { left_count } else { right_count };
        let either_rest =
            self.has_effective_rest_parameter(left) || self.has_effective_rest_parameter(right);
        let extra_rest = either_rest && !self.has_effective_rest_parameter(longest);
        let mut params = Vec::with_capacity(longest_count + usize::from(extra_rest));
        let unknown = self.intrinsics.unknown;
        for i in 0..longest_count {
            let mut longest_type = self.try_get_type_at_position(longest, i).expect("a parameter");
            if longest == right {
                longest_type = self.instantiate_type(longest_type, mapper);
            }
            let mut shorter_type = self.try_get_type_at_position(shorter, i).unwrap_or(unknown);
            if shorter == right {
                shorter_type = self.instantiate_type(shorter_type, mapper);
            }
            let union_type = self.get_intersection_type(&[longest_type, shorter_type]);
            let is_rest = either_rest && !extra_rest && i + 1 == longest_count;
            let is_optional = i >= self.get_min_argument_count(longest, 0)
                && i >= self.get_min_argument_count(shorter, 0);
            let left_name = (i < left_count).then(|| self.get_parameter_name_at_position(left, i));
            let right_name = (i < right_count).then(|| self.get_parameter_name_at_position(right, i));
            let name = match (left_name, right_name) {
                (Some(a), Some(b)) if a == b => Some(a),
                (None, b) => b,
                (a, None) => a,
                _ => None,
            };
            let name = match name {
                Some(name) => name,
                None => self.atoms.intern(&format!("arg{i}").encode_utf16().collect::<Vec<u16>>()),
            };
            let flags = sf::FUNCTION_SCOPED_VARIABLE | if is_optional && !is_rest { sf::OPTIONAL } else { 0 };
            let check = if is_rest {
                cf::REST_PARAMETER
            } else if is_optional {
                cf::OPTIONAL_PARAMETER
            } else {
                0
            };
            let symbol = self.create_symbol_with(flags, name, check);
            let t = if is_rest { self.create_array_type(union_type, false) } else { union_type };
            self.links_mut(symbol).type_ = Some(t);
            params.push(symbol);
        }
        if extra_rest {
            let name = self.atoms.intern(&"args".encode_utf16().collect::<Vec<u16>>());
            let symbol = self.create_symbol_with(sf::FUNCTION_SCOPED_VARIABLE, name, cf::REST_PARAMETER);
            let element = self.get_type_at_position(shorter, longest_count);
            let mut t = self.create_array_type(element, false);
            if shorter == right {
                t = self.instantiate_type(t, mapper);
            }
            self.links_mut(symbol).type_ = Some(t);
            params.push(symbol);
        }
        params
    }

    fn combine_signatures_of_union_members(&mut self, left: SignatureId, right: SignatureId) -> SignatureId {
        let l = self.signatures[left as usize].clone();
        let r = self.signatures[right as usize].clone();
        let type_parameters = l.type_parameters.clone().or(r.type_parameters.clone());
        let mut param_mapper = 0;
        if let (Some(lp), Some(rp)) = (&l.type_parameters, &r.type_parameters) {
            param_mapper = self.create_type_mapper(rp.clone(), Some(lp.clone()));
        }
        let mut flags = (l.flags | r.flags) & (sg::PROPAGATING_FLAGS & !sg::HAS_REST_PARAMETER);
        let params = self.combine_union_parameters(left, right, param_mapper);
        if params.last().is_some_and(|&p| self.get_check_flags(p) & cf::REST_PARAMETER != 0) {
            flags |= sg::HAS_REST_PARAMETER;
        }
        let this_parameter = match (l.this_parameter, r.this_parameter) {
            (0, b) => b,
            (a, 0) => a,
            (a, b) => {
                let first = self.get_type_of_symbol(a);
                let second = self.get_type_of_symbol(b);
                let second = self.instantiate_type(second, param_mapper);
                let t = self.get_intersection_type(&[first, second]);
                self.create_symbol_with_type(a, t)
            }
        };
        let result = self.create_signature(Signature {
            flags,
            declaration: l.declaration,
            type_parameters,
            parameters: params.into(),
            this_parameter,
            min_argument_count: l.min_argument_count.max(r.min_argument_count),
            ..Default::default()
        });
        // A composite that is not an intersection contributes its own members.
        let from_union = l.composite_signatures.clone().filter(|_| l.composite_is_union);
        let mut composite = from_union.as_ref().map_or_else(|| vec![left], |c| c.to_vec());
        composite.push(right);
        let mapper = if param_mapper != 0 {
            if from_union.is_some() && l.mapper != 0 {
                self.combine_type_mappers(l.mapper, param_mapper)
            } else {
                param_mapper
            }
        } else if from_union.is_some() {
            l.mapper
        } else {
            0
        };
        let s = &mut self.signatures[result as usize];
        s.composite_is_union = true;
        s.composite_signatures = Some(composite.into());
        s.mapper = mapper;
        result
    }

    /// Returns `None` where the reduction is too complex to represent.
    pub(crate) fn remove_subtypes(&mut self, mut types: Vec<TypeId>, has_object_types: bool) -> Option<Vec<TypeId>> {
        if types.len() < 2 {
            return Some(types);
        }
        let id = Self::type_list_id(&types);
        if let Some(cached) = self.subtype_reductions.get(&id) {
            return Some(cached.clone());
        }
        let has_empty_object = has_object_types
            && types.clone().into_iter().any(|t| {
                if self.flags(t) & tf::OBJECT == 0 || self.is_generic_mapped_type(t) {
                    return false;
                }
                let resolved = self.resolve_structured_type_members(t);
                self.is_empty_resolved(&resolved)
            });
        let len = types.len();
        let mut i = len;
        let mut count: u64 = 0;
        while i > 0 {
            i -= 1;
            let source = types[i];
            if !(has_empty_object || self.flags(source) & tf::STRUCTURED_OR_INSTANTIABLE != 0) {
                continue;
            }
            if self.flags(source) & tf::TYPE_PARAMETER != 0 {
                let constraint = self.get_base_constraint_or_type(source);
                if self.flags(constraint) & tf::UNION != 0 {
                    let never = self.intrinsics.never;
                    let others: Vec<TypeId> =
                        types.iter().map(|&t| if t == source { never } else { t }).collect();
                    let union = self.get_union_type(&others);
                    if self.is_type_related_to(source, union, Relation::StrictSubtype) {
                        types.remove(i);
                    }
                    continue;
                }
            }
            let mut key_property = 0;
            if self.flags(source) & (tf::OBJECT | tf::INTERSECTION | tf::INSTANTIABLE_NON_PRIMITIVE) != 0 {
                for &p in self.get_properties_of_type(source).iter() {
                    let t = self.get_type_of_symbol(p);
                    if self.flags(t) & tf::UNIT != 0 {
                        key_property = p;
                        break;
                    }
                }
            }
            let key_property_type = (key_property != 0).then(|| {
                let t = self.get_type_of_symbol(key_property);
                self.get_regular_type_of_literal_type(t)
            });
            let mut j = 0;
            while j < types.len() {
                let target = types[j];
                j += 1;
                if source == target {
                    continue;
                }
                if count == 100_000 {
                    let estimated = count as f64 / (len - i) as f64 * len as f64;
                    if estimated > 1_000_000.0 {
                        let node = self.current_node;
                        self.error(node, d::Expression_produces_a_union_type_that_is_too_complex_to_represent, &[]);
                        return None;
                    }
                }
                count += 1;
                if key_property != 0
                    && self.flags(target) & (tf::OBJECT | tf::INTERSECTION | tf::INSTANTIABLE_NON_PRIMITIVE) != 0
                {
                    let name = self.symbol(key_property).name;
                    if let Some(t) = self.get_type_of_property_of_type(target, name) {
                        if self.flags(t) & tf::UNIT != 0
                            && Some(self.get_regular_type_of_literal_type(t)) != key_property_type
                        {
                            continue;
                        }
                    }
                }
                if self.is_type_related_to(source, target, Relation::StrictSubtype) {
                    let source_target = self.get_target_type(source);
                    let target_target = self.get_target_type(target);
                    if self.object_flags(source_target) & of::CLASS == 0
                        || self.object_flags(target_target) & of::CLASS == 0
                        || self.is_type_derived_from(source, target)
                    {
                        types.remove(i);
                        break;
                    }
                }
            }
        }
        self.subtype_reductions.insert(id, types.clone());
        Some(types)
    }

    pub(crate) fn is_this_type_parameter(&self, t: TypeId) -> bool {
        matches!(&self.ty(t).data, TypeData::TypeParameter(p) if p.is_this_type)
    }

    pub(crate) fn get_tuple_base_type(&mut self, target: TypeId) -> TypeId {
        let TypeData::Object(o) = &self.ty(target).data else {
            panic!("a tuple target is an object type");
        };
        let parameters = o.type_parameters.clone();
        let flags = o.element_flags.clone().expect("a tuple target");
        let readonly = o.readonly;
        let number = self.intrinsics.number;
        let mut elements = Vec::new();
        for (i, &t) in parameters.iter().flat_map(|p| p.iter()).take(flags.len()).enumerate() {
            elements.push(if flags[i] & 8 != 0 { self.get_indexed_access_type(t, number) } else { t });
        }
        let union = self.get_union_type(&elements);
        self.create_array_type(union, readonly)
    }

    pub(crate) fn has_no_default_lib(&mut self, node: Node) -> bool {
        self.tree(node).has_no_default_lib
    }
}
