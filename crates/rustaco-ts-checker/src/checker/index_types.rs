//! `keyof T` and `T[K]`.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::declared::utf16;
use super::properties::is_numeric_literal_name;
use super::Checker;
use crate::diagnostics::MessageChain;
use crate::generated::flags::{object_flags as of, symbol_flags as sf, type_flags as tf, union_reduction};

/// `AccessFlags`.
pub(crate) mod access {
    pub const INCLUDE_UNDEFINED: u32 = 1;
    pub const NO_INDEX_SIGNATURES: u32 = 2;
    pub const WRITING: u32 = 4;
    pub const CACHE_SYMBOL: u32 = 8;
    pub const ALLOW_MISSING: u32 = 16;
    pub const EXPRESSION_POSITION: u32 = 32;
    pub const REPORT_DEPRECATED: u32 = 64;
    pub const SUPPRESS_NO_IMPLICIT_ANY: u32 = 128;
    pub const CONTEXTUAL: u32 = 256;
}

/// `IndexFlags`.
mod index_flags {
    pub const STRINGS_ONLY: u32 = 1;
    pub const NO_INDEX_SIGNATURES: u32 = 2;
}

impl<'p> Checker<'p> {
    pub(crate) fn get_index_type(&mut self, t: TypeId) -> TypeId {
        self.get_index_type_ex(t, 0)
    }

    pub(crate) fn get_index_type_ex(&mut self, t: TypeId, flags: u32) -> TypeId {
        let t = self.get_reduced_type(t);
        if self.is_no_infer_type(t) {
            if let TypeData::Substitution { base_type, .. } = self.ty(t).data {
                let keys = self.get_index_type_ex(base_type, flags);
                return self.get_no_infer_type(keys);
            }
        }
        if self.should_defer_index_type(t, flags) {
            return self.get_index_type_for_generic_type(t, flags);
        }
        let type_flags = self.flags(t);
        if type_flags & tf::UNION != 0 {
            let parts: Vec<TypeId> = self.types_of(t).into_iter().map(|c| self.get_index_type_ex(c, flags)).collect();
            return self.get_intersection_type(&parts);
        }
        if type_flags & tf::INTERSECTION != 0 {
            let parts: Vec<TypeId> = self.types_of(t).into_iter().map(|c| self.get_index_type_ex(c, flags)).collect();
            return self.get_union_type(&parts);
        }
        if self.object_flags(t) & of::MAPPED != 0 {
            return self.get_index_type_for_mapped_type(t, flags);
        }
        if t == self.intrinsics.wildcard {
            return t;
        }
        if type_flags & tf::UNKNOWN != 0 {
            return self.intrinsics.never;
        }
        if type_flags & (tf::ANY | tf::NEVER) != 0 {
            return self.intrinsics.string_number_symbol;
        }
        let include = if flags & index_flags::NO_INDEX_SIGNATURES != 0 { tf::STRING_LITERAL } else { tf::STRING_LIKE }
            | if flags & index_flags::STRINGS_ONLY != 0 { 0 } else { tf::NUMBER_LIKE | tf::ES_SYMBOL_LIKE };
        self.get_literal_type_from_properties(t, include, flags == 0)
    }

    pub(crate) fn should_defer_index_type(&mut self, t: TypeId, flags: u32) -> bool {
        let type_flags = self.flags(t);
        if type_flags & tf::INSTANTIABLE_NON_PRIMITIVE != 0 || self.is_generic_tuple_type(t) {
            return true;
        }
        if self.is_generic_mapped_type(t)
            && (!self.has_distributive_name_type(t)
                || self.get_mapped_type_name_type_kind(t) == super::mapped::NAME_TYPE_REMAPPING)
        {
            return true;
        }
        if type_flags & tf::UNION != 0 && flags & 4 == 0 && self.is_generic_reducible_type(t) {
            return true;
        }
        type_flags & tf::INTERSECTION != 0 && self.maybe_type_of_kind(t, tf::INSTANTIABLE) && {
            let mut any = false;
            for part in self.types_of(t) {
                any = any || self.is_empty_anonymous_object_type(part);
            }
            any
        }
    }

    pub(crate) fn is_generic_reducible_type(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::UNION != 0 && self.object_flags(t) & of::CONTAINS_INTERSECTIONS != 0 {
            let mut any = false;
            for part in self.types_of(t) {
                any = any || self.is_generic_reducible_type(part);
            }
            return any;
        }
        self.flags(t) & tf::INTERSECTION != 0 && self.is_reducible_intersection(t)
    }

