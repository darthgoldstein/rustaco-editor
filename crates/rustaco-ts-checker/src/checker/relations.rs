//! Type relations: identity, subtyping, assignability and comparability, with the elaboration of
//! why a relation fails (`checkTypeRelatedTo` and what it calls).

use std::collections::{HashMap, HashSet};

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::iteration::IterationKind;
use super::properties::is_numeric_literal_name;
use super::symbol_types::{Resolving, Target};
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{
    access_flags, check_flags as cf, element_flags as ef, index_flags, intersection_flags, modifier_flags as mf,
    object_flags as of, signature_check_mode as scm, symbol_flags as sf, ternary, type_facts, type_flags as tf,
    type_predicate_kind as tpk, union_reduction, variance_flags as vf,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Relation {
    Identity,
    Subtype,
    StrictSubtype,
    Assignable,
    Comparable,
}

/// `RelationComparisonResult`.
mod result {
    pub const SUCCEEDED: u32 = 1;
    pub const FAILED: u32 = 2;
    pub const REPORTS_UNMEASURABLE: u32 = 8;
    pub const REPORTS_UNRELIABLE: u32 = 16;
    pub const REPORTS_MASK: u32 = 24;
    pub const COMPLEXITY_OVERFLOW: u32 = 32;
    pub const STACK_DEPTH_OVERFLOW: u32 = 64;
    pub const OVERFLOW: u32 = 96;
}

const INTERSECTION_STATE_NONE: u32 = 0;
const INTERSECTION_STATE_SOURCE: u32 = 1;
const INTERSECTION_STATE_TARGET: u32 = 2;

const RECURSION_SOURCE: u32 = 1;
const RECURSION_TARGET: u32 = 2;
const RECURSION_BOTH: u32 = 3;

const TRUE: i32 = ternary::TRUE;
const FALSE: i32 = ternary::FALSE;
const MAYBE: i32 = ternary::MAYBE;
const UNKNOWN: i32 = ternary::UNKNOWN;

/// Where a comparison puts its errors instead of the checker's diagnostics.
#[derive(Default)]
pub(crate) struct ErrorOutput {
    pub errors: Vec<Diagnostic>,
    pub skip_logging: bool,
}

/// The error state saved around a comparison that may be discarded.
struct SavedErrors {
    error_info: Option<MessageChain>,
    last_skipped: Option<(TypeId, TypeId)>,
    incompatible_stack: Vec<(Message, Vec<Vec<u16>>)>,
    override_next: i32,
    skip_parent: i32,
    related: Vec<Diagnostic>,
}

/// The state of one `checkTypeRelatedTo`.
pub(crate) struct Rel {
    relation: Relation,
    error_node: Node,
    error_info: Option<MessageChain>,
    related_info: Vec<Diagnostic>,
    maybe_keys: Vec<String>,
    maybe_keys_set: HashSet<String>,
    source_stack: Vec<TypeId>,
    target_stack: Vec<TypeId>,
    expanding_flags: u32,
    overflow: bool,
    override_next: i32,
    skip_parent: i32,
    last_skipped: Option<(TypeId, TypeId)>,
    incompatible_stack: Vec<(Message, Vec<Vec<u16>>)>,
    relation_count: i64,
}

impl Rel {
    fn reporting(&self) -> bool {
        self.error_node.is_some()
    }
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl<'p> Checker<'p> {
    fn relation_cache(&mut self, relation: Relation) -> &mut HashMap<String, u32> {
        &mut self.relation_caches[relation as usize]
    }

    // Entry points.

    pub(crate) fn is_type_identical_to(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::Identity)
    }

    pub(crate) fn compare_types_identical(&mut self, source: TypeId, target: TypeId) -> i32 {
        if self.is_type_related_to(source, target, Relation::Identity) { TRUE } else { FALSE }
    }

    pub(crate) fn compare_types_assignable(&mut self, source: TypeId, target: TypeId) -> i32 {
        if self.is_type_related_to(source, target, Relation::Assignable) { TRUE } else { FALSE }
    }

    pub(crate) fn is_type_subtype_of(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::Subtype)
    }

    pub(crate) fn is_type_strict_subtype_related(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::StrictSubtype)
    }

    pub(crate) fn is_type_strict_subtype_of(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::StrictSubtype)
    }

    pub(crate) fn is_type_assignable_to(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::Assignable)
    }

    pub(crate) fn is_type_comparable_to(&mut self, source: TypeId, target: TypeId) -> bool {
        self.is_type_related_to(source, target, Relation::Comparable)
    }

    pub(crate) fn are_types_comparable(&mut self, a: TypeId, b: TypeId) -> bool {
        self.is_type_comparable_to(a, b) || self.is_type_comparable_to(b, a)
    }

    pub(crate) fn is_type_derived_from(&mut self, source: TypeId, target: TypeId) -> bool {
        let s = self.flags(source);
        if s & tf::UNION != 0 {
            return self.types_of(source).into_iter().all(|c| self.is_type_derived_from(c, target));
        }
        if self.flags(target) & tf::UNION != 0 {
            return self.types_of(target).into_iter().any(|c| self.is_type_derived_from(source, c));
        }
        if s & tf::INTERSECTION != 0 {
            return self.types_of(source).into_iter().any(|c| self.is_type_derived_from(c, target));
        }
        if s & tf::INSTANTIABLE_NON_PRIMITIVE != 0 {
            let constraint = self.get_base_constraint_of_type(source);
            let constraint = if constraint != 0 { constraint } else { self.intrinsics.unknown };
            return self.is_type_derived_from(constraint, target);
        }
        if self.is_empty_anonymous_object_type(target) {
            return s & (tf::OBJECT | tf::NON_PRIMITIVE) != 0;
        }
        if target == self.global_object_type {
            return s & (tf::OBJECT | tf::NON_PRIMITIVE) != 0 && !self.is_empty_anonymous_object_type(source);
        }
        if target == self.global_function_type {
            return s & tf::OBJECT != 0 && self.is_function_object_type(source);
        }
        let base = self.get_target_type(target);
        self.has_base_type(source, base)
            || self.is_array_type(target) && !self.is_readonly_array_type(target) && {
                let readonly = self.global_readonly_array_type;
                self.is_type_derived_from(source, readonly)
            }
    }

    /// `getTargetType`.
    pub(crate) fn get_target_type(&self, t: TypeId) -> TypeId {
        if self.object_flags(t) & of::REFERENCE != 0 {
            self.object(t).target
        } else {
            t
        }
    }

    pub(crate) fn check_type_assignable_to(
        &mut self,
        source: TypeId,
        target: TypeId,
        error_node: Node,
        head: Option<Message>,
    ) -> bool {
        self.check_type_related_to(source, target, Relation::Assignable, error_node, head, None, None)
    }

    pub(crate) fn check_type_comparable_to(
        &mut self,
        source: TypeId,
        target: TypeId,
        error_node: Node,
        head: Option<Message>,
    ) -> bool {
        self.check_type_related_to(source, target, Relation::Comparable, error_node, head, None, None)
    }

    pub(crate) fn check_type_assignable_to_and_optionally_elaborate(
        &mut self,
        source: TypeId,
        target: TypeId,
        error_node: Node,
        expression: Node,
        head: Option<Message>,
    ) -> bool {
        self.check_type_related_to_and_optionally_elaborate(
            source,
            target,
            Relation::Assignable,
            error_node,
            expression,
            head,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_type_related_to_and_optionally_elaborate(
        &mut self,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        error_node: Node,
        expression: Node,
        head: Option<Message>,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        if self.is_type_related_to(source, target, relation) {
            return true;
        }
        if error_node.is_none()
            || !self.elaborate_error(expression, source, target, relation, head, chain, output.as_deref_mut())
        {
            return self.check_type_related_to(source, target, relation, error_node, head, chain, output);
        }
        false
    }

    pub(crate) fn is_type_related_to(&mut self, source: TypeId, target: TypeId, relation: Relation) -> bool {
        let source = if self.is_fresh_literal_type(source) { self.regular_type_of(source) } else { source };
        let target = if self.is_fresh_literal_type(target) { self.regular_type_of(target) } else { target };
        if source == target {
            return true;
        }
        if relation != Relation::Identity {
            if relation == Relation::Comparable
                && self.flags(target) & tf::NEVER == 0
                && self.is_simple_type_related_to(target, source, relation, None)
                || self.is_simple_type_related_to(source, target, relation, None)
            {
                return true;
            }
        } else if (self.flags(source) | self.flags(target))
            & (tf::UNION_OR_INTERSECTION | tf::INDEXED_ACCESS | tf::CONDITIONAL | tf::SUBSTITUTION)
            == 0
        {
            if self.flags(source) != self.flags(target) {
                return false;
            }
            if self.flags(source) & tf::SINGLETON != 0 {
                return true;
            }
        }
        if self.flags(source) & tf::OBJECT != 0 && self.flags(target) & tf::OBJECT != 0 {
            let key = self.get_relation_key(source, target, INTERSECTION_STATE_NONE, relation, false);
            if let Some(&related) = self.relation_cache(relation).get(&key) {
                return related & result::SUCCEEDED != 0;
            }
        }
        if self.flags(source) & tf::STRUCTURED_OR_INSTANTIABLE != 0
            || self.flags(target) & tf::STRUCTURED_OR_INSTANTIABLE != 0
        {
            return self.check_type_related_to(source, target, relation, Node::NONE, None, None, None);
        }
        false
    }

    /// The regular form of a fresh literal type.
    fn regular_type_of(&self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::Literal { regular, .. } => regular,
            _ if t == self.intrinsics.true_ => self.intrinsics.regular_true,
            _ if t == self.intrinsics.false_ => self.intrinsics.regular_false,
            _ => t,
        }
    }

    fn fresh_type_of(&self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::Literal { fresh, .. } => fresh,
            _ if t == self.intrinsics.regular_true => self.intrinsics.true_,
            _ if t == self.intrinsics.regular_false => self.intrinsics.false_,
            _ => t,
        }
    }

    fn is_simple_type_related_to(
        &mut self,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        mut reporter: Option<&mut Rel>,
    ) -> bool {
        let s = self.flags(source);
        let t = self.flags(target);
        if t & tf::ANY != 0 || s & tf::NEVER != 0 || source == self.intrinsics.wildcard {
            return true;
        }
        if t & tf::UNKNOWN != 0 && !(relation == Relation::StrictSubtype && s & tf::ANY != 0) {
            return true;
        }
        if t & tf::NEVER != 0 {
            return false;
        }
        if s & tf::STRING_LIKE != 0 && t & tf::STRING != 0 {
            return true;
        }
        if s & tf::STRING_LITERAL != 0
            && s & tf::ENUM_LITERAL != 0
            && t & tf::STRING_LITERAL != 0
            && t & tf::ENUM_LITERAL == 0
            && self.literal_value(source) == self.literal_value(target)
        {
            return true;
        }
        if s & tf::NUMBER_LIKE != 0 && t & tf::NUMBER != 0 {
            return true;
        }
        if s & tf::NUMBER_LITERAL != 0
            && s & tf::ENUM_LITERAL != 0
            && t & tf::NUMBER_LITERAL != 0
            && t & tf::ENUM_LITERAL == 0
            && self.literal_value(source) == self.literal_value(target)
        {
            return true;
        }
        if s & tf::BIG_INT_LIKE != 0 && t & tf::BIG_INT != 0 {
            return true;
        }
        if s & tf::BOOLEAN_LIKE != 0 && t & tf::BOOLEAN != 0 {
            return true;
        }
        if s & tf::ES_SYMBOL_LIKE != 0 && t & tf::ES_SYMBOL != 0 {
            return true;
        }
        let (source_symbol, target_symbol) = (self.ty(source).symbol, self.ty(target).symbol);
        if s & tf::ENUM != 0
            && t & tf::ENUM != 0
            && self.symbol(source_symbol).name == self.symbol(target_symbol).name
            && self.is_enum_type_related_to(source_symbol, target_symbol, reporter.as_deref_mut())
        {
            return true;
        }
        if s & tf::ENUM_LITERAL != 0 && t & tf::ENUM_LITERAL != 0 {
            if s & tf::UNION != 0
                && t & tf::UNION != 0
                && self.is_enum_type_related_to(source_symbol, target_symbol, reporter.as_deref_mut())
            {
                return true;
            }
            if s & tf::LITERAL != 0
                && t & tf::LITERAL != 0
                && self.literal_value(source) == self.literal_value(target)
                && self.is_enum_type_related_to(source_symbol, target_symbol, reporter)
            {
                return true;
            }
        }
        let strict = self.strict_null_checks();
        if s & tf::UNDEFINED != 0 && (!strict && t & tf::UNION_OR_INTERSECTION == 0 || t & (tf::UNDEFINED | tf::VOID) != 0)
        {
            return true;
        }
        if s & tf::NULL != 0 && (!strict && t & tf::UNION_OR_INTERSECTION == 0 || t & tf::NULL != 0) {
            return true;
        }
        if s & tf::OBJECT != 0
            && t & tf::NON_PRIMITIVE != 0
            && !(relation == Relation::StrictSubtype
                && self.is_empty_anonymous_object_type(source)
                && self.object_flags(source) & of::FRESH_LITERAL == 0)
        {
            return true;
        }
        if relation == Relation::Assignable || relation == Relation::Comparable {
            if s & tf::ANY != 0 {
                return true;
            }
            if s & tf::NUMBER != 0 && (t & tf::ENUM != 0 || t & tf::NUMBER_LITERAL != 0 && t & tf::ENUM_LITERAL != 0) {
                return true;
            }
            if s & tf::NUMBER_LITERAL != 0
                && s & tf::ENUM_LITERAL == 0
                && (t & tf::ENUM != 0
                    || t & tf::NUMBER_LITERAL != 0
                        && t & tf::ENUM_LITERAL != 0
                        && self.literal_value(source) == self.literal_value(target))
            {
                return true;
            }
            if self.is_unknown_like_union_type(target) {
                return true;
            }
        }
        false
    }

    fn is_enum_type_related_to(&mut self, source: SymbolId, target: SymbolId, _reporter: Option<&mut Rel>) -> bool {
        if source == target {
            return true;
        }
        self.unported("enum type relations")
    }

    pub(crate) fn is_unknown_like_union_type(&mut self, t: TypeId) -> bool {
        if self.strict_null_checks() && self.flags(t) & tf::UNION != 0 {
            if self.ty(t).object_flags & of::IS_UNKNOWN_LIKE_UNION_COMPUTED == 0 {
                let types = self.types_of(t);
                let like = types.len() >= 3
                    && self.flags(types[0]) & tf::UNDEFINED != 0
                    && self.flags(types[1]) & tf::NULL != 0
                    && types.iter().any(|&c| self.is_empty_anonymous_object_type(c));
                self.ty_mut(t).object_flags |= of::IS_UNKNOWN_LIKE_UNION_COMPUTED
                    | if like { of::IS_UNKNOWN_LIKE_UNION } else { 0 };
            }
            return self.ty(t).object_flags & of::IS_UNKNOWN_LIKE_UNION != 0;
        }
        false
    }

    // Normalization.

    pub(crate) fn get_normalized_type(&mut self, mut t: TypeId, writing: bool) -> TypeId {
        loop {
            let flags = self.flags(t);
            let next = if self.is_fresh_literal_type(t) {
                self.regular_type_of(t)
            } else if self.is_generic_tuple_type(t) {
                self.get_normalized_tuple_type(t, writing)
            } else if self.object_flags(t) & of::REFERENCE != 0 {
                if self.object(t).node.is_some() {
                    let target = self.object(t).target;
                    let arguments = self.get_type_arguments(t);
                    self.create_type_reference(target, Some(arguments))
                } else {
                    self.get_single_base_for_non_augmenting_subtype(t).unwrap_or(t)
                }
            } else if flags & tf::UNION_OR_INTERSECTION != 0 {
                self.get_normalized_union_or_intersection_type(t, writing)
            } else if flags & tf::SUBSTITUTION != 0 {
                match self.ty(t).data {
                    TypeData::Substitution { base_type, .. } if writing => base_type,
                    _ => self.get_substitution_intersection(t),
                }
            } else if flags & tf::SIMPLIFIABLE != 0 {
                self.get_simplified_type(t, writing)
            } else {
                t
            };
            if next == t {
                return t;
            }
            t = next;
        }
    }

    fn get_normalized_union_or_intersection_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        let reduced = self.get_reduced_type(t);
        if reduced != t {
            return reduced;
        }
        if self.flags(t) & tf::INTERSECTION != 0 && self.should_normalize_intersection(t) {
            let types = self.types_of(t);
            let normalized: Vec<TypeId> = types.iter().map(|&c| self.get_normalized_type(c, writing)).collect();
            if normalized != types {
                return self.get_intersection_type(&normalized);
            }
        }
        t
    }

    fn should_normalize_intersection(&mut self, t: TypeId) -> bool {
        let mut instantiable = false;
        let mut nullable_or_empty = false;
        for c in self.types_of(t) {
            instantiable |= self.flags(c) & tf::INSTANTIABLE != 0;
            nullable_or_empty |= self.flags(c) & tf::NULLABLE != 0 || self.is_empty_anonymous_object_type(c);
            if instantiable && nullable_or_empty {
                return true;
            }
        }
        false
    }

    fn get_normalized_tuple_type(&mut self, t: TypeId, writing: bool) -> TypeId {
        let elements = self.get_element_types(t);
        let normalized: Vec<TypeId> = elements
            .iter()
            .map(|&e| {
                if self.flags(e) & tf::SIMPLIFIABLE != 0 {
                    self.get_simplified_type(e, writing)
                } else {
                    e
                }
            })
            .collect();
        if normalized[..] != elements[..] {
            let target = self.object(t).target;
            self.create_normalized_tuple_type(target, normalized)
        } else {
            t
        }
    }

    pub(crate) fn get_single_base_for_non_augmenting_subtype(&mut self, t: TypeId) -> Option<TypeId> {
        if self.object_flags(t) & of::REFERENCE == 0 {
            return None;
        }
        let target = self.object(t).target;
        if self.object_flags(target) & of::CLASS_OR_INTERFACE == 0 {
            return None;
        }
        if self.object_flags(t) & of::IDENTICAL_BASE_TYPE_CALCULATED != 0 {
            return (self.object_flags(t) & of::IDENTICAL_BASE_TYPE_EXISTS != 0)
                .then(|| self.object(t).cached_equivalent_base_type);
        }
        self.ty_mut(t).object_flags |= of::IDENTICAL_BASE_TYPE_CALCULATED;
        if self.object_flags(target) & of::CLASS != 0 {
            let node = self.get_base_type_node_of_class(target);
            if node.is_some() {
                let expression = self.expression(node);
                let kind = self.kind(expression);
                if kind != k::IDENTIFIER && kind != k::PROPERTY_ACCESS_EXPRESSION {
                    return None;
                }
            }
        }
        let bases = self.get_base_types(target);
        if bases.len() != 1 {
            return None;
        }
        let symbol = self.ty(t).symbol;
        let members = self.get_members_of_symbol(symbol);
        if self.table_len(members) != 0 {
            return None;
        }
        let parameters = self.object(target).type_parameters.clone().unwrap_or_else(empty_list);
        let arguments = self.get_type_arguments(t);
        let mut base = if parameters.is_empty() {
            bases[0]
        } else {
            let mapper = self.create_type_mapper(parameters.clone(), Some(arguments[..parameters.len()].to_vec().into()));
            self.instantiate_type(bases[0], mapper)
        };
        if arguments.len() > parameters.len() {
            let this = *arguments.last().expect("a this argument");
            base = self.get_type_with_this_argument(base, this, false);
        }
        self.ty_mut(t).object_flags |= of::IDENTICAL_BASE_TYPE_EXISTS;
        self.object_mut(t).cached_equivalent_base_type = base;
        Some(base)
    }

    // The comparison.

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_type_related_to(
        &mut self,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        error_node: Node,
        head: Option<Message>,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let size = self.relation_cache(relation).len() as i64;
        let mut r = Rel {
            relation,
            error_node,
            error_info: None,
            related_info: Vec::new(),
            maybe_keys: Vec::new(),
            maybe_keys_set: HashSet::new(),
            source_stack: Vec::new(),
            target_stack: Vec::new(),
            expanding_flags: 0,
            overflow: false,
            override_next: 0,
            skip_parent: 0,
            last_skipped: None,
            incompatible_stack: Vec::new(),
            relation_count: (16_000_000 - size) >> 3,
        };
        let reporting = r.reporting();
        let result = self.is_related_to(&mut r, source, target, RECURSION_BOTH, reporting, head, INTERSECTION_STATE_NONE);
        if !r.incompatible_stack.is_empty() {
            self.report_incompatible_stack(&mut r);
        }
        if r.overflow {
            let key = self.get_relation_key(source, target, INTERSECTION_STATE_NONE, relation, false);
            let overflow = if r.relation_count <= 0 { result::COMPLEXITY_OVERFLOW } else { result::STACK_DEPTH_OVERFLOW };
            self.relation_cache(relation).insert(key, result::FAILED | overflow);
            let message = if r.relation_count <= 0 {
                d::Excessive_complexity_comparing_types_0_and_1
            } else {
                d::Excessive_stack_depth_comparing_types_0_and_1
            };
            let at = if r.error_node.is_some() { r.error_node } else { self.current_node };
            let a = self.type_to_string(source);
            let b = self.type_to_string(target);
            let diagnostic = self.diagnostic_for_node(at, message, &[&a, &b]);
            if let Some(output) = output.as_deref_mut() {
                output.errors.push(diagnostic.clone());
            }
            self.add_diagnostic(diagnostic);
        } else if let Some(mut info) = r.error_info.take() {
            if let Some(head_chain) = chain {
                let mut joined = head_chain.clone();
                concatenate_chains(&mut joined, info);
                info = joined;
            }
            let mut related = Vec::new();
            let source_symbol = self.ty(source).symbol;
            if head.is_some() && r.error_node.is_some() && result == FALSE && source_symbol != 0 {
                let originating = self.links(source_symbol).originating_import;
                if originating.is_some() && !u::is_import_call(self.tree(originating), originating.id) {
                    let link_target = self.links(source_symbol).target;
                    let t = self.get_type_of_symbol(link_target);
                    if self.check_type_related_to(t, target, relation, Node::NONE, None, None, None) {
                        related.push(self.diagnostic_for_node(
                            originating,
                            d::Type_originates_at_this_import_A_namespace_style_import_cannot_be_called_or_constructed_and_will_cause_a_failure_at_runtime_Consider_using_a_default_import_or_import_require_here_instead,
                            &[],
                        ));
                    }
                }
            }
            let mut diagnostic = self.diagnostic_for_node_from_chain(r.error_node, info);
            diagnostic.related = related;
            diagnostic.related.append(&mut r.related_info);
            let skip = output.as_deref().is_some_and(|o| o.skip_logging);
            if let Some(output) = output.as_deref_mut() {
                output.errors.push(diagnostic.clone());
            }
            if !skip {
                self.add_diagnostic(diagnostic);
            }
        }
        result != FALSE
    }

    fn capture_errors(&self, r: &Rel) -> SavedErrors {
        SavedErrors {
            error_info: r.error_info.clone(),
            last_skipped: r.last_skipped,
            incompatible_stack: r.incompatible_stack.clone(),
            override_next: r.override_next,
            skip_parent: r.skip_parent,
            related: r.related_info.clone(),
        }
    }

    fn reset_errors(&self, r: &mut Rel, saved: &SavedErrors) {
        r.error_info = saved.error_info.clone();
        r.last_skipped = saved.last_skipped;
        r.incompatible_stack = saved.incompatible_stack.clone();
        r.override_next = saved.override_next;
        r.skip_parent = saved.skip_parent;
        r.related_info = saved.related.clone();
    }

    fn report_incompatible_error(&mut self, r: &mut Rel, message: Message, args: Vec<Vec<u16>>) {
        r.override_next += 1;
        r.last_skipped = None;
        r.incompatible_stack.push((message, args));
    }

    fn report_incompatible_stack(&mut self, r: &mut Rel) {
        let mut stack = std::mem::take(&mut r.incompatible_stack);
        let info = r.last_skipped.take();
        if stack.len() == 1 {
            let (message, args) = stack.pop().expect("one entry");
            self.report_error(r, message, &args);
            if let Some((s, t)) = info {
                self.report_relation_error(r, None, s, t);
            }
            return;
        }
        let mut path: Vec<u16> = Vec::new();
        let mut secondary: Vec<(Message, Vec<Vec<u16>>)> = Vec::new();
        while let Some((message, args)) = stack.pop() {
            let code = message.code;
            if code == d::Types_of_property_0_are_incompatible.code {
                if path.starts_with(&utf16("new ")) {
                    path.insert(0, u16::from(b'('));
                    path.push(u16::from(b')'));
                }
                let name = args[0].clone();
                if path.is_empty() {
                    path = name;
                } else if rustaco_ts_syntax::chars::is_identifier_text(&name, self.program.options.emit_script_target()) {
                    path.push(u16::from(b'.'));
                    path.extend(name);
                } else if name.first() == Some(&u16::from(b'[')) && name.last() == Some(&u16::from(b']')) {
                    path.extend(name);
                } else {
                    path.push(u16::from(b'['));
                    path.extend(name);
                    path.push(u16::from(b']'));
                }
            } else if code == d::Call_signature_return_types_0_and_1_are_incompatible.code
                || code == d::Construct_signature_return_types_0_and_1_are_incompatible.code
                || code == d::Call_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code
                || code == d::Construct_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code
            {
                if path.is_empty() {
                    let mapped = if code == d::Call_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code {
                        d::Call_signature_return_types_0_and_1_are_incompatible
                    } else if code
                        == d::Construct_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code
                    {
                        d::Construct_signature_return_types_0_and_1_are_incompatible
                    } else {
                        message
                    };
                    secondary.insert(0, (mapped, args));
                } else {
                    let construct = code == d::Construct_signature_return_types_0_and_1_are_incompatible.code
                        || code == d::Construct_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code;
                    let no_arguments = code
                        == d::Call_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code
                        || code == d::Construct_signatures_with_no_arguments_have_incompatible_return_types_0_and_1.code;
                    let mut next = if construct { utf16("new ") } else { Vec::new() };
                    next.extend(&path);
                    next.push(u16::from(b'('));
                    if !no_arguments {
                        next.extend(utf16("..."));
                    }
                    next.push(u16::from(b')'));
                    path = next;
                }
            } else {
                secondary.insert(0, (message, args));
            }
        }
        if !path.is_empty() {
            let message = if path.last() == Some(&u16::from(b')')) {
                d::The_types_returned_by_0_are_incompatible_between_these_types
            } else {
                d::The_types_of_0_are_incompatible_between_these_types
            };
            self.report_error(r, message, &[path]);
        } else if !secondary.is_empty() {
            secondary.remove(0);
        }
        for (message, args) in secondary {
            self.chain_error(r, message, &args);
        }
        if let Some((s, t)) = info {
            self.report_relation_error(r, None, s, t);
        }
    }

    /// `reportError`.
    fn report_error(&mut self, r: &mut Rel, message: Message, args: &[Vec<u16>]) {
        if !r.incompatible_stack.is_empty() {
            self.report_incompatible_stack(r);
        }
        if is_elided_in_compatibility_pyramid(message) {
            return;
        }
        self.chain_error(r, message, args);
    }

    fn chain_error(&mut self, r: &mut Rel, message: Message, args: &[Vec<u16>]) {
        if r.skip_parent == 0 {
            let args: Vec<&[u16]> = args.iter().map(|a| a.as_slice()).collect();
            r.error_info = Some(MessageChain::chain(r.error_info.take(), message, &args));
        } else {
            r.skip_parent -= 1;
        }
    }

    fn report_parent_skipped_error(&mut self, r: &mut Rel, message: Message, args: &[Vec<u16>]) {
        self.report_error(r, message, args);
        r.skip_parent += 1;
    }

    fn report_relation_error(&mut self, r: &mut Rel, message: Option<Message>, source: TypeId, target: TypeId) {
        if !r.incompatible_stack.is_empty() {
            self.report_incompatible_stack(r);
        }
        let (source_type, target_type) = self.get_type_names_for_error_display(source, target);
        let mut generalized = source;
        let mut generalized_type = source_type.clone();
        if self.flags(target) & tf::NEVER == 0
            && self.is_literal_type(source)
            && !self.type_could_have_top_level_singleton_types(target)
        {
            generalized = self.get_base_type_of_literal_type(source);
            generalized_type = self.get_type_name_for_error_display(generalized);
        }
        let target_flags = match self.ty(target).data {
            TypeData::IndexedAccess { object_type, .. } if self.flags(source) & tf::INDEXED_ACCESS == 0 => {
                self.flags(object_type)
            }
            _ => self.flags(target),
        };
        if target_flags & tf::TYPE_PARAMETER != 0
            && target != self.intrinsics.marker_super_for_check
            && target != self.intrinsics.marker_sub_for_check
        {
            let constraint = self.get_base_constraint_of_type(target);
            let mut needs_original = false;
            if constraint != 0
                && (self.is_type_assignable_to(generalized, constraint) || {
                    needs_original = self.is_type_assignable_to(source, constraint);
                    needs_original
                })
            {
                let first = if needs_original { source_type.clone() } else { generalized_type.clone() };
                let c = self.type_to_string(constraint);
                self.report_error(
                    r,
                    d::_0_is_assignable_to_the_constraint_of_type_1_but_1_could_be_instantiated_with_a_different_subtype_of_constraint_2,
                    &[first, target_type.clone(), c],
                );
            } else {
                r.error_info = None;
                self.report_error(
                    r,
                    d::_0_could_be_instantiated_with_an_arbitrary_type_which_could_be_unrelated_to_1,
                    &[target_type.clone(), generalized_type.clone()],
                );
            }
        }
        let exact = self.program.options.exact_optional_property_types;
        let message = match message {
            None => {
                if r.relation == Relation::Comparable {
                    d::Type_0_is_not_comparable_to_type_1
                } else if source_type == target_type {
                    d::Type_0_is_not_assignable_to_type_1_Two_different_types_with_this_name_exist_but_they_are_unrelated
                } else if exact && !self.get_exact_optional_unassignable_properties(source, target).is_empty() {
                    d::Type_0_is_not_assignable_to_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties
                } else {
                    if self.flags(source) & tf::STRING_LITERAL != 0 && self.flags(target) & tf::UNION != 0 {
                        if let Some(suggested) = self.get_suggested_type_for_nonexistent_string_literal_type(source, target) {
                            let s = self.type_to_string(suggested);
                            self.report_error(
                                r,
                                d::Type_0_is_not_assignable_to_type_1_Did_you_mean_2,
                                &[generalized_type, target_type, s],
                            );
                            return;
                        }
                    }
                    d::Type_0_is_not_assignable_to_type_1
                }
            }
            Some(m)
                if m.code == d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1.code
                    && exact
                    && !self.get_exact_optional_unassignable_properties(source, target).is_empty() =>
            {
                d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties
            }
            Some(m) => m,
        };
        self.report_error(r, message, &[generalized_type, target_type]);
    }

    fn get_suggested_type_for_nonexistent_string_literal_type(&mut self, source: TypeId, target: TypeId) -> Option<TypeId> {
        let candidates: Vec<TypeId> =
            self.types_of(target).into_iter().filter(|&c| self.flags(c) & tf::STRING_LITERAL != 0).collect();
        let name = match self.literal_value(source) {
            Some(LiteralValue::String(a)) => self.atoms.get(*a).to_vec(),
            _ => return None,
        };
        let mut search = rustaco_ts_syntax::spelling::SpellingSearch::new(&name);
        let mut best = None;
        for c in candidates {
            if let Some(LiteralValue::String(a)) = self.literal_value(c) {
                let candidate = self.atoms.get(*a);
                if search.is_closer(candidate) {
                    best = Some(c);
                }
            }
        }
        best
    }

    pub(crate) fn get_type_names_for_error_display(&mut self, left: TypeId, right: TypeId) -> (Vec<u16>, Vec<u16>) {
        let mut l = self.type_name_for_symbol_context(left);
        let mut rr = self.type_name_for_symbol_context(right);
        if l == rr {
            l = self.get_type_name_for_error_display(left);
            rr = self.get_type_name_for_error_display(right);
        }
        (l, rr)
    }

    fn type_name_for_symbol_context(&mut self, t: TypeId) -> Vec<u16> {
        let symbol = self.ty(t).symbol;
        if self.symbol_value_declaration_is_context_sensitive(symbol) {
            let declaration = self.symbol(symbol).value_declaration;
            self.type_to_string_ex(t, declaration, 0)
        } else {
            self.type_to_string(t)
        }
    }

    pub(crate) fn get_type_name_for_error_display(&mut self, t: TypeId) -> Vec<u16> {
        self.type_to_string_ex(t, Node::NONE, crate::generated::flags::type_format_flags::USE_FULLY_QUALIFIED_TYPE)
    }

    fn symbol_value_declaration_is_context_sensitive(&mut self, symbol: SymbolId) -> bool {
        if symbol == 0 {
            return false;
        }
        let declaration = self.symbol(symbol).value_declaration;
        declaration.is_some()
            && u::is_expression_node(self.tree(declaration), declaration.id)
            && !self.is_context_sensitive(declaration)
    }

    fn type_could_have_top_level_singleton_types(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::BOOLEAN != 0 {
            return false;
        }
        if flags & tf::UNION_OR_INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|c| self.type_could_have_top_level_singleton_types(c));
        }
        if flags & tf::INSTANTIABLE != 0 {
            let constraint = self.get_constraint_of_type(t);
            if constraint != 0 && constraint != t {
                return self.type_could_have_top_level_singleton_types(constraint);
            }
        }
        self.is_unit_type(t) || flags & (tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0
    }

    /// `isLiteralType`.
    pub(crate) fn is_literal_type(&self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::BOOLEAN != 0 {
            true
        } else if flags & tf::UNION != 0 {
            flags & tf::ENUM_LITERAL != 0 || self.union(t).types.iter().all(|&c| self.is_unit_type(c))
        } else {
            self.is_unit_type(t)
        }
    }

    fn get_exact_optional_unassignable_properties(&mut self, source: TypeId, target: TypeId) -> Vec<SymbolId> {
        if self.is_tuple_type(source) && self.is_tuple_type(target) {
            return Vec::new();
        }
        let mut result = Vec::new();
        for property in self.get_properties_of_type(target).iter().copied() {
            let name = self.symbol(property).name;
            let s = self.get_type_of_property_of_type(source, name);
            let t = self.get_type_of_symbol(property);
            if s.is_some_and(|s| self.is_exact_optional_property_mismatch(s, t)) {
                result.push(property);
            }
        }
        result
    }

    fn is_exact_optional_property_mismatch(&mut self, source: TypeId, target: TypeId) -> bool {
        self.maybe_type_of_kind(source, tf::UNDEFINED) && self.contains_missing_type(target)
    }

    fn try_elaborate_errors_for_primitives_and_objects(&mut self, r: &mut Rel, source: TypeId, target: TypeId) {
        let a = self.type_name_for_symbol_context(source);
        let b = self.type_name_for_symbol_context(target);
        let i = &self.intrinsics;
        let (string, number, boolean, es_symbol) = (i.string, i.number, i.boolean, i.es_symbol);
        if self.global_string_type == source && string == target
            || self.global_number_type == source && number == target
            || self.global_boolean_type == source && boolean == target
            || es_symbol == target && self.get_global_es_symbol_type() == source
        {
            self.report_error(r, d::_0_is_a_primitive_but_1_is_a_wrapper_object_Prefer_using_0_when_possible, &[b, a]);
        }
    }

    fn try_elaborate_array_like_errors(&mut self, r: &mut Rel, source: TypeId, target: TypeId, report: bool) -> bool {
        if self.is_tuple_type(source) {
            if self.is_tuple_readonly(source) && self.is_mutable_array_or_tuple(target) {
                if report {
                    self.report_readonly_to_mutable(r, source, target);
                }
                return false;
            }
            return self.is_array_or_tuple_type(target);
        }
        if self.is_readonly_array_type(source) && self.is_mutable_array_or_tuple(target) {
            if report {
                self.report_readonly_to_mutable(r, source, target);
            }
            return false;
        }
        if self.is_tuple_type(target) {
            return self.is_array_type(source);
        }
        true
    }

    fn report_readonly_to_mutable(&mut self, r: &mut Rel, source: TypeId, target: TypeId) {
        let a = self.type_to_string(source);
        let b = self.type_to_string(target);
        self.report_error(r, d::The_type_0_is_readonly_and_cannot_be_assigned_to_the_mutable_type_1, &[a, b]);
    }

    #[allow(clippy::too_many_arguments)]
    fn is_related_to(
        &mut self,
        r: &mut Rel,
        original_source: TypeId,
        original_target: TypeId,
        recursion_flags: u32,
        report: bool,
        head: Option<Message>,
        intersection_state: u32,
    ) -> i32 {
        if original_source == original_target {
            return TRUE;
        }
        let relation = r.relation;
        if self.flags(original_source) & tf::OBJECT != 0 && self.flags(original_target) & tf::PRIMITIVE != 0 {
            let simple = relation == Relation::Comparable
                && self.flags(original_target) & tf::NEVER == 0
                && self.is_simple_type_related_to(original_target, original_source, relation, None)
                || self.is_simple_type_related_to(
                    original_source,
                    original_target,
                    relation,
                    if report { Some(&mut *r) } else { None },
                );
            if simple {
                return TRUE;
            }
            if report {
                self.report_error_results(r, original_source, original_target, original_source, original_target, head);
            }
            return FALSE;
        }
        let source = self.get_normalized_type(original_source, false);
        let mut target = self.get_normalized_type(original_target, true);
        if source == target {
            return TRUE;
        }
        if relation == Relation::Identity {
            if self.flags(source) != self.flags(target) {
                return FALSE;
            }
            if self.flags(source) & tf::SINGLETON != 0 {
                return TRUE;
            }
            return self.recursive_type_related_to(r, source, target, false, INTERSECTION_STATE_NONE, recursion_flags);
        }
        if self.flags(source) & tf::TYPE_PARAMETER != 0 && self.get_constraint_of_type(source) == target {
            return TRUE;
        }
        if self.flags(source) & tf::DEFINITELY_NON_NULLABLE != 0 && self.flags(target) & tf::UNION != 0 {
            let types = self.types_of(target);
            let candidate = if types.len() == 2 && self.flags(types[0]) & tf::NULLABLE != 0 {
                Some(types[1])
            } else if types.len() == 3
                && self.flags(types[0]) & tf::NULLABLE != 0
                && self.flags(types[1]) & tf::NULLABLE != 0
            {
                Some(types[2])
            } else {
                None
            };
            if let Some(candidate) = candidate.filter(|&c| self.flags(c) & tf::NULLABLE == 0) {
                target = self.get_normalized_type(candidate, true);
                if source == target {
                    return TRUE;
                }
            }
        }
        if relation == Relation::Comparable
            && self.flags(target) & tf::NEVER == 0
            && self.is_simple_type_related_to(target, source, relation, None)
            || self.is_simple_type_related_to(source, target, relation, if report { Some(&mut *r) } else { None })
        {
            return TRUE;
        }
        if self.flags(source) & tf::STRUCTURED_OR_INSTANTIABLE != 0
            || self.flags(target) & tf::STRUCTURED_OR_INSTANTIABLE != 0
        {
            let excess_checks = intersection_state & INTERSECTION_STATE_TARGET == 0
                && self.is_object_literal_type(source)
                && self.object_flags(source) & of::FRESH_LITERAL != 0;
            if excess_checks && self.has_excess_properties(r, source, target, report) {
                if report {
                    let shown = if self.ty(original_target).alias.is_some() { original_target } else { target };
                    self.report_relation_error(r, head, source, shown);
                }
                return FALSE;
            }
            let common_checks = (relation != Relation::Comparable || self.is_unit_type(source))
                && intersection_state & INTERSECTION_STATE_TARGET == 0
                && self.flags(source) & (tf::PRIMITIVE | tf::OBJECT | tf::INTERSECTION) != 0
                && source != self.global_object_type
                && self.flags(target) & (tf::OBJECT | tf::INTERSECTION) != 0
                && self.is_weak_type(target)
                && (!self.get_properties_of_type(source).is_empty() || self.type_has_call_or_construct_signatures(source));
            let jsx = self.object_flags(source) & of::JSX_ATTRIBUTES != 0;
            if common_checks && !self.has_common_properties(source, target, jsx) {
                if report {
                    let shown_source = if self.ty(original_source).alias.is_some() { original_source } else { source };
                    let shown_target = if self.ty(original_target).alias.is_some() { original_target } else { target };
                    let a = self.type_to_string(shown_source);
                    let b = self.type_to_string(shown_target);
                    let calls = self.get_signatures_of_type(source, false);
                    let constructs = self.get_signatures_of_type(source, true);
                    let mut callable = false;
                    if !calls.is_empty() {
                        let returned = self.get_return_type_of_signature(calls[0]);
                        callable = self.is_related_to(r, returned, target, RECURSION_SOURCE, false, None, 0) != FALSE;
                    }
                    if !callable && !constructs.is_empty() {
                        let returned = self.get_return_type_of_signature(constructs[0]);
                        callable = self.is_related_to(r, returned, target, RECURSION_SOURCE, false, None, 0) != FALSE;
                    }
                    let message = if callable {
                        d::Value_of_type_0_has_no_properties_in_common_with_type_1_Did_you_mean_to_call_it
                    } else {
                        d::Type_0_has_no_properties_in_common_with_type_1
                    };
                    self.report_error(r, message, &[a, b]);
                }
                return FALSE;
            }
            let skip_caching = self.flags(source) & tf::UNION != 0
                && self.union(source).types.len() < 4
                && self.flags(target) & tf::UNION == 0
                || self.flags(target) & tf::UNION != 0
                    && self.union(target).types.len() < 4
                    && self.flags(source) & tf::STRUCTURED_OR_INSTANTIABLE == 0;
            let related = if skip_caching {
                self.union_or_intersection_related_to(r, source, target, report, intersection_state)
            } else {
                self.recursive_type_related_to(r, source, target, report, intersection_state, recursion_flags)
            };
            if related != FALSE {
                return related;
            }
        }
        if report {
            self.report_error_results(r, original_source, original_target, source, target, head);
        }
        FALSE
    }

    fn report_error_results(
        &mut self,
        r: &mut Rel,
        original_source: TypeId,
        original_target: TypeId,
        source: TypeId,
        target: TypeId,
        head: Option<Message>,
    ) {
        let source_has_base = self.get_single_base_for_non_augmenting_subtype(original_source).is_some();
        let target_has_base = self.get_single_base_for_non_augmenting_subtype(original_target).is_some();
        let source = if self.ty(original_source).alias.is_some() || source_has_base { original_source } else { source };
        let target = if self.ty(original_target).alias.is_some() || target_has_base { original_target } else { target };
        let mut maybe_suppress = r.override_next > 0;
        if maybe_suppress {
            r.override_next -= 1;
        }
        if self.flags(source) & tf::OBJECT != 0 && self.flags(target) & tf::OBJECT != 0 {
            let before = r.error_info.clone();
            self.try_elaborate_array_like_errors(r, source, target, true);
            if r.error_info != before {
                maybe_suppress = r.error_info.is_some();
            }
        }
        if self.flags(source) & tf::OBJECT != 0 && self.flags(target) & tf::PRIMITIVE != 0 {
            self.try_elaborate_errors_for_primitives_and_objects(r, source, target);
        } else if self.ty(source).symbol != 0
            && self.flags(source) & tf::OBJECT != 0
            && self.global_object_type == source
        {
            self.report_error(
                r,
                d::The_Object_type_is_assignable_to_very_few_other_types_Did_you_mean_to_use_the_any_type_instead,
                &[],
            );
        } else if self.object_flags(source) & of::JSX_ATTRIBUTES != 0 && self.flags(target) & tf::INTERSECTION != 0 {
            let node = r.error_node;
            if node.is_some() {
                let attributes = self.jsx_type("IntrinsicAttributes", node);
                let class_attributes = self.jsx_type("IntrinsicClassAttributes", node);
                let types = self.types_of(target);
                if !self.is_error_type(attributes)
                    && !self.is_error_type(class_attributes)
                    && (types.contains(&attributes) || types.contains(&class_attributes))
                {
                    return;
                }
            }
        } else {
            r.error_info = self.elaborate_never_intersection(r.error_info.take(), original_target);
        }
        if head.is_none() && maybe_suppress {
            let saved = self.capture_errors(r);
            self.report_relation_error(r, head, source, target);
            let canonical = match &r.error_info {
                Some(info) if Some(info) != saved.error_info.as_ref() => Some((info.code, info.text.clone())),
                _ => None,
            };
            self.reset_errors(r, &saved);
            if let (Some(canonical), Some(info)) = (canonical, r.error_info.as_mut()) {
                info.canonical_head = Some(Box::new(canonical));
            }
            r.last_skipped = Some((source, target));
            return;
        }
        self.report_relation_error(r, head, source, target);
        if self.flags(source) & tf::TYPE_PARAMETER != 0 {
            let symbol = self.ty(source).symbol;
            let declaration = (symbol != 0).then(|| self.symbol(symbol).declarations.first().copied()).flatten();
            if let Some(declaration) = declaration {
                if self.get_constraint_of_type(source) == 0 {
                    let synthetic = self.clone_type_parameter(source);
                    let mapper = self.create_unary_mapper(source, synthetic);
                    let constraint = self.instantiate_type(target, mapper);
                    self.type_parameter_mut(synthetic).constraint = constraint;
                    if self.has_non_circular_base_constraint(synthetic) {
                        let text = self.type_to_string_ex(target, declaration, 0);
                        let related = self.diagnostic_for_node(
                            declaration,
                            d::This_type_parameter_might_need_an_extends_0_constraint,
                            &[&text],
                        );
                        r.related_info.push(related);
                    }
                }
            }
        }
    }

    fn get_type_of_property_in_types(&mut self, types: &[TypeId], name: Atom) -> TypeId {
        let mut property_types = Vec::new();
        for &t in types {
            let t = self.get_apparent_type(t);
            let property = if self.flags(t) & tf::UNION_OR_INTERSECTION != 0 {
                self.get_property_of_union_or_intersection_type(t, name, false)
            } else {
                self.get_property_of_object_type(t, name)
            };
            let property_type = if property != 0 {
                self.get_type_of_symbol(property)
            } else {
                match self.get_applicable_index_info_for_name(t, name) {
                    Some(info) => self.index_infos[info as usize].type_,
                    None => self.intrinsics.undefined,
                }
            };
            property_types.push(property_type);
        }
        self.get_union_type(&property_types)
    }

    fn has_excess_properties(&mut self, r: &mut Rel, source: TypeId, target: TypeId, report: bool) -> bool {
        if !self.is_excess_property_check_target(target)
            || !self.program.options.no_implicit_any() && self.object_flags(target) & of::JS_LITERAL != 0
        {
            return false;
        }
        let jsx = self.object_flags(source) & of::JSX_ATTRIBUTES != 0;
        let relation = r.relation;
        if (relation == Relation::Assignable || relation == Relation::Comparable) && {
            let object = self.global_object_type;
            self.is_type_subset_of(object, target) || !jsx && self.is_empty_object_type(target)
        } {
            return false;
        }
        let mut reduced_target = target;
        let mut check_types = None;
        if self.flags(target) & tf::UNION != 0 {
            reduced_target = match self.find_matching_discriminant_type(source, target, Comparer::Relation) {
                Some(t) => t,
                None => self.filter_primitives_if_contains_non_primitive(target),
            };
            check_types = Some(if self.flags(reduced_target) & tf::UNION != 0 {
                self.types_of(reduced_target)
            } else {
                vec![reduced_target]
            });
        }
        let source_symbol = self.ty(source).symbol;
        for property in self.get_properties_of_type(source).iter().copied() {
            if !self.should_check_as_excess_property(property, source_symbol) || self.is_ignored_jsx_property(source, property)
            {
                continue;
            }
            let name = self.symbol(property).name;
            if !self.is_known_property(reduced_target, name, jsx) {
                if report {
                    let error_target = self.filter_type(reduced_target, |c, t| c.is_excess_property_check_target(t));
                    let error_node = r.error_node;
                    if self.is_jsx_context(error_node) {
                        self.report_unknown_jsx_attribute(r, property, error_target);
                        return true;
                    }
                    let declaration = if source_symbol != 0 {
                        self.symbol(source_symbol).declarations.first().copied().unwrap_or(Node::NONE)
                    } else {
                        Node::NONE
                    };
                    let value = self.symbol(property).value_declaration;
                    let mut suggestion = None;
                    if value.is_some()
                        && self.find_ancestor(value, |_, n| n == declaration).is_some()
                        && self.source_file_of(declaration) == self.source_file_of(error_node)
                    {
                        let property_name = self.name_of_declaration(value);
                        r.error_node = property_name;
                        if property_name.is_some() && self.kind(property_name) == k::IDENTIFIER {
                            suggestion = self.get_suggestion_for_nonexistent_property(property_name, error_target);
                        }
                    }
                    let a = self.symbol_to_string(property);
                    let b = self.type_to_string(error_target);
                    match suggestion {
                        Some(s) => self.report_parent_skipped_error(
                            r,
                            d::Object_literal_may_only_specify_known_properties_but_0_does_not_exist_in_type_1_Did_you_mean_to_write_2,
                            &[a, b, s],
                        ),
                        None => self.report_parent_skipped_error(
                            r,
                            d::Object_literal_may_only_specify_known_properties_and_0_does_not_exist_in_type_1,
                            &[a, b],
                        ),
                    }
                }
                return true;
            }
            if let Some(check_types) = &check_types {
                let t = self.get_type_of_symbol(property);
                let expected = self.get_type_of_property_in_types(check_types, name);
                if self.is_related_to(r, t, expected, RECURSION_BOTH, report, None, 0) == FALSE {
                    if report {
                        let a = self.symbol_to_string(property);
                        self.report_incompatible_error(r, d::Types_of_property_0_are_incompatible, vec![a]);
                    }
                    return true;
                }
            }
        }
        false
    }

    fn report_unknown_jsx_attribute(&mut self, r: &mut Rel, property: SymbolId, target: TypeId) {
        let value = self.symbol(property).value_declaration;
        if value.is_some()
            && self.kind(value) == k::JSX_ATTRIBUTE
            && self.source_file_of(r.error_node) == self.source_file_of(value)
        {
            r.error_node = self.name(value);
        }
        let name = self.symbol_to_string(property);
        let target_name = self.type_to_string(target);
        let properties = self.get_properties_of_type(target).to_vec();
        let written = String::from_utf16_lossy(&name);
        let specific = match written.as_str() {
            "for" => Some("htmlFor"),
            "class" => Some("className"),
            _ => None,
        };
        let mut suggestion = 0;
        if let Some(specific) = specific {
            let atom = self.atom(specific);
            suggestion = properties.iter().copied().find(|&p| self.symbol(p).name == atom).unwrap_or(0);
        }
        if suggestion == 0 {
            suggestion = self.get_spelling_suggestion_for_name(&name, &properties, sf::VALUE);
        }
        if suggestion != 0 {
            let suggestion = self.symbol_to_string(suggestion);
            self.report_error(r, d::Property_0_does_not_exist_on_type_1_Did_you_mean_2, &[name, target_name, suggestion]);
        } else {
            self.report_error(r, d::Property_0_does_not_exist_on_type_1, &[name, target_name]);
        }
    }

    fn is_jsx_context(&mut self, node: Node) -> bool {
        let parent = self.parent(node);
        let is_opening = |c: &Self, n: Node| {
            n.is_some() && matches!(c.kind(n), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT)
        };
        self.kind(node) == k::JSX_ATTRIBUTES || is_opening(self, node) || is_opening(self, parent)
    }

    fn get_suggestion_for_nonexistent_property(&mut self, name: Node, containing: TypeId) -> Option<Vec<u16>> {
        let properties = self.get_properties_of_type(containing).to_vec();
        let text = self.text_u16(name);
        let symbol = self.get_spelling_suggestion_for_name(text, &properties, sf::VALUE);
        (symbol != 0).then(|| self.atoms.get(self.symbol(symbol).name).to_vec())
    }

    fn should_check_as_excess_property(&mut self, property: SymbolId, container: SymbolId) -> bool {
        let value = self.symbol(property).value_declaration;
        value.is_some() && container != 0 && {
            let c = self.symbol(container).value_declaration;
            // The made up `children` declaration stands in the attributes themselves.
            c.is_some() && (self.parent(value) == c || value == c && self.kind(c) == k::JSX_ATTRIBUTES)
        }
    }

    fn is_ignored_jsx_property(&mut self, source: TypeId, property: SymbolId) -> bool {
        self.object_flags(source) & of::JSX_ATTRIBUTES != 0
            && self.atoms.get(self.symbol(property).name).contains(&u16::from(b'-'))
    }

    pub(crate) fn is_known_property(&mut self, target: TypeId, name: Atom, jsx: bool) -> bool {
        let flags = self.flags(target);
        if flags & tf::OBJECT != 0
            && (self.get_property_of_object_type(target, name) != 0
                || self.get_applicable_index_info_for_name(target, name).is_some()
                || self.is_late_bound_name(name) && {
                    let string = self.intrinsics.string;
                    self.get_index_info_of_type(target, string).is_some()
                }
                || jsx && self.atoms.get(name).contains(&u16::from(b'-')))
        {
            return true;
        }
        if flags & tf::SUBSTITUTION != 0 {
            if let TypeData::Substitution { base_type, .. } = self.ty(target).data {
                return self.is_known_property(base_type, name, jsx);
            }
        }
        if flags & tf::UNION_OR_INTERSECTION != 0 && self.is_excess_property_check_target(target) {
            return self.types_of(target).into_iter().any(|c| self.is_known_property(c, name, jsx));
        }
        false
    }

    pub(crate) fn is_excess_property_check_target(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        flags & tf::OBJECT != 0 && self.object_flags(t) & of::OBJECT_LITERAL_PATTERN_WITH_COMPUTED_PROPERTIES == 0
            || flags & tf::NON_PRIMITIVE != 0
            || flags & tf::SUBSTITUTION != 0
                && match self.ty(t).data {
                    TypeData::Substitution { base_type, .. } => self.is_excess_property_check_target(base_type),
                    _ => false,
                }
            || flags & tf::UNION != 0 && self.types_of(t).into_iter().any(|c| self.is_excess_property_check_target(c))
            || flags & tf::INTERSECTION != 0
                && self.types_of(t).into_iter().all(|c| self.is_excess_property_check_target(c))
    }

    fn union_or_intersection_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let relation = r.relation;
        if self.flags(source) & tf::UNION != 0 {
            if self.flags(target) & tf::UNION != 0 {
                let origin = self.union(source).origin;
                if origin != 0
                    && self.flags(origin) & tf::INTERSECTION != 0
                    && self.ty(target).alias.is_some()
                    && self.types_of(origin).contains(&target)
                {
                    return TRUE;
                }
                let target_origin = self.union(target).origin;
                if target_origin != 0
                    && self.flags(target_origin) & tf::UNION != 0
                    && self.ty(source).alias.is_some()
                    && self.types_of(target_origin).contains(&source)
                {
                    return TRUE;
                }
            }
            let report = report && self.flags(source) & tf::PRIMITIVE == 0;
            return if relation == Relation::Comparable {
                self.some_type_related_to_type(r, source, target, report, intersection_state)
            } else {
                self.each_type_related_to_type(r, source, target, report, intersection_state)
            };
        }
        if self.flags(target) & tf::UNION != 0 {
            let report = report && self.flags(source) & tf::PRIMITIVE == 0 && self.flags(target) & tf::PRIMITIVE == 0;
            let regular = self.get_regular_type_of_object_literal(source);
            return self.type_related_to_some_type(r, regular, target, report, intersection_state);
        }
        if self.flags(target) & tf::INTERSECTION != 0 {
            return self.type_related_to_each_type(r, source, target, report, INTERSECTION_STATE_TARGET);
        }
        let mut source = source;
        if relation == Relation::Comparable && self.flags(target) & tf::PRIMITIVE != 0 {
            let types = self.types_of(source);
            let constraints: Vec<TypeId> = types
                .iter()
                .map(|&t| {
                    if self.flags(t) & tf::INSTANTIABLE != 0 {
                        let c = self.get_base_constraint_of_type(t);
                        if c != 0 {
                            c
                        } else {
                            self.intrinsics.unknown
                        }
                    } else {
                        t
                    }
                })
                .collect();
            if constraints != types {
                source = self.get_intersection_type(&constraints);
                if self.flags(source) & tf::NEVER != 0 {
                    return FALSE;
                }
                if self.flags(source) & tf::INTERSECTION == 0 {
                    let a = self.is_related_to(r, source, target, RECURSION_SOURCE, false, None, 0);
                    if a != FALSE {
                        return a;
                    }
                    return self.is_related_to(r, target, source, RECURSION_SOURCE, false, None, 0);
                }
            }
        }
        self.some_type_related_to_type(r, source, target, false, INTERSECTION_STATE_SOURCE)
    }

    fn each_type_related_to_some_type(&mut self, r: &mut Rel, source: TypeId, target: TypeId) -> i32 {
        let mut result = TRUE;
        for s in self.types_of(source) {
            let related = self.type_related_to_some_type(r, s, target, false, INTERSECTION_STATE_NONE);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn type_related_to_some_type(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let targets = self.types_of(target);
        let relation = r.relation;
        if self.flags(target) & tf::UNION != 0 {
            if targets.contains(&source) {
                return TRUE;
            }
            let s = self.flags(source);
            if relation != Relation::Comparable
                && self.object_flags(target) & of::PRIMITIVE_UNION != 0
                && s & tf::ENUM_LITERAL == 0
                && (s & (tf::STRING_LITERAL | tf::BOOLEAN_LITERAL | tf::BIG_INT_LITERAL) != 0
                    || (relation == Relation::Subtype || relation == Relation::StrictSubtype)
                        && s & tf::NUMBER_LITERAL != 0)
            {
                let regular = self.regular_type_of(source);
                let alternate = if source == regular { self.fresh_type_of(source) } else { regular };
                let primitive = if s & tf::STRING_LITERAL != 0 {
                    Some(self.intrinsics.string)
                } else if s & tf::NUMBER_LITERAL != 0 {
                    Some(self.intrinsics.number)
                } else if s & tf::BIG_INT_LITERAL != 0 {
                    Some(self.intrinsics.bigint)
                } else {
                    None
                };
                return if primitive.is_some_and(|p| targets.contains(&p)) || alternate != 0 && targets.contains(&alternate)
                {
                    TRUE
                } else {
                    FALSE
                };
            }
            if let Some(matching) = self.get_matching_union_constituent_for_type(target, source) {
                let related = self.is_related_to(r, source, matching, RECURSION_TARGET, false, None, intersection_state);
                if related != FALSE {
                    return related;
                }
            }
        }
        for &t in &targets {
            let related = self.is_related_to(r, source, t, RECURSION_TARGET, false, None, intersection_state);
            if related != FALSE {
                return related;
            }
        }
        if report {
            if let Some(best) = self.get_best_matching_type(source, target, Comparer::Relation) {
                self.is_related_to(r, source, best, RECURSION_TARGET, true, None, intersection_state);
            }
        }
        FALSE
    }

    fn type_related_to_each_type(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let mut result = TRUE;
        for t in self.types_of(target) {
            let related = self.is_related_to(r, source, t, RECURSION_TARGET, report, None, intersection_state);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn some_type_related_to_type(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let sources = self.types_of(source);
        if self.flags(source) & tf::UNION != 0 && sources.contains(&target) {
            return TRUE;
        }
        let len = sources.len();
        for (i, &s) in sources.iter().enumerate() {
            let related =
                self.is_related_to(r, s, target, RECURSION_SOURCE, report && i == len - 1, None, intersection_state);
            if related != FALSE {
                return related;
            }
        }
        FALSE
    }

    fn get_undefined_stripped_target_if_needed(&mut self, source: TypeId, target: TypeId) -> TypeId {
        if self.flags(source) & tf::UNION != 0
            && self.flags(target) & tf::UNION != 0
            && self.flags(self.union(source).types[0]) & tf::UNDEFINED == 0
            && self.flags(self.union(target).types[0]) & tf::UNDEFINED != 0
        {
            return self.extract_types_of_kind(target, !tf::UNDEFINED);
        }
        target
    }

    fn each_type_related_to_type(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let mut result = TRUE;
        let sources = self.types_of(source);
        let stripped = self.get_undefined_stripped_target_if_needed(source, target);
        for (i, &s) in sources.iter().enumerate() {
            if self.flags(stripped) & tf::UNION != 0 {
                let targets = self.types_of(stripped);
                if sources.len() >= targets.len() && sources.len() % targets.len() == 0 {
                    let related = self.is_related_to(
                        r,
                        s,
                        targets[i % targets.len()],
                        RECURSION_BOTH,
                        false,
                        None,
                        intersection_state,
                    );
                    if related != FALSE {
                        result &= related;
                        continue;
                    }
                }
            }
            let related = self.is_related_to(r, s, target, RECURSION_SOURCE, report, None, intersection_state);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn type_arguments_related_to(
        &mut self,
        r: &mut Rel,
        sources: &[TypeId],
        targets: &[TypeId],
        variances: &[u32],
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        if sources.len() != targets.len() && r.relation == Relation::Identity {
            return FALSE;
        }
        let len = sources.len().min(targets.len());
        let mut result = TRUE;
        for i in 0..len {
            let flags = variances.get(i).copied().unwrap_or(vf::COVARIANT);
            let variance = flags & vf::VARIANCE_MASK;
            if variance == vf::INDEPENDENT {
                continue;
            }
            let (s, t) = (sources[i], targets[i]);
            let related = if flags & vf::UNMEASURABLE != 0 {
                if r.relation == Relation::Identity {
                    self.is_related_to(r, s, t, RECURSION_BOTH, false, None, 0)
                } else {
                    self.compare_types_identical(s, t)
                }
            } else if variance == vf::COVARIANT {
                self.is_related_to(r, s, t, RECURSION_BOTH, report, None, intersection_state)
            } else if variance == vf::CONTRAVARIANT {
                self.is_related_to(r, t, s, RECURSION_BOTH, report, None, intersection_state)
            } else if variance == vf::BIVARIANT {
                let related = self.is_related_to(r, t, s, RECURSION_BOTH, false, None, 0);
                if related != FALSE {
                    related
                } else {
                    self.is_related_to(r, s, t, RECURSION_BOTH, report, None, intersection_state)
                }
            } else {
                let mut related = self.is_related_to(r, s, t, RECURSION_BOTH, report, None, intersection_state);
                if related != FALSE {
                    related &= self.is_related_to(r, t, s, RECURSION_BOTH, report, None, intersection_state);
                }
                related
            };
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn recursive_type_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
        recursion_flags: u32,
    ) -> i32 {
        if r.overflow {
            return FALSE;
        }
        let relation = r.relation;
        let key = self.get_relation_key(source, target, intersection_state, relation, false);
        if let Some(entry) = self.relation_cache(relation).get(&key).copied() {
            if !(report && entry & result::FAILED != 0 && entry & result::OVERFLOW == 0) {
                if !self.outofband_variance_marker.is_empty() {
                    let saved = entry & result::REPORTS_MASK;
                    if saved & result::REPORTS_UNMEASURABLE != 0 {
                        self.mark_variance(false);
                    }
                    if saved & result::REPORTS_UNRELIABLE != 0 {
                        self.mark_variance(true);
                    }
                }
                if report && entry & result::OVERFLOW != 0 {
                    let message = if entry & result::COMPLEXITY_OVERFLOW != 0 {
                        d::Excessive_complexity_comparing_types_0_and_1
                    } else {
                        d::Excessive_stack_depth_comparing_types_0_and_1
                    };
                    let a = self.type_to_string(source);
                    let b = self.type_to_string(target);
                    self.report_error(r, message, &[a, b]);
                    r.override_next += 1;
                }
                return if entry & result::SUCCEEDED != 0 { TRUE } else { FALSE };
            }
        }
        if r.relation_count <= 0 {
            r.overflow = true;
            return FALSE;
        }
        if !r.maybe_keys.is_empty() || !r.maybe_keys_set.is_empty() {
            if r.maybe_keys_set.contains(&key) {
                return MAYBE;
            }
            if key.starts_with('*') {
                let broadest = self.get_relation_key(source, target, intersection_state, relation, true);
                if r.maybe_keys_set.contains(&broadest) {
                    return MAYBE;
                }
            }
            if r.source_stack.len() == 100 || r.target_stack.len() == 100 {
                r.overflow = true;
                return FALSE;
            }
        }
        let maybe_start = r.maybe_keys.len();
        r.maybe_keys.push(key.clone());
        r.maybe_keys_set.insert(key.clone());
        let saved_expanding = r.expanding_flags;
        if recursion_flags & RECURSION_SOURCE != 0 {
            r.source_stack.push(source);
            if r.expanding_flags & 1 == 0 && self.is_deeply_nested_type(source, &r.source_stack, 3) {
                r.expanding_flags |= 1;
            }
        }
        if recursion_flags & RECURSION_TARGET != 0 {
            r.target_stack.push(target);
            if r.expanding_flags & 2 == 0 && self.is_deeply_nested_type(target, &r.target_stack, 3) {
                r.expanding_flags |= 2;
            }
        }
        let has_handler = !self.outofband_variance_marker.is_empty();
        if has_handler {
            self.outofband_variance_marker.push(0);
        }
        let related = if r.expanding_flags == 3 {
            MAYBE
        } else {
            self.structured_type_related_to(r, source, target, report, intersection_state)
        };
        let mut propagating = 0;
        if has_handler {
            let inner = self.outofband_variance_marker.pop().unwrap_or(0);
            if inner & vf::UNMEASURABLE != 0 {
                propagating |= result::REPORTS_UNMEASURABLE;
            }
            if inner & vf::UNRELIABLE != 0 {
                propagating |= result::REPORTS_UNRELIABLE;
            }
            if let Some(outer) = self.outofband_variance_marker.last_mut() {
                *outer |= inner;
            }
        }
        if recursion_flags & RECURSION_SOURCE != 0 {
            r.source_stack.pop();
        }
        if recursion_flags & RECURSION_TARGET != 0 {
            r.target_stack.pop();
        }
        r.expanding_flags = saved_expanding;
        if related != FALSE {
            if related == TRUE || r.source_stack.is_empty() && r.target_stack.is_empty() {
                let all = related == TRUE || related == MAYBE;
                self.reset_maybe_stack(r, maybe_start, all, propagating);
            }
        } else {
            self.relation_cache(relation).insert(key, result::FAILED | propagating);
            r.relation_count -= 1;
            self.reset_maybe_stack(r, maybe_start, false, propagating);
        }
        related
    }

    fn reset_maybe_stack(&mut self, r: &mut Rel, start: usize, succeeded: bool, propagating: u32) {
        let keys: Vec<String> = r.maybe_keys.drain(start..).collect();
        for key in keys {
            r.maybe_keys_set.remove(&key);
            if succeeded {
                let relation = r.relation;
                self.relation_cache(relation).insert(key, result::SUCCEEDED | propagating);
                r.relation_count -= 1;
            }
        }
    }

    /// `mappedTypeRelatedTo`, between two generic mapped types.
    fn mapped_type_related_to(&mut self, r: &mut Rel, source: TypeId, target: TypeId, report: bool) -> i32 {
        let relation = r.relation;
        let modifiers_related = relation == Relation::Comparable
            || if relation == Relation::Identity {
                self.get_mapped_type_modifiers(source) == self.get_mapped_type_modifiers(target)
            } else {
                self.get_combined_mapped_type_optionality(source) <= self.get_combined_mapped_type_optionality(target)
            };
        if !modifiers_related {
            return FALSE;
        }
        let target_constraint = self.get_constraint_type_from_mapped_type(target);
        let source_constraint = self.get_constraint_type_from_mapped_type(source);
        let mapper = if self.get_combined_mapped_type_optionality(source) < 0 {
            self.report_unmeasurable_mapper
        } else {
            self.report_unreliable_mapper
        };
        let source_constraint = self.instantiate_type(source_constraint, mapper);
        let result = self.is_related_to(r, target_constraint, source_constraint, RECURSION_BOTH, report, None, 0);
        if result == FALSE {
            return FALSE;
        }
        let from = self.get_type_parameter_from_mapped_type(source);
        let to = self.get_type_parameter_from_mapped_type(target);
        let mapper = self.create_type_mapper(vec![from].into(), Some(vec![to].into()));
        let source_name = self.get_name_type_from_mapped_type(source).map(|t| self.instantiate_type(t, mapper));
        let target_name = self.get_name_type_from_mapped_type(target).map(|t| self.instantiate_type(t, mapper));
        if source_name != target_name {
            return FALSE;
        }
        let template = self.get_template_type_from_mapped_type(source);
        let template = self.instantiate_type(template, mapper);
        let target_template = self.get_template_type_from_mapped_type(target);
        result & self.is_related_to(r, template, target_template, RECURSION_BOTH, report, None, 0)
    }

    fn mark_variance(&mut self, only_unreliable: bool) {
        if let Some(flags) = self.outofband_variance_marker.last_mut() {
            *flags |= if only_unreliable { vf::UNRELIABLE } else { vf::UNMEASURABLE };
        }
    }

    fn structured_type_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let saved = self.capture_errors(r);
        let mut result = self.structured_type_related_to_worker(r, source, target, report, intersection_state, &saved);
        if r.relation != Relation::Identity {
            if result == FALSE
                && (self.flags(source) & tf::INTERSECTION != 0
                    || self.flags(source) & tf::TYPE_PARAMETER != 0 && self.flags(target) & tf::UNION != 0)
            {
                let types = if self.flags(source) & tf::INTERSECTION != 0 { self.types_of(source) } else { vec![source] };
                let target_is_union = self.flags(target) & tf::UNION != 0;
                let constraint = self.get_effective_constraint_of_intersection(&types, target_is_union);
                if constraint != 0 && self.every_type(constraint, |_, c| c != source) {
                    result = self.is_related_to(r, constraint, target, RECURSION_SOURCE, false, None, intersection_state);
                }
            }
            if result != FALSE
                && intersection_state & INTERSECTION_STATE_TARGET == 0
                && self.flags(target) & tf::INTERSECTION != 0
                && !self.is_generic_object_type(target)
                && self.flags(source) & (tf::OBJECT | tf::INTERSECTION) != 0
            {
                result &= self.properties_related_to(r, source, target, report, None, false, INTERSECTION_STATE_NONE);
                if result != FALSE && self.is_object_literal_type(source) && self.object_flags(source) & of::FRESH_LITERAL != 0
                {
                    result &= self.index_signatures_related_to(r, source, target, false, report, INTERSECTION_STATE_NONE);
                }
            } else if result != FALSE
                && self.is_non_generic_object_type(target)
                && !self.is_array_or_tuple_type(target)
                && self.flags(source) & tf::INTERSECTION != 0
                && {
                    let apparent = self.get_apparent_type(source);
                    self.flags(apparent) & tf::STRUCTURED_TYPE != 0
                }
                && !self
                    .types_of(source)
                    .into_iter()
                    .any(|t| t == target || self.object_flags(t) & of::NON_INFERRABLE_TYPE != 0)
            {
                result &= self.properties_related_to(r, source, target, report, None, true, intersection_state);
            }
        }
        if result != FALSE {
            self.reset_errors(r, &saved);
        }
        result
    }

    pub(crate) fn is_non_generic_object_type(&mut self, t: TypeId) -> bool {
        self.flags(t) & tf::OBJECT != 0 && !self.is_generic_mapped_type(t)
    }

    #[allow(clippy::too_many_arguments)]
    fn structured_type_related_to_worker(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        intersection_state: u32,
        saved: &SavedErrors,
    ) -> i32 {
        let mut result;
        let relation = r.relation;
        let mut source = source;
        let mut source_flags = self.flags(source);
        let target_flags = self.flags(target);
        if relation == Relation::Identity {
            if source_flags & tf::UNION_OR_INTERSECTION != 0 {
                let mut result = self.each_type_related_to_some_type(r, source, target);
                if result != FALSE {
                    result &= self.each_type_related_to_some_type(r, target, source);
                }
                return result;
            }
            if source_flags & tf::INDEX != 0 {
                let (a, b) = (self.index_type_operand(source), self.index_type_operand(target));
                return self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0);
            }
            if let (
                TypeData::IndexedAccess { object_type: a, index_type: b, .. },
                TypeData::IndexedAccess { object_type: c, index_type: d, .. },
            ) = (&self.ty(source).data, &self.ty(target).data)
            {
                let (a, b, c, d) = (*a, *b, *c, *d);
                result = self.is_related_to(r, a, c, RECURSION_BOTH, false, None, 0);
                if result != FALSE {
                    result &= self.is_related_to(r, b, d, RECURSION_BOTH, false, None, 0);
                    if result != FALSE {
                        return result;
                    }
                }
            }
            if source_flags & tf::CONDITIONAL != 0 {
                self.unported("identity of conditional types");
            }
            if let TypeData::Substitution { base_type, constraint } = self.ty(source).data {
                if let TypeData::Substitution { base_type: b, constraint: c } = self.ty(target).data {
                    result = self.is_related_to(r, base_type, b, RECURSION_BOTH, false, None, 0);
                    if result != FALSE {
                        result &= self.is_related_to(r, constraint, c, RECURSION_BOTH, false, None, 0);
                        if result != FALSE {
                            return result;
                        }
                    }
                }
            }
            if source_flags & tf::TEMPLATE_LITERAL != 0 {
                if let (TypeData::TemplateLiteral { texts: st, types: sts }, TypeData::TemplateLiteral { texts: tt, types: tts }) =
                    (&self.ty(source).data, &self.ty(target).data)
                {
                    if st == tt {
                        let (sts, tts) = (sts.clone(), tts.clone());
                        result = TRUE;
                        for (&s, &t) in sts.iter().zip(tts.iter()) {
                            result &= self.is_related_to(r, s, t, RECURSION_BOTH, false, None, 0);
                            if result == FALSE {
                                break;
                            }
                        }
                        return result;
                    }
                }
            }
            if source_flags & tf::STRING_MAPPING != 0 && self.ty(source).symbol == self.ty(target).symbol {
                let (from, to) = (self.string_mapping_operand(source), self.string_mapping_operand(target));
                return self.is_related_to(r, from, to, RECURSION_BOTH, false, None, 0);
            }
            if source_flags & tf::OBJECT == 0 {
                return FALSE;
            }
        } else if source_flags & tf::UNION_OR_INTERSECTION != 0 || target_flags & tf::UNION_OR_INTERSECTION != 0 {
            result = self.union_or_intersection_related_to(r, source, target, report, intersection_state);
            if result != FALSE {
                return result;
            }
            if !(source_flags & tf::INSTANTIABLE != 0
                || source_flags & tf::OBJECT != 0 && target_flags & tf::UNION != 0
                || source_flags & tf::INTERSECTION != 0
                    && target_flags & (tf::OBJECT | tf::UNION | tf::INSTANTIABLE) != 0)
            {
                return FALSE;
            }
        }
        if source_flags & (tf::OBJECT | tf::CONDITIONAL) != 0 {
            let source_alias = self.ty(source).alias.clone();
            let target_alias = self.ty(target).alias.clone();
            if let (Some(a), Some(b)) = (source_alias, target_alias) {
                if let Some(arguments) = &a.type_arguments {
                    if a.symbol == b.symbol && !(self.is_marker_type(source) || self.is_marker_type(target)) {
                        let variances = self.get_alias_variances(a.symbol);
                        let Some(variances) = variances else {
                            return UNKNOWN;
                        };
                        let params = self.links(a.symbol).type_parameters.clone().unwrap_or_else(empty_list);
                        let min = self.get_min_type_argument_count(&params);
                        let declaration = self.symbol(a.symbol).value_declaration;
                        let js = declaration.is_some() && self.is_in_js_file(declaration);
                        let sources = self.fill_missing_type_arguments(Some(arguments.to_vec()), &params, min, js);
                        let targets =
                            self.fill_missing_type_arguments(b.type_arguments.as_ref().map(|a| a.to_vec()), &params, min, js);
                        let mut failed = false;
                        let mut original = None;
                        if let Some(v) = self.relate_variances(
                            r,
                            &sources,
                            &targets,
                            &variances,
                            report,
                            intersection_state,
                            saved,
                            &mut failed,
                            &mut original,
                        ) {
                            return v;
                        }
                    }
                }
            }
        }
        if self.is_single_element_generic_tuple_type(source) && !self.is_tuple_readonly(source) {
            let element = self.get_type_arguments(source)[0];
            result = self.is_related_to(r, element, target, RECURSION_SOURCE, false, None, 0);
            if result != FALSE {
                return result;
            }
        }
        if self.is_single_element_generic_tuple_type(target) {
            let mutable = self.is_tuple_readonly(target) || {
                let c = self.get_base_constraint_of_type(source);
                let c = if c != 0 { c } else { source };
                self.is_mutable_array_or_tuple(c)
            };
            if mutable {
                let element = self.get_type_arguments(target)[0];
                result = self.is_related_to(r, source, element, RECURSION_TARGET, false, None, 0);
                if result != FALSE {
                    return result;
                }
            }
        }
        let mut original_error: Option<MessageChain> = None;
        let mut variance_check_failed = false;
        if target_flags & tf::TYPE_PARAMETER != 0 {
            if self.object_flags(source) & of::MAPPED != 0 {
                let declaration = self.object(source).declaration;
                if self.child(declaration, F::NameType).is_none() {
                    let keys = self.get_index_type(target);
                    let constraint = self.get_constraint_type_from_mapped_type(source);
                    if self.is_related_to(r, keys, constraint, RECURSION_BOTH, false, None, 0) != FALSE
                        && self.get_mapped_type_modifiers(source) & super::mapped::modifiers::INCLUDE_OPTIONAL == 0
                    {
                        let template = self.get_template_type_from_mapped_type(source);
                        let parameter = self.get_type_parameter_from_mapped_type(source);
                        let access = self.get_indexed_access_type(target, parameter);
                        result = self.is_related_to(r, template, access, RECURSION_BOTH, report, None, 0);
                        if result != FALSE {
                            return result;
                        }
                    }
                }
            }
            if relation == Relation::Comparable && source_flags & tf::TYPE_PARAMETER != 0 {
                let mut constraint = self.get_constraint_of_type_parameter(source);
                if constraint.is_some() {
                    while let Some(c) = constraint {
                        if !self.some_type(c, |s, t| s.flags(t) & tf::TYPE_PARAMETER != 0) {
                            break;
                        }
                        result = self.is_related_to(r, c, target, RECURSION_SOURCE, false, None, 0);
                        if result != FALSE {
                            return result;
                        }
                        constraint = self.get_constraint_of_type_parameter(c);
                    }
                }
                return FALSE;
            }
        } else if target_flags & tf::INDEX != 0 {
            let target_type = self.index_type_operand(target);
            if source_flags & tf::INDEX != 0 {
                let s = self.index_type_operand(source);
                result = self.is_related_to(r, target_type, s, RECURSION_BOTH, false, None, 0);
                if result != FALSE {
                    return result;
                }
            }
            if self.is_tuple_type(target_type) {
                let keys = self.get_known_keys_of_tuple_type(target_type);
                result = self.is_related_to(r, source, keys, RECURSION_TARGET, report, None, 0);
                if result != FALSE {
                    return result;
                }
            } else {
                let constraint = self.get_simplified_type_or_constraint(target_type);
                if constraint != 0 {
                    let flags = match self.ty(target).data {
                        TypeData::Index { index_flags, .. } => index_flags,
                        _ => 0,
                    };
                    let keys = self.get_index_type_ex(constraint, flags | index_flags::NO_REDUCIBLE_CHECK);
                    if self.is_related_to(r, source, keys, RECURSION_TARGET, report, None, 0) == TRUE {
                        return TRUE;
                    }
                } else if self.is_generic_mapped_type(target_type) {
                    let keys = self.get_mapped_type_target_keys(target_type, true);
                    if self.is_related_to(r, source, keys, RECURSION_TARGET, report, None, 0) == TRUE {
                        return TRUE;
                    }
                }
            }
        } else if target_flags & tf::INDEXED_ACCESS != 0 {
            let (object_type, index_type) = match self.ty(target).data {
                TypeData::IndexedAccess { object_type, index_type, .. } => (object_type, index_type),
                _ => unreachable!(),
            };
            if let TypeData::IndexedAccess { object_type: a, index_type: b, .. } = self.ty(source).data {
                result = self.is_related_to(r, a, object_type, RECURSION_BOTH, report, None, 0);
                if result != FALSE {
                    result &= self.is_related_to(r, b, index_type, RECURSION_BOTH, report, None, 0);
                }
                if result != FALSE {
                    return result;
                }
                if report {
                    original_error = r.error_info.clone();
                }
            }
            if relation == Relation::Assignable || relation == Relation::Comparable {
                let base_object = match self.get_base_constraint_of_type(object_type) {
                    0 => object_type,
                    c => c,
                };
                let base_index = match self.get_base_constraint_of_type(index_type) {
                    0 => index_type,
                    c => c,
                };
                if !self.is_generic_object_type(base_object) && !self.is_generic_index_type(base_index) {
                    let flags = access_flags::WRITING
                        | if base_object != object_type { access_flags::NO_INDEX_SIGNATURES } else { 0 };
                    if let Some(constraint) = self.get_indexed_access_type_or_undefined(base_object, base_index, flags) {
                        if report && original_error.is_some() {
                            self.reset_errors(r, saved);
                        }
                        result = self.is_related_to(r, source, constraint, RECURSION_TARGET, report, None, intersection_state);
                        if result != FALSE {
                            return result;
                        }
                        if report {
                            if let (Some(a), Some(b)) = (&original_error, &r.error_info) {
                                if chain_breadth(a) <= chain_breadth(b) {
                                    r.error_info = original_error.clone();
                                }
                            }
                        }
                    }
                }
            }
            if report {
                original_error = None;
            }
        } else if self.is_generic_mapped_type(target) {
            let declaration = self.object(target).declaration;
            let keys_remapped = self.child(declaration, F::NameType).is_some();
            let template = self.get_template_type_from_mapped_type(target);
            let modifiers = self.get_mapped_type_modifiers(target);
            if modifiers & super::mapped::modifiers::EXCLUDE_OPTIONAL == 0 {
                if !keys_remapped {
                    if let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(template).data {
                        if object_type == source && index_type == self.get_type_parameter_from_mapped_type(target) {
                            return TRUE;
                        }
                    }
                }
                if !self.is_generic_mapped_type(source) {
                    let target_keys = match self.get_name_type_from_mapped_type(target) {
                        Some(name_type) if keys_remapped => name_type,
                        _ => self.get_constraint_type_from_mapped_type(target),
                    };
                    let source_keys = self.get_index_type_ex(source, index_flags::NO_INDEX_SIGNATURES);
                    let include_optional = modifiers & super::mapped::modifiers::INCLUDE_OPTIONAL != 0;
                    let filtered = include_optional.then(|| self.get_intersection_type(&[target_keys, source_keys]));
                    let applicable = match filtered {
                        Some(filtered) => self.flags(filtered) & tf::NEVER == 0,
                        None => self.is_related_to(r, target_keys, source_keys, RECURSION_BOTH, false, None, 0) != FALSE,
                    };
                    if applicable {
                        let parameter = self.get_type_parameter_from_mapped_type(target);
                        let non_null = self.filter_type(template, |c, t| c.flags(t) & !tf::NULLABLE != 0);
                        let direct = match self.ty(non_null).data {
                            TypeData::IndexedAccess { object_type, index_type, .. }
                                if !keys_remapped && index_type == parameter =>
                            {
                                Some(object_type)
                            }
                            _ => None,
                        };
                        if let Some(object_type) = direct {
                            result = self.is_related_to(r, source, object_type, RECURSION_TARGET, report, None, 0);
                        } else {
                            let indexing = match filtered {
                                _ if keys_remapped => filtered.unwrap_or(target_keys),
                                Some(filtered) => self.get_intersection_type(&[filtered, parameter]),
                                None => parameter,
                            };
                            let access = self.get_indexed_access_type(source, indexing);
                            result = self.is_related_to(r, access, template, RECURSION_BOTH, report, None, 0);
                        }
                        if result != FALSE {
                            return result;
                        }
                    }
                    original_error = r.error_info.clone();
                    self.reset_errors(r, saved);
                }
            }
        } else if target_flags & tf::CONDITIONAL != 0 {
            if self.is_deeply_nested_type(target, &r.target_stack, 10) {
                return MAYBE;
            }
            let root = self.conditional_root(target);
            let same_root = source_flags & tf::CONDITIONAL != 0 && std::rc::Rc::ptr_eq(&self.conditional_root(source), &root);
            if root.infer_type_parameters.is_none() && !self.is_distribution_dependent(&root) && !same_root {
                let (check, extends) = self.conditional_check_and_extends(target);
                let permissive_check = self.get_permissive_instantiation(check);
                let permissive_extends = self.get_permissive_instantiation(extends);
                let skip_true = !self.is_type_assignable_to(permissive_check, permissive_extends);
                let skip_false = !skip_true && {
                    let check = self.get_restrictive_instantiation(check);
                    let extends = self.get_restrictive_instantiation(extends);
                    self.is_type_assignable_to(check, extends)
                };
                result = if skip_true {
                    TRUE
                } else {
                    let branch = self.get_true_type_from_conditional_type(target);
                    self.is_related_to(r, source, branch, RECURSION_TARGET, false, None, 0)
                };
                if !skip_false {
                    let branch = self.get_false_type_from_conditional_type(target);
                    result &= self.is_related_to(r, source, branch, RECURSION_TARGET, false, None, 0);
                }
                if result != FALSE {
                    self.reset_errors(r, saved);
                    return result;
                }
            }
        } else if target_flags & tf::TEMPLATE_LITERAL != 0 {
            if source_flags & tf::TEMPLATE_LITERAL != 0 {
                if relation == Relation::Comparable {
                    return if self.template_literals_definitely_unrelated(source, target) { FALSE } else { TRUE };
                }
                self.instantiate_type(source, self.report_unreliable_mapper);
            }
            if self.is_type_matched_by_template_literal_type(source, target) {
                return TRUE;
            }
        } else if target_flags & tf::STRING_MAPPING != 0
            && source_flags & tf::STRING_MAPPING == 0
            && self.is_member_of_string_mapping(source, target)
        {
            return TRUE;
        }
        if source_flags & tf::TYPE_VARIABLE != 0 {
            if !(source_flags & tf::INDEXED_ACCESS != 0 && target_flags & tf::INDEXED_ACCESS != 0) {
                let constraint = match self.get_constraint_of_type(source) {
                    0 => self.intrinsics.unknown,
                    c => c,
                };
                result = self.is_related_to(r, constraint, target, RECURSION_SOURCE, false, None, intersection_state);
                if result != FALSE {
                    return result;
                }
                let with_this = self.get_type_with_this_argument(constraint, source, false);
                let report = report
                    && constraint != self.intrinsics.unknown
                    && target_flags & source_flags & tf::TYPE_PARAMETER == 0;
                result = self.is_related_to(r, with_this, target, RECURSION_SOURCE, report, None, intersection_state);
                if result != FALSE {
                    return result;
                }
                if self.is_mapped_type_generic_indexed_access(source) {
                    if let TypeData::IndexedAccess { object_type, index_type, .. } = self.ty(source).data {
                        if let Some(index_constraint) = self.get_constraint_of_type_parameter(index_type) {
                            let access = self.get_indexed_access_type(object_type, index_constraint);
                            result = self.is_related_to(r, access, target, RECURSION_SOURCE, report, None, 0);
                            if result != FALSE {
                                return result;
                            }
                        }
                    }
                }
            }
        } else if source_flags & tf::INDEX != 0 {
            let operand = self.index_type_operand(source);
            let flags = match self.ty(source).data {
                TypeData::Index { index_flags, .. } => index_flags,
                _ => 0,
            };
            let deferred_mapped =
                self.should_defer_index_type(operand, flags) && self.object_flags(operand) & of::MAPPED != 0;
            let keys = self.intrinsics.string_number_symbol;
            result = self.is_related_to(r, keys, target, RECURSION_SOURCE, report && !deferred_mapped, None, 0);
            if result != FALSE {
                return result;
            }
            if deferred_mapped {
                let keys = self.get_mapped_type_target_keys(operand, false);
                result = self.is_related_to(r, keys, target, RECURSION_SOURCE, report, None, 0);
                if result != FALSE {
                    return result;
                }
            }
        } else if source_flags & tf::TEMPLATE_LITERAL != 0 && target_flags & tf::OBJECT == 0 {
            if target_flags & tf::TEMPLATE_LITERAL == 0 {
                let constraint = self.get_base_constraint_of_type(source);
                if constraint != 0 && constraint != source {
                    result = self.is_related_to(r, constraint, target, RECURSION_SOURCE, report, None, 0);
                    if result != FALSE {
                        return result;
                    }
                }
            }
        } else if source_flags & tf::STRING_MAPPING != 0 {
            if target_flags & tf::STRING_MAPPING != 0 {
                if self.ty(source).symbol != self.ty(target).symbol {
                    return FALSE;
                }
                let (from, to) = (self.string_mapping_operand(source), self.string_mapping_operand(target));
                result = self.is_related_to(r, from, to, RECURSION_BOTH, report, None, 0);
                if result != FALSE {
                    return result;
                }
            } else {
                let constraint = self.get_base_constraint_of_type(source);
                if constraint != 0 {
                    result = self.is_related_to(r, constraint, target, RECURSION_SOURCE, report, None, 0);
                    if result != FALSE {
                        return result;
                    }
                }
            }
        } else if source_flags & tf::CONDITIONAL != 0 {
            if self.is_deeply_nested_type(source, &r.source_stack, 10) {
                return MAYBE;
            }
            if target_flags & tf::CONDITIONAL != 0 {
                let parameters = self.conditional_root(source).infer_type_parameters.clone();
                let (source_check, mut source_extends) = self.conditional_check_and_extends(source);
                let (target_check, target_extends) = self.conditional_check_and_extends(target);
                let mut mapper = 0;
                if let Some(parameters) = parameters {
                    let context = self.create_inference_context(&parameters, 0, 0, relation);
                    let priority = crate::generated::flags::inference_priority::NO_CONSTRAINTS
                        | crate::generated::flags::inference_priority::ALWAYS_STRICT;
                    self.infer_types(context, target_extends, source_extends, priority, false);
                    mapper = self.mapper_of_context(context);
                    source_extends = self.instantiate_type(source_extends, mapper);
                }
                if self.is_type_identical_to(source_extends, target_extends)
                    && (self.is_related_to(r, source_check, target_check, RECURSION_BOTH, false, None, 0) != FALSE
                        || self.is_related_to(r, target_check, source_check, RECURSION_BOTH, false, None, 0) != FALSE)
                {
                    let mine = self.get_true_type_from_conditional_type(source);
                    let mine = self.instantiate_type(mine, mapper);
                    let theirs = self.get_true_type_from_conditional_type(target);
                    result = self.is_related_to(r, mine, theirs, RECURSION_BOTH, report, None, 0);
                    if result != FALSE {
                        let mine = self.get_false_type_from_conditional_type(source);
                        let theirs = self.get_false_type_from_conditional_type(target);
                        result &= self.is_related_to(r, mine, theirs, RECURSION_BOTH, report, None, 0);
                    }
                    if result != FALSE {
                        return result;
                    }
                }
            }
            let default = self.get_default_constraint_of_conditional_type(source);
            if default != 0 {
                result = self.is_related_to(r, default, target, RECURSION_SOURCE, report, None, 0);
                if result != FALSE {
                    return result;
                }
            }
            let distributive = if target_flags & tf::CONDITIONAL == 0 && self.has_non_circular_base_constraint(source) {
                self.get_constraint_of_distributive_conditional_type(source)
            } else {
                0
            };
            if distributive != 0 {
                self.reset_errors(r, saved);
                result = self.is_related_to(r, distributive, target, RECURSION_SOURCE, report, None, 0);
                if result != FALSE {
                    return result;
                }
            }
        } else {
            if relation != Relation::Subtype
                && relation != Relation::StrictSubtype
                && self.is_partial_mapped_type(target)
                && self.is_empty_object_type(source)
            {
                return TRUE;
            }
            if self.is_generic_mapped_type(target) {
                if self.is_generic_mapped_type(source) {
                    result = self.mapped_type_related_to(r, source, target, report);
                    if result != FALSE {
                        return result;
                    }
                }
                return FALSE;
            }
            let source_is_primitive = source_flags & tf::PRIMITIVE != 0;
            if relation != Relation::Identity {
                source = self.get_apparent_type(source);
                source_flags = self.flags(source);
            } else if self.is_generic_mapped_type(source) {
                return FALSE;
            }
            if self.object_flags(source) & of::REFERENCE != 0
                && self.object_flags(target) & of::REFERENCE != 0
                && self.object(source).target == self.object(target).target
                && !self.is_tuple_type(source)
                && !(self.is_marker_type(source) || self.is_marker_type(target))
            {
                if self.is_empty_array_literal_type(source) {
                    return TRUE;
                }
                let generic = self.object(source).target;
                let Some(variances) = self.get_variances(generic) else {
                    return UNKNOWN;
                };
                let sources = self.get_type_arguments(source);
                let targets = self.get_type_arguments(target);
                if let Some(v) = self.relate_variances(
                    r,
                    &sources,
                    &targets,
                    &variances,
                    report,
                    intersection_state,
                    saved,
                    &mut variance_check_failed,
                    &mut original_error,
                ) {
                    return v;
                }
            } else if (if self.is_readonly_array_type(target) {
                self.every_type(source, |c, t| c.is_array_or_tuple_type(t))
            } else {
                self.is_array_type(target) && self.every_type(source, |c, t| c.is_tuple_type(t) && !c.is_tuple_readonly(t))
            }) {
                if relation != Relation::Identity {
                    let number = self.intrinsics.number;
                    let any = self.intrinsics.any;
                    let a = self.get_index_type_of_type(source, number).unwrap_or(any);
                    let b = self.get_index_type_of_type(target, number).unwrap_or(any);
                    return self.is_related_to(r, a, b, RECURSION_BOTH, report, None, 0);
                }
                return FALSE;
            } else if self.is_generic_tuple_type(source) && self.is_tuple_type(target) && !self.is_generic_tuple_type(target) {
                let constraint = self.get_base_constraint_or_type(source);
                if constraint != source {
                    return self.is_related_to(r, constraint, target, RECURSION_SOURCE, report, None, 0);
                }
            } else if (relation == Relation::Subtype || relation == Relation::StrictSubtype)
                && self.is_empty_object_type(target)
                && self.object_flags(target) & of::FRESH_LITERAL != 0
                && !self.is_empty_object_type(source)
            {
                return FALSE;
            }
            if source_flags & (tf::OBJECT | tf::INTERSECTION) != 0 && target_flags & tf::OBJECT != 0 {
                let structural = report && r.error_info == saved.error_info && !source_is_primitive;
                result = self.properties_related_to(r, source, target, structural, None, false, intersection_state);
                if result != FALSE {
                    result &= self.signatures_related_to(r, source, target, false, structural, intersection_state);
                    if result != FALSE {
                        result &= self.signatures_related_to(r, source, target, true, structural, intersection_state);
                        if result != FALSE {
                            result &= self.index_signatures_related_to(
                                r,
                                source,
                                target,
                                source_is_primitive,
                                structural,
                                intersection_state,
                            );
                        }
                    }
                }
                if variance_check_failed && result != FALSE {
                    r.error_info = original_error.clone().or_else(|| r.error_info.clone()).or_else(|| saved.error_info.clone());
                } else if result != FALSE {
                    return result;
                }
            }
            if source_flags & (tf::OBJECT | tf::INTERSECTION) != 0 && target_flags & tf::UNION != 0 {
                let objects = self.extract_types_of_kind(target, tf::OBJECT | tf::INTERSECTION | tf::SUBSTITUTION);
                if self.flags(objects) & tf::UNION != 0 {
                    let related = self.type_related_to_discriminated_type(r, source, objects);
                    if related != FALSE {
                        return related;
                    }
                }
            }
        }
        FALSE
    }

    pub(crate) fn index_type_operand(&self, t: TypeId) -> TypeId {
        match self.ty(t).data {
            TypeData::Index { type_, .. } => type_,
            _ => t,
        }
    }

    /// `relateVariances`: the result when the variances decide, or `None` to compare structurally.
    #[allow(clippy::too_many_arguments)]
    fn relate_variances(
        &mut self,
        r: &mut Rel,
        sources: &[TypeId],
        targets: &[TypeId],
        variances: &[u32],
        report: bool,
        intersection_state: u32,
        saved: &SavedErrors,
        variance_check_failed: &mut bool,
        original_error: &mut Option<MessageChain>,
    ) -> Option<i32> {
        let result = self.type_arguments_related_to(r, sources, targets, variances, report, intersection_state);
        if result != FALSE {
            return Some(result);
        }
        if variances.iter().any(|&v| v & vf::ALLOWS_STRUCTURAL_FALLBACK != 0) {
            *original_error = None;
            self.reset_errors(r, saved);
            return None;
        }
        let fallback = self.has_covariant_void_argument(targets, variances);
        *variance_check_failed = !fallback;
        if !variances.is_empty() && !fallback {
            if *variance_check_failed && !(report && variances.iter().any(|&v| v & vf::VARIANCE_MASK == vf::INVARIANT)) {
                return Some(FALSE);
            }
            *original_error = r.error_info.clone();
            self.reset_errors(r, saved);
        }
        None
    }

    fn has_covariant_void_argument(&self, arguments: &[TypeId], variances: &[u32]) -> bool {
        variances
            .iter()
            .enumerate()
            .any(|(i, &v)| v & vf::VARIANCE_MASK == vf::COVARIANT && arguments.get(i).is_some_and(|&t| self.flags(t) & tf::VOID != 0))
    }

    fn type_related_to_discriminated_type(&mut self, r: &mut Rel, source: TypeId, target: TypeId) -> i32 {
        let properties = self.get_properties_of_type(source);
        let Some(filtered) = self.find_discriminant_properties(&properties, target) else {
            return FALSE;
        };
        let mut combinations = 1usize;
        for &property in &filtered {
            let t = self.get_non_missing_type_of_symbol(property);
            combinations *= if self.flags(t) & tf::UNION != 0 { self.union(t).types.len() } else { 1 };
            if combinations > 25 {
                return FALSE;
            }
        }
        let mut discriminant_types = Vec::new();
        let mut excluded = HashSet::new();
        for &property in &filtered {
            let t = self.get_non_missing_type_of_symbol(property);
            discriminant_types.push(if self.flags(t) & tf::UNION != 0 { self.types_of(t) } else { vec![t] });
            excluded.insert(self.symbol(property).name);
        }
        let mut product: Vec<Vec<TypeId>> = vec![Vec::new()];
        for types in &discriminant_types {
            let mut next = Vec::new();
            for prefix in &product {
                for &t in types {
                    let mut entry = prefix.clone();
                    entry.push(t);
                    next.push(entry);
                }
            }
            product = next;
        }
        let strict_optional = self.strict_null_checks() || r.relation == Relation::Comparable;
        let mut matching = Vec::new();
        for combination in product {
            let mut matched = false;
            'outer: for t in self.types_of(target) {
                for (i, &property) in filtered.iter().enumerate() {
                    let name = self.symbol(property).name;
                    let target_property = self.get_property_of_type(t, name);
                    if target_property == 0 {
                        continue 'outer;
                    }
                    if property == target_property {
                        continue;
                    }
                    let related = self.property_related_to(
                        r,
                        source,
                        target,
                        property,
                        target_property,
                        SourceType::Fixed(combination[i]),
                        false,
                        INTERSECTION_STATE_NONE,
                        strict_optional,
                    );
                    if related == FALSE {
                        continue 'outer;
                    }
                }
                if !matching.contains(&t) {
                    matching.push(t);
                }
                matched = true;
            }
            if !matched {
                return FALSE;
            }
        }
        let mut result = TRUE;
        for t in matching {
            result &= self.properties_related_to(r, source, t, false, Some(&excluded), false, INTERSECTION_STATE_NONE);
            if result != FALSE {
                result &= self.signatures_related_to(r, source, t, false, false, INTERSECTION_STATE_NONE);
                if result != FALSE {
                    result &= self.signatures_related_to(r, source, t, true, false, INTERSECTION_STATE_NONE);
                    if result != FALSE && !(self.is_tuple_type(source) && self.is_tuple_type(t)) {
                        result &= self.index_signatures_related_to(r, source, t, false, false, INTERSECTION_STATE_NONE);
                    }
                }
            }
            if result == FALSE {
                return result;
            }
        }
        result
    }

    fn exclude_properties(&self, properties: &[SymbolId], excluded: Option<&HashSet<Atom>>) -> Vec<SymbolId> {
        match excluded {
            None => properties.to_vec(),
            Some(excluded) => {
                properties.iter().copied().filter(|&p| !excluded.contains(&self.symbol(p).name)).collect()
            }
        }
    }

    fn is_property_symbol_type_related(
        &mut self,
        r: &mut Rel,
        source_property: SymbolId,
        target_property: SymbolId,
        source_type: SourceType,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let optional = self.strict_null_checks() && self.get_check_flags(target_property) & cf::PARTIAL != 0;
        let non_missing = self.get_non_missing_type_of_symbol(target_property);
        let effective = self.add_optionality(non_missing, false, optional);
        let mask = if r.relation == Relation::StrictSubtype { tf::ANY } else { tf::ANY_OR_UNKNOWN };
        if self.flags(effective) & mask != 0 {
            return TRUE;
        }
        let source = match source_type {
            SourceType::NonMissing => self.get_non_missing_type_of_symbol(source_property),
            SourceType::Fixed(t) => t,
        };
        self.is_related_to(r, source, effective, RECURSION_BOTH, report, None, intersection_state)
    }

    #[allow(clippy::too_many_arguments)]
    fn property_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        source_property: SymbolId,
        target_property: SymbolId,
        source_type: SourceType,
        report: bool,
        intersection_state: u32,
        skip_optional: bool,
    ) -> i32 {
        let source_flags = self.get_declaration_modifier_flags_from_symbol(source_property, false);
        let target_flags = self.get_declaration_modifier_flags_from_symbol(target_property, false);
        if source_flags & mf::PRIVATE != 0 || target_flags & mf::PRIVATE != 0 {
            if self.symbol(source_property).value_declaration != self.symbol(target_property).value_declaration {
                if report {
                    let name = self.symbol_to_string(target_property);
                    if source_flags & mf::PRIVATE != 0 && target_flags & mf::PRIVATE != 0 {
                        self.report_error(r, d::Types_have_separate_declarations_of_a_private_property_0, &[name]);
                    } else {
                        let (a, b) = if source_flags & mf::PRIVATE != 0 { (source, target) } else { (target, source) };
                        let a = self.type_to_string(a);
                        let b = self.type_to_string(b);
                        self.report_error(r, d::Property_0_is_private_in_type_1_but_not_in_type_2, &[name, a, b]);
                    }
                }
                return FALSE;
            }
        } else if target_flags & mf::PROTECTED != 0 {
            if !self.is_valid_override_of(source_property, target_property) {
                if report {
                    let name = self.symbol_to_string(target_property);
                    let a = self.get_declaring_class(source_property).unwrap_or(source);
                    let b = self.get_declaring_class(target_property).unwrap_or(target);
                    let a = self.type_to_string(a);
                    let b = self.type_to_string(b);
                    self.report_error(r, d::Property_0_is_protected_but_type_1_is_not_a_class_derived_from_2, &[name, a, b]);
                }
                return FALSE;
            }
        } else if source_flags & mf::PROTECTED != 0 {
            if report {
                let name = self.symbol_to_string(target_property);
                let a = self.type_to_string(source);
                let b = self.type_to_string(target);
                self.report_error(r, d::Property_0_is_protected_in_type_1_but_public_in_type_2, &[name, a, b]);
            }
            return FALSE;
        }
        if r.relation == Relation::StrictSubtype
            && self.is_readonly_symbol(source_property)
            && !self.is_readonly_symbol(target_property)
        {
            return FALSE;
        }
        let related = self.is_property_symbol_type_related(
            r,
            source_property,
            target_property,
            source_type,
            report,
            intersection_state,
        );
        if related == FALSE {
            if report {
                let name = self.symbol_to_string(target_property);
                self.report_incompatible_error(r, d::Types_of_property_0_are_incompatible, vec![name]);
            }
            return FALSE;
        }
        if !skip_optional
            && self.symbol(source_property).flags & sf::OPTIONAL != 0
            && self.symbol(target_property).flags & sf::CLASS_MEMBER != 0
            && self.symbol(target_property).flags & sf::OPTIONAL == 0
        {
            if report {
                let name = self.symbol_to_string(target_property);
                let a = self.type_to_string(source);
                let b = self.type_to_string(target);
                self.report_error(r, d::Property_0_is_optional_in_type_1_but_required_in_type_2, &[name, a, b]);
            }
            return FALSE;
        }
        related
    }

    fn report_unmatched_property(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        unmatched: SymbolId,
        require_optional: bool,
        head: Option<Message>,
    ) {
        let mut skip_elaboration = false;
        let declaration = self.symbol(unmatched).value_declaration;
        let source_symbol = self.ty(source).symbol;
        if declaration.is_some() && source_symbol != 0 && self.symbol(source_symbol).flags & sf::CLASS != 0 {
            let name = self.name_of_declaration(declaration);
            if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
                self.unported("private identifier mismatch");
            }
        }
        let properties = self.get_unmatched_properties(source, target, require_optional, false);
        if head.map_or(true, |h| {
            h.code != d::Class_0_incorrectly_implements_interface_1.code
                && h.code != d::Class_0_incorrectly_implements_class_1_Did_you_mean_to_extend_1_and_inherit_its_members_as_a_subclass.code
        }) {
            skip_elaboration = true;
        }
        if properties.len() == 1 {
            let name = self.symbol_to_string(unmatched);
            let (a, b) = self.get_type_names_for_error_display(source, target);
            self.report_error(r, d::Property_0_is_missing_in_type_1_but_required_in_type_2, &[name.clone(), a, b]);
            if let Some(&declaration) = self.symbol(unmatched).declarations.first() {
                let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&name]);
                r.related_info.push(related);
            }
            if skip_elaboration && r.error_info.is_some() {
                r.override_next += 1;
            }
        } else if self.try_elaborate_array_like_errors(r, source, target, false) {
            let a = self.type_to_string(source);
            let b = self.type_to_string(target);
            if properties.len() > 5 {
                let mut names = Vec::new();
                for &p in &properties[..4] {
                    names.push(self.symbol_to_string(p));
                }
                let names = names.join(&utf16(", ")[..]);
                let more = utf16(&(properties.len() - 4).to_string());
                self.report_error(r, d::Type_0_is_missing_the_following_properties_from_type_1_Colon_2_and_3_more, &[a, b, names, more]);
            } else {
                let mut names = Vec::new();
                for &p in &properties {
                    names.push(self.symbol_to_string(p));
                }
                let names = names.join(&utf16(", ")[..]);
                self.report_error(r, d::Type_0_is_missing_the_following_properties_from_type_1_Colon_2, &[a, b, names]);
            }
            if skip_elaboration && r.error_info.is_some() {
                r.override_next += 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn properties_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        excluded: Option<&HashSet<Atom>>,
        optionals_only: bool,
        intersection_state: u32,
    ) -> i32 {
        if r.relation == Relation::Identity {
            return self.properties_identical_to(r, source, target, excluded);
        }
        let relation = r.relation;
        let mut result = TRUE;
        if self.is_tuple_type(target) {
            if self.is_array_or_tuple_type(source) {
                return self.tuple_elements_related_to(r, source, target, report, excluded, intersection_state);
            }
            if self.tuple_combined_flags(target) & ef::VARIABLE != 0 {
                return FALSE;
            }
        }
        let require_optional = (relation == Relation::Subtype || relation == Relation::StrictSubtype)
            && !self.is_object_literal_type(source)
            && !self.is_empty_array_literal_type(source)
            && !self.is_tuple_type(source);
        if let Some(unmatched) = self.get_unmatched_property(source, target, require_optional, false) {
            if report && self.should_report_unmatched_property_error(source, target) {
                self.report_unmatched_property(r, source, target, unmatched, require_optional, None);
            }
            return FALSE;
        }
        if self.is_object_literal_type(target) {
            let properties = self.get_properties_of_type(source);
            for property in self.exclude_properties(&properties, excluded) {
                let name = self.symbol(property).name;
                if self.get_property_of_object_type(target, name) == 0 {
                    let t = self.get_type_of_symbol(property);
                    if self.flags(t) & tf::UNDEFINED == 0 {
                        if report {
                            let a = self.symbol_to_string(property);
                            let b = self.type_to_string(target);
                            self.report_error(r, d::Property_0_does_not_exist_on_type_1, &[a, b]);
                        }
                        return FALSE;
                    }
                }
            }
        }
        let properties = self.get_properties_of_type(target);
        let numeric_names_only = self.is_tuple_type(source) && self.is_tuple_type(target);
        for target_property in self.exclude_properties(&properties, excluded) {
            let symbol = self.symbol(target_property);
            let (flags, name) = (symbol.flags, symbol.name);
            if flags & sf::PROTOTYPE == 0
                && (!numeric_names_only || self.is_numeric_name(name) || name == self.names.length)
                && (!optionals_only || flags & sf::OPTIONAL != 0)
            {
                let source_property = self.get_property_of_type(source, name);
                if source_property != 0 && source_property != target_property {
                    let related = self.property_related_to(
                        r,
                        source,
                        target,
                        source_property,
                        target_property,
                        SourceType::NonMissing,
                        report,
                        intersection_state,
                        relation == Relation::Comparable,
                    );
                    if related == FALSE {
                        return FALSE;
                    }
                    result &= related;
                }
            }
        }
        result
    }

    fn is_numeric_name(&self, name: Atom) -> bool {
        is_numeric_literal_name(self.atoms.get(name))
    }

    fn tuple_elements_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        report: bool,
        excluded: Option<&HashSet<Atom>>,
        intersection_state: u32,
    ) -> i32 {
        let mut result = TRUE;
        if !self.is_tuple_readonly(target)
            && (self.is_readonly_array_type(source) || self.is_tuple_type(source) && self.is_tuple_readonly(source))
        {
            return FALSE;
        }
        let source_is_tuple = self.is_tuple_type(source);
        let source_arity = self.get_type_reference_arity(source);
        let target_arity = self.get_type_reference_arity(target);
        let source_rest_flag = if source_is_tuple { self.tuple_combined_flags(source) & ef::REST } else { ef::REST };
        let has_rest = self.tuple_combined_flags(target) & ef::VARIABLE != 0;
        let source_min = if source_is_tuple { self.tuple_min_length(source) } else { 0 };
        let target_min = self.tuple_min_length(target);
        if source_rest_flag == 0 && source_arity < target_min {
            if report {
                let a = utf16(&source_arity.to_string());
                let b = utf16(&target_min.to_string());
                self.report_error(r, d::Source_has_0_element_s_but_target_requires_1, &[a, b]);
            }
            return FALSE;
        }
        if !has_rest && target_arity < source_min {
            if report {
                let a = utf16(&source_min.to_string());
                let b = utf16(&target_arity.to_string());
                self.report_error(r, d::Source_has_0_element_s_but_target_allows_only_1, &[a, b]);
            }
            return FALSE;
        }
        if !has_rest && (source_rest_flag != 0 || target_arity < source_arity) {
            if report {
                if source_min < target_min {
                    let a = utf16(&target_min.to_string());
                    self.report_error(r, d::Target_requires_0_element_s_but_source_may_have_fewer, &[a]);
                } else {
                    let a = utf16(&target_arity.to_string());
                    self.report_error(r, d::Target_allows_only_0_element_s_but_source_may_have_more, &[a]);
                }
            }
            return FALSE;
        }
        let source_arguments = self.get_type_arguments(source);
        let target_arguments = self.get_type_arguments(target);
        let target_target = self.object(target).target;
        let target_start = self.get_start_element_count(target_target, ef::NON_REST);
        let target_end = self.get_end_element_count(target_target, ef::NON_REST);
        let source_flags_list = if source_is_tuple { self.tuple_element_flags(source) } else { empty_list() };
        let target_flags_list = self.tuple_element_flags(target);
        let mut can_exclude = excluded.is_some();
        for position in 0..source_arity {
            let source_flags = if source_is_tuple { source_flags_list[position] } else { ef::REST };
            let from_end = source_arity - 1 - position;
            let target_position = if has_rest && position >= target_start {
                target_arity - 1 - from_end.min(target_end)
            } else {
                position
            };
            let target_flags = target_flags_list[target_position];
            if target_flags & ef::VARIADIC != 0 && source_flags & ef::VARIADIC == 0 {
                if report {
                    let a = utf16(&target_position.to_string());
                    self.report_error(r, d::Source_provides_no_match_for_variadic_element_at_position_0_in_target, &[a]);
                }
                return FALSE;
            }
            if source_flags & ef::VARIADIC != 0 && target_flags & ef::VARIABLE == 0 {
                if report {
                    let a = utf16(&position.to_string());
                    let b = utf16(&target_position.to_string());
                    self.report_error(r, d::Variadic_element_at_position_0_in_source_does_not_match_element_at_position_1_in_target, &[a, b]);
                }
                return FALSE;
            }
            if target_flags & ef::REQUIRED != 0 && source_flags & ef::REQUIRED == 0 {
                if report {
                    let a = utf16(&target_position.to_string());
                    self.report_error(r, d::Source_provides_no_match_for_required_element_at_position_0_in_target, &[a]);
                }
                return FALSE;
            }
            if can_exclude {
                if source_flags & ef::VARIABLE != 0 || target_flags & ef::VARIABLE != 0 {
                    can_exclude = false;
                }
                if can_exclude {
                    let name = self.atom(&position.to_string());
                    if excluded.is_some_and(|e| e.contains(&name)) {
                        continue;
                    }
                }
            }
            let source_type = self.remove_missing_type(
                source_arguments[position],
                source_flags & target_flags & ef::OPTIONAL != 0,
            );
            let target_type = target_arguments[target_position];
            let check_type = if source_flags & ef::VARIADIC != 0 && target_flags & ef::REST != 0 {
                self.create_array_type(target_type, false)
            } else {
                self.remove_missing_type(target_type, target_flags & ef::OPTIONAL != 0)
            };
            let related =
                self.is_related_to(r, source_type, check_type, RECURSION_BOTH, report, None, intersection_state);
            if related == FALSE {
                if report && (target_arity > 1 || source_arity > 1) {
                    if has_rest
                        && position >= target_start
                        && from_end >= target_end
                        && target_start != source_arity - target_end - 1
                    {
                        let a = utf16(&target_start.to_string());
                        let b = utf16(&(source_arity - target_end - 1).to_string());
                        let c = utf16(&target_position.to_string());
                        self.report_incompatible_error(
                            r,
                            d::Type_at_positions_0_through_1_in_source_is_not_compatible_with_type_at_position_2_in_target,
                            vec![a, b, c],
                        );
                    } else {
                        let a = utf16(&position.to_string());
                        let b = utf16(&target_position.to_string());
                        self.report_incompatible_error(
                            r,
                            d::Type_at_position_0_in_source_is_not_compatible_with_type_at_position_1_in_target,
                            vec![a, b],
                        );
                    }
                }
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn properties_identical_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        excluded: Option<&HashSet<Atom>>,
    ) -> i32 {
        if !(self.flags(source) & tf::OBJECT != 0 && self.flags(target) & tf::OBJECT != 0) {
            return FALSE;
        }
        let sources = self.get_properties_of_object_type(source);
        let targets = self.get_properties_of_object_type(target);
        let sources = self.exclude_properties(&sources, excluded);
        let targets = self.exclude_properties(&targets, excluded);
        if sources.len() != targets.len() {
            return FALSE;
        }
        let mut result = TRUE;
        for source_property in sources {
            let name = self.symbol(source_property).name;
            let target_property = self.get_property_of_object_type(target, name);
            if target_property == 0 {
                return FALSE;
            }
            if !self.property_shapes_match(source_property, target_property) {
                return FALSE;
            }
            let related = if source_property == target_property {
                TRUE
            } else {
                let a = self.get_type_of_symbol(source_property);
                let b = self.get_type_of_symbol(target_property);
                self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0)
            };
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    /// The checks of `compareProperties` before comparing the types.
    fn property_shapes_match(&mut self, source: SymbolId, target: SymbolId) -> bool {
        if source == target {
            return true;
        }
        let a = self.get_declaration_modifier_flags_from_symbol(source, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        let b = self.get_declaration_modifier_flags_from_symbol(target, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        if a != b {
            return false;
        }
        if a != 0 {
            if self.get_target_symbol(source) != self.get_target_symbol(target) {
                return false;
            }
        } else if self.symbol(source).flags & sf::OPTIONAL != self.symbol(target).flags & sf::OPTIONAL {
            return false;
        }
        self.is_readonly_symbol(source) == self.is_readonly_symbol(target)
    }

    pub(crate) fn get_target_symbol(&self, s: SymbolId) -> SymbolId {
        if self.get_check_flags(s) & cf::INSTANTIATED != 0 {
            self.links(s).target
        } else {
            s
        }
    }

    fn signatures_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        construct: bool,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        if r.relation == Relation::Identity {
            return self.signatures_identical_to(r, source, target, construct);
        }
        if target == self.intrinsics.any_function || source == self.intrinsics.any_function {
            return TRUE;
        }
        let source_symbol = self.ty(source).symbol;
        let target_symbol = self.ty(target).symbol;
        let source_js = source_symbol != 0 && {
            let v = self.symbol(source_symbol).value_declaration;
            v.is_some() && self.is_js_constructor(v)
        };
        let target_js = target_symbol != 0 && {
            let v = self.symbol(target_symbol).value_declaration;
            v.is_some() && self.is_js_constructor(v)
        };
        let sources = self.get_signatures_of_type(source, construct && !source_js);
        let targets = self.get_signatures_of_type(target, construct && !target_js);
        if construct && !sources.is_empty() && !targets.is_empty() {
            use crate::generated::flags::signature_flags as sg;
            let source_abstract = self.signatures[sources[0] as usize].flags & sg::ABSTRACT != 0;
            let target_abstract = self.signatures[targets[0] as usize].flags & sg::ABSTRACT != 0;
            if source_abstract && !target_abstract {
                if report {
                    self.report_error(r, d::Cannot_assign_an_abstract_constructor_type_to_a_non_abstract_constructor_type, &[]);
                }
                return FALSE;
            }
            if !self.constructor_visibilities_are_compatible(r, sources[0], targets[0], report) {
                return FALSE;
            }
        }
        let mut result = TRUE;
        let source_flags = self.object_flags(source);
        let target_flags = self.object_flags(target);
        if source_flags & of::INSTANTIATED != 0 && target_flags & of::INSTANTIATED != 0 && source_symbol == target_symbol
            || source_flags & of::REFERENCE != 0
                && target_flags & of::REFERENCE != 0
                && self.object(source).target == self.object(target).target
        {
            for (&s, &t) in sources.iter().zip(targets.iter()) {
                let related = self.signature_related_to(r, s, t, true, report, intersection_state, construct);
                if related == FALSE {
                    return FALSE;
                }
                result &= related;
            }
        } else if sources.len() == 1 && targets.len() == 1 {
            let erase = r.relation == Relation::Comparable;
            let (s, t) = (sources[0], targets[0]);
            result = self.signature_related_to(r, s, t, erase, report, intersection_state, construct);
            if result == FALSE && report && construct && source_flags & target_flags != 0 {
                let is_constructor = |c: &Self, s: SignatureId| {
                    let d = c.signatures[s as usize].declaration;
                    d.is_some() && c.kind(d) == k::CONSTRUCTOR
                };
                if is_constructor(self, t) || is_constructor(self, s) {
                    let a = self.signature_to_string(s, true);
                    let b = self.signature_to_string(t, true);
                    self.report_error(r, d::Type_0_is_not_assignable_to_type_1, &[a, b]);
                    self.report_error(r, d::Types_of_construct_signatures_are_incompatible, &[]);
                    return result;
                }
            }
        } else {
            'outer: for &t in targets.iter() {
                let saved = self.capture_errors(r);
                let mut elaborate = report;
                for &s in sources.iter() {
                    let related = self.signature_related_to(r, s, t, true, elaborate, intersection_state, construct);
                    if related != FALSE {
                        result &= related;
                        self.reset_errors(r, &saved);
                        continue 'outer;
                    }
                    elaborate = false;
                }
                if elaborate {
                    let a = self.type_to_string(source);
                    let b = self.signature_to_string(t, construct);
                    self.report_error(r, d::Type_0_provides_no_match_for_the_signature_1, &[a, b]);
                }
                return FALSE;
            }
        }
        result
    }

    fn should_report_unmatched_property_error(&mut self, source: TypeId, target: TypeId) -> bool {
        let calls = self.get_signatures_of_structured_type(source, false);
        let constructs = self.get_signatures_of_structured_type(source, true);
        let properties = self.get_properties_of_object_type(source);
        if (!calls.is_empty() || !constructs.is_empty()) && properties.is_empty() {
            return !self.get_signatures_of_type(target, false).is_empty() && !calls.is_empty()
                || !self.get_signatures_of_type(target, true).is_empty() && !constructs.is_empty();
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn signature_related_to(
        &mut self,
        r: &mut Rel,
        source: SignatureId,
        target: SignatureId,
        erase: bool,
        report: bool,
        intersection_state: u32,
        construct: bool,
    ) -> i32 {
        let check_mode = match r.relation {
            Relation::Subtype => scm::STRICT_TOP_SIGNATURE,
            Relation::StrictSubtype => scm::STRICT_TOP_SIGNATURE | scm::STRICT_ARITY,
            _ => scm::NONE,
        };
        let source = if erase { self.get_erased_signature(source) } else { source };
        let target = if erase { self.get_erased_signature(target) } else { target };
        let incompatible = Some((source, target, construct));
        self.compare_signatures_related(
            source,
            target,
            check_mode,
            report,
            &mut Comparison::Relation(r, intersection_state),
            incompatible,
            true,
        )
    }

    fn signatures_identical_to(&mut self, r: &mut Rel, source: TypeId, target: TypeId, construct: bool) -> i32 {
        let sources = self.get_signatures_of_type(source, construct);
        let targets = self.get_signatures_of_type(target, construct);
        if sources.len() != targets.len() {
            return FALSE;
        }
        let mut result = TRUE;
        for (&s, &t) in sources.iter().zip(targets.iter()) {
            let related = self.compare_signatures_identical_in_relation(r, s, t);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn compare_signatures_identical_in_relation(&mut self, r: &mut Rel, source: SignatureId, target: SignatureId) -> i32 {
        if source == target {
            return TRUE;
        }
        let counts = |c: &mut Self, s| {
            (c.get_parameter_count(s), c.get_min_argument_count(s, 0), c.has_effective_rest_parameter(s))
        };
        if counts(self, source) != counts(self, target) {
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
                if self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0) == FALSE {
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
                if self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0) == FALSE {
                    return FALSE;
                }
            }
            source = self.instantiate_signature(source, mapper, true);
        }
        let mut result = TRUE;
        if let Some(source_this) = self.get_this_type_of_signature(source) {
            if let Some(target_this) = self.get_this_type_of_signature(target) {
                let related = self.is_related_to(r, source_this, target_this, RECURSION_BOTH, false, None, 0);
                if related == FALSE {
                    return FALSE;
                }
                result &= related;
            }
        }
        let count = self.get_parameter_count(target);
        for i in 0..count {
            let s = self.get_type_at_position(source, i);
            let t = self.get_type_at_position(target, i);
            let related = self.is_related_to(r, t, s, RECURSION_BOTH, false, None, 0);
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        let source_predicate = self.get_type_predicate_of_signature(source);
        let target_predicate = self.get_type_predicate_of_signature(target);
        result &= match (source_predicate, target_predicate) {
            (None, None) => {
                let a = self.get_return_type_of_signature(source);
                let b = self.get_return_type_of_signature(target);
                self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0)
            }
            (Some(a), Some(b)) if a.kind == b.kind && a.parameter_index == b.parameter_index => {
                if a.type_ == b.type_ {
                    TRUE
                } else {
                    match (a.type_, b.type_) {
                        (Some(a), Some(b)) => self.is_related_to(r, a, b, RECURSION_BOTH, false, None, 0),
                        _ => FALSE,
                    }
                }
            }
            _ => FALSE,
        };
        result
    }

    fn compare(&mut self, comparison: &mut Comparison, source: TypeId, target: TypeId, report: bool) -> i32 {
        match comparison {
            Comparison::Relation(r, state) => {
                let state = *state;
                self.is_related_to(r, source, target, RECURSION_BOTH, report, None, state)
            }
            Comparison::Assignable => self.compare_types_assignable(source, target),
        }
    }

    fn comparison_error(&mut self, comparison: &mut Comparison, message: Message, args: &[Vec<u16>]) {
        if let Comparison::Relation(r, _) = comparison {
            self.report_error(r, message, args);
        }
    }

    pub(crate) fn is_signature_assignable_to(&mut self, source: SignatureId, target: SignatureId) -> bool {
        self.compare_signatures_related(source, target, scm::IGNORE_RETURN_TYPES, false, &mut Comparison::Assignable, None, false)
            != FALSE
    }

    /// `compareSignaturesRelated`. `incompatible` names the signatures whose return types the
    /// incompatibility reporter describes; `mark_unreliable` is whether rest types report
    /// unreliable variance.
    #[allow(clippy::too_many_arguments)]
    fn compare_signatures_related(
        &mut self,
        source: SignatureId,
        target: SignatureId,
        check_mode: u32,
        report: bool,
        comparison: &mut Comparison,
        incompatible: Option<(SignatureId, SignatureId, bool)>,
        mark_unreliable: bool,
    ) -> i32 {
        if source == target {
            return TRUE;
        }
        if !(check_mode & scm::STRICT_TOP_SIGNATURE != 0 && self.is_top_signature(source)) && self.is_top_signature(target) {
            return TRUE;
        }
        if check_mode & scm::STRICT_TOP_SIGNATURE != 0 && self.is_top_signature(source) && !self.is_top_signature(target) {
            return FALSE;
        }
        let mut source = source;
        let mut target = target;
        let target_count = self.get_parameter_count(target);
        let more_parameters = !self.has_effective_rest_parameter(target)
            && if check_mode & scm::STRICT_ARITY != 0 {
                self.has_effective_rest_parameter(source) || self.get_parameter_count(source) > target_count
            } else {
                self.get_min_argument_count(source, 0) > target_count
            };
        if more_parameters {
            if report && check_mode & scm::STRICT_ARITY == 0 {
                let a = utf16(&self.get_min_argument_count(source, 0).to_string());
                let b = utf16(&target_count.to_string());
                self.comparison_error(
                    comparison,
                    d::Target_signature_provides_too_few_arguments_Expected_0_or_more_but_got_1,
                    &[a, b],
                );
            }
            return FALSE;
        }
        let source_parameters = self.signatures[source as usize].type_parameters.clone();
        let target_parameters = self.signatures[target as usize].type_parameters.clone();
        if source_parameters.is_some() && source_parameters != target_parameters {
            target = self.get_canonical_signature(target);
            source = self.instantiate_signature_in_context_of(source, target);
        }
        let source_count = self.get_parameter_count(source);
        let source_rest = self.get_non_array_rest_type(source);
        let target_rest = self.get_non_array_rest_type(target);
        if mark_unreliable {
            if let Some(rest) = source_rest.or(target_rest) {
                if rest == self.intrinsics.marker_super
                    || rest == self.intrinsics.marker_sub
                    || rest == self.intrinsics.marker_other
                {
                    self.mark_variance(true);
                }
            }
        }
        let declaration = self.signatures[target as usize].declaration;
        let kind = if declaration.is_some() { self.kind(declaration) } else { 0 };
        let strict_variance = check_mode & scm::CALLBACK == 0
            && self.program.options.strict_function_types()
            && kind != k::METHOD_DECLARATION
            && kind != k::METHOD_SIGNATURE
            && kind != k::CONSTRUCTOR;
        let mut result = TRUE;
        if let Some(source_this) = self.get_this_type_of_signature(source) {
            if source_this != self.intrinsics.void {
                if let Some(target_this) = self.get_this_type_of_signature(target) {
                    let mut related = if strict_variance {
                        FALSE
                    } else {
                        self.compare(comparison, source_this, target_this, false)
                    };
                    if related == FALSE {
                        related = self.compare(comparison, target_this, source_this, report);
                    }
                    if related == FALSE {
                        if report {
                            self.comparison_error(comparison, d::The_this_types_of_each_signature_are_incompatible, &[]);
                        }
                        return FALSE;
                    }
                    result &= related;
                }
            }
        }
        let has_rest = source_rest.is_some() || target_rest.is_some();
        let count = if has_rest { source_count.min(target_count) } else { source_count.max(target_count) };
        let rest_index = if has_rest { count.checked_sub(1) } else { None };
        for i in 0..count {
            let source_type = if Some(i) == rest_index {
                Some(self.get_rest_or_any_type_at_position(source, i))
            } else {
                self.try_get_type_at_position(source, i)
            };
            let target_type = if Some(i) == rest_index {
                Some(self.get_rest_or_any_type_at_position(target, i))
            } else {
                self.try_get_type_at_position(target, i)
            };
            let (Some(source_type), Some(target_type)) = (source_type, target_type) else {
                continue;
            };
            if source_type == target_type && check_mode & scm::STRICT_ARITY == 0 {
                continue;
            }
            let source_sig = if check_mode & scm::CALLBACK != 0 || self.is_instantiated_generic_parameter(source, i) {
                None
            } else {
                let t = self.get_non_nullable_type(source_type);
                self.get_single_call_signature(t)
            };
            let target_sig = if check_mode & scm::CALLBACK != 0 || self.is_instantiated_generic_parameter(target, i) {
                None
            } else {
                let t = self.get_non_nullable_type(target_type);
                self.get_single_call_signature(t)
            };
            let callbacks = match (source_sig, target_sig) {
                (Some(a), Some(b)) => {
                    self.get_type_predicate_of_signature(a).is_none()
                        && self.get_type_predicate_of_signature(b).is_none()
                        && self.get_type_facts(source_type, type_facts::IS_UNDEFINED_OR_NULL)
                            == self.get_type_facts(target_type, type_facts::IS_UNDEFINED_OR_NULL)
                }
                _ => false,
            };
            let mut related = if callbacks {
                let mode = check_mode & scm::STRICT_ARITY
                    | if strict_variance { scm::STRICT_CALLBACK } else { scm::BIVARIANT_CALLBACK };
                self.compare_signatures_related(
                    target_sig.expect("callback"),
                    source_sig.expect("callback"),
                    mode,
                    report,
                    comparison,
                    incompatible,
                    mark_unreliable,
                )
            } else {
                let mut related = if check_mode & scm::CALLBACK == 0 && !strict_variance {
                    self.compare(comparison, source_type, target_type, false)
                } else {
                    FALSE
                };
                if related == FALSE {
                    related = self.compare(comparison, target_type, source_type, report);
                }
                related
            };
            if related != FALSE
                && check_mode & scm::STRICT_ARITY != 0
                && i >= self.get_min_argument_count(source, 0)
                && i < self.get_min_argument_count(target, 0)
                && self.compare(comparison, source_type, target_type, false) != FALSE
            {
                related = FALSE;
            }
            if related == FALSE {
                if report {
                    let a = self.get_parameter_name_at_position(source, i);
                    let b = self.get_parameter_name_at_position(target, i);
                    let a = self.atoms.get(a).to_vec();
                    let b = self.atoms.get(b).to_vec();
                    self.comparison_error(comparison, d::Types_of_parameters_0_and_1_are_incompatible, &[a, b]);
                }
                return FALSE;
            }
            result &= related;
        }
        if check_mode & scm::IGNORE_RETURN_TYPES == 0 {
            let target_return = if self.is_resolving_return_type_of_signature(target) {
                self.intrinsics.any
            } else {
                let declaration = self.signatures[target as usize].declaration;
                if declaration.is_some() && self.is_js_constructor(declaration) {
                    self.unported("JS constructor return type");
                }
                self.get_return_type_of_signature(target)
            };
            if target_return == self.intrinsics.void || target_return == self.intrinsics.any {
                return result;
            }
            let source_return = if self.is_resolving_return_type_of_signature(source) {
                self.intrinsics.any
            } else {
                self.get_return_type_of_signature(source)
            };
            if let Some(target_predicate) = self.get_type_predicate_of_signature(target) {
                if let Some(source_predicate) = self.get_type_predicate_of_signature(source) {
                    result &= self.compare_type_predicate_related_to(
                        &source_predicate,
                        &target_predicate,
                        report,
                        comparison,
                    );
                } else if target_predicate.kind == tpk::IDENTIFIER || target_predicate.kind == tpk::THIS {
                    if report {
                        let a = self.signature_to_string(source, false);
                        self.comparison_error(comparison, d::Signature_0_must_be_a_type_predicate, &[a]);
                    }
                    return FALSE;
                }
            } else {
                let mut related = if check_mode & scm::BIVARIANT_CALLBACK != 0 {
                    self.compare(comparison, target_return, source_return, false)
                } else {
                    FALSE
                };
                if related == FALSE {
                    related = self.compare(comparison, source_return, target_return, report);
                }
                result &= related;
                if result == FALSE && report {
                    if let (Some((a, b, construct)), Comparison::Relation(r, _)) = (incompatible, &mut *comparison) {
                        self.report_incompatible_return(r, a, b, construct, source_return, target_return);
                    }
                }
            }
        }
        result
    }

    fn report_incompatible_return(
        &mut self,
        r: &mut Rel,
        source_signature: SignatureId,
        target_signature: SignatureId,
        construct: bool,
        source: TypeId,
        target: TypeId,
    ) {
        let no_arguments = self.signatures[source_signature as usize].parameters.is_empty()
            && self.signatures[target_signature as usize].parameters.is_empty();
        let message = match (construct, no_arguments) {
            (false, true) => d::Call_signatures_with_no_arguments_have_incompatible_return_types_0_and_1,
            (false, false) => d::Call_signature_return_types_0_and_1_are_incompatible,
            (true, true) => d::Construct_signatures_with_no_arguments_have_incompatible_return_types_0_and_1,
            (true, false) => d::Construct_signature_return_types_0_and_1_are_incompatible,
        };
        let a = self.type_to_string(source);
        let b = self.type_to_string(target);
        self.report_incompatible_error(r, message, vec![a, b]);
    }

    fn compare_type_predicate_related_to(
        &mut self,
        source: &TypePredicate,
        target: &TypePredicate,
        report: bool,
        comparison: &mut Comparison,
    ) -> i32 {
        if source.kind != target.kind {
            if report {
                self.comparison_error(comparison, d::A_this_based_type_guard_is_not_compatible_with_a_parameter_based_type_guard, &[]);
                self.report_predicate_mismatch(source, target, comparison);
            }
            return FALSE;
        }
        if (source.kind == tpk::IDENTIFIER || source.kind == tpk::ASSERTS_IDENTIFIER)
            && source.parameter_index != target.parameter_index
        {
            if report {
                let a = self.atoms.get(source.parameter_name).to_vec();
                let b = self.atoms.get(target.parameter_name).to_vec();
                self.comparison_error(comparison, d::Parameter_0_is_not_in_the_same_position_as_parameter_1, &[a, b]);
                self.report_predicate_mismatch(source, target, comparison);
            }
            return FALSE;
        }
        let related = if source.type_ == target.type_ {
            TRUE
        } else {
            match (source.type_, target.type_) {
                (Some(a), Some(b)) => self.compare(comparison, a, b, report),
                _ => FALSE,
            }
        };
        if related == FALSE && report {
            self.report_predicate_mismatch(source, target, comparison);
        }
        related
    }

    fn report_predicate_mismatch(&mut self, source: &TypePredicate, target: &TypePredicate, comparison: &mut Comparison) {
        let a = self.type_predicate_to_string(source);
        let b = self.type_predicate_to_string(target);
        self.comparison_error(comparison, d::Type_predicate_0_is_not_assignable_to_1, &[a, b]);
    }

    fn members_related_to_index_info(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        info: IndexInfoId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let mut result = TRUE;
        let target = self.index_infos[info as usize];
        let key_type = target.key_type;
        let properties = if self.flags(source) & tf::INTERSECTION != 0 {
            self.get_properties_of_type(source)
        } else {
            self.get_properties_of_object_type(source)
        };
        for property in properties.iter().copied() {
            if self.is_ignored_jsx_property(source, property) {
                continue;
            }
            let literal = self.get_literal_type_from_property(property, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
            if !self.is_applicable_index_type(literal, key_type) {
                continue;
            }
            let property_type = self.get_non_missing_type_of_symbol(property);
            let exact = self.program.options.exact_optional_property_types;
            let t = if exact
                || self.flags(property_type) & tf::UNDEFINED != 0
                || key_type == self.intrinsics.number
                || self.symbol(property).flags & sf::OPTIONAL == 0
            {
                property_type
            } else {
                self.get_type_with_facts(property_type, type_facts::NE_UNDEFINED)
            };
            let related = self.is_related_to(r, t, target.type_, RECURSION_BOTH, report, None, intersection_state);
            if related == FALSE {
                if report {
                    let a = self.symbol_to_string(property);
                    self.report_error(r, d::Property_0_is_incompatible_with_index_signature, &[a]);
                }
                return FALSE;
            }
            result &= related;
        }
        for source_info in self.get_index_infos_of_type(source).iter().copied() {
            let source_key = self.index_infos[source_info as usize].key_type;
            if self.is_applicable_index_type(source_key, key_type) {
                let related = self.index_info_related_to(r, source_info, info, report, intersection_state);
                if related == FALSE {
                    return FALSE;
                }
                result &= related;
            }
        }
        result
    }

    fn index_info_related_to(
        &mut self,
        r: &mut Rel,
        source: IndexInfoId,
        target: IndexInfoId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let source = self.index_infos[source as usize];
        let target = self.index_infos[target as usize];
        let related = self.is_related_to(r, source.type_, target.type_, RECURSION_BOTH, report, None, intersection_state);
        if related == FALSE && report {
            if source.key_type == target.key_type {
                let a = self.type_to_string(source.key_type);
                self.report_error(r, d::_0_index_signatures_are_incompatible, &[a]);
            } else {
                let a = self.type_to_string(source.key_type);
                let b = self.type_to_string(target.key_type);
                self.report_error(r, d::_0_and_1_index_signatures_are_incompatible, &[a, b]);
            }
        }
        related
    }

    fn index_signatures_related_to(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        target: TypeId,
        source_is_primitive: bool,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        if r.relation == Relation::Identity {
            return self.index_signatures_identical_to(r, source, target);
        }
        let infos = self.get_index_infos_of_type(target);
        let string = self.intrinsics.string;
        let has_string = infos.iter().any(|&i| self.index_infos[i as usize].key_type == string);
        let mut result = TRUE;
        for info in infos.iter().copied() {
            let target_type = self.index_infos[info as usize].type_;
            let related = if r.relation != Relation::StrictSubtype
                && !source_is_primitive
                && has_string
                && self.flags(target_type) & tf::ANY != 0
            {
                TRUE
            } else if self.is_generic_mapped_type(source) && has_string {
                let template = self.get_template_type_from_mapped_type(source);
                self.is_related_to(r, template, target_type, RECURSION_BOTH, report, None, 0)
            } else {
                self.type_related_to_index_info(r, source, info, report, intersection_state)
            };
            if related == FALSE {
                return FALSE;
            }
            result &= related;
        }
        result
    }

    fn type_related_to_index_info(
        &mut self,
        r: &mut Rel,
        source: TypeId,
        info: IndexInfoId,
        report: bool,
        intersection_state: u32,
    ) -> i32 {
        let key_type = self.index_infos[info as usize].key_type;
        if let Some(source_info) = self.get_applicable_index_info(source, key_type) {
            return self.index_info_related_to(r, source_info, info, report, intersection_state);
        }
        if intersection_state & INTERSECTION_STATE_SOURCE == 0
            && (r.relation != Relation::StrictSubtype || self.object_flags(source) & of::FRESH_LITERAL != 0)
            && self.is_object_type_with_inferable_index(source)
        {
            return self.members_related_to_index_info(r, source, info, report, intersection_state);
        }
        if report {
            let a = self.type_to_string(key_type);
            let b = self.type_to_string(source);
            self.report_error(r, d::Index_signature_for_type_0_is_missing_in_type_1, &[a, b]);
        }
        FALSE
    }

    fn index_signatures_identical_to(&mut self, r: &mut Rel, source: TypeId, target: TypeId) -> i32 {
        let sources = self.get_index_infos_of_type(source);
        let targets = self.get_index_infos_of_type(target);
        if sources.len() != targets.len() {
            return FALSE;
        }
        for info in targets.iter().copied() {
            let target_info = self.index_infos[info as usize];
            let Some(source_info) = self.get_index_info_of_type(source, target_info.key_type) else {
                return FALSE;
            };
            let source_info = self.index_infos[source_info as usize];
            if !(self.is_related_to(r, source_info.type_, target_info.type_, RECURSION_BOTH, false, None, 0) != FALSE
                && source_info.is_readonly == target_info.is_readonly)
            {
                return FALSE;
            }
        }
        TRUE
    }

    fn constructor_visibilities_are_compatible(
        &mut self,
        r: &mut Rel,
        source: SignatureId,
        target: SignatureId,
        report: bool,
    ) -> bool {
        let a = self.signatures[source as usize].declaration;
        let b = self.signatures[target as usize].declaration;
        if a.is_none() || b.is_none() {
            return true;
        }
        let source = self.modifier_flags(a) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        let target = self.modifier_flags(b) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        if target == mf::PRIVATE
            || target == mf::PROTECTED && source != mf::PRIVATE
            || target != mf::PROTECTED && source == 0
        {
            return true;
        }
        if report {
            let visibility = |f: u32| {
                utf16(if f == mf::PRIVATE {
                    "private"
                } else if f == mf::PROTECTED {
                    "protected"
                } else {
                    "public"
                })
            };
            let (a, b) = (visibility(source), visibility(target));
            self.report_error(r, d::Cannot_assign_a_0_constructor_type_to_a_1_constructor_type, &[a, b]);
        }
        false
    }

    // Declaring classes.

    fn for_each_property(&mut self, property: SymbolId, f: &mut dyn FnMut(&mut Self, SymbolId) -> bool) -> bool {
        if self.get_check_flags(property) & cf::SYNTHETIC != 0 {
            let containing = self.links(property).containing_type.unwrap_or(0);
            let name = self.symbol(property).name;
            for t in self.types_of(containing) {
                let p = self.get_property_of_type(t, name);
                if p != 0 && self.for_each_property(p, f) {
                    return true;
                }
            }
            return false;
        }
        f(self, property)
    }

    pub(crate) fn get_declaring_class(&mut self, property: SymbolId) -> Option<TypeId> {
        let parent = self.symbol(property).parent;
        if parent != 0 && self.symbol(parent).flags & sf::CLASS != 0 {
            let parent = self.get_parent_of_symbol(property);
            Some(self.get_declared_type_of_symbol(parent))
        } else {
            None
        }
    }

    fn is_valid_override_of(&mut self, source: SymbolId, target: SymbolId) -> bool {
        !self.for_each_property(target, &mut |c, tp| {
            if c.get_declaration_modifier_flags_from_symbol(tp, false) & mf::PROTECTED != 0 {
                let Some(class) = c.get_declaring_class(tp) else {
                    return false;
                };
                !c.is_property_in_class_derived_from(source, class)
            } else {
                false
            }
        })
    }

    fn is_property_in_class_derived_from(&mut self, property: SymbolId, base: TypeId) -> bool {
        self.for_each_property(property, &mut |c, sp| match c.get_declaring_class(sp) {
            Some(class) => c.has_base_type(class, base),
            None => false,
        })
    }

    // Keys, variances and weak types.

    pub(crate) fn get_relation_key(
        &mut self,
        source: TypeId,
        target: TypeId,
        intersection_state: u32,
        relation: Relation,
        ignore_constraints: bool,
    ) -> String {
        let (mut source, mut target) = (source, target);
        if relation == Relation::Identity && source > target {
            std::mem::swap(&mut source, &mut target);
        }
        let postfix = if intersection_state != 0 { format!(":{intersection_state}") } else { String::new() };
        if self.is_type_reference_with_generic_arguments(source) && self.is_type_reference_with_generic_arguments(target) {
            let mut parameters = Vec::new();
            let mut marker = false;
            let a = self.get_type_reference_id(source, 0, &mut parameters, &mut marker, ignore_constraints);
            let b = self.get_type_reference_id(target, 0, &mut parameters, &mut marker, ignore_constraints);
            let marker = if marker { "*" } else { "" };
            return format!("{marker}{a},{b}{postfix}");
        }
        format!("{source},{target}{postfix}")
    }

    fn is_type_reference_with_generic_arguments(&mut self, t: TypeId) -> bool {
        if self.object_flags(t) & of::REFERENCE == 0 || self.flags(t) & tf::OBJECT == 0 || self.object(t).node.is_some() {
            return false;
        }
        let arguments = self.get_type_arguments(t);
        arguments.iter().any(|&a| {
            self.flags(a) & tf::TYPE_PARAMETER != 0 || self.is_type_reference_with_generic_arguments(a)
        })
    }

    fn get_type_reference_id(
        &mut self,
        t: TypeId,
        depth: u32,
        parameters: &mut Vec<TypeId>,
        marker: &mut bool,
        ignore_constraints: bool,
    ) -> String {
        let mut result = self.object(t).target.to_string();
        for a in self.get_type_arguments(t).iter().copied() {
            if self.flags(a) & tf::TYPE_PARAMETER != 0 {
                if ignore_constraints || self.get_constraint_of_type_parameter(a).is_none() {
                    let index = parameters.iter().position(|&p| p == a).unwrap_or_else(|| {
                        parameters.push(a);
                        parameters.len() - 1
                    });
                    result.push_str(&format!("={index}"));
                    continue;
                }
                *marker = true;
            } else if depth < 4 && self.is_type_reference_with_generic_arguments(a) {
                let inner = self.get_type_reference_id(a, depth + 1, parameters, marker, ignore_constraints);
                result.push_str(&format!("<{inner}>"));
                continue;
            }
            result.push_str(&format!("-{a}"));
        }
        result
    }

    /// `getVariances`; `None` while they are being computed (the empty array of TypeScript).
    pub(crate) fn get_variances(&mut self, t: TypeId) -> Option<List<u32>> {
        if t == self.global_array_type || t == self.global_readonly_array_type || self.object_flags(t) & of::TUPLE != 0 {
            return Some(vec![vf::COVARIANT].into());
        }
        let symbol = self.ty(t).symbol;
        let parameters = self.object(t).type_parameters.clone().unwrap_or_else(empty_list);
        self.get_variances_worker(symbol, &parameters)
    }

    pub(crate) fn get_alias_variances(&mut self, symbol: SymbolId) -> Option<List<u32>> {
        let parameters = self.links(symbol).type_parameters.clone().unwrap_or_else(empty_list);
        self.get_variances_worker(symbol, &parameters)
    }

    fn get_variances_worker(&mut self, symbol: SymbolId, parameters: &[TypeId]) -> Option<List<u32>> {
        if let Some(v) = self.links(symbol).variances.clone() {
            return (!v.is_empty() || parameters.is_empty()).then_some(v);
        }
        let old_computation = self.in_variance_computation;
        let saved_start = self.resolution_start;
        if !self.in_variance_computation {
            self.in_variance_computation = true;
            self.resolution_start = self.resolution_targets.len();
        }
        self.links_mut(symbol).variances = Some(empty_list());
        let mut variances = Vec::new();
        for &parameter in parameters {
            let modifiers = self.get_type_parameter_modifiers(parameter);
            let variance = if modifiers & mf::OUT != 0 {
                if modifiers & mf::IN != 0 { vf::INVARIANT } else { vf::COVARIANT }
            } else if modifiers & mf::IN != 0 {
                vf::CONTRAVARIANT
            } else {
                let old_marker = std::mem::take(&mut self.outofband_variance_marker);
                self.outofband_variance_marker.push(0);
                let marker_super = self.intrinsics.marker_super;
                let marker_sub = self.intrinsics.marker_sub;
                let with_super = self.create_marker_type(symbol, parameter, marker_super);
                let with_sub = self.create_marker_type(symbol, parameter, marker_sub);
                let mut variance = if self.is_type_assignable_to(with_sub, with_super) { vf::COVARIANT } else { 0 }
                    | if self.is_type_assignable_to(with_super, with_sub) { vf::CONTRAVARIANT } else { 0 };
                if variance == vf::BIVARIANT {
                    let marker_other = self.intrinsics.marker_other;
                    let with_other = self.create_marker_type(symbol, parameter, marker_other);
                    if self.is_type_assignable_to(with_other, with_super) {
                        variance = vf::INDEPENDENT;
                    }
                }
                let reported = self.outofband_variance_marker.first().copied().unwrap_or(0);
                self.outofband_variance_marker = old_marker;
                variance | reported & (vf::UNMEASURABLE | vf::UNRELIABLE)
            };
            variances.push(variance);
        }
        if !old_computation {
            self.in_variance_computation = false;
            self.resolution_start = saved_start;
        }
        let variances: List<u32> = variances.into();
        self.links_mut(symbol).variances = Some(variances.clone());
        Some(variances)
    }

    pub(crate) fn create_marker_type(&mut self, symbol: SymbolId, source: TypeId, target: TypeId) -> TypeId {
        let mapper = self.create_unary_mapper(source, target);
        let t = self.get_declared_type_of_symbol(symbol);
        if self.is_error_type(t) {
            return t;
        }
        let result = if self.symbol(symbol).flags & sf::TYPE_ALIAS != 0 {
            let parameters = self.links(symbol).type_parameters.clone().unwrap_or_else(empty_list);
            let arguments = self.instantiate_types(&parameters, mapper);
            self.get_type_alias_instantiation(symbol, Some(arguments.into()), 0, None)
        } else {
            let parameters = self.object(t).type_parameters.clone().unwrap_or_else(empty_list);
            let arguments = self.instantiate_types(&parameters, mapper);
            self.create_type_reference(t, Some(arguments.into()))
        };
        self.marker_types.insert(result);
        result
    }

    fn is_marker_type(&self, t: TypeId) -> bool {
        self.marker_types.contains(&t)
    }

    pub(crate) fn get_type_parameter_modifiers(&mut self, parameter: TypeId) -> u32 {
        let symbol = self.ty(parameter).symbol;
        let mut modifiers = 0;
        if symbol != 0 {
            for declaration in self.symbol(symbol).declarations.clone() {
                modifiers |= self.modifier_flags(declaration);
            }
        }
        modifiers & (mf::IN | mf::OUT | mf::CONST)
    }

    pub(crate) fn is_weak_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            let resolved = self.resolve_structured_type_members(t);
            return resolved.call_signatures.is_empty()
                && resolved.construct_signatures.is_empty()
                && resolved.index_infos.is_empty()
                && !resolved.properties.is_empty()
                && resolved.properties.iter().all(|&p| self.symbol(p).flags & sf::OPTIONAL != 0);
        }
        if let TypeData::Substitution { base_type, .. } = self.ty(t).data {
            return self.is_weak_type(base_type);
        }
        if flags & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().all(|c| self.is_weak_type(c));
        }
        false
    }

    fn has_common_properties(&mut self, source: TypeId, target: TypeId, jsx: bool) -> bool {
        for property in self.get_properties_of_type(source).iter().copied() {
            let name = self.symbol(property).name;
            if self.is_known_property(target, name, jsx) {
                return true;
            }
        }
        false
    }

    pub(crate) fn type_has_call_or_construct_signatures(&mut self, t: TypeId) -> bool {
        !self.get_signatures_of_type(t, false).is_empty() || !self.get_signatures_of_type(t, true).is_empty()
    }

    // Best matching union members, for error reporting.

    pub(crate) fn get_best_matching_type(&mut self, source: TypeId, target: TypeId, comparer: Comparer) -> Option<TypeId> {
        self.find_matching_discriminant_type(source, target, comparer)
            .or_else(|| self.find_matching_type_reference_or_alias(source, target))
            .or_else(|| self.find_best_type_for_object_literal(source, target))
            .or_else(|| self.find_best_type_for_invokable(source, target))
            .or_else(|| self.find_most_overlappy_type(source, target))
    }

    fn find_matching_type_reference_or_alias(&mut self, source: TypeId, target: TypeId) -> Option<TypeId> {
        let source_flags = self.object_flags(source);
        if source_flags & (of::REFERENCE | of::ANONYMOUS) != 0 && self.flags(target) & tf::UNION != 0 {
            return self.types_of(target).into_iter().find(|&t| {
                if self.flags(t) & tf::OBJECT != 0 {
                    let overlap = source_flags & self.object_flags(t);
                    if overlap & of::REFERENCE != 0 {
                        return self.object(source).target == self.object(t).target;
                    }
                    if overlap & of::ANONYMOUS != 0 {
                        let a = self.ty(source).alias.as_ref().map(|a| a.symbol);
                        return a.is_some() && a == self.ty(t).alias.as_ref().map(|a| a.symbol);
                    }
                }
                false
            });
        }
        None
    }

    fn find_best_type_for_object_literal(&mut self, source: TypeId, target: TypeId) -> Option<TypeId> {
        if self.object_flags(source) & of::OBJECT_LITERAL != 0 && self.some_type(target, |c, t| c.is_array_like_type(t)) {
            return self.types_of(target).into_iter().find(|&t| !self.is_array_like_type(t));
        }
        None
    }

    fn find_best_type_for_invokable(&mut self, source: TypeId, target: TypeId) -> Option<TypeId> {
        let mut construct = false;
        let has = !self.get_signatures_of_type(source, false).is_empty() || {
            construct = true;
            !self.get_signatures_of_type(source, true).is_empty()
        };
        if has {
            return self
                .types_of(target)
                .into_iter()
                .find(|&t| !self.get_signatures_of_type(t, construct).is_empty());
        }
        None
    }

    fn find_most_overlappy_type(&mut self, source: TypeId, target: TypeId) -> Option<TypeId> {
        let excluded = tf::PRIMITIVE | tf::INSTANTIABLE_PRIMITIVE;
        let mut best = None;
        if self.flags(source) & excluded == 0 {
            let mut matching = 0;
            for t in self.types_of(target) {
                if self.flags(t) & excluded != 0 {
                    continue;
                }
                let a = self.get_index_type(source);
                let b = self.get_index_type(t);
                let overlap = self.get_intersection_type(&[a, b]);
                if self.flags(overlap) & tf::INDEX != 0 {
                    return Some(t);
                }
                if self.is_unit_type(overlap) || self.flags(overlap) & tf::UNION != 0 {
                    let len = if self.flags(overlap) & tf::UNION != 0 {
                        self.types_of(overlap).iter().filter(|&&u| self.is_unit_type(u)).count()
                    } else {
                        1
                    };
                    if len >= matching {
                        best = Some(t);
                        matching = len;
                    }
                }
            }
        }
        best
    }

    pub(crate) fn filter_primitives_if_contains_non_primitive(&mut self, t: TypeId) -> TypeId {
        if self.maybe_type_of_kind(t, tf::NON_PRIMITIVE) {
            let result = self.filter_type(t, |c, t| c.flags(t) & tf::PRIMITIVE == 0);
            if self.flags(result) & tf::NEVER == 0 {
                return result;
            }
        }
        t
    }

    pub(crate) fn find_matching_discriminant_type(
        &mut self,
        source: TypeId,
        target: TypeId,
        comparer: Comparer,
    ) -> Option<TypeId> {
        if self.flags(target) & tf::UNION != 0 && self.flags(source) & (tf::INTERSECTION | tf::OBJECT) != 0 {
            if let Some(matching) = self.get_matching_union_constituent_for_type(target, source) {
                return Some(matching);
            }
            let properties = self.get_properties_of_type(source);
            if let Some(filtered) = self.find_discriminant_properties(&properties, target) {
                let discriminated = self.discriminate_type_by_discriminable_items(target, &filtered, comparer);
                if discriminated != target {
                    return Some(discriminated);
                }
            }
        }
        None
    }

    fn discriminate_type_by_discriminable_items(
        &mut self,
        target: TypeId,
        properties: &[SymbolId],
        comparer: Comparer,
    ) -> TypeId {
        let types = self.types_of(target);
        let mut include: Vec<i32> =
            types.iter().map(|&t| if self.flags(t) & tf::PRIMITIVE != 0 { FALSE } else { TRUE }).collect();
        for &property in properties {
            let mut matched = false;
            let name = self.symbol(property).name;
            for i in 0..types.len() {
                if include[i] != FALSE {
                    if let Some(target_type) = self.get_type_of_property_or_index_signature_of_type(types[i], name) {
                        let t = self.get_type_of_symbol(property);
                        let related = self.some_type(t, |c, t| match comparer {
                            Comparer::Relation => c.is_type_assignable_to(t, target_type),
                        });
                        if related {
                            matched = true;
                        } else {
                            include[i] = MAYBE;
                        }
                    }
                }
            }
            for i in 0..types.len() {
                if include[i] == MAYBE {
                    include[i] = if matched { FALSE } else { TRUE };
                }
            }
        }
        let filtered = if include.contains(&FALSE) {
            let kept: Vec<TypeId> =
                types.iter().zip(&include).filter(|(_, &i)| i != FALSE).map(|(&t, _)| t).collect();
            self.get_union_type_ex(&kept, union_reduction::NONE, 0, None, 0)
        } else {
            target
        };
        if self.flags(filtered) & tf::NEVER != 0 {
            target
        } else {
            filtered
        }
    }

    // Elaboration at the failing expression.

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn elaborate_error(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        head: Option<Message>,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        if node.is_none() || self.is_or_has_generic_conditional(target) {
            return false;
        }
        if !self.check_type_related_to(source, target, relation, Node::NONE, None, None, None)
            && self.elaborate_did_you_mean_to_call_or_construct(node, source, target, relation, head, chain, output.as_deref_mut())
        {
            return true;
        }
        match self.kind(node) {
            k::AS_EXPRESSION if !self.is_const_assertion(node) => {}
            k::AS_EXPRESSION | k::JSX_EXPRESSION | k::PARENTHESIZED_EXPRESSION => {
                let inner = self.expression(node);
                return self.elaborate_error(inner, source, target, relation, head, chain, output);
            }
            k::BINARY_EXPRESSION => {
                let operator = self.operator(node);
                if operator == k::EQUALS_TOKEN || operator == k::COMMA_TOKEN {
                    let right = self.child(node, F::Right);
                    return self.elaborate_error(right, source, target, relation, head, chain, output);
                }
            }
            k::OBJECT_LITERAL_EXPRESSION => {
                return self.elaborate_object_literal(node, source, target, relation, chain, output);
            }
            k::ARRAY_LITERAL_EXPRESSION => {
                return self.elaborate_array_literal(node, source, target, relation, chain, output);
            }
            k::JSX_ATTRIBUTES => {
                return self.elaborate_jsx_components(node, source, target, relation, chain, output);
            }
            k::ARROW_FUNCTION => {
                return self.elaborate_arrow_function(node, source, target, relation, chain, output);
            }
            _ => {}
        }
        false
    }

    fn is_or_has_generic_conditional(&mut self, t: TypeId) -> bool {
        self.flags(t) & tf::CONDITIONAL != 0
            || self.flags(t) & tf::INTERSECTION != 0
                && self.types_of(t).into_iter().any(|c| self.is_or_has_generic_conditional(c))
    }

    #[allow(clippy::too_many_arguments)]
    fn elaborate_did_you_mean_to_call_or_construct(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        head: Option<Message>,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let calls = self.get_signatures_of_type(source, false);
        let constructs = self.get_signatures_of_type(source, true);
        for (signatures, construct) in [(constructs, true), (calls, false)] {
            let mut found = false;
            for &s in signatures.iter() {
                let returned = self.get_return_type_of_signature(s);
                if self.flags(returned) & (tf::ANY | tf::NEVER) == 0
                    && self.check_type_related_to(returned, target, relation, Node::NONE, None, None, None)
                {
                    found = true;
                    break;
                }
            }
            if found {
                let mut local = ErrorOutput::default();
                let out = output.as_deref_mut().unwrap_or(&mut local);
                let logged = !out.skip_logging;
                self.check_type_related_to(source, target, Relation::Assignable, node, head, chain, Some(&mut *out));
                let message = if construct {
                    d::Did_you_mean_to_use_new_with_this_expression
                } else {
                    d::Did_you_mean_to_call_this_expression
                };
                let related = self.diagnostic_for_node(node, message, &[]);
                if let Some(last) = out.errors.last_mut() {
                    last.related.push(related.clone());
                }
                if logged {
                    if let Some(last) = self.diagnostics.last_mut() {
                        last.related.push(related);
                    }
                }
                return true;
            }
        }
        false
    }

    fn elaborate_arrow_function(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let body = self.child(node, F::Body);
        if body.is_none() || self.kind(body) == k::BLOCK {
            return false;
        }
        if self.parameters_of(node).into_iter().any(|p| self.type_node(p).is_some()) {
            return false;
        }
        let Some(source_signature) = self.get_single_call_signature(source) else {
            return false;
        };
        let targets = self.get_signatures_of_type(target, false);
        if targets.is_empty() {
            return false;
        }
        let source_return = self.get_return_type_of_signature(source_signature);
        let returns: Vec<TypeId> = targets.iter().map(|&s| self.get_return_type_of_signature(s)).collect();
        let target_return = self.get_union_type(&returns);
        if !self.check_type_related_to(source_return, target_return, relation, Node::NONE, None, None, None) {
            let elaborated =
                self.elaborate_error(body, source_return, target_return, relation, None, chain, output.as_deref_mut());
            if elaborated {
                return true;
            }
            let mut local = ErrorOutput::default();
            let out = output.as_deref_mut().unwrap_or(&mut local);
            let logged = !out.skip_logging;
            let before = out.errors.len();
            self.check_type_related_to(source_return, target_return, relation, body, None, chain, Some(&mut *out));
            if out.errors.len() > before {
                let mut related = Vec::new();
                let symbol = self.ty(target).symbol;
                if symbol != 0 {
                    if let Some(&declaration) = self.symbol(symbol).declarations.first() {
                        related.push(self.diagnostic_for_node(
                            declaration,
                            d::The_expected_type_comes_from_the_return_type_of_this_signature,
                            &[],
                        ));
                    }
                }
                use crate::generated::flags::modifier_flags as mflags;
                let then = self.atom("then");
                if self.modifier_flags(node) & mflags::ASYNC == 0
                    && self.get_type_of_property_of_type(source_return, then).is_none()
                {
                    let promise = self.create_promise_type(source_return);
                    if self.check_type_related_to(promise, target_return, relation, Node::NONE, None, None, None) {
                        related.push(self.diagnostic_for_node(node, d::Did_you_mean_to_mark_this_function_as_async, &[]));
                    }
                }
                if let Some(last) = out.errors.last_mut() {
                    last.related.extend(related.iter().cloned());
                }
                if logged {
                    if let Some(last) = self.diagnostics.last_mut() {
                        last.related.extend(related);
                    }
                }
                return true;
            }
        }
        false
    }

    fn elaborate_object_literal(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        if self.flags(target) & (tf::PRIMITIVE | tf::NEVER) != 0 {
            return false;
        }
        let mut reported = false;
        for property in self.elements(node, F::Properties) {
            if self.kind(property) == k::SPREAD_ASSIGNMENT {
                continue;
            }
            let symbol = self.get_symbol_of_declaration(property);
            let name_type = self.get_literal_type_from_property(symbol, tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE, false);
            if self.flags(name_type) & tf::NEVER != 0 {
                continue;
            }
            let name = self.name_of_declaration(property);
            let (inner, message) = match self.kind(property) {
                k::PROPERTY_ASSIGNMENT => {
                    let computed = self.kind(name) == k::COMPUTED_PROPERTY_NAME && {
                        let e = self.expression(name);
                        !matches!(self.kind(e), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL)
                    };
                    (
                        self.child(property, F::Initializer),
                        computed.then_some(Preformatted::Message(d::Type_of_computed_property_s_value_is_0_which_is_not_assignable_to_type_1)),
                    )
                }
                _ => (Node::NONE, None),
            };
            let element = Element { error_node: name, inner, name_type, message, related: true, iterated: None };
            reported |= self.elaborate_element(element, source, target, target, relation, chain, output.as_deref_mut());
        }
        reported
    }

    fn elaborate_jsx_components(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let mut reported = false;
        for attribute in self.elements(node, F::Properties) {
            if self.kind(attribute) == k::JSX_SPREAD_ATTRIBUTE {
                continue;
            }
            let name = self.name(attribute);
            let text = self.jsx_name_text(name);
            if text.contains(&u16::from(b'-')) {
                continue;
            }
            let atom = self.atoms.intern(&text);
            let name_type = self.get_string_literal_type(atom);
            let element = Element { error_node: name, inner: self.initializer(attribute), name_type, message: None, related: true, iterated: None };
            reported |= self.elaborate_element(element, source, target, target, relation, chain, output.as_deref_mut());
        }
        let opening = self.parent(node);
        let containing = self.parent(opening);
        if self.kind(opening) != k::JSX_OPENING_ELEMENT || self.kind(containing) != k::JSX_ELEMENT {
            return reported;
        }
        let property = self.jsx_children_property_name(node);
        let children_name = property.unwrap_or_else(|| self.atom("children"));
        let children_name_type = self.get_string_literal_type(children_name);
        let children_target = self.get_indexed_access_type(target, children_name_type);
        let children = self.jsx_semantic_children(containing);
        if children.is_empty() {
            return reported;
        }
        let iterable = self.get_global_type_or_zero("Iterable", 3);
        let (array_like, other) = if iterable != 0 {
            let any = self.intrinsics.any;
            let any_iterable = self.create_iterable_type(any);
            let array_like = self.filter_type(children_target, |c, t| c.is_type_assignable_to(t, any_iterable));
            let other = self.filter_type(children_target, |c, t| !c.is_type_assignable_to(t, any_iterable));
            (array_like, other)
        } else {
            let array_like = self.filter_type(children_target, |c, t| c.is_array_or_tuple_like_type(t));
            let other = self.filter_type(children_target, |c, t| !c.is_array_or_tuple_like_type(t));
            (array_like, other)
        };
        let never = self.intrinsics.never;
        let many = children.len() > 1;
        let relevant = if many { array_like } else { other };
        if relevant != never {
            if many {
                let types = self.check_jsx_children(containing, 0);
                let real = self.create_tuple_type(types, None, false, Vec::new());
                reported |= self.elaborate_jsx_children(node, real, array_like, relation, chain, output);
            } else {
                let child = children[0];
                if let Some(element) = self.jsx_child_element(node, child, children_name_type, children_target) {
                    reported |=
                        self.elaborate_element(element, source, target, target, relation, chain, output);
                }
            }
            return reported;
        }
        let provided = self.get_indexed_access_type(source, children_name_type);
        if !self.is_type_related_to(provided, children_target, relation) {
            let tag = self.child(opening, F::TagName);
            let name = self.atoms.get(children_name).to_vec();
            let expected = self.type_to_string(children_target);
            let message = if many {
                d::This_JSX_tag_s_0_prop_expects_a_single_child_of_type_1_but_multiple_children_were_provided
            } else {
                d::This_JSX_tag_s_0_prop_expects_type_1_which_requires_multiple_children_but_only_a_single_child_was_provided
            };
            let diagnostic = self.diagnostic_for_node(tag, message, &[&name, &expected]);
            if let Some(output) = output.as_deref_mut().filter(|o| o.skip_logging) {
                output.errors.push(diagnostic);
            } else {
                self.add_diagnostic(diagnostic);
            }
            return true;
        }
        reported
    }

    /// `getElaborationElementForJsxChild`.
    fn jsx_child_element(&mut self, attributes: Node, child: Node, name_type: TypeId, children_target: TypeId) -> Option<Element> {
        match self.kind(child) {
            k::JSX_EXPRESSION => {
                Some(Element { error_node: child, inner: self.expression(child), name_type, message: None, related: true, iterated: None })
            }
            k::JSX_TEXT => {
                let opening = self.parent(attributes);
                let tag = self.child(opening, F::TagName);
                let tag_name = self.text_of_node(tag);
                let property = self.jsx_children_property_name(attributes);
                let name = property.unwrap_or_else(|| self.atom("children"));
                let name = self.atoms.get(name).to_vec();
                let expected = self.type_to_string(children_target);
                let message = MessageChain::new(
                    d::_0_components_don_t_accept_text_as_child_elements_Text_in_JSX_has_the_type_string_but_the_expected_type_of_1_is_2,
                    &[&tag_name, &name, &expected],
                );
                Some(Element { error_node: child, inner: Node::NONE, name_type, message: Some(Preformatted::Chain(message)), related: true, iterated: None })
            }
            _ => Some(Element { error_node: child, inner: child, name_type, message: None, related: true, iterated: None }),
        }
    }

    /// The several children of an element against the array-like parts of the `children` type.
    fn elaborate_jsx_children(
        &mut self,
        attributes: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let opening = self.parent(attributes);
        let containing = self.parent(opening);
        let property = self.jsx_children_property_name(attributes);
        let children_name = property.unwrap_or_else(|| self.atom("children"));
        let children_name_type = self.get_string_literal_type(children_name);
        let tuple_parts = self.filter_type(target, |c, t| c.is_array_or_tuple_like_type(t));
        let other = self.filter_type(target, |c, t| !c.is_array_or_tuple_like_type(t));
        let iterated = if other != self.intrinsics.never {
            self.get_iteration_type_of_iterable(13, IterationKind::Yield, other, Node::NONE)
        } else {
            None
        };
        let mut reported = false;
        let mut skipped = 0;
        // `generateJsxChildren` numbers the children, leaving out only blank text.
        for (i, child) in self.elements(containing, F::Children).into_iter().enumerate() {
            if self.kind(child) == k::JSX_TEXT
                && self.tree(child).node(child.id).bits & rustaco_ts_syntax::ast::bits::ONLY_TRIVIA_WHITE_SPACES != 0
            {
                skipped += 1;
                continue;
            }
            let name_type = self.get_number_literal_type((i - skipped) as f64);
            // A text child's message is written for the `children` property as a whole.
            let Some(element) = self.jsx_child_element(attributes, child, children_name_type, target) else {
                continue;
            };
            let element = Element { name_type, related: false, iterated, ..element };
            reported |= self.elaborate_element(element, source, tuple_parts, tuple_parts, relation, chain, output.as_deref_mut());
        }
        reported
    }

    fn elaborate_array_literal(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        output: Option<&mut ErrorOutput>,
    ) -> bool {
        if self.flags(target) & (tf::PRIMITIVE | tf::NEVER) != 0 {
            return false;
        }
        if self.is_tuple_like_type(source) {
            return self.elaborate_tuple_elements(node, source, target, relation, chain, output);
        }
        self.push_contextual_type(node, target, false);
        let tupleized = self.check_array_literal(node, crate::generated::flags::check_mode::CONTEXTUAL, true);
        self.pop_contextual_type();
        if self.is_tuple_like_type(tupleized) {
            return self.elaborate_tuple_elements(node, tupleized, target, relation, chain, output);
        }
        false
    }

    fn elaborate_tuple_elements(
        &mut self,
        node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let elements = self.elements(node, F::Elements);
        let mut reported = false;
        for (i, element) in elements.into_iter().enumerate() {
            let name = self.atom(&i.to_string());
            if self.is_tuple_like_type(target) && self.get_property_of_type(target, name) == 0 {
                continue;
            }
            if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            }
            let name_type = self.get_number_literal_type(i as f64);
            let kinds = if self.is_in_js_file(element) {
                u::outer::PARENTHESES | u::outer::SATISFIES | u::outer::EXCLUDE_JSDOC_TYPE_ASSERTION
            } else {
                u::outer::PARENTHESES | u::outer::SATISFIES
            };
            let id = u::skip_outer_expressions(self.tree(element), element.id, kinds);
            let check_node = self.at(element, id);
            let e = Element { error_node: check_node, inner: check_node, name_type, message: None, related: true, iterated: None };
            reported |= self.elaborate_element(e, source, target, target, relation, chain, output.as_deref_mut());
        }
        reported
    }

    fn get_best_match_indexed_access_type(&mut self, source: TypeId, target: TypeId, name_type: TypeId) -> Option<TypeId> {
        if let Some(t) = self.get_indexed_access_type_or_undefined(target, name_type, access_flags::NONE) {
            return Some(t);
        }
        if self.flags(target) & tf::UNION != 0 {
            if let Some(best) = self.get_best_matching_type(source, target, Comparer::Relation) {
                return self.get_indexed_access_type_or_undefined(best, name_type, access_flags::NONE);
            }
        }
        None
    }

    fn check_expression_for_mutable_location_with_contextual_type(&mut self, node: Node, contextual: TypeId) -> TypeId {
        self.push_contextual_type(node, contextual, false);
        let result = self.check_expression_for_mutable_location(node, crate::generated::flags::check_mode::CONTEXTUAL, false);
        self.pop_contextual_type();
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn elaborate_element(
        &mut self,
        element: Element,
        source: TypeId,
        target: TypeId,
        lookup_target: TypeId,
        relation: Relation,
        chain: Option<&MessageChain>,
        mut output: Option<&mut ErrorOutput>,
    ) -> bool {
        let Element { error_node, inner, name_type, message, related: related_wanted, iterated } = element;
        let (message, written) = match message {
            Some(Preformatted::Message(message)) => (Some(message), None),
            Some(Preformatted::Chain(chain)) => (None, Some(chain)),
            None => (None, None),
        };
        let indexed = if lookup_target == self.intrinsics.never {
            None
        } else {
            self.get_best_match_indexed_access_type(source, lookup_target, name_type)
                .filter(|&t| self.flags(t) & tf::INDEXED_ACCESS == 0)
        };
        let mut target_type = match (iterated, indexed) {
            (Some(a), Some(b)) => self.get_union_type(&[a, b]),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return false,
        };
        let Some(mut source_type) = self.get_indexed_access_type_or_undefined(source, name_type, access_flags::NONE) else {
            return false;
        };
        let property_name = self.get_property_name_from_index(name_type);
        if self.check_type_related_to(source_type, target_type, relation, Node::NONE, None, None, None) {
            return false;
        }
        let elaborated = inner.is_some()
            && self.elaborate_error(inner, source_type, target_type, relation, None, chain, output.as_deref_mut());
        if elaborated {
            return true;
        }
        let mut local = ErrorOutput::default();
        let out = output.as_deref_mut().unwrap_or(&mut local);
        let logged = !out.skip_logging;
        let before = out.errors.len();
        let specific = if inner.is_some() {
            self.check_expression_for_mutable_location_with_contextual_type(inner, source_type)
        } else {
            source_type
        };
        if self.program.options.exact_optional_property_types
            && self.is_exact_optional_property_mismatch(specific, target_type)
        {
            let a = self.type_to_string(specific);
            let b = self.type_to_string(target_type);
            let diagnostic = self.diagnostic_for_node(
                error_node,
                d::Type_0_is_not_assignable_to_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_type_of_the_target,
                &[&a, &b],
            );
            self.add_diagnostic(diagnostic.clone());
            out.errors = vec![diagnostic];
        } else {
            let optional_in = |c: &mut Self, t: TypeId| {
                property_name.is_some_and(|name| {
                    let p = c.get_property_of_type(t, name);
                    p != 0 && c.symbol(p).flags & sf::OPTIONAL != 0
                })
            };
            let target_optional = optional_in(self, lookup_target);
            let source_optional = optional_in(self, source);
            target_type = self.remove_missing_type(target_type, target_optional);
            source_type = self.remove_missing_type(source_type, target_optional && source_optional);
            let result =
                self.check_type_related_to(specific, target_type, relation, error_node, message, chain, Some(&mut *out));
            if result && specific != source_type {
                self.check_type_related_to(source_type, target_type, relation, error_node, message, chain, Some(&mut *out));
            }
        }
        if let Some(written) = written {
            // A written out message stands in place of the relation's own head.
            if out.errors.len() > before {
                if let Some(last) = out.errors.last_mut() {
                    last.message = written.clone();
                }
                if logged {
                    if let Some(last) = self.diagnostics.last_mut() {
                        last.message = written;
                    }
                }
            }
        }
        if out.errors.len() > before && related_wanted {
            let mut related = Vec::new();
            let usable = self.flags(name_type) & tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE != 0;
            let name = if usable { Some(self.get_property_name_from_type(name_type)) } else { None };
            let property = match name {
                Some(name) => self.get_property_of_type(target, name),
                None => 0,
            };
            let mut issued = false;
            if property == 0 {
                if let Some(info) = self.get_applicable_index_info(target, name_type) {
                    let declaration = self.index_infos[info as usize].declaration;
                    if declaration.is_some() && !self.has_no_default_lib(declaration) {
                        issued = true;
                        related.push(self.diagnostic_for_node(
                            declaration,
                            d::The_expected_type_comes_from_this_index_signature,
                            &[],
                        ));
                    }
                }
            }
            if !issued {
                let symbol = self.ty(target).symbol;
                let property_declaration = (property != 0).then(|| self.symbol(property).declarations.first().copied()).flatten();
                let target_node = property_declaration
                    .or_else(|| (symbol != 0).then(|| self.symbol(symbol).declarations.first().copied()).flatten());
                if let Some(target_node) = target_node {
                    if !self.has_no_default_lib(target_node) {
                        let a = match name {
                            Some(name) if self.flags(name_type) & tf::UNIQUE_ES_SYMBOL == 0 => self.atoms.get(name).to_vec(),
                            _ => self.type_to_string(name_type),
                        };
                        let b = self.type_to_string(target);
                        related.push(self.diagnostic_for_node(
                            target_node,
                            d::The_expected_type_comes_from_property_0_which_is_declared_here_on_type_1,
                            &[&a, &b],
                        ));
                    }
                }
            }
            if let Some(last) = out.errors.last_mut() {
                last.related.extend(related.iter().cloned());
            }
            if logged {
                if let Some(last) = self.diagnostics.last_mut() {
                    last.related.extend(related);
                }
            }
        }
        true
    }
}

/// An element of `elaborateElementwise`.
struct Element {
    error_node: Node,
    inner: Node,
    name_type: TypeId,
    message: Option<Preformatted>,
    /// Whether to point at the declaration the expected type comes from.
    related: bool,
    /// What an iterable part of the target yields, which every element may also be.
    iterated: Option<TypeId>,
}

/// The head of an element's error: a message the relation fills in, or one already written out.
enum Preformatted {
    Message(Message),
    Chain(MessageChain),
}

/// How a comparison in `compare_signatures_related` compares types.
enum Comparison<'r> {
    Relation(&'r mut Rel, u32),
    Assignable,
}

/// The comparison of `getBestMatchingType`: `compareTypesAssignable` (the relation's own
/// `isRelatedTo` finds the same members, since both only ask whether a member matches).
#[derive(Clone, Copy)]
pub(crate) enum Comparer {
    Relation,
}

/// Where `propertyRelatedTo` takes the source property's type from.
#[derive(Clone, Copy)]
enum SourceType {
    NonMissing,
    Fixed(TypeId),
}

fn chain_breadth(chain: &MessageChain) -> usize {
    fn walk(next: &[MessageChain]) -> usize {
        next.iter().fold(0, |v, c| v + 1 + walk(&c.next))
    }
    1 + walk(&chain.next)
}

/// `concatenateDiagnosticMessageChains`.
fn concatenate_chains(head: &mut MessageChain, tail: MessageChain) {
    let mut last = head;
    while !last.next.is_empty() {
        last = &mut last.next[0];
    }
    last.next = vec![tail];
}

fn is_elided_in_compatibility_pyramid(message: Message) -> bool {
    matches!(message.code, 2202..=2205)
}

impl<'p> Checker<'p> {
    /// `checkTypeAssignableTo` with a message chain to report under.
    pub(crate) fn check_type_assignable_to_with_chain(&mut self, source: TypeId, target: TypeId, error_node: Node, chain: MessageChain) -> bool {
        self.check_type_related_to(source, target, Relation::Assignable, error_node, None, Some(&chain), None)
    }
}
