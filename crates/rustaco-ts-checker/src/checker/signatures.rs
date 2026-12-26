//! Signatures: parameters by position, erasure and instantiation, and type predicates.

use std::rc::Rc;

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::symbol_types::{Resolving, Target};
use super::Checker;
use crate::generated::flags::{
    element_flags as ef, signature_flags as sg, type_facts, type_flags as tf, type_predicate_kind as tp,
    union_reduction,
};

impl<'p> Checker<'p> {
    pub(crate) fn has_rest_parameter_flag(&self, s: SignatureId) -> bool {
        self.signatures[s as usize].flags & sg::HAS_REST_PARAMETER != 0
    }

    fn rest_parameter_type(&mut self, s: SignatureId) -> TypeId {
        let last = *self.signatures[s as usize].parameters.last().expect("a rest parameter");
        self.get_type_of_symbol(last)
    }

    pub(crate) fn get_type_of_parameter(&mut self, symbol: SymbolId) -> TypeId {
        let declaration = self.symbol(symbol).value_declaration;
        let t = self.get_type_of_symbol(symbol);
        let optional = declaration.is_some()
            && (self.has_initializer(declaration) || self.is_optional_declaration(declaration));
        self.add_optionality(t, false, optional)
    }

    pub(crate) fn has_initializer(&self, node: Node) -> bool {
        self.child(node, F::Initializer).is_some()
    }

    pub(crate) fn get_parameter_count(&mut self, s: SignatureId) -> usize {
        let length = self.signatures[s as usize].parameters.len();
        if self.has_rest_parameter_flag(s) {
            let rest = self.rest_parameter_type(s);
            if self.is_tuple_type(rest) {
                let fixed = self.tuple_fixed_length(rest);
                let variable = usize::from(self.tuple_combined_flags(rest) & ef::VARIABLE == 0);
                return length + fixed - variable;
            }
        }
        length
    }

    /// `getMinArgumentCount`; `flags` are `MinArgumentCountFlags`.
    pub(crate) fn get_min_argument_count(&mut self, s: SignatureId, flags: u32) -> usize {
        let strong_arity_for_untyped_js = flags & 1 != 0;
        let void_is_non_optional = flags & 2 != 0;
        if !void_is_non_optional {
            if let Some(count) = self.signatures[s as usize].resolved_min_argument_count {
                return count as usize;
            }
        }
        let mut min = None;
        if self.has_rest_parameter_flag(s) {
            let rest = self.rest_parameter_type(s);
            if self.is_tuple_type(rest) {
                let element_flags = self.tuple_element_flags(rest);
                let first_optional = element_flags.iter().position(|&f| f & ef::REQUIRED == 0);
                let required = first_optional.unwrap_or_else(|| self.tuple_fixed_length(rest));
                if required > 0 {
                    min = Some(self.signatures[s as usize].parameters.len() - 1 + required);
                }
            }
        }
        let mut min = match min {
            Some(m) => m,
            None => {
                if !strong_arity_for_untyped_js && self.signatures[s as usize].flags & sg::IS_UNTYPED_SIGNATURE_IN_JS_FILE != 0 {
                    return 0;
                }
                self.signatures[s as usize].min_argument_count as usize
            }
        };
        if void_is_non_optional {
            return min;
        }
        let mut i = min;
        while i > 0 {
            i -= 1;
            let t = self.get_type_at_position(s, i);
            let filtered = self.filter_type(t, |c, t| c.flags(t) & tf::VOID != 0);
            if self.flags(filtered) & tf::NEVER != 0 {
                break;
            }
            min = i;
        }
        self.signatures[s as usize].resolved_min_argument_count = Some(min as u32);
        min
    }

    pub(crate) fn has_effective_rest_parameter(&mut self, s: SignatureId) -> bool {
        if self.has_rest_parameter_flag(s) {
            let rest = self.rest_parameter_type(s);
            return !self.is_tuple_type(rest) || self.tuple_combined_flags(rest) & ef::VARIABLE != 0;
        }
        false
    }

    pub(crate) fn get_effective_rest_type(&mut self, s: SignatureId) -> Option<TypeId> {
        if self.has_rest_parameter_flag(s) {
            let rest = self.rest_parameter_type(s);
            if !self.is_tuple_type(rest) {
                return Some(if self.flags(rest) & tf::ANY != 0 { self.any_array_type } else { rest });
            }
            if self.tuple_combined_flags(rest) & ef::VARIABLE != 0 {
                let fixed = self.tuple_fixed_length(rest);
                return Some(self.slice_tuple_type(rest, fixed, 0));
            }
        }
        None
    }

