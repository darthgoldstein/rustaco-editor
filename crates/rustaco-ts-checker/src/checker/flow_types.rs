//! `getFlowTypeOfReference`: the type a reference has where it stands, after the assignments and
//! tests that lead there.

use std::collections::HashMap;

use rustaco_ts_binder::{flow as ff, FlowData, FlowId};
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::{
    object_flags as of, symbol_flags as sf, type_facts as facts, type_flags as tf, union_reduction,
};

/// The type at a flow node; incomplete while a loop around it is still being worked out.
#[derive(Clone, Copy)]
pub(crate) struct FlowType {
    pub type_: TypeId,
    pub incomplete: bool,
}

impl FlowType {
    fn complete(type_: TypeId) -> Self {
        FlowType { type_, incomplete: false }
    }
}

/// What the flow analysis of one reference is about.
struct Reference {
    node: Node,
    declared: TypeId,
    initial: TypeId,
    container: Node,
    key: Option<Option<String>>,
    depth: u32,
    shared_start: usize,
}

/// The first id of the flow nodes that the checker makes.
pub(crate) const SYNTHETIC_FLOW: FlowId = 1 << 31;

fn typeof_ne_facts(name: &str) -> u32 {
    match name {
        "string" => facts::TYPEOF_NE_STRING,
        "number" => facts::TYPEOF_NE_NUMBER,
        "bigint" => facts::TYPEOF_NE_BIG_INT,
        "boolean" => facts::TYPEOF_NE_BOOLEAN,
        "symbol" => facts::TYPEOF_NE_SYMBOL,
        "undefined" => facts::NE_UNDEFINED,
        "object" => facts::TYPEOF_NE_OBJECT,
        "function" => facts::TYPEOF_NE_FUNCTION,
        _ => facts::TYPEOF_NE_HOST_OBJECT,
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn flow_node_of(&self, node: Node) -> FlowId {
        if node.file == super::data::SYNTHETIC_NODE {
            return self.synthetic_access(node).flow;
        }
        self.bound(node).node(node.id).flow_node
    }

    pub(crate) fn get_flow_type_of_reference(
        &mut self,
        reference: Node,
        declared: TypeId,
        initial: TypeId,
        container: Node,
    ) -> TypeId {
        let flow = self.flow_node_of(reference);
        let mut written = reference;
        while written.file == super::data::SYNTHETIC_NODE {
            written = self.synthetic_access(written).base;
        }
        self.get_flow_type_of_reference_at(reference, declared, initial, container, written.file, flow)
    }

    pub(crate) fn get_flow_type_of_reference_at(
        &mut self,
        reference: Node,
        declared: TypeId,
        initial: TypeId,
        container: Node,
        file: u32,
        flow: FlowId,
    ) -> TypeId {
        if self.flow.disabled {
            return self.intrinsics.error;
        }
        if flow == 0 {
            return declared;
        }
        self.flow.invocation_count += 1;
        let shared_start = self.flow.shared.len();
        let mut r = Reference { node: reference, declared, initial, container, key: None, depth: 0, shared_start };
        let evolved = self.get_type_at_flow_node(&mut r, file, flow).type_;
        self.flow.shared.truncate(shared_start);
        let result = if self.object_flags(evolved) & of::EVOLVING_ARRAY != 0 && self.is_evolving_array_operation_target(reference) {
            self.auto_array_type
        } else {
            self.finalize_evolving_array_type(evolved)
        };
        let parent = self.parent(reference);
        if result == self.intrinsics.unreachable_never
            || parent.is_some()
                && self.kind(parent) == k::NON_NULL_EXPRESSION
                && self.flags(result) & tf::NEVER == 0
                && {
                    let narrowed = self.get_type_with_facts(result, facts::NE_UNDEFINED_OR_NULL);
                    self.flags(narrowed) & tf::NEVER != 0
                }
        {
            return declared;
        }
        result
    }

    fn flow_key(&mut self, r: &mut Reference) -> Option<String> {
        if let Some(key) = &r.key {
            return key.clone();
        }
        let key = self.get_flow_cache_key(r.node, r.declared, r.initial, r.container);
        r.key = Some(key.clone());
        key
    }

    fn get_type_at_flow_node(&mut self, r: &mut Reference, file: u32, mut flow: FlowId) -> FlowType {
        if r.depth == 2000 {
            self.flow.disabled = true;
            let at = if r.node.file == super::data::SYNTHETIC_NODE { self.parent(r.node) } else { r.node };
            self.report_flow_control_error(at);
            return FlowType::complete(self.intrinsics.error);
        }
        r.depth += 1;
        let mut shared: Option<FlowId> = None;
        if flow >= SYNTHETIC_FLOW {
            // Made to ask what a returned expression says about a parameter: a condition, or a start.
            let result = if self.synthetic_flows[(flow - SYNTHETIC_FLOW) as usize].flags & ff::CONDITION != 0 {
                self.get_type_at_flow_condition(r, file, flow)
            } else {
                FlowType::complete(r.initial)
            };
            r.depth -= 1;
            return result;
        }
        loop {
            let program = self.program;
            let node = &program.files[file as usize].bound.flow_nodes[flow as usize];
            let flags = node.flags;
            if flags & ff::SHARED != 0 {
                for i in r.shared_start..self.flow.shared.len() {
                    if self.flow.shared[i].0 == (file, flow) {
                        r.depth -= 1;
                        return self.flow.shared[i].1;
                    }
                }
                shared = Some(flow);
            }
            let result;
            if flags & ff::ASSIGNMENT != 0 {
                match self.get_type_at_flow_assignment(r, file, flow) {
                    Some(t) => result = t,
                    None => {
                        flow = node.antecedent;
                        continue;
                    }
                }
            } else if flags & ff::CALL != 0 {
                match self.get_type_at_flow_call(r, file, flow) {
                    Some(t) => result = t,
                    None => {
                        flow = node.antecedent;
                        continue;
                    }
                }
            } else if flags & ff::CONDITION != 0 {
                result = self.get_type_at_flow_condition(r, file, flow);
            } else if flags & ff::SWITCH_CLAUSE != 0 {
                result = self.get_type_at_switch_clause(r, file, flow);
            } else if flags & ff::LABEL != 0 {
                let antecedents = self.label_antecedents(file, flow);
                if antecedents.len() == 1 {
                    flow = antecedents[0];
                    continue;
                }
                result = if flags & ff::BRANCH_LABEL != 0 {
                    self.get_type_at_flow_branch_label(r, file, antecedents)
                } else {
                    self.get_type_at_flow_loop_label(r, file, flow, antecedents)
                };
            } else if flags & ff::ARRAY_MUTATION != 0 {
                match self.get_type_at_flow_array_mutation(r, file, flow) {
                    Some(t) => result = t,
                    None => {
                        flow = node.antecedent;
                        continue;
                    }
                }
            } else if flags & ff::REDUCE_LABEL != 0 {
                let antecedent = node.antecedent;
                let FlowData::Reduce { target, antecedents } = node.data.clone() else {
                    panic!("reduce label without data")
                };
                let save = self.flow.reduced.insert((file, target), antecedents);
                result = self.get_type_at_flow_node(r, file, antecedent);
                match save {
                    Some(save) => self.flow.reduced.insert((file, target), save),
                    None => self.flow.reduced.remove(&(file, target)),
                };
            } else if flags & ff::START != 0 {
                if let FlowData::Node(id) = node.data {
                    let container = Node { file, id };
                    let kind = self.kind(r.node);
                    if container != r.container
                        && kind != k::PROPERTY_ACCESS_EXPRESSION
                        && kind != k::ELEMENT_ACCESS_EXPRESSION
                        && !(kind == k::THIS_KEYWORD && self.kind(container) != k::ARROW_FUNCTION)
                    {
                        flow = self.flow_node_of(container);
                        continue;
                    }
                }
                result = FlowType::complete(r.initial);
            } else {
                result = FlowType::complete(self.convert_auto_to_any(r.declared));
            }
            if let Some(shared) = shared {
                self.flow.shared.push(((file, shared), result));
            }
            r.depth -= 1;
            return result;
        }
    }

    fn get_initial_or_assigned_type(&mut self, r: &Reference, node: Node) -> TypeId {
        let t = if matches!(self.kind(node), k::VARIABLE_DECLARATION | k::BINDING_ELEMENT) {
            self.get_initial_type(node)
        } else {
            self.get_assigned_type(node)
        };
        if r.node.file == super::data::SYNTHETIC_NODE {
            return t;
        }
        self.get_narrowable_type_for_reference(t, r.node, 0)
    }

    fn get_type_at_flow_assignment(&mut self, r: &mut Reference, file: u32, flow: FlowId) -> Option<FlowType> {
        let data = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
        let FlowData::Node(id) = data.data else { panic!("assignment without a node") };
        let antecedent = data.antecedent;
        let node = Node { file, id };
        if self.is_matching_reference(r.node, node) {
            if !self.is_reachable_flow_node(file, flow) {
                return Some(FlowType::complete(self.intrinsics.unreachable_never));
            }
            if self.assignment_target_kind(node) == 2 {
                let flow_type = self.get_type_at_flow_node(r, file, antecedent);
                let base = self.get_base_type_of_literal_type(flow_type.type_);
                return Some(self.create_flow_type(base, flow_type.incomplete));
            }
            if r.declared == self.intrinsics.auto || r.declared == self.auto_array_type {
                if self.is_empty_array_assignment(node) {
                    let never = self.intrinsics.never;
                    return Some(FlowType::complete(self.get_evolving_array_type(never)));
                }
                let initial = self.get_initial_or_assigned_type(r, node);
                let assigned = self.get_widened_literal_type(initial);
                let t = if self.is_type_assignable_to(assigned, r.declared) { assigned } else { self.any_array_type };
                return Some(FlowType::complete(t));
            }
            let t = if self.is_in_compound_like_assignment(node) { self.get_base_type_of_literal_type(r.declared) } else { r.declared };
            if self.flags(t) & tf::UNION != 0 {
                let initial = self.get_initial_or_assigned_type(r, node);
                return Some(FlowType::complete(self.get_assignment_reduced_type(t, initial)));
            }
            return Some(FlowType::complete(t));
        }
        if self.contains_matching_reference(r.node, node) {
            if !self.is_reachable_flow_node(file, flow) {
                return Some(FlowType::complete(self.intrinsics.unreachable_never));
            }
            if self.kind(node) == k::VARIABLE_DECLARATION && (self.is_in_js_file(node) || self.combined_node_flags(node) & 6 != 0) {
                if self.is_in_js_file(node) {
                    self.unported("expando initializers in flow analysis");
                }
                let initializer = self.initializer(node);
                if initializer.is_some() && matches!(self.kind(initializer), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) && self.is_in_js_file(node) {
                    return Some(self.get_type_at_flow_node(r, file, antecedent));
                }
            }
            return Some(FlowType::complete(r.declared));
        }
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let statement = self.parent(self.parent(node));
            if self.kind(statement) == k::FOR_IN_STATEMENT {
                let expression = self.expression(statement);
                if self.is_matching_reference(r.node, expression) || self.optional_chain_contains_reference(expression, r.node) {
                    let flow_type = self.get_type_at_flow_node(r, file, antecedent);
                    let finalized = self.finalize_evolving_array_type(flow_type.type_);
                    return Some(FlowType::complete(self.get_non_nullable_type_if_needed(finalized)));
                }
            }
        }
        None
    }

    fn narrow_type_by_assertion(&mut self, r: &mut Reference, t: TypeId, expression: Node) -> TypeId {
        let node = self.skip_parentheses(expression);
        if self.kind(node) == k::FALSE_KEYWORD {
            return self.intrinsics.unreachable_never;
        }
        if self.kind(node) == k::BINARY_EXPRESSION {
            let left = self.child(node, F::Left);
            let right = self.child(node, F::Right);
            if self.operator(node) == k::AMPERSAND_AMPERSAND_TOKEN {
                let first = self.narrow_type_by_assertion(r, t, left);
                return self.narrow_type_by_assertion(r, first, right);
            }
            if self.operator(node) == k::BAR_BAR_TOKEN {
                let a = self.narrow_type_by_assertion(r, t, left);
                let b = self.narrow_type_by_assertion(r, t, right);
                return self.get_union_type(&[a, b]);
            }
        }
        self.narrow_type(r, t, node, true)
    }

    fn create_flow_type(&mut self, t: TypeId, incomplete: bool) -> FlowType {
        if incomplete {
            let t = if self.flags(t) & tf::NEVER != 0 { self.intrinsics.silent_never } else { t };
            FlowType { type_: t, incomplete: true }
        } else {
            FlowType::complete(t)
        }
    }

    fn get_type_at_flow_call(&mut self, r: &mut Reference, file: u32, flow: FlowId) -> Option<FlowType> {
        let data = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
        let FlowData::Node(id) = data.data else { panic!("call without a node") };
        let antecedent = data.antecedent;
        let call = Node { file, id };
        let signature = self.get_effects_signature(call)?;
        let predicate = self.get_type_predicate_of_signature(signature);
        if let Some(predicate) = predicate {
            if predicate.kind == 2 || predicate.kind == 3 {
                let flow_type = self.get_type_at_flow_node(r, file, antecedent);
                let t = self.finalize_evolving_array_type(flow_type.type_);
                let arguments = self.elements(call, F::Arguments);
                let narrowed = if predicate.type_.is_some() {
                    self.narrow_type_by_type_predicate(r, t, &predicate, call, true)
                } else if predicate.kind == 3 && predicate.parameter_index >= 0 && (predicate.parameter_index as usize) < arguments.len() {
                    self.narrow_type_by_assertion(r, t, arguments[predicate.parameter_index as usize])
                } else {
                    t
                };
                return Some(if narrowed == t { flow_type } else { self.create_flow_type(narrowed, flow_type.incomplete) });
            }
        }
        let return_type = self.get_return_type_of_signature(signature);
        if self.flags(return_type) & tf::NEVER != 0 {
            return Some(FlowType::complete(self.intrinsics.unreachable_never));
        }
        None
    }

    fn get_type_at_flow_array_mutation(&mut self, r: &mut Reference, file: u32, flow: FlowId) -> Option<FlowType> {
        if r.declared != self.intrinsics.auto && r.declared != self.auto_array_type {
            return None;
        }
        let data = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
        let FlowData::Node(id) = data.data else { panic!("mutation without a node") };
        let antecedent = data.antecedent;
        let node = Node { file, id };
        let is_call = self.kind(node) == k::CALL_EXPRESSION;
        let access = if is_call { self.expression(node) } else { self.child(node, F::Left) };
        let expression = self.expression(access);
        let candidate = self.get_reference_candidate(expression);
        if !self.is_matching_reference(r.node, candidate) {
            return None;
        }
        let flow_type = self.get_type_at_flow_node(r, file, antecedent);
        let t = flow_type.type_;
        if self.object_flags(t) & of::EVOLVING_ARRAY == 0 {
            return Some(flow_type);
        }
        let mut evolved = t;
        if is_call {
            for argument in self.elements(node, F::Arguments) {
                evolved = self.add_evolving_array_element_type(evolved, argument);
            }
        } else {
            let left = self.child(node, F::Left);
            let index = self.child(left, F::ArgumentExpression);
            let index_type = self.get_context_free_type_of_expression(index);
            if self.is_type_assignable_to_kind(index_type, tf::NUMBER_LIKE) {
                let right = self.child(node, F::Right);
                evolved = self.add_evolving_array_element_type(evolved, right);
            }
        }
        Some(if evolved == t { flow_type } else { self.create_flow_type(evolved, flow_type.incomplete) })
    }

    fn get_type_at_flow_condition(&mut self, r: &mut Reference, file: u32, flow: FlowId) -> FlowType {
        let data = if flow >= SYNTHETIC_FLOW {
            &self.synthetic_flows[(flow - SYNTHETIC_FLOW) as usize]
        } else {
            &self.program.files[file as usize].bound.flow_nodes[flow as usize]
        };
        let FlowData::Node(id) = data.data else { panic!("condition without a node") };
        let (flags, antecedent) = (data.flags, data.antecedent);
        let flow_type = self.get_type_at_flow_node(r, file, antecedent);
        let t = flow_type.type_;
        if self.flags(t) & tf::NEVER != 0 {
            return flow_type;
        }
        let assume_true = flags & ff::TRUE_CONDITION != 0;
        let non_evolving = self.finalize_evolving_array_type(t);
        let narrowed = self.narrow_type(r, non_evolving, Node { file, id }, assume_true);
        if narrowed == non_evolving {
            return flow_type;
        }
        self.create_flow_type(narrowed, flow_type.incomplete)
    }

    fn get_type_at_switch_clause(&mut self, r: &mut Reference, file: u32, flow: FlowId) -> FlowType {
        let data = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
        let FlowData::Switch { statement, start, end } = data.data else { panic!("switch clause without data") };
        let antecedent = data.antecedent;
        let statement = Node { file, id: statement };
        let expression = self.expression(statement);
        let expression = self.skip_parentheses(expression);
        let flow_type = self.get_type_at_flow_node(r, file, antecedent);
        let mut t = flow_type.type_;
        let is_typeof = self.kind(expression) == k::TYPE_OF_EXPRESSION;
        let operand = if is_typeof { self.expression(expression) } else { Node::NONE };
        let (start, end) = (start as usize, end as usize);
        if self.is_matching_reference(r.node, expression) {
            t = self.narrow_type_by_switch_on_discriminant(t, statement, start, end);
        } else if is_typeof && self.is_matching_reference(r.node, operand) {
            t = self.narrow_type_by_switch_on_type_of(t, statement, start, end);
        } else if self.kind(expression) == k::TRUE_KEYWORD {
            t = self.narrow_type_by_switch_on_true(r, t, statement, start, end);
        } else {
            if self.strict_null_checks() {
                if self.optional_chain_contains_reference(expression, r.node) {
                    t = self.narrow_type_by_switch_optional_chain_containment(t, statement, start, end, false);
                } else if is_typeof && self.optional_chain_contains_reference(operand, r.node) {
                    t = self.narrow_type_by_switch_optional_chain_containment(t, statement, start, end, true);
                }
            }
            let access = self.get_discriminant_property_access(r, expression, t);
            if access.is_some() {
                t = self.narrow_type_by_switch_on_discriminant_property(t, access, statement, start, end);
            }
        }
        self.create_flow_type(t, flow_type.incomplete)
    }

    fn get_type_at_flow_branch_label(&mut self, r: &mut Reference, file: u32, antecedents: Vec<FlowId>) -> FlowType {
        let mut types: Vec<TypeId> = Vec::new();
        let mut subtype_reduction = false;
        let mut seen_incomplete = false;
        let mut bypass: Option<FlowId> = None;
        for antecedent in antecedents {
            let node = &self.program.files[file as usize].bound.flow_nodes[antecedent as usize];
            if bypass.is_none() && node.flags & ff::SWITCH_CLAUSE != 0 {
                if let FlowData::Switch { start, end, .. } = node.data {
                    if start == end {
                        bypass = Some(antecedent);
                        continue;
                    }
                }
            }
            let flow_type = self.get_type_at_flow_node(r, file, antecedent);
            let t = flow_type.type_;
            if t == r.declared && r.declared == r.initial {
                return FlowType::complete(t);
            }
            if !types.contains(&t) {
                types.push(t);
            }
            if !self.is_type_subset_of(t, r.initial) {
                subtype_reduction = true;
            }
            seen_incomplete |= flow_type.incomplete;
        }
        if let Some(bypass) = bypass {
            let flow_type = self.get_type_at_flow_node(r, file, bypass);
            let t = flow_type.type_;
            let FlowData::Switch { statement, .. } = self.program.files[file as usize].bound.flow_nodes[bypass as usize].data else {
                unreachable!()
            };
            if self.flags(t) & tf::NEVER == 0
                && !types.contains(&t)
                && !self.is_exhaustive_switch_statement(Node { file, id: statement })
            {
                if t == r.declared && r.declared == r.initial {
                    return FlowType::complete(t);
                }
                types.push(t);
                if !self.is_type_subset_of(t, r.initial) {
                    subtype_reduction = true;
                }
                seen_incomplete |= flow_type.incomplete;
            }
        }
        let reduction = if subtype_reduction { union_reduction::SUBTYPE } else { union_reduction::LITERAL };
        let union = self.get_union_or_evolving_array_type(r, &types, reduction);
        self.create_flow_type(union, seen_incomplete)
    }

    fn get_type_at_flow_loop_label(&mut self, r: &mut Reference, file: u32, flow: FlowId, antecedents: Vec<FlowId>) -> FlowType {
        let Some(key) = self.flow_key(r) else { return FlowType::complete(r.declared) };
        if let Some(&cached) = self.flow.loop_caches.get(&(file, flow)).and_then(|c| c.get(&key)) {
            return FlowType::complete(cached);
        }
        for i in self.flow.loop_start..self.flow.loops.len() {
            let entry = &self.flow.loops[i];
            if entry.0 == (file, flow) && entry.1 == key && !entry.2.is_empty() {
                let types = entry.2.clone();
                let union = self.get_union_or_evolving_array_type(r, &types, union_reduction::LITERAL);
                return self.create_flow_type(union, true);
            }
        }
        let mut types: Vec<TypeId> = Vec::new();
        let mut subtype_reduction = false;
        let mut first: Option<FlowType> = None;
        for antecedent in antecedents {
            let flow_type;
            if first.is_none() {
                flow_type = self.get_type_at_flow_node(r, file, antecedent);
                first = Some(flow_type);
            } else {
                self.flow.loops.push(((file, flow), key.clone(), types.clone()));
                let save = self.flow.type_cache.take();
                flow_type = self.get_type_at_flow_node(r, file, antecedent);
                self.flow.type_cache = save;
                self.flow.loops.pop();
                if let Some(&cached) = self.flow.loop_caches.get(&(file, flow)).and_then(|c| c.get(&key)) {
                    return FlowType::complete(cached);
                }
            }
            let t = flow_type.type_;
            if !types.contains(&t) {
                types.push(t);
            }
            if !self.is_type_subset_of(t, r.initial) {
                subtype_reduction = true;
            }
            if t == r.declared {
                break;
            }
        }
        let reduction = if subtype_reduction { union_reduction::SUBTYPE } else { union_reduction::LITERAL };
        let result = self.get_union_or_evolving_array_type(r, &types, reduction);
        if first.is_some_and(|f| f.incomplete) {
            return self.create_flow_type(result, true);
        }
        self.flow.loop_caches.entry((file, flow)).or_default().insert(key, result);
        FlowType::complete(result)
    }

    fn get_union_or_evolving_array_type(&mut self, r: &Reference, types: &[TypeId], reduction: u32) -> TypeId {
        if self.is_evolving_array_type_list(types) {
            let elements: Vec<TypeId> = types.iter().map(|&t| self.get_element_type_of_evolving_array_type(t)).collect();
            let union = self.get_union_type(&elements);
            return self.get_evolving_array_type(union);
        }
        let finalized: Vec<TypeId> = types.iter().map(|&t| self.finalize_evolving_array_type(t)).collect();
        let union = self.get_union_type_ex(&finalized, reduction, 0, None, 0);
        let result = self.recombine_unknown_type(union);
        if result != r.declared
            && self.flags(result) & self.flags(r.declared) & tf::UNION != 0
            && self.types_of(result) == self.types_of(r.declared)
        {
            return r.declared;
        }
        result
    }

    fn get_candidate_discriminant_property_access(&mut self, r: &mut Reference, expression: Node) -> Node {
        let reference = r.node;
        let reference_kind = self.kind(reference);
        let pattern_like = matches!(reference_kind, k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            || reference_kind == k::METHOD_DECLARATION && self.kind(self.parent(reference)) == k::OBJECT_LITERAL_EXPRESSION;
        if pattern_like {
            if self.kind(expression) == k::IDENTIFIER {
                let resolved = self.get_resolved_symbol(expression);
                let symbol = self.get_export_symbol_of_value_symbol_if_exported(resolved);
                let declaration = self.symbol(symbol).value_declaration;
                if declaration.is_some()
                    && matches!(self.kind(declaration), k::BINDING_ELEMENT | k::PARAMETER)
                    && reference == self.parent(declaration)
                    && self.initializer(declaration).is_none()
                    && self.child(declaration, F::DotDotDotToken).is_none()
                {
                    return declaration;
                }
            }
        } else if u::is_access_expression(self.tree(expression), expression.id) {
            let object = self.expression(expression);
            if self.is_matching_reference(reference, object) {
                return expression;
            }
        } else if self.kind(expression) == k::IDENTIFIER {
            let symbol = self.get_resolved_symbol(expression);
            if self.is_constant_variable(symbol) {
                let declaration = self.symbol(symbol).value_declaration;
                if self.kind(declaration) == k::VARIABLE_DECLARATION && self.type_node(declaration).is_none() {
                    let initializer = self.initializer(declaration);
                    if initializer.is_some() && u::is_access_expression(self.tree(initializer), initializer.id) {
                        let object = self.expression(initializer);
                        if self.is_matching_reference(reference, object) {
                            return initializer;
                        }
                    }
                }
                if self.kind(declaration) == k::BINDING_ELEMENT && self.initializer(declaration).is_none() {
                    let parent = self.parent(self.parent(declaration));
                    if self.kind(parent) == k::VARIABLE_DECLARATION && self.type_node(parent).is_none() {
                        let initializer = self.initializer(parent);
                        if initializer.is_some()
                            && (self.kind(initializer) == k::IDENTIFIER || u::is_access_expression(self.tree(initializer), initializer.id))
                            && self.is_matching_reference(reference, initializer)
                        {
                            return declaration;
                        }
                    }
                }
            }
        }
        Node::NONE
    }

    fn get_discriminant_property_access(&mut self, r: &mut Reference, expression: Node, computed: TypeId) -> Node {
        if (self.flags(r.declared) | self.flags(computed)) & tf::UNION != 0 {
            let access = self.get_candidate_discriminant_property_access(r, expression);
            if access.is_some() {
                if let Some(name) = self.get_accessed_property_name(access) {
                    let t = if self.flags(r.declared) & tf::UNION != 0 && self.is_type_subset_of(computed, r.declared) {
                        r.declared
                    } else {
                        computed
                    };
                    let name = self.atoms.intern(&name);
                    if self.is_discriminant_property(t, name) {
                        return access;
                    }
                }
            }
        }
        Node::NONE
    }

    fn narrow_type_by_discriminant(
        &mut self,
        t: TypeId,
        access: Node,
        mut narrow: impl FnMut(&mut Self, TypeId) -> TypeId,
    ) -> TypeId {
        let Some(name) = self.get_accessed_property_name(access) else { return t };
        let name = self.atoms.intern(&name);
        let optional_chain = u::is_optional_chain(self.tree(access), access.id);
        let remove_nullable = self.strict_null_checks()
            && (optional_chain || self.is_non_null_access(access))
            && self.maybe_type_of_kind(t, tf::NULLABLE);
        let source = if remove_nullable { self.get_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL) } else { t };
        let Some(mut property_type) = self.get_type_of_property_of_type(source, name) else { return t };
        if remove_nullable && optional_chain {
            property_type = self.get_optional_type(property_type, false);
        }
        let narrowed = narrow(self, property_type);
        self.filter_type(t, |c, constituent| {
            let discriminant = c
                .get_type_of_property_or_index_signature_of_type(constituent, name)
                .unwrap_or(c.intrinsics.unknown);
            c.flags(discriminant) & tf::NEVER == 0 && c.flags(narrowed) & tf::NEVER == 0 && c.are_types_comparable(narrowed, discriminant)
        })
    }

    fn narrow_type_by_discriminant_property(
        &mut self,
        r: &mut Reference,
        t: TypeId,
        access: Node,
        operator: u16,
        value: Node,
        assume_true: bool,
    ) -> TypeId {
        let strict = matches!(operator, k::EQUALS_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN);
        if strict && self.flags(t) & tf::UNION != 0 {
            if let Some(key) = self.get_key_property_name(t) {
                if self.get_accessed_property_name(access).map(|n| self.atoms.intern(&n)) == Some(key) {
                    let value_type = self.get_type_of_expression(value);
                    if let Some(candidate) = self.get_constituent_type_for_key_type(t, value_type) {
                        let equals = if assume_true { k::EQUALS_EQUALS_EQUALS_TOKEN } else { k::EXCLAMATION_EQUALS_EQUALS_TOKEN };
                        if operator == equals {
                            return candidate;
                        }
                        let property = self.get_type_of_property_of_type(candidate, key).unwrap_or(self.intrinsics.unknown);
                        return if self.is_unit_type(property) { self.remove_type(t, candidate) } else { t };
                    }
                }
            }
        }
        let _ = r;
        self.narrow_type_by_discriminant(t, access, |c, property_type| {
            c.narrow_type_by_equality(property_type, operator, value, assume_true)
        })
    }

    fn narrow_type_by_switch_on_discriminant_property(
        &mut self,
        t: TypeId,
        access: Node,
        statement: Node,
        start: usize,
        end: usize,
    ) -> TypeId {
        if start < end && self.flags(t) & tf::UNION != 0 {
            let key = self.get_key_property_name(t);
            if key.is_some() && key == self.get_accessed_property_name(access).map(|n| self.atoms.intern(&n)) {
                let clause_types = self.get_switch_clause_types(statement)[start..end].to_vec();
                let mut candidates = Vec::new();
                for clause_type in clause_types {
                    candidates.push(self.get_constituent_type_for_key_type(t, clause_type).unwrap_or(self.intrinsics.unknown));
                }
                let candidate = self.get_union_type(&candidates);
                if candidate != self.intrinsics.unknown {
                    return candidate;
                }
            }
        }
        self.narrow_type_by_discriminant(t, access, |c, property_type| {
            c.narrow_type_by_switch_on_discriminant(property_type, statement, start, end)
        })
    }

    fn narrow_type_by_truthiness(&mut self, r: &mut Reference, mut t: TypeId, expression: Node, assume_true: bool) -> TypeId {
        let wanted = if assume_true { facts::TRUTHY } else { facts::FALSY };
        if self.is_matching_reference(r.node, expression) {
            return self.get_adjusted_type_with_facts(t, wanted);
        }
        if self.strict_null_checks() && assume_true && self.optional_chain_contains_reference(expression, r.node) {
            t = self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL);
        }
        let access = self.get_discriminant_property_access(r, expression, t);
        if access.is_some() {
            return self.narrow_type_by_discriminant(t, access, |c, property_type| c.get_type_with_facts(property_type, wanted));
        }
        t
    }

    fn is_type_presence_possible(&mut self, t: TypeId, name: rustaco_ts_syntax::ast::Atom, assume_true: bool) -> bool {
        let property = self.get_property_of_type(t, name);
        if property != 0 {
            self.symbol(property).flags & sf::OPTIONAL != 0 || self.get_check_flags(property) & 48 != 0 || assume_true
        } else {
            self.get_applicable_index_info_for_name(t, name).is_some() || !assume_true
        }
    }

    fn narrow_type_by_in_keyword(&mut self, t: TypeId, name_type: TypeId, assume_true: bool) -> TypeId {
        let name = self.get_property_name_from_type(name_type);
        let constituents = self.constituents(t);
        let mut known = false;
        for constituent in constituents {
            known |= self.is_type_presence_possible(constituent, name, true);
        }
        if known {
            return self.filter_type(t, |c, constituent| c.is_type_presence_possible(constituent, name, assume_true));
        }
        if assume_true {
            let record = self.get_global_record_symbol();
            if record != 0 {
                let unknown = self.intrinsics.unknown;
                let alias = self.get_type_alias_instantiation(record, Some(vec![name_type, unknown].into()), 0, None);
                return self.get_intersection_type(&[t, alias]);
            }
        }
        t
    }

    fn narrow_type_by_binary_expression(&mut self, r: &mut Reference, mut t: TypeId, expression: Node, assume_true: bool) -> TypeId {
        let operator = self.operator(expression);
        let left_node = self.child(expression, F::Left);
        let right_node = self.child(expression, F::Right);
        match operator {
            k::EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN => {
                let first = self.narrow_type(r, t, right_node, assume_true);
                return self.narrow_type_by_truthiness(r, first, left_node, assume_true);
            }
            k::EQUALS_EQUALS_TOKEN
            | k::EXCLAMATION_EQUALS_TOKEN
            | k::EQUALS_EQUALS_EQUALS_TOKEN
            | k::EXCLAMATION_EQUALS_EQUALS_TOKEN => {
                let left = self.get_reference_candidate(left_node);
                let right = self.get_reference_candidate(right_node);
                if self.kind(left) == k::TYPE_OF_EXPRESSION && u::is_string_literal_like(self.tree(right), right.id) {
                    return self.narrow_type_by_typeof(r, t, left, operator, right, assume_true);
                }
                if self.kind(right) == k::TYPE_OF_EXPRESSION && u::is_string_literal_like(self.tree(left), left.id) {
                    return self.narrow_type_by_typeof(r, t, right, operator, left, assume_true);
                }
                if self.is_matching_reference(r.node, left) {
                    return self.narrow_type_by_equality(t, operator, right, assume_true);
                }
                if self.is_matching_reference(r.node, right) {
                    return self.narrow_type_by_equality(t, operator, left, assume_true);
                }
                if self.strict_null_checks() {
                    if self.optional_chain_contains_reference(left, r.node) {
                        t = self.narrow_type_by_optional_chain_containment(t, operator, right, assume_true);
                    } else if self.optional_chain_contains_reference(right, r.node) {
                        t = self.narrow_type_by_optional_chain_containment(t, operator, left, assume_true);
                    }
                }
                let access = self.get_discriminant_property_access(r, left, t);
                if access.is_some() {
                    return self.narrow_type_by_discriminant_property(r, t, access, operator, right, assume_true);
                }
                let access = self.get_discriminant_property_access(r, right, t);
                if access.is_some() {
                    return self.narrow_type_by_discriminant_property(r, t, access, operator, left, assume_true);
                }
                if self.is_matching_constructor_reference(r.node, left) {
                    return self.narrow_type_by_constructor(t, operator, right, assume_true);
                }
                if self.is_matching_constructor_reference(r.node, right) {
                    return self.narrow_type_by_constructor(t, operator, left, assume_true);
                }
                if matches!(self.kind(right), k::TRUE_KEYWORD | k::FALSE_KEYWORD) && !u::is_access_expression(self.tree(left), left.id) {
                    return self.narrow_type_by_boolean_comparison(r, t, left, right, operator, assume_true);
                }
                if matches!(self.kind(left), k::TRUE_KEYWORD | k::FALSE_KEYWORD) && !u::is_access_expression(self.tree(right), right.id) {
                    return self.narrow_type_by_boolean_comparison(r, t, right, left, operator, assume_true);
                }
            }
            k::INSTANCE_OF_KEYWORD => return self.narrow_type_by_instanceof(r, t, expression, assume_true),
            k::IN_KEYWORD => {
                if self.kind(left_node) == k::PRIVATE_IDENTIFIER {
                    self.unported("narrowing by a private name");
                }
                let target = self.get_reference_candidate(right_node);
                if self.contains_missing_type(t) && self.is_access(r.node) {
                    let object = self.expression(r.node);
                    if self.is_matching_reference(object, target) {
                        let left_type = self.get_type_of_expression(left_node);
                        if self.is_type_usable_as_property_name(left_type) {
                            let name = self.get_property_name_from_type(left_type);
                            if self.get_accessed_property_name(r.node).map(|n| self.atoms.intern(&n)) == Some(name) {
                                let wanted = if assume_true { facts::NE_UNDEFINED } else { facts::EQ_UNDEFINED };
                                return self.get_type_with_facts(t, wanted);
                            }
                        }
                    }
                }
                if self.is_matching_reference(r.node, target) {
                    let left_type = self.get_type_of_expression(left_node);
                    if self.is_type_usable_as_property_name(left_type) {
                        return self.narrow_type_by_in_keyword(t, left_type, assume_true);
                    }
                }
            }
            k::COMMA_TOKEN => return self.narrow_type(r, t, right_node, assume_true),
            k::AMPERSAND_AMPERSAND_TOKEN => {
                if assume_true {
                    let first = self.narrow_type(r, t, left_node, true);
                    return self.narrow_type(r, first, right_node, true);
                }
                let a = self.narrow_type(r, t, left_node, false);
                let b = self.narrow_type(r, t, right_node, false);
                return self.get_union_type(&[a, b]);
            }
            k::BAR_BAR_TOKEN => {
                if assume_true {
                    let a = self.narrow_type(r, t, left_node, true);
                    let b = self.narrow_type(r, t, right_node, true);
                    return self.get_union_type(&[a, b]);
                }
                let first = self.narrow_type(r, t, left_node, false);
                return self.narrow_type(r, first, right_node, false);
            }
            _ => {}
        }
        t
    }

    fn narrow_type_by_boolean_comparison(
        &mut self,
        r: &mut Reference,
        t: TypeId,
        expression: Node,
        boolean: Node,
        operator: u16,
        assume_true: bool,
    ) -> TypeId {
        let assume = (assume_true != (self.kind(boolean) == k::TRUE_KEYWORD))
            != (operator != k::EXCLAMATION_EQUALS_EQUALS_TOKEN && operator != k::EXCLAMATION_EQUALS_TOKEN);
        self.narrow_type(r, t, expression, assume)
    }

    fn narrow_type_by_optional_chain_containment(&mut self, t: TypeId, operator: u16, value: Node, assume_true: bool) -> TypeId {
        let equals = matches!(operator, k::EQUALS_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN);
        let nullable = if matches!(operator, k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN) {
            tf::NULLABLE
        } else {
            tf::UNDEFINED
        };
        let value_type = self.get_type_of_expression(value);
        let constituents = self.constituents(value_type);
        let remove_nullable = equals != assume_true && constituents.iter().all(|&c| self.flags(c) & nullable != 0)
            || equals == assume_true && constituents.iter().all(|&c| self.flags(c) & (tf::ANY_OR_UNKNOWN | nullable) == 0);
        if remove_nullable {
            self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL)
        } else {
            t
        }
    }

    pub(crate) fn narrow_type_by_equality(&mut self, t: TypeId, operator: u16, value: Node, mut assume_true: bool) -> TypeId {
        if self.flags(t) & tf::ANY != 0 {
            return t;
        }
        if matches!(operator, k::EXCLAMATION_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN) {
            assume_true = !assume_true;
        }
        let value_type = self.get_type_of_expression(value);
        let double_equals = matches!(operator, k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN);
        if self.flags(value_type) & tf::NULLABLE != 0 {
            if !self.strict_null_checks() {
                return t;
            }
            let wanted = if double_equals {
                if assume_true {
                    facts::EQ_UNDEFINED_OR_NULL
                } else {
                    facts::NE_UNDEFINED_OR_NULL
                }
            } else if self.flags(value_type) & tf::NULL != 0 {
                if assume_true {
                    facts::EQ_NULL
                } else {
                    facts::NE_NULL
                }
            } else if assume_true {
                facts::EQ_UNDEFINED
            } else {
                facts::NE_UNDEFINED
            };
            return self.get_adjusted_type_with_facts(t, wanted);
        }
        if assume_true {
            if !double_equals {
                let mut has_empty = self.flags(t) & tf::UNKNOWN != 0;
                for constituent in self.constituents(t) {
                    has_empty = has_empty || self.is_empty_anonymous_object_type(constituent);
                }
                if has_empty {
                    if self.flags(value_type) & (tf::PRIMITIVE | tf::NON_PRIMITIVE) != 0 || self.is_empty_anonymous_object_type(value_type) {
                        return value_type;
                    }
                    if self.flags(value_type) & tf::OBJECT != 0 {
                        return self.intrinsics.non_primitive;
                    }
                }
            }
            let filtered = self.filter_type(t, |c, constituent| {
                c.are_types_comparable(constituent, value_type)
                    || double_equals && c.is_coercible_under_double_equals(constituent, value_type)
            });
            return self.replace_primitives_with_literals(filtered, value_type);
        }
        if self.is_unit_type(value_type) {
            return self.filter_type(t, |c, constituent| {
                !(c.is_unit_like_type(constituent) && c.are_types_comparable(constituent, value_type))
            });
        }
        t
    }

    fn narrow_type_by_typeof(
        &mut self,
        r: &mut Reference,
        mut t: TypeId,
        type_of: Node,
        operator: u16,
        literal: Node,
        mut assume_true: bool,
    ) -> TypeId {
        if matches!(operator, k::EXCLAMATION_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN) {
            assume_true = !assume_true;
        }
        let operand = self.expression(type_of);
        let target = self.get_reference_candidate(operand);
        let text = String::from_utf16_lossy(self.text_u16(literal));
        if !self.is_matching_reference(r.node, target) {
            if self.strict_null_checks()
                && self.optional_chain_contains_reference(target, r.node)
                && assume_true == (text != "undefined")
            {
                t = self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL);
            }
            let access = self.get_discriminant_property_access(r, target, t);
            if access.is_some() {
                return self.narrow_type_by_discriminant(t, access, |c, property_type| {
                    c.narrow_type_by_literal_expression(property_type, &text, assume_true)
                });
            }
            return t;
        }
        self.narrow_type_by_literal_expression(t, &text, assume_true)
    }

    fn narrow_type_by_literal_expression(&mut self, t: TypeId, text: &str, assume_true: bool) -> TypeId {
        if assume_true {
            self.narrow_type_by_type_name(t, text)
        } else {
            self.get_adjusted_type_with_facts(t, typeof_ne_facts(text))
        }
    }

    fn narrow_type_by_switch_optional_chain_containment(
        &mut self,
        t: TypeId,
        statement: Node,
        start: usize,
        end: usize,
        type_of: bool,
    ) -> TypeId {
        let every = start != end && {
            let clause_types = self.get_switch_clause_types(statement)[start..end].to_vec();
            clause_types.iter().all(|&c| {
                if type_of {
                    !(self.flags(c) & tf::NEVER != 0
                        || self.flags(c) & tf::STRING_LITERAL != 0
                            && matches!(self.literal_value(c), Some(super::data::LiteralValue::String(s)) if String::from_utf16_lossy(self.atoms.get(*s)) == "undefined"))
                } else {
                    self.flags(c) & (tf::UNDEFINED | tf::NEVER) == 0
                }
            })
        };
        if every {
            self.get_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL)
        } else {
            t
        }
    }

    pub(crate) fn narrow_type_by_switch_on_discriminant(&mut self, t: TypeId, statement: Node, start: usize, end: usize) -> TypeId {
        let switch_types = self.get_switch_clause_types(statement);
        if switch_types.is_empty() {
            return t;
        }
        let clause_types = switch_types[start..end].to_vec();
        let never = self.intrinsics.never;
        let has_default = start == end || clause_types.contains(&never);
        if self.flags(t) & tf::UNKNOWN != 0 && !has_default {
            let mut ground: Option<Vec<TypeId>> = None;
            for (i, &clause_type) in clause_types.iter().enumerate() {
                let flags = self.flags(clause_type);
                if flags & (tf::PRIMITIVE | tf::NON_PRIMITIVE) != 0 {
                    if let Some(ground) = &mut ground {
                        ground.push(clause_type);
                    }
                } else if flags & tf::OBJECT != 0 {
                    let non_primitive = self.intrinsics.non_primitive;
                    ground.get_or_insert_with(|| clause_types[..i].to_vec()).push(non_primitive);
                } else {
                    return t;
                }
            }
            return match ground {
                Some(ground) => self.get_union_type(&ground),
                None => self.get_union_type(&clause_types),
            };
        }
        let discriminant = self.get_union_type(&clause_types);
        let case_type = if self.flags(discriminant) & tf::NEVER != 0 {
            never
        } else {
            let filtered = self.filter_type(t, |c, constituent| c.are_types_comparable(discriminant, constituent));
            self.replace_primitives_with_literals(filtered, discriminant)
        };
        if !has_default {
            return case_type;
        }
        let default_type = self.filter_type(t, |c, constituent| {
            !(c.is_unit_like_type(constituent) && {
                let unit = if c.flags(constituent) & tf::UNDEFINED != 0 {
                    c.intrinsics.undefined
                } else {
                    let extracted = c.extract_unit_type(constituent);
                    c.get_regular_type_of_literal_type(extracted)
                };
                switch_types.contains(&unit)
            })
        });
        if self.flags(case_type) & tf::NEVER != 0 {
            default_type
        } else {
            self.get_union_type(&[case_type, default_type])
        }
    }

    fn narrow_type_by_type_name(&mut self, t: TypeId, name: &str) -> TypeId {
        let i = &self.intrinsics;
        let (string, number, bigint, boolean, es_symbol, non_primitive, null, undefined) =
            (i.string, i.number, i.bigint, i.boolean, i.es_symbol, i.non_primitive, i.null, i.undefined);
        match name {
            "string" => self.narrow_type_by_type_facts(t, string, facts::TYPEOF_EQ_STRING),
            "number" => self.narrow_type_by_type_facts(t, number, facts::TYPEOF_EQ_NUMBER),
            "bigint" => self.narrow_type_by_type_facts(t, bigint, facts::TYPEOF_EQ_BIG_INT),
            "boolean" => self.narrow_type_by_type_facts(t, boolean, facts::TYPEOF_EQ_BOOLEAN),
            "symbol" => self.narrow_type_by_type_facts(t, es_symbol, facts::TYPEOF_EQ_SYMBOL),
            "object" => {
                if self.flags(t) & tf::ANY != 0 {
                    return t;
                }
                let a = self.narrow_type_by_type_facts(t, non_primitive, facts::TYPEOF_EQ_OBJECT);
                let b = self.narrow_type_by_type_facts(t, null, facts::EQ_NULL);
                self.get_union_type(&[a, b])
            }
            "function" => {
                if self.flags(t) & tf::ANY != 0 {
                    return t;
                }
                let function = self.global_function_type;
                self.narrow_type_by_type_facts(t, function, facts::TYPEOF_EQ_FUNCTION)
            }
            "undefined" => self.narrow_type_by_type_facts(t, undefined, facts::EQ_UNDEFINED),
            _ => self.narrow_type_by_type_facts(t, non_primitive, facts::TYPEOF_EQ_HOST_OBJECT),
        }
    }

    fn narrow_type_by_type_facts(&mut self, t: TypeId, implied: TypeId, wanted: u32) -> TypeId {
        self.map_type(t, |c, constituent| {
            if c.is_type_strict_subtype_related(constituent, implied) {
                if c.has_type_facts(constituent, wanted) {
                    constituent
                } else {
                    c.intrinsics.never
                }
            } else if c.is_type_subtype_of(implied, constituent) {
                implied
            } else if c.has_type_facts(constituent, wanted) {
                c.get_intersection_type(&[constituent, implied])
            } else {
                c.intrinsics.never
            }
        })
    }

    fn narrow_type_by_switch_on_type_of(&mut self, t: TypeId, statement: Node, start: usize, end: usize) -> TypeId {
        let Some(witnesses) = self.get_switch_clause_type_of_witnesses(statement) else { return t };
        let block = self.child(statement, F::CaseBlock);
        let default_index = self.elements(block, F::Clauses).iter().position(|&c| self.kind(c) == k::DEFAULT_CLAUSE);
        let has_default = start == end || default_index.is_some_and(|d| d >= start && d < end);
        if has_default {
            let wanted = self.not_equal_facts_from_typeof_switch(start, end, &witnesses);
            return self.filter_type(t, |c, constituent| c.get_type_facts(constituent, wanted) == wanted);
        }
        let mut types = Vec::new();
        for witness in &witnesses[start..end] {
            types.push(match witness {
                Some(text) => self.narrow_type_by_type_name(t, text),
                None => self.intrinsics.never,
            });
        }
        self.get_union_type(&types)
    }

    pub(crate) fn get_switch_clause_type_of_witnesses(&mut self, statement: Node) -> Option<Vec<Option<String>>> {
        let block = self.child(statement, F::CaseBlock);
        let clauses = self.elements(block, F::Clauses);
        for &clause in clauses.iter() {
            if self.kind(clause) == k::CASE_CLAUSE {
                let expression = self.expression(clause);
                if !u::is_string_literal_like(self.tree(expression), expression.id) {
                    return None;
                }
            }
        }
        let mut witnesses: Vec<Option<String>> = Vec::new();
        for &clause in clauses.iter() {
            let text = if self.kind(clause) == k::CASE_CLAUSE {
                let expression = self.expression(clause);
                Some(String::from_utf16_lossy(self.text_u16(expression)))
            } else {
                None
            };
            let witness = text.filter(|t| !t.is_empty() && !witnesses.iter().any(|w| w.as_deref() == Some(t)));
            witnesses.push(witness);
        }
        Some(witnesses)
    }

    pub(crate) fn not_equal_facts_from_typeof_switch(&self, start: usize, end: usize, witnesses: &[Option<String>]) -> u32 {
        let mut result = 0;
        for (i, witness) in witnesses.iter().enumerate() {
            if i < start || i >= end {
                if let Some(witness) = witness {
                    result |= typeof_ne_facts(witness);
                }
            }
        }
        result
    }

    fn narrow_type_by_switch_on_true(&mut self, r: &mut Reference, mut t: TypeId, statement: Node, start: usize, end: usize) -> TypeId {
        let block = self.child(statement, F::CaseBlock);
        let clauses = self.elements(block, F::Clauses);
        let default_index = clauses.iter().position(|&c| self.kind(c) == k::DEFAULT_CLAUSE);
        let has_default = start == end || default_index.is_some_and(|d| d >= start && d < end);
        for &clause in clauses.iter().take(start) {
            if self.kind(clause) == k::CASE_CLAUSE {
                let expression = self.expression(clause);
                t = self.narrow_type(r, t, expression, false);
            }
        }
        if has_default {
            for &clause in clauses.iter().skip(end) {
                if self.kind(clause) == k::CASE_CLAUSE {
                    let expression = self.expression(clause);
                    t = self.narrow_type(r, t, expression, false);
                }
            }
            return t;
        }
        let mut types = Vec::new();
        for &clause in clauses[start..end].iter() {
            types.push(if self.kind(clause) == k::CASE_CLAUSE {
                let expression = self.expression(clause);
                self.narrow_type(r, t, expression, true)
            } else {
                self.intrinsics.never
            });
        }
        self.get_union_type(&types)
    }

    fn is_matching_constructor_reference(&mut self, reference: Node, expression: Node) -> bool {
        let is_constructor_access = match self.kind(expression) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                let name = self.name(expression);
                String::from_utf16_lossy(self.text_u16(name)) == "constructor"
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let argument = self.child(expression, F::ArgumentExpression);
                u::is_string_literal_like(self.tree(argument), argument.id)
                    && String::from_utf16_lossy(self.text_u16(argument)) == "constructor"
            }
            _ => false,
        };
        is_constructor_access && {
            let object = self.expression(expression);
            self.is_matching_reference(reference, object)
        }
    }

    fn narrow_type_by_constructor(&mut self, t: TypeId, operator: u16, identifier: Node, assume_true: bool) -> TypeId {
        let skip = if assume_true {
            operator != k::EQUALS_EQUALS_TOKEN && operator != k::EQUALS_EQUALS_EQUALS_TOKEN
        } else {
            operator != k::EXCLAMATION_EQUALS_TOKEN && operator != k::EXCLAMATION_EQUALS_EQUALS_TOKEN
        };
        if skip {
            return t;
        }
        let identifier_type = self.get_type_of_expression(identifier);
        if !self.is_function_type(identifier_type) && !self.is_constructor_type(identifier_type) {
            return t;
        }
        let prototype = self.atom("prototype");
        let property = self.get_property_of_type(identifier_type, prototype);
        if property == 0 {
            return t;
        }
        let prototype_type = self.get_type_of_symbol(property);
        if self.flags(prototype_type) & tf::ANY != 0
            || prototype_type == self.global_object_type
            || prototype_type == self.global_function_type
        {
            return t;
        }
        if self.flags(t) & tf::ANY != 0 {
            return prototype_type;
        }
        self.filter_type(t, |c, source| {
            if c.flags(source) & tf::OBJECT != 0 && c.object_flags(source) & of::CLASS != 0
                || c.flags(prototype_type) & tf::OBJECT != 0 && c.object_flags(prototype_type) & of::CLASS != 0
            {
                c.ty(source).symbol == c.ty(prototype_type).symbol
            } else {
                c.is_type_subtype_of(source, prototype_type)
            }
        })
    }

    fn narrow_type_by_instanceof(&mut self, r: &mut Reference, t: TypeId, expression: Node, assume_true: bool) -> TypeId {
        let left_node = self.child(expression, F::Left);
        let left = self.get_reference_candidate(left_node);
        if !self.is_matching_reference(r.node, left) {
            if assume_true && self.strict_null_checks() && self.optional_chain_contains_reference(left, r.node) {
                return self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL);
            }
            return t;
        }
        let right = self.child(expression, F::Right);
        let right_type = self.get_type_of_expression(right);
        if !self.is_type_derived_from(right_type, self.global_object_type) {
            return t;
        }
        let signature = self.get_effects_signature(expression);
        let predicate = signature.and_then(|s| self.get_type_predicate_of_signature(s));
        if let Some(predicate) = predicate {
            if predicate.kind == 1 && predicate.parameter_index == 0 {
                return self.get_narrowed_type(t, predicate.type_.unwrap_or(self.intrinsics.never), assume_true, true);
            }
        }
        if !self.is_type_derived_from(right_type, self.global_function_type) {
            return t;
        }
        let instance = self.map_type(right_type, |c, constructor| c.get_instance_type(constructor));
        if self.flags(t) & tf::ANY != 0 && (instance == self.global_object_type || instance == self.global_function_type)
            || !assume_true && !(self.flags(instance) & tf::OBJECT != 0 && !self.is_empty_anonymous_object_type(instance))
        {
            return t;
        }
        self.get_narrowed_type(t, instance, assume_true, true)
    }

    fn get_instance_type(&mut self, constructor: TypeId) -> TypeId {
        let prototype = self.atom("prototype");
        if let Some(prototype_type) = self.get_type_of_property_of_type(constructor, prototype) {
            if self.flags(prototype_type) & tf::ANY == 0 {
                return prototype_type;
            }
        }
        let signatures = self.get_signatures_of_type(constructor, true);
        if !signatures.is_empty() {
            let mut types = Vec::new();
            for &signature in signatures.iter() {
                let erased = self.get_erased_signature(signature);
                types.push(self.get_return_type_of_signature(erased));
            }
            return self.get_union_type(&types);
        }
        self.intrinsics.empty_object
    }

    pub(crate) fn get_narrowed_type(&mut self, t: TypeId, candidate: TypeId, assume_true: bool, check_derived: bool) -> TypeId {
        let key = (self.flags(t) & tf::UNION != 0).then(|| {
            format!("N{t},{candidate},{}", u32::from(assume_true) | if check_derived { 2 } else { 0 })
        });
        if let Some(&cached) = key.as_ref().and_then(|k| self.flow.cached_types.get(k)) {
            return cached;
        }
        let result = self.get_narrowed_type_worker(t, candidate, assume_true, check_derived);
        if let Some(key) = key {
            self.flow.cached_types.insert(key, result);
        }
        result
    }

    fn get_narrowed_type_worker(&mut self, mut t: TypeId, candidate: TypeId, assume_true: bool, check_derived: bool) -> TypeId {
        if !assume_true {
            if t == candidate {
                return self.intrinsics.never;
            }
            if check_derived {
                return self.filter_type(t, |c, constituent| !c.is_type_derived_from(constituent, candidate));
            }
            if self.flags(t) & tf::UNKNOWN != 0 {
                t = self.intrinsics.unknown_union;
            }
            let true_type = self.get_narrowed_type(t, candidate, true, false);
            let filtered = self.filter_type(t, |c, constituent| !c.is_type_subset_of(constituent, true_type));
            return self.recombine_unknown_type(filtered);
        }
        if self.flags(t) & tf::ANY_OR_UNKNOWN != 0 || t == candidate {
            return candidate;
        }
        let key_property = if self.flags(t) & tf::UNION != 0 { self.get_key_property_name(t) } else { None };
        let narrowed = self.map_type(candidate, |c, part| {
            let matching = key_property
                .and_then(|key| c.get_type_of_property_of_type(part, key))
                .and_then(|discriminant| c.get_constituent_type_for_key_type(t, discriminant));
            let directly = c.map_type(matching.unwrap_or(t), |c, source| {
                if check_derived {
                    if c.is_type_derived_from(source, part) {
                        source
                    } else if c.is_type_derived_from(part, source) {
                        part
                    } else {
                        c.intrinsics.never
                    }
                } else if c.is_type_strict_subtype_of(source, part) {
                    source
                } else if c.is_type_strict_subtype_of(part, source) {
                    part
                } else if c.is_type_subtype_of(source, part) {
                    source
                } else if c.is_type_subtype_of(part, source) {
                    part
                } else {
                    c.intrinsics.never
                }
            });
            if c.flags(directly) & tf::NEVER == 0 {
                return directly;
            }
            c.map_type(t, |c, source| {
                if c.maybe_type_of_kind(source, tf::INSTANTIABLE) {
                    let constraint = c.get_base_constraint_of_type(source);
                    let constraint = if constraint == 0 { c.intrinsics.unknown } else { constraint };
                    let related = if check_derived {
                        c.is_type_derived_from(part, constraint)
                    } else {
                        c.is_type_subtype_of(part, constraint)
                    };
                    if related {
                        return c.get_intersection_type(&[source, part]);
                    }
                }
                c.intrinsics.never
            })
        });
        if self.flags(narrowed) & tf::NEVER == 0 {
            narrowed
        } else if self.is_type_subtype_of(candidate, t) {
            candidate
        } else if self.is_type_assignable_to(t, candidate) {
            t
        } else if self.is_type_assignable_to(candidate, t) {
            candidate
        } else {
            self.get_intersection_type(&[t, candidate])
        }
    }

    fn has_matching_argument(&mut self, call: Node, reference: Node) -> bool {
        for argument in self.elements(call, F::Arguments) {
            if self.is_matching_reference(reference, argument)
                || self.contains_matching_reference(reference, argument)
                || self.optional_chain_contains_reference(argument, reference)
            {
                return true;
            }
        }
        let expression = self.expression(call);
        if self.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION {
            let object = self.expression(expression);
            if self.is_matching_reference(reference, object) || self.contains_matching_reference(reference, object) {
                return true;
            }
        }
        false
    }

    fn narrow_type_by_call_expression(&mut self, r: &mut Reference, t: TypeId, call: Node, assume_true: bool) -> TypeId {
        if self.has_matching_argument(call, r.node) {
            let signature = if assume_true || !u::is_optional_chain(self.tree(call), call.id) {
                self.get_effects_signature(call)
            } else {
                None
            };
            let predicate = signature.and_then(|s| self.get_type_predicate_of_signature(s));
            if let Some(predicate) = predicate {
                if predicate.kind == 0 || predicate.kind == 1 {
                    return self.narrow_type_by_type_predicate(r, t, &predicate, call, assume_true);
                }
            }
        }
        if self.contains_missing_type(t) && self.is_access(r.node) {
            let access = self.expression(call);
            if self.kind(access) == k::PROPERTY_ACCESS_EXPRESSION {
                let object = self.expression(r.node);
                let inner = self.expression(access);
                let candidate = self.get_reference_candidate(inner);
                let name = self.name(access);
                let arguments = self.elements(call, F::Arguments);
                if self.is_matching_reference(object, candidate)
                    && self.kind(name) == k::IDENTIFIER
                    && String::from_utf16_lossy(self.text_u16(name)) == "hasOwnProperty"
                    && arguments.len() == 1
                {
                    let argument = arguments[0];
                    if u::is_string_literal_like(self.tree(argument), argument.id)
                        && self.get_accessed_property_name(r.node) == Some(self.text_u16(argument).to_vec())
                    {
                        let wanted = if assume_true { facts::NE_UNDEFINED } else { facts::EQ_UNDEFINED };
                        return self.get_type_with_facts(t, wanted);
                    }
                }
            }
        }
        t
    }

    fn narrow_type_by_type_predicate(
        &mut self,
        r: &mut Reference,
        mut t: TypeId,
        predicate: &TypePredicate,
        call: Node,
        assume_true: bool,
    ) -> TypeId {
        let Some(predicate_type) = predicate.type_ else { return t };
        if self.flags(t) & tf::ANY != 0 && (predicate_type == self.global_object_type || predicate_type == self.global_function_type) {
            return t;
        }
        let argument = self.get_type_predicate_argument(predicate, call);
        if argument.is_none() {
            return t;
        }
        if self.is_matching_reference(r.node, argument) {
            return self.get_narrowed_type(t, predicate_type, assume_true, false);
        }
        if self.strict_null_checks()
            && self.optional_chain_contains_reference(argument, r.node)
            && (assume_true && !self.has_type_facts(predicate_type, facts::EQ_UNDEFINED)
                || !assume_true && {
                    let constituents = self.constituents(predicate_type);
                    constituents.iter().all(|&c| self.has_type_facts(c, facts::IS_UNDEFINED_OR_NULL))
                })
        {
            t = self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL);
        }
        let access = self.get_discriminant_property_access(r, argument, t);
        if access.is_some() {
            return self.narrow_type_by_discriminant(t, access, |c, property_type| {
                c.get_narrowed_type(property_type, predicate_type, assume_true, false)
            });
        }
        t
    }

    fn get_type_predicate_argument(&mut self, predicate: &TypePredicate, call: Node) -> Node {
        if predicate.kind == 1 || predicate.kind == 3 {
            let arguments = self.elements(call, F::Arguments);
            return arguments.get(predicate.parameter_index as usize).copied().unwrap_or(Node::NONE);
        }
        let expression = self.expression(call);
        let invoked = self.skip_parentheses(expression);
        if u::is_access_expression(self.tree(invoked), invoked.id) {
            let object = self.expression(invoked);
            self.skip_parentheses(object)
        } else {
            Node::NONE
        }
    }

    fn narrow_type(&mut self, r: &mut Reference, t: TypeId, expression: Node, assume_true: bool) -> TypeId {
        let parent = self.parent(expression);
        if u::is_expression_of_optional_chain_root(self.tree(expression), expression.id)
            || self.kind(parent) == k::BINARY_EXPRESSION
                && matches!(self.operator(parent), k::QUESTION_QUESTION_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN)
                && self.child(parent, F::Left) == expression
        {
            return self.narrow_type_by_optionality(r, t, expression, assume_true);
        }
        match self.kind(expression) {
            k::IDENTIFIER => {
                if !self.is_matching_reference(r.node, expression) && self.flow.inline_level < 5 {
                    let symbol = self.get_resolved_symbol(expression);
                    if self.is_constant_variable(symbol) {
                        let declaration = self.symbol(symbol).value_declaration;
                        if declaration.is_some()
                            && self.kind(declaration) == k::VARIABLE_DECLARATION
                            && self.type_node(declaration).is_none()
                            && self.initializer(declaration).is_some()
                            && self.is_constant_reference(r.node)
                        {
                            self.flow.inline_level += 1;
                            let initializer = self.initializer(declaration);
                            let result = self.narrow_type(r, t, initializer, assume_true);
                            self.flow.inline_level -= 1;
                            return result;
                        }
                    }
                }
                self.narrow_type_by_truthiness(r, t, expression, assume_true)
            }
            k::THIS_KEYWORD | k::SUPER_KEYWORD | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                self.narrow_type_by_truthiness(r, t, expression, assume_true)
            }
            k::CALL_EXPRESSION => self.narrow_type_by_call_expression(r, t, expression, assume_true),
            k::PARENTHESIZED_EXPRESSION | k::NON_NULL_EXPRESSION | k::SATISFIES_EXPRESSION => {
                let inner = self.expression(expression);
                self.narrow_type(r, t, inner, assume_true)
            }
            k::BINARY_EXPRESSION => self.narrow_type_by_binary_expression(r, t, expression, assume_true),
            k::PREFIX_UNARY_EXPRESSION => {
                if self.operator(expression) == k::EXCLAMATION_TOKEN {
                    let operand = self.child(expression, F::Operand);
                    self.narrow_type(r, t, operand, !assume_true)
                } else {
                    t
                }
            }
            _ => t,
        }
    }

    fn narrow_type_by_optionality(&mut self, r: &mut Reference, t: TypeId, expression: Node, assume_present: bool) -> TypeId {
        let wanted = if assume_present { facts::NE_UNDEFINED_OR_NULL } else { facts::EQ_UNDEFINED_OR_NULL };
        if self.is_matching_reference(r.node, expression) {
            return self.get_adjusted_type_with_facts(t, wanted);
        }
        let access = self.get_discriminant_property_access(r, expression, t);
        if access.is_some() {
            return self.narrow_type_by_discriminant(t, access, |c, property_type| c.get_type_with_facts(property_type, wanted));
        }
        t
    }

    pub(crate) fn report_flow_control_error(&mut self, node: Node) {
        let mut block = node;
        while block.is_some()
            && !matches!(self.kind(block), k::SOURCE_FILE | k::MODULE_BLOCK)
            && !(self.kind(block) == k::BLOCK && self.is_function_like(self.parent(block)))
        {
            block = self.parent(block);
        }
        let statements = self.tree(block).slot(block.id, F::Statements);
        let pos = self.tree(block).list_of(statements).pos;
        let (start, end) = u::span_of_token_at(self.tree(node), self.source(node), pos as usize);
        let chain = crate::diagnostics::MessageChain::new(
            rustaco_ts_syntax::diagnostics::The_containing_function_or_module_body_is_too_large_for_control_flow_analysis,
            &[],
        );
        let diagnostic = crate::diagnostics::Diagnostic::new(Some(node.file as usize), start as u32, (end - start) as u32, chain);
        self.add_diagnostic(diagnostic);
        let _ = utf16;
    }

    pub(crate) fn flow_cached_types(&mut self) -> &mut HashMap<String, TypeId> {
        &mut self.flow.cached_types
    }
}

