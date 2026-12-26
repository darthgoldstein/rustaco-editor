//! Type argument inference: inference contexts, their mappers and `inferTypes`.

use std::collections::HashMap;

use super::data::*;
use rustaco_ts_syntax::schema::F;
use crate::generated::flags::{check_flags as cf, element_flags as ef};
use super::relations::Relation;
use super::Checker;
use crate::generated::flags::{
    context_flags, inference_flags as iflags, inference_priority as ip, object_flags as of,
    signature_flags as sg, symbol_flags as sf, type_flags as tf, union_reduction, variance_flags as vf,
};

#[derive(Clone)]
pub(crate) struct InferenceInfo {
    pub type_parameter: TypeId,
    pub candidates: Option<Vec<TypeId>>,
    pub contra_candidates: Option<Vec<TypeId>>,
    pub inferred_type: TypeId,
    pub priority: Option<u32>,
    pub top_level: bool,
    pub is_fixed: bool,
    pub implied_arity: Option<usize>,
}

impl InferenceInfo {
    fn new(type_parameter: TypeId) -> Self {
        InferenceInfo {
            type_parameter,
            candidates: None,
            contra_candidates: None,
            inferred_type: 0,
            priority: None,
            top_level: true,
            is_fixed: false,
            implied_arity: None,
        }
    }

    fn has_candidates(&self) -> bool {
        self.candidates.is_some() || self.contra_candidates.is_some()
    }
}

pub(crate) struct InferenceContext {
    pub inferences: Vec<InferenceInfo>,
    /// 0 where the inference is not for a signature.
    pub signature: SignatureId,
    pub flags: u32,
    /// The relation that constraints are checked with.
    pub compare: Relation,
    pub mapper: MapperId,
    pub non_fixing_mapper: MapperId,
    pub return_mapper: MapperId,
    pub outer_return_mapper: MapperId,
    pub intra_expression_sites: Vec<(Node, TypeId)>,
}

impl InferenceContext {
    pub(crate) fn none() -> Self {
        InferenceContext {
            inferences: Vec::new(),
            signature: 0,
            flags: 0,
            compare: Relation::Assignable,
            mapper: 0,
            non_fixing_mapper: 0,
            return_mapper: 0,
            outer_return_mapper: 0,
            intra_expression_sites: Vec::new(),
        }
    }
}

/// The state of one `inferTypes` call.
struct Inferring {
    context: u32,
    original_target: TypeId,
    priority: u32,
    contravariant: bool,
    bivariant: bool,
    propagation_type: TypeId,
    inference_priority: i64,
    visited: HashMap<(TypeId, TypeId), i64>,
    source_stack: Vec<TypeId>,
    target_stack: Vec<TypeId>,
    expanding_flags: u32,
}

const MAX_PRIORITY: i64 = ip::MAX_VALUE as i64;
const CIRCULARITY: i64 = -1;

impl<'p> Checker<'p> {
    // Contexts.

    pub(crate) fn create_inference_context(
        &mut self,
        type_parameters: &[TypeId],
        signature: SignatureId,
        flags: u32,
        compare: Relation,
    ) -> u32 {
        let inferences = type_parameters.iter().map(|&t| InferenceInfo::new(t)).collect();
        self.create_inference_context_worker(inferences, signature, flags, compare)
    }