    pub(crate) fn get_non_array_rest_type(&mut self, s: SignatureId) -> Option<TypeId> {
        let rest = self.get_effective_rest_type(s)?;
        (!self.is_array_type(rest) && self.flags(rest) & tf::ANY == 0).then_some(rest)
    }

    pub(crate) fn get_type_at_position(&mut self, s: SignatureId, position: usize) -> TypeId {
        match self.try_get_type_at_position(s, position) {
            Some(t) => t,
            None => self.intrinsics.any,
        }
    }

    pub(crate) fn try_get_type_at_position(&mut self, s: SignatureId, position: usize) -> Option<TypeId> {
        let parameters = self.signatures[s as usize].parameters.clone();
        let rest = self.has_rest_parameter_flag(s);
        let count = parameters.len() - usize::from(rest);
        if position < count {
            return Some(self.get_type_of_parameter(parameters[position]));
        }
        if rest {
            let rest_type = self.get_type_of_symbol(parameters[count]);
            let index = position - count;
            if !self.is_tuple_type(rest_type)
                || self.tuple_combined_flags(rest_type) & ef::VARIABLE != 0
                || index < self.tuple_fixed_length(rest_type)
            {
                let index = self.get_number_literal_type(index as f64);
                return Some(self.get_indexed_access_type(rest_type, index));
            }
        }
        None
    }

    fn get_nameable_declaration_at_position(&mut self, s: SignatureId, position: usize) -> Node {
        let parameters = self.signatures[s as usize].parameters.clone();
        let rest = self.has_rest_parameter_flag(s);
        let count = parameters.len() - usize::from(rest);
        if position < count {
            let declaration = self.symbol(parameters[position]).value_declaration;
            return self.tuple_label_declaration_or_none(declaration);
        }
        let symbol = parameters.get(count).copied().unwrap_or(self.unknown_symbol);
        let rest_type = self.get_type_of_symbol(symbol);
        if self.is_tuple_type(rest_type) {
            let target = self.object(rest_type).target;
            return self
                .object(target)
                .labeled_element_declarations
                .as_ref()
                .and_then(|d| d.get(position - count).copied())
                .unwrap_or(Node::NONE);
        }
        let declaration = self.symbol(symbol).value_declaration;
        self.tuple_label_declaration_or_none(declaration)
    }

    /// `isValidDeclarationForTupleLabel`.
    fn tuple_label_declaration_or_none(&mut self, declaration: Node) -> Node {
        if declaration.is_some()
            && (self.kind(declaration) == k::NAMED_TUPLE_MEMBER
                || self.kind(declaration) == k::PARAMETER
                    && self.child(declaration, F::Name).is_some()
                    && self.kind(self.child(declaration, F::Name)) == k::IDENTIFIER)
        {
            declaration
        } else {
            Node::NONE
        }
    }

    pub(crate) fn get_rest_type_at_position(&mut self, s: SignatureId, position: usize, readonly: bool) -> TypeId {
        let count = self.get_parameter_count(s);
        let min = self.get_min_argument_count(s, 0);
        let rest = self.get_effective_rest_type(s);
        if let Some(rest) = rest {
            if position + 1 >= count {
                return if position + 1 == count {
                    rest
                } else {
                    let number = self.intrinsics.number;
                    let element = self.get_indexed_access_type(rest, number);
                    self.create_array_type(element, false)
                };
            }
        }
        let mut types = Vec::new();
        let mut flags = Vec::new();
        let mut names = Vec::new();
        for i in position..count {
            match rest {
                Some(rest) if i + 1 >= count => {
                    types.push(rest);
                    flags.push(ef::VARIADIC);
                }
                _ => {
                    types.push(self.get_type_at_position(s, i));
                    flags.push(if i < min { ef::REQUIRED } else { ef::OPTIONAL });
                }
            }
            names.push(self.get_nameable_declaration_at_position(s, i));
        }
        self.create_tuple_type(types, Some(flags), readonly, names)
    }

