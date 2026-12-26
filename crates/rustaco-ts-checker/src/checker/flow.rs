//! Control flow: whether code can run, and the signatures that narrow or end it.

use std::collections::HashMap;

use rustaco_ts_binder::{flow as ff, FlowData, FlowId};
use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_facts as facts, type_flags as tf};

/// What reachability has worked out.
#[derive(Default)]
pub(crate) struct FlowState {
    reachable: HashMap<(u32, FlowId), bool>,
    post_super: HashMap<(u32, FlowId), bool>,
    last: Option<((u32, FlowId), bool)>,
    /// The antecedents a label has while a reduce label is being followed.
    pub(super) reduced: HashMap<(u32, FlowId), Vec<FlowId>>,
    pub(super) disabled: bool,
    pub(super) invocation_count: u32,
    pub(super) inline_level: u32,
    /// The types at shared flow nodes, for the reference being analysed.
    pub(super) shared: Vec<((u32, FlowId), super::flow_types::FlowType)>,
    pub(super) loop_caches: HashMap<(u32, FlowId), HashMap<String, TypeId>>,
    pub(super) loop_start: usize,
    /// The loops being worked out: the label, the reference's key and the types so far.
    pub(super) loops: Vec<((u32, FlowId), String, Vec<TypeId>)>,
    pub(super) type_cache: Option<HashMap<Node, TypeId>>,
    pub(super) cached_types: HashMap<String, TypeId>,
    pub(super) evolving: HashMap<TypeId, TypeId>,
    pub(super) evolving_elements: HashMap<TypeId, TypeId>,
    pub(super) final_arrays: HashMap<TypeId, TypeId>,
    /// `symbol.lastAssignmentPos`: negative once an assignment is definite.
    pub(super) last_assignment: HashMap<SymbolId, i64>,
}

impl<'p> Checker<'p> {
    pub(crate) fn is_reachable_flow_node(&mut self, file: u32, flow: FlowId) -> bool {
        let result = self.is_reachable_flow_node_worker(file, flow, false);
        self.flow.last = Some(((file, flow), result));
        result
    }

    pub(super) fn label_antecedents(&self, file: u32, flow: FlowId) -> Vec<FlowId> {
        match self.flow.reduced.get(&(file, flow)) {
            Some(reduced) => reduced.clone(),
            None => self.program.files[file as usize].bound.flow_nodes[flow as usize].antecedents.clone(),
        }
    }

    fn is_reachable_flow_node_worker(&mut self, file: u32, mut flow: FlowId, mut no_cache_check: bool) -> bool {
        loop {
            if let Some((last, reachable)) = self.flow.last {
                if last == (file, flow) {
                    return reachable;
                }
            }
            let node = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
            let flags = node.flags;
            if flags & ff::SHARED != 0 {
                if !no_cache_check {
                    if let Some(&reachable) = self.flow.reachable.get(&(file, flow)) {
                        return reachable;
                    }
                    let reachable = self.is_reachable_flow_node_worker(file, flow, true);
                    self.flow.reachable.insert((file, flow), reachable);
                    return reachable;
                }
                no_cache_check = false;
            }
            if flags & (ff::ASSIGNMENT | ff::CONDITION | ff::ARRAY_MUTATION) != 0 {
                flow = node.antecedent;
            } else if flags & ff::CALL != 0 {
                let antecedent = node.antecedent;
                let FlowData::Node(id) = node.data else { return true };
                let call = Node { file, id };
                if let Some(signature) = self.get_effects_signature(call) {
                    if let Some(predicate) = self.get_type_predicate_of_signature(signature) {
                        // `asserts x` with no type: a `false` argument ends the flow.
                        let (kind, index) = (predicate.kind, predicate.parameter_index as usize);
                        if kind == 3 && predicate.type_.is_none() {
                            let arguments = self.elements(call, F::Arguments);
                            if let Some(&argument) = arguments.get(index) {
                                if self.is_false_expression(argument) {
                                    return false;
                                }
                            }
                        }
                    }
                    let return_type = self.get_return_type_of_signature(signature);
                    if self.flags(return_type) & tf::NEVER != 0 {
                        return false;
                    }
                }
                flow = antecedent;
            } else if flags & ff::BRANCH_LABEL != 0 {
                for antecedent in self.label_antecedents(file, flow) {
                    if self.is_reachable_flow_node_worker(file, antecedent, false) {
                        return true;
                    }
                }
                return false;
            } else if flags & ff::LOOP_LABEL != 0 {
                match self.label_antecedents(file, flow).first() {
                    Some(&first) => flow = first,
                    None => return false,
                }
            } else if flags & ff::SWITCH_CLAUSE != 0 {
                let antecedent = node.antecedent;
                let FlowData::Switch { statement, start, end } = node.data else { return true };
                if start == end && self.is_exhaustive_switch_statement(Node { file, id: statement }) {
                    return false;
                }
                flow = antecedent;
            } else if flags & ff::REDUCE_LABEL != 0 {
                let antecedent = node.antecedent;
                let FlowData::Reduce { target, antecedents } = node.data.clone() else { return true };
                self.flow.last = None;
                let save = self.flow.reduced.insert((file, target), antecedents);
                let result = self.is_reachable_flow_node_worker(file, antecedent, false);
                match save {
                    Some(save) => self.flow.reduced.insert((file, target), save),
                    None => self.flow.reduced.remove(&(file, target)),
                };
                return result;
            } else {
                return flags & ff::UNREACHABLE == 0;
            }
        }
    }

