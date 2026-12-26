//! Intersection types and their members, and the reductions a union makes on them.

use super::data::*;
use super::Checker;
use crate::generated::flags::{intersection_flags as inter, object_flags as of, type_flags as tf, union_reduction};

impl<'p> Checker<'p> {
    pub(crate) fn get_intersection_type(&mut self, types: &[TypeId]) -> TypeId {
        self.get_intersection_type_ex(types, 0, 0, None)
    }

    pub(crate) fn get_intersection_type_ex(
        &mut self,
        types: &[TypeId],
        flags: u32,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        // The set keeps the order of insertion.
        let mut set: Vec<TypeId> = Vec::new();
        let includes = self.add_types_to_intersection(&mut set, 0, types);
        let mut object_flags = 0;
        if includes & tf::NEVER != 0 {
            let silent = self.intrinsics.silent_never;
            return if set.contains(&silent) { silent } else { self.intrinsics.never };
        }
        let disjoint = |kind: u32| includes & kind != 0 && includes & (tf::DISJOINT_DOMAINS & !kind) != 0;
        if self.program.options.strict_null_checks()
            && includes & tf::NULLABLE != 0
            && includes & (tf::OBJECT | tf::NON_PRIMITIVE | tf::INCLUDES_EMPTY_OBJECT) != 0
            || disjoint(tf::NON_PRIMITIVE)
            || disjoint(tf::STRING_LIKE)
            || disjoint(tf::NUMBER_LIKE)
            || disjoint(tf::BIG_INT_LIKE)
            || disjoint(tf::ES_SYMBOL_LIKE)
            || disjoint(tf::VOID_LIKE)
        {
            return self.intrinsics.never;
        }
        if includes & (tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
            && includes & tf::STRING_LITERAL != 0
            && self.extract_redundant_template_literals(&mut set)
        {
            return self.intrinsics.never;
        }
        if includes & tf::ANY != 0 {
            return if includes & tf::INCLUDES_WILDCARD != 0 {
                self.intrinsics.wildcard
            } else if includes & tf::INCLUDES_ERROR != 0 {
                self.intrinsics.error
            } else {
                self.intrinsics.any
            };
        }
        if !self.program.options.strict_null_checks() && includes & tf::NULLABLE != 0 {
            return if includes & tf::INCLUDES_EMPTY_OBJECT != 0 {
                self.intrinsics.never
            } else if includes & tf::UNDEFINED != 0 {
                self.intrinsics.undefined
            } else {
                self.intrinsics.null
            };
        }
        if includes & tf::STRING != 0 && includes & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
            || includes & tf::NUMBER != 0 && includes & tf::NUMBER_LITERAL != 0
            || includes & tf::BIG_INT != 0 && includes & tf::BIG_INT_LITERAL != 0
            || includes & tf::ES_SYMBOL != 0 && includes & tf::UNIQUE_ES_SYMBOL != 0
            || includes & tf::VOID != 0 && includes & tf::UNDEFINED != 0
            || includes & tf::INCLUDES_EMPTY_OBJECT != 0 && includes & tf::DEFINITELY_NON_NULLABLE != 0
        {
            if flags & inter::NO_SUPERTYPE_REDUCTION == 0 {
                self.remove_redundant_supertypes(&mut set, includes);
            }
        }
        if includes & tf::INCLUDES_MISSING_TYPE != 0 {
            let undefined = self.intrinsics.undefined;
            if let Some(i) = set.iter().position(|&t| t == undefined) {
                set[i] = self.intrinsics.missing;
            }
        }
        if set.is_empty() {
            return self.intrinsics.unknown;
        }
        if set.len() == 1 {
            return set[0];
        }
        if set.len() == 2 && flags & inter::NO_CONSTRAINT_REDUCTION == 0 {
            let variable_index = usize::from(self.flags(set[0]) & tf::TYPE_VARIABLE == 0);
            let variable = set[variable_index];
            let primitive = set[1 - variable_index];
            if self.flags(variable) & tf::TYPE_VARIABLE != 0
                && (self.flags(primitive) & (tf::PRIMITIVE | tf::NON_PRIMITIVE) != 0
                    && !self.is_generic_string_like_type(primitive)
                    || includes & tf::INCLUDES_EMPTY_OBJECT != 0)
            {
                let constraint = self.get_base_constraint_of_type(variable);
                if constraint != 0
                    && self.every_type(constraint, |c, t| {
                        c.flags(t) & (tf::PRIMITIVE | tf::NON_PRIMITIVE) != 0 || c.is_empty_anonymous_object_type(t)
                    })
                {
                    if self.is_type_strict_subtype_of(constraint, primitive) {
                        return variable;
                    }
                    if !(self.flags(constraint) & tf::UNION != 0
                        && self.some_type(constraint, |c, t| c.is_type_strict_subtype_of(t, primitive)))
                        && !self.is_type_strict_subtype_of(primitive, constraint)
                    {
                        return self.intrinsics.never;
                    }
                    object_flags = of::IS_CONSTRAINED_TYPE_VARIABLE;
                }
            }
        }
        let key = Self::type_list_id(&set)
            + &if flags & inter::NO_CONSTRAINT_REDUCTION != 0 {
                "*".to_string()
            } else {
                Self::alias_id(alias_symbol, alias_type_arguments.as_deref())
            };
        if let Some(&t) = self.intersection_types.get(&key) {
            return t;
        }
        let result;
        if includes & tf::UNION != 0 {
            if self.intersect_unions_of_primitive_types(&mut set) {
                result = self.get_intersection_type_ex(&set, flags, alias_symbol, alias_type_arguments);
            } else if set.iter().all(|&t| {
                self.flags(t) & tf::UNION != 0 && self.flags(self.types_of(t)[0]) & tf::UNDEFINED != 0
            }) {
                let contained = if set.iter().any(|&t| self.contains_missing_type(t)) {
                    self.intrinsics.missing
                } else {
                    self.intrinsics.undefined
                };
                self.remove_from_each(&mut set, tf::UNDEFINED);
                let rest = self.get_intersection_type_ex(&set, flags, 0, None);
                result = self.get_union_type_ex(
                    &[rest, contained],
                    union_reduction::LITERAL,
                    alias_symbol,
                    alias_type_arguments,
                    0,
                );
            } else if set.iter().all(|&t| {
                self.flags(t) & tf::UNION != 0 && {
                    let parts = self.types_of(t);
                    (self.flags(parts[0]) | self.flags(parts[1])) & tf::NULL != 0
                }
            }) {
                self.remove_from_each(&mut set, tf::NULL);
                let rest = self.get_intersection_type_ex(&set, flags, 0, None);
                let null = self.intrinsics.null;
                result = self.get_union_type_ex(
                    &[rest, null],
                    union_reduction::LITERAL,
                    alias_symbol,
                    alias_type_arguments,
                    0,
                );
            } else if set.len() >= 3 && types.len() > 2 {
                let middle = set.len() / 2;
                let left = self.get_intersection_type_ex(&set[..middle], flags, 0, None);
                let right = self.get_intersection_type_ex(&set[middle..], flags, 0, None);
                result = self.get_intersection_type_ex(&[left, right], flags, alias_symbol, alias_type_arguments);
            } else {
                if !self.check_cross_product_union(&set) {
                    return self.intrinsics.error;
                }
                let constituents = self.get_cross_product_intersections(&set, flags);
                let origin = if constituents.iter().any(|&t| self.flags(t) & tf::INTERSECTION != 0)
                    && self.constituent_count_of_types(&constituents) > self.constituent_count_of_types(&set)
                {
                    self.create_origin_intersection(set.clone())
                } else {
                    0
                };
                result = self.get_union_type_ex(
                    &constituents,
                    union_reduction::LITERAL,
                    alias_symbol,
                    alias_type_arguments,
                    origin,
                );
            }
        } else {
            let propagating = self.propagating_flags_of_types(&set, tf::NULLABLE);
            let t = self.create_type(tf::INTERSECTION);
            let ty = self.ty_mut(t);
            ty.object_flags = object_flags | propagating;
            ty.data = TypeData::Intersection(Box::new(IntersectionType { types: set, ..Default::default() }));
            if alias_symbol != 0 {
                ty.alias =
                    Some(std::rc::Rc::new(Alias { symbol: alias_symbol, type_arguments: alias_type_arguments }));
            }
            result = t;
        }
        self.intersection_types.insert(key, result);
        result
    }

    fn create_origin_intersection(&mut self, types: Vec<TypeId>) -> TypeId {
        let t = self.create_type(tf::INTERSECTION);
        self.ty_mut(t).data = TypeData::Intersection(Box::new(IntersectionType { types, ..Default::default() }));
        t
    }

    fn add_types_to_intersection(&mut self, set: &mut Vec<TypeId>, mut includes: u32, types: &[TypeId]) -> u32 {
        for &t in types {
            let t = self.get_regular_type_of_literal_type(t);
            includes = self.add_type_to_intersection(set, includes, t);
        }
        includes
    }

    fn add_type_to_intersection(&mut self, set: &mut Vec<TypeId>, mut includes: u32, mut t: TypeId) -> u32 {
        let flags = self.flags(t);
        if flags & tf::INTERSECTION != 0 {
            let parts = self.types_of(t);
            return self.add_types_to_intersection(set, includes, &parts);
        }
        if self.is_empty_anonymous_object_type(t) {
            if includes & tf::INCLUDES_EMPTY_OBJECT == 0 {
                includes |= tf::INCLUDES_EMPTY_OBJECT;
                if !set.contains(&t) {
                    set.push(t);
                }
            }
        } else {
            if flags & tf::ANY_OR_UNKNOWN != 0 {
                if t == self.intrinsics.wildcard {
                    includes |= tf::INCLUDES_WILDCARD;
                }
                if self.is_error_type(t) {
                    includes |= tf::INCLUDES_ERROR;
                }
            } else if self.program.options.strict_null_checks() || flags & tf::NULLABLE == 0 {
                if t == self.intrinsics.missing {
                    includes |= tf::INCLUDES_MISSING_TYPE;
                    t = self.intrinsics.undefined;
                }
                if !set.contains(&t) {
                    if self.flags(t) & tf::UNIT != 0 && includes & tf::UNIT != 0 {
                        includes |= tf::NON_PRIMITIVE;
                    }
                    set.push(t);
                }
            }
            includes |= flags & tf::INCLUDES_MASK;
        }
        includes
    }

    fn remove_redundant_supertypes(&mut self, types: &mut Vec<TypeId>, includes: u32) {
        let mut i = types.len();
        while i > 0 {
            i -= 1;
            let t = types[i];
            let flags = self.flags(t);
            let remove = flags & tf::STRING != 0
                && includes & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
                || flags & tf::NUMBER != 0 && includes & tf::NUMBER_LITERAL != 0
                || flags & tf::BIG_INT != 0 && includes & tf::BIG_INT_LITERAL != 0
                || flags & tf::ES_SYMBOL != 0 && includes & tf::UNIQUE_ES_SYMBOL != 0
                || flags & tf::VOID != 0 && includes & tf::UNDEFINED != 0
                || self.is_empty_anonymous_object_type(t) && includes & tf::DEFINITELY_NON_NULLABLE != 0;
            if remove {
                types.remove(i);
            }
        }
    }

    fn extract_redundant_template_literals(&mut self, types: &mut Vec<TypeId>) -> bool {
        let mut i = types.len();
        let literals: Vec<TypeId> =
            types.iter().copied().filter(|&t| self.flags(t) & tf::STRING_LITERAL != 0).collect();
        while i > 0 {
            i -= 1;
            let t = types[i];
            if self.flags(t) & (tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) == 0 {
                continue;
            }
            for &literal in &literals {
                if self.is_type_subtype_of(literal, t) {
                    types.remove(i);
                    break;
                } else if self.is_pattern_literal_type(t) {
                    return true;
                }
            }
        }
        false
    }

    fn each_union_contains(&mut self, unions: &[TypeId], t: TypeId) -> bool {
        for &union in unions {
            let parts = self.types_of(union);
            let has = |t: TypeId| parts.binary_search(&t).is_ok();
            if !has(t) {
                if t == self.intrinsics.missing {
                    return has(self.intrinsics.undefined);
                }
                if t == self.intrinsics.undefined {
                    return has(self.intrinsics.missing);
                }
                let flags = self.flags(t);
                let primitive = if flags & tf::STRING_LITERAL != 0 {
                    self.intrinsics.string
                } else if flags & (tf::ENUM | tf::NUMBER_LITERAL) != 0 {
                    self.intrinsics.number
                } else if flags & tf::BIG_INT_LITERAL != 0 {
                    self.intrinsics.bigint
                } else if flags & tf::UNIQUE_ES_SYMBOL != 0 {
                    self.intrinsics.es_symbol
                } else {
                    0
                };
                if primitive == 0 || !has(primitive) {
                    return false;
                }
            }
        }
        true
    }

    fn intersect_unions_of_primitive_types(&mut self, types: &mut Vec<TypeId>) -> bool {
        let Some(index) = types.iter().position(|&t| self.object_flags(t) & of::PRIMITIVE_UNION != 0) else {
            return false;
        };
        let mut unions: Vec<TypeId> = vec![types[index]];
        let mut i = index + 1;
        while i < types.len() {
            if self.object_flags(types[i]) & of::PRIMITIVE_UNION != 0 {
                unions.push(types.remove(i));
            } else {
                i += 1;
            }
        }
        if unions.len() == 1 {
            return false;
        }
        let mut checked: Vec<TypeId> = Vec::new();
        let mut result: Vec<TypeId> = Vec::new();
        let (undefined, missing) = (self.intrinsics.undefined, self.intrinsics.missing);
        for &union in &unions {
            for t in self.types_of(union) {
                if Self::insert_type(&mut checked, t) && self.each_union_contains(&unions, t) {
                    if t == undefined && result.first() == Some(&missing) {
                        continue;
                    }
                    if t == missing && result.first() == Some(&undefined) {
                        result[0] = missing;
                        continue;
                    }
                    Self::insert_type(&mut result, t);
                }
            }
        }
        types[index] = self.get_union_type_from_sorted_list(result, of::PRIMITIVE_UNION, 0, None, 0);
        true
    }

    fn remove_from_each(&mut self, types: &mut [TypeId], flag: u32) {
        for t in types.iter_mut() {
            *t = self.filter_type(*t, |c, part| c.flags(part) & flag == 0);
        }
    }

    fn cross_product_union_size(&self, types: &[TypeId]) -> u64 {
        types.iter().fold(1u64, |n, &t| {
            if self.flags(t) & tf::UNION != 0 {
                n.saturating_mul(self.types_of(t).len() as u64)
            } else if self.flags(t) & tf::NEVER != 0 {
                0
            } else {
                n
            }
        })
    }

    fn get_cross_product_intersections(&mut self, types: &[TypeId], flags: u32) -> Vec<TypeId> {
        let count = self.cross_product_union_size(types);
        let mut intersections = Vec::new();
        for i in 0..count {
            let mut constituents = types.to_vec();
            let mut n = i as usize;
            for j in (0..types.len()).rev() {
                if self.flags(types[j]) & tf::UNION != 0 {
                    let sources = self.types_of(types[j]);
                    constituents[j] = sources[n % sources.len()];
                    n /= sources.len();
                }
            }
            let t = self.get_intersection_type_ex(&constituents, flags, 0, None);
            if self.flags(t) & tf::NEVER == 0 {
                intersections.push(t);
            }
        }
        intersections
    }

    fn constituent_count(&self, t: TypeId) -> usize {
        let ty = self.ty(t);
        if ty.flags & (tf::UNION | tf::INTERSECTION) == 0 || ty.alias.is_some() {
            return 1;
        }
        if let TypeData::Union(u) = &ty.data {
            if u.origin != 0 {
                return self.constituent_count(u.origin);
            }
        }
        self.constituent_count_of_types(&self.types_of(t))
    }

    fn constituent_count_of_types(&self, types: &[TypeId]) -> usize {
        types.iter().map(|&t| self.constituent_count(t)).sum()
    }

    pub(crate) fn remove_string_literals_matched_by_template_literals(&mut self, types: &mut Vec<TypeId>) {
        let templates: Vec<TypeId> =
            types.clone().into_iter().filter(|&t| self.is_pattern_literal_type(t)).collect();
        if !templates.is_empty() && types.iter().any(|&t| self.flags(t) & tf::STRING_LITERAL != 0) {
            let mut i = types.len();
            while i > 0 {
                i -= 1;
                let t = types[i];
                if self.flags(t) & tf::STRING_LITERAL != 0
                    && templates.iter().any(|&template| self.is_type_matched_by_template_literal_or_string_mapping(t, template))
                {
                    types.remove(i);
                }
            }
        }
    }

    pub(crate) fn remove_constrained_type_variables(&mut self, types: &mut Vec<TypeId>) {
        let constrained = |c: &Self, t: TypeId| {
            c.flags(t) & tf::INTERSECTION != 0 && c.object_flags(t) & of::IS_CONSTRAINED_TYPE_VARIABLE != 0
        };
        let split = |c: &Self, t: TypeId| {
            let parts = c.types_of(t);
            let index = usize::from(c.flags(parts[0]) & tf::TYPE_VARIABLE == 0);
            (parts[index], parts[1 - index])
        };
        let mut variables: Vec<TypeId> = Vec::new();
        for &t in types.iter() {
            if constrained(self, t) {
                let variable = split(self, t).0;
                if !variables.contains(&variable) {
                    variables.push(variable);
                }
            }
        }
        for variable in variables {
            let mut primitives: Vec<TypeId> = Vec::new();
            for &t in types.iter() {
                if constrained(self, t) {
                    let (v, primitive) = split(self, t);
                    if v == variable {
                        Self::insert_type(&mut primitives, primitive);
                    }
                }
            }
            let constraint = self.get_base_constraint_of_type(variable);
            if self.every_type(constraint, |_, t| primitives.binary_search(&t).is_ok()) {
                let mut i = types.len();
                while i > 0 {
                    i -= 1;
                    let t = types[i];
                    if constrained(self, t) {
                        let (v, primitive) = split(self, t);
                        if v == variable && primitives.binary_search(&primitive).is_ok() {
                            types.remove(i);
                        }
                    }
                }
                Self::insert_type(types, variable);
            }
        }
    }

    // Members.

    pub(crate) fn resolve_intersection_type_members(&mut self, t: TypeId) {
        let types = self.types_of(t);
        let mixins = self.find_mixins(&types);
        let mixin_count = mixins.iter().filter(|&&m| m).count();
        let mut call_signatures: Vec<SignatureId> = Vec::new();
        let mut construct_signatures: Vec<SignatureId> = Vec::new();
        let mut index_infos: Vec<IndexInfoId> = Vec::new();
        for (i, &member) in types.iter().enumerate() {
            if !mixins[i] {
                let mut signatures = self.get_signatures_of_type(member, true).to_vec();
                if !signatures.is_empty() && mixin_count > 0 {
                    for s in signatures.iter_mut() {
                        let clone = self.clone_signature(*s);
                        let returned = self.get_return_type_of_signature(*s);
                        let mixed = self.include_mixin_type(returned, &types, &mixins, i);
                        self.signatures[clone as usize].resolved_return_type = Some(mixed);
                        *s = clone;
                    }
                }
                self.append_signatures(&mut construct_signatures, &signatures);
            }
            let signatures = self.get_signatures_of_type(member, false);
            self.append_signatures(&mut call_signatures, &signatures);
            for &info in self.get_index_infos_of_type(member).iter() {
                self.append_index_info(&mut index_infos, info, false);
            }
        }
        let members = self.empty_symbols;
        self.set_structured_type_members(
            t,
            members,
            call_signatures.into(),
            construct_signatures.into(),
            index_infos.into(),
        );
    }

    fn find_mixins(&mut self, types: &[TypeId]) -> Vec<bool> {
        let constructors = types.iter().filter(|&&t| !self.get_signatures_of_type(t, true).is_empty()).count();
        let mut mixins: Vec<bool> = types.iter().map(|&t| self.is_mixin_constructor_type(t)).collect();
        if constructors > 0 && constructors == mixins.iter().filter(|&&m| m).count() {
            if let Some(first) = mixins.iter().position(|&m| m) {
                mixins[first] = false;
            }
        }
        mixins
    }

    fn include_mixin_type(&mut self, t: TypeId, types: &[TypeId], mixins: &[bool], index: usize) -> TypeId {
        let mut mixed = Vec::new();
        for (i, &member) in types.iter().enumerate() {
            if i == index {
                mixed.push(t);
            } else if mixins[i] {
                let signature = self.get_signatures_of_type(member, true)[0];
                mixed.push(self.get_return_type_of_signature(signature));
            }
        }
        self.get_intersection_type(&mixed)
    }

    fn append_signatures(&mut self, signatures: &mut Vec<SignatureId>, new: &[SignatureId]) {
        for &signature in new {
            let mut distinct = true;
            for i in 0..signatures.len() {
                let identical = self.compare_signatures_identical(
                    signatures[i],
                    signature,
                    false,
                    false,
                    false,
                    &mut |c, a, b| c.compare_types_identical(a, b),
                );
                if identical != 0 {
                    distinct = false;
                    break;
                }
            }
            if distinct {
                signatures.push(signature);
            }
        }
    }

    pub(crate) fn append_index_info(&mut self, infos: &mut Vec<IndexInfoId>, new: IndexInfoId, union: bool) {
        let new_info = self.index_infos[new as usize].clone();
        for i in 0..infos.len() {
            let info = self.index_infos[infos[i] as usize].clone();
            if info.key_type == new_info.key_type {
                let (t, readonly) = if union {
                    (
                        self.get_union_type(&[info.type_, new_info.type_]),
                        info.is_readonly || new_info.is_readonly,
                    )
                } else {
                    (
                        self.get_intersection_type(&[info.type_, new_info.type_]),
                        info.is_readonly && new_info.is_readonly,
                    )
                };
                infos[i] = self.create_index_info(info.key_type, t, readonly, Node::NONE, 0);
                return;
            }
        }
        infos.push(new);
    }

    pub(crate) fn get_substitution_intersection(&mut self, t: TypeId) -> TypeId {
        let TypeData::Substitution { base_type, constraint } = self.ty(t).data else {
            return t;
        };
        if self.flags(constraint) & tf::UNKNOWN != 0 {
            base_type
        } else {
            self.get_intersection_type(&[constraint, base_type])
        }
    }
}