impl<'p> Checker<'p> {
    /// `getTypePredicateFromBody`: the predicate that a function's one returned expression implies.
    pub(crate) fn get_type_predicate_from_body(&mut self, function: Node) -> Option<std::rc::Rc<TypePredicate>> {
        if matches!(self.kind(function), k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR) || self.function_flags(function) != 0 {
            return None;
        }
        let body = self.child(function, F::Body);
        if body.is_none() {
            return None;
        }
        let single = if self.kind(body) != k::BLOCK {
            body
        } else {
            let mut single = Node::NONE;
            for statement in self.return_statements(body) {
                let expression = self.expression(statement);
                if single.is_some() || expression.is_none() {
                    return None;
                }
                single = expression;
            }
            if single.is_none() || self.function_has_implicit_return(function) {
                return None;
            }
            single
        };
        self.refined_parameter(function, single)
    }

    fn refined_parameter(&mut self, function: Node, expression: Node) -> Option<std::rc::Rc<TypePredicate>> {
        let expression = self.at(expression, u::skip_outer_expressions(self.tree(expression), expression.id, u::outer::PARENTHESES | u::outer::SATISFIES));
        let returned = self.check_expression_cached(expression, 0);
        if self.flags(returned) & tf::BOOLEAN == 0 {
            return None;
        }
        for (i, parameter) in self.elements(function, F::Parameters).into_iter().enumerate() {
            let symbol = self.get_symbol_of_declaration(parameter);
            let initial = self.get_type_of_symbol(symbol);
            let name = self.name(parameter);
            if initial == 0
                || self.flags(initial) & tf::BOOLEAN != 0
                || self.kind(name) != k::IDENTIFIER
                || self.is_symbol_assigned(symbol)
                || self.child(parameter, F::DotDotDotToken).is_some()
            {
                continue;
            }
            if let Some(true_type) = self.refine_parameter(function, expression, parameter, initial) {
                return Some(std::rc::Rc::new(TypePredicate {
                    kind: 1,
                    parameter_name: self.text(name),
                    parameter_index: i as i32,
                    type_: Some(true_type),
                }));
            }
        }
        None
    }