    pub(crate) fn get_rest_or_any_type_at_position(&mut self, s: SignatureId, position: usize) -> TypeId {
        let rest = self.get_rest_type_at_position(s, position, false);
        match self.get_element_type_of_array_type(rest) {
            Some(element) if self.flags(element) & tf::ANY != 0 => self.intrinsics.any,
            _ => rest,
        }
    }

    pub(crate) fn get_parameter_name_at_position(&mut self, s: SignatureId, position: usize) -> Atom {
        let parameters = self.signatures[s as usize].parameters.clone();
        let rest = self.has_rest_parameter_flag(s);
        let count = parameters.len() - usize::from(rest);
        if position < count {
            return self.symbol(parameters[position]).name;
        }
        let symbol = parameters.get(count).copied().unwrap_or(self.unknown_symbol);
        let rest_type = self.get_type_of_symbol(symbol);
        if self.is_tuple_type(rest_type) {
            let index = position - count;
            let target = self.object(rest_type).target;
            let declaration = self
                .object(target)
                .labeled_element_declarations
                .as_ref()
                .and_then(|d| d.get(index).copied())
                .unwrap_or(Node::NONE);
            let flags = self.tuple_element_flags(rest_type).get(index).copied().unwrap_or(ef::REQUIRED);
            return self.get_tuple_element_label(declaration, index, flags, symbol);
        }
        self.symbol(symbol).name
    }

    fn get_tuple_element_label(&mut self, declaration: Node, index: usize, flags: u32, rest: SymbolId) -> Atom {
        if declaration.is_none() {
            let value = self.symbol(rest).value_declaration;
            if value.is_some() && self.kind(value) == k::PARAMETER {
                return self.get_tuple_element_label_from_binding_element(value, index, flags);
            }
            let name = self.atom_text(self.symbol(rest).name);
            return self.atom(&format!("{name}_{index}"));
        }
        let name = self.child(declaration, F::Name);
        self.text(name)
    }

    fn get_tuple_element_label_from_binding_element(&mut self, node: Node, index: usize, flags: u32) -> Atom {
        let name = self.child(node, F::Name);
        let dot_dot_dot = self.child(node, F::DotDotDotToken).is_some();
        match self.kind(name) {
            k::IDENTIFIER => {
                let text = self.text(name);
                if dot_dot_dot {
                    if flags & ef::VARIABLE != 0 {
                        return text;
                    }
                    let s = self.atom_text(text);
                    return self.atom(&format!("{s}_{index}"));
                }
                if flags & ef::FIXED != 0 {
                    return text;
                }
                let s = self.atom_text(text);
                return self.atom(&format!("{s}_n"));
            }
            k::ARRAY_BINDING_PATTERN if dot_dot_dot => {
                let elements = self.elements(name, F::Elements);
                let last = elements.last().copied().filter(|&e| self.kind(e) == k::BINDING_ELEMENT);
                let rest = last.filter(|&e| self.child(e, F::DotDotDotToken).is_some());
                let element_count = elements.len() - usize::from(rest.is_some());
                if index < element_count {
                    let element = elements[index];
                    if self.kind(element) == k::BINDING_ELEMENT {
                        return self.get_tuple_element_label_from_binding_element(element, index, flags);
                    }
                } else if let Some(rest) = rest {
                    return self.get_tuple_element_label_from_binding_element(rest, index - element_count, flags);
                }
            }
            _ => {}
        }
        self.atom(&format!("arg_{index}"))
    }

    pub(crate) fn get_this_type_of_signature(&mut self, s: SignatureId) -> Option<TypeId> {
        let this = self.signatures[s as usize].this_parameter;
        (this != 0).then(|| self.get_type_of_symbol(this))
    }