    fn is_reducible_intersection(&mut self, t: TypeId) -> bool {
        let mut filled = self.ty(t).unique_literal_filled_instantiation;
        if filled == 0 {
            let mapper = self.unique_literal_mapper;
            filled = self.instantiate_type(t, mapper);
            self.ty_mut(t).unique_literal_filled_instantiation = filled;
        }
        self.get_reduced_type(filled) != filled
    }

    pub(crate) fn get_index_type_for_generic_type(&mut self, t: TypeId, flags: u32) -> TypeId {
        let strings_only = flags & index_flags::STRINGS_ONLY != 0;
        let cached = match &self.ty(t).data {
            TypeData::Union(u) => if strings_only { u.resolved_string_index_type } else { u.resolved_index_type },
            TypeData::Intersection(i) => if strings_only { i.resolved_string_index_type } else { i.resolved_index_type },
            TypeData::TypeParameter(p) => if strings_only { p.resolved_string_index_type } else { p.resolved_index_type },
            _ => self.generic_index_types.get(&(t, strings_only)).copied().unwrap_or(0),
        };
        if cached != 0 {
            return cached;
        }
        let result = self.create_index_type(t, if strings_only { index_flags::STRINGS_ONLY } else { 0 });
        match &mut self.ty_mut(t).data {
            TypeData::Union(u) => *if strings_only { &mut u.resolved_string_index_type } else { &mut u.resolved_index_type } = result,
            TypeData::Intersection(i) => *if strings_only { &mut i.resolved_string_index_type } else { &mut i.resolved_index_type } = result,
            TypeData::TypeParameter(p) => *if strings_only { &mut p.resolved_string_index_type } else { &mut p.resolved_index_type } = result,
            _ => {
                self.generic_index_types.insert((t, strings_only), result);
            }
        }
        result
    }

    fn create_index_type(&mut self, t: TypeId, flags: u32) -> TypeId {
        let result = self.create_type(tf::INDEX);
        self.ty_mut(result).data = TypeData::Index { type_: t, index_flags: flags };
        result
    }

    fn get_literal_type_from_properties(&mut self, t: TypeId, include: u32, include_origin: bool) -> TypeId {
        let has_alias = self.ty(t).alias.is_some();
        let origin = if include_origin && (self.object_flags(t) & (of::CLASS | of::INTERFACE) != 0 || has_alias) {
            self.create_index_type(t, 0)
        } else {
            0
        };
        let mut types = Vec::new();
        for &property in self.get_properties_of_type(t).iter() {
            types.push(self.get_literal_type_from_property(property, include, false));
        }
        for &info in self.index_infos_of_structured_type(t).iter() {
            let key = self.index_infos[info as usize].key_type;
            types.push(if info != self.enum_number_index_info && self.is_key_type_included(key, include) {
                if key == self.intrinsics.string && include & tf::NUMBER != 0 {
                    self.intrinsics.string_or_number
                } else {
                    key
                }
            } else {
                self.intrinsics.never
            });
        }
        self.get_union_type_ex(&types, union_reduction::LITERAL, 0, None, origin)
    }

    fn is_key_type_included(&self, t: TypeId, include: u32) -> bool {
        self.flags(t) & include != 0
            || self.flags(t) & tf::INTERSECTION != 0 && self.types_of(t).into_iter().any(|c| self.is_key_type_included(c, include))
    }

    pub(crate) fn get_extract_string_type(&mut self, t: TypeId) -> TypeId {
        let extract = self.get_global_type_alias_symbol("Extract", 2);
        let string = self.intrinsics.string;
        if extract != 0 {
            self.get_type_alias_instantiation(extract, Some(vec![t, string]), 0, None)
        } else {
            string
        }
    }

    pub(crate) fn get_indexed_access_type(&mut self, object: TypeId, index: TypeId) -> TypeId {
        self.get_indexed_access_type_or_undefined(object, index, 0).unwrap_or(self.intrinsics.unknown)
    }