    fn synthetic_flow(&mut self, flags: u32, data: FlowData, antecedent: FlowId) -> FlowId {
        self.synthetic_flows.push(rustaco_ts_binder::FlowNode { flags, data, antecedent, antecedents: Vec::new() });
        SYNTHETIC_FLOW + (self.synthetic_flows.len() - 1) as FlowId
    }

    fn refine_parameter(&mut self, function: Node, expression: Node, parameter: Node, initial: TypeId) -> Option<TypeId> {
        let mut antecedent = self.flow_node_of(expression);
        if antecedent == 0 {
            let parent = self.parent(expression);
            if self.kind(parent) == k::RETURN_STATEMENT {
                antecedent = self.flow_node_of(parent);
            }
        }
        if antecedent == 0 {
            antecedent = self.synthetic_flow(ff::START, FlowData::None, 0);
        }
        let name = self.name(parameter);
        let true_condition = self.synthetic_flow(ff::TRUE_CONDITION, FlowData::Node(expression.id), antecedent);
        let true_type = self.get_flow_type_of_reference_at(name, initial, initial, function, expression.file, true_condition);
        if true_type == initial {
            return None;
        }
        let false_condition = self.synthetic_flow(ff::FALSE_CONDITION, FlowData::Node(expression.id), antecedent);
        let subtype = self.get_flow_type_of_reference_at(name, initial, true_type, function, expression.file, false_condition);
        let reduced = self.get_reduced_type(subtype);
        (self.flags(reduced) & tf::NEVER != 0).then_some(true_type)
    }
}