    /// Whether every path to `flow` has called `super()`.
    pub(crate) fn is_post_super_flow_node(&mut self, file: u32, flow: FlowId) -> bool {
        self.is_post_super_flow_node_worker(file, flow, false)
    }

    fn is_post_super_flow_node_worker(&mut self, file: u32, mut flow: FlowId, mut no_cache_check: bool) -> bool {
        loop {
            let node = &self.program.files[file as usize].bound.flow_nodes[flow as usize];
            let flags = node.flags;
            if flags & ff::SHARED != 0 {
                if !no_cache_check {
                    if let Some(&result) = self.flow.post_super.get(&(file, flow)) {
                        return result;
                    }
                    let result = self.is_post_super_flow_node_worker(file, flow, true);
                    self.flow.post_super.insert((file, flow), result);
                    return result;
                }
                no_cache_check = false;
            }
            if flags & (ff::ASSIGNMENT | ff::CONDITION | ff::ARRAY_MUTATION | ff::SWITCH_CLAUSE) != 0 {
                flow = node.antecedent;
            } else if flags & ff::CALL != 0 {
                let antecedent = node.antecedent;
                let FlowData::Node(id) = node.data else { return false };
                let call = Node { file, id };
                let expression = self.expression(call);
                if self.kind(expression) == k::SUPER_KEYWORD {
                    return true;
                }
                flow = antecedent;
            } else if flags & ff::BRANCH_LABEL != 0 {
                for antecedent in self.label_antecedents(file, flow) {
                    if !self.is_post_super_flow_node_worker(file, antecedent, false) {
                        return false;
                    }
                }
                return true;
            } else if flags & ff::LOOP_LABEL != 0 {
                match self.label_antecedents(file, flow).first() {
                    Some(&first) => flow = first,
                    None => return false,
                }
            } else if flags & ff::REDUCE_LABEL != 0 {
                let antecedent = node.antecedent;
                let FlowData::Reduce { target, antecedents } = node.data.clone() else { return false };
                let save = self.flow.reduced.insert((file, target), antecedents);
                let result = self.is_post_super_flow_node_worker(file, antecedent, false);
                match save {
                    Some(save) => self.flow.reduced.insert((file, target), save),
                    None => self.flow.reduced.remove(&(file, target)),
                };
                return result;
            } else {
                return flags & ff::UNREACHABLE != 0;
            }
        }
    }

    fn is_false_expression(&self, expression: Node) -> bool {
        let node = self.skip_parentheses(expression);
        match self.kind(node) {
            k::FALSE_KEYWORD => true,
            k::BINARY_EXPRESSION => {
                let operator = self.operator(node);
                let left = self.child(node, F::Left);
                let right = self.child(node, F::Right);
                operator == k::AMPERSAND_AMPERSAND_TOKEN && (self.is_false_expression(left) || self.is_false_expression(right))
                    || operator == k::BAR_BAR_TOKEN && self.is_false_expression(left) && self.is_false_expression(right)
            }
            _ => false,
        }
    }

