//! Mapped types.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::symbol_types::{Resolving, Target};
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, element_flags as ef, index_flags, object_flags as of, symbol_flags as sf, type_facts as facts,
    type_flags as tf,
};

/// `MappedTypeModifiers`.
pub(crate) mod modifiers {
    pub const INCLUDE_READONLY: u32 = 1;
    pub const EXCLUDE_READONLY: u32 = 2;
    pub const INCLUDE_OPTIONAL: u32 = 4;
    pub const EXCLUDE_OPTIONAL: u32 = 8;
}

/// `MappedTypeNameTypeKind`.
pub(crate) const NAME_TYPE_REMAPPING: u32 = 2;

impl<'p> Checker<'p> {
    fn mapped_declaration(&self, t: TypeId) -> Node {
        self.object(t).declaration
    }

    pub(crate) fn get_type_from_mapped_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let symbol = self.node_symbol(node);
        let t = self.create_object_type(of::MAPPED, symbol);
        self.object_mut(t).declaration = node;
        let alias = self.get_alias_symbol_for_type_node(node);
        if alias != 0 {
            let type_arguments = self.get_type_arguments_for_alias_symbol(alias);
            self.ty_mut(t).alias = Some(std::rc::Rc::new(Alias { symbol: alias, type_arguments }));
        }
        self.node_links_mut(node).resolved_type = Some(t);
        self.get_constraint_type_from_mapped_type(t);
        t
    }

    pub(crate) fn get_type_parameter_from_mapped_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.object(t).type_parameter;
        if cached != 0 {
            return cached;
        }
        let declaration = self.mapped_declaration(t);
        let parameter = self.child(declaration, F::TypeParameter);
        let symbol = self.get_symbol_of_declaration(parameter);
        let result = self.get_declared_type_of_type_parameter(symbol);
        self.object_mut(t).type_parameter = result;
        result
    }

    pub(crate) fn get_constraint_type_from_mapped_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.object(t).constraint_type;
        if cached != 0 {
            return cached;
        }
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let result = self.get_constraint_of_type_parameter(parameter).unwrap_or(self.intrinsics.error);
        self.object_mut(t).constraint_type = result;
        result
    }

    pub(crate) fn get_name_type_from_mapped_type(&mut self, t: TypeId) -> Option<TypeId> {
        let declaration = self.mapped_declaration(t);
        let node = self.child(declaration, F::NameType);
        if node.is_none() {
            return None;
        }
        if let Some(cached) = self.object(t).name_type {
            return Some(cached);
        }
        let mapper = self.object(t).mapper;
        let declared = self.get_type_from_type_node(node);
        let result = self.instantiate_type(declared, mapper);
        self.object_mut(t).name_type = Some(result);
        Some(result)
    }

    pub(crate) fn get_template_type_from_mapped_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.object(t).template_type;
        if cached != 0 {
            return cached;
        }
        let declaration = self.mapped_declaration(t);
        let node = self.type_node(declaration);
        let result = if node.is_some() {
            let declared = self.get_type_from_type_node(node);
            let optional = self.get_mapped_type_modifiers(t) & modifiers::INCLUDE_OPTIONAL != 0;
            let with = self.add_optionality(declared, true, optional);
            let mapper = self.object(t).mapper;
            self.instantiate_type(with, mapper)
        } else {
            self.intrinsics.error
        };
        self.object_mut(t).template_type = result;
        result
    }

    fn get_constraint_declaration_for_mapped_type(&mut self, t: TypeId) -> Node {
        let declaration = self.mapped_declaration(t);
        let parameter = self.child(declaration, F::TypeParameter);
        self.child(parameter, F::Constraint)
    }

    pub(crate) fn is_mapped_type_with_keyof_constraint_declaration(&mut self, t: TypeId) -> bool {
        let constraint = self.get_constraint_declaration_for_mapped_type(t);
        constraint.is_some()
            && self.kind(constraint) == k::TYPE_OPERATOR
            && self.tree(constraint).node(constraint.id).aux == u32::from(k::KEY_OF_KEYWORD)
    }

    pub(crate) fn get_modifiers_type_from_mapped_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.object(t).modifiers_type;
        if cached != 0 {
            return cached;
        }
        let result = if self.is_mapped_type_with_keyof_constraint_declaration(t) {
            let constraint = self.get_constraint_declaration_for_mapped_type(t);
            let operand = self.type_node(constraint);
            let declared = self.get_type_from_type_node(operand);
            let mapper = self.object(t).mapper;
            self.instantiate_type(declared, mapper)
        } else {
            let declaration = self.mapped_declaration(t);
            let declared = self.get_type_from_mapped_type_node(declaration);
            let constraint = self.get_constraint_type_from_mapped_type(declared);
            let extended = if constraint != 0 && self.flags(constraint) & tf::TYPE_PARAMETER != 0 {
                self.get_constraint_of_type_parameter(constraint).unwrap_or(0)
            } else {
                constraint
            };
            match (extended != 0).then(|| &self.ty(extended).data) {
                Some(&TypeData::Index { type_, .. }) => {
                    let mapper = self.object(t).mapper;
                    self.instantiate_type(type_, mapper)
                }
                _ => self.intrinsics.unknown,
            }
        };
        self.object_mut(t).modifiers_type = result;
        result
    }

    pub(crate) fn get_mapped_type_modifiers(&mut self, t: TypeId) -> u32 {
        let declaration = self.mapped_declaration(t);
        let readonly = self.child(declaration, F::ReadonlyToken);
        let question = self.child(declaration, F::QuestionToken);
        let mut result = 0;
        if readonly.is_some() {
            result |= if self.kind(readonly) == k::MINUS_TOKEN {
                modifiers::EXCLUDE_READONLY
            } else {
                modifiers::INCLUDE_READONLY
            };
        }
        if question.is_some() {
            result |= if self.kind(question) == k::MINUS_TOKEN {
                modifiers::EXCLUDE_OPTIONAL
            } else {
                modifiers::INCLUDE_OPTIONAL
            };
        }
        result
    }

    fn get_mapped_type_optionality(&mut self, t: TypeId) -> i32 {
        let m = self.get_mapped_type_modifiers(t);
        if m & modifiers::EXCLUDE_OPTIONAL != 0 {
            -1
        } else if m & modifiers::INCLUDE_OPTIONAL != 0 {
            1
        } else {
            0
        }
    }

    pub(crate) fn get_combined_mapped_type_optionality(&mut self, t: TypeId) -> i32 {
        if self.object_flags(t) & of::MAPPED != 0 {
            let own = self.get_mapped_type_optionality(t);
            if own != 0 {
                return own;
            }
            let modifiers_type = self.get_modifiers_type_from_mapped_type(t);
            return self.get_combined_mapped_type_optionality(modifiers_type);
        }
        if self.flags(t) & tf::INTERSECTION != 0 {
            let types = self.types_of(t);
            let first = self.get_combined_mapped_type_optionality(types[0]);
            for &part in &types[1..] {
                if self.get_combined_mapped_type_optionality(part) != first {
                    return 0;
                }
            }
            return first;
        }
        0
    }

    pub(crate) fn is_generic_mapped_type(&mut self, t: TypeId) -> bool {
        if self.object_flags(t) & of::MAPPED == 0 {
            return false;
        }
        let constraint = self.get_constraint_type_from_mapped_type(t);
        if self.is_generic_index_type(constraint) {
            return true;
        }
        if let Some(name_type) = self.get_name_type_from_mapped_type(t) {
            let parameter = self.get_type_parameter_from_mapped_type(t);
            let mapper = self.create_unary_mapper(parameter, constraint);
            let instantiated = self.instantiate_type(name_type, mapper);
            return self.is_generic_index_type(instantiated);
        }
        false
    }

    pub(crate) fn get_mapped_type_name_type_kind(&mut self, t: TypeId) -> u32 {
        let Some(name_type) = self.get_name_type_from_mapped_type(t) else { return 0 };
        let parameter = self.get_type_parameter_from_mapped_type(t);
        if self.is_type_assignable_to(name_type, parameter) {
            1
        } else {
            NAME_TYPE_REMAPPING
        }
    }

    /// `forEachMappedTypePropertyKeyTypeAndIndexSignatureKeyType`.
    fn mapped_property_key_types(&mut self, t: TypeId, include: u32, strings_only: bool) -> Vec<TypeId> {
        let mut keys = Vec::new();
        for &property in self.get_properties_of_type(t).iter() {
            keys.push(self.get_literal_type_from_property(property, include, false));
        }
        if self.flags(t) & tf::ANY != 0 {
            keys.push(self.intrinsics.string);
        } else {
            for &info in self.get_index_infos_of_type(t).iter() {
                let key = self.index_infos[info as usize].key_type;
                if !strings_only || self.flags(key) & (tf::STRING | tf::TEMPLATE_LITERAL) != 0 {
                    keys.push(key);
                }
            }
        }
        keys
    }

    pub(crate) fn get_lower_bound_of_key_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if let TypeData::Index { type_, .. } = self.ty(t).data {
            let apparent = self.get_apparent_type(type_);
            return if self.is_generic_tuple_type(apparent) {
                self.get_known_keys_of_tuple_type(apparent)
            } else {
                self.get_index_type(apparent)
            };
        }
        if flags & tf::CONDITIONAL != 0 {
            let root = self.conditional_root(t);
            if root.is_distributive {
                let check_type = self.conditional_check_type(t);
                let constraint = self.get_lower_bound_of_key_type(check_type);
                if constraint != check_type {
                    let mapper = self.conditional_mapper(t);
                    let prepended = self.prepend_type_mapping(root.check_type, constraint, mapper);
                    return self.get_conditional_type_instantiation(t, prepended, false, 0, None);
                }
            }
            return t;
        }
        if flags & tf::UNION != 0 {
            let parts: Vec<TypeId> =
                self.types_of(t).into_iter().map(|part| self.get_lower_bound_of_key_type(part)).collect();
            return self.get_union_type_ex(&parts, crate::generated::flags::union_reduction::NONE, 0, None, 0);
        }
        if flags & tf::INTERSECTION != 0 {
            let types = self.types_of(t);
            if types.len() == 2
                && self.flags(types[0]) & (tf::STRING | tf::NUMBER | tf::BIG_INT) != 0
                && types[1] == self.intrinsics.empty_type_literal
            {
                return t;
            }
            let mapped: Vec<TypeId> = types.iter().map(|&part| self.get_lower_bound_of_key_type(part)).collect();
            return if mapped == types { t } else { self.get_intersection_type(&mapped) };
        }
        t
    }

    pub(crate) fn resolve_mapped_type_members(&mut self, t: TypeId) {
        let empty = self.empty_symbols;
        self.set_structured_type_members(t, empty, empty_list(), empty_list(), empty_list());
        let members = self.create_symbol_table();
        let mut index_infos = Vec::new();
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let constraint_type = self.get_constraint_type_from_mapped_type(t);
        let target = self.object(t).target;
        let mapped = if target != 0 { target } else { t };
        let name_type = self.get_name_type_from_mapped_type(mapped);
        let link_declarations = self.get_mapped_type_name_type_kind(mapped) != NAME_TYPE_REMAPPING;
        let template = self.get_template_type_from_mapped_type(mapped);
        let modifiers_source = self.get_modifiers_type_from_mapped_type(t);
        let modifiers_type = self.get_apparent_type(modifiers_source);
        let template_modifiers = self.get_mapped_type_modifiers(t);
        let include = tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE;
        let keys = if self.is_mapped_type_with_keyof_constraint_declaration(t) {
            self.mapped_property_key_types(modifiers_type, include, false)
        } else {
            let bound = self.get_lower_bound_of_key_type(constraint_type);
            if self.flags(bound) & tf::UNION != 0 { self.types_of(bound) } else { vec![bound] }
        };
        for key_type in keys {
            let property_name_type = match name_type {
                Some(name_type) => {
                    let mapper = self.object(t).mapper;
                    let mapper = self.append_type_mapping(mapper, parameter, key_type);
                    self.instantiate_type(name_type, mapper)
                }
                None => key_type,
            };
            let parts = if self.flags(property_name_type) & tf::UNION != 0 {
                self.types_of(property_name_type)
            } else {
                vec![property_name_type]
            };
            for name_part in parts {
                if self.is_type_usable_as_property_name(name_part) {
                    let property_name = self.get_property_name_from_type(name_part);
                    let existing = self.table_get(members, property_name);
                    if existing != 0 {
                        let old_name = self.links(existing).name_type.expect("a name type");
                        let union = self.get_union_type(&[old_name, name_part]);
                        self.links_mut(existing).name_type = Some(union);
                        let old_key = self.links(existing).key_type.expect("a key type");
                        let union = self.get_union_type(&[old_key, key_type]);
                        self.links_mut(existing).key_type = Some(union);
                        continue;
                    }
                    let modifiers_property = if self.is_type_usable_as_property_name(key_type) {
                        let name = self.get_property_name_from_type(key_type);
                        self.get_property_of_type(modifiers_type, name)
                    } else {
                        0
                    };
                    let property_optional =
                        modifiers_property != 0 && self.symbol(modifiers_property).flags & sf::OPTIONAL != 0;
                    let is_optional = template_modifiers & modifiers::INCLUDE_OPTIONAL != 0
                        || template_modifiers & modifiers::EXCLUDE_OPTIONAL == 0 && property_optional;
                    let is_readonly = template_modifiers & modifiers::INCLUDE_READONLY != 0
                        || template_modifiers & modifiers::EXCLUDE_READONLY == 0
                            && modifiers_property != 0
                            && self.is_readonly_symbol(modifiers_property);
                    let strip_optional = self.strict_null_checks() && !is_optional && property_optional;
                    let late =
                        if modifiers_property != 0 { self.get_check_flags(modifiers_property) & cf::LATE } else { 0 };
                    let property = self.create_symbol_with(
                        sf::PROPERTY | if is_optional { sf::OPTIONAL } else { 0 },
                        property_name,
                        late | cf::MAPPED
                            | if is_readonly { cf::READONLY } else { 0 }
                            | if strip_optional { cf::STRIP_OPTIONAL } else { 0 },
                    );
                    let links = self.links_mut(property);
                    links.mapped_type = t;
                    links.name_type = Some(name_part);
                    links.key_type = Some(key_type);
                    if modifiers_property != 0 {
                        links.synthetic_origin = modifiers_property;
                        let declarations = if link_declarations {
                            self.symbol(modifiers_property).declarations.clone()
                        } else {
                            Vec::new()
                        };
                        self.sym(property).declarations = declarations;
                    }
                    self.table_set(members, property_name, property);
                } else if self.is_valid_index_key_type(name_part)
                    || self.flags(name_part) & (tf::ANY | tf::ENUM) != 0
                {
                    let flags = self.flags(name_part);
                    let index_key = if flags & (tf::ANY | tf::STRING) != 0 {
                        self.intrinsics.string
                    } else if flags & (tf::NUMBER | tf::ENUM) != 0 {
                        self.intrinsics.number
                    } else {
                        name_part
                    };
                    let mapper = self.object(t).mapper;
                    let mapper = self.append_type_mapping(mapper, parameter, key_type);
                    let property_type = self.instantiate_type(template, mapper);
                    let source_readonly = self
                        .get_applicable_index_info(modifiers_type, name_part)
                        .is_some_and(|i| self.index_infos[i as usize].is_readonly);
                    let is_readonly = template_modifiers & modifiers::INCLUDE_READONLY != 0
                        || template_modifiers & modifiers::EXCLUDE_READONLY == 0 && source_readonly;
                    let info = self.create_index_info(index_key, property_type, is_readonly, Node::NONE, 0);
                    self.append_index_info(&mut index_infos, info, true);
                }
            }
        }
        self.set_structured_type_members(t, members, empty_list(), empty_list(), index_infos.into());
    }

    pub(crate) fn get_type_of_mapped_symbol(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let mapped = self.links(symbol).mapped_type;
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::Type) {
            self.object_mut(mapped).contains_error = true;
            return self.intrinsics.error;
        }
        let target = self.object(mapped).target;
        let template = self.get_template_type_from_mapped_type(if target != 0 { target } else { mapped });
        let parameter = self.get_type_parameter_from_mapped_type(mapped);
        let key = self.links(symbol).key_type.expect("a key type");
        let mapper = self.object(mapped).mapper;
        let mapper = self.append_type_mapping(mapper, parameter, key);
        let property_type = self.instantiate_type(template, mapper);
        let mut t = if self.strict_null_checks()
            && self.symbol(symbol).flags & sf::OPTIONAL != 0
            && !self.maybe_type_of_kind(property_type, tf::UNDEFINED | tf::VOID)
        {
            self.get_optional_type(property_type, true)
        } else if self.get_check_flags(symbol) & cf::STRIP_OPTIONAL != 0 {
            self.remove_missing_or_undefined_type(property_type)
        } else {
            property_type
        };
        if !self.pop_type_resolution() {
            let name = self.symbol_to_string(symbol);
            let text = self.type_to_string(mapped);
            let node = self.current_node;
            self.error(node, d::Type_of_property_0_circularly_references_itself_in_mapped_type_1, &[&name, &text]);
            t = self.intrinsics.error;
        }
        *self.links_mut(symbol).type_.get_or_insert(t)
    }

    pub(crate) fn get_homomorphic_type_variable(&mut self, t: TypeId) -> Option<TypeId> {
        let constraint = self.get_constraint_type_from_mapped_type(t);
        let TypeData::Index { type_, .. } = self.ty(constraint).data else { return None };
        let variable = self.get_actual_type_variable(type_);
        (self.flags(variable) & tf::TYPE_PARAMETER != 0).then_some(variable)
    }

    fn is_array_or_tuple_or_intersection(&mut self, t: TypeId) -> bool {
        self.flags(t) & tf::INTERSECTION != 0 && self.types_of(t).into_iter().all(|p| self.is_array_or_tuple_type(p))
    }

    pub(crate) fn get_apparent_type_of_mapped_type(&mut self, t: TypeId) -> TypeId {
        let cached = self.object(t).resolved_apparent_type;
        if cached != 0 {
            return cached;
        }
        let result = self.resolve_apparent_type_of_mapped_type(t);
        self.object_mut(t).resolved_apparent_type = result;
        result
    }

    fn resolve_apparent_type_of_mapped_type(&mut self, t: TypeId) -> TypeId {
        let target = match self.object(t).target {
            0 => t,
            target => target,
        };
        let variable = self.get_homomorphic_type_variable(target);
        let declaration = self.mapped_declaration(target);
        if let Some(variable) = variable {
            if self.child(declaration, F::NameType).is_none() {
                let modifiers_type = self.get_modifiers_type_from_mapped_type(t);
                let constraint = if self.is_generic_mapped_type(modifiers_type) {
                    self.get_apparent_type_of_mapped_type(modifiers_type)
                } else {
                    self.get_base_constraint_of_type(modifiers_type)
                };
                if constraint != 0
                    && self.every_type(constraint, |c, p| {
                        c.is_array_or_tuple_type(p) || c.is_array_or_tuple_or_intersection(p)
                    })
                {
                    let mapper = self.object(t).mapper;
                    let mapper = self.prepend_type_mapping(variable, constraint, mapper);
                    return self.instantiate_type(target, mapper);
                }
            }
        }
        t
    }

    pub(crate) fn is_mapped_type_generic_indexed_access(&mut self, t: TypeId) -> bool {
        let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(t).data else { return false };
        if self.object_flags(object_type) & of::MAPPED == 0
            || self.is_generic_mapped_type(object_type)
            || !self.is_generic_index_type(index_type)
            || self.get_mapped_type_modifiers(object_type) & modifiers::EXCLUDE_OPTIONAL != 0
        {
            return false;
        }
        let declaration = self.mapped_declaration(object_type);
        self.child(declaration, F::NameType).is_none()
    }

    pub(crate) fn instantiate_mapped_type(
        &mut self,
        t: TypeId,
        mapper: MapperId,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        if let Some(variable) = self.get_homomorphic_type_variable(t) {
            let mapped_variable = self.instantiate_type(variable, mapper);
            if variable != mapped_variable {
                let reduced = self.get_reduced_type(mapped_variable);
                let each = |c: &mut Self, part: TypeId| c.instantiate_mapped_constituent(t, variable, part, mapper);
                return self.map_type_with_alias(reduced, each, alias_symbol, alias_type_arguments);
            }
        }
        let constraint = self.get_constraint_type_from_mapped_type(t);
        if self.instantiate_type(constraint, mapper) == self.intrinsics.wildcard {
            self.intrinsics.wildcard
        } else {
            self.instantiate_anonymous_type(t, mapper, alias_symbol, alias_type_arguments)
        }
    }

    fn instantiate_mapped_constituent(&mut self, t: TypeId, variable: TypeId, part: TypeId, mapper: MapperId) -> TypeId {
        let flags = self.flags(part);
        if flags & (tf::ANY_OR_UNKNOWN | tf::INSTANTIABLE_NON_PRIMITIVE | tf::OBJECT | tf::INTERSECTION) == 0
            || part == self.intrinsics.wildcard
            || self.is_error_type(part)
        {
            return part;
        }
        let declaration = self.mapped_declaration(t);
        if self.child(declaration, F::NameType).is_none() {
            let mut array = self.is_array_type(part);
            if !array
                && flags & tf::ANY != 0
                && self
                    .find_resolution_cycle_start_index(Target::Type(variable), Resolving::ImmediateBaseConstraint)
                    .is_none()
            {
                if let Some(constraint) = self.get_constraint_of_type_parameter(variable) {
                    array = self.every_type(constraint, |c, p| c.is_array_or_tuple_type(p));
                }
            }
            if array {
                let mapper = self.prepend_type_mapping(variable, part, mapper);
                return self.instantiate_mapped_array_type(part, t, mapper);
            }
            if self.is_tuple_type(part) {
                return self.instantiate_mapped_tuple_type(part, t, variable, mapper);
            }
            if self.is_array_or_tuple_or_intersection(part) {
                let parts: Vec<TypeId> = self
                    .types_of(part)
                    .into_iter()
                    .map(|p| self.instantiate_mapped_constituent(t, variable, p, mapper))
                    .collect();
                return self.get_intersection_type(&parts);
            }
        }
        let prepended = self.prepend_type_mapping(variable, part, mapper);
        self.instantiate_anonymous_type(t, prepended, 0, None)
    }

    fn get_modified_readonly_state(state: bool, m: u32) -> bool {
        if m & modifiers::INCLUDE_READONLY != 0 {
            true
        } else if m & modifiers::EXCLUDE_READONLY != 0 {
            false
        } else {
            state
        }
    }

    fn instantiate_mapped_array_type(&mut self, array: TypeId, mapped: TypeId, mapper: MapperId) -> TypeId {
        let number = self.intrinsics.number;
        let element = self.instantiate_mapped_type_template(mapped, number, true, mapper);
        if self.is_error_type(element) {
            return self.intrinsics.error;
        }
        let state = self.is_readonly_array_type(array);
        let m = self.get_mapped_type_modifiers(mapped);
        self.create_array_type(element, Self::get_modified_readonly_state(state, m))
    }

    fn instantiate_mapped_tuple_type(&mut self, tuple: TypeId, mapped: TypeId, variable: TypeId, mapper: MapperId) -> TypeId {
        let element_flags = self.tuple_element_flags(tuple);
        let fixed_length = self.tuple_fixed_length(tuple);
        let fixed_mapper =
            if fixed_length != 0 { self.prepend_type_mapping(variable, tuple, mapper) } else { mapper };
        let elements = self.get_element_types(tuple);
        let mut new_elements = Vec::with_capacity(elements.len());
        for (i, &element) in elements.iter().enumerate() {
            let flags = element_flags[i];
            let result = if i < fixed_length {
                let name = self.atom(&i.to_string());
                let key = self.get_string_literal_type(name);
                self.instantiate_mapped_type_template(mapped, key, flags & ef::OPTIONAL != 0, fixed_mapper)
            } else if flags & ef::VARIADIC != 0 {
                let mapper = self.prepend_type_mapping(variable, element, mapper);
                self.instantiate_type(mapped, mapper)
            } else {
                let array = self.create_array_type(element, false);
                let mapper = self.prepend_type_mapping(variable, array, mapper);
                let instantiated = self.instantiate_type(mapped, mapper);
                self.get_element_type_of_array_type(instantiated).unwrap_or(self.intrinsics.unknown)
            };
            new_elements.push(result);
        }
        let m = self.get_mapped_type_modifiers(mapped);
        let new_flags: Vec<u32> = element_flags
            .iter()
            .map(|&f| {
                if m & modifiers::INCLUDE_OPTIONAL != 0 && f & ef::REQUIRED != 0 {
                    ef::OPTIONAL
                } else if m & modifiers::INCLUDE_OPTIONAL == 0 && m & modifiers::EXCLUDE_OPTIONAL != 0 && f & ef::OPTIONAL != 0 {
                    ef::REQUIRED
                } else {
                    f
                }
            })
            .collect();
        let target = self.object(tuple).target;
        let readonly = Self::get_modified_readonly_state(self.object(target).readonly, m);
        let labels = self.object(target).labeled_element_declarations.clone().map_or_else(Vec::new, |l| l.to_vec());
        if new_elements.contains(&self.intrinsics.error) {
            return self.intrinsics.error;
        }
        self.create_tuple_type(new_elements, Some(new_flags), readonly, labels)
    }

    fn instantiate_mapped_type_template(&mut self, t: TypeId, key: TypeId, is_optional: bool, mapper: MapperId) -> TypeId {
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let template_mapper = self.append_type_mapping(mapper, parameter, key);
        let target = self.object(t).target;
        let template = self.get_template_type_from_mapped_type(if target != 0 { target } else { t });
        let property_type = self.instantiate_type(template, template_mapper);
        let m = self.get_mapped_type_modifiers(t);
        if self.strict_null_checks()
            && m & modifiers::INCLUDE_OPTIONAL != 0
            && !self.maybe_type_of_kind(property_type, tf::UNDEFINED | tf::VOID)
        {
            self.get_optional_type(property_type, true)
        } else if self.strict_null_checks() && m & modifiers::EXCLUDE_OPTIONAL != 0 && is_optional {
            self.get_type_with_facts(property_type, facts::NE_UNDEFINED)
        } else {
            property_type
        }
    }

    pub(crate) fn substitute_indexed_mapped_type(&mut self, object: TypeId, index: TypeId) -> TypeId {
        let parameter = self.get_type_parameter_from_mapped_type(object);
        let mapper = self.create_unary_mapper(parameter, index);
        let own = self.object(object).mapper;
        let template_mapper = self.combine_type_mappers(own, mapper);
        let target = self.object(object).target;
        let template = self.get_template_type_from_mapped_type(if target != 0 { target } else { object });
        let instantiated = self.instantiate_type(template, template_mapper);
        let is_optional = self.get_mapped_type_optionality(object) > 0
            || if self.is_generic_type(object) {
                let modifiers_type = self.get_modifiers_type_from_mapped_type(object);
                self.get_combined_mapped_type_optionality(modifiers_type) > 0
            } else {
                self.could_access_optional_property(object, index)
            };
        self.add_optionality(instantiated, true, is_optional)
    }

    fn could_access_optional_property(&mut self, object: TypeId, index: TypeId) -> bool {
        let constraint = self.get_base_constraint_of_type(index);
        constraint != 0
            && self.get_properties_of_type(object).iter().any(|&property| {
                self.symbol(property).flags & sf::OPTIONAL != 0 && {
                    let key = self.get_literal_type_from_property(property, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
                    self.is_type_assignable_to(key, constraint)
                }
            })
    }

    pub(crate) fn get_index_type_for_mapped_type(&mut self, t: TypeId, flags: u32) -> TypeId {
        let parameter = self.get_type_parameter_from_mapped_type(t);
        let constraint = self.get_constraint_type_from_mapped_type(t);
        let target = self.object(t).target;
        let name_type = self.get_name_type_from_mapped_type(if target != 0 { target } else { t });
        if name_type.is_none() && flags & index_flags::NO_INDEX_SIGNATURES == 0 {
            return constraint;
        }
        let keys = if self.is_generic_index_type(constraint) {
            if self.is_mapped_type_with_keyof_constraint_declaration(t) {
                return self.get_index_type_for_generic_type(t, flags);
            }
            if self.flags(constraint) & tf::UNION != 0 { self.types_of(constraint) } else { vec![constraint] }
        } else if self.is_mapped_type_with_keyof_constraint_declaration(t) {
            let source = self.get_modifiers_type_from_mapped_type(t);
            let apparent = self.get_apparent_type(source);
            self.mapped_property_key_types(apparent, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, flags & index_flags::STRINGS_ONLY != 0)
        } else {
            let bound = self.get_lower_bound_of_key_type(constraint);
            if self.flags(bound) & tf::UNION != 0 { self.types_of(bound) } else { vec![bound] }
        };
        let mut key_types = Vec::new();
        for key in keys {
            let property_name_type = match name_type {
                Some(name_type) => {
                    let mapper = self.object(t).mapper;
                    let mapper = self.append_type_mapping(mapper, parameter, key);
                    self.instantiate_type(name_type, mapper)
                }
                None => key,
            };
            key_types.push(if property_name_type == self.intrinsics.string {
                self.intrinsics.string_or_number
            } else {
                property_name_type
            });
        }
        let mut result = self.get_union_type(&key_types);
        if flags & index_flags::NO_INDEX_SIGNATURES != 0 {
            result = self.filter_type(result, |c, t| c.flags(t) & (tf::ANY | tf::STRING) == 0);
        }
        if self.flags(result) & tf::UNION != 0
            && self.flags(constraint) & tf::UNION != 0
            && self.types_of(result) == self.types_of(constraint)
        {
            return constraint;
        }
        result
    }

    /// `getApparentMappedTypeKeys`: what an `as` clause makes of the keys of the type mapped over.
    pub(crate) fn get_apparent_mapped_type_keys(&mut self, name_type: TypeId, target: TypeId) -> TypeId {
        let modifiers = self.get_modifiers_type_from_mapped_type(target);
        let modifiers = self.get_apparent_type(modifiers);
        let parameter = self.get_type_parameter_from_mapped_type(target);
        let mut keys = Vec::new();
        for key in self.mapped_property_key_types(modifiers, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false) {
            let mapper = self.object(target).mapper;
            let mapper = self.append_type_mapping(mapper, parameter, key);
            keys.push(self.instantiate_type(name_type, mapper));
        }
        self.get_union_type(&keys)
    }

    /// The keys a relation compares for a deferred index of the mapped type `t`.
    pub(crate) fn get_mapped_type_target_keys(&mut self, t: TypeId, with_name: bool) -> TypeId {
        let name_type = self.get_name_type_from_mapped_type(t);
        match name_type {
            Some(name_type) if self.is_mapped_type_with_keyof_constraint_declaration(t) => {
                let keys = self.get_apparent_mapped_type_keys(name_type, t);
                if with_name {
                    self.get_union_type(&[keys, name_type])
                } else {
                    keys
                }
            }
            Some(name_type) => name_type,
            None => self.get_constraint_type_from_mapped_type(t),
        }
    }

    pub(crate) fn has_distributive_name_type(&mut self, mapped: TypeId) -> bool {
        let variable = self.get_type_parameter_from_mapped_type(mapped);
        let name_type = self.get_name_type_from_mapped_type(mapped).unwrap_or(variable);
        self.is_distributive_over(name_type, variable)
    }

    fn is_distributive_over(&mut self, t: TypeId, variable: TypeId) -> bool {
        let flags = self.flags(t);
        if flags
            & (tf::ANY_OR_UNKNOWN
                | tf::PRIMITIVE
                | tf::NEVER
                | tf::TYPE_PARAMETER
                | tf::OBJECT
                | tf::NON_PRIMITIVE)
            != 0
        {
            true
        } else if flags & tf::CONDITIONAL != 0 {
            self.conditional_root(t).is_distributive && self.conditional_check_type(t) == variable
        } else if flags & (tf::UNION_OR_INTERSECTION | tf::TEMPLATE_LITERAL) != 0 {
            let parts = match &self.ty(t).data {
                TypeData::TemplateLiteral { types, .. } => types.to_vec(),
                _ => self.types_of(t),
            };
            parts.into_iter().all(|p| self.is_distributive_over(p, variable))
        } else if let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(t).data {
            self.is_distributive_over(object_type, variable) && self.is_distributive_over(index_type, variable)
        } else if let TypeData::Substitution { base_type, constraint } = self.ty(t).data {
            self.is_distributive_over(base_type, variable) && self.is_distributive_over(constraint, variable)
        } else if let TypeData::StringMapping { type_ } = self.ty(t).data {
            self.is_distributive_over(type_, variable)
        } else {
            false
        }
    }

    pub(crate) fn check_mapped_type(&mut self, node: Node) {
        if let Some(&member) = self.elements(node, F::Members).first() {
            self.grammar_error_on_node(member, d::A_mapped_type_may_not_declare_properties_or_methods, &[]);
        }
        let parameter = self.child(node, F::TypeParameter);
        self.check_source_element(parameter);
        let name_node = self.child(node, F::NameType);
        self.check_source_element(name_node);
        let type_node = self.type_node(node);
        self.check_source_element(type_node);
        if type_node.is_none() {
            let any = self.intrinsics.any;
            self.report_implicit_any(node, any, None);
        }
        let t = self.get_type_from_mapped_type_node(node);
        let expected = self.intrinsics.string_number_symbol;
        if let Some(name_type) = self.get_name_type_from_mapped_type(t) {
            self.check_type_assignable_to(name_type, expected, name_node, None);
        } else {
            let constraint = self.get_constraint_type_from_mapped_type(t);
            let constraint_node = self.child(parameter, F::Constraint);
            self.check_type_assignable_to(constraint, expected, constraint_node, None);
        }
    }
}