    pub(crate) fn get_type_predicate_of_signature(&mut self, s: SignatureId) -> Option<Rc<TypePredicate>> {
        if let Some(resolved) = &self.signatures[s as usize].resolved_type_predicate {
            return resolved.clone();
        }
        let signature = self.signatures[s as usize].clone();
        let predicate = if signature.target != 0 {
            let target = self.get_type_predicate_of_signature(signature.target);
            target.map(|p| {
                let t = p.type_.map(|t| self.instantiate_type(t, signature.mapper));
                Rc::new(TypePredicate { type_: t, ..(*p).clone() })
            })
        } else if let Some(composite) = signature.composite_signatures.clone() {
            self.get_union_or_intersection_type_predicate(&composite, signature.composite_is_union)
        } else {
            let declaration = signature.declaration;
            let type_node = if declaration.is_some() {
                self.get_effective_return_type_node(declaration)
            } else {
                Node::NONE
            };
            if type_node.is_some() {
                if self.kind(type_node) == k::TYPE_PREDICATE {
                    Some(Rc::new(self.create_type_predicate_from_node(type_node, s)))
                } else {
                    None
                }
            } else if declaration.is_some()
                && rustaco_ts_syntax::utilities::is_function_like_declaration_kind(self.kind(declaration))
                && signature.resolved_return_type.map_or(true, |t| self.flags(t) & tf::BOOLEAN != 0)
                && self.get_parameter_count(s) > 0
            {
                self.signatures[s as usize].resolved_type_predicate = Some(None);
                self.get_type_predicate_from_body(declaration)
            } else {
                None
            }
        };
        self.signatures[s as usize].resolved_type_predicate = Some(predicate.clone());
        predicate
    }

    fn create_type_predicate_from_node(&mut self, node: Node, s: SignatureId) -> TypePredicate {
        let name = self.child(node, F::ParameterName);
        let type_node = self.type_node(node);
        let t = type_node.is_some().then(|| self.get_type_from_type_node(type_node));
        let asserts = self.child(node, F::AssertsModifier).is_some();
        if self.kind(name) == k::THIS_TYPE {
            let kind = if asserts { tp::ASSERTS_THIS } else { tp::THIS };
            TypePredicate { kind, parameter_name: self.names.empty, parameter_index: -1, type_: t }
        } else {
            let text = self.text(name);
            let parameters = self.signatures[s as usize].parameters.clone();
            let index = parameters.iter().position(|&p| self.symbol(p).name == text).map_or(-1, |i| i as i32);
            let kind = if asserts { tp::ASSERTS_IDENTIFIER } else { tp::IDENTIFIER };
            TypePredicate { kind, parameter_name: text, parameter_index: index, type_: t }
        }
    }

    fn get_union_or_intersection_type_predicate(
        &mut self,
        signatures: &[SignatureId],
        is_union: bool,
    ) -> Option<Rc<TypePredicate>> {
        let mut last: Option<Rc<TypePredicate>> = None;
        let mut types = Vec::new();
        for &signature in signatures {
            match self.get_type_predicate_of_signature(signature) {
                Some(p) => {
                    if p.kind != tp::THIS && p.kind != tp::IDENTIFIER
                        || last.as_ref().is_some_and(|l| l.kind != p.kind || l.parameter_index != p.parameter_index)
                    {
                        return None;
                    }
                    types.extend(p.type_);
                    last = Some(p);
                }
                None => {
                    let returned = is_union.then(|| self.get_return_type_of_signature(signature));
                    if returned != Some(self.intrinsics.false_) && returned != Some(self.intrinsics.regular_false) {
                        return None;
                    }
                }
            }
        }
        let last = last?;
        let composite = if is_union {
            self.get_union_type_ex(&types, union_reduction::LITERAL, 0, None, 0)
        } else {
            self.get_intersection_type(&types)
        };
        Some(Rc::new(TypePredicate { type_: Some(composite), ..(*last).clone() }))
    }

    pub(crate) fn is_resolving_return_type_of_signature(&mut self, s: SignatureId) -> bool {
        if let Some(composite) = self.signatures[s as usize].composite_signatures.clone() {
            if composite.iter().any(|&c| self.is_resolving_return_type_of_signature(c)) {
                return true;
            }
        }
        self.signatures[s as usize].resolved_return_type.is_none()
            && self.find_resolution_cycle_start_index(Target::Signature(s), Resolving::ResolvedReturnType).is_some()
    }

    pub(crate) fn get_erased_signature(&mut self, s: SignatureId) -> SignatureId {
        let Some(parameters) = self.signatures[s as usize].type_parameters.clone() else {
            return s;
        };
        let cached = self.signatures[s as usize].erased_signature_cache;
        if cached != 0 {
            return cached;
        }
        let eraser = self.create_type_mapper(parameters, None);
        let erased = self.instantiate_signature(s, eraser, true);
        self.signatures[s as usize].erased_signature_cache = erased;
        erased
    }

