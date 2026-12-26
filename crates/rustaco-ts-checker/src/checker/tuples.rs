//! Tuple types: their targets, normalization and element lists.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, element_flags as ef, object_flags as of, symbol_flags as sf, type_flags as tf,
};

impl<'p> Checker<'p> {
    /// `createTupleType`; `element_flags` of `None` are all required.
    pub(crate) fn create_tuple_type(
        &mut self,
        element_types: Vec<TypeId>,
        element_flags: Option<Vec<u32>>,
        readonly: bool,
        named_member_declarations: Vec<Node>,
    ) -> TypeId {
        let flags = element_flags.unwrap_or_else(|| vec![ef::REQUIRED; element_types.len()]);
        let target = self.get_tuple_target_type(&flags, readonly, &named_member_declarations);
        if target == self.intrinsics.empty_generic {
            self.intrinsics.empty_object
        } else if !element_types.is_empty() {
            self.create_normalized_type_reference(target, element_types)
        } else {
            target
        }
    }

    pub(crate) fn get_tuple_target_type(&mut self, element_flags: &[u32], readonly: bool, named: &[Node]) -> TypeId {
        if element_flags.len() == 1 && element_flags[0] & ef::REST != 0 {
            return if readonly { self.global_readonly_array_type } else { self.global_array_type };
        }
        let mut key = element_flags
            .iter()
            .map(|&f| {
                if f & ef::REQUIRED != 0 {
                    "#"
                } else if f & ef::OPTIONAL != 0 {
                    "?"
                } else if f & ef::REST != 0 {
                    "."
                } else {
                    "*"
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        if readonly {
            key.push('R');
        }
        if named.iter().any(|n| n.is_some()) {
            key.push(',');
            key.push_str(
                &named
                    .iter()
                    .map(|n| if n.is_some() { format!("{}.{}", n.file, n.id) } else { "_".to_string() })
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        if let Some(&t) = self.tuple_types.get(&key) {
            return t;
        }
        let t = self.create_tuple_target_type(element_flags, readonly, named);
        self.tuple_types.insert(key, t);
        t
    }

    fn create_tuple_target_type(&mut self, element_flags: &[u32], readonly: bool, named: &[Node]) -> TypeId {
        let arity = element_flags.len();
        let min_length =
            element_flags.iter().filter(|&&f| f & (ef::REQUIRED | ef::VARIADIC) != 0).count() as u32;
        let mut type_parameters = Vec::with_capacity(arity);
        let mut properties = Vec::new();
        let mut combined = 0;
        let check = if readonly { cf::READONLY } else { 0 };
        for (i, &flags) in element_flags.iter().enumerate() {
            let type_parameter = self.create_type_parameter(0);
            type_parameters.push(type_parameter);
            combined |= flags;
            if combined & ef::VARIABLE == 0 {
                let name = self.atom(&i.to_string());
                let optional = if flags & ef::OPTIONAL != 0 { sf::OPTIONAL } else { 0 };
                let property = self.create_symbol_with(sf::PROPERTY | optional, name, check);
                let links = self.links_mut(property);
                links.tuple_label_declaration = named.get(i).copied().unwrap_or(Node::NONE);
                links.type_ = Some(type_parameter);
                properties.push(property);
            }
        }
        let fixed_length = properties.len() as u32;
        let length_name = self.names.length;
        let length_symbol = self.create_symbol_with(sf::PROPERTY, length_name, check);
        let length_type = if combined & ef::VARIABLE != 0 {
            self.intrinsics.number
        } else {
            let literals: Vec<TypeId> =
                (min_length..=arity as u32).map(|i| self.get_number_literal_type(f64::from(i))).collect();
            self.get_union_type(&literals)
        };
        self.links_mut(length_symbol).type_ = Some(length_type);
        properties.push(length_symbol);
        let t = self.create_object_type(of::TUPLE | of::REFERENCE, 0);
        let parameters: List<TypeId> = type_parameters.into();
        let this_type = self.create_type_parameter(0);
        {
            let this = self.type_parameter_mut(this_type);
            this.is_this_type = true;
            this.constraint = t;
        }
        let id = Self::type_list_id(&parameters);
        let o = self.object_mut(t);
        o.type_parameters = Some(parameters.clone());
        o.outer_type_parameters = None;
        o.local_type_parameters = Some(parameters.clone());
        o.instantiations.get_or_insert_with(Default::default).insert(id, t);
        o.target = t;
        o.resolved_type_arguments = Some(parameters);
        o.this_type = this_type;
        o.declared = Some(Box::new(DeclaredMembers {
            properties: properties.into(),
            call_signatures: empty_list(),
            construct_signatures: empty_list(),
            index_infos: empty_list(),
        }));
        o.element_flags = Some(element_flags.to_vec().into());
        o.min_length = min_length;
        o.fixed_length = fixed_length;
        o.has_rest_element = combined & ef::VARIABLE != 0;
        o.combined_flags = combined;
        o.readonly = readonly;
        o.labeled_element_declarations = Some(named.to_vec().into());
        t
    }

    pub(crate) fn create_normalized_tuple_type(&mut self, target: TypeId, element_types: Vec<TypeId>) -> TypeId {
        let combined = self.object(target).combined_flags;
        if combined & ef::NON_REQUIRED == 0 {
            return self.create_type_reference(target, Some(element_types.into()));
        }
        let element_flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list);
        if combined & ef::VARIADIC != 0 {
            let union_index = element_types.iter().enumerate().position(|(i, &t)| {
                element_flags[i] & ef::VARIADIC != 0 && self.flags(t) & (tf::NEVER | tf::UNION) != 0
            });
            if let Some(index) = union_index {
                let parts: Vec<TypeId> = element_types
                    .iter()
                    .enumerate()
                    .map(|(i, &t)| if element_flags[i] & ef::VARIADIC != 0 { t } else { self.intrinsics.unknown })
                    .collect();
                return if self.check_cross_product_union(&parts) {
                    let at = element_types[index];
                    self.map_type(at, |c, t| {
                        let mut replaced = element_types.clone();
                        replaced[index] = t;
                        c.create_normalized_tuple_type(target, replaced)
                    })
                } else {
                    self.intrinsics.error
                };
            }
        }
        let declarations = self.object(target).labeled_element_declarations.clone().unwrap_or_else(empty_list);
        let mut expanded = Expanded::default();
        for (i, &t) in element_types.iter().enumerate() {
            let flags = element_flags[i];
            let declaration = declarations.get(i).copied().unwrap_or(Node::NONE);
            if flags & ef::VARIADIC == 0 {
                self.add_tuple_element(&mut expanded, t, flags, declaration);
            } else if self.flags(t) & tf::ANY != 0 {
                self.add_tuple_element(&mut expanded, t, ef::REST, declaration);
            } else if self.flags(t) & tf::INSTANTIABLE_NON_PRIMITIVE != 0 || self.is_generic_mapped_type(t) {
                self.add_tuple_element(&mut expanded, t, ef::VARIADIC, declaration);
            } else if self.is_tuple_type(t) {
                let elements = self.get_element_types(t);
                if elements.len() + expanded.types.len() >= 10_000 {
                    let current = self.current_node;
                    let message = if u::is_part_of_type_node(self.tree(current), current.id) {
                        d::Type_produces_a_tuple_type_that_is_too_large_to_represent
                    } else {
                        d::Expression_produces_a_tuple_type_that_is_too_large_to_represent
                    };
                    self.error(current, message, &[]);
                    return self.intrinsics.error;
                }
                let inner = self.object(t).target;
                let inner_flags = self.object(inner).element_flags.clone().unwrap_or_else(empty_list);
                let inner_declarations =
                    self.object(inner).labeled_element_declarations.clone().unwrap_or_else(empty_list);
                for (n, &element) in elements.iter().enumerate() {
                    let declaration = inner_declarations.get(n).copied().unwrap_or(Node::NONE);
                    self.add_tuple_element(&mut expanded, element, inner_flags[n], declaration);
                }
            } else {
                let number = self.intrinsics.number;
                let element = if self.is_array_like_type(t) {
                    self.get_index_type_of_type(t, number)
                } else {
                    None
                };
                let element = element.unwrap_or(self.intrinsics.error);
                self.add_tuple_element(&mut expanded, element, ef::REST, declaration);
            }
        }
        for i in 0..expanded.last_required.unwrap_or(0) {
            if expanded.flags[i] & ef::OPTIONAL != 0 {
                expanded.flags[i] = ef::REQUIRED;
            }
        }
        if let (Some(first), Some(last)) = (expanded.first_rest, expanded.last_optional_or_rest) {
            if first < last {
                let mut parts = Vec::new();
                for i in first..=last {
                    let t = expanded.types[i];
                    if expanded.flags[i] & ef::VARIADIC != 0 {
                        let number = self.intrinsics.number;
                        parts.push(self.get_indexed_access_type(t, number));
                    } else {
                        parts.push(t);
                    }
                }
                expanded.types[first] = self.get_union_type(&parts);
                expanded.types.drain(first + 1..=last);
                expanded.flags.drain(first + 1..=last);
                expanded.declarations.drain(first + 1..=last);
            }
        }
        let readonly = self.object(target).readonly;
        let tuple_target = self.get_tuple_target_type(&expanded.flags, readonly, &expanded.declarations);
        if tuple_target == self.intrinsics.empty_generic {
            self.intrinsics.empty_object
        } else if !expanded.flags.is_empty() {
            self.create_type_reference(tuple_target, Some(expanded.types.into()))
        } else {
            tuple_target
        }
    }

    fn add_tuple_element(&mut self, expanded: &mut Expanded, t: TypeId, flags: u32, declaration: Node) {
        if flags & ef::REQUIRED != 0 {
            expanded.last_required = Some(expanded.flags.len());
        }
        if flags & ef::REST != 0 && expanded.first_rest.is_none() {
            expanded.first_rest = Some(expanded.flags.len());
        }
        if flags & (ef::OPTIONAL | ef::REST) != 0 {
            expanded.last_optional_or_rest = Some(expanded.flags.len());
        }
        let t = if flags & ef::OPTIONAL != 0 { self.add_optionality(t, true, true) } else { t };
        expanded.types.push(t);
        expanded.flags.push(flags);
        expanded.declarations.push(declaration);
    }

    /// `checkCrossProductUnion`.
    pub(crate) fn check_cross_product_union(&mut self, types: &[TypeId]) -> bool {
        let mut size: u64 = 1;
        for &t in types {
            if self.flags(t) & tf::UNION != 0 {
                size = size.saturating_mul(self.union(t).types.len() as u64);
            } else if self.flags(t) & tf::NEVER != 0 {
                size = 0;
            }
        }
        if size >= 100_000 {
            let current = self.current_node;
            self.error(current, d::Expression_produces_a_union_type_that_is_too_complex_to_represent, &[]);
            return false;
        }
        true
    }

    pub(crate) fn get_element_types(&mut self, t: TypeId) -> List<TypeId> {
        let arguments = self.get_type_arguments(t);
        let arity = self.get_type_reference_arity(t);
        if arguments.len() == arity {
            arguments
        } else {
            arguments[..arity].to_vec().into()
        }
    }

    pub(crate) fn get_type_reference_arity(&self, t: TypeId) -> usize {
        let target = self.object(t).target;
        self.object(target).type_parameters.as_ref().map_or(0, |p| p.len())
    }

    /// `type.target.elementFlags` of a tuple type reference.
    pub(crate) fn tuple_element_flags(&self, t: TypeId) -> List<u32> {
        let target = self.object(t).target;
        self.object(target).element_flags.clone().unwrap_or_else(empty_list)
    }

    pub(crate) fn tuple_combined_flags(&self, t: TypeId) -> u32 {
        let target = self.object(t).target;
        self.object(target).combined_flags
    }

    pub(crate) fn tuple_fixed_length(&self, t: TypeId) -> usize {
        let target = self.object(t).target;
        self.object(target).fixed_length as usize
    }

    pub(crate) fn tuple_min_length(&self, t: TypeId) -> usize {
        let target = self.object(t).target;
        self.object(target).min_length as usize
    }

    pub(crate) fn is_tuple_readonly(&self, t: TypeId) -> bool {
        let target = self.object(t).target;
        self.object(target).readonly
    }

    pub(crate) fn is_generic_tuple_type(&self, t: TypeId) -> bool {
        self.is_tuple_type(t) && self.tuple_combined_flags(t) & ef::VARIADIC != 0
    }

    pub(crate) fn is_single_element_generic_tuple_type(&self, t: TypeId) -> bool {
        self.is_generic_tuple_type(t) && self.tuple_element_flags(t).len() == 1
    }

    pub(crate) fn slice_tuple_type(&mut self, t: TypeId, index: usize, end_skip: usize) -> TypeId {
        let arity = self.get_type_reference_arity(t);
        let end = arity.saturating_sub(end_skip);
        if index > self.tuple_fixed_length(t) {
            return match self.get_rest_array_type_of_tuple_type(t) {
                Some(r) => r,
                None => self.create_tuple_type(Vec::new(), None, false, Vec::new()),
            };
        }
        let target = self.object(t).target;
        let flags = self.tuple_element_flags(t);
        let declarations = self.object(target).labeled_element_declarations.clone().unwrap_or_else(empty_list);
        let arguments = self.get_type_arguments(t);
        let end = end.max(index);
        let elements = arguments[index.min(arguments.len())..end.min(arguments.len())].to_vec();
        let element_flags = flags[index.min(flags.len())..end.min(flags.len())].to_vec();
        let named = declarations
            .iter()
            .copied()
            .skip(index)
            .take(end - index)
            .collect();
        self.create_tuple_type(elements, Some(element_flags), false, named)
    }

    pub(crate) fn get_rest_array_type_of_tuple_type(&mut self, t: TypeId) -> Option<TypeId> {
        let rest = self.get_rest_type_of_tuple_type(t)?;
        Some(self.create_array_type(rest, false))
    }

    pub(crate) fn get_rest_type_of_tuple_type(&mut self, t: TypeId) -> Option<TypeId> {
        let fixed = self.tuple_fixed_length(t);
        self.get_element_type_of_slice_of_tuple_type(t, fixed, 0, false, false)
    }

    pub(crate) fn get_element_type_of_slice_of_tuple_type(
        &mut self,
        t: TypeId,
        index: usize,
        end_skip: usize,
        writing: bool,
        no_reductions: bool,
    ) -> Option<TypeId> {
        let length = self.get_type_reference_arity(t).saturating_sub(end_skip);
        if index >= length {
            return None;
        }
        let arguments = self.get_type_arguments(t);
        let flags = self.tuple_element_flags(t);
        let mut elements = Vec::new();
        for i in index..length {
            let element = arguments[i];
            if flags[i] & ef::VARIADIC != 0 {
                let number = self.intrinsics.number;
                elements.push(self.get_indexed_access_type(element, number));
            } else {
                elements.push(element);
            }
        }
        Some(if writing {
            self.get_intersection_type(&elements)
        } else {
            let reduction = if no_reductions {
                crate::generated::flags::union_reduction::NONE
            } else {
                crate::generated::flags::union_reduction::LITERAL
            };
            self.get_union_type_ex(&elements, reduction, 0, None, 0)
        })
    }

    pub(crate) fn get_known_keys_of_tuple_type(&mut self, t: TypeId) -> TypeId {
        let fixed = self.tuple_fixed_length(t);
        let mut keys: Vec<TypeId> = (0..fixed)
            .map(|i| {
                let name = self.atom(&i.to_string());
                self.get_string_literal_type(name)
            })
            .collect();
        let array = if self.is_tuple_readonly(t) { self.global_readonly_array_type } else { self.global_array_type };
        keys.push(self.get_index_type(array));
        self.get_union_type(&keys)
    }

    pub(crate) fn get_start_element_count(&self, target: TypeId, flags: u32) -> usize {
        let element_flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list);
        element_flags.iter().position(|&f| f & flags == 0).unwrap_or(element_flags.len())
    }

    pub(crate) fn get_end_element_count(&self, target: TypeId, flags: u32) -> usize {
        let element_flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list);
        match element_flags.iter().rposition(|&f| f & flags == 0) {
            Some(i) => element_flags.len() - i - 1,
            None => element_flags.len(),
        }
    }

    pub(crate) fn get_type_of_property_of_type(&mut self, t: TypeId, name: rustaco_ts_syntax::ast::Atom) -> Option<TypeId> {
        let property = self.get_property_of_type(t, name);
        (property != 0).then(|| self.get_type_of_symbol(property))
    }

    pub(crate) fn is_empty_array_literal_type(&mut self, t: TypeId) -> bool {
        match self.get_element_type_of_array_type(t) {
            Some(element) => self.is_empty_literal_type(element),
            None => false,
        }
    }

    pub(crate) fn is_empty_literal_type(&self, t: TypeId) -> bool {
        if self.strict_null_checks() {
            t == self.intrinsics.implicit_never
        } else {
            t == self.intrinsics.undefined_widening
        }
    }

    pub(crate) fn get_element_type_of_array_type(&mut self, t: TypeId) -> Option<TypeId> {
        self.is_array_type(t).then(|| self.get_type_arguments(t)[0])
    }

    pub(crate) fn is_array_like_type(&mut self, t: TypeId) -> bool {
        let any_readonly = self.any_readonly_array_type;
        self.is_array_type(t) || self.flags(t) & tf::NULLABLE == 0 && self.is_type_assignable_to(t, any_readonly)
    }

    pub(crate) fn is_mutable_array_like_type(&mut self, t: TypeId) -> bool {
        let any_array = self.any_array_type;
        self.is_mutable_array_or_tuple(t)
            || self.flags(t) & (tf::ANY | tf::NULLABLE) == 0 && self.is_type_assignable_to(t, any_array)
    }

    pub(crate) fn is_readonly_array_type(&self, t: TypeId) -> bool {
        self.object_flags(t) & of::REFERENCE != 0 && self.object(t).target == self.global_readonly_array_type
    }

    pub(crate) fn is_mutable_array_or_tuple(&self, t: TypeId) -> bool {
        self.is_array_type(t) && !self.is_readonly_array_type(t)
            || self.is_tuple_type(t) && !self.is_tuple_readonly(t)
    }

    pub(crate) fn is_tuple_like_type(&mut self, t: TypeId) -> bool {
        if self.is_tuple_type(t) {
            return true;
        }
        let zero = self.atom("0");
        if self.get_property_of_type(t, zero) != 0 {
            return true;
        }
        if !self.is_array_like_type(t) {
            return false;
        }
        let length_name = self.names.length;
        match self.get_type_of_property_of_type(t, length_name) {
            Some(length) => self.every_type(length, |c, t| c.flags(t) & tf::NUMBER_LITERAL != 0),
            None => false,
        }
    }

    pub(crate) fn is_array_or_tuple_like_type(&mut self, t: TypeId) -> bool {
        self.is_array_like_type(t) || self.is_tuple_like_type(t)
    }

    /// `getTupleElementFlags`.
    pub(crate) fn get_tuple_element_flags(&mut self, node: Node) -> u32 {
        match self.kind(node) {
            k::OPTIONAL_TYPE => ef::OPTIONAL,
            k::REST_TYPE => self.get_rest_type_element_flags(node),
            k::NAMED_TUPLE_MEMBER => {
                if self.child(node, F::QuestionToken).is_some() {
                    ef::OPTIONAL
                } else if self.child(node, F::DotDotDotToken).is_some() {
                    self.get_rest_type_element_flags(node)
                } else {
                    ef::REQUIRED
                }
            }
            _ => ef::REQUIRED,
        }
    }

    fn get_rest_type_element_flags(&mut self, node: Node) -> u32 {
        let type_node = self.type_node(node);
        if self.get_array_element_type_node(type_node).is_some() {
            ef::REST
        } else {
            ef::VARIADIC
        }
    }
}

#[derive(Default)]
struct Expanded {
    types: Vec<TypeId>,
    flags: Vec<u32>,
    declarations: Vec<Node>,
    last_required: Option<usize>,
    first_rest: Option<usize>,
    last_optional_or_rest: Option<usize>,
}