    pub(crate) fn get_indexed_access_type_ex(
        &mut self,
        object: TypeId,
        index: TypeId,
        flags: u32,
        node: Node,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> TypeId {
        match self.get_indexed_access_type_full(object, index, flags, node, alias_symbol, alias_type_arguments) {
            Some(t) => t,
            None if node.is_some() => self.intrinsics.error,
            None => self.intrinsics.unknown,
        }
    }

    pub(crate) fn get_indexed_access_type_or_undefined(&mut self, object: TypeId, index: TypeId, flags: u32) -> Option<TypeId> {
        self.get_indexed_access_type_full(object, index, flags, Node::NONE, 0, None)
    }

    pub(crate) fn get_indexed_access_type_at(&mut self, object: TypeId, index: TypeId, flags: u32, node: Node) -> Option<TypeId> {
        self.get_indexed_access_type_full(object, index, flags, node, 0, None)
    }

    fn get_indexed_access_type_full(
        &mut self,
        object: TypeId,
        mut index: TypeId,
        mut flags: u32,
        node: Node,
        alias_symbol: SymbolId,
        alias_type_arguments: Option<List<TypeId>>,
    ) -> Option<TypeId> {
        let wildcard = self.intrinsics.wildcard;
        if object == wildcard || index == wildcard {
            return Some(wildcard);
        }
        let object = self.get_reduced_type(object);
        if self.is_string_index_signature_only_type(object)
            && self.flags(index) & tf::NULLABLE == 0
            && self.is_type_assignable_to_kind(index, tf::STRING | tf::NUMBER)
        {
            index = self.intrinsics.string;
        }
        if self.program.options.no_unchecked_indexed_access && flags & access::EXPRESSION_POSITION != 0 {
            flags |= access::INCLUDE_UNDEFINED;
        }
        let deferred = if self.is_generic_index_type(index) {
            true
        } else if node.is_some() && self.kind(node) != k::INDEXED_ACCESS_TYPE {
            self.is_generic_tuple_type(object) && !{
                let target = self.object(object).target;
                let fixed = self.total_fixed_element_count(target);
                self.index_type_less_than(index, fixed)
            }
        } else {
            self.is_generic_object_type(object)
                && !(self.is_tuple_type(object) && {
                    let target = self.object(object).target;
                    let fixed = self.total_fixed_element_count(target);
                    self.index_type_less_than(index, fixed)
                })
                || self.is_generic_reducible_type(object)
        };
        if deferred {
            if self.flags(object) & tf::ANY_OR_UNKNOWN != 0 {
                return Some(object);
            }
            let persistent = flags & access::INCLUDE_UNDEFINED;
            let key = format!("{object},{index},{persistent}{}", Self::alias_id(alias_symbol, alias_type_arguments.as_deref()));
            if let Some(&existing) = self.indexed_access_types.get(&key) {
                return Some(existing);
            }
            let result = self.create_type(tf::INDEXED_ACCESS);
            self.ty_mut(result).data = TypeData::IndexedAccess {
                object_type: object,
                index_type: index,
                access_flags: persistent,
                constraint: 0,
                simplified_read: 0,
                simplified_write: 0,
            };
            if alias_symbol != 0 {
                let alias = Alias { symbol: alias_symbol, type_arguments: alias_type_arguments };
                self.ty_mut(result).alias = Some(std::rc::Rc::new(alias));
            }
            self.indexed_access_types.insert(key, result);
            return Some(result);
        }
        let apparent = self.get_reduced_apparent_type(object);
        if self.flags(index) & tf::UNION != 0 && self.flags(index) & tf::BOOLEAN == 0 {
            let mut types = Vec::new();
            let mut missing = false;
            for part in self.types_of(index) {
                let extra = if missing { access::SUPPRESS_NO_IMPLICIT_ANY } else { 0 };
                match self.get_property_type_for_index_type(object, apparent, part, index, node, flags | extra) {
                    Some(t) => types.push(t),
                    None if node.is_none() => return None,
                    None => missing = true,
                }
            }
            if missing {
                return None;
            }
            return Some(if flags & access::WRITING != 0 {
                let result = self.get_intersection_type(&types);
                if alias_symbol != 0 {
                    self.unported("aliased intersections of indexed accesses");
                }
                result
            } else {
                self.get_union_type_ex(&types, union_reduction::LITERAL, alias_symbol, alias_type_arguments, 0)
            });
        }
        self.get_property_type_for_index_type(object, apparent, index, index, node, flags | access::CACHE_SYMBOL | access::REPORT_DEPRECATED)
    }

    fn is_string_index_signature_only_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            !self.is_generic_mapped_type(t)
                && self.get_properties_of_type(t).is_empty()
                && self.index_infos_of_structured_type(t).len() == 1
                && {
                    let string = self.intrinsics.string;
                    self.get_index_info_of_type(t, string).is_some()
                }
        } else if flags & tf::UNION_OR_INTERSECTION != 0 {
            for part in self.types_of(t) {
                if !self.is_string_index_signature_only_type(part) {
                    return false;
                }
            }
            true
        } else {
            false
        }
    }

    fn index_type_less_than(&mut self, index: TypeId, limit: usize) -> bool {
        self.every_type(index, |c, t| {
            c.flags(t) & tf::STRING_OR_NUMBER_LITERAL != 0 && {
                let name = c.get_property_name_from_type(t);
                let text = c.atoms.get(name).to_vec();
                is_numeric_literal_name(&text) && {
                    let value = rustaco_ts_syntax::scanner::string_to_number(&text);
                    value >= 0.0 && value < limit as f64
                }
            }
        })
    }

    /// `getTotalFixedElementCount` of a tuple type's target.
    fn total_fixed_element_count(&mut self, target: TypeId) -> usize {
        let fixed = self.object(target).fixed_length as usize;
        fixed + self.get_end_element_count(target, 3)
    }

    fn get_property_type_for_index_type(
        &mut self,
        original: TypeId,
        object: TypeId,
        index: TypeId,
        full_index: TypeId,
        node: Node,
        flags: u32,
    ) -> Option<TypeId> {
        let expression = if node.is_some() && self.kind(node) == k::ELEMENT_ACCESS_EXPRESSION { node } else { Node::NONE };
        let name = if node.is_some() && self.kind(node) == k::PRIVATE_IDENTIFIER {
            None
        } else if let Some(name) = self.get_property_name_from_index(index) {
            Some(name)
        } else if node.is_some() && self.is_property_name_node(node) {
            self.get_property_name_for_property_name_node(node)
        } else {
            None
        };
        if let Some(name) = name {
            if flags & access::CONTEXTUAL != 0 {
                return Some(self.get_type_of_property_of_contextual_type(object, name, None).unwrap_or(self.intrinsics.any));
            }
            let property = self.get_property_of_type(object, name);
            if property != 0 {
                if flags & access::REPORT_DEPRECATED != 0
                    && node.is_some()
                    && !self.symbol(property).declarations.is_empty()
                    && self.is_deprecated_symbol(property)
                    && self.is_uncalled_function_reference(node, property)
                {
                    let at = if expression.is_some() {
                        self.child(expression, F::ArgumentExpression)
                    } else if self.kind(node) == k::INDEXED_ACCESS_TYPE {
                        self.child(node, F::IndexType)
                    } else {
                        node
                    };
                    let declarations = self.symbol(property).declarations.clone();
                    let text = self.atoms.get(name).to_vec();
                    self.add_deprecated_suggestion(at, &declarations, &text);
                }
                if expression.is_some() {
                    let left = self.expression(expression);
                    let object_symbol = self.ty(object).symbol;
                    self.mark_property_as_referenced(property, expression, left, Some(object_symbol));
                    let assignment = self.assignment_target_kind(expression);
                    if self.is_assignment_to_readonly_entity(expression, property, assignment) {
                        let argument = self.child(expression, F::ArgumentExpression);
                        let text = self.symbol_to_string(property);
                        self.error(argument, d::Cannot_assign_to_0_because_it_is_a_read_only_property, &[&text]);
                        return None;
                    }
                    if flags & access::CACHE_SYMBOL != 0 {
                        self.node_links(node).resolved_symbol = Some(property);
                    }
                    if self.is_this_property_access_in_constructor(expression, property) {
                        return Some(self.intrinsics.auto);
                    }
                }
                let property_type =
                    if flags & access::WRITING != 0 { self.get_write_type_of_symbol(property) } else { self.get_type_of_symbol(property) };
                return Some(if expression.is_some() && self.assignment_target_kind(expression) != 1 {
                    self.get_flow_type_of_reference(expression, property_type, property_type, Node::NONE)
                } else if node.is_some() && self.kind(node) == k::INDEXED_ACCESS_TYPE && self.contains_missing_type(property_type) {
                    let undefined = self.intrinsics.undefined;
                    self.get_union_type(&[property_type, undefined])
                } else {
                    property_type
                });
            }
            let text = self.atoms.get(name).to_vec();
            if self.every_type(object, |c, t| c.is_tuple_type(t)) && is_numeric_literal_name(&text) {
                let number = rustaco_ts_syntax::scanner::string_to_number(&text);
                let all_fixed = node.is_some()
                    && self.every_type(object, |c, t| {
                        let target = c.object(t).target;
                        c.tuple_combined_flags(target) & 12 == 0
                    });
                if all_fixed && flags & access::ALLOW_MISSING == 0 {
                    let index_node = self.index_node_for_access(node);
                    if self.is_tuple_type(object) {
                        if number < 0.0 {
                            self.error(index_node, d::A_tuple_type_cannot_be_indexed_with_a_negative_value, &[]);
                            return Some(self.intrinsics.undefined);
                        }
                        let arity = utf16(&self.get_type_reference_arity(object).to_string());
                        let type_text = self.type_to_string(object);
                        self.error(index_node, d::Tuple_type_0_of_length_1_has_no_element_at_index_2, &[&type_text, &arity, &text]);
                    } else {
                        let type_text = self.type_to_string(object);
                        self.error(index_node, d::Property_0_does_not_exist_on_type_1, &[&text, &type_text]);
                    }
                }
                if number >= 0.0 {
                    let number_type = self.intrinsics.number;
                    let info = self.get_index_info_of_type(object, number_type);
                    self.error_if_writing_to_readonly_index(info, expression, object);
                    let missing = (flags & access::INCLUDE_UNDEFINED != 0).then_some(self.intrinsics.missing);
                    return Some(self.get_tuple_element_type_out_of_start_count(object, number as usize, missing));
                }
            }
        }
        if self.flags(index) & tf::NULLABLE == 0 && self.is_type_assignable_to_kind(index, tf::STRING_LIKE | tf::NUMBER_LIKE | tf::ES_SYMBOL_LIKE) {
            if self.flags(object) & (tf::ANY | tf::NEVER) != 0 {
                return Some(object);
            }
            let string = self.intrinsics.string;
            let info = self.get_applicable_index_info(object, index).or_else(|| self.get_index_info_of_type(object, string));
            if let Some(info) = info {
                let IndexInfo { key_type, type_, .. } = self.index_infos[info as usize];
                if flags & access::NO_INDEX_SIGNATURES != 0 && key_type != self.intrinsics.number {
                    if expression.is_some() {
                        let original_text = self.type_to_string(original);
                        if flags & access::WRITING != 0 {
                            self.error(expression, d::Type_0_is_generic_and_can_only_be_indexed_for_reading, &[&original_text]);
                        } else {
                            let index_text = self.type_to_string(index);
                            self.error(expression, d::Type_0_cannot_be_used_to_index_type_1, &[&index_text, &original_text]);
                        }
                    }
                    return None;
                }
                let missing = self.intrinsics.missing;
                if node.is_some() && key_type == string && !self.is_type_assignable_to_kind(index, tf::STRING | tf::NUMBER) {
                    let index_node = self.index_node_for_access(node);
                    let index_text = self.type_to_string(index);
                    self.error(index_node, d::Type_0_cannot_be_used_as_an_index_type, &[&index_text]);
                    return Some(if flags & access::INCLUDE_UNDEFINED != 0 { self.get_union_type(&[type_, missing]) } else { type_ });
                }
                self.error_if_writing_to_readonly_index(Some(info), expression, object);
                let symbol = self.ty(object).symbol;
                let index_symbol = self.ty(index).symbol;
                let own_enum_member = symbol != 0
                    && self.symbol(symbol).flags & (sf::REGULAR_ENUM | sf::CONST_ENUM) != 0
                    && index_symbol != 0
                    && self.flags(index) & tf::ENUM_LITERAL != 0
                    && self.get_parent_of_symbol(index_symbol) == symbol;
                return Some(if flags & access::INCLUDE_UNDEFINED != 0 && !own_enum_member {
                    self.get_union_type(&[type_, missing])
                } else {
                    type_
                });
            }
            if self.flags(index) & tf::NEVER != 0 {
                return Some(self.intrinsics.never);
            }
            if self.is_js_literal_type(object) {
                return Some(self.intrinsics.any);
            }
            if expression.is_some() && !self.is_const_enum_object_type(object) {
                return self.report_missing_element(object, index, full_index, expression, name, flags);
            }
        }
        if flags & access::ALLOW_MISSING != 0 && self.is_object_literal_type(object) {
            return Some(self.intrinsics.undefined);
        }
        if self.is_js_literal_type(object) {
            return Some(self.intrinsics.any);
        }
        if node.is_some() {
            let index_node = self.index_node_for_access(node);
            if self.kind(index_node) != k::BIG_INT_LITERAL && self.flags(index) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                let value = self.literal_value_text(index);
                let type_text = self.type_to_string(object);
                self.error(index_node, d::Property_0_does_not_exist_on_type_1, &[&value, &type_text]);
            } else if self.flags(index) & (tf::STRING | tf::NUMBER) != 0 {
                let type_text = self.type_to_string(object);
                let index_text = self.type_to_string(index);
                self.error(index_node, d::Type_0_has_no_matching_index_signature_for_type_1, &[&type_text, &index_text]);
            } else {
                let index_text = if self.kind(index_node) == k::BIG_INT_LITERAL { utf16("bigint") } else { self.type_to_string(index) };
                self.error(index_node, d::Type_0_cannot_be_used_as_an_index_type, &[&index_text]);
            }
        }
        (self.flags(index) & tf::ANY != 0).then_some(index)
    }

    fn report_missing_element(
        &mut self,
        object: TypeId,
        index: TypeId,
        full_index: TypeId,
        expression: Node,
        name: Option<rustaco_ts_syntax::ast::Atom>,
        flags: u32,
    ) -> Option<TypeId> {
        let no_implicit_any = self.program.options.no_implicit_any();
        if self.is_object_literal_type(object) {
            if no_implicit_any && self.flags(index) & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                let value = self.literal_value_text(index);
                let type_text = self.type_to_string(object);
                self.error(expression, d::Property_0_does_not_exist_on_type_1, &[&value, &type_text]);
                return Some(self.intrinsics.undefined);
            } else if self.flags(index) & (tf::NUMBER | tf::STRING) != 0 {
                let mut types = Vec::new();
                for &property in self.get_properties_of_object_type(object).iter() {
                    types.push(self.get_type_of_symbol(property));
                }
                types.push(self.intrinsics.undefined);
                return Some(self.get_union_type(&types));
            }
        }
        let global_this = self.global_this_symbol;
        let global_property = name.and_then(|name| {
            if self.ty(object).symbol != global_this {
                return None;
            }
            let exports = self.symbol(global_this).exports;
            let found = self.table_get(exports, name);
            (found != 0 && self.symbol(found).flags & sf::BLOCK_SCOPED != 0).then_some(name)
        });
        if let Some(name) = global_property {
            let text = self.atoms.get(name).to_vec();
            let type_text = self.type_to_string(object);
            self.error(expression, d::Property_0_does_not_exist_on_type_1, &[&text, &type_text]);
        } else if no_implicit_any && flags & access::SUPPRESS_NO_IMPLICIT_ANY == 0 {
            let argument = self.child(expression, F::ArgumentExpression);
            let number = self.intrinsics.number;
            let text = name.map(|n| self.atoms.get(n).to_vec());
            if name.is_some_and(|n| self.type_has_static_property(n, object)) {
                let text = text.clone().unwrap_or_default();
                let type_name = self.type_to_string(object);
                let mut access_text = type_name.clone();
                access_text.push(u16::from(b'['));
                access_text.extend(self.text_of_node(argument));
                access_text.push(u16::from(b']'));
                self.error(expression, d::Property_0_does_not_exist_on_type_1_Did_you_mean_to_access_the_static_member_2_instead, &[&text, &type_name, &access_text]);
            } else if self.get_index_type_of_type(object, number).is_some() {
                self.error(argument, d::Element_implicitly_has_an_any_type_because_index_expression_is_not_of_type_number, &[]);
            } else {
                let suggestion = text.as_ref().map_or(0, |text| {
                    let candidates = self.get_properties_of_type(object).to_vec();
                    self.get_spelling_suggestion_for_name(text, &candidates, sf::VALUE)
                });
                if suggestion != 0 {
                    let text = text.unwrap_or_default();
                    let type_text = self.type_to_string(object);
                    let suggested = self.symbol_name(suggestion);
                    self.error(argument, d::Property_0_does_not_exist_on_type_1_Did_you_mean_2, &[&text, &type_text, &suggested]);
                } else if let Some(method) = self.suggestion_for_nonexistent_index_signature(object, expression, index) {
                    let type_text = self.type_to_string(object);
                    self.error(expression, d::Element_implicitly_has_an_any_type_because_type_0_has_no_index_signature_Did_you_mean_to_call_1, &[&type_text, &method]);
                } else {
                    let index_flags = self.flags(index);
                    let type_text = self.type_to_string(object);
                    let detail = if index_flags & tf::ENUM_LITERAL != 0 {
                        let mut bracketed = vec![u16::from(b'[')];
                        bracketed.extend(self.type_to_string(index));
                        bracketed.push(u16::from(b']'));
                        Some(MessageChain::new(d::Property_0_does_not_exist_on_type_1, &[&bracketed, &type_text]))
                    } else if index_flags & tf::UNIQUE_ES_SYMBOL != 0 {
                        let symbol = self.ty(index).symbol;
                        let mut bracketed = vec![u16::from(b'[')];
                        bracketed.extend(self.get_fully_qualified_name(symbol));
                        bracketed.push(u16::from(b']'));
                        Some(MessageChain::new(d::Property_0_does_not_exist_on_type_1, &[&bracketed, &type_text]))
                    } else if index_flags & (tf::STRING_LITERAL | tf::NUMBER_LITERAL) != 0 {
                        let value = self.literal_value_text(index);
                        Some(MessageChain::new(d::Property_0_does_not_exist_on_type_1, &[&value, &type_text]))
                    } else if index_flags & (tf::NUMBER | tf::STRING) != 0 {
                        let index_text = self.type_to_string(index);
                        Some(MessageChain::new(d::No_index_signature_with_a_parameter_of_type_0_was_found_on_type_1, &[&index_text, &type_text]))
                    } else {
                        None
                    };
                    let full_text = self.type_to_string(full_index);
                    let mut chain = MessageChain::new(
                        d::Element_implicitly_has_an_any_type_because_expression_of_type_0_can_t_be_used_to_index_type_1,
                        &[&full_text, &type_text],
                    );
                    chain.next = detail.into_iter().collect();
                    let diagnostic = self.diagnostic_for_node_from_chain(expression, chain);
                    self.diagnostics.push(diagnostic);
                }
            }
        }
        None
    }

    fn type_has_static_property(&mut self, name: rustaco_ts_syntax::ast::Atom, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return false;
        }
        let static_type = self.get_type_of_symbol(symbol);
        let property = self.get_property_of_type(static_type, name);
        property != 0 && {
            let declaration = self.symbol(property).value_declaration;
            declaration.is_some() && self.has_modifier(declaration, crate::generated::flags::modifier_flags::STATIC)
        }
    }

    fn suggestion_for_nonexistent_index_signature(&mut self, object: TypeId, expression: Node, keyed: TypeId) -> Option<Vec<u16>> {
        let method = if self.assignment_target(expression).is_some() { "set" } else { "get" };
        let atom = self.atom(method);
        let property = self.get_property_of_object_type(object, atom);
        if property == 0 {
            return None;
        }
        let property_type = self.get_type_of_symbol(property);
        let signature = self.get_single_signature(property_type, false, false)?;
        if self.get_min_argument_count(signature, 0) < 1 {
            return None;
        }
        let first = self.get_type_at_position(signature, 0);
        if !self.is_type_assignable_to(keyed, first) {
            return None;
        }
        let left = self.expression(expression);
        let mut text = if rustaco_ts_syntax::utilities::is_entity_name_expression(self.tree(left), left.id) {
            let mut text = self.text_of_node(left);
            text.push(u16::from(b'.'));
            text
        } else {
            Vec::new()
        };
        text.extend(utf16(method));
        Some(text)
    }

    /// `getTupleElementType`.
    pub(crate) fn get_tuple_element_type(&mut self, t: TypeId, index: usize) -> Option<TypeId> {
        let name = self.atom(&index.to_string());
        if let Some(element) = self.get_type_of_property_of_type(t, name) {
            return Some(element);
        }
        if !self.every_type(t, |c, t| c.is_tuple_type(t)) {
            return None;
        }
        let missing = self.program.options.no_unchecked_indexed_access.then_some(self.intrinsics.undefined);
        Some(self.get_tuple_element_type_out_of_start_count(t, index, missing))
    }

    fn get_tuple_element_type_out_of_start_count(&mut self, t: TypeId, index: usize, missing: Option<TypeId>) -> TypeId {
        self.map_type(t, |c, t| {
            let Some(rest) = c.get_rest_type_of_tuple_type(t) else {
                return c.intrinsics.undefined;
            };
            if let Some(missing) = missing {
                let target = c.object(t).target;
                if index >= c.total_fixed_element_count(target) {
                    return c.get_union_type(&[rest, missing]);
                }
            }
            rest
        })
    }

    fn literal_value_text(&mut self, t: TypeId) -> Vec<u16> {
        let name = self.get_property_name_from_type(t);
        self.atoms.get(name).to_vec()
    }

    fn index_node_for_access(&self, node: Node) -> Node {
        match self.kind(node) {
            k::ELEMENT_ACCESS_EXPRESSION => self.child(node, F::ArgumentExpression),
            k::INDEXED_ACCESS_TYPE => self.child(node, F::IndexType),
            k::COMPUTED_PROPERTY_NAME => self.expression(node),
            _ => node,
        }
    }

    fn is_property_name_node(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::COMPUTED_PROPERTY_NAME | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::BIG_INT_LITERAL
        )
    }

    fn error_if_writing_to_readonly_index(&mut self, info: Option<IndexInfoId>, expression: Node, object: TypeId) {
        let Some(info) = info else {
            return;
        };
        if self.index_infos[info as usize].is_readonly && expression.is_some() && (self.assignment_target(expression).is_some() || self.is_delete_target(expression))
        {
            let text = self.type_to_string(object);
            self.error(expression, d::Index_signature_in_type_0_only_permits_reading, &[&text]);
        }
    }

    pub(crate) fn get_type_from_indexed_access_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let object_node = self.child(node, F::ObjectType);
        let index_node = self.child(node, F::IndexType);
        let object = self.get_type_from_type_node(object_node);
        let index = self.get_type_from_type_node(index_node);
        let alias = self.get_alias_symbol_for_type_node(node);
        let arguments = self.get_type_arguments_for_alias_symbol(alias);
        let result = self.get_indexed_access_type_ex(object, index, 0, node, alias, arguments);
        self.node_links(node).resolved_type = Some(result);
        result
    }

    pub(crate) fn get_symbol_of_expando(&mut self, node: Node) -> SymbolId {
        let parent = self.parent(node);
        if parent.is_none() {
            return 0;
        }
        if self.is_in_js_file(node) {
            self.unported("expando symbols in JavaScript");
        }
        if self.kind(parent) == k::VARIABLE_DECLARATION && self.initializer(parent) == node {
            let block_scope = self.combined_node_flags(parent) & 7;
            let constant = matches!(block_scope, 2 | 4 | 6);
            if constant && matches!(self.kind(node), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION) {
                return self.node_symbol(parent);
            }
        }
        0
    }

    pub(crate) fn mark_property_as_referenced(&mut self, property: SymbolId, node: Node, left: Node, containing: Option<SymbolId>) {
        if property == 0 || self.symbol(property).flags & sf::CLASS_MEMBER == 0 {
            return;
        }
        let declaration = self.symbol(property).value_declaration;
        if declaration.is_none() {
            return;
        }
        let private_modifier = self.has_modifier(declaration, crate::generated::flags::modifier_flags::PRIVATE);
        let name = self.name_of_declaration(declaration);
        let private_identifier = name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER;
        if !private_modifier && !private_identifier {
            return;
        }
        if node.is_some() && self.is_write_only_access(node) && self.symbol(property).flags & sf::SET_ACCESSOR == 0 {
            return;
        }
        // `isSelfTypeAccess`: `this.x`, or `C.x` inside `C`.
        let self_access = self.kind(left) == k::THIS_KEYWORD
            || containing.is_some_and(|parent| {
                parent != 0
                    && rustaco_ts_syntax::utilities::is_entity_name_expression(self.tree(left), left.id)
                    && {
                        let first = self.get_first_identifier(left);
                        parent == self.get_resolved_symbol(first)
                    }
            });
        if self_access {
            let method = self.find_ancestor(node, |c, n| {
                matches!(
                    c.kind(n),
                    k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION
                )
            });
            if method.is_some() && self.node_symbol(method) == property {
                return;
            }
        }
        let target = if self.get_check_flags(property) & crate::generated::flags::check_flags::INSTANTIATED != 0 {
            self.links(property).target
        } else {
            property
        };
        self.links_mut(target).is_referenced = true;
    }
}