    pub(crate) fn get_canonical_signature(&mut self, s: SignatureId) -> SignatureId {
        let Some(parameters) = self.signatures[s as usize].type_parameters.clone() else {
            return s;
        };
        let cached = self.signatures[s as usize].canonical_signature_cache;
        if cached != 0 {
            return cached;
        }
        let arguments: Vec<TypeId> = parameters
            .iter()
            .map(|&p| {
                let target = self.type_parameter(p).target;
                if target != 0 && self.get_constraint_of_type_parameter(target).is_none() {
                    target
                } else {
                    p
                }
            })
            .collect();
        let declaration = self.signatures[s as usize].declaration;
        let js = declaration.is_some() && self.is_in_js_file(declaration);
        let canonical = self.get_signature_instantiation(s, arguments, js);
        self.signatures[s as usize].canonical_signature_cache = canonical;
        canonical
    }

    pub(crate) fn get_signature_instantiation(
        &mut self,
        s: SignatureId,
        type_arguments: Vec<TypeId>,
        is_javascript: bool,
    ) -> SignatureId {
        let parameters = self.signatures[s as usize].type_parameters.clone().unwrap_or_else(empty_list);
        let min = self.get_min_type_argument_count(&parameters);
        let filled = self.fill_missing_type_arguments(Some(type_arguments), &parameters, min, is_javascript);
        let id = Self::type_list_id(&filled);
        if let Some(&existing) = self.signatures[s as usize].instantiations.as_ref().and_then(|m| m.get(&id)) {
            return existing;
        }
        let sources: Vec<TypeId> = parameters
            .iter()
            .map(|&p| {
                let mapper = self.type_parameter(p).mapper;
                if mapper != 0 {
                    self.instantiate_type(p, mapper)
                } else {
                    p
                }
            })
            .collect();
        let mapper = self.create_type_mapper(sources.into(), Some(filled.into()));
        let instantiation = self.instantiate_signature(s, mapper, true);
        self.signatures[s as usize].instantiations.get_or_insert_with(Default::default).insert(id, instantiation);
        instantiation
    }

    pub(crate) fn get_single_signature(&mut self, t: TypeId, construct: bool, allow_members: bool) -> Option<SignatureId> {
        if self.flags(t) & tf::OBJECT != 0 {
            let resolved = self.resolve_structured_type_members(t);
            if allow_members || resolved.properties.is_empty() && resolved.index_infos.is_empty() {
                if !construct && resolved.call_signatures.len() == 1 && resolved.construct_signatures.is_empty() {
                    return Some(resolved.call_signatures[0]);
                }
                if construct && resolved.construct_signatures.len() == 1 && resolved.call_signatures.is_empty() {
                    return Some(resolved.construct_signatures[0]);
                }
            }
        }
        None
    }

    pub(crate) fn get_single_call_signature(&mut self, t: TypeId) -> Option<SignatureId> {
        self.get_single_signature(t, false, false)
    }

    pub(crate) fn is_instantiated_generic_parameter(&mut self, s: SignatureId, position: usize) -> bool {
        let target = self.signatures[s as usize].target;
        if target == 0 {
            return false;
        }
        match self.try_get_type_at_position(target, position) {
            Some(t) => self.is_generic_type(t),
            None => false,
        }
    }

    pub(crate) fn is_top_signature(&mut self, s: SignatureId) -> bool {
        let signature = &self.signatures[s as usize];
        if signature.type_parameters.is_some() || signature.parameters.len() != 1 || !self.has_rest_parameter_flag(s) {
            return false;
        }
        let this = signature.this_parameter;
        let parameter = signature.parameters[0];
        if this != 0 {
            let this_type = self.get_type_of_parameter(this);
            if self.flags(this_type) & tf::ANY == 0 {
                return false;
            }
        }
        let parameter_type = self.get_type_of_parameter(parameter);
        let rest = if self.is_array_type(parameter_type) {
            self.get_type_arguments(parameter_type)[0]
        } else {
            parameter_type
        };
        if self.flags(rest) & (tf::ANY | tf::NEVER) == 0 {
            return false;
        }
        let returned = self.get_return_type_of_signature(s);
        self.flags(returned) & tf::ANY_OR_UNKNOWN != 0
    }

    pub(crate) fn has_type_facts_undefined_or_null(&mut self, t: TypeId) -> u32 {
        self.get_type_facts(t, type_facts::IS_UNDEFINED_OR_NULL)
    }
}
