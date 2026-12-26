//! Properties and index signatures of types: the properties of unions and intersections, the
//! reduction of impossible intersections, discriminants and missing properties.

use std::collections::HashMap;

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::features::SCRIPT_TARGET_FEATURES;
use crate::diagnostics::MessageChain;
use crate::generated::flags::{
    check_flags as cf, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf,
    type_format_flags,
};

impl<'p> Checker<'p> {
    pub(crate) fn get_reduced_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::UNION != 0 && self.ty(t).object_flags & of::CONTAINS_INTERSECTIONS != 0 {
            let cached = self.union(t).resolved_reduced_type;
            if cached != 0 {
                return cached;
            }
            let reduced = self.get_reduced_union_type(t);
            self.union_mut(t).resolved_reduced_type = reduced;
            return reduced;
        }
        if flags & tf::INTERSECTION != 0 {
            if self.ty(t).object_flags & of::IS_NEVER_INTERSECTION_COMPUTED == 0 {
                let properties = self.get_properties_of_union_or_intersection_type(t);
                let never = properties.iter().any(|&p| self.is_never_reduced_property(p));
                self.ty_mut(t).object_flags |=
                    of::IS_NEVER_INTERSECTION_COMPUTED | if never { of::IS_NEVER_INTERSECTION } else { 0 };
            }
            return if self.ty(t).object_flags & of::IS_NEVER_INTERSECTION != 0 { self.intrinsics.never } else { t };
        }
        t
    }

    fn get_reduced_union_type(&mut self, t: TypeId) -> TypeId {
        let types = self.types_of(t);
        let reduced: Vec<TypeId> = types.iter().map(|&c| self.get_reduced_type(c)).collect();
        if reduced == types {
            return t;
        }
        let result = self.get_union_type(&reduced);
        if self.flags(result) & tf::UNION != 0 {
            self.union_mut(result).resolved_reduced_type = result;
        }
        result
    }

    fn is_never_reduced_property(&mut self, property: SymbolId) -> bool {
        self.is_discriminant_with_never_type(property) || self.is_conflicting_private_property(property)
    }

    fn is_discriminant_with_never_type(&mut self, property: SymbolId) -> bool {
        self.symbol(property).flags & sf::OPTIONAL == 0
            && self.get_check_flags(property) & (cf::DISCRIMINANT | cf::HAS_NEVER_TYPE) == cf::DISCRIMINANT
            && {
                let t = self.get_type_of_symbol(property);
                self.flags(t) & tf::NEVER != 0
            }
    }

    fn is_conflicting_private_property(&mut self, property: SymbolId) -> bool {
        self.symbol(property).value_declaration.is_none() && self.get_check_flags(property) & cf::CONTAINS_PRIVATE != 0
    }

    pub(crate) fn report_nonexistent_property(&mut self, node: Node, containing: TypeId) {
        if !self.reported_properties.insert((node, containing)) {
            return;
        }
        use rustaco_ts_syntax::diagnostics as d;
        let name_node_kind = self.kind(node);
        let name = self.text(node);
        let mut info: Option<MessageChain> = None;
        let mut related: Option<Node> = None;
        let mut related_message = None;
        let mut related_name = Vec::new();
        let written = self.declaration_name_to_string(node);
        if name_node_kind != rustaco_ts_syntax::kind::PRIVATE_IDENTIFIER
            && self.flags(containing) & tf::UNION != 0
            && self.flags(containing) & tf::PRIMITIVE == 0
        {
            for part in self.types_of(containing) {
                if self.get_property_of_type(part, name) == 0
                    && self.get_applicable_index_info_for_name(part, name).is_none()
                {
                    let text = self.type_to_string(part);
                    info = Some(MessageChain::chain(info, d::Property_0_does_not_exist_on_type_1, &[&written, &text]));
                    break;
                }
            }
        }
        let symbol = self.ty(containing).symbol;
        let static_member = symbol != 0 && {
            let t = self.get_type_of_symbol(symbol);
            let property = self.get_property_of_type(t, name);
            property != 0 && {
                let value = self.symbol(property).value_declaration;
                value.is_some() && rustaco_ts_syntax::utilities::is_static(self.tree(value), value.id)
            }
        };
        if static_member {
            let type_name = self.type_to_string(containing);
            let mut full = type_name.clone();
            full.push(u16::from(b'.'));
            full.extend_from_slice(&written);
            info = Some(MessageChain::chain(
                info,
                d::Property_0_does_not_exist_on_type_1_Did_you_mean_to_access_the_static_member_2_instead,
                &[&written, &type_name, &full],
            ));
        } else {
            let promised = self.get_promised_type_of_promise(containing, Node::NONE);
            if promised.is_some_and(|p| self.get_property_of_type(p, name) != 0) {
                let text = self.type_to_string(containing);
                info = Some(MessageChain::chain(info, d::Property_0_does_not_exist_on_type_1, &[&written, &text]));
                related = Some(node);
                related_message = Some(d::Did_you_forget_to_use_await);
            } else {
                let container = self.type_to_string(containing);
                if let Some(lib) = self.suggested_lib_for_property(&written, containing) {
                    info = Some(MessageChain::chain(
                        info,
                        d::Property_0_does_not_exist_on_type_1_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_2_or_later,
                        &[&written, &container, &lib.encode_utf16().collect::<Vec<u16>>()],
                    ));
                } else {
                    let suggestion = self.suggested_property(node, containing);
                    if suggestion != 0 {
                        let suggested = self.atoms.get(self.symbol(suggestion).name).to_vec();
                        info = Some(MessageChain::chain(
                            info,
                            d::Property_0_does_not_exist_on_type_1_Did_you_mean_2,
                            &[&written, &container, &suggested],
                        ));
                        let value = self.symbol(suggestion).value_declaration;
                        if value.is_some() {
                            related = Some(value);
                            related_message = Some(d::_0_is_declared_here);
                            related_name = suggested;
                        }
                    } else {
                        let message = if self.seems_to_be_empty_dom_element(containing) {
                            d::Property_0_does_not_exist_on_type_1_Try_changing_the_lib_compiler_option_to_include_dom
                        } else {
                            d::Property_0_does_not_exist_on_type_1
                        };
                        let elaborated = self.elaborate_never_intersection(info, containing);
                        info = Some(MessageChain::chain(elaborated, message, &[&written, &container]));
                    }
                }
            }
        }
        let chain = info.expect("a message");
        let mut diagnostic = self.diagnostic_for_node_from_chain(node, chain);
        if let (Some(at), Some(message)) = (related, related_message) {
            let args: Vec<&[u16]> = if related_name.is_empty() { Vec::new() } else { vec![&related_name] };
            let related = self.diagnostic_for_node(at, message, &args);
            diagnostic.related.push(related);
        }
        self.add_diagnostic(diagnostic);
    }

    fn suggested_lib_for_property(&mut self, property: &[u16], containing: TypeId) -> Option<&'static str> {
        let apparent = self.get_apparent_type(containing);
        let container = self.ty(apparent).symbol;
        if container == 0 {
            return None;
        }
        let name = String::from_utf16_lossy(self.atoms.get(self.symbol(container).name));
        let property = String::from_utf16_lossy(property);
        let (_, libs) = SCRIPT_TARGET_FEATURES.iter().find(|(n, _)| *n == name)?;
        libs.iter().find(|(_, features)| features.contains(&property.as_str())).map(|&(lib, _)| lib)
    }

    fn suggested_property(&mut self, node: Node, containing: TypeId) -> SymbolId {
        let mut properties = self.get_properties_of_type(containing).to_vec();
        let parent = self.parent(node);
        if self.kind(parent) == rustaco_ts_syntax::kind::PROPERTY_ACCESS_EXPRESSION {
            let expression = self.expression(parent);
            let is_super = self.kind(expression) == rustaco_ts_syntax::kind::SUPER_KEYWORD;
            let any = self.flags(containing) & tf::ANY != 0;
            properties.retain(|&property| {
                if any {
                    return true;
                }
                let value = self.symbol(property).value_declaration;
                if value.is_some() && self.is_private_identifier_class_element_declaration(value) {
                    let class = rustaco_ts_syntax::utilities::containing_class(self.tree(value), value.id);
                    let class = self.at(value, class);
                    return self.is_node_within_class(parent, class);
                }
                self.check_property_accessibility_at_location(parent, is_super, false, containing, property, Node::NONE)
            });
        }
        let name = self.text(node);
        let text = self.atoms.get(name).to_vec();
        self.get_spelling_suggestion_for_name(&text, &properties, sf::VALUE)
    }

    fn seems_to_be_empty_dom_element(&mut self, containing: TypeId) -> bool {
        let without_dom = self
            .program
            .options
            .lib
            .as_ref()
            .is_some_and(|lib| !lib.iter().any(|l| l == "lib.dom.d.ts"));
        if !without_dom {
            return false;
        }
        let parts = if self.flags(containing) & tf::UNION != 0 { self.types_of(containing) } else { vec![containing] };
        parts.into_iter().all(|t| {
            let symbol = self.ty(t).symbol;
            symbol != 0 && {
                let name = String::from_utf16_lossy(self.atoms.get(self.symbol(symbol).name));
                name == "EventTarget"
                    || name == "Node"
                    || name.ends_with("Element")
                        && (name == "Element"
                            || name.strip_prefix("HTML").is_some_and(|rest| {
                                rest.strip_suffix("Element").is_some_and(|m| m.chars().all(|c| c.is_ascii_alphabetic()))
                            }))
            }
        }) && self.is_empty_object_type(containing)
    }

    pub(crate) fn elaborate_never_intersection(&mut self, info: Option<MessageChain>, t: TypeId) -> Option<MessageChain> {
        if self.flags(t) & tf::INTERSECTION != 0 && self.object_flags(t) & of::IS_NEVER_INTERSECTION != 0 {
            let properties = self.get_properties_of_union_or_intersection_type(t);
            let never = properties.iter().copied().find(|&p| self.is_discriminant_with_never_type(p));
            let (property, message) = match never {
                Some(p) => (
                    Some(p),
                    d::The_intersection_0_was_reduced_to_never_because_property_1_has_conflicting_types_in_some_constituents,
                ),
                None => (
                    properties.iter().copied().find(|&p| self.is_conflicting_private_property(p)),
                    d::The_intersection_0_was_reduced_to_never_because_property_1_exists_in_multiple_constituents_and_is_private_in_some,
                ),
            };
            if let Some(property) = property {
                let a = self.type_to_string_ex(t, Node::NONE, type_format_flags::NO_TYPE_REDUCTION);
                let b = self.symbol_to_string(property);
                return Some(MessageChain::chain(info, message, &[&a, &b]));
            }
        }
        info
    }

    // Union and intersection properties.

    pub(crate) fn get_property_of_union_or_intersection_type(&mut self, t: TypeId, name: Atom, skip_augment: bool) -> SymbolId {
        let property = self.get_union_or_intersection_property(t, name, skip_augment);
        if property != 0 && self.get_check_flags(property) & cf::READ_PARTIAL != 0 {
            0
        } else {
            property
        }
    }

    fn property_cache(&self, t: TypeId, skip_augment: bool) -> TableId {
        match &self.ty(t).data {
            TypeData::Union(u) if skip_augment => u.property_cache_without_object_function_property_augment,
            TypeData::Union(u) => u.property_cache,
            TypeData::Intersection(i) if skip_augment => i.property_cache_without_object_function_property_augment,
            TypeData::Intersection(i) => i.property_cache,
            _ => 0,
        }
    }

    fn ensure_property_cache(&mut self, t: TypeId, skip_augment: bool) -> TableId {
        let existing = self.property_cache(t, skip_augment);
        if existing != 0 {
            return existing;
        }
        let table = self.create_symbol_table();
        match &mut self.ty_mut(t).data {
            TypeData::Union(u) if skip_augment => u.property_cache_without_object_function_property_augment = table,
            TypeData::Union(u) => u.property_cache = table,
            TypeData::Intersection(i) if skip_augment => i.property_cache_without_object_function_property_augment = table,
            TypeData::Intersection(i) => i.property_cache = table,
            _ => unreachable!("not a union or intersection"),
        }
        table
    }

    pub(crate) fn get_union_or_intersection_property(&mut self, t: TypeId, name: Atom, skip_augment: bool) -> SymbolId {
        let cache = self.property_cache(t, skip_augment);
        if cache != 0 {
            let cached = self.table_get(cache, name);
            if cached != 0 {
                return cached;
            }
        }
        let property = self.create_union_or_intersection_property(t, name, skip_augment);
        if property != 0 {
            let cache = self.ensure_property_cache(t, skip_augment);
            self.table_set(cache, name, property);
            if skip_augment && self.get_check_flags(property) & cf::PARTIAL == 0 {
                let other = self.property_cache(t, false);
                if other == 0 || self.table_get(other, name) == 0 {
                    let other = self.ensure_property_cache(t, false);
                    self.table_set(other, name, property);
                }
            }
        }
        property
    }

    fn create_union_or_intersection_property(&mut self, containing: TypeId, name: Atom, skip_augment: bool) -> SymbolId {
        let mut property_flags = 0;
        let mut single = 0;
        let mut set: Vec<SymbolId> = Vec::new();
        let mut index_types = Vec::new();
        let is_union = self.flags(containing) & tf::UNION != 0;
        let mut optional_flag: Option<u32> = None;
        let mut synthetic_flag = cf::SYNTHETIC_METHOD;
        let mut check_flags = if is_union { 0 } else { cf::READONLY };
        let mut merged_instantiations = false;
        for current in self.types_of(containing) {
            let t = self.get_apparent_type(current);
            if self.is_error_type(t) || self.flags(t) & tf::NEVER != 0 {
                continue;
            }
            let property = self.get_property_of_type_ex(t, name, skip_augment, false);
            if property != 0 {
                let modifiers = self.get_declaration_modifier_flags_from_symbol(property, false);
                let flags = self.symbol(property).flags;
                if flags & sf::CLASS_MEMBER != 0 {
                    let optional = optional_flag.get_or_insert(if is_union { 0 } else { sf::OPTIONAL });
                    if is_union {
                        *optional |= flags & sf::OPTIONAL;
                    } else {
                        *optional &= flags;
                    }
                }
                if single == 0 {
                    single = property;
                    property_flags = flags & sf::ACCESSOR;
                    if property_flags == 0 {
                        property_flags = sf::PROPERTY;
                    }
                } else if property != single {
                    let is_instantiation = self.target_or_self(property) == self.target_or_self(single);
                    if is_instantiation && self.compare_properties_shape_identical(single, property) {
                        let parent = self.symbol(single).parent;
                        merged_instantiations = parent != 0
                            && self
                                .get_local_type_parameters_of_class_or_interface_or_type_alias(parent)
                                .is_some_and(|p| !p.is_empty());
                    } else {
                        if set.is_empty() {
                            set.push(single);
                        }
                        if !set.contains(&property) {
                            set.push(property);
                        }
                    }
                    if property_flags & sf::ACCESSOR != 0 && flags & sf::ACCESSOR != property_flags & sf::ACCESSOR {
                        property_flags = property_flags & !sf::ACCESSOR | sf::PROPERTY;
                    }
                }
                if is_union && self.is_readonly_symbol(property) {
                    check_flags |= cf::READONLY;
                } else if !is_union && !self.is_readonly_symbol(property) {
                    check_flags &= !cf::READONLY;
                }
                check_flags |= if modifiers & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER == 0 { cf::CONTAINS_PUBLIC } else { 0 }
                    | if modifiers & mf::PROTECTED != 0 { cf::CONTAINS_PROTECTED } else { 0 }
                    | if modifiers & mf::PRIVATE != 0 { cf::CONTAINS_PRIVATE } else { 0 }
                    | if modifiers & mf::STATIC != 0 { cf::CONTAINS_STATIC } else { 0 };
                if !self.is_prototype_property(property) {
                    synthetic_flag = cf::SYNTHETIC_PROPERTY;
                }
            } else if is_union {
                let index = if self.is_late_bound_name(name) { None } else { self.get_applicable_index_info_for_name(t, name) };
                if let Some(index) = index {
                    property_flags = property_flags & !sf::ACCESSOR | sf::PROPERTY;
                    let info = self.index_infos[index as usize];
                    check_flags |= cf::WRITE_PARTIAL | if info.is_readonly { cf::READONLY } else { 0 };
                    index_types.push(if self.is_tuple_type(t) {
                        self.get_rest_type_of_tuple_type(t).unwrap_or(self.intrinsics.undefined)
                    } else {
                        info.type_
                    });
                } else if self.is_object_literal_type(t) && self.object_flags(t) & of::CONTAINS_SPREAD == 0 {
                    check_flags |= cf::WRITE_PARTIAL;
                    index_types.push(self.intrinsics.undefined);
                } else {
                    check_flags |= cf::READ_PARTIAL;
                }
            }
        }
        if single == 0
            || is_union
                && (!set.is_empty() || check_flags & cf::PARTIAL != 0)
                && check_flags & (cf::CONTAINS_PRIVATE | cf::CONTAINS_PROTECTED) != 0
                && !(!set.is_empty() && self.have_common_declarations(&set))
        {
            return 0;
        }
        if set.is_empty() && check_flags & cf::READ_PARTIAL == 0 && index_types.is_empty() {
            if merged_instantiations {
                let type_ = self.links(single).type_;
                let mapper = self.links(single).mapper;
                let clone = self.create_symbol_with_type(single, type_.unwrap_or(0));
                if type_.is_none() {
                    self.links_mut(clone).type_ = None;
                }
                let declaration = self.symbol(single).value_declaration;
                let parent = if declaration.is_some() {
                    let s = self.node_symbol(declaration);
                    self.symbol(s).parent
                } else {
                    0
                };
                self.sym(clone).parent = parent;
                let write = self.get_write_type_of_symbol(single);
                let links = self.links_mut(clone);
                links.containing_type = Some(containing);
                links.mapper = mapper;
                links.write_type = Some(write);
                return clone;
            }
            return single;
        }
        let properties = if set.is_empty() { vec![single] } else { set };
        let mut declarations = Vec::new();
        let mut first_type = 0;
        let mut name_type = None;
        let mut types = Vec::new();
        let mut write_types: Option<Vec<TypeId>> = None;
        let mut first_value_declaration = Node::NONE;
        let mut non_uniform = false;
        for property in properties {
            let value = self.symbol(property).value_declaration;
            if first_value_declaration.is_none() {
                first_value_declaration = value;
            } else if value.is_some() && value != first_value_declaration {
                non_uniform = true;
            }
            declarations.extend_from_slice(&self.symbol(property).declarations);
            let t = self.get_type_of_symbol(property);
            if first_type == 0 {
                first_type = t;
                name_type = self.links(property).name_type;
            }
            let write = self.get_write_type_of_symbol(property);
            if write_types.is_some() || write != t {
                write_types.get_or_insert_with(|| types.clone()).push(write);
            }
            if t != first_type {
                check_flags |= cf::HAS_NON_UNIFORM_TYPE;
            }
            if self.is_literal_type(t) || self.is_pattern_literal_type(t) {
                check_flags |= cf::HAS_LITERAL_TYPE;
            }
            if self.flags(t) & tf::NEVER != 0 && t != self.intrinsics.unique_literal {
                check_flags |= cf::HAS_NEVER_TYPE;
            }
            types.push(t);
        }
        types.extend(index_types);
        let result = self.create_symbol_with(
            property_flags | optional_flag.unwrap_or(0),
            name,
            synthetic_flag | check_flags,
        );
        self.links_mut(result).containing_type = Some(containing);
        if !non_uniform && first_value_declaration.is_some() {
            self.sym(result).value_declaration = first_value_declaration;
            let symbol = self.node_symbol(first_value_declaration);
            let parent = self.symbol(symbol).parent;
            if parent != 0 {
                self.sym(result).parent = parent;
            }
        }
        self.sym(result).declarations = declarations;
        self.links_mut(result).name_type = name_type;
        if types.len() > 2 {
            self.sym(result).check_flags |= cf::DEFERRED_TYPE;
            let links = self.links_mut(result);
            links.deferral_parent = Some(containing);
            links.deferral_constituents = Some(types.into());
            links.deferral_write_constituents = write_types.map(|w| w.into());
        } else {
            let t = if is_union { self.get_union_type(&types) } else { self.get_intersection_type(&types) };
            self.links_mut(result).type_ = Some(t);
            if let Some(write_types) = write_types {
                let w = if is_union {
                    self.get_union_type(&write_types)
                } else {
                    self.get_intersection_type(&write_types)
                };
                self.links_mut(result).write_type = Some(w);
            }
        }
        result
    }

    fn target_or_self(&self, s: SymbolId) -> SymbolId {
        if self.get_check_flags(s) & cf::INSTANTIATED != 0 && self.links(s).target != 0 {
            self.links(s).target
        } else {
            s
        }
    }

    /// `compareProperties` with identity of types.
    fn compare_properties_shape_identical(&mut self, a: SymbolId, b: SymbolId) -> bool {
        let x = self.get_declaration_modifier_flags_from_symbol(a, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        let y = self.get_declaration_modifier_flags_from_symbol(b, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        if x != y {
            return false;
        }
        if x != 0 {
            if self.target_or_self(a) != self.target_or_self(b) {
                return false;
            }
        } else if self.symbol(a).flags & sf::OPTIONAL != self.symbol(b).flags & sf::OPTIONAL {
            return false;
        }
        if self.is_readonly_symbol(a) != self.is_readonly_symbol(b) {
            return false;
        }
        self.get_type_of_symbol(a) == self.get_type_of_symbol(b)
    }

    pub(crate) fn is_prototype_property(&mut self, property: SymbolId) -> bool {
        if self.symbol(property).flags & sf::METHOD != 0 || self.get_check_flags(property) & cf::SYNTHETIC_METHOD != 0 {
            return true;
        }
        let declaration = self.symbol(property).value_declaration;
        if declaration.is_some() && self.is_in_js_file(declaration) {
            self.unported("JS prototype properties");
        }
        false
    }

    fn have_common_declarations(&self, symbols: &[SymbolId]) -> bool {
        let mut common: Option<Vec<Node>> = None;
        for &s in symbols {
            let declarations = &self.symbol(s).declarations;
            if declarations.is_empty() {
                return false;
            }
            match &mut common {
                None => common = Some(declarations.clone()),
                Some(c) => {
                    c.retain(|d| declarations.contains(d));
                    if c.is_empty() {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub(crate) fn get_declaration_modifier_flags_from_symbol(&mut self, s: SymbolId, write: bool) -> u32 {
        let value = self.symbol(s).value_declaration;
        if value.is_some() {
            let flags = self.symbol(s).flags;
            let declarations = &self.symbols[s as usize].declarations;
            let declaration = write
                .then(|| declarations.iter().copied().find(|&d| self.kind(d) == rustaco_ts_syntax::kind::SET_ACCESSOR))
                .flatten()
                .or_else(|| {
                    (flags & sf::GET_ACCESSOR != 0)
                        .then(|| declarations.iter().copied().find(|&d| self.kind(d) == rustaco_ts_syntax::kind::GET_ACCESSOR))
                        .flatten()
                })
                .unwrap_or(value);
            let modifiers = u::combined_modifier_flags(self.tree(declaration), declaration.id);
            let parent = self.symbol(s).parent;
            return if parent != 0 && self.symbol(parent).flags & sf::CLASS != 0 {
                modifiers
            } else {
                modifiers & !mf::ACCESSIBILITY_MODIFIER
            };
        }
        let check = self.get_check_flags(s);
        if check & cf::SYNTHETIC != 0 {
            let access = if check & cf::CONTAINS_PRIVATE != 0 {
                mf::PRIVATE
            } else if check & cf::CONTAINS_PUBLIC != 0 {
                mf::PUBLIC
            } else {
                mf::PROTECTED
            };
            let stat = if check & cf::CONTAINS_STATIC != 0 { mf::STATIC } else { 0 };
            return access | stat;
        }
        if self.symbol(s).flags & sf::PROTOTYPE != 0 {
            return mf::PUBLIC | mf::STATIC;
        }
        0
    }

    pub(crate) fn is_type_usable_as_property_name(&self, t: TypeId) -> bool {
        self.flags(t) & tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE != 0
    }

    pub(crate) fn create_symbol_with_type(&mut self, source: SymbolId, t: TypeId) -> SymbolId {
        let flags = self.symbol(source).flags;
        let name = self.symbol(source).name;
        let readonly = self.get_check_flags(source) & cf::READONLY;
        let symbol = self.create_symbol_with(flags, name, readonly);
        let declarations = self.symbol(source).declarations.clone();
        let parent = self.symbol(source).parent;
        let value = self.symbol(source).value_declaration;
        let name_type = self.links(source).name_type;
        let s = self.sym(symbol);
        s.declarations = declarations;
        s.parent = parent;
        s.value_declaration = value;
        let links = self.links_mut(symbol);
        links.type_ = Some(t);
        links.target = source;
        links.name_type = name_type;
        symbol
    }

    pub(crate) fn every_type(&mut self, t: TypeId, mut f: impl FnMut(&mut Self, TypeId) -> bool) -> bool {
        if self.flags(t) & tf::UNION != 0 {
            self.types_of(t).into_iter().all(|c| f(self, c))
        } else {
            f(self, t)
        }
    }

    pub(crate) fn some_type(&mut self, t: TypeId, mut f: impl FnMut(&mut Self, TypeId) -> bool) -> bool {
        if self.flags(t) & tf::UNION != 0 {
            self.types_of(t).into_iter().any(|c| f(self, c))
        } else {
            f(self, t)
        }
    }

    /// `getLiteralTypeFromPropertyName`.
    pub(crate) fn get_literal_type_from_property_name(&mut self, name: Node) -> TypeId {
        let kind = self.kind(name);
        if kind == k::PRIVATE_IDENTIFIER {
            return self.intrinsics.never;
        }
        if kind == k::NUMERIC_LITERAL {
            let t = self.check_expression(name, 0);
            return self.get_regular_type_of_literal_type(t);
        }
        if kind == k::COMPUTED_PROPERTY_NAME {
            let t = self.check_computed_property_name(name);
            return self.get_regular_type_of_literal_type(t);
        }
        if let Some(property_name) = self.get_property_name_for_property_name_node(name) {
            let text = self.atoms.get(property_name);
            let unescaped = if text.starts_with(&[u16::from(b'_'); 3]) { text[1..].to_vec() } else { text.to_vec() };
            let atom = self.atoms.intern(&unescaped);
            return self.get_string_literal_type(atom);
        }
        if u::is_expression_node(self.tree(name), name.id) {
            let t = self.check_expression(name, 0);
            return self.get_regular_type_of_literal_type(t);
        }
        self.intrinsics.never
    }

    pub(crate) fn get_property_name_for_property_name_node(&mut self, name: Node) -> Option<Atom> {
        match self.kind(name) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => Some(self.escaped_name(self.text_u16(name).to_vec())),
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL => {
                Some(self.escaped_name(self.text_u16(name).to_vec()))
            }
            k::COMPUTED_PROPERTY_NAME => {
                let e = self.expression(name);
                match self.kind(e) {
                    k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL => {
                        Some(self.escaped_name(self.text_u16(e).to_vec()))
                    }
                    k::PREFIX_UNARY_EXPRESSION => {
                        let operand = self.child(e, F::Operand);
                        let operator = self.operator(e);
                        if self.kind(operand) != k::NUMERIC_LITERAL
                            || operator != k::PLUS_TOKEN && operator != k::MINUS_TOKEN
                        {
                            return None;
                        }
                        let mut text = self.text_u16(operand).to_vec();
                        if operator == k::MINUS_TOKEN {
                            text.insert(0, u16::from(b'-'));
                        }
                        Some(self.atoms.intern(&text))
                    }
                    _ => None,
                }
            }
            k::JSX_NAMESPACED_NAME => self.unported("JSX namespaced property names"),
            _ => None,
        }
    }

    /// `escapeLeadingUnderscores`.
    fn escaped_name(&mut self, text: Vec<u16>) -> Atom {
        if text.starts_with(&[u16::from(b'_'), u16::from(b'_')]) {
            let mut escaped = vec![u16::from(b'_')];
            escaped.extend(text);
            return self.atoms.intern(&escaped);
        }
        self.atoms.intern(&text)
    }

    // Index signatures.

    pub(crate) fn get_index_infos_of_type(&mut self, t: TypeId) -> List<IndexInfoId> {
        let t = self.get_reduced_apparent_type(t);
        if self.flags(t) & tf::STRUCTURED_TYPE != 0 {
            self.resolve_structured_type_members(t).index_infos.clone()
        } else {
            empty_list()
        }
    }

    pub(crate) fn get_index_info_of_type(&mut self, t: TypeId, key_type: TypeId) -> Option<IndexInfoId> {
        self.get_index_infos_of_type(t).iter().copied().find(|&i| self.index_infos[i as usize].key_type == key_type)
    }

    pub(crate) fn get_index_type_of_type(&mut self, t: TypeId, key_type: TypeId) -> Option<TypeId> {
        self.get_index_info_of_type(t, key_type).map(|i| self.index_infos[i as usize].type_)
    }

    pub(crate) fn get_applicable_index_info(&mut self, t: TypeId, key_type: TypeId) -> Option<IndexInfoId> {
        let infos = self.get_index_infos_of_type(t);
        self.find_applicable_index_info(&infos, key_type)
    }

    pub(crate) fn get_applicable_index_info_for_name(&mut self, t: TypeId, name: Atom) -> Option<IndexInfoId> {
        let key = if self.is_late_bound_name(name) {
            self.intrinsics.es_symbol
        } else {
            self.get_string_literal_type(name)
        };
        self.get_applicable_index_info(t, key)
    }

    pub(crate) fn find_applicable_index_info(&mut self, infos: &[IndexInfoId], key_type: TypeId) -> Option<IndexInfoId> {
        let string = self.intrinsics.string;
        let mut string_info = None;
        let mut applicable: Vec<IndexInfoId> = Vec::new();
        for &info in infos {
            let key = self.index_infos[info as usize].key_type;
            if key == string {
                string_info = Some(info);
            } else if self.is_applicable_index_type(key_type, key) {
                applicable.push(info);
            }
        }
        if applicable.len() > 1 {
            let types: Vec<TypeId> = applicable.iter().map(|&i| self.index_infos[i as usize].type_).collect();
            let readonly = applicable.iter().all(|&i| self.index_infos[i as usize].is_readonly);
            let t = self.get_intersection_type(&types);
            let unknown = self.intrinsics.unknown;
            return Some(self.create_index_info(unknown, t, readonly, Node::NONE, 0));
        }
        if let Some(&info) = applicable.first() {
            return Some(info);
        }
        string_info.filter(|_| self.is_applicable_index_type(key_type, string))
    }

    pub(crate) fn is_applicable_index_type(&mut self, source: TypeId, target: TypeId) -> bool {
        let (string, number) = (self.intrinsics.string, self.intrinsics.number);
        self.is_type_assignable_to(source, target)
            || target == string && self.is_type_assignable_to(source, number)
            || target == number
                && (source == self.intrinsics.numeric_string
                    || self.flags(source) & tf::STRING_LITERAL != 0 && {
                        match self.literal_value(source) {
                            Some(LiteralValue::String(a)) => is_numeric_literal_name(self.atoms.get(*a)),
                            _ => false,
                        }
                    })
    }

    pub(crate) fn is_late_bound_name(&self, name: Atom) -> bool {
        let text = self.atoms.get(name);
        text.starts_with(&[u16::from(b'_'), u16::from(b'_'), u16::from(b'@')])
    }

    /// `getLiteralTypeFromProperty`.
    pub(crate) fn get_literal_type_from_property(&mut self, property: SymbolId, include: u32, include_non_public: bool) -> TypeId {
        if include_non_public
            || self.get_declaration_modifier_flags_from_symbol(property, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER == 0
        {
            let late = self.get_late_bound_symbol(property);
            let mut t = self.links(late).name_type;
            if t.is_none() {
                let value = self.symbol(property).value_declaration;
                let name = if value.is_some() { self.name_of_declaration(value) } else { Node::NONE };
                let symbol_name = self.symbol(property).name;
                t = if symbol_name == self.names.default {
                    let default = self.names.default;
                    Some(self.get_string_literal_type(default))
                } else {
                    let from_name = name.is_some().then(|| self.get_literal_type_from_property_name(name));
                    from_name.or_else(|| {
                        let text = self.atoms.get(symbol_name);
                        if text.starts_with(&[u16::from(b'_'), u16::from(b'_'), u16::from(b'@')]) {
                            None
                        } else {
                            let name = self.symbol_name_atom(property);
                            Some(self.get_string_literal_type(name))
                        }
                    })
                };
            }
            if let Some(t) = t {
                if self.flags(t) & include != 0 {
                    return t;
                }
            }
        }
        self.intrinsics.never
    }

    /// `symbolName`: the name a symbol is written with.
    fn symbol_name_atom(&mut self, s: SymbolId) -> Atom {
        let value = self.symbol(s).value_declaration;
        if value.is_some() {
            let name = self.name_of_declaration(value);
            if name.is_some() && self.kind(name) == rustaco_ts_syntax::kind::PRIVATE_IDENTIFIER {
                return self.text(name);
            }
        }
        let name = self.symbol(s).name;
        let text = self.atoms.get(name);
        if text.starts_with(&[u16::from(b'_'); 3]) {
            let unescaped = text[1..].to_vec();
            return self.atoms.intern(&unescaped);
        }
        name
    }

    pub(crate) fn get_property_name_from_type(&mut self, t: TypeId) -> Atom {
        if let TypeData::UniqueSymbol { escaped_name } = self.ty(t).data {
            return escaped_name;
        }
        let text: Vec<u16> = match self.literal_value(t) {
            Some(LiteralValue::String(a)) => self.atoms.get(*a).to_vec(),
            Some(LiteralValue::Number(n)) => rustaco_ts_syntax::scanner::number_to_string(*n),
            _ => self.unported("property name of a non-literal type"),
        };
        let mut escaped = Vec::new();
        if text.len() >= 2 && text[0] == u16::from(b'_') && text[1] == u16::from(b'_') {
            escaped.push(u16::from(b'_'));
        }
        escaped.extend(text);
        self.atoms.intern(&escaped)
    }

    pub(crate) fn is_object_type_with_inferable_index(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().all(|c| self.is_object_type_with_inferable_index(c));
        }
        let symbol = self.ty(t).symbol;
        let flags = self.object_flags(t);
        symbol != 0
            && self.symbol(symbol).flags & (sf::OBJECT_LITERAL | sf::TYPE_LITERAL | sf::ENUM | sf::VALUE_MODULE) != 0
            && self.symbol(symbol).flags & sf::CLASS == 0
            && !self.type_has_call_or_construct_signatures(t)
            || flags & of::OBJECT_REST_TYPE != 0
            || flags & of::REVERSE_MAPPED != 0 && {
                let source = self.object(t).source;
                self.is_object_type_with_inferable_index(source)
            }
    }

    // Discriminants and unmatched properties.

    pub(crate) fn is_discriminant_property(&mut self, t: TypeId, name: Atom) -> bool {
        if t != 0 && self.flags(t) & tf::UNION != 0 {
            let property = self.get_union_or_intersection_property(t, name, false);
            if property != 0 && self.get_check_flags(property) & cf::SYNTHETIC_PROPERTY != 0 {
                if self.links(property).is_discriminant_property.is_none() {
                    let value = self.get_check_flags(property) & cf::DISCRIMINANT == cf::DISCRIMINANT && {
                        let t = self.get_type_of_symbol(property);
                        !self.is_generic_type(t)
                    };
                    self.links_mut(property).is_discriminant_property = Some(value);
                }
                return self.links(property).is_discriminant_property == Some(true);
            }
        }
        false
    }

    pub(crate) fn find_discriminant_properties(&mut self, sources: &[SymbolId], target: TypeId) -> Option<Vec<SymbolId>> {
        let mut result = Vec::new();
        for &property in sources {
            let name = self.symbol(property).name;
            if self.is_discriminant_property(target, name) {
                result.push(property);
            }
        }
        (!result.is_empty()).then_some(result)
    }

    pub(crate) fn get_key_property_name(&mut self, union: TypeId) -> Option<Atom> {
        let types = self.types_of(union);
        if types.len() < 10
            || self.object_flags(union) & of::PRIMITIVE_UNION != 0
            || types.iter().filter(|&&t| self.flags(t) & (tf::OBJECT | tf::INSTANTIABLE_NON_PRIMITIVE) != 0).count() < 10
        {
            return None;
        }
        if self.union(union).key_property_name.is_none() {
            let mut key = None;
            for &t in &types {
                if self.flags(t) & (tf::OBJECT | tf::INSTANTIABLE_NON_PRIMITIVE) == 0 {
                    continue;
                }
                for p in self.get_properties_of_type(t).iter().copied() {
                    let pt = self.get_type_of_symbol(p);
                    if self.is_unit_type(pt) {
                        key = Some(self.symbol(p).name);
                        break;
                    }
                }
                if key.is_some() {
                    break;
                }
            }
            let map = key.and_then(|k| self.map_types_by_key_property(&types, k));
            let name = if map.is_some() { key.expect("a key") } else { self.names.empty };
            let u = self.union_mut(union);
            u.key_property_name = Some(name);
            u.constituent_map = map;
        }
        self.union(union).key_property_name.filter(|&n| n != self.names.empty)
    }

    fn map_types_by_key_property(&mut self, types: &[TypeId], name: Atom) -> Option<HashMap<TypeId, TypeId>> {
        let mut map: HashMap<TypeId, TypeId> = HashMap::new();
        let mut count = 0;
        let unknown = self.intrinsics.unknown;
        for &t in types {
            if self.flags(t) & (tf::OBJECT | tf::INTERSECTION | tf::INSTANTIABLE_NON_PRIMITIVE) == 0 {
                continue;
            }
            let Some(discriminant) = self.get_type_of_property_of_type(t, name) else {
                continue;
            };
            if !self.is_literal_type(discriminant) {
                return None;
            }
            let mut duplicate = false;
            let parts = if self.flags(discriminant) & tf::UNION != 0 {
                self.types_of(discriminant)
            } else {
                vec![discriminant]
            };
            for part in parts {
                let id = self.get_regular_type_of_literal_type(part);
                match map.get(&id) {
                    None => {
                        map.insert(id, t);
                    }
                    Some(&existing) if existing != unknown => {
                        map.insert(id, unknown);
                        duplicate = true;
                    }
                    _ => {}
                }
            }
            if !duplicate {
                count += 1;
            }
        }
        (count >= 10 && count * 2 >= types.len()).then_some(map)
    }

    pub(crate) fn get_constituent_type_for_key_type(&mut self, union: TypeId, key_type: TypeId) -> Option<TypeId> {
        let id = self.get_regular_type_of_literal_type(key_type);
        let result = self.union(union).constituent_map.as_ref().and_then(|m| m.get(&id).copied());
        result.filter(|&t| t != self.intrinsics.unknown)
    }

    pub(crate) fn get_matching_union_constituent_for_type(&mut self, union: TypeId, t: TypeId) -> Option<TypeId> {
        let name = self.get_key_property_name(union)?;
        let property = self.get_type_of_property_of_type(t, name)?;
        self.get_constituent_type_for_key_type(union, property)
    }

    /// `getUnmatchedProperties`, up to `limit`.
    pub(crate) fn get_unmatched_properties(
        &mut self,
        source: TypeId,
        target: TypeId,
        require_optional: bool,
        match_discriminants: bool,
    ) -> Vec<SymbolId> {
        self.unmatched_properties(source, target, require_optional, match_discriminants, usize::MAX)
    }

    pub(crate) fn get_unmatched_property(
        &mut self,
        source: TypeId,
        target: TypeId,
        require_optional: bool,
        match_discriminants: bool,
    ) -> Option<SymbolId> {
        self.unmatched_properties(source, target, require_optional, match_discriminants, 1).first().copied()
    }

    fn unmatched_properties(
        &mut self,
        source: TypeId,
        target: TypeId,
        require_optional: bool,
        match_discriminants: bool,
        limit: usize,
    ) -> Vec<SymbolId> {
        let mut result = Vec::new();
        for target_property in self.get_properties_of_type(target).iter().copied() {
            if result.len() >= limit {
                break;
            }
            let value = self.symbol(target_property).value_declaration;
            if value.is_some()
                && self.is_private_identifier_class_element_declaration(value)
                && self.modifier_flags(value) & mf::STATIC != 0
            {
                continue;
            }
            if require_optional
                || !(self.symbol(target_property).flags & sf::OPTIONAL != 0
                    || self.get_check_flags(target_property) & cf::PARTIAL != 0)
            {
                let name = self.symbol(target_property).name;
                let source_property = self.get_property_of_type(source, name);
                if source_property == 0 {
                    result.push(target_property);
                } else if match_discriminants {
                    let target_type = self.get_type_of_symbol(target_property);
                    if self.flags(target_type) & tf::UNIT != 0 {
                        let source_type = self.get_type_of_symbol(source_property);
                        if !(self.flags(source_type) & tf::ANY != 0
                            || self.get_regular_type_of_literal_type(source_type)
                                == self.get_regular_type_of_literal_type(target_type))
                        {
                            result.push(target_property);
                        }
                    }
                }
            }
        }
        result
    }

    pub(crate) fn get_type_of_property_or_index_signature_of_type(&mut self, t: TypeId, name: Atom) -> Option<TypeId> {
        if let Some(p) = self.get_type_of_property_of_type(t, name) {
            return Some(p);
        }
        let info = self.get_applicable_index_info_for_name(t, name)?;
        let index_type = self.index_infos[info as usize].type_;
        Some(self.add_optionality(index_type, true, true))
    }

    pub(crate) fn get_property_name_from_index(&mut self, index_type: TypeId) -> Option<Atom> {
        (self.flags(index_type) & tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE != 0)
            .then(|| self.get_property_name_from_type(index_type))
    }
}

/// `isNumericLiteralName`: whether `(+name).toString()` is the name.
pub(crate) fn is_numeric_literal_name(name: &[u16]) -> bool {
    rustaco_ts_syntax::scanner::number_to_string(rustaco_ts_syntax::scanner::string_to_number(name)) == name
}

impl<'p> Checker<'p> {
    pub(crate) fn is_partial_mapped_type(&mut self, t: TypeId) -> bool {
        self.object_flags(t) & crate::generated::flags::object_flags::MAPPED != 0
            && self.get_mapped_type_modifiers(t) & super::mapped::modifiers::INCLUDE_OPTIONAL != 0
    }
}