    pub(crate) fn get_effects_signature(&mut self, node: Node) -> Option<SignatureId> {
        if let Some(signature) = self.node_links(node).effects_signature {
            return signature;
        }
        let function_type = if self.kind(node) == k::BINARY_EXPRESSION {
            let right = self.child(node, F::Right);
            let right_type = self.check_non_null_expression(right);
            self.get_symbol_has_instance_method_of_object_type(right_type)
        } else if self.kind(self.parent(node)) == k::EXPRESSION_STATEMENT {
            let expression = self.expression(node);
            self.get_type_of_dotted_name(expression, None)
        } else {
            let expression = self.expression(node);
            if self.kind(expression) != k::SUPER_KEYWORD {
                if u::is_optional_chain(self.tree(node), node.id) {
                    self.unported("effects signature of an optional chain");
                }
                Some(self.check_non_null_expression(expression))
            } else {
                None
            }
        };
        let apparent = match function_type {
            Some(t) => self.get_apparent_type(t),
            None => self.intrinsics.unknown,
        };
        let signatures = self.get_signatures_of_type(apparent, false);
        let candidate = if signatures.len() == 1 && self.signatures[signatures[0] as usize].type_parameters.is_none() {
            Some(signatures[0])
        } else {
            let mut any = false;
            for &signature in signatures.iter() {
                any |= self.has_type_predicate_or_never_return_type(signature);
            }
            if any {
                Some(self.get_resolved_signature(node))
            } else {
                None
            }
        };
        let result = match candidate {
            Some(c) if self.has_type_predicate_or_never_return_type(c) => Some(c),
            _ => None,
        };
        self.node_links_mut(node).effects_signature = Some(result);
        result
    }

    fn has_type_predicate_or_never_return_type(&mut self, signature: SignatureId) -> bool {
        if self.get_type_predicate_of_signature(signature).is_some() {
            return true;
        }
        let declaration = self.signatures[signature as usize].declaration;
        declaration.is_some()
            && self.get_return_type_from_annotation(declaration).is_some_and(|t| self.flags(t) & tf::NEVER != 0)
    }

    fn get_type_of_dotted_name(&mut self, node: Node, diagnostic: Option<usize>) -> Option<TypeId> {
        if self.node_flags(node) & rustaco_ts_syntax::ast::flags::IN_WITH_STATEMENT != 0 {
            return None;
        }
        match self.kind(node) {
            k::IDENTIFIER => {
                let resolved = self.get_resolved_symbol(node);
                let symbol = self.get_export_symbol_of_value_symbol_if_exported(resolved);
                self.get_explicit_type_of_symbol(symbol, diagnostic)
            }
            k::THIS_KEYWORD => self.get_explicit_this_type(node),
            k::SUPER_KEYWORD => Some(self.check_super_expression(node)),
            k::PROPERTY_ACCESS_EXPRESSION => {
                let expression = self.expression(node);
                let t = self.get_type_of_dotted_name(expression, diagnostic)?;
                let name = self.name(node);
                let property = if self.kind(name) == k::PRIVATE_IDENTIFIER {
                    self.get_private_property_of_type(t, name)
                } else {
                    let text: Atom = self.text(name);
                    self.get_property_of_type(t, text)
                };
                if property == 0 {
                    None
                } else {
                    self.get_explicit_type_of_symbol(property, diagnostic)
                }
            }
            k::PARENTHESIZED_EXPRESSION => {
                let expression = self.expression(node);
                self.get_type_of_dotted_name(expression, diagnostic)
            }
            _ => None,
        }
    }

    /// The member of the type's own class that the private name spells.
    fn get_private_property_of_type(&mut self, t: TypeId, name: Node) -> SymbolId {
        let class = self.ty(t).symbol;
        if class == 0 {
            return 0;
        }
        let mut suffix = vec![u16::from(b'@')];
        suffix.extend_from_slice(self.text_u16(name));
        let prefix: Vec<u16> = "__#".encode_utf16().collect();
        for table in [self.symbol(class).members, self.symbol(class).exports] {
            if table == 0 {
                continue;
            }
            for (atom, _) in self.table_entries(table) {
                let text = self.atoms.get(atom);
                if text.starts_with(&prefix) && text.ends_with(&suffix) {
                    return self.get_property_of_type(t, atom);
                }
            }
        }
        0
    }