    fn create_inference_context_worker(
        &mut self,
        inferences: Vec<InferenceInfo>,
        signature: SignatureId,
        flags: u32,
        compare: Relation,
    ) -> u32 {
        let id = self.inference_contexts.len() as u32;
        let mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::Fixing(id)));
        let non_fixing_mapper = self.create_mapper(TypeMapper::Function(FunctionMapper::NonFixing(id)));
        self.inference_contexts.push(InferenceContext {
            inferences,
            signature,
            flags,
            compare,
            mapper,
            non_fixing_mapper,
            return_mapper: 0,
            outer_return_mapper: 0,
            intra_expression_sites: Vec::new(),
        });
        id
    }

    /// Context 0 stands for none.
    pub(crate) fn clone_inference_context(&mut self, context: u32, extra_flags: u32) -> u32 {
        if context == 0 {
            return 0;
        }
        let c = &self.inference_contexts[context as usize];
        let (inferences, signature, flags, compare) = (c.inferences.clone(), c.signature, c.flags, c.compare);
        self.create_inference_context_worker(inferences, signature, flags | extra_flags, compare)
    }

    pub(crate) fn clone_inferred_part_of_context(&mut self, context: u32) -> u32 {
        let c = &self.inference_contexts[context as usize];
        let inferences: Vec<InferenceInfo> =
            c.inferences.iter().filter(|i| i.has_candidates()).cloned().collect();
        if inferences.is_empty() {
            return 0;
        }
        let (signature, flags, compare) = (c.signature, c.flags, c.compare);
        self.create_inference_context_worker(inferences, signature, flags, compare)
    }

    pub(crate) fn mapper_of_context(&self, context: u32) -> MapperId {
        if context == 0 {
            0
        } else {
            self.inference_contexts[context as usize].mapper
        }
    }

    pub(crate) fn apply_fixing_mapper(&mut self, context: u32, t: TypeId, fix: bool) -> TypeId {
        let found =
            self.inference_contexts[context as usize].inferences.iter().position(|i| i.type_parameter == t);
        let Some(index) = found else { return t };
        if fix && !self.inference_contexts[context as usize].inferences[index].is_fixed {
            self.infer_from_intra_expression_sites(context);
            self.clear_cached_inferences(context);
            self.inference_contexts[context as usize].inferences[index].is_fixed = true;
        }
        self.get_inferred_type(context, index)
    }

    fn clear_cached_inferences(&mut self, context: u32) {
        for inference in &mut self.inference_contexts[context as usize].inferences {
            if !inference.is_fixed {
                inference.inferred_type = 0;
            }
        }
    }

    pub(crate) fn add_intra_expression_inference_site(&mut self, context: u32, node: Node, t: TypeId) {
        self.inference_contexts[context as usize].intra_expression_sites.push((node, t));
    }

    fn infer_from_intra_expression_sites(&mut self, context: u32) {
        let sites = std::mem::take(&mut self.inference_contexts[context as usize].intra_expression_sites);
        for (node, t) in sites {
            let contextual = if self.kind(node) == rustaco_ts_syntax::kind::METHOD_DECLARATION {
                self.get_contextual_type_for_object_literal_element(node, context_flags::NO_CONSTRAINTS)
            } else {
                self.get_contextual_type(node, context_flags::NO_CONSTRAINTS)
            };
            if let Some(contextual) = contextual {
                self.infer_types(context, t, contextual, ip::NONE, false);
            }
        }
    }

    pub(crate) fn push_inference_context(&mut self, node: Node, context: u32) {
        self.inference_context_stack.push((node, context));
    }

    pub(crate) fn pop_inference_context(&mut self) {
        self.inference_context_stack.pop();
    }

    /// The context of the inference covering `node`, or 0.
    pub(crate) fn get_inference_context(&self, node: Node) -> u32 {
        for &(ancestor, context) in self.inference_context_stack.iter().rev() {
            let mut current = node;
            while current.is_some() {
                if current == ancestor {
                    return context;
                }
                current = self.parent(current);
            }
        }
        0
    }

    pub(crate) fn context_has_inference_candidates_or_default(&mut self, context: u32) -> bool {
        let parameters: Vec<(TypeId, bool)> = self.inference_contexts[context as usize]
            .inferences
            .iter()
            .map(|i| (i.type_parameter, i.has_candidates()))
            .collect();
        parameters.into_iter().any(|(t, has)| has || self.get_default_from_type_parameter(t) != 0)
    }

    pub(crate) fn context_has_inference_candidates(&self, context: u32) -> bool {
        self.inference_contexts[context as usize].inferences.iter().any(InferenceInfo::has_candidates)
    }

    pub(crate) fn create_outer_return_mapper(&mut self, context: u32) -> MapperId {
        let c = &self.inference_contexts[context as usize];
        if c.outer_return_mapper != 0 {
            return c.outer_return_mapper;
        }
        let return_mapper = c.return_mapper;
        let clone = self.clone_inference_context(context, 0);
        let mapper = self.mapper_of_context(clone);
        let merged = self.merge_type_mappers(return_mapper, mapper);
        self.inference_contexts[context as usize].outer_return_mapper = merged;
        merged
    }

    fn create_backreference_mapper(&mut self, context: u32, index: usize) -> MapperId {
        let forward: Vec<TypeId> = self.inference_contexts[context as usize].inferences[index..]
            .iter()
            .map(|i| i.type_parameter)
            .collect();
        let targets = vec![self.intrinsics.unknown; forward.len()];
        self.create_type_mapper(forward.into(), Some(targets.into()))
    }

    pub(crate) fn instantiate_signature_in_context_of(
        &mut self,
        signature: SignatureId,
        contextual: SignatureId,
    ) -> SignatureId {
        self.instantiate_signature_in_context_of_ex(signature, contextual, 0, Relation::Assignable)
    }

    pub(crate) fn instantiate_signature_in_context_of_ex(
        &mut self,
        signature: SignatureId,
        contextual: SignatureId,
        inference_context: u32,
        compare: Relation,
    ) -> SignatureId {
        let type_parameters = self.get_type_parameters_for_mapper(signature);
        let context = self.create_inference_context(&type_parameters, signature, 0, compare);
        let rest = self.get_effective_rest_type(contextual);
        let mapper = if inference_context == 0 {
            0
        } else if rest.is_some_and(|t| self.flags(t) & tf::TYPE_PARAMETER != 0) {
            self.inference_contexts[inference_context as usize].non_fixing_mapper
        } else {
            self.inference_contexts[inference_context as usize].mapper
        };
        let source =
            if mapper != 0 { self.instantiate_signature(contextual, mapper, false) } else { contextual };
        for (s, t) in self.parameter_type_pairs(source, signature) {
            self.infer_types(context, s, t, ip::NONE, false);
        }
        if inference_context == 0 {
            if let Some((s, t)) = self.return_type_pair(contextual, signature) {
                self.infer_types(context, s, t, ip::RETURN_TYPE, false);
            }
        }
        let arguments = self.get_inferred_types(context);
        self.get_signature_instantiation(signature, arguments, false)
    }

    pub(crate) fn get_return_type_of_single_non_generic_call_signature(&mut self, t: TypeId) -> Option<TypeId> {
        let signature = self.get_single_call_signature(t)?;
        if self.signatures[signature as usize].type_parameters.is_some() {
            return None;
        }
        Some(self.get_return_type_of_signature(signature))
    }

    fn get_type_parameters_for_mapper(&mut self, signature: SignatureId) -> Vec<TypeId> {
        let parameters = self.signatures[signature as usize].type_parameters.clone();
        parameters.map(|p| p.to_vec()).unwrap_or_default()
    }

    /// The pairs `applyToParameterTypes` calls back with.
    fn parameter_type_pairs(&mut self, source: SignatureId, target: SignatureId) -> Vec<(TypeId, TypeId)> {
        let mut pairs = Vec::new();
        let source_count = self.get_parameter_count(source);
        let target_count = self.get_parameter_count(target);
        let source_rest = self.get_effective_rest_type(source);
        let target_rest = self.get_effective_rest_type(target);
        let target_non_rest = if target_rest.is_some() { target_count - 1 } else { target_count };
        let count = if source_rest.is_some() { target_non_rest } else { source_count.min(target_non_rest) };
        if let Some(source_this) = self.get_this_type_of_signature(source) {
            if let Some(target_this) = self.get_this_type_of_signature(target) {
                pairs.push((source_this, target_this));
            }
        }
        for i in 0..count {
            let s = self.get_type_at_position(source, i);
            let t = self.get_type_at_position(target, i);
            pairs.push((s, t));
        }
        if let Some(target_rest) = target_rest {
            let readonly = self.is_const_type_variable(target_rest, 0)
                && !self.some_type(target_rest, |c, t| c.is_mutable_array_like_type(t));
            let s = self.get_rest_type_at_position(source, count, readonly);
            pairs.push((s, target_rest));
        }
        pairs
    }

    /// The pair `applyToReturnTypes` calls back with.
    fn return_type_pair(&mut self, source: SignatureId, target: SignatureId) -> Option<(TypeId, TypeId)> {
        if let Some(target_predicate) = self.get_type_predicate_of_signature(target) {
            if let Some(source_predicate) = self.get_type_predicate_of_signature(source) {
                if source_predicate.kind == target_predicate.kind
                    && source_predicate.parameter_index == target_predicate.parameter_index
                {
                    if let (Some(s), Some(t)) = (source_predicate.type_, target_predicate.type_) {
                        return Some((s, t));
                    }
                }
            }
        }
        let target_return = self.get_return_type_of_signature(target);
        if self.could_contain_type_variables(target_return) {
            let source_return = self.get_return_type_of_signature(source);
            return Some((source_return, target_return));
        }
        None
    }

    fn get_base_signature(&mut self, signature: SignatureId) -> SignatureId {
        let Some(type_parameters) = self.signatures[signature as usize].type_parameters.clone() else {
            return signature;
        };
        let cached = self.signatures[signature as usize].base_signature_cache;
        if cached != 0 {
            return cached;
        }
        let eraser = self.create_type_mapper(type_parameters.clone(), None);
        let unknown = self.intrinsics.unknown;
        let constraints: Vec<TypeId> = type_parameters
            .iter()
            .map(|&t| self.get_constraint_of_type_parameter(t).unwrap_or(unknown))
            .collect();
        let mapper = self.create_type_mapper(type_parameters.clone(), Some(constraints.into()));
        let mut base: Vec<TypeId> = type_parameters.iter().map(|&t| self.instantiate_type(t, mapper)).collect();
        for _ in 0..type_parameters.len().saturating_sub(1) {
            base = self.instantiate_types(&base, mapper);
        }
        let base = self.instantiate_types(&base, eraser);
        let mapper = self.create_type_mapper(type_parameters, Some(base.into()));
        let result = self.instantiate_signature(signature, mapper, true);
        self.signatures[signature as usize].base_signature_cache = result;
        result
    }

    // Inferred types.

    pub(crate) fn get_inferred_types(&mut self, context: u32) -> Vec<TypeId> {
        let count = self.inference_contexts[context as usize].inferences.len();
        (0..count).map(|i| self.get_inferred_type(context, i)).collect()
    }

    pub(crate) fn get_inferred_type(&mut self, context: u32, index: usize) -> TypeId {
        let inference = self.inference_contexts[context as usize].inferences[index].clone();
        if inference.inferred_type != 0 {
            return inference.inferred_type;
        }
        let signature = self.inference_contexts[context as usize].signature;
        let context_flags_ = self.inference_contexts[context as usize].flags;
        let mut inferred = 0;
        let mut fallback = 0;
        if signature != 0 {
            let covariant = if inference.candidates.is_some() {
                self.get_covariant_inference(&inference, signature)
            } else {
                0
            };
            let contravariant = if inference.contra_candidates.is_some() {
                self.get_contravariant_inference(&inference)
            } else {
                0
            };
            if covariant != 0 || contravariant != 0 {
                let prefer_covariant = covariant != 0
                    && (contravariant == 0
                        || self.flags(covariant) & (tf::NEVER | tf::ANY) == 0
                            && inference.contra_candidates.as_ref().is_some_and(|c| {
                                c.iter().any(|&t| self.is_type_assignable_to(covariant, t))
                            })
                            && self.other_candidates_accept(context, index, covariant));
                inferred = if prefer_covariant { covariant } else { contravariant };
                fallback = if prefer_covariant { contravariant } else { covariant };
            } else if context_flags_ & iflags::NO_DEFAULT != 0 {
                inferred = self.intrinsics.silent_never;
            } else {
                let default = self.get_default_from_type_parameter(inference.type_parameter);
                if default != 0 {
                    let backreference = self.create_backreference_mapper(context, index);
                    let non_fixing = self.inference_contexts[context as usize].non_fixing_mapper;
                    let mapper = self.merge_type_mappers(backreference, non_fixing);
                    inferred = self.instantiate_type(default, mapper);
                }
            }
        } else {
            inferred = self.get_type_from_inference(&inference);
        }
        let result = if inferred != 0 {
            inferred
        } else if context_flags_ & iflags::ANY_DEFAULT != 0 {
            self.intrinsics.any
        } else {
            self.intrinsics.unknown
        };
        self.inference_contexts[context as usize].inferences[index].inferred_type = result;
        if let Some(constraint) = self.get_constraint_of_type_parameter(inference.type_parameter) {
            let non_fixing = self.inference_contexts[context as usize].non_fixing_mapper;
            let compare = self.inference_contexts[context as usize].compare;
            let instantiated = self.instantiate_type(constraint, non_fixing);
            let satisfies = inferred != 0 && {
                let target = self.get_type_with_this_argument(instantiated, inferred, false);
                self.is_type_related_to(inferred, target, compare)
            };
            if !satisfies {
                let use_fallback = fallback != 0 && {
                    let target = self.get_type_with_this_argument(instantiated, fallback, false);
                    self.is_type_related_to(fallback, target, compare)
                };
                self.inference_contexts[context as usize].inferences[index].inferred_type =
                    if use_fallback { fallback } else { instantiated };
            }
        }
        self.clear_active_mapper_caches();
        self.inference_contexts[context as usize].inferences[index].inferred_type
    }

    fn other_candidates_accept(&mut self, context: u32, index: usize, covariant: TypeId) -> bool {
        let inferences = self.inference_contexts[context as usize].inferences.clone();
        let parameter = inferences[index].type_parameter;
        for (i, other) in inferences.iter().enumerate() {
            let independent =
                i != index && self.get_constraint_of_type_parameter(other.type_parameter) != Some(parameter);
            let accepted = independent
                || other
                    .candidates
                    .as_ref()
                    .is_none_or(|c| c.iter().all(|&t| self.is_type_assignable_to(t, covariant)));
            if !accepted {
                return false;
            }
        }
        true
    }

    pub(crate) fn clear_active_mapper_caches(&mut self) {
        for (_, cache) in &mut self.active_mappers {
            cache.clear();
        }
    }

    fn get_type_from_inference(&mut self, inference: &InferenceInfo) -> TypeId {
        if let Some(candidates) = &inference.candidates {
            self.get_union_type_ex(candidates, union_reduction::SUBTYPE, 0, None, 0)
        } else if let Some(contra) = &inference.contra_candidates {
            self.get_intersection_type(contra)
        } else {
            0
        }
    }

    fn get_contravariant_inference(&mut self, inference: &InferenceInfo) -> TypeId {
        let candidates = inference.contra_candidates.clone().unwrap_or_default();
        if inference.priority.unwrap_or(0) & ip::PRIORITY_IMPLIES_COMBINATION != 0 {
            self.get_intersection_type(&candidates)
        } else {
            let mut s = candidates[0];
            for &t in &candidates[1..] {
                if self.is_type_subtype_of(t, s) {
                    s = t;
                }
            }
            s
        }
    }

    fn has_primitive_constraint(&mut self, type_parameter: TypeId) -> bool {
        let Some(mut constraint) = self.get_constraint_of_type_parameter(type_parameter) else {
            return false;
        };
        if self.flags(constraint) & tf::CONDITIONAL != 0 {
            constraint = self.get_default_constraint_of_conditional_type(constraint);
        }
        self.maybe_type_of_kind(constraint, tf::PRIMITIVE | tf::INDEX | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING)
    }

    fn get_covariant_inference(&mut self, inference: &InferenceInfo, signature: SignatureId) -> TypeId {
        let mut candidates = inference.candidates.clone().unwrap_or_default();
        if candidates.len() > 1 {
            let literals: Vec<TypeId> =
                candidates.iter().copied().filter(|&t| self.is_object_or_array_literal_type(t)).collect();
            if !literals.is_empty() {
                let union = self.get_union_type_ex(&literals, union_reduction::SUBTYPE, 0, None, 0);
                candidates.retain(|&t| !self.is_object_or_array_literal_type(t));
                candidates.push(union);
            }
        }
        let primitive = self.has_primitive_constraint(inference.type_parameter)
            || self.is_const_type_variable(inference.type_parameter, 0);
        let widen = !primitive
            && inference.top_level
            && (inference.is_fixed
                || !self.is_type_parameter_at_top_level_in_return_type(signature, inference.type_parameter));
        let base: Vec<TypeId> = candidates
            .into_iter()
            .map(|t| {
                if primitive {
                    self.get_regular_type_of_literal_type(t)
                } else if widen {
                    self.get_widened_literal_type(t)
                } else {
                    t
                }
            })
            .collect();
        let unwidened = if inference.priority.unwrap_or(0) & ip::PRIORITY_IMPLIES_COMBINATION != 0 {
            self.get_union_type_ex(&base, union_reduction::SUBTYPE, 0, None, 0)
        } else {
            self.get_common_supertype(&base)
        };
        self.get_widened_type(unwidened)
    }

    fn combined_type_flags(&self, types: &[TypeId]) -> u32 {
        types.iter().fold(0, |flags, &t| {
            flags
                | if self.flags(t) & tf::UNION != 0 {
                    self.combined_type_flags(&self.types_of(t))
                } else {
                    self.flags(t)
                }
        })
    }

    pub(crate) fn get_common_supertype(&mut self, types: &[TypeId]) -> TypeId {
        if types.len() == 1 {
            return types[0];
        }
        let primary: Vec<TypeId> = if self.program.options.strict_null_checks() {
            types.iter().map(|&t| self.filter_type(t, |c, u| c.flags(u) & tf::NULLABLE == 0)).collect()
        } else {
            types.to_vec()
        };
        let mut same_base = true;
        let mut common_base = 0;
        for &t in &primary {
            if self.flags(t) & tf::NEVER == 0 {
                let base = self.get_base_type_of_literal_type(t);
                if common_base == 0 {
                    common_base = base;
                }
                if base == t || base != common_base {
                    same_base = false;
                    break;
                }
            }
        }
        let result = if same_base {
            self.get_union_type(&primary)
        } else {
            self.get_single_common_supertype(&primary)
        };
        if primary == types {
            return result;
        }
        let flags = self.combined_type_flags(types) & tf::NULLABLE;
        let missing = flags & !self.flags(result) & (tf::UNDEFINED | tf::NULL);
        let (undefined, null) = (self.intrinsics.undefined, self.intrinsics.null);
        if missing == 0 {
            result
        } else if missing == tf::UNDEFINED {
            self.get_union_type(&[result, undefined])
        } else if missing == tf::NULL {
            self.get_union_type(&[result, null])
        } else {
            self.get_union_type(&[result, undefined, null])
        }
    }

    fn get_single_common_supertype(&mut self, types: &[TypeId]) -> TypeId {
        let mut candidate = types[0];
        for &t in &types[1..] {
            if self.is_type_strict_subtype_of(candidate, t) {
                candidate = t;
            }
        }
        if types.iter().all(|&t| t == candidate || self.is_type_strict_subtype_of(t, candidate)) {
            return candidate;
        }
        let mut s = types[0];
        for &t in &types[1..] {
            if self.is_type_subtype_of(s, t) {
                s = t;
            }
        }
        s
    }

    fn is_type_parameter_at_top_level(&mut self, t: TypeId, parameter: TypeId, depth: u32) -> bool {
        if t == parameter {
            return true;
        }
        let flags = self.flags(t);
        if flags & (tf::UNION | tf::INTERSECTION) != 0 {
            for part in self.types_of(t) {
                if self.is_type_parameter_at_top_level(part, parameter, depth) {
                    return true;
                }
            }
        }
        depth < 3 && flags & tf::CONDITIONAL != 0 && {
            let true_type = self.get_true_type_from_conditional_type(t);
            self.is_type_parameter_at_top_level(true_type, parameter, depth + 1) || {
                let false_type = self.get_false_type_from_conditional_type(t);
                self.is_type_parameter_at_top_level(false_type, parameter, depth + 1)
            }
        }
    }

    fn is_type_parameter_at_top_level_in_return_type(&mut self, signature: SignatureId, parameter: TypeId) -> bool {
        if let Some(predicate) = self.get_type_predicate_of_signature(signature) {
            predicate.type_.is_some_and(|t| self.is_type_parameter_at_top_level(t, parameter, 0))
        } else {
            let t = self.get_return_type_of_signature(signature);
            self.is_type_parameter_at_top_level(t, parameter, 0)
        }
    }

    // inferTypes.

    pub(crate) fn infer_types(
        &mut self,
        context: u32,
        source: TypeId,
        target: TypeId,
        priority: u32,
        contravariant: bool,
    ) {
        let mut state = Inferring {
            context,
            original_target: target,
            priority,
            contravariant,
            bivariant: false,
            propagation_type: 0,
            inference_priority: MAX_PRIORITY,
            visited: HashMap::new(),
            source_stack: Vec::new(),
            target_stack: Vec::new(),
            expanding_flags: 0,
        };
        self.infer_from_types(&mut state, source, target);
    }

    fn inference_index(&self, state: &Inferring, t: TypeId) -> Option<usize> {
        if self.flags(t) & tf::TYPE_VARIABLE == 0 {
            return None;
        }
        self.inference_contexts[state.context as usize].inferences.iter().position(|i| i.type_parameter == t)
    }

    pub(crate) fn get_actual_type_variable(&mut self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::Substitution { base_type, .. } => self.get_actual_type_variable(base_type),
            TypeData::IndexedAccess { object_type, index_type, .. }
                if (self.flags(object_type) | self.flags(index_type)) & tf::SUBSTITUTION != 0 =>
            {
                let object = self.get_actual_type_variable(object_type);
                let index = self.get_actual_type_variable(index_type);
                self.get_indexed_access_type(object, index)
            }
            _ => t,
        }
    }

    fn infer_from_types(&mut self, state: &mut Inferring, mut source: TypeId, mut target: TypeId) {
        if !self.could_contain_type_variables(target) || self.is_no_infer_type(target) {
            return;
        }
        if source == self.intrinsics.wildcard || source == self.intrinsics.blocked_string {
            let save = state.propagation_type;
            state.propagation_type = source;
            self.infer_from_types(state, target, target);
            state.propagation_type = save;
            return;
        }
        let source_alias = self.ty(source).alias.clone();
        let target_alias = self.ty(target).alias.clone();
        if let (Some(sa), Some(ta)) = (&source_alias, &target_alias) {
            if sa.symbol == ta.symbol {
                if let Some(source_arguments) = sa.type_arguments.clone() {
                    let symbol = sa.symbol;
                    let parameters = self.links(symbol).type_parameters.clone().unwrap_or_else(empty_list);
                    let min = self.get_min_type_argument_count(&parameters);
                    let sources =
                        self.fill_missing_type_arguments(Some(source_arguments.to_vec()), &parameters, min, false);
                    let targets = self.fill_missing_type_arguments(
                        ta.type_arguments.as_ref().map(|a| a.to_vec()),
                        &parameters,
                        min,
                        false,
                    );
                    let variances = self.get_alias_variances(symbol);
                    self.infer_from_type_arguments(
                        state,
                        &sources,
                        &targets,
                        variances.as_deref().unwrap_or(&[]),
                    );
                }
                return;
            }
        }
        if source == target && self.flags(source) & (tf::UNION | tf::INTERSECTION) != 0 {
            for t in self.types_of(source) {
                self.infer_from_types(state, t, t);
            }
            return;
        }
        if self.flags(target) & tf::UNION != 0 {
            let sources = if self.flags(source) & tf::UNION != 0 { self.types_of(source) } else { vec![source] };
            let targets = self.types_of(target);
            let (sources, targets) =
                self.infer_from_matching_types(state, sources, targets, |c, s, t| c.is_type_or_base_identical_to(s, t));
            let (sources, targets) =
                self.infer_from_matching_types(state, sources, targets, |c, s, t| c.is_type_closely_matched_by(s, t));
            if targets.is_empty() {
                return;
            }
            target = self.get_union_type(&targets);
            if sources.is_empty() {
                self.infer_with_priority(state, source, target, ip::NAKED_TYPE_VARIABLE);
                return;
            }
            source = self.get_union_type(&sources);
        } else if self.flags(target) & tf::INTERSECTION != 0
            && !self.types_of(target).into_iter().all(|t| self.is_non_generic_object_type(t))
            && self.flags(source) & tf::UNION == 0
        {
            let sources =
                if self.flags(source) & tf::INTERSECTION != 0 { self.types_of(source) } else { vec![source] };
            let targets = self.types_of(target);
            let (sources, targets) =
                self.infer_from_matching_types(state, sources, targets, |c, s, t| c.is_type_identical_to(s, t));
            if sources.is_empty() || targets.is_empty() {
                return;
            }
            source = self.get_intersection_type(&sources);
            target = self.get_intersection_type(&targets);
        }
        if self.flags(target) & (tf::INDEXED_ACCESS | tf::SUBSTITUTION) != 0 {
            if self.is_no_infer_type(target) {
                return;
            }
            target = self.get_actual_type_variable(target);
        }
        if self.flags(target) & tf::TYPE_VARIABLE != 0 {
            if self.is_from_inference_blocked_source(source) {
                return;
            }
            if let Some(index) = self.inference_index(state, target) {
                if self.object_flags(source) & of::NON_INFERRABLE_TYPE != 0
                    || source == self.intrinsics.non_inferrable_any
                {
                    return;
                }
                let context = state.context;
                if !self.inference_contexts[context as usize].inferences[index].is_fixed {
                    let candidate = if state.propagation_type != 0 { state.propagation_type } else { source };
                    if candidate == self.intrinsics.blocked_string {
                        return;
                    }
                    let priority = state.priority;
                    let contravariant = state.contravariant && !state.bivariant;
                    let mut changed = false;
                    {
                        let inference = &mut self.inference_contexts[context as usize].inferences[index];
                        if inference.priority.is_none_or(|p| priority < p) {
                            inference.candidates = None;
                            inference.contra_candidates = None;
                            inference.top_level = true;
                            inference.priority = Some(priority);
                        }
                        if inference.priority == Some(priority) {
                            let list = if contravariant {
                                inference.contra_candidates.get_or_insert_with(Vec::new)
                            } else {
                                inference.candidates.get_or_insert_with(Vec::new)
                            };
                            if !list.contains(&candidate) {
                                list.push(candidate);
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        self.clear_cached_inferences(context);
                    }
                    let inference = &self.inference_contexts[context as usize].inferences[index];
                    let was_top_level = inference.top_level;
                    if inference.priority == Some(priority)
                        && priority & ip::RETURN_TYPE == 0
                        && self.flags(target) & tf::TYPE_PARAMETER != 0
                        && was_top_level
                        && !self.is_type_parameter_at_top_level(state.original_target, target, 0)
                    {
                        self.inference_contexts[context as usize].inferences[index].top_level = false;
                        self.clear_cached_inferences(context);
                    }
                }
                state.inference_priority = state.inference_priority.min(i64::from(state.priority));
                return;
            }
            let simplified = self.get_simplified_type(target, false);
            if simplified != target {
                self.infer_from_types(state, source, simplified);
            } else if let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(target).data {
                let index = self.get_simplified_type(index_type, false);
                if self.flags(index) & tf::INSTANTIABLE != 0 {
                    let object = self.get_simplified_type(object_type, false);
                    if let Some(distributed) = self.distribute_index_over_object_type(object, index, false) {
                        if distributed != target {
                            self.infer_from_types(state, source, distributed);
                        }
                    }
                }
            }
        }
        let source_flags = self.flags(source);
        let target_flags = self.flags(target);
        if self.object_flags(source) & of::REFERENCE != 0
            && self.object_flags(target) & of::REFERENCE != 0
            && (self.get_target_type(source) == self.get_target_type(target)
                || self.is_array_type(source) && self.is_array_type(target))
            && !(self.object(source).node.is_some() && self.object(target).node.is_some())
        {
            let sources = self.get_type_arguments(source);
            let targets = self.get_type_arguments(target);
            let reference_target = self.get_target_type(source);
            let variances = self.get_variances(reference_target);
            self.infer_from_type_arguments(state, &sources, &targets, variances.as_deref().unwrap_or(&[]));
        } else if let (TypeData::Index { type_: s, .. }, TypeData::Index { type_: t, .. }) =
            (&self.ty(source).data, &self.ty(target).data)
        {
            let (s, t) = (*s, *t);
            self.infer_from_contravariant_types(state, s, t);
        } else if (self.is_literal_type(source) || source_flags & tf::STRING != 0) && target_flags & tf::INDEX != 0 {
            let empty = self.create_empty_object_type_from_string_literal(source);
            let TypeData::Index { type_: t, .. } = self.ty(target).data else { unreachable!() };
            let save = state.priority;
            state.priority |= ip::LITERAL_KEYOF;
            self.infer_from_contravariant_types(state, empty, t);
            state.priority = save;
        } else if let (
            TypeData::IndexedAccess { object_type: so, index_type: si, .. },
            TypeData::IndexedAccess { object_type: to, index_type: ti, .. },
        ) = (&self.ty(source).data, &self.ty(target).data)
        {
            let (so, si, to, ti) = (*so, *si, *to, *ti);
            self.infer_from_types(state, so, to);
            self.infer_from_types(state, si, ti);
        } else if let (TypeData::StringMapping { type_: s }, TypeData::StringMapping { type_: t }) =
            (&self.ty(source).data, &self.ty(target).data)
        {
            let (s, t) = (*s, *t);
            if self.ty(source).symbol == self.ty(target).symbol {
                self.infer_from_types(state, s, t);
            }
        } else if let TypeData::Substitution { base_type, .. } = self.ty(source).data {
            self.infer_from_types(state, base_type, target);
            let intersection = self.get_substitution_intersection(source);
            self.infer_with_priority(state, intersection, target, ip::SUBSTITUTE_SOURCE);
        } else if target_flags & tf::CONDITIONAL != 0 {
            self.invoke_once(state, source, target, Self::infer_to_conditional_type);
        } else if target_flags & (tf::UNION | tf::INTERSECTION) != 0 {
            let targets = self.types_of(target);
            self.infer_to_multiple_types(state, source, &targets, target_flags);
        } else if source_flags & tf::UNION != 0 {
            for s in self.types_of(source) {
                self.infer_from_types(state, s, target);
            }
        } else if target_flags & tf::TEMPLATE_LITERAL != 0 {
            self.infer_to_template_literal_type(state, source, target);
        } else {
            source = self.get_reduced_type(source);
            if self.is_generic_mapped_type(source) && self.is_generic_mapped_type(target) {
                self.invoke_once(state, source, target, Self::infer_from_generic_mapped_types);
            }
            if !(state.priority & ip::NO_CONSTRAINTS != 0
                && self.flags(source) & (tf::INTERSECTION | tf::INSTANTIABLE) != 0)
            {
                let apparent = self.get_apparent_type(source);
                if apparent != source && self.flags(apparent) & (tf::OBJECT | tf::INTERSECTION) == 0 {
                    return self.infer_from_types(state, apparent, target);
                }
                source = apparent;
            }
            if self.flags(source) & (tf::OBJECT | tf::INTERSECTION) != 0 {
                self.invoke_once(state, source, target, Self::infer_from_object_types);
            }
        }
    }

    fn infer_to_conditional_type(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        if self.flags(source) & tf::CONDITIONAL != 0 {
            let (check, extends) = self.conditional_check_and_extends(source);
            let (target_check, target_extends) = self.conditional_check_and_extends(target);
            self.infer_from_types(state, check, target_check);
            self.infer_from_types(state, extends, target_extends);
            let a = self.get_true_type_from_conditional_type(source);
            let b = self.get_true_type_from_conditional_type(target);
            self.infer_from_types(state, a, b);
            let a = self.get_false_type_from_conditional_type(source);
            let b = self.get_false_type_from_conditional_type(target);
            self.infer_from_types(state, a, b);
        } else {
            let targets = [self.get_true_type_from_conditional_type(target), self.get_false_type_from_conditional_type(target)];
            let flags = self.flags(target);
            let priority = if state.contravariant { ip::CONTRAVARIANT_CONDITIONAL } else { 0 };
            let save = state.priority;
            state.priority |= priority;
            self.infer_to_multiple_types(state, source, &targets, flags);
            state.priority = save;
        }
    }

    fn infer_from_generic_mapped_types(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        let a = self.get_constraint_type_from_mapped_type(source);
        let b = self.get_constraint_type_from_mapped_type(target);
        self.infer_from_types(state, a, b);
        let a = self.get_template_type_from_mapped_type(source);
        let b = self.get_template_type_from_mapped_type(target);
        self.infer_from_types(state, a, b);
        let a = self.get_name_type_from_mapped_type(source);
        let b = self.get_name_type_from_mapped_type(target);
        if let (Some(a), Some(b)) = (a, b) {
            self.infer_from_types(state, a, b);
        }
    }

    fn infer_to_mapped_type(&mut self, state: &mut Inferring, source: TypeId, target: TypeId, constraint: TypeId) -> bool {
        let flags = self.flags(constraint);
        if flags & (tf::UNION | tf::INTERSECTION) != 0 {
            let mut result = false;
            for part in self.types_of(constraint) {
                result = self.infer_to_mapped_type(state, source, target, part) || result;
            }
            return result;
        }
        if flags & tf::INDEX != 0 {
            let operand = self.index_type_operand(constraint);
            if let Some(index) = self.inference_index(state, operand) {
                if !self.inference_contexts[state.context as usize].inferences[index].is_fixed
                    && !self.is_from_inference_blocked_source(source)
                {
                    if let Some(inferred) = self.infer_type_for_homomorphic_mapped_type(source, target, constraint) {
                        let parameter = self.inference_contexts[state.context as usize].inferences[index].type_parameter;
                        let priority = if self.object_flags(source) & of::NON_INFERRABLE_TYPE != 0 {
                            ip::PARTIAL_HOMOMORPHIC_MAPPED_TYPE
                        } else {
                            ip::HOMOMORPHIC_MAPPED_TYPE
                        };
                        self.infer_with_priority(state, inferred, parameter, priority);
                    }
                }
            }
            return true;
        }
        if flags & tf::TYPE_PARAMETER != 0 {
            let flags_of_keys = if self.binding_pattern_types.contains_key(&source) { crate::generated::flags::index_flags::NO_INDEX_SIGNATURES } else { 0 };
            let keys = self.get_index_type_ex(source, flags_of_keys);
            self.infer_with_priority(state, keys, constraint, ip::MAPPED_TYPE_CONSTRAINT);
            let extended = self.get_constraint_of_type(constraint);
            if extended != 0 && self.infer_to_mapped_type(state, source, target, extended) {
                return true;
            }
            let mut types = Vec::new();
            for &property in self.get_properties_of_type(source).iter() {
                types.push(self.get_type_of_symbol(property));
            }
            for &info in self.get_index_infos_of_type(source).iter() {
                types.push(if info != self.enum_number_index_info {
                    self.index_infos[info as usize].type_
                } else {
                    self.intrinsics.never
                });
            }
            let union = self.get_union_type(&types);
            let template = self.get_template_type_from_mapped_type(target);
            self.infer_from_types(state, union, template);
            return true;
        }
        false
    }

    // Reverse mapped types: the object type a homomorphic mapped type was applied to.

    pub(crate) fn infer_type_for_homomorphic_mapped_type(
        &mut self,
        source: TypeId,
        target: TypeId,
        constraint: TypeId,
    ) -> Option<TypeId> {
        let key = (source, target, constraint);
        if let Some(&cached) = self.reverse_homomorphic_mapped.get(&key) {
            return cached;
        }
        let t = self.create_reverse_mapped_type(source, target, constraint);
        self.reverse_homomorphic_mapped.insert(key, t);
        t
    }

    fn is_partially_inferable_type(&mut self, t: TypeId) -> bool {
        if self.object_flags(t) & of::NON_INFERRABLE_TYPE == 0 {
            return true;
        }
        if self.is_object_literal_type(t) {
            for &property in self.get_properties_of_type(t).iter() {
                let property_type = self.get_type_of_symbol(property);
                if self.is_partially_inferable_type(property_type) {
                    return true;
                }
            }
        }
        self.is_tuple_type(t) && self.get_element_types(t).iter().any(|&e| self.is_partially_inferable_type(e))
    }

    fn create_reverse_mapped_type(&mut self, source: TypeId, target: TypeId, constraint: TypeId) -> Option<TypeId> {
        let string = self.intrinsics.string;
        if self.get_index_info_of_type(source, string).is_none()
            && !(!self.get_properties_of_type(source).is_empty() && self.is_partially_inferable_type(source))
        {
            return None;
        }
        if self.is_array_type(source) {
            let element = self.get_type_arguments(source)[0];
            let element = self.infer_reverse_mapped_type(element, target, constraint)?;
            let readonly = self.is_readonly_array_type(source);
            return Some(self.create_array_type(element, readonly));
        }
        if self.is_tuple_type(source) {
            let mut elements = Vec::new();
            for &element in self.get_element_types(source).iter() {
                elements.push(self.infer_reverse_mapped_type(element, target, constraint)?);
            }
            let tuple = self.get_target_type(source);
            let mut element_flags = self.object(tuple).element_flags.clone().unwrap_or_else(empty_list).to_vec();
            if self.get_mapped_type_modifiers(target) & super::mapped::modifiers::INCLUDE_OPTIONAL != 0 {
                for flag in element_flags.iter_mut() {
                    if *flag & ef::OPTIONAL != 0 {
                        *flag = ef::REQUIRED;
                    }
                }
            }
            let readonly = self.object(tuple).readonly;
            let names = self.object(tuple).labeled_element_declarations.clone().map(|n| n.to_vec()).unwrap_or_default();
            return Some(self.create_tuple_type(elements, Some(element_flags), readonly, names));
        }
        let t = self.create_object_type(of::REVERSE_MAPPED | of::ANONYMOUS, 0);
        let data = self.object_mut(t);
        data.source = source;
        data.mapped_type = target;
        data.index_type = constraint;
        Some(t)
    }

    pub(crate) fn infer_reverse_mapped_type(&mut self, source: TypeId, target: TypeId, constraint: TypeId) -> Option<TypeId> {
        let key = (source, target, constraint);
        if let Some(&cached) = self.reverse_mapped_cache.get(&key) {
            return Some(cached.unwrap_or(self.intrinsics.unknown));
        }
        self.reverse_mapped_source_stack.push(source);
        self.reverse_mapped_target_stack.push(target);
        let save = self.reverse_expanding_flags;
        let sources = std::mem::take(&mut self.reverse_mapped_source_stack);
        if self.is_deeply_nested_type(source, &sources, 2) {
            self.reverse_expanding_flags |= 1;
        }
        self.reverse_mapped_source_stack = sources;
        let targets = std::mem::take(&mut self.reverse_mapped_target_stack);
        if self.is_deeply_nested_type(target, &targets, 2) {
            self.reverse_expanding_flags |= 2;
        }
        self.reverse_mapped_target_stack = targets;
        let mut t = None;
        if self.reverse_expanding_flags != 3 {
            t = Some(self.infer_reverse_mapped_type_worker(source, target, constraint));
        }
        self.reverse_mapped_source_stack.pop();
        self.reverse_mapped_target_stack.pop();
        self.reverse_expanding_flags = save;
        self.reverse_mapped_cache.insert(key, t);
        t
    }

    fn infer_reverse_mapped_type_worker(&mut self, source: TypeId, target: TypeId, constraint: TypeId) -> TypeId {
        let operand = self.index_type_operand(constraint);
        let parameter = self.get_type_parameter_from_mapped_type(target);
        let access = self.get_indexed_access_type(operand, parameter);
        let template = self.get_template_type_from_mapped_type(target);
        let context = self.create_inference_context(&[access], 0, 0, Relation::Assignable);
        self.infer_types(context, source, template, 0, false);
        let inference = std::mem::replace(
            &mut self.inference_contexts[context as usize].inferences[0],
            InferenceInfo::new(access),
        );
        let inferred = self.get_type_from_inference(&inference);
        if inferred != 0 {
            inferred
        } else {
            self.intrinsics.unknown
        }
    }

    pub(crate) fn instantiate_reverse_mapped_type(&mut self, t: TypeId, mapper: MapperId) -> TypeId {
        let data = self.object(t);
        let (source, mapped, constraint) = (data.source, data.mapped_type, data.index_type);
        let inner = self.instantiate_type(mapped, mapper);
        if self.object_flags(inner) & of::MAPPED == 0 {
            return t;
        }
        let index = self.instantiate_type(constraint, mapper);
        if self.flags(index) & tf::INDEX == 0 {
            return t;
        }
        let source = self.instantiate_type(source, mapper);
        self.infer_type_for_homomorphic_mapped_type(source, inner, index).unwrap_or(t)
    }

    /// The limit that the other parts of an intersected key constraint put on the properties.
    fn limited_constraint(&mut self, t: TypeId) -> Option<TypeId> {
        let mapped = self.object(t).mapped_type;
        let constraint = self.get_constraint_type_from_mapped_type(mapped);
        let flags = self.flags(constraint);
        if flags & (tf::UNION | tf::INTERSECTION) == 0 {
            return None;
        }
        let origin = if flags & tf::UNION != 0 {
            match &self.ty(constraint).data {
                TypeData::Union(union) => union.origin,
                _ => 0,
            }
        } else {
            constraint
        };
        if origin == 0 || self.flags(origin) & tf::INTERSECTION == 0 {
            return None;
        }
        let own = self.object(t).index_type;
        let others: Vec<TypeId> = self.types_of(origin).into_iter().filter(|&p| p != own).collect();
        let limited = self.get_intersection_type(&others);
        (limited != self.intrinsics.never).then_some(limited)
    }

    pub(crate) fn resolve_reverse_mapped_type_members(&mut self, t: TypeId) {
        let data = self.object(t);
        let (source, mapped, constraint) = (data.source, data.mapped_type, data.index_type);
        let string = self.intrinsics.string;
        let index = self.get_index_info_of_type(source, string);
        let modifiers = self.get_mapped_type_modifiers(mapped);
        let readonly_kept = modifiers & super::mapped::modifiers::INCLUDE_READONLY == 0;
        let optional_mask = if modifiers & super::mapped::modifiers::INCLUDE_OPTIONAL != 0 { 0 } else { sf::OPTIONAL };
        let mut index_infos = Vec::new();
        if let Some(index) = index {
            let info = self.index_infos[index as usize];
            let value = self.infer_reverse_mapped_type(info.type_, mapped, constraint).unwrap_or(self.intrinsics.unknown);
            index_infos.push(self.create_index_info(string, value, readonly_kept && info.is_readonly, Node::NONE, 0));
        }
        let members = self.create_symbol_table();
        let limited = self.limited_constraint(t);
        for &property in self.get_properties_of_type(source).iter() {
            if let Some(limited) = limited {
                let name_type = self.get_literal_type_from_property(property, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
                if !self.is_type_assignable_to(name_type, limited) {
                    continue;
                }
            }
            let mut check_flags = cf::REVERSE_MAPPED;
            if readonly_kept && self.is_readonly_symbol(property) {
                check_flags |= cf::READONLY;
            }
            let name = self.symbol(property).name;
            let inferred = self.create_symbol(sf::PROPERTY | self.symbol(property).flags & optional_mask, name);
            let declarations = self.symbol(property).declarations.clone();
            let symbol = self.sym(inferred);
            symbol.check_flags = check_flags;
            symbol.declarations = declarations;
            let name_type = self.links(property).name_type;
            let property_type = self.get_type_of_symbol(property);
            let mut mapped_type = mapped;
            let mut constraint_type = constraint;
            let operand = self.index_type_operand(constraint);
            if let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(operand).data {
                if self.flags(object_type) & tf::TYPE_PARAMETER != 0 && self.flags(index_type) & tf::TYPE_PARAMETER != 0 {
                    // `replaceIndexedAccess`.
                    let zero = self.get_number_literal_type(0.0);
                    let tuple = self.create_tuple_type(vec![object_type], None, false, Vec::new());
                    let mapper = self.create_type_mapper(vec![index_type, object_type].into(), Some(vec![zero, tuple].into()));
                    mapped_type = self.instantiate_type(mapped, mapper);
                    constraint_type = self.get_index_type(object_type);
                }
            }
            let links = self.links_mut(inferred);
            links.name_type = name_type;
            links.property_type = Some(property_type);
            links.mapped_type = mapped_type;
            links.constraint_type = Some(constraint_type);
            self.table_set(members, name, inferred);
        }
        self.set_structured_type_members(t, members, empty_list(), empty_list(), index_infos.into());
    }

    fn infer_to_template_literal_type(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        let matches = self.infer_types_from_template_literal_type(source, target);
        let TypeData::TemplateLiteral { texts, types } = &self.ty(target).data else { return };
        let (texts, types) = (texts.clone(), types.clone());
        if matches.is_none() && !texts.iter().all(|&t| self.atoms.get(t).is_empty()) {
            return;
        }
        for (i, &to) in types.iter().enumerate() {
            let from = matches.as_ref().map_or(self.intrinsics.never, |m| m[i]);
            if self.flags(from) & tf::STRING_LITERAL != 0 && self.flags(to) & tf::TYPE_VARIABLE != 0 {
                let constraint = match self.inference_index(state, to) {
                    Some(index) => {
                        let parameter = self.inference_contexts[state.context as usize].inferences[index].type_parameter;
                        self.get_base_constraint_of_type(parameter)
                    }
                    None => 0,
                };
                if constraint != 0 && self.flags(constraint) & tf::ANY == 0 {
                    let matching = self.literal_matching_constraint(from, constraint);
                    if let Some(matching) = matching {
                        self.infer_from_types(state, matching, to);
                        continue;
                    }
                }
            }
            self.infer_from_types(state, from, to);
        }
    }

    fn infer_with_priority(&mut self, state: &mut Inferring, source: TypeId, target: TypeId, priority: u32) {
        let save = state.priority;
        state.priority |= priority;
        self.infer_from_types(state, source, target);
        state.priority = save;
    }

    fn infer_from_contravariant_types(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        state.contravariant = !state.contravariant;
        self.infer_from_types(state, source, target);
        state.contravariant = !state.contravariant;
    }

    fn invoke_once(
        &mut self,
        state: &mut Inferring,
        source: TypeId,
        target: TypeId,
        action: fn(&mut Self, &mut Inferring, TypeId, TypeId),
    ) {
        let key = (source, target);
        if let Some(&status) = state.visited.get(&key) {
            state.inference_priority = state.inference_priority.min(status);
            return;
        }
        state.visited.insert(key, CIRCULARITY);
        let save_priority = state.inference_priority;
        state.inference_priority = MAX_PRIORITY;
        let save_expanding = state.expanding_flags;
        state.source_stack.push(source);
        state.target_stack.push(target);
        if self.is_deeply_nested_type(source, &state.source_stack, 2) {
            state.expanding_flags |= 1;
        }
        if self.is_deeply_nested_type(target, &state.target_stack, 2) {
            state.expanding_flags |= 2;
        }
        if state.expanding_flags != 3 {
            action(self, state, source, target);
        } else {
            state.inference_priority = CIRCULARITY;
        }
        state.target_stack.pop();
        state.source_stack.pop();
        state.expanding_flags = save_expanding;
        state.visited.insert(key, state.inference_priority);
        state.inference_priority = state.inference_priority.min(save_priority);
    }

    fn infer_from_matching_types(
        &mut self,
        state: &mut Inferring,
        sources: Vec<TypeId>,
        targets: Vec<TypeId>,
        matches: impl Fn(&mut Self, TypeId, TypeId) -> bool,
    ) -> (Vec<TypeId>, Vec<TypeId>) {
        let mut matched_sources: Vec<TypeId> = Vec::new();
        let mut matched_targets: Vec<TypeId> = Vec::new();
        for &t in &targets {
            for &s in &sources {
                if matches(self, s, t) {
                    self.infer_from_types(state, s, t);
                    if !matched_sources.contains(&s) {
                        matched_sources.push(s);
                    }
                    if !matched_targets.contains(&t) {
                        matched_targets.push(t);
                    }
                }
            }
        }
        (
            sources.into_iter().filter(|s| !matched_sources.contains(s)).collect(),
            targets.into_iter().filter(|t| !matched_targets.contains(t)).collect(),
        )
    }

    fn is_type_or_base_identical_to(&mut self, s: TypeId, t: TypeId) -> bool {
        if t == self.intrinsics.missing {
            return s == t;
        }
        self.is_type_identical_to(s, t)
            || self.flags(t) & tf::STRING != 0 && self.flags(s) & tf::STRING_LITERAL != 0
            || self.flags(t) & tf::NUMBER != 0 && self.flags(s) & tf::NUMBER_LITERAL != 0
    }

    fn is_type_closely_matched_by(&mut self, s: TypeId, t: TypeId) -> bool {
        let (a, b) = (self.ty(s), self.ty(t));
        a.flags & tf::OBJECT != 0 && b.flags & tf::OBJECT != 0 && a.symbol != 0 && a.symbol == b.symbol
            || match (&a.alias, &b.alias) {
                (Some(a), Some(b)) => a.type_arguments.is_some() && a.symbol == b.symbol,
                _ => false,
            }
    }

    fn infer_from_type_arguments(
        &mut self,
        state: &mut Inferring,
        sources: &[TypeId],
        targets: &[TypeId],
        variances: &[u32],
    ) {
        let count = sources.len().min(targets.len());
        for i in 0..count {
            if i < variances.len() && variances[i] & vf::VARIANCE_MASK == vf::CONTRAVARIANT {
                self.infer_from_contravariant_types(state, sources[i], targets[i]);
            } else {
                self.infer_from_types(state, sources[i], targets[i]);
            }
        }
    }

    fn infer_to_multiple_types(&mut self, state: &mut Inferring, source: TypeId, targets: &[TypeId], flags: u32) {
        let mut variables = 0;
        if flags & tf::UNION != 0 {
            let mut naked = 0;
            let sources = if self.flags(source) & tf::UNION != 0 { self.types_of(source) } else { vec![source] };
            let mut matched = vec![false; sources.len()];
            let mut circular = false;
            for &t in targets {
                if self.inference_index(state, t).is_some() {
                    naked = t;
                    variables += 1;
                } else {
                    for i in 0..sources.len() {
                        let save = state.inference_priority;
                        state.inference_priority = MAX_PRIORITY;
                        self.infer_from_types(state, sources[i], t);
                        if state.inference_priority == i64::from(state.priority) {
                            matched[i] = true;
                        }
                        circular = circular || state.inference_priority == CIRCULARITY;
                        state.inference_priority = state.inference_priority.min(save);
                    }
                }
            }
            if variables == 0 {
                let mut shared = 0;
                for &t in targets {
                    let mut found = 0;
                    if self.flags(t) & tf::INTERSECTION != 0 {
                        for part in self.types_of(t) {
                            if self.inference_index(state, part).is_some() {
                                found = part;
                                break;
                            }
                        }
                    }
                    if found == 0 || shared != 0 && found != shared {
                        return;
                    }
                    shared = found;
                }
                if shared != 0 {
                    self.infer_with_priority(state, source, shared, ip::NAKED_TYPE_VARIABLE);
                }
                return;
            }
            if variables == 1 && !circular {
                let unmatched: Vec<TypeId> =
                    sources.iter().enumerate().filter(|(i, _)| !matched[*i]).map(|(_, &s)| s).collect();
                if !unmatched.is_empty() {
                    let union = self.get_union_type(&unmatched);
                    self.infer_from_types(state, union, naked);
                    return;
                }
            }
        } else {
            for &t in targets {
                if self.inference_index(state, t).is_some() {
                    variables += 1;
                } else {
                    self.infer_from_types(state, source, t);
                }
            }
        }
        if if flags & tf::INTERSECTION != 0 { variables == 1 } else { variables > 0 } {
            for &t in targets {
                if self.inference_index(state, t).is_some() {
                    self.infer_with_priority(state, source, t, ip::NAKED_TYPE_VARIABLE);
                }
            }
        }
    }

    fn create_empty_object_type_from_string_literal(&mut self, t: TypeId) -> TypeId {
        let members = self.create_symbol_table();
        let parts = if self.flags(t) & tf::UNION != 0 { self.types_of(t) } else { vec![t] };
        for part in parts {
            let TypeData::Literal { value: LiteralValue::String(name), .. } = self.ty(part).data else { continue };
            let property = self.create_symbol(sf::PROPERTY, name);
            let any = self.intrinsics.any;
            self.links_mut(property).type_ = Some(any);
            let symbol = self.ty(part).symbol;
            if symbol != 0 {
                let declarations = self.symbol(symbol).declarations.clone();
                let value = self.symbol(symbol).value_declaration;
                let s = self.sym(property);
                s.declarations = declarations;
                s.value_declaration = value;
            }
            self.table_set(members, name, property);
        }
        let index_infos = if self.flags(t) & tf::STRING != 0 {
            let (string, empty) = (self.intrinsics.string, self.intrinsics.empty_object);
            vec![self.create_index_info(string, empty, false, Node::NONE, 0)]
        } else {
            Vec::new()
        };
        self.create_anonymous_type(0, members, empty_list(), empty_list(), index_infos.into())
    }

    fn is_from_inference_blocked_source(&mut self, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return false;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        declarations.iter().any(|&d| self.has_skip_direct_inference_flag(d))
    }

    fn infer_from_object_types(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        if self.object_flags(source) & of::REFERENCE != 0
            && self.object_flags(target) & of::REFERENCE != 0
            && (self.get_target_type(source) == self.get_target_type(target)
                || self.is_array_type(source) && self.is_array_type(target))
        {
            let sources = self.get_type_arguments(source);
            let targets = self.get_type_arguments(target);
            let reference_target = self.get_target_type(source);
            let variances = self.get_variances(reference_target);
            self.infer_from_type_arguments(state, &sources, &targets, variances.as_deref().unwrap_or(&[]));
            return;
        }
        if self.is_generic_mapped_type(source) && self.is_generic_mapped_type(target) {
            self.infer_from_generic_mapped_types(state, source, target);
        }
        if self.object_flags(target) & of::MAPPED != 0 {
            let declaration = self.object(target).declaration;
            if self.child(declaration, F::NameType).is_none() {
                let constraint = self.get_constraint_type_from_mapped_type(target);
                if self.infer_to_mapped_type(state, source, target, constraint) {
                    return;
                }
            }
        }
        if self.types_definitely_unrelated(source, target) {
            return;
        }
        if self.is_array_or_tuple_type(source) {
            if self.is_tuple_type(target) {
                self.infer_from_tuple_types(state, source, target);
                return;
            }
            if self.is_array_type(target) {
                self.infer_from_index_types(state, source, target);
                return;
            }
        }
        self.infer_from_properties(state, source, target);
        self.infer_from_signatures(state, source, target, false);
        self.infer_from_signatures(state, source, target, true);
        self.infer_from_index_types(state, source, target);
    }

    fn types_definitely_unrelated(&mut self, source: TypeId, target: TypeId) -> bool {
        if self.is_tuple_type(source) && self.is_tuple_type(target) {
            let (s, t) = (self.get_target_type(source), self.get_target_type(target));
            let (s, t) = (self.object(s), self.object(t));
            t.combined_flags & ef::VARIADIC == 0 && t.min_length > s.min_length
                || t.combined_flags & ef::VARIABLE == 0
                    && (s.combined_flags & ef::VARIABLE != 0 || t.fixed_length < s.fixed_length)
        } else {
            self.has_unmatched_property(source, target, true) && self.has_unmatched_property(target, source, false)
        }
    }

    /// `getUnmatchedProperty` without optional properties.
    fn has_unmatched_property(&mut self, source: TypeId, target: TypeId, match_discriminants: bool) -> bool {
        let properties = self.get_properties_of_type(target);
        for &property in properties.iter() {
            if self.is_static_private_identifier_property(property) {
                continue;
            }
            if self.symbol(property).flags & sf::OPTIONAL != 0 || self.get_check_flags(property) & cf::PARTIAL != 0 {
                continue;
            }
            let name = self.symbol(property).name;
            let found = self.get_property_of_type(source, name);
            if found == 0 {
                return true;
            }
            if match_discriminants {
                let target_type = self.get_type_of_symbol(property);
                if self.flags(target_type) & tf::UNIT != 0 {
                    let source_type = self.get_type_of_symbol(found);
                    if self.flags(source_type) & tf::ANY == 0
                        && self.get_regular_type_of_literal_type(source_type)
                            != self.get_regular_type_of_literal_type(target_type)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn infer_from_tuple_types(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        let source_arity = self.get_type_reference_arity(source);
        let target_arity = self.get_type_reference_arity(target);
        let elements = self.get_type_arguments(target);
        let target_tuple = self.get_target_type(target);
        let element_flags = self.object(target_tuple).element_flags.clone().unwrap_or_else(empty_list);
        let target_combined = self.object(target_tuple).combined_flags;
        let target_fixed = self.object(target_tuple).fixed_length as usize;
        let source_is_tuple = self.is_tuple_type(source);
        let source_tuple = if source_is_tuple { self.get_target_type(source) } else { 0 };
        if source_is_tuple && source_arity == target_arity {
            let source_flags = self.object(source_tuple).element_flags.clone().unwrap_or_else(empty_list);
            if source_flags.iter().zip(element_flags.iter()).all(|(&a, &b)| a & ef::VARIABLE == b & ef::VARIABLE) {
                for i in 0..target_arity {
                    let s = self.get_type_arguments(source)[i];
                    self.infer_from_types(state, s, elements[i]);
                }
                return;
            }
        }
        let start = if source_is_tuple {
            (self.object(source_tuple).fixed_length as usize).min(target_fixed)
        } else {
            0
        };
        let end = (if source_is_tuple { self.get_end_element_count(source_tuple, ef::FIXED) } else { 0 }).min(
            if target_combined & ef::VARIABLE != 0 { self.get_end_element_count(target_tuple, ef::FIXED) } else { 0 },
        );
        for i in 0..start {
            let s = self.get_type_arguments(source)[i];
            self.infer_from_types(state, s, elements[i]);
        }
        let lone_rest = !source_is_tuple || {
            source_arity as isize - start as isize - end as isize == 1
                && self.object(source_tuple).element_flags.as_ref().is_some_and(|f| f[start] & ef::REST != 0)
        };
        if lone_rest {
            let rest = self.get_type_arguments(source)[start];
            for i in start..target_arity - end {
                let s = if element_flags[i] & ef::VARIADIC != 0 { self.create_array_type(rest, false) } else { rest };
                self.infer_from_types(state, s, elements[i]);
            }
        } else {
            let middle = target_arity as isize - start as isize - end as isize;
            if middle == 2 {
                if element_flags[start] & element_flags[start + 1] & ef::VARIADIC != 0 {
                    if let Some(index) = self.inference_index(state, elements[start]) {
                        let implied = self.inference_contexts[state.context as usize].inferences[index].implied_arity;
                        if let Some(implied) = implied {
                            let first = self.slice_tuple_type(source, start, end + source_arity - implied);
                            self.infer_from_types(state, first, elements[start]);
                            let second = self.slice_tuple_type(source, start + implied, end);
                            self.infer_from_types(state, second, elements[start + 1]);
                        }
                    }
                } else if element_flags[start] & ef::VARIADIC != 0 && element_flags[start + 1] & ef::REST != 0
                    || element_flags[start] & ef::REST != 0 && element_flags[start + 1] & ef::VARIADIC != 0
                {
                    self.unported("inference around a variadic and a rest element");
                }
            } else if middle == 1 && element_flags[start] & ef::VARIADIC != 0 {
                let ends_optional = element_flags[target_arity - 1] & ef::OPTIONAL != 0;
                let slice = self.slice_tuple_type(source, start, end);
                let priority = if ends_optional { ip::SPECULATIVE_TUPLE } else { 0 };
                self.infer_with_priority(state, slice, elements[start], priority);
            } else if middle == 1 && element_flags[start] & ef::REST != 0 {
                if let Some(rest) = self.get_element_type_of_slice_of_tuple_type(source, start, end, false, false) {
                    self.infer_from_types(state, rest, elements[start]);
                }
            }
        }
        for i in 0..end {
            let s = self.get_type_arguments(source)[source_arity - i - 1];
            self.infer_from_types(state, s, elements[target_arity - i - 1]);
        }
    }

    fn infer_from_properties(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        let properties = self.get_properties_of_object_type(target);
        for &target_property in properties.iter() {
            let name = self.symbol(target_property).name;
            let source_property = self.get_property_of_type(source, name);
            if source_property == 0 {
                continue;
            }
            let declarations = self.symbol(source_property).declarations.clone();
            if declarations.iter().any(|&d| self.has_skip_direct_inference_flag(d)) {
                continue;
            }
            let s = self.get_type_of_symbol(source_property);
            let optional = self.symbol(source_property).flags & sf::OPTIONAL != 0;
            let s = self.remove_missing_type(s, optional);
            let t = self.get_type_of_symbol(target_property);
            let optional = self.symbol(target_property).flags & sf::OPTIONAL != 0;
            let t = self.remove_missing_type(t, optional);
            self.infer_from_types(state, s, t);
        }
    }

    fn infer_from_signatures(&mut self, state: &mut Inferring, source: TypeId, target: TypeId, construct: bool) {
        let sources = self.get_signatures_of_type(source, construct);
        if sources.is_empty() {
            return;
        }
        let targets = self.get_signatures_of_type(target, construct);
        for i in 0..targets.len() {
            let index = (sources.len() + i).saturating_sub(targets.len());
            let s = self.get_base_signature(sources[index]);
            let t = self.get_erased_signature(targets[i]);
            self.infer_from_signature(state, s, t);
        }
    }

    fn infer_from_signature(&mut self, state: &mut Inferring, source: SignatureId, target: SignatureId) {
        if self.signatures[source as usize].flags & sg::IS_NON_INFERRABLE == 0 {
            use rustaco_ts_syntax::kind as k;
            let save = state.bivariant;
            let declaration = self.signatures[target as usize].declaration;
            let kind = if declaration.is_some() { self.kind(declaration) } else { 0 };
            state.bivariant = state.bivariant
                || kind == k::METHOD_DECLARATION
                || kind == k::METHOD_SIGNATURE
                || kind == k::CONSTRUCTOR;
            for (s, t) in self.parameter_type_pairs(source, target) {
                if self.program.options.strict_function_types() || state.priority & ip::ALWAYS_STRICT != 0 {
                    self.infer_from_contravariant_types(state, s, t);
                } else {
                    self.infer_from_types(state, s, t);
                }
            }
            state.bivariant = save;
        }
        if let Some((s, t)) = self.return_type_pair(source, target) {
            self.infer_from_types(state, s, t);
        }
    }

    fn infer_from_index_types(&mut self, state: &mut Inferring, source: TypeId, target: TypeId) {
        let priority = if self.object_flags(source) & self.object_flags(target) & of::MAPPED != 0 {
            ip::HOMOMORPHIC_MAPPED_TYPE
        } else {
            0
        };
        let targets = self.get_index_infos_of_type(target);
        if self.is_object_type_with_inferable_index(source) {
            for &info in targets.iter() {
                let (key, value) = (self.index_infos[info as usize].key_type, self.index_infos[info as usize].type_);
                let mut types = Vec::new();
                for &property in self.get_properties_of_type(source).iter() {
                    let name = self.get_literal_type_from_property(property, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
                    if self.is_applicable_index_type(name, key) {
                        let t = self.get_type_of_symbol(property);
                        types.push(if self.symbol(property).flags & sf::OPTIONAL != 0 {
                            self.remove_missing_or_undefined_type(t)
                        } else {
                            t
                        });
                    }
                }
                for &source_info in self.get_index_infos_of_type(source).iter() {
                    let source_key = self.index_infos[source_info as usize].key_type;
                    if self.is_applicable_index_type(source_key, key) {
                        types.push(self.index_infos[source_info as usize].type_);
                    }
                }
                if !types.is_empty() {
                    let union = self.get_union_type(&types);
                    self.infer_with_priority(state, union, value, priority);
                }
            }
        }
        for &info in targets.iter() {
            let (key, value) = (self.index_infos[info as usize].key_type, self.index_infos[info as usize].type_);
            if let Some(source_info) = self.get_applicable_index_info(source, key) {
                let t = self.index_infos[source_info as usize].type_;
                self.infer_with_priority(state, t, value, priority);
            }
        }
    }

    pub(crate) fn remove_missing_or_undefined_type(&mut self, t: TypeId) -> TypeId {
        if self.program.options.exact_optional_property_types {
            let missing = self.intrinsics.missing;
            self.remove_type(t, missing)
        } else {
            self.get_type_with_facts(t, crate::generated::flags::type_facts::NE_UNDEFINED)
        }
    }
}
