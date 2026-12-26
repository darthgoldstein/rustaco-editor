//! Type mappers and instantiation.

use std::collections::HashMap;

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{check_flags as cf, object_flags as of, signature_flags as sg, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn create_mapper(&mut self, mapper: TypeMapper) -> MapperId {
        self.mappers.push(mapper);
        (self.mappers.len() - 1) as MapperId
    }

    /// `createTypeMapper`: from sources to targets (`any` where there are none).
    pub(crate) fn create_type_mapper(&mut self, sources: List<TypeId>, targets: Option<List<TypeId>>) -> MapperId {
        if sources.len() == 1 {
            let target = targets.as_ref().map_or(self.intrinsics.any, |t| t[0]);
            self.create_mapper(TypeMapper::Simple { source: sources[0], target })
        } else {
            self.create_mapper(TypeMapper::Array { sources, targets })
        }
    }

    pub(crate) fn create_unary_mapper(&mut self, source: TypeId, target: TypeId) -> MapperId {
        self.create_mapper(TypeMapper::Simple { source, target })
    }

    pub(crate) fn combine_type_mappers(&mut self, first: MapperId, second: MapperId) -> MapperId {
        if first != 0 {
            self.create_mapper(TypeMapper::Composite { first, second })
        } else {
            second
        }
    }

    pub(crate) fn merge_type_mappers(&mut self, first: MapperId, second: MapperId) -> MapperId {
        if first != 0 {
            self.create_mapper(TypeMapper::Merged { first, second })
        } else {
            second
        }
    }

    pub(crate) fn prepend_type_mapping(&mut self, source: TypeId, target: TypeId, mapper: MapperId) -> MapperId {
        let unary = self.create_unary_mapper(source, target);
        if mapper == 0 {
            unary
        } else {
            self.create_mapper(TypeMapper::Merged { first: unary, second: mapper })
        }
    }

    pub(crate) fn append_type_mapping(&mut self, mapper: MapperId, source: TypeId, target: TypeId) -> MapperId {
        let unary = self.create_unary_mapper(source, target);
        if mapper == 0 {
            unary
        } else {
            self.create_mapper(TypeMapper::Merged { first: mapper, second: unary })
        }
    }

    pub(crate) fn get_mapped_type(&mut self, t: TypeId, mapper: MapperId) -> TypeId {
        match self.mappers[mapper as usize].clone() {
            TypeMapper::Simple { source, target } => {
                if t == source {
                    target
                } else {
                    t
                }
            }
            TypeMapper::Array { sources, targets } => {
                for (i, &source) in sources.iter().enumerate() {
                    if t == source {
                        return targets.as_ref().map_or(self.intrinsics.any, |targets| targets[i]);
                    }
                }
                t
            }
            TypeMapper::Deferred { sources, targets } => {
                for (i, &source) in sources.iter().enumerate() {
                    if t == source {
                        return match targets[i] {
                            Thunk::Type(t) => t,
                            Thunk::InstantiatedType(t, mapper) => self.instantiate_type(t, mapper),
                            Thunk::TypeArgument { node, ref parameters, index } => {
                                self.effective_type_argument_at(node, parameters, index)
                            }
                        };
                    }
                }
                t
            }
            TypeMapper::Function(function) => self.apply_function_mapper(function, t),
            TypeMapper::Composite { first, second } => {
                let t1 = self.get_mapped_type(t, first);
                if t1 != t {
                    self.instantiate_type(t1, second)
                } else {
                    self.get_mapped_type(t1, second)
                }
            }
            TypeMapper::Merged { first, second } => {
                let t1 = self.get_mapped_type(t, first);
                self.get_mapped_type(t1, second)
            }
        }
    }

    fn apply_function_mapper(&mut self, function: FunctionMapper, t: TypeId) -> TypeId {
        match function {
            FunctionMapper::Restrictive => {
                if self.flags(t) & tf::TYPE_PARAMETER != 0 {
                    self.get_restrictive_type_parameter(t)
                } else {
                    t
                }
            }
            FunctionMapper::Permissive => {
                if self.flags(t) & tf::TYPE_PARAMETER != 0 {
                    self.intrinsics.wildcard
                } else {
                    t
                }
            }
            FunctionMapper::UniqueLiteral => {
                if self.flags(t) & tf::TYPE_PARAMETER != 0 {
                    self.intrinsics.unique_literal
                } else {
                    t
                }
            }
            FunctionMapper::ReportUnreliable => {
                self.report_variance_marker(t, true);
                t
            }
            FunctionMapper::ReportUnmeasurable => {
                self.report_variance_marker(t, false);
                t
            }
            FunctionMapper::Fixing(context) => self.apply_fixing_mapper(context, t, true),
            FunctionMapper::NonFixing(context) => self.apply_fixing_mapper(context, t, false),
            FunctionMapper::ReturnMapper(_) => self.unported("return mapper"),
        }
    }

    fn report_variance_marker(&mut self, t: TypeId, only_unreliable: bool) {
        let i = &self.intrinsics;
        if t == i.marker_super || t == i.marker_sub || t == i.marker_other {
            if let Some(flags) = self.outofband_variance_marker.last_mut() {
                use crate::generated::flags::variance_flags as vf;
                *flags |= if only_unreliable { vf::UNRELIABLE } else { vf::UNMEASURABLE };
            }
        }
    }

    pub(crate) fn get_restrictive_type_parameter(&mut self, tp: TypeId) -> TypeId {
        let constraint = self.type_parameter(tp).constraint;
        if constraint == 0 && self.get_constraint_declaration(tp).is_none() || constraint == self.intrinsics.no_constraint {
            return tp;
        }
        if self.ty(tp).restrictive_instantiation == 0 {
            let symbol = self.ty(tp).symbol;
            let copy = self.create_type_parameter(symbol);
            let no_constraint = self.intrinsics.no_constraint;
            self.type_parameter_mut(copy).constraint = no_constraint;
            self.ty_mut(tp).restrictive_instantiation = copy;
        }
        self.ty(tp).restrictive_instantiation
    }

    pub(crate) fn clone_type_parameter(&mut self, tp: TypeId) -> TypeId {
        let symbol = self.ty(tp).symbol;
        let result = self.create_type_parameter(symbol);
        self.type_parameter_mut(result).target = tp;
        result
    }

    pub(crate) fn instantiate_types(&mut self, types: &[TypeId], mapper: MapperId) -> Vec<TypeId> {
        types.iter().map(|&t| self.instantiate_type(t, mapper)).collect()
    }

    pub(crate) fn instantiate_type_list(&mut self, types: Option<List<TypeId>>, mapper: MapperId) -> Option<List<TypeId>> {
        types.map(|types| {
            let mapped = self.instantiate_types(&types, mapper);
            if mapped[..] == types[..] {
                types
            } else {
                mapped.into()
            }
        })
    }

    pub(crate) fn instantiate_type(&mut self, t: TypeId, mapper: MapperId) -> TypeId {
        if t != 0 && mapper != 0 {
            self.instantiate_type_with_alias(t, mapper, 0, None)
        } else {
            t
        }
    }

    pub(crate) fn instantiate_type_with_alias(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        if !self.could_contain_type_variables(t) {
            return t;
        }
        if self.instantiation_depth == 100 || self.instantiation_count >= 5_000_000 {
            let node = self.current_node;
            self.error(node, d::Type_instantiation_is_excessively_deep_and_possibly_infinite, &[]);
            return self.intrinsics.error;
        }
        let index = self.active_mappers.iter().position(|(m, _)| *m == mapper);
        if index.is_none() {
            self.active_mappers.push((mapper, HashMap::new()));
        }
        let key = format!("{t}{}", Self::alias_id(alias_symbol, alias_type_arguments.as_deref()));
        let cache_index = index.unwrap_or(self.active_mappers.len() - 1);
        if let Some(&cached) = self.active_mappers[cache_index].1.get(&key) {
            return cached;
        }
        self.total_instantiation_count += 1;
        self.instantiation_count += 1;
        self.instantiation_depth += 1;
        let result = self.instantiate_type_worker(t, mapper, alias_symbol, alias_type_arguments);
        if index.is_none() {
            self.active_mappers.pop();
        } else {
            self.active_mappers[cache_index].1.insert(key, result);
        }
        self.instantiation_depth -= 1;
        result
    }

    fn instantiate_type_worker(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::TYPE_PARAMETER != 0 {
            return self.get_mapped_type(t, mapper);
        }
        if flags & tf::OBJECT != 0 {
            let object_flags_ = self.ty(t).object_flags;
            if object_flags_ & (of::REFERENCE | of::ANONYMOUS | of::MAPPED) != 0 {
                if object_flags_ & of::REFERENCE != 0 && self.object(t).node.is_none() {
                    let resolved = self.object(t).resolved_type_arguments.clone().unwrap_or_else(empty_list);
                    let arguments = self.instantiate_types(&resolved, mapper);
                    return if arguments[..] != resolved[..] {
                        let target = self.object(t).target;
                        self.create_normalized_type_reference(target, arguments)
                    } else {
                        t
                    };
                }
                if object_flags_ & of::REVERSE_MAPPED != 0 {
                    return self.instantiate_reverse_mapped_type(t, mapper);
                }
                return self.get_object_type_instantiation(t, mapper, alias_symbol, alias_type_arguments);
            }
            return t;
        }
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            let origin = if flags & tf::UNION != 0 { self.union(t).origin } else { 0 };
            let types = if origin != 0 && self.flags(origin) & tf::UNION_OR_INTERSECTION != 0 {
                self.types_of(origin)
            } else {
                self.types_of(t)
            };
            let new_types = self.instantiate_types(&types, mapper);
            let own_alias = self.ty(t).alias.as_ref().map(|a| (a.symbol, a.type_arguments.clone()));
            if new_types == types && alias_symbol == own_alias.as_ref().map_or(0, |a| a.0) {
                return t;
            }
            let (new_alias, new_alias_arguments) = if alias_symbol != 0 {
                (alias_symbol, alias_type_arguments)
            } else {
                match own_alias {
                    Some((symbol, arguments)) => (symbol, self.instantiate_type_list(arguments, mapper)),
                    None => (0, None),
                }
            };
            return if flags & tf::INTERSECTION != 0 || origin != 0 && self.flags(origin) & tf::INTERSECTION != 0 {
                self.get_intersection_type_ex(&new_types, 0, new_alias, new_alias_arguments)
            } else {
                self.get_union_type_ex(
                    &new_types,
                    crate::generated::flags::union_reduction::LITERAL,
                    new_alias,
                    new_alias_arguments,
                    0,
                )
            };
        }
        match &self.ty(t).data {
            TypeData::Index { type_, .. } => {
                let inner = *type_;
                let instantiated = self.instantiate_type(inner, mapper);
                self.get_index_type(instantiated)
            }
            TypeData::TemplateLiteral { texts, types } => {
                let (texts, types) = (texts.clone(), types.clone());
                let types = self.instantiate_types(&types, mapper);
                self.get_template_literal_type(&texts, &types)
            }
            TypeData::StringMapping { type_ } => {
                let (symbol, inner) = (self.ty(t).symbol, *type_);
                let instantiated = self.instantiate_type(inner, mapper);
                self.get_string_mapping_type(symbol, instantiated)
            }
            TypeData::IndexedAccess { object_type, index_type, access_flags, .. } => {
                let (object, index, access) = (*object_type, *index_type, *access_flags);
                let (new_alias, new_alias_arguments) = if alias_symbol != 0 {
                    (alias_symbol, alias_type_arguments)
                } else {
                    match self.ty(t).alias.as_ref().map(|a| (a.symbol, a.type_arguments.clone())) {
                        Some((symbol, arguments)) => (symbol, self.instantiate_type_list(arguments, mapper)),
                        None => (0, None),
                    }
                };
                let object = self.instantiate_type(object, mapper);
                let index = self.instantiate_type(index, mapper);
                self.get_indexed_access_type_ex(object, index, access, Node::NONE, new_alias, new_alias_arguments)
            }
            TypeData::Conditional(c) => {
                let inner_mapper = c.mapper;
                let combined = self.combine_type_mappers(inner_mapper, mapper);
                self.get_conditional_type_instantiation(t, combined, false, alias_symbol, alias_type_arguments)
            }
            TypeData::Substitution { base_type, constraint } => {
                let (base, constraint) = (*base_type, *constraint);
                let new_base = self.instantiate_type(base, mapper);
                if self.is_no_infer_type(t) {
                    return self.get_no_infer_type(new_base);
                }
                let new_constraint = self.instantiate_type(constraint, mapper);
                if self.flags(new_base) & tf::TYPE_VARIABLE != 0 && self.is_generic_type(new_constraint) {
                    return self.get_substitution_type(new_base, new_constraint);
                }
                if self.flags(new_constraint) & tf::ANY_OR_UNKNOWN != 0 || {
                    let a = self.get_restrictive_instantiation(new_base);
                    let b = self.get_restrictive_instantiation(new_constraint);
                    self.is_type_assignable_to(a, b)
                } {
                    return new_base;
                }
                if self.flags(new_base) & tf::TYPE_VARIABLE != 0 {
                    self.get_substitution_type(new_base, new_constraint)
                } else {
                    self.get_intersection_type(&[new_constraint, new_base])
                }
            }
            _ => t,
        }
    }

    pub(crate) fn get_permissive_instantiation(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & (tf::PRIMITIVE | tf::ANY_OR_UNKNOWN | tf::NEVER) != 0 {
            return t;
        }
        if self.ty(t).permissive_instantiation == 0 {
            let mapper = self.permissive_mapper;
            let result = self.instantiate_type(t, mapper);
            self.ty_mut(t).permissive_instantiation = result;
        }
        self.ty(t).permissive_instantiation
    }

    pub(crate) fn get_restrictive_instantiation(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & (tf::PRIMITIVE | tf::ANY_OR_UNKNOWN | tf::NEVER) != 0 {
            return t;
        }
        if self.ty(t).restrictive_instantiation != 0 {
            return self.ty(t).restrictive_instantiation;
        }
        let mapper = self.restrictive_mapper;
        let result = self.instantiate_type(t, mapper);
        self.ty_mut(t).restrictive_instantiation = result;
        self.ty_mut(result).restrictive_instantiation = result;
        result
    }

    pub(crate) fn instantiate_index_info(&mut self, info: IndexInfoId, mapper: MapperId) -> IndexInfoId {
        let i = self.index_infos[info as usize];
        let t = self.instantiate_type(i.type_, mapper);
        self.create_index_info(i.key_type, t, i.is_readonly, i.declaration, i.components)
    }

    pub(crate) fn instantiate_index_infos(&mut self, infos: &[IndexInfoId], mapper: MapperId) -> Vec<IndexInfoId> {
        infos.iter().map(|&i| self.instantiate_index_info(i, mapper)).collect()
    }

    pub(crate) fn instantiate_signatures(&mut self, signatures: &[SignatureId], mapper: MapperId) -> Vec<SignatureId> {
        signatures.iter().map(|&s| self.instantiate_signature(s, mapper, false)).collect()
    }

    pub(crate) fn instantiate_signature(&mut self, signature: SignatureId, mapper: MapperId, erase: bool) -> SignatureId {
        let source = self.signatures[signature as usize].clone();
        let mut mapper = mapper;
        let mut fresh = None;
        if let Some(parameters) = source.type_parameters.clone() {
            if !erase {
                let clones: Vec<TypeId> = parameters.iter().map(|&p| self.clone_type_parameter(p)).collect();
                let clones: List<TypeId> = clones.into();
                let replace = self.create_type_mapper(parameters, Some(clones.clone()));
                mapper = self.combine_type_mappers(replace, mapper);
                for &tp in clones.iter() {
                    self.type_parameter_mut(tp).mapper = mapper;
                }
                fresh = Some(clones);
            }
        }
        let this_parameter =
            if source.this_parameter != 0 { self.instantiate_symbol(source.this_parameter, mapper) } else { 0 };
        let parameters: Vec<SymbolId> = source.parameters.iter().map(|&p| self.instantiate_symbol(p, mapper)).collect();
        self.create_signature(Signature {
            flags: source.flags & sg::PROPAGATING_FLAGS,
            declaration: source.declaration,
            type_parameters: fresh,
            parameters: parameters.into(),
            this_parameter,
            min_argument_count: source.min_argument_count,
            target: signature,
            mapper,
            ..Default::default()
        })
    }

    pub(crate) fn instantiate_symbol(&mut self, symbol: SymbolId, mapper: MapperId) -> SymbolId {
        let (type_, write_type) = (self.links(symbol).type_, self.links(symbol).write_type);
        if let Some(t) = type_ {
            if !self.could_contain_type_variables(t) {
                if self.symbol(symbol).flags & sf::SET_ACCESSOR == 0 {
                    return symbol;
                }
                if let Some(w) = write_type {
                    if !self.could_contain_type_variables(w) {
                        return symbol;
                    }
                }
            }
        }
        let mut symbol = symbol;
        let mut mapper = mapper;
        if self.get_check_flags(symbol) & cf::INSTANTIATED != 0 {
            let (target, inner) = (self.links(symbol).target, self.links(symbol).mapper);
            symbol = target;
            mapper = self.combine_type_mappers(inner, mapper);
        }
        let check = self.get_check_flags(symbol)
            & (cf::READONLY | cf::LATE | cf::OPTIONAL_PARAMETER | cf::REST_PARAMETER);
        let (flags, name) = (self.symbol(symbol).flags, self.symbol(symbol).name);
        let result = self.create_symbol_with(flags, name, cf::INSTANTIATED | check);
        let (declarations, parent, value, name_type) = {
            let s = self.symbol(symbol);
            (s.declarations.clone(), s.parent, s.value_declaration, s.links.name_type)
        };
        let r = self.sym(result);
        r.declarations = declarations;
        r.parent = parent;
        r.links.target = symbol;
        r.links.mapper = mapper;
        r.value_declaration = value;
        r.links.name_type = name_type;
        result
    }

    pub(crate) fn get_object_type_instantiation(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let object_flags_ = self.ty(t).object_flags;
        let declaration = if object_flags_ & (of::REFERENCE | of::INSTANTIATION_EXPRESSION_TYPE) != 0 {
            self.object(t).node
        } else {
            self.symbol(self.ty(t).symbol).declarations[0]
        };
        let target = if object_flags_ & of::REFERENCE != 0 {
            self.node_links(declaration).resolved_type.expect("deferred reference type")
        } else if object_flags_ & of::INSTANTIATED != 0 {
            self.object(t).target
        } else {
            t
        };
        let type_parameters: List<TypeId> = match self.node_links(declaration).outer_type_parameters.clone() {
            Some(p) => p,
            None => {
                let mut outer: Vec<TypeId> =
                    self.get_outer_type_parameters(declaration, true).map(|l| l.to_vec()).unwrap_or_default();
                if self.is_js_constructor(declaration) {
                    let template = self.get_type_parameters_from_declaration(declaration);
                    outer.extend(template.iter().flat_map(|l| l.iter().copied()));
                }
                let all_declarations = if object_flags_ & (of::REFERENCE | of::INSTANTIATION_EXPRESSION_TYPE) != 0 {
                    vec![declaration]
                } else {
                    self.symbol(self.ty(t).symbol).declarations.clone()
                };
                let target_symbol = self.ty(target).symbol;
                let target_symbol_flags = if target_symbol != 0 { self.symbol(target_symbol).flags } else { 0 };
                let filter = (self.ty(target).object_flags & (of::REFERENCE | of::INSTANTIATION_EXPRESSION_TYPE) != 0
                    || target_symbol_flags & (sf::METHOD | sf::TYPE_LITERAL) != 0)
                    && self.ty(target).alias.as_ref().and_then(|a| a.type_arguments.as_ref()).is_none();
                if filter {
                    let mut kept = Vec::new();
                    for tp in outer {
                        let mut referenced = false;
                        for &d in &all_declarations {
                            if self.is_type_parameter_possibly_referenced(tp, d) {
                                referenced = true;
                                break;
                            }
                        }
                        if referenced {
                            kept.push(tp);
                        }
                    }
                    outer = kept;
                }
                let list: List<TypeId> = outer.into();
                self.node_links_mut(declaration).outer_type_parameters = Some(list.clone());
                list
            }
        };
        if type_parameters.is_empty() {
            return t;
        }
        let own_mapper = self.object(t).mapper;
        let combined = self.combine_type_mappers(own_mapper, mapper);
        let type_arguments: Vec<TypeId> = type_parameters.iter().map(|&p| self.get_mapped_type(p, combined)).collect();
        let own_alias = self.ty(t).alias.as_ref().map(|a| (a.symbol, a.type_arguments.clone()));
        let (new_alias, new_alias_arguments) = if alias_symbol != 0 {
            (alias_symbol, alias_type_arguments)
        } else {
            match own_alias {
                Some((symbol, arguments)) => (symbol, self.instantiate_type_list(arguments, mapper)),
                None => (0, None),
            }
        };
        let id = Self::type_list_id(&type_arguments) + &Self::alias_id(new_alias, new_alias_arguments.as_deref());
        if self.object(target).instantiations.is_none() {
            let target_alias = self.ty(target).alias.as_ref().map(|a| (a.symbol, a.type_arguments.clone()));
            let own_id = Self::type_list_id(&type_parameters)
                + &target_alias.map_or(String::new(), |(s, a)| Self::alias_id(s, a.as_deref()));
            self.object_mut(target).instantiations = Some(std::iter::once((own_id, target)).collect());
        }
        if let Some(&result) = self.object(target).instantiations.as_ref().and_then(|m| m.get(&id)) {
            return result;
        }
        let mut new_mapper = self.create_type_mapper(type_parameters.clone(), Some(type_arguments.clone().into()));
        if self.ty(target).object_flags & of::SINGLE_SIGNATURE_TYPE != 0 && mapper != 0 {
            new_mapper = self.combine_type_mappers(new_mapper, mapper);
        }
        let target_flags = self.ty(target).object_flags;
        let result = if target_flags & of::REFERENCE != 0 {
            let (generic, node) = (self.object(target).target, self.object(target).node);
            self.create_deferred_type_reference(generic, node, new_mapper, new_alias, new_alias_arguments)
        } else if target_flags & of::MAPPED != 0 {
            self.instantiate_mapped_type(target, new_mapper, new_alias, new_alias_arguments)
        } else {
            self.instantiate_anonymous_type(target, new_mapper, new_alias, new_alias_arguments)
        };
        self.object_mut(target).instantiations.get_or_insert_with(Default::default).insert(id, result);
        let result_object_flags = self.object_flags(result);
        if self.flags(result) & tf::OBJECT_FLAGS_TYPE != 0 && result_object_flags & of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED == 0 {
            let could = type_arguments.iter().any(|&a| self.could_contain_type_variables(a));
            if self.object_flags(result) & of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED == 0 {
                if result_object_flags & (of::MAPPED | of::ANONYMOUS | of::REFERENCE) != 0 {
                    self.ty_mut(result).object_flags |=
                        of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED | if could { of::COULD_CONTAIN_TYPE_VARIABLES } else { 0 };
                } else {
                    self.ty_mut(result).object_flags |= if could { 0 } else { of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED };
                }
            }
        }
        result
    }

    pub(crate) fn instantiate_anonymous_type(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        let object_flags_ = self.ty(t).object_flags;
        let symbol = self.ty(t).symbol;
        let flags = object_flags_ & !(of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED | of::COULD_CONTAIN_TYPE_VARIABLES) | of::INSTANTIATED;
        let result = self.create_object_type(flags, symbol);
        let mut mapper = mapper;
        if object_flags_ & of::MAPPED != 0 {
            let declaration = self.object(t).declaration;
            let original = self.get_type_parameter_from_mapped_type(t);
            let fresh = self.clone_type_parameter(original);
            let unary = self.create_unary_mapper(original, fresh);
            mapper = self.combine_type_mappers(unary, mapper);
            self.type_parameter_mut(fresh).mapper = mapper;
            let o = self.object_mut(result);
            o.declaration = declaration;
            o.type_parameter = fresh;
        }
        let o = self.object_mut(result);
        o.target = t;
        o.mapper = mapper;
        let alias = if alias_symbol != 0 {
            Some((alias_symbol, alias_type_arguments))
        } else {
            let own = self.ty(t).alias.as_ref().map(|a| (a.symbol, a.type_arguments.clone()));
            match own {
                Some((s, args)) => Some((s, self.instantiate_type_list(args, mapper))),
                None => None,
            }
        };
        if let Some((symbol, type_arguments)) = alias {
            self.ty_mut(result).alias = Some(std::rc::Rc::new(Alias { symbol, type_arguments }));
        }
        let args = self.ty(result).alias.as_ref().and_then(|a| a.type_arguments.clone());
        if let Some(args) = args {
            let propagating = self.propagating_flags_of_types(&args, 0);
            self.ty_mut(result).object_flags |= propagating;
        }
        result
    }

    pub(crate) fn is_type_parameter_possibly_referenced(&mut self, tp: TypeId, node: Node) -> bool {
        let symbol = self.ty(tp).symbol;
        if symbol != 0 && self.symbol(symbol).declarations.len() == 1 {
            let container = self.parent(self.symbol(symbol).declarations[0]);
            let mut n = node;
            while n != container {
                if n.is_none() || self.kind(n) == k::BLOCK {
                    return true;
                }
                if self.kind(n) == k::CONDITIONAL_TYPE {
                    let extends = self.child(n, F::ExtendsType);
                    if self.any_child(extends, |c, child| c.contains_reference(tp, child)) {
                        return true;
                    }
                }
                n = self.parent(n);
            }
            return self.contains_reference(tp, node);
        }
        true
    }

    fn any_child(&mut self, node: Node, mut f: impl FnMut(&mut Self, Node) -> bool) -> bool {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for c in children {
            let child = self.at(node, c);
            if f(self, child) {
                return true;
            }
        }
        false
    }

    fn contains_reference(&mut self, tp: TypeId, node: Node) -> bool {
        let is_this = self.type_parameter(tp).is_this_type;
        match self.kind(node) {
            k::THIS_TYPE => return is_this,
            k::IDENTIFIER => {
                return !is_this
                    && u::is_part_of_type_node(self.tree(node), node.id)
                    && self.maybe_type_parameter_reference(node)
                    && self.get_type_from_type_node_worker(node) == tp;
            }
            k::TYPE_QUERY => {
                let entity = self.child(node, F::ExprName);
                let first = self.get_first_identifier(entity);
                if self.text(first) != self.names.this {
                    let symbol = self.get_resolved_symbol(first);
                    let tp_symbol = self.ty(tp).symbol;
                    let tp_declaration = self.symbol(tp_symbol).declarations[0];
                    let scope = if self.kind(tp_declaration) == k::TYPE_PARAMETER {
                        self.parent(tp_declaration)
                    } else if is_this {
                        tp_declaration
                    } else {
                        Node::NONE
                    };
                    let declarations = self.symbol(symbol).declarations.clone();
                    if !declarations.is_empty() && scope.is_some() {
                        return declarations.iter().any(|&d| self.is_node_descendant_of(d, scope))
                            || self.elements(node, F::TypeArguments).into_iter().any(|a| self.contains_reference(tp, a));
                    }
                }
                return true;
            }
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                return self.type_node(node).is_none() && self.body(node).is_some()
                    || self.elements(node, F::TypeParameters).into_iter().any(|a| self.contains_reference(tp, a))
                    || self.parameters_of(node).into_iter().any(|a| self.contains_reference(tp, a))
                    || self.type_node(node).is_some() && {
                        let type_node = self.type_node(node);
                        self.contains_reference(tp, type_node)
                    };
            }
            _ => {}
        }
        self.any_child(node, |c, child| c.contains_reference(tp, child))
    }

    pub(crate) fn is_node_descendant_of(&self, node: Node, ancestor: Node) -> bool {
        let mut n = node;
        while n.is_some() {
            if n == ancestor {
                return true;
            }
            n = self.parent(n);
        }
        false
    }

    fn maybe_type_parameter_reference(&self, node: Node) -> bool {
        let parent = self.parent(node);
        !(self.kind(parent) == k::TYPE_REFERENCE && self.has_list(parent, F::TypeArguments) && node == self.child(parent, F::TypeName)
            || self.kind(parent) == k::IMPORT_TYPE
                && self.has_list(parent, F::TypeArguments)
                && node == self.child(parent, F::Qualifier))
    }

    pub(crate) fn get_first_identifier(&self, mut node: Node) -> Node {
        loop {
            match self.kind(node) {
                k::QUALIFIED_NAME => node = self.child(node, F::Left),
                k::PROPERTY_ACCESS_EXPRESSION => node = self.expression(node),
                _ => return node,
            }
        }
    }

    pub(crate) fn could_contain_type_variables(&mut self, t: TypeId) -> bool {
        let object_flags_ = self.object_flags(t);
        if object_flags_ & of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED != 0 {
            return object_flags_ & of::COULD_CONTAIN_TYPE_VARIABLES != 0;
        }
        let flags = self.flags(t);
        let result = flags & tf::INSTANTIABLE != 0
            || flags & tf::OBJECT != 0 && !self.is_non_generic_top_level_type(t) && {
                let of_ = self.ty(t).object_flags;
                let symbol = self.ty(t).symbol;
                of_ & of::REFERENCE != 0
                    && (self.object(t).node.is_some() || {
                        let arguments = self.get_type_arguments(t);
                        arguments.iter().any(|&a| self.could_contain_type_variables(a))
                    })
                    || of_ & of::ANONYMOUS != 0
                        && symbol != 0
                        && self.symbol(symbol).flags
                            & (sf::FUNCTION | sf::METHOD | sf::CLASS | sf::TYPE_LITERAL | sf::OBJECT_LITERAL)
                            != 0
                        && !self.symbol(symbol).declarations.is_empty()
                    || of_ & (of::MAPPED | of::REVERSE_MAPPED | of::OBJECT_REST_TYPE | of::INSTANTIATION_EXPRESSION_TYPE) != 0
            }
            || flags & tf::UNION_OR_INTERSECTION != 0
                && flags & tf::ENUM_LITERAL == 0
                && !self.is_non_generic_top_level_type(t)
                && self.types_of(t).into_iter().any(|t| self.could_contain_type_variables(t));
        if flags & tf::OBJECT_FLAGS_TYPE != 0 {
            self.ty_mut(t).object_flags |=
                of::COULD_CONTAIN_TYPE_VARIABLES_COMPUTED | if result { of::COULD_CONTAIN_TYPE_VARIABLES } else { 0 };
        }
        result
    }

    fn is_non_generic_top_level_type(&mut self, t: TypeId) -> bool {
        let Some(alias) = self.ty(t).alias.clone() else { return false };
        if alias.type_arguments.is_some() {
            return false;
        }
        let declaration = self.get_declaration_of_kind(alias.symbol, k::TYPE_ALIAS_DECLARATION);
        if declaration.is_none() {
            return false;
        }
        let mut n = self.parent(declaration);
        while n.is_some() {
            if self.kind(n) == k::SOURCE_FILE {
                return true;
            }
            if self.kind(n) != k::MODULE_DECLARATION {
                return false;
            }
            n = self.parent(n);
        }
        false
    }
}