    fn get_explicit_this_type(&mut self, node: Node) -> Option<TypeId> {
        let container = rustaco_ts_syntax::utilities::this_container(self.tree(node), node.id, false, false);
        let container = self.at(node, container);
        if rustaco_ts_syntax::utilities::is_function_like_kind(self.kind(container)) {
            let signature = self.get_signature_from_declaration(container);
            let this = self.signatures[signature as usize].this_parameter;
            if this != 0 {
                return self.get_explicit_type_of_symbol(this, None);
            }
        }
        let class = self.parent(container);
        if class.is_some() && self.is_class_like(class) {
            let symbol = self.get_symbol_of_declaration(class);
            return Some(if self.has_modifier(container, crate::generated::flags::modifier_flags::STATIC) {
                self.get_type_of_symbol(symbol)
            } else {
                let declared = self.get_declared_type_of_class_or_interface(symbol);
                self.object(declared).this_type
            });
        }
        None
    }

    fn is_declaration_with_explicit_type_annotation(&mut self, node: Node) -> bool {
        if !matches!(self.kind(node), k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::PARAMETER) {
            return false;
        }
        if self.get_effective_type_annotation_node(node).is_some() {
            return true;
        }
        if self.is_in_js_file(node) {
            self.unported("explicit types in JavaScript");
        }
        false
    }

    fn get_explicit_type_of_symbol(&mut self, symbol: SymbolId, diagnostic: Option<usize>) -> Option<TypeId> {
        let symbol = self.resolve_symbol(symbol);
        let flags = self.symbol(symbol).flags;
        if flags & (sf::FUNCTION | sf::METHOD | sf::CLASS | sf::VALUE_MODULE) != 0 {
            return Some(self.get_type_of_symbol(symbol));
        }
        if flags & (sf::VARIABLE | sf::PROPERTY) != 0 {
            let declaration = self.symbol(symbol).value_declaration;
            if declaration.is_some() {
                if self.is_declaration_with_explicit_type_annotation(declaration) {
                    return Some(self.get_type_of_symbol(symbol));
                }
                if self.kind(declaration) == k::VARIABLE_DECLARATION && self.kind(self.parent(self.parent(declaration))) == k::FOR_OF_STATEMENT {
                    self.unported("explicit type of a for-of variable");
                }
                if let Some(index) = diagnostic {
                    let text = self.symbol_to_string(symbol);
                    let related = self.diagnostic_for_node(declaration, d::_0_needs_an_explicit_type_annotation, &[&text]);
                    self.diagnostics[index].related.push(related);
                }
            }
        }
        None
    }

    fn compute_exhaustive_switch_statement(&mut self, node: Node) -> bool {
        let expression = self.expression(node);
        if self.kind(expression) == k::TYPE_OF_EXPRESSION {
            let Some(witnesses) = self.get_switch_clause_type_of_witnesses(node) else { return false };
            let operand = self.expression(expression);
            let checked = self.check_expression_cached(operand, 0);
            let constraint = self.get_base_constraint_or_type(checked);
            let wanted = self.not_equal_facts_from_typeof_switch(0, 0, &witnesses);
            if self.flags(constraint) & tf::ANY_OR_UNKNOWN != 0 {
                return facts::ALL_TYPEOF_NE & wanted == facts::ALL_TYPEOF_NE;
            }
            return !self.some_type(constraint, |c, t| c.get_type_facts(t, wanted) == wanted);
        }
        let checked = self.check_expression_cached(expression, 0);
        let t = self.get_base_constraint_or_type(checked);
        if !self.is_literal_type(t) {
            return false;
        }
        let switch_types = self.get_switch_clause_types(node);
        if switch_types.is_empty() || switch_types.iter().any(|&s| self.flags(s) & (tf::UNIT | tf::NEVER) == 0) {
            return false;
        }
        let mapped = self.map_type(t, |c, part| c.get_regular_type_of_literal_type(part));
        let parts = if self.flags(mapped) & tf::UNION != 0 { self.types_of(mapped) } else { vec![mapped] };
        parts.iter().all(|part| switch_types.contains(part))
    }

    pub(crate) fn is_exhaustive_switch_statement(&mut self, node: Node) -> bool {
        match self.node_links(node).is_exhaustive {
            Some(1) => return true,
            Some(2) => return false,
            // Being computed: circular, so not exhaustive.
            Some(_) => {
                self.node_links_mut(node).is_exhaustive = Some(2);
                return false;
            }
            None => {}
        }
        self.node_links_mut(node).is_exhaustive = Some(0);
        let exhaustive = self.compute_exhaustive_switch_statement(node);
        let links = self.node_links_mut(node);
        if links.is_exhaustive == Some(0) {
            links.is_exhaustive = Some(if exhaustive { 1 } else { 2 });
        }
        links.is_exhaustive == Some(1)
    }
}
