//! `binder.ts`, function by function.

use std::collections::{HashMap, HashSet};

use rustaco_ts_syntax::ast::{bits, flags, Atom, NodeId, Tree};
use rustaco_ts_syntax::diagnostic::{Diagnostic, Message};
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities::{self as u, assignment, modifier};

use crate::{
    flow, symbol as sf, BindOptions, Bound, FlowData, FlowId, FlowNode, NodeBinding, PatternAmbientModule, Symbol, SymbolId,
    SymbolTable, TableId, REPORTED_UNREACHABLE_FLOW, UNREACHABLE_FLOW,
};

/// ContainerFlags
mod container_flags {
    pub const NONE: u32 = 0;
    pub const IS_CONTAINER: u32 = 1;
    pub const IS_BLOCK_SCOPED_CONTAINER: u32 = 2;
    pub const IS_CONTROL_FLOW_CONTAINER: u32 = 4;
    pub const IS_FUNCTION_LIKE: u32 = 8;
    pub const IS_FUNCTION_EXPRESSION: u32 = 16;
    pub const HAS_LOCALS: u32 = 32;
    pub const IS_INTERFACE: u32 = 64;
    pub const IS_OBJECT_LITERAL_OR_CLASS_EXPRESSION_METHOD_OR_ACCESSOR: u32 = 128;
}
use container_flags as cf;

/// ModuleInstanceState
pub const NON_INSTANTIATED: u8 = 0;
pub const INSTANTIATED: u8 = 1;
pub const CONST_ENUM_ONLY: u8 = 2;

/// NodeFlags the binder sets or clears.
const EXPORT_CONTEXT: u32 = 128;
const CONTAINS_THIS: u32 = 256;
const HAS_IMPLICIT_RETURN: u32 = 512;
const HAS_EXPLICIT_RETURN: u32 = 1024;
const HAS_ASYNC_FUNCTIONS: u32 = 4096;
const REACHABILITY_AND_EMIT_FLAGS: u32 = 5632;

/// `externalModuleIndicator === true`: a module by the compiler options, not by its syntax.
pub use rustaco_ts_syntax::ast::FORCED_MODULE;

struct ActiveLabel {
    name: Atom,
    break_target: FlowId,
    continue_target: FlowId,
    referenced: bool,
}

struct Binder<'a> {
    tree: &'a mut Tree,
    text: &'a [u16],
    file_name: &'a str,
    options: BindOptions,
    out: Bound,
    parent: NodeId,
    container: NodeId,
    this_parent_container: NodeId,
    block_scope_container: NodeId,
    last_container: NodeId,
    delayed_type_aliases: Vec<NodeId>,
    js_doc_imports: Vec<NodeId>,
    seen_this_keyword: bool,
    current_flow: FlowId,
    current_break_target: FlowId,
    current_continue_target: FlowId,
    current_return_target: FlowId,
    current_true_target: FlowId,
    current_false_target: FlowId,
    current_exception_target: FlowId,
    pre_switch_case_flow: FlowId,
    active_labels: Vec<ActiveLabel>,
    has_explicit_return: bool,
    in_return_position: bool,
    has_flow_effects: bool,
    emit_flags: u32,
    in_strict_mode: bool,
    in_assignment_pattern: bool,
    classifiable: HashSet<Atom>,
    module_instance_states: HashMap<NodeId, Option<u8>>,
}

/// Binds a parsed file, whose text is `text`. The tree's parents are set and the flags the binder
/// keeps on nodes are written to it.
pub fn bind_source_file(tree: &mut Tree, text: &[u16], file_name: &str, options: BindOptions) -> Bound {
    tree.set_parents();
    let mut out = Bound::default();
    out.symbols.push(Symbol::default());
    out.tables.push(SymbolTable::default());
    out.flow_nodes.push(FlowNode::default());
    for _ in [UNREACHABLE_FLOW, REPORTED_UNREACHABLE_FLOW] {
        out.flow_nodes.push(FlowNode { flags: flow::UNREACHABLE, ..FlowNode::default() });
    }
    out.nodes = vec![NodeBinding::default(); tree.nodes.len()];
    let in_strict_mode = (options.always_strict && !tree.is_declaration_file) || tree.external_module_indicator != 0;
    let root = tree.root;
    let mut binder = Binder {
        tree,
        text,
        file_name,
        options,
        out,
        parent: 0,
        container: 0,
        this_parent_container: 0,
        block_scope_container: 0,
        last_container: 0,
        delayed_type_aliases: Vec::new(),
        js_doc_imports: Vec::new(),
        seen_this_keyword: false,
        current_flow: 0,
        current_break_target: 0,
        current_continue_target: 0,
        current_return_target: 0,
        current_true_target: 0,
        current_false_target: 0,
        current_exception_target: 0,
        pre_switch_case_flow: 0,
        active_labels: Vec::new(),
        has_explicit_return: false,
        in_return_position: false,
        has_flow_effects: false,
        emit_flags: 0,
        in_strict_mode,
        in_assignment_pattern: false,
        classifiable: HashSet::new(),
        module_instance_states: HashMap::new(),
    };
    binder.bind(root);
    // TypeScript records the count here, before the typedefs and imports of JSDoc are bound.
    let symbol_count = binder.out.symbol_count;
    binder.delayed_bind_js_doc_typedef_tags();
    binder.bind_js_doc_imports();
    binder.out.symbol_count = symbol_count;
    binder.out
}

/// `getModuleInstanceState` of a module declaration.
pub fn module_instance_state(tree: &Tree, node: NodeId) -> u8 {
    instance_state_of_module(tree, node, &mut HashMap::new())
}

fn instance_state_of_module(tree: &Tree, node: NodeId, visited: &mut HashMap<NodeId, Option<u8>>) -> u8 {
    match tree.child(node, F::Body) {
        0 => INSTANTIATED,
        body => instance_state_cached(tree, body, visited),
    }
}

fn instance_state_cached(tree: &Tree, node: NodeId, visited: &mut HashMap<NodeId, Option<u8>>) -> u8 {
    if let Some(state) = visited.get(&node) {
        return state.unwrap_or(NON_INSTANTIATED);
    }
    visited.insert(node, None);
    let result = instance_state_worker(tree, node, visited);
    visited.insert(node, Some(result));
    result
}

fn instance_state_worker(tree: &Tree, node: NodeId, visited: &mut HashMap<NodeId, Option<u8>>) -> u8 {
    match tree.kind(node) {
        k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => return NON_INSTANTIATED,
        k::ENUM_DECLARATION => {
            if u::is_enum_const(tree, node) {
                return CONST_ENUM_ONLY;
            }
        }
        k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
            if !u::has_syntactic_modifier(tree, node, modifier::EXPORT) {
                return NON_INSTANTIATED;
            }
        }
        k::EXPORT_DECLARATION => {
            let clause = tree.child(node, F::ExportClause);
            if tree.child(node, F::ModuleSpecifier) == 0 && clause != 0 && tree.kind(clause) == k::NAMED_EXPORTS {
                let mut state = NON_INSTANTIATED;
                for &specifier in tree.elements(clause, F::Elements) {
                    let specifier_state = instance_state_of_alias_target(tree, specifier, visited);
                    // ModuleInstanceState values compare as numbers.
                    if specifier_state > state {
                        state = specifier_state;
                    }
                    if state == INSTANTIATED {
                        return state;
                    }
                }
                return state;
            }
        }
        k::MODULE_BLOCK => {
            let mut state = NON_INSTANTIATED;
            tree.for_each_child(node, &mut |n| match instance_state_cached(tree, n, visited) {
                CONST_ENUM_ONLY => {
                    state = CONST_ENUM_ONLY;
                    false
                }
                INSTANTIATED => {
                    state = INSTANTIATED;
                    true
                }
                _ => false,
            });
            return state;
        }
        k::MODULE_DECLARATION => return instance_state_of_module(tree, node, visited),
        k::IDENTIFIER => {
            if tree.flags(node) & flags::IDENTIFIER_IS_IN_JSDOC_NAMESPACE != 0 {
                return NON_INSTANTIATED;
            }
        }
        _ => {}
    }
    INSTANTIATED
}

fn statement_has_name(tree: &Tree, statement: NodeId, name: &[u16]) -> bool {
    let declared = u::declaration_name_property(tree, statement);
    if declared != 0 && u::is_identifier(tree, declared) && tree.text(declared) == name {
        return true;
    }
    tree.kind(statement) == k::VARIABLE_STATEMENT
        && tree
            .elements(tree.child(statement, F::DeclarationList), F::Declarations)
            .iter()
            .any(|&declaration| statement_has_name(tree, declaration, name))
}

fn instance_state_of_alias_target(tree: &Tree, specifier: NodeId, visited: &mut HashMap<NodeId, Option<u8>>) -> u8 {
    let name = match tree.child(specifier, F::PropertyName) {
        0 => tree.child(specifier, F::Name),
        name => name,
    };
    if tree.kind(name) != k::IDENTIFIER {
        return INSTANTIATED;
    }
    let text = tree.text(name);
    let mut p = tree.node(specifier).parent;
    while p != 0 {
        if matches!(tree.kind(p), k::BLOCK | k::MODULE_BLOCK | k::SOURCE_FILE) {
            let mut found: Option<u8> = None;
            for &statement in tree.elements(p, F::Statements) {
                if statement_has_name(tree, statement, text) {
                    let state = instance_state_cached(tree, statement, visited);
                    if found.is_none_or(|f| state > f) {
                        found = Some(state);
                    }
                    if found == Some(INSTANTIATED) {
                        return INSTANTIATED;
                    }
                    if tree.kind(statement) == k::IMPORT_EQUALS_DECLARATION {
                        found = Some(INSTANTIATED);
                    }
                }
            }
            if let Some(found) = found {
                return found;
            }
        }
        p = tree.node(p).parent;
    }
    INSTANTIATED
}

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn container_flags_of(tree: &Tree, node: NodeId) -> u32 {
    match tree.kind(node) {
        k::CLASS_EXPRESSION
        | k::CLASS_DECLARATION
        | k::ENUM_DECLARATION
        | k::OBJECT_LITERAL_EXPRESSION
        | k::TYPE_LITERAL
        | k::JS_DOC_TYPE_LITERAL
        | k::JSX_ATTRIBUTES => cf::IS_CONTAINER,
        k::INTERFACE_DECLARATION => cf::IS_CONTAINER | cf::IS_INTERFACE,
        k::MODULE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::MAPPED_TYPE | k::INDEX_SIGNATURE => cf::IS_CONTAINER | cf::HAS_LOCALS,
        k::SOURCE_FILE => cf::IS_CONTAINER | cf::IS_CONTROL_FLOW_CONTAINER | cf::HAS_LOCALS,
        kind @ (k::GET_ACCESSOR
        | k::SET_ACCESSOR
        | k::METHOD_DECLARATION
        | k::CONSTRUCTOR
        | k::FUNCTION_DECLARATION
        | k::METHOD_SIGNATURE
        | k::CALL_SIGNATURE
        | k::JS_DOC_SIGNATURE
        | k::JS_DOC_FUNCTION_TYPE
        | k::FUNCTION_TYPE
        | k::CONSTRUCT_SIGNATURE
        | k::CONSTRUCTOR_TYPE
        | k::CLASS_STATIC_BLOCK_DECLARATION) => {
            let base = cf::IS_CONTAINER | cf::IS_CONTROL_FLOW_CONTAINER | cf::HAS_LOCALS | cf::IS_FUNCTION_LIKE;
            if matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                && u::is_object_literal_or_class_expression_method_or_accessor(tree, node)
            {
                base | cf::IS_OBJECT_LITERAL_OR_CLASS_EXPRESSION_METHOD_OR_ACCESSOR
            } else {
                base
            }
        }
        k::JS_DOC_IMPORT_TAG => cf::IS_CONTAINER | cf::IS_CONTROL_FLOW_CONTAINER | cf::HAS_LOCALS,
        k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => {
            cf::IS_CONTAINER | cf::IS_CONTROL_FLOW_CONTAINER | cf::HAS_LOCALS | cf::IS_FUNCTION_LIKE | cf::IS_FUNCTION_EXPRESSION
        }
        k::MODULE_BLOCK => cf::IS_CONTROL_FLOW_CONTAINER,
        k::PROPERTY_DECLARATION => {
            if tree.child(node, F::Initializer) != 0 {
                cf::IS_CONTROL_FLOW_CONTAINER
            } else {
                cf::NONE
            }
        }
        k::CATCH_CLAUSE | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::CASE_BLOCK => {
            cf::IS_BLOCK_SCOPED_CONTAINER | cf::HAS_LOCALS
        }
        k::BLOCK => {
            let parent = tree.node(node).parent;
            if u::is_function_like(tree, parent) || (parent != 0 && tree.kind(parent) == k::CLASS_STATIC_BLOCK_DECLARATION) {
                cf::NONE
            } else {
                cf::IS_BLOCK_SCOPED_CONTAINER | cf::HAS_LOCALS
            }
        }
        _ => cf::NONE,
    }
}

fn is_narrowable_reference(tree: &Tree, expr: NodeId) -> bool {
    match tree.kind(expr) {
        k::IDENTIFIER | k::THIS_KEYWORD | k::SUPER_KEYWORD | k::META_PROPERTY => true,
        k::PROPERTY_ACCESS_EXPRESSION | k::PARENTHESIZED_EXPRESSION | k::NON_NULL_EXPRESSION => {
            is_narrowable_reference(tree, tree.child(expr, F::Expression))
        }
        k::ELEMENT_ACCESS_EXPRESSION => {
            let argument = tree.child(expr, F::ArgumentExpression);
            (u::is_string_or_numeric_literal_like(tree, argument) || u::is_entity_name_expression(tree, argument))
                && is_narrowable_reference(tree, tree.child(expr, F::Expression))
        }
        k::BINARY_EXPRESSION => {
            let op = u::binary_operator(tree, expr);
            (op == k::COMMA_TOKEN && is_narrowable_reference(tree, tree.child(expr, F::Right)))
                || (u::is_assignment_operator(op) && u::is_left_hand_side_expression(tree, tree.child(expr, F::Left)))
        }
        _ => false,
    }
}

fn contains_narrowable_reference(tree: &Tree, expr: NodeId) -> bool {
    is_narrowable_reference(tree, expr)
        || (u::is_optional_chain(tree, expr) && contains_narrowable_reference(tree, tree.child(expr, F::Expression)))
}

fn has_narrowable_argument(tree: &Tree, expr: NodeId) -> bool {
    if tree.elements(expr, F::Arguments).iter().any(|&a| contains_narrowable_reference(tree, a)) {
        return true;
    }
    let callee = tree.child(expr, F::Expression);
    tree.kind(callee) == k::PROPERTY_ACCESS_EXPRESSION && contains_narrowable_reference(tree, tree.child(callee, F::Expression))
}

fn is_narrowable_operand(tree: &Tree, expr: NodeId) -> bool {
    match tree.kind(expr) {
        k::PARENTHESIZED_EXPRESSION => return is_narrowable_operand(tree, tree.child(expr, F::Expression)),
        k::BINARY_EXPRESSION => match u::binary_operator(tree, expr) {
            k::EQUALS_TOKEN => return is_narrowable_operand(tree, tree.child(expr, F::Left)),
            k::COMMA_TOKEN => return is_narrowable_operand(tree, tree.child(expr, F::Right)),
            _ => {}
        },
        _ => {}
    }
    contains_narrowable_reference(tree, expr)
}

fn is_narrowing_typeof_operands(tree: &Tree, expr1: NodeId, expr2: NodeId) -> bool {
    tree.kind(expr1) == k::TYPE_OF_EXPRESSION
        && is_narrowable_operand(tree, tree.child(expr1, F::Expression))
        && u::is_string_literal_like(tree, expr2)
}

fn is_narrowing_expression(tree: &Tree, expr: NodeId) -> bool {
    match tree.kind(expr) {
        k::IDENTIFIER | k::THIS_KEYWORD => true,
        k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => contains_narrowable_reference(tree, expr),
        k::CALL_EXPRESSION => has_narrowable_argument(tree, expr),
        k::PARENTHESIZED_EXPRESSION => {
            !u::is_js_doc_type_assertion(tree, expr) && is_narrowing_expression(tree, tree.child(expr, F::Expression))
        }
        k::NON_NULL_EXPRESSION => is_narrowing_expression(tree, tree.child(expr, F::Expression)),
        k::BINARY_EXPRESSION => is_narrowing_binary_expression(tree, expr),
        k::PREFIX_UNARY_EXPRESSION => {
            tree.node(expr).aux == u32::from(k::EXCLAMATION_TOKEN) && is_narrowing_expression(tree, tree.child(expr, F::Operand))
        }
        k::TYPE_OF_EXPRESSION => is_narrowing_expression(tree, tree.child(expr, F::Expression)),
        _ => false,
    }
}

fn is_narrowing_binary_expression(tree: &Tree, expr: NodeId) -> bool {
    let left = tree.child(expr, F::Left);
    let right = tree.child(expr, F::Right);
    match u::binary_operator(tree, expr) {
        k::EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN => {
            contains_narrowable_reference(tree, left)
        }
        k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN => {
            let left = u::skip_parentheses(tree, left);
            let right = u::skip_parentheses(tree, right);
            let is_boolean = |n| matches!(tree.kind(n), k::TRUE_KEYWORD | k::FALSE_KEYWORD);
            is_narrowable_operand(tree, left)
                || is_narrowable_operand(tree, right)
                || is_narrowing_typeof_operands(tree, right, left)
                || is_narrowing_typeof_operands(tree, left, right)
                || (is_boolean(right) && is_narrowing_expression(tree, left))
                || (is_boolean(left) && is_narrowing_expression(tree, right))
        }
        k::INSTANCE_OF_KEYWORD => is_narrowable_operand(tree, left),
        k::IN_KEYWORD | k::COMMA_TOKEN => is_narrowing_expression(tree, right),
        _ => false,
    }
}

fn is_statement_condition(tree: &Tree, node: NodeId) -> bool {
    let parent = tree.node(node).parent;
    match tree.kind(parent) {
        k::IF_STATEMENT | k::WHILE_STATEMENT | k::DO_STATEMENT => tree.child(parent, F::Expression) == node,
        k::FOR_STATEMENT | k::CONDITIONAL_EXPRESSION => tree.child(parent, F::Condition) == node,
        _ => false,
    }
}

fn is_logical_expression(tree: &Tree, mut node: NodeId) -> bool {
    loop {
        if tree.kind(node) == k::PARENTHESIZED_EXPRESSION {
            node = tree.child(node, F::Expression);
        } else if tree.kind(node) == k::PREFIX_UNARY_EXPRESSION && tree.node(node).aux == u32::from(k::EXCLAMATION_TOKEN) {
            node = tree.child(node, F::Operand);
        } else {
            return u::is_binary(tree, node) && u::is_logical_or_coalescing_binary_operator(u::binary_operator(tree, node));
        }
    }
}

fn is_logical_assignment_expression(tree: &Tree, node: NodeId) -> bool {
    let node = u::skip_parentheses(tree, node);
    u::is_binary(tree, node) && u::is_logical_or_coalescing_assignment_operator(u::binary_operator(tree, node))
}

fn is_top_level_logical_expression(tree: &Tree, mut node: NodeId) -> bool {
    loop {
        let parent = tree.node(node).parent;
        let kind = tree.kind(parent);
        if kind == k::PARENTHESIZED_EXPRESSION
            || (kind == k::PREFIX_UNARY_EXPRESSION && tree.node(parent).aux == u32::from(k::EXCLAMATION_TOKEN))
        {
            node = parent;
        } else {
            break;
        }
    }
    let parent = tree.node(node).parent;
    !is_statement_condition(tree, node)
        && !is_logical_expression(tree, parent)
        && !(u::is_optional_chain(tree, parent) && tree.child(parent, F::Expression) == node)
}

/// A step of the walk over a tree of binary expressions.
enum Step {
    Left,
    Operator,
    Right,
    Exit,
}

struct BinaryFrame {
    node: NodeId,
    step: Step,
    skip: bool,
    /// The strict mode and parent to restore, for an expression nested in another.
    saved: Option<(bool, NodeId)>,
}

impl Binder<'_> {
    // ---- arenas ----------------------------------------------------------------------------

    fn atom(&mut self, name: &[u16]) -> Atom {
        self.tree.atoms.intern(name)
    }

    fn atom_str(&mut self, name: &str) -> Atom {
        self.tree.atoms.intern(&utf16(name))
    }

    fn sym(&self, id: SymbolId) -> &Symbol {
        &self.out.symbols[id as usize]
    }

    fn sym_mut(&mut self, id: SymbolId) -> &mut Symbol {
        &mut self.out.symbols[id as usize]
    }

    fn data(&self, node: NodeId) -> &NodeBinding {
        &self.out.nodes[node as usize]
    }

    fn data_mut(&mut self, node: NodeId) -> &mut NodeBinding {
        &mut self.out.nodes[node as usize]
    }

    fn create_symbol(&mut self, flags: u32, name: Atom) -> SymbolId {
        self.out.symbol_count += 1;
        self.out.symbols.push(Symbol { flags, name, ..Symbol::default() });
        (self.out.symbols.len() - 1) as SymbolId
    }

    fn create_table(&mut self) -> TableId {
        self.out.tables.push(SymbolTable::default());
        (self.out.tables.len() - 1) as TableId
    }

    fn exports_of(&mut self, symbol: SymbolId) -> TableId {
        if self.sym(symbol).exports == 0 {
            let table = self.create_table();
            self.sym_mut(symbol).exports = table;
        }
        self.sym(symbol).exports
    }

    fn members_of(&mut self, symbol: SymbolId) -> TableId {
        if self.sym(symbol).members == 0 {
            let table = self.create_table();
            self.sym_mut(symbol).members = table;
        }
        self.sym(symbol).members
    }

    fn locals_of(&mut self, node: NodeId) -> TableId {
        if self.data(node).locals == 0 {
            let table = self.create_table();
            self.data_mut(node).locals = table;
        }
        self.data(node).locals
    }

    // ---- symbols ---------------------------------------------------------------------------

    fn set_value_declaration(&mut self, symbol: SymbolId, node: NodeId) {
        let current = self.sym(symbol).value_declaration;
        let tree = &*self.tree;
        let replace = current == 0 || {
            let ambient_over_concrete = tree.flags(node) & flags::AMBIENT != 0
                && !u::is_in_js_file(tree, node)
                && tree.flags(current) & flags::AMBIENT == 0;
            let is_assignment_declaration = |n: NodeId| {
                matches!(
                    tree.kind(n),
                    k::BINARY_EXPRESSION
                        | k::PROPERTY_ACCESS_EXPRESSION
                        | k::ELEMENT_ACCESS_EXPRESSION
                        | k::IDENTIFIER
                        | k::CALL_EXPRESSION
                )
            };
            (!ambient_over_concrete && is_assignment_declaration(current) && !is_assignment_declaration(node))
                || (tree.kind(current) != tree.kind(node) && matches!(tree.kind(current), k::MODULE_DECLARATION | k::IDENTIFIER))
        };
        if replace {
            self.sym_mut(symbol).value_declaration = node;
        }
    }

    fn add_declaration_to_symbol(&mut self, symbol: SymbolId, node: NodeId, symbol_flags: u32) {
        self.sym_mut(symbol).flags |= symbol_flags;
        self.data_mut(node).symbol = symbol;
        if !self.sym(symbol).declarations.contains(&node) {
            self.sym_mut(symbol).declarations.push(node);
        }
        if symbol_flags & (sf::CLASS | sf::ENUM | sf::MODULE | sf::VARIABLE) != 0 {
            self.exports_of(symbol);
        }
        if symbol_flags & (sf::CLASS | sf::INTERFACE | sf::TYPE_LITERAL | sf::OBJECT_LITERAL) != 0 {
            self.members_of(symbol);
        }
        let s = self.sym_mut(symbol);
        if s.const_enum_only_module == Some(true) && s.flags & (sf::FUNCTION | sf::CLASS | sf::REGULAR_ENUM) != 0 {
            s.const_enum_only_module = Some(false);
        }
        if symbol_flags & sf::VALUE != 0 {
            self.set_value_declaration(symbol, node);
        }
    }

    fn get_declaration_name(&mut self, node: NodeId) -> Option<Atom> {
        let tree = &*self.tree;
        if tree.kind(node) == k::EXPORT_ASSIGNMENT {
            let name = if tree.node(node).bits & bits::EXPORT_EQUALS != 0 { "export=" } else { "default" };
            return Some(self.atom_str(name));
        }
        let name = u::name_of_declaration(tree, node);
        if name != 0 {
            if u::is_ambient_module(tree, node) {
                if u::is_global_scope_augmentation(tree, node) {
                    return Some(self.atom_str("__global"));
                }
                let mut quoted = utf16("\"");
                quoted.extend(u::text_of_identifier_or_literal(tree, name));
                quoted.push(u16::from(b'"'));
                return Some(self.atom(&quoted));
            }
            if tree.kind(name) == k::COMPUTED_PROPERTY_NAME {
                let expression = tree.child(name, F::Expression);
                if u::is_string_or_numeric_literal_like(tree, expression) {
                    let escaped = u::escape_leading_underscores(tree.text(expression));
                    return Some(self.atom(&escaped));
                }
                if u::is_signed_numeric_literal(tree, expression) {
                    let mut out = utf16(if tree.node(expression).aux == u32::from(k::MINUS_TOKEN) { "-" } else { "+" });
                    out.extend_from_slice(tree.text(tree.child(expression, F::Operand)));
                    return Some(self.atom(&out));
                }
                return None;
            }
            if tree.kind(name) == k::PRIVATE_IDENTIFIER {
                let class = u::containing_class(tree, node);
                if class == 0 {
                    return None;
                }
                // TypeScript numbers symbols globally; here the number is the class symbol's id.
                let mut out = utf16(&format!("__#{}@", self.data(class).symbol));
                out.extend_from_slice(tree.text(name));
                return Some(self.atom(&out));
            }
            if tree.kind(name) == k::JSX_NAMESPACED_NAME {
                let out = u::jsx_namespaced_name_text(tree, name);
                return Some(self.atom(&out));
            }
            if u::is_property_name_literal(tree, name) {
                let out = u::escaped_text_of_identifier_or_literal(tree, name);
                return Some(self.atom(&out));
            }
            return None;
        }
        let fixed = match tree.kind(node) {
            k::CONSTRUCTOR => "__constructor",
            k::FUNCTION_TYPE | k::CALL_SIGNATURE | k::JS_DOC_SIGNATURE => "__call",
            k::CONSTRUCTOR_TYPE | k::CONSTRUCT_SIGNATURE => "__new",
            k::INDEX_SIGNATURE => "__index",
            k::EXPORT_DECLARATION => "__export",
            k::SOURCE_FILE => "export=",
            k::BINARY_EXPRESSION => {
                if u::assignment_declaration_kind(tree, node) != assignment::MODULE_EXPORTS {
                    return None;
                }
                "export="
            }
            k::JS_DOC_FUNCTION_TYPE => {
                let first = tree.elements(node, F::Parameters).first().copied().unwrap_or(0);
                let name = if first == 0 { 0 } else { tree.child(first, F::Name) };
                if name != 0 && u::is_identifier(tree, name) && u::text_is(tree.text(name), "new") {
                    "__new"
                } else {
                    "__call"
                }
            }
            k::PARAMETER => {
                let parent = tree.node(node).parent;
                let index = tree.elements(parent, F::Parameters).iter().position(|&p| p == node).unwrap_or(0);
                return Some(self.atom_str(&format!("arg{index}")));
            }
            _ => return None,
        };
        Some(self.atom_str(fixed))
    }

    /// `declarationNameToString` of a name, or the name of the declaration.
    fn display_name(&mut self, node: NodeId) -> Vec<u16> {
        let name = u::declaration_name_property(self.tree, node);
        if name != 0 {
            return self.name_to_string(name);
        }
        match self.get_declaration_name(node) {
            Some(atom) => {
                let text = self.tree.atoms.get(atom);
                let underscores = utf16("___");
                if text.starts_with(&underscores) {
                    text[1..].to_vec()
                } else {
                    text.to_vec()
                }
            }
            None => Vec::new(),
        }
    }

    fn name_to_string(&self, name: NodeId) -> Vec<u16> {
        let n = self.tree.node(name);
        if n.pos == n.end {
            utf16("(Missing)")
        } else {
            u::source_text_of_node(self.tree, self.text, name).to_vec()
        }
    }

    // ---- diagnostics -----------------------------------------------------------------------

    fn diagnostic_for_node(&self, node: NodeId, message: Message, args: &[&[u16]]) -> Diagnostic {
        let (start, length) = u::error_span_for_node(self.tree, self.text, node);
        Diagnostic::new(start as u32, length as u32, message, args)
    }

    fn report_on_node(&mut self, node: NodeId, message: Message, args: &[&[u16]]) {
        let diagnostic = self.diagnostic_for_node(node, message, args);
        self.out.bind_diagnostics.push(diagnostic);
    }

    fn error_on_first_token(&mut self, node: NodeId, message: Message, args: &[&[u16]]) {
        let (start, end) = u::span_of_token_at(self.tree, self.text, self.tree.node(node).pos as usize);
        self.out.bind_diagnostics.push(Diagnostic::new(start as u32, (end - start) as u32, message, args));
    }

    fn error_or_suggestion_on_range(&mut self, is_error: bool, start_node: NodeId, end_node: NodeId, message: Message) {
        let pos = u::token_pos_of_node(self.tree, self.text, start_node);
        let end = self.tree.node(end_node).end as usize;
        let mut diagnostic = Diagnostic::new(pos as u32, (end - pos) as u32, message, &[]);
        if is_error {
            self.out.bind_diagnostics.push(diagnostic);
        } else {
            diagnostic.category = 2;
            self.out.bind_suggestion_diagnostics.push(diagnostic);
        }
    }

    // ---- declaring -------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn declare_symbol(
        &mut self,
        table: TableId,
        parent: SymbolId,
        node: NodeId,
        includes: u32,
        excludes: u32,
        is_replaceable_by_method: bool,
        is_computed_name: bool,
    ) -> SymbolId {
        let tree = &*self.tree;
        let is_default_export = u::has_syntactic_modifier(tree, node, modifier::DEFAULT)
            || (tree.kind(node) == k::EXPORT_SPECIFIER && u::text_is(tree.text(tree.child(node, F::Name)), "default"));
        let name = if is_computed_name {
            Some(self.atom_str("__computed"))
        } else if is_default_export && parent != 0 {
            Some(self.atom_str("default"))
        } else {
            self.get_declaration_name(node)
        };
        let symbol = match name {
            None => {
                let missing = self.atom_str("__missing");
                self.create_symbol(sf::NONE, missing)
            }
            Some(name) => {
                let mut symbol = self.out.tables[table as usize].get(name);
                if includes & sf::CLASSIFIABLE != 0 && self.classifiable.insert(name) {
                    self.out.classifiable_names.push(name);
                }
                if symbol == 0 {
                    symbol = self.create_symbol(sf::NONE, name);
                    self.out.tables[table as usize].set(name, symbol);
                    if is_replaceable_by_method {
                        self.sym_mut(symbol).is_replaceable_by_method = true;
                    }
                } else if is_replaceable_by_method && !self.sym(symbol).is_replaceable_by_method {
                    return symbol;
                } else if self.sym(symbol).flags & excludes != 0 {
                    if self.sym(symbol).is_replaceable_by_method {
                        symbol = self.create_symbol(sf::NONE, name);
                        self.out.tables[table as usize].set(name, symbol);
                    } else if !(includes & sf::VARIABLE != 0 && self.sym(symbol).flags & sf::ASSIGNMENT != 0) {
                        self.report_redeclaration(symbol, node, includes, is_default_export);
                        symbol = self.create_symbol(sf::NONE, name);
                    }
                }
                symbol
            }
        };
        self.add_declaration_to_symbol(symbol, node, includes);
        if self.sym(symbol).parent == 0 {
            self.sym_mut(symbol).parent = parent;
        }
        symbol
    }

    fn report_redeclaration(&mut self, symbol: SymbolId, node: NodeId, includes: u32, is_default_export: bool) {
        let symbol_flags = self.sym(symbol).flags;
        let mut message = if symbol_flags & sf::BLOCK_SCOPED_VARIABLE != 0 {
            d::Cannot_redeclare_block_scoped_variable_0
        } else {
            d::Duplicate_identifier_0
        };
        let mut message_needs_name = true;
        if symbol_flags & sf::ENUM != 0 || includes & sf::ENUM != 0 {
            message = d::Enum_declarations_can_only_merge_with_namespace_or_other_enum_declarations;
            message_needs_name = false;
        }
        let mut multiple_default_exports = false;
        let declarations = self.sym(symbol).declarations.clone();
        let tree = &*self.tree;
        if !declarations.is_empty()
            && (is_default_export || (tree.kind(node) == k::EXPORT_ASSIGNMENT && tree.node(node).bits & bits::EXPORT_EQUALS == 0))
        {
            message = d::A_module_cannot_have_multiple_default_exports;
            message_needs_name = false;
            multiple_default_exports = true;
        }
        let mut related = Vec::new();
        if tree.kind(node) == k::TYPE_ALIAS_DECLARATION
            && u::node_is_missing(tree, tree.child(node, F::Type))
            && u::has_syntactic_modifier(tree, node, modifier::EXPORT)
            && symbol_flags & (sf::ALIAS | sf::TYPE | sf::NAMESPACE) != 0
        {
            let mut suggestion = utf16("export type { ");
            let text = tree.text(tree.child(node, F::Name)).to_vec();
            suggestion.extend(if text.starts_with(&utf16("___")) { &text[1..] } else { &text[..] });
            suggestion.extend(utf16(" }"));
            related.push(self.diagnostic_for_node(node, d::Did_you_mean_0, &[&suggestion]));
        }
        let declaration_name = match u::name_of_declaration(self.tree, node) {
            0 => node,
            name => name,
        };
        for (index, &declaration) in declarations.iter().enumerate() {
            let at = match u::name_of_declaration(self.tree, declaration) {
                0 => declaration,
                name => name,
            };
            let display = if message_needs_name { self.display_name(declaration) } else { Vec::new() };
            let args: &[&[u16]] = if message_needs_name { &[&display] } else { &[] };
            let mut diagnostic = self.diagnostic_for_node(at, message, args);
            if multiple_default_exports {
                let other = if index == 0 { d::Another_export_default_is_here } else { d::and_here };
                diagnostic.related.push(self.diagnostic_for_node(declaration_name, other, &[]));
            }
            self.out.bind_diagnostics.push(diagnostic);
            if multiple_default_exports {
                related.push(self.diagnostic_for_node(at, d::The_first_export_default_is_here, &[]));
            }
        }
        let display = if message_needs_name { self.display_name(node) } else { Vec::new() };
        let args: &[&[u16]] = if message_needs_name { &[&display] } else { &[] };
        let mut diagnostic = self.diagnostic_for_node(declaration_name, message, args);
        diagnostic.related.extend(related);
        self.out.bind_diagnostics.push(diagnostic);
    }

    fn declare(&mut self, table: TableId, parent: SymbolId, node: NodeId, includes: u32, excludes: u32) -> SymbolId {
        self.declare_symbol(table, parent, node, includes, excludes, false, false)
    }

    /// Declares `node` in the exports of `symbol`, with `symbol` as parent.
    fn declare_export(&mut self, symbol: SymbolId, node: NodeId, includes: u32, excludes: u32) -> SymbolId {
        let table = self.exports_of(symbol);
        self.declare(table, symbol, node, includes, excludes)
    }

    fn declare_member(&mut self, symbol: SymbolId, node: NodeId, includes: u32, excludes: u32) -> SymbolId {
        let table = self.members_of(symbol);
        self.declare(table, symbol, node, includes, excludes)
    }

    fn declare_local(&mut self, container: NodeId, node: NodeId, includes: u32, excludes: u32) -> SymbolId {
        let table = self.locals_of(container);
        self.declare(table, 0, node, includes, excludes)
    }

    fn declare_module_member(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) -> SymbolId {
        let has_export_modifier =
            u::combined_modifier_flags(self.tree, node) & modifier::EXPORT != 0 || self.js_doc_treat_as_exported(node);
        let container = self.container;
        let container_symbol = self.data(container).symbol;
        if symbol_flags & sf::ALIAS != 0 {
            let kind = self.tree.kind(node);
            if kind == k::EXPORT_SPECIFIER || (kind == k::IMPORT_EQUALS_DECLARATION && has_export_modifier) {
                return self.declare_export(container_symbol, node, symbol_flags, symbol_excludes);
            }
            return self.declare_local(container, node, symbol_flags, symbol_excludes);
        }
        if !u::is_ambient_module(self.tree, node) && (has_export_modifier || self.tree.flags(container) & EXPORT_CONTEXT != 0) {
            if !u::can_have_locals(self.tree.kind(container))
                || self.data(container).locals == 0
                || (u::has_syntactic_modifier(self.tree, node, modifier::DEFAULT)
                    // TypeScript tests the name for truth, which an empty name fails.
                    && self.get_declaration_name(node).is_none_or(|name| self.tree.atoms.get(name).is_empty()))
            {
                return self.declare_export(container_symbol, node, symbol_flags, symbol_excludes);
            }
            let export_kind = if symbol_flags & sf::VALUE != 0 { sf::EXPORT_VALUE } else { 0 };
            let local = self.declare_local(container, node, export_kind, symbol_excludes);
            let exported = self.declare_export(container_symbol, node, symbol_flags, symbol_excludes);
            self.sym_mut(local).export_symbol = exported;
            self.data_mut(node).local_symbol = local;
            local
        } else {
            self.declare_local(container, node, symbol_flags, symbol_excludes)
        }
    }

    fn js_doc_treat_as_exported(&mut self, mut node: NodeId) -> bool {
        let tree = &*self.tree;
        let parent = tree.node(node).parent;
        if parent != 0 && tree.kind(node) == k::MODULE_DECLARATION {
            node = parent;
        }
        if !u::is_js_doc_type_alias(tree, node) {
            return false;
        }
        if tree.kind(node) != k::JS_DOC_ENUM_TAG && tree.child(node, F::FullName) != 0 {
            return true;
        }
        let name = u::name_of_declaration(tree, node);
        if name == 0 {
            return false;
        }
        let name_parent = tree.node(name).parent;
        if u::is_property_access_entity_name_expression(tree, name_parent) && self.is_top_level_namespace_assignment(name_parent) {
            return true;
        }
        u::is_declaration(tree, name_parent) && u::combined_modifier_flags(tree, name_parent) & modifier::EXPORT != 0
    }

    fn declare_symbol_and_add_to_symbol_table(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) -> SymbolId {
        let container = self.container;
        match self.tree.kind(container) {
            k::MODULE_DECLARATION => self.declare_module_member(node, symbol_flags, symbol_excludes),
            k::SOURCE_FILE => self.declare_source_file_member(node, symbol_flags, symbol_excludes),
            k::CLASS_EXPRESSION | k::CLASS_DECLARATION => self.declare_class_member(node, symbol_flags, symbol_excludes),
            k::ENUM_DECLARATION => {
                let symbol = self.data(container).symbol;
                self.declare_export(symbol, node, symbol_flags, symbol_excludes)
            }
            k::TYPE_LITERAL
            | k::JS_DOC_TYPE_LITERAL
            | k::OBJECT_LITERAL_EXPRESSION
            | k::INTERFACE_DECLARATION
            | k::JSX_ATTRIBUTES => {
                let symbol = self.data(container).symbol;
                self.declare_member(symbol, node, symbol_flags, symbol_excludes)
            }
            k::FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::JS_DOC_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::JS_DOC_FUNCTION_TYPE
            | k::CLASS_STATIC_BLOCK_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::MAPPED_TYPE => self.declare_local(container, node, symbol_flags, symbol_excludes),
            _ => 0,
        }
    }

    fn declare_class_member(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) -> SymbolId {
        let symbol = self.data(self.container).symbol;
        if u::is_static(self.tree, node) {
            self.declare_export(symbol, node, symbol_flags, symbol_excludes)
        } else {
            self.declare_member(symbol, node, symbol_flags, symbol_excludes)
        }
    }

    fn is_external_module(&self) -> bool {
        self.tree.external_module_indicator != 0
    }

    fn is_external_or_common_js_module(&self) -> bool {
        self.is_external_module() || self.out.common_js_module_indicator != 0
    }

    fn declare_source_file_member(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) -> SymbolId {
        if self.is_external_module() {
            self.declare_module_member(node, symbol_flags, symbol_excludes)
        } else {
            self.declare_local(self.tree.root, node, symbol_flags, symbol_excludes)
        }
    }

    // ---- flow nodes ------------------------------------------------------------------------

    fn flow_flags(&self, id: FlowId) -> u32 {
        self.out.flow_nodes[id as usize].flags
    }

    fn create_flow_node(&mut self, flags: u32, data: FlowData, antecedent: FlowId) -> FlowId {
        self.out.flow_nodes.push(FlowNode { flags, data, antecedent, antecedents: Vec::new() });
        (self.out.flow_nodes.len() - 1) as FlowId
    }

    fn branch_label(&mut self) -> FlowId {
        self.create_flow_node(flow::BRANCH_LABEL, FlowData::None, 0)
    }

    fn loop_label(&mut self) -> FlowId {
        self.create_flow_node(flow::LOOP_LABEL, FlowData::None, 0)
    }

    fn start_flow(&mut self, node: NodeId) -> FlowId {
        let data = if node == 0 { FlowData::None } else { FlowData::Node(node) };
        self.create_flow_node(flow::START, data, 0)
    }

    fn set_flow_node_referenced(&mut self, id: FlowId) {
        let node = &mut self.out.flow_nodes[id as usize];
        node.flags |= if node.flags & flow::REFERENCED != 0 { flow::SHARED } else { flow::REFERENCED };
    }

    fn add_antecedent(&mut self, label: FlowId, antecedent: FlowId) {
        if self.flow_flags(antecedent) & flow::UNREACHABLE == 0
            && !self.out.flow_nodes[label as usize].antecedents.contains(&antecedent)
        {
            self.out.flow_nodes[label as usize].antecedents.push(antecedent);
            self.set_flow_node_referenced(antecedent);
        }
    }

    fn finish_flow_label(&mut self, label: FlowId) -> FlowId {
        match self.out.flow_nodes[label as usize].antecedents[..] {
            [] => UNREACHABLE_FLOW,
            [only] => only,
            _ => label,
        }
    }

    fn create_flow_condition(&mut self, flags: u32, antecedent: FlowId, expression: NodeId) -> FlowId {
        if self.flow_flags(antecedent) & flow::UNREACHABLE != 0 {
            return antecedent;
        }
        if expression == 0 {
            return if flags & flow::TRUE_CONDITION != 0 { antecedent } else { UNREACHABLE_FLOW };
        }
        let tree = &*self.tree;
        let kind = tree.kind(expression);
        if ((kind == k::TRUE_KEYWORD && flags & flow::FALSE_CONDITION != 0)
            || (kind == k::FALSE_KEYWORD && flags & flow::TRUE_CONDITION != 0))
            && !u::is_expression_of_optional_chain_root(tree, expression)
            && !u::is_nullish_coalesce(tree, tree.node(expression).parent)
        {
            return UNREACHABLE_FLOW;
        }
        if !is_narrowing_expression(tree, expression) {
            return antecedent;
        }
        self.set_flow_node_referenced(antecedent);
        self.create_flow_node(flags, FlowData::Node(expression), antecedent)
    }

    fn create_flow_switch_clause(&mut self, antecedent: FlowId, statement: NodeId, start: u32, end: u32) -> FlowId {
        self.set_flow_node_referenced(antecedent);
        self.create_flow_node(flow::SWITCH_CLAUSE, FlowData::Switch { statement, start, end }, antecedent)
    }

    fn create_flow_mutation(&mut self, flags: u32, antecedent: FlowId, node: NodeId) -> FlowId {
        self.set_flow_node_referenced(antecedent);
        self.has_flow_effects = true;
        let result = self.create_flow_node(flags, FlowData::Node(node), antecedent);
        if self.current_exception_target != 0 {
            self.add_antecedent(self.current_exception_target, result);
        }
        result
    }

    fn create_flow_call(&mut self, antecedent: FlowId, node: NodeId) -> FlowId {
        self.set_flow_node_referenced(antecedent);
        self.has_flow_effects = true;
        self.create_flow_node(flow::CALL, FlowData::Node(node), antecedent)
    }

    // ---- walking ---------------------------------------------------------------------------

    fn bind(&mut self, node: NodeId) {
        if node == 0 {
            return;
        }
        let save_in_strict_mode = self.in_strict_mode;
        self.bind_worker(node);
        if self.tree.kind(node) > u::LAST_TOKEN {
            let save_parent = self.parent;
            self.parent = node;
            let container_flags = container_flags_of(self.tree, node);
            if container_flags == cf::NONE {
                self.bind_children(node);
            } else {
                self.bind_container(node, container_flags);
            }
            self.parent = save_parent;
        } else {
            let save_parent = self.parent;
            if self.tree.kind(node) == k::END_OF_FILE_TOKEN {
                self.parent = node;
            }
            self.bind_js_doc(node);
            self.parent = save_parent;
        }
        self.in_strict_mode = save_in_strict_mode;
    }

    /// Binds a child slot: a node or the nodes of an array.
    fn bind_field(&mut self, node: NodeId, field: F) {
        if self.tree.child(node, field) != 0 {
            self.bind(self.tree.child(node, field));
            return;
        }
        for i in 0..self.tree.elements(node, field).len() {
            self.bind(self.tree.elements(node, field)[i]);
        }
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        let mut children = Vec::new();
        self.tree.for_each_child(node, &mut |child| {
            children.push(child);
            false
        });
        children
    }

    fn bind_each_child(&mut self, node: NodeId) {
        for child in self.children(node) {
            self.bind(child);
        }
    }

    fn bind_js_doc(&mut self, node: NodeId) {
        if u::is_in_js_file(self.tree, node) {
            for doc in u::js_doc_nodes(self.tree, node).to_vec() {
                self.bind(doc);
            }
        }
    }

    fn bind_each_functions_first(&mut self, node: NodeId) {
        let statements = self.tree.elements(node, F::Statements).to_vec();
        for &s in &statements {
            if self.tree.kind(s) == k::FUNCTION_DECLARATION {
                self.bind(s);
            }
        }
        for &s in &statements {
            if self.tree.kind(s) != k::FUNCTION_DECLARATION {
                self.bind(s);
            }
        }
    }

    fn bind_container(&mut self, node: NodeId, container_flags: u32) {
        let save_container = self.container;
        let save_this_parent_container = self.this_parent_container;
        let saved_block_scope_container = self.block_scope_container;
        let saved_in_return_position = self.in_return_position;
        if self.tree.kind(node) == k::ARROW_FUNCTION && self.tree.kind(self.tree.child(node, F::Body)) != k::BLOCK {
            self.in_return_position = true;
        }
        if container_flags & cf::IS_CONTAINER != 0 {
            if self.tree.kind(node) != k::ARROW_FUNCTION {
                self.this_parent_container = self.container;
            }
            self.container = node;
            self.block_scope_container = node;
            if container_flags & cf::HAS_LOCALS != 0 {
                let table = self.create_table();
                self.data_mut(node).locals = table;
                self.add_to_container_chain(node);
            }
        } else if container_flags & cf::IS_BLOCK_SCOPED_CONTAINER != 0 {
            self.block_scope_container = node;
            if container_flags & cf::HAS_LOCALS != 0 {
                self.data_mut(node).locals = 0;
            }
        }
        if container_flags & cf::IS_CONTROL_FLOW_CONTAINER != 0 {
            let save_current_flow = self.current_flow;
            let save_break_target = self.current_break_target;
            let save_continue_target = self.current_continue_target;
            let save_return_target = self.current_return_target;
            let save_exception_target = self.current_exception_target;
            let save_active_labels = std::mem::take(&mut self.active_labels);
            let save_has_explicit_return = self.has_explicit_return;
            let tree = &*self.tree;
            let is_immediately_invoked = (container_flags & cf::IS_FUNCTION_EXPRESSION != 0
                && !u::has_syntactic_modifier(tree, node, modifier::ASYNC)
                && tree.child(node, F::AsteriskToken) == 0
                && u::immediately_invoked_function_expression(tree, node) != 0)
                || tree.kind(node) == k::CLASS_STATIC_BLOCK_DECLARATION;
            if !is_immediately_invoked {
                let at = if container_flags
                    & (cf::IS_FUNCTION_EXPRESSION | cf::IS_OBJECT_LITERAL_OR_CLASS_EXPRESSION_METHOD_OR_ACCESSOR)
                    != 0
                {
                    node
                } else {
                    0
                };
                self.current_flow = self.start_flow(at);
            }
            let kind = self.tree.kind(node);
            let js_function =
                u::is_in_js_file(self.tree, node) && matches!(kind, k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION);
            self.current_return_target =
                if is_immediately_invoked || kind == k::CONSTRUCTOR || js_function { self.branch_label() } else { 0 };
            self.current_exception_target = 0;
            self.current_break_target = 0;
            self.current_continue_target = 0;
            self.has_explicit_return = false;
            self.bind_children(node);
            self.tree.node_mut(node).flags &= !REACHABILITY_AND_EMIT_FLAGS;
            if self.flow_flags(self.current_flow) & flow::UNREACHABLE == 0
                && container_flags & cf::IS_FUNCTION_LIKE != 0
                && !u::node_is_missing(self.tree, self.tree.child(node, F::Body))
            {
                self.tree.node_mut(node).flags |= HAS_IMPLICIT_RETURN;
                if self.has_explicit_return {
                    self.tree.node_mut(node).flags |= HAS_EXPLICIT_RETURN;
                }
                self.data_mut(node).end_flow_node = self.current_flow;
            }
            if kind == k::SOURCE_FILE {
                self.tree.node_mut(node).flags |= self.emit_flags;
                self.data_mut(node).end_flow_node = self.current_flow;
            }
            if self.current_return_target != 0 {
                self.add_antecedent(self.current_return_target, self.current_flow);
                self.current_flow = self.finish_flow_label(self.current_return_target);
                if kind == k::CONSTRUCTOR || kind == k::CLASS_STATIC_BLOCK_DECLARATION || js_function {
                    self.data_mut(node).return_flow_node = self.current_flow;
                }
            }
            if !is_immediately_invoked {
                self.current_flow = save_current_flow;
            }
            self.current_break_target = save_break_target;
            self.current_continue_target = save_continue_target;
            self.current_return_target = save_return_target;
            self.current_exception_target = save_exception_target;
            self.active_labels = save_active_labels;
            self.has_explicit_return = save_has_explicit_return;
        } else if container_flags & cf::IS_INTERFACE != 0 {
            self.seen_this_keyword = false;
            self.bind_children(node);
            let flags = &mut self.tree.node_mut(node).flags;
            *flags = if self.seen_this_keyword { *flags | CONTAINS_THIS } else { *flags & !CONTAINS_THIS };
        } else {
            self.bind_children(node);
        }
        self.in_return_position = saved_in_return_position;
        self.container = save_container;
        self.this_parent_container = save_this_parent_container;
        self.block_scope_container = saved_block_scope_container;
    }

    fn add_to_container_chain(&mut self, next: NodeId) {
        if self.last_container != 0 {
            let last = self.last_container;
            self.data_mut(last).next_container = next;
        }
        self.last_container = next;
    }

    fn bind_children(&mut self, node: NodeId) {
        let save_in_assignment_pattern = self.in_assignment_pattern;
        self.in_assignment_pattern = false;
        if self.check_unreachable(node) {
            self.data_mut(node).flow_node = 0;
            self.bind_each_child(node);
            self.bind_js_doc(node);
            self.in_assignment_pattern = save_in_assignment_pattern;
            return;
        }
        let kind = self.tree.kind(node);
        if (k::VARIABLE_STATEMENT..=k::DEBUGGER_STATEMENT).contains(&kind)
            && (self.options.allow_unreachable_code != Some(true) || kind == k::RETURN_STATEMENT)
        {
            self.data_mut(node).flow_node = self.current_flow;
        }
        match kind {
            k::WHILE_STATEMENT => self.bind_while_statement(node),
            k::DO_STATEMENT => self.bind_do_statement(node),
            k::FOR_STATEMENT => self.bind_for_statement(node),
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => self.bind_for_in_or_of_statement(node),
            k::IF_STATEMENT => self.bind_if_statement(node),
            k::RETURN_STATEMENT | k::THROW_STATEMENT => self.bind_return_or_throw(node),
            k::BREAK_STATEMENT | k::CONTINUE_STATEMENT => self.bind_break_or_continue_statement(node),
            k::TRY_STATEMENT => self.bind_try_statement(node),
            k::SWITCH_STATEMENT => self.bind_switch_statement(node),
            k::CASE_BLOCK => self.bind_case_block(node),
            k::CASE_CLAUSE => self.bind_case_clause(node),
            k::EXPRESSION_STATEMENT => {
                let expression = self.tree.child(node, F::Expression);
                self.bind(expression);
                self.maybe_bind_expression_flow_if_call(expression);
            }
            k::LABELED_STATEMENT => self.bind_labeled_statement(node),
            k::PREFIX_UNARY_EXPRESSION => self.bind_prefix_unary_expression_flow(node),
            k::POSTFIX_UNARY_EXPRESSION => {
                self.bind_each_child(node);
                self.bind_increment_flow(node);
            }
            k::BINARY_EXPRESSION => {
                if u::is_destructuring_assignment(self.tree, node) {
                    self.in_assignment_pattern = save_in_assignment_pattern;
                    self.bind_destructuring_assignment_flow(node);
                    return;
                }
                self.bind_binary_expression_flow(node);
            }
            k::DELETE_EXPRESSION => {
                self.bind_each_child(node);
                let expression = self.tree.child(node, F::Expression);
                if self.tree.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION {
                    self.bind_assignment_target_flow(expression);
                }
            }
            k::CONDITIONAL_EXPRESSION => self.bind_conditional_expression_flow(node),
            k::VARIABLE_DECLARATION => self.bind_variable_declaration_flow(node),
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::NON_NULL_EXPRESSION => {
                if u::is_optional_chain(self.tree, node) {
                    self.bind_optional_chain_flow(node);
                } else {
                    self.bind_each_child(node);
                }
            }
            k::CALL_EXPRESSION => self.bind_call_expression_flow(node),
            k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG => {
                self.bind_field(node, F::TagName);
                self.bind_field_if_list(node, F::Comment);
            }
            k::JS_DOC_IMPORT_TAG => {
                self.bind_field(node, F::TagName);
                self.bind_field(node, F::ModuleSpecifier);
                self.bind_field(node, F::Attributes);
                self.bind_field_if_list(node, F::Comment);
            }
            k::SOURCE_FILE => {
                self.bind_each_functions_first(node);
                self.bind_field(node, F::EndOfFileToken);
            }
            k::BLOCK | k::MODULE_BLOCK => self.bind_each_functions_first(node),
            k::BINDING_ELEMENT => {
                self.bind_field(node, F::DotDotDotToken);
                self.bind_field(node, F::PropertyName);
                self.bind_initializer(self.tree.child(node, F::Initializer));
                self.bind_field(node, F::Name);
            }
            k::PARAMETER => {
                self.bind_field(node, F::Modifiers);
                self.bind_field(node, F::DotDotDotToken);
                self.bind_field(node, F::QuestionToken);
                self.bind_field(node, F::Type);
                self.bind_initializer(self.tree.child(node, F::Initializer));
                self.bind_field(node, F::Name);
            }
            k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION | k::PROPERTY_ASSIGNMENT | k::SPREAD_ELEMENT => {
                self.in_assignment_pattern = save_in_assignment_pattern;
                self.bind_each_child(node);
            }
            _ => self.bind_each_child(node),
        }
        self.bind_js_doc(node);
        self.in_assignment_pattern = save_in_assignment_pattern;
    }

    /// Binds a JSDoc comment that is made of parts; a plain string has none.
    fn bind_field_if_list(&mut self, node: NodeId, field: F) {
        for i in 0..self.tree.elements(node, field).len() {
            self.bind(self.tree.elements(node, field)[i]);
        }
    }

    fn check_unreachable(&mut self, node: NodeId) -> bool {
        if self.flow_flags(self.current_flow) & flow::UNREACHABLE == 0 {
            return false;
        }
        if self.current_flow == UNREACHABLE_FLOW {
            let kind = self.tree.kind(node);
            let report = (u::is_statement_kind_but_not_declaration(kind) && kind != k::EMPTY_STATEMENT)
                || kind == k::CLASS_DECLARATION
                || self.is_enum_declaration_with_preserved_emit(node)
                || (kind == k::MODULE_DECLARATION && self.should_report_error_on_module_declaration(node));
            if report {
                self.current_flow = REPORTED_UNREACHABLE_FLOW;
                if self.options.allow_unreachable_code != Some(true) {
                    let tree = &*self.tree;
                    let is_error = self.options.allow_unreachable_code == Some(false)
                        && tree.flags(node) & flags::AMBIENT == 0
                        && (kind != k::VARIABLE_STATEMENT || {
                            let list = tree.child(node, F::DeclarationList);
                            u::combined_node_flags(tree, list) & flags::BLOCK_SCOPED != 0
                                || tree
                                    .elements(list, F::Declarations)
                                    .iter()
                                    .any(|&decl| tree.child(decl, F::Initializer) != 0)
                        });
                    for (start, end) in self.unreachable_ranges(node) {
                        self.error_or_suggestion_on_range(is_error, start, end, d::Unreachable_code_detected);
                    }
                }
            }
        }
        true
    }

    fn is_enum_declaration_with_preserved_emit(&self, node: NodeId) -> bool {
        self.tree.kind(node) == k::ENUM_DECLARATION
            && (!u::is_enum_const(self.tree, node) || self.options.preserve_const_enums)
    }

    fn should_report_error_on_module_declaration(&mut self, node: NodeId) -> bool {
        let state = self.instance_state(node);
        state == INSTANTIATED || (state == CONST_ENUM_ONLY && self.options.preserve_const_enums)
    }

    fn instance_state(&mut self, node: NodeId) -> u8 {
        instance_state_of_module(self.tree, node, &mut self.module_instance_states)
    }

    fn is_executable_statement(&mut self, s: NodeId) -> bool {
        let tree = &*self.tree;
        let kind = tree.kind(s);
        if kind == k::FUNCTION_DECLARATION {
            return false;
        }
        let purely_type = match kind {
            k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => true,
            k::MODULE_DECLARATION => self.instance_state(s) != INSTANTIATED,
            k::ENUM_DECLARATION => !self.is_enum_declaration_with_preserved_emit(s),
            _ => false,
        };
        let tree = &*self.tree;
        !purely_type
            && !(kind == k::VARIABLE_STATEMENT
                && u::combined_node_flags(tree, s) & flags::BLOCK_SCOPED == 0
                && tree
                    .elements(tree.child(s, F::DeclarationList), F::Declarations)
                    .iter()
                    .any(|&decl| tree.child(decl, F::Initializer) == 0))
    }

    /// `eachUnreachableRange`: the first and last node of each range to report.
    fn unreachable_ranges(&mut self, node: NodeId) -> Vec<(NodeId, NodeId)> {
        let parent = self.tree.node(node).parent;
        if u::is_statement(self.tree, node) && self.is_executable_statement(node) && self.tree.kind(parent) == k::BLOCK {
            let statements = self.tree.elements(parent, F::Statements);
            let index = statements.iter().position(|&s| s == node).unwrap_or(0);
            let rest = statements[index..].to_vec();
            let mut ranges = Vec::new();
            let mut start = None;
            for (i, &s) in rest.iter().enumerate() {
                if self.is_executable_statement(s) {
                    start.get_or_insert(i);
                } else if let Some(first) = start.take() {
                    ranges.push((rest[first], rest[i - 1]));
                }
            }
            if let Some(first) = start {
                ranges.push((rest[first], rest[rest.len() - 1]));
            }
            ranges
        } else {
            vec![(node, node)]
        }
    }

    // ---- statements ------------------------------------------------------------------------

    fn bind_condition(&mut self, node: NodeId, true_target: FlowId, false_target: FlowId) {
        self.with_conditional_branches(node, true_target, false_target);
        if node == 0
            || (!is_logical_assignment_expression(self.tree, node)
                && !is_logical_expression(self.tree, node)
                && !(u::is_optional_chain(self.tree, node) && u::is_outermost_optional_chain(self.tree, node)))
        {
            let when_true = self.create_flow_condition(flow::TRUE_CONDITION, self.current_flow, node);
            self.add_antecedent(true_target, when_true);
            let when_false = self.create_flow_condition(flow::FALSE_CONDITION, self.current_flow, node);
            self.add_antecedent(false_target, when_false);
        }
    }

    fn with_conditional_branches(&mut self, node: NodeId, true_target: FlowId, false_target: FlowId) {
        let saved_true = self.current_true_target;
        let saved_false = self.current_false_target;
        self.current_true_target = true_target;
        self.current_false_target = false_target;
        self.bind(node);
        self.current_true_target = saved_true;
        self.current_false_target = saved_false;
    }

    fn bind_iterative_statement(&mut self, node: NodeId, break_target: FlowId, continue_target: FlowId) {
        let save_break = self.current_break_target;
        let save_continue = self.current_continue_target;
        self.current_break_target = break_target;
        self.current_continue_target = continue_target;
        self.bind(node);
        self.current_break_target = save_break;
        self.current_continue_target = save_continue;
    }

    fn set_continue_target(&mut self, mut node: NodeId, target: FlowId) -> FlowId {
        let mut index = self.active_labels.len();
        while index > 0 && self.tree.kind(self.tree.node(node).parent) == k::LABELED_STATEMENT {
            index -= 1;
            self.active_labels[index].continue_target = target;
            node = self.tree.node(node).parent;
        }
        target
    }

    fn bind_while_statement(&mut self, node: NodeId) {
        let label = self.loop_label();
        let pre_while = self.set_continue_target(node, label);
        let pre_body = self.branch_label();
        let post_while = self.branch_label();
        self.add_antecedent(pre_while, self.current_flow);
        self.current_flow = pre_while;
        self.bind_condition(self.tree.child(node, F::Expression), pre_body, post_while);
        self.current_flow = self.finish_flow_label(pre_body);
        self.bind_iterative_statement(self.tree.child(node, F::Statement), post_while, pre_while);
        self.add_antecedent(pre_while, self.current_flow);
        self.current_flow = self.finish_flow_label(post_while);
    }

    fn bind_do_statement(&mut self, node: NodeId) {
        let pre_do = self.loop_label();
        let label = self.branch_label();
        let pre_condition = self.set_continue_target(node, label);
        let post_do = self.branch_label();
        self.add_antecedent(pre_do, self.current_flow);
        self.current_flow = pre_do;
        self.bind_iterative_statement(self.tree.child(node, F::Statement), post_do, pre_condition);
        self.add_antecedent(pre_condition, self.current_flow);
        self.current_flow = self.finish_flow_label(pre_condition);
        self.bind_condition(self.tree.child(node, F::Expression), pre_do, post_do);
        self.current_flow = self.finish_flow_label(post_do);
    }

    fn bind_for_statement(&mut self, node: NodeId) {
        let label = self.loop_label();
        let pre_loop = self.set_continue_target(node, label);
        let pre_body = self.branch_label();
        let pre_incrementor = self.branch_label();
        let post_loop = self.branch_label();
        self.bind_field(node, F::Initializer);
        self.add_antecedent(pre_loop, self.current_flow);
        self.current_flow = pre_loop;
        self.bind_condition(self.tree.child(node, F::Condition), pre_body, post_loop);
        self.current_flow = self.finish_flow_label(pre_body);
        self.bind_iterative_statement(self.tree.child(node, F::Statement), post_loop, pre_incrementor);
        self.add_antecedent(pre_incrementor, self.current_flow);
        self.current_flow = self.finish_flow_label(pre_incrementor);
        self.bind_field(node, F::Incrementor);
        self.add_antecedent(pre_loop, self.current_flow);
        self.current_flow = self.finish_flow_label(post_loop);
    }

    fn bind_for_in_or_of_statement(&mut self, node: NodeId) {
        let label = self.loop_label();
        let pre_loop = self.set_continue_target(node, label);
        let post_loop = self.branch_label();
        self.bind_field(node, F::Expression);
        self.add_antecedent(pre_loop, self.current_flow);
        self.current_flow = pre_loop;
        if self.tree.kind(node) == k::FOR_OF_STATEMENT {
            self.bind_field(node, F::AwaitModifier);
        }
        self.add_antecedent(post_loop, self.current_flow);
        let initializer = self.tree.child(node, F::Initializer);
        self.bind(initializer);
        if self.tree.kind(initializer) != k::VARIABLE_DECLARATION_LIST {
            self.bind_assignment_target_flow(initializer);
        }
        self.bind_iterative_statement(self.tree.child(node, F::Statement), post_loop, pre_loop);
        self.add_antecedent(pre_loop, self.current_flow);
        self.current_flow = self.finish_flow_label(post_loop);
    }

    fn bind_if_statement(&mut self, node: NodeId) {
        let then_label = self.branch_label();
        let else_label = self.branch_label();
        let post_if = self.branch_label();
        self.bind_condition(self.tree.child(node, F::Expression), then_label, else_label);
        self.current_flow = self.finish_flow_label(then_label);
        self.bind_field(node, F::ThenStatement);
        self.add_antecedent(post_if, self.current_flow);
        self.current_flow = self.finish_flow_label(else_label);
        self.bind_field(node, F::ElseStatement);
        self.add_antecedent(post_if, self.current_flow);
        self.current_flow = self.finish_flow_label(post_if);
    }

    fn bind_return_or_throw(&mut self, node: NodeId) {
        let saved_in_return_position = self.in_return_position;
        self.in_return_position = true;
        self.bind_field(node, F::Expression);
        self.in_return_position = saved_in_return_position;
        if self.tree.kind(node) == k::RETURN_STATEMENT {
            self.has_explicit_return = true;
            if self.current_return_target != 0 {
                self.add_antecedent(self.current_return_target, self.current_flow);
            }
        }
        self.current_flow = UNREACHABLE_FLOW;
        self.has_flow_effects = true;
    }

    fn bind_break_or_continue_flow(&mut self, node: NodeId, break_target: FlowId, continue_target: FlowId) {
        let target = if self.tree.kind(node) == k::BREAK_STATEMENT { break_target } else { continue_target };
        if target != 0 {
            self.add_antecedent(target, self.current_flow);
            self.current_flow = UNREACHABLE_FLOW;
            self.has_flow_effects = true;
        }
    }

    fn bind_break_or_continue_statement(&mut self, node: NodeId) {
        let label = self.tree.child(node, F::Label);
        self.bind(label);
        if label != 0 {
            let name = self.tree.node(label).text;
            if let Some(active) = self.active_labels.iter_mut().rev().find(|l| l.name == name) {
                active.referenced = true;
                let (break_target, continue_target) = (active.break_target, active.continue_target);
                self.bind_break_or_continue_flow(node, break_target, continue_target);
            }
        } else {
            self.bind_break_or_continue_flow(node, self.current_break_target, self.current_continue_target);
        }
    }

    fn antecedents(&self, label: FlowId) -> Vec<FlowId> {
        self.out.flow_nodes[label as usize].antecedents.clone()
    }

    fn reduce_label(&mut self, target: FlowId, antecedents: Vec<FlowId>, antecedent: FlowId) -> FlowId {
        self.create_flow_node(flow::REDUCE_LABEL, FlowData::Reduce { target, antecedents }, antecedent)
    }

    fn bind_try_statement(&mut self, node: NodeId) {
        let save_return_target = self.current_return_target;
        let save_exception_target = self.current_exception_target;
        let normal_exit = self.branch_label();
        let return_label = self.branch_label();
        let mut exception_label = self.branch_label();
        let finally_block = self.tree.child(node, F::FinallyBlock);
        let catch_clause = self.tree.child(node, F::CatchClause);
        if finally_block != 0 {
            self.current_return_target = return_label;
        }
        self.add_antecedent(exception_label, self.current_flow);
        self.current_exception_target = exception_label;
        self.bind_field(node, F::TryBlock);
        self.add_antecedent(normal_exit, self.current_flow);
        if catch_clause != 0 {
            self.current_flow = self.finish_flow_label(exception_label);
            exception_label = self.branch_label();
            self.add_antecedent(exception_label, self.current_flow);
            self.current_exception_target = exception_label;
            self.bind(catch_clause);
            self.add_antecedent(normal_exit, self.current_flow);
        }
        self.current_return_target = save_return_target;
        self.current_exception_target = save_exception_target;
        if finally_block != 0 {
            let finally_label = self.branch_label();
            let mut all = self.antecedents(normal_exit);
            all.extend(self.antecedents(exception_label));
            all.extend(self.antecedents(return_label));
            self.out.flow_nodes[finally_label as usize].antecedents = all;
            self.current_flow = finally_label;
            self.bind(finally_block);
            if self.flow_flags(self.current_flow) & flow::UNREACHABLE != 0 {
                self.current_flow = UNREACHABLE_FLOW;
            } else {
                let returns = self.antecedents(return_label);
                if self.current_return_target != 0 && !returns.is_empty() {
                    let reduce = self.reduce_label(finally_label, returns, self.current_flow);
                    self.add_antecedent(self.current_return_target, reduce);
                }
                let exceptions = self.antecedents(exception_label);
                if self.current_exception_target != 0 && !exceptions.is_empty() {
                    let reduce = self.reduce_label(finally_label, exceptions, self.current_flow);
                    self.add_antecedent(self.current_exception_target, reduce);
                }
                let normal = self.antecedents(normal_exit);
                self.current_flow = if normal.is_empty() {
                    UNREACHABLE_FLOW
                } else {
                    self.reduce_label(finally_label, normal, self.current_flow)
                };
            }
        } else {
            self.current_flow = self.finish_flow_label(normal_exit);
        }
    }

    fn bind_switch_statement(&mut self, node: NodeId) {
        let post_switch = self.branch_label();
        self.bind_field(node, F::Expression);
        let save_break_target = self.current_break_target;
        let save_pre_switch_case_flow = self.pre_switch_case_flow;
        self.current_break_target = post_switch;
        self.pre_switch_case_flow = self.current_flow;
        self.bind_field(node, F::CaseBlock);
        self.add_antecedent(post_switch, self.current_flow);
        let case_block = self.tree.child(node, F::CaseBlock);
        let has_default = self.tree.elements(case_block, F::Clauses).iter().any(|&c| self.tree.kind(c) == k::DEFAULT_CLAUSE);
        self.data_mut(node).possibly_exhaustive = !has_default && self.out.flow_nodes[post_switch as usize].antecedents.is_empty();
        if !has_default {
            let clause = self.create_flow_switch_clause(self.pre_switch_case_flow, node, 0, 0);
            self.add_antecedent(post_switch, clause);
        }
        self.current_break_target = save_break_target;
        self.pre_switch_case_flow = save_pre_switch_case_flow;
        self.current_flow = self.finish_flow_label(post_switch);
    }

    fn bind_case_block(&mut self, node: NodeId) {
        let clauses = self.tree.elements(node, F::Clauses).to_vec();
        let switch = self.tree.node(node).parent;
        let subject = self.tree.child(switch, F::Expression);
        let is_narrowing_switch = self.tree.kind(subject) == k::TRUE_KEYWORD || is_narrowing_expression(self.tree, subject);
        let mut fallthrough_flow = UNREACHABLE_FLOW;
        let mut i = 0;
        while i < clauses.len() {
            let clause_start = i;
            while self.tree.elements(clauses[i], F::Statements).is_empty() && i + 1 < clauses.len() {
                if fallthrough_flow == UNREACHABLE_FLOW {
                    self.current_flow = self.pre_switch_case_flow;
                }
                self.bind(clauses[i]);
                i += 1;
            }
            let pre_case = self.branch_label();
            let from = if is_narrowing_switch {
                self.create_flow_switch_clause(self.pre_switch_case_flow, switch, clause_start as u32, i as u32 + 1)
            } else {
                self.pre_switch_case_flow
            };
            self.add_antecedent(pre_case, from);
            self.add_antecedent(pre_case, fallthrough_flow);
            self.current_flow = self.finish_flow_label(pre_case);
            let clause = clauses[i];
            self.bind(clause);
            fallthrough_flow = self.current_flow;
            if self.flow_flags(self.current_flow) & flow::UNREACHABLE == 0
                && i != clauses.len() - 1
                && self.options.no_fallthrough_cases_in_switch
            {
                self.data_mut(clause).fallthrough_flow_node = self.current_flow;
            }
            i += 1;
        }
    }

    fn bind_case_clause(&mut self, node: NodeId) {
        let save_current_flow = self.current_flow;
        self.current_flow = self.pre_switch_case_flow;
        self.bind_field(node, F::Expression);
        self.current_flow = save_current_flow;
        self.bind_field(node, F::Statements);
    }

    fn maybe_bind_expression_flow_if_call(&mut self, node: NodeId) {
        if self.tree.kind(node) == k::CALL_EXPRESSION {
            let callee = self.tree.child(node, F::Expression);
            if self.tree.kind(callee) != k::SUPER_KEYWORD && u::is_dotted_name(self.tree, callee) {
                self.current_flow = self.create_flow_call(self.current_flow, node);
            }
        }
    }

    fn bind_labeled_statement(&mut self, node: NodeId) {
        let post_statement = self.branch_label();
        let label = self.tree.child(node, F::Label);
        let name = self.tree.node(label).text;
        self.active_labels.push(ActiveLabel { name, break_target: post_statement, continue_target: 0, referenced: false });
        self.bind(label);
        self.bind_field(node, F::Statement);
        let referenced = self.active_labels.pop().is_some_and(|l| l.referenced);
        if !referenced && self.options.allow_unused_labels != Some(true) {
            let is_error = self.options.allow_unused_labels == Some(false);
            self.error_or_suggestion_on_range(is_error, label, label, d::Unused_label);
        }
        self.add_antecedent(post_statement, self.current_flow);
        self.current_flow = self.finish_flow_label(post_statement);
    }

    // ---- expressions -----------------------------------------------------------------------

    fn bind_destructuring_target_flow(&mut self, node: NodeId) {
        if u::is_binary(self.tree, node) && u::binary_operator(self.tree, node) == k::EQUALS_TOKEN {
            self.bind_assignment_target_flow(self.tree.child(node, F::Left));
        } else {
            self.bind_assignment_target_flow(node);
        }
    }

    fn bind_assignment_target_flow(&mut self, node: NodeId) {
        if is_narrowable_reference(self.tree, node) {
            self.current_flow = self.create_flow_mutation(flow::ASSIGNMENT, self.current_flow, node);
        } else if self.tree.kind(node) == k::ARRAY_LITERAL_EXPRESSION {
            for e in self.tree.elements(node, F::Elements).to_vec() {
                if self.tree.kind(e) == k::SPREAD_ELEMENT {
                    self.bind_assignment_target_flow(self.tree.child(e, F::Expression));
                } else {
                    self.bind_destructuring_target_flow(e);
                }
            }
        } else if self.tree.kind(node) == k::OBJECT_LITERAL_EXPRESSION {
            for p in self.tree.elements(node, F::Properties).to_vec() {
                match self.tree.kind(p) {
                    k::PROPERTY_ASSIGNMENT => self.bind_destructuring_target_flow(self.tree.child(p, F::Initializer)),
                    k::SHORTHAND_PROPERTY_ASSIGNMENT => self.bind_assignment_target_flow(self.tree.child(p, F::Name)),
                    k::SPREAD_ASSIGNMENT => self.bind_assignment_target_flow(self.tree.child(p, F::Expression)),
                    _ => {}
                }
            }
        }
    }

    fn bind_logical_like_expression(&mut self, node: NodeId, true_target: FlowId, false_target: FlowId) {
        let pre_right = self.branch_label();
        let operator = self.tree.child(node, F::OperatorToken);
        let op = self.tree.kind(operator);
        let left = self.tree.child(node, F::Left);
        let right = self.tree.child(node, F::Right);
        if matches!(op, k::AMPERSAND_AMPERSAND_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN) {
            self.bind_condition(left, pre_right, false_target);
        } else {
            self.bind_condition(left, true_target, pre_right);
        }
        self.current_flow = self.finish_flow_label(pre_right);
        self.bind(operator);
        if u::is_logical_or_coalescing_assignment_operator(op) {
            self.with_conditional_branches(right, true_target, false_target);
            self.bind_assignment_target_flow(left);
            let when_true = self.create_flow_condition(flow::TRUE_CONDITION, self.current_flow, node);
            self.add_antecedent(true_target, when_true);
            let when_false = self.create_flow_condition(flow::FALSE_CONDITION, self.current_flow, node);
            self.add_antecedent(false_target, when_false);
        } else {
            self.bind_condition(right, true_target, false_target);
        }
    }

    fn bind_prefix_unary_expression_flow(&mut self, node: NodeId) {
        if self.tree.node(node).aux == u32::from(k::EXCLAMATION_TOKEN) {
            std::mem::swap(&mut self.current_true_target, &mut self.current_false_target);
            self.bind_each_child(node);
            std::mem::swap(&mut self.current_true_target, &mut self.current_false_target);
        } else {
            self.bind_each_child(node);
            self.bind_increment_flow(node);
        }
    }

    /// `++` and `--` assign their operand.
    fn bind_increment_flow(&mut self, node: NodeId) {
        if matches!(self.tree.node(node).aux as u16, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
            self.bind_assignment_target_flow(self.tree.child(node, F::Operand));
        }
    }

    fn bind_destructuring_assignment_flow(&mut self, node: NodeId) {
        let left = self.tree.child(node, F::Left);
        let operator = self.tree.child(node, F::OperatorToken);
        let right = self.tree.child(node, F::Right);
        if self.in_assignment_pattern {
            self.in_assignment_pattern = false;
            self.bind(operator);
            self.bind(right);
            self.in_assignment_pattern = true;
            self.bind(left);
        } else {
            self.in_assignment_pattern = true;
            self.bind(left);
            self.in_assignment_pattern = false;
            self.bind(operator);
            self.bind(right);
        }
        self.bind_assignment_target_flow(left);
    }

    /// `createBindBinaryExpressionFlow`: chains of binary operators are walked without recursion.
    fn bind_binary_expression_flow(&mut self, node: NodeId) {
        let mut stack = vec![self.enter_binary(node, false)];
        while let Some(top) = stack.last_mut() {
            let node = top.node;
            match top.step {
                Step::Left => {
                    top.step = Step::Operator;
                    if !top.skip {
                        let left = self.tree.child(node, F::Left);
                        let nested = self.bind_operand(left);
                        if u::binary_operator(self.tree, node) == k::COMMA_TOKEN {
                            self.maybe_bind_expression_flow_if_call(left);
                        }
                        if let Some(nested) = nested {
                            let frame = self.enter_binary(nested, true);
                            stack.push(frame);
                        }
                    }
                }
                Step::Operator => {
                    top.step = Step::Right;
                    if !top.skip {
                        self.bind(self.tree.child(node, F::OperatorToken));
                    }
                }
                Step::Right => {
                    top.step = Step::Exit;
                    if !top.skip {
                        let right = self.tree.child(node, F::Right);
                        let nested = self.bind_operand(right);
                        if u::binary_operator(self.tree, node) == k::COMMA_TOKEN {
                            self.maybe_bind_expression_flow_if_call(right);
                        }
                        if let Some(nested) = nested {
                            let frame = self.enter_binary(nested, true);
                            stack.push(frame);
                        }
                    }
                }
                Step::Exit => {
                    if !top.skip {
                        self.exit_binary(node);
                    }
                    if let Some((in_strict_mode, parent)) = top.saved {
                        self.in_strict_mode = in_strict_mode;
                        self.parent = parent;
                    }
                    stack.pop();
                }
            }
        }
    }

    fn bind_operand(&mut self, node: NodeId) -> Option<NodeId> {
        if node != 0 && u::is_binary(self.tree, node) && !u::is_destructuring_assignment(self.tree, node) {
            return Some(node);
        }
        self.bind(node);
        None
    }

    fn enter_binary(&mut self, node: NodeId, nested: bool) -> BinaryFrame {
        let saved = nested.then(|| {
            let in_strict_mode = self.in_strict_mode;
            self.bind_worker(node);
            let parent = self.parent;
            self.parent = node;
            (in_strict_mode, parent)
        });
        let operator = u::binary_operator(self.tree, node);
        let mut skip = false;
        if u::is_logical_or_coalescing_binary_operator(operator) || u::is_logical_or_coalescing_assignment_operator(operator) {
            if is_top_level_logical_expression(self.tree, node) {
                let post_expression = self.branch_label();
                let save_current_flow = self.current_flow;
                let save_has_flow_effects = self.has_flow_effects;
                self.has_flow_effects = false;
                self.bind_logical_like_expression(node, post_expression, post_expression);
                self.current_flow =
                    if self.has_flow_effects { self.finish_flow_label(post_expression) } else { save_current_flow };
                self.has_flow_effects |= save_has_flow_effects;
            } else {
                self.bind_logical_like_expression(node, self.current_true_target, self.current_false_target);
            }
            skip = true;
        }
        BinaryFrame { node, step: Step::Left, skip, saved }
    }

    fn exit_binary(&mut self, node: NodeId) {
        let operator = u::binary_operator(self.tree, node);
        if u::is_assignment_operator(operator) && u::assignment_target(self.tree, node) == 0 {
            let left = self.tree.child(node, F::Left);
            self.bind_assignment_target_flow(left);
            if operator == k::EQUALS_TOKEN
                && self.tree.kind(left) == k::ELEMENT_ACCESS_EXPRESSION
                && is_narrowable_operand(self.tree, self.tree.child(left, F::Expression))
            {
                self.current_flow = self.create_flow_mutation(flow::ARRAY_MUTATION, self.current_flow, node);
            }
        }
    }

    fn bind_conditional_expression_flow(&mut self, node: NodeId) {
        let true_label = self.branch_label();
        let false_label = self.branch_label();
        let post_expression = self.branch_label();
        let save_current_flow = self.current_flow;
        let save_has_flow_effects = self.has_flow_effects;
        self.has_flow_effects = false;
        self.bind_condition(self.tree.child(node, F::Condition), true_label, false_label);
        self.current_flow = self.finish_flow_label(true_label);
        if self.in_return_position {
            self.out.conditional_flows.entry(node).or_default().0 = self.current_flow;
        }
        self.bind_field(node, F::QuestionToken);
        self.bind_field(node, F::WhenTrue);
        self.add_antecedent(post_expression, self.current_flow);
        self.current_flow = self.finish_flow_label(false_label);
        if self.in_return_position {
            self.out.conditional_flows.entry(node).or_default().1 = self.current_flow;
        }
        self.bind_field(node, F::ColonToken);
        self.bind_field(node, F::WhenFalse);
        self.add_antecedent(post_expression, self.current_flow);
        self.current_flow = if self.has_flow_effects { self.finish_flow_label(post_expression) } else { save_current_flow };
        self.has_flow_effects |= save_has_flow_effects;
    }

    fn bind_initialized_variable_flow(&mut self, node: NodeId) {
        let name = if self.tree.kind(node) == k::OMITTED_EXPRESSION { 0 } else { self.tree.child(node, F::Name) };
        if name != 0 && u::is_binding_pattern(self.tree, name) {
            for child in self.tree.elements(name, F::Elements).to_vec() {
                self.bind_initialized_variable_flow(child);
            }
        } else {
            self.current_flow = self.create_flow_mutation(flow::ASSIGNMENT, self.current_flow, node);
        }
    }

    fn bind_variable_declaration_flow(&mut self, node: NodeId) {
        self.bind_each_child(node);
        let grandparent = self.tree.node(self.tree.node(node).parent).parent;
        if self.tree.child(node, F::Initializer) != 0
            || matches!(self.tree.kind(grandparent), k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT)
        {
            self.bind_initialized_variable_flow(node);
        }
    }

    fn bind_initializer(&mut self, node: NodeId) {
        if node == 0 {
            return;
        }
        let entry_flow = self.current_flow;
        self.bind(node);
        if entry_flow == UNREACHABLE_FLOW || entry_flow == self.current_flow {
            return;
        }
        let exit_flow = self.branch_label();
        self.add_antecedent(exit_flow, entry_flow);
        self.add_antecedent(exit_flow, self.current_flow);
        self.current_flow = self.finish_flow_label(exit_flow);
    }

    fn bind_optional_expression(&mut self, node: NodeId, true_target: FlowId, false_target: FlowId) {
        self.with_conditional_branches(node, true_target, false_target);
        if !u::is_optional_chain(self.tree, node) || u::is_outermost_optional_chain(self.tree, node) {
            let when_true = self.create_flow_condition(flow::TRUE_CONDITION, self.current_flow, node);
            self.add_antecedent(true_target, when_true);
            let when_false = self.create_flow_condition(flow::FALSE_CONDITION, self.current_flow, node);
            self.add_antecedent(false_target, when_false);
        }
    }

    fn bind_optional_chain_rest(&mut self, node: NodeId) {
        match self.tree.kind(node) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                self.bind_field(node, F::QuestionDotToken);
                self.bind_field(node, F::Name);
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                self.bind_field(node, F::QuestionDotToken);
                self.bind_field(node, F::ArgumentExpression);
            }
            k::CALL_EXPRESSION => {
                self.bind_field(node, F::QuestionDotToken);
                self.bind_field(node, F::TypeArguments);
                self.bind_field(node, F::Arguments);
            }
            _ => {}
        }
    }

    fn bind_optional_chain(&mut self, node: NodeId, true_target: FlowId, false_target: FlowId) {
        let pre_chain = if u::is_optional_chain_root(self.tree, node) { self.branch_label() } else { 0 };
        let expression = self.tree.child(node, F::Expression);
        self.bind_optional_expression(expression, if pre_chain != 0 { pre_chain } else { true_target }, false_target);
        if pre_chain != 0 {
            self.current_flow = self.finish_flow_label(pre_chain);
        }
        let saved_true = self.current_true_target;
        let saved_false = self.current_false_target;
        self.current_true_target = true_target;
        self.current_false_target = false_target;
        self.bind_optional_chain_rest(node);
        self.current_true_target = saved_true;
        self.current_false_target = saved_false;
        if u::is_outermost_optional_chain(self.tree, node) {
            let when_true = self.create_flow_condition(flow::TRUE_CONDITION, self.current_flow, node);
            self.add_antecedent(true_target, when_true);
            let when_false = self.create_flow_condition(flow::FALSE_CONDITION, self.current_flow, node);
            self.add_antecedent(false_target, when_false);
        }
    }

    fn bind_optional_chain_flow(&mut self, node: NodeId) {
        if is_top_level_logical_expression(self.tree, node) {
            let post_expression = self.branch_label();
            let save_current_flow = self.current_flow;
            let save_has_flow_effects = self.has_flow_effects;
            self.bind_optional_chain(node, post_expression, post_expression);
            self.current_flow = if self.has_flow_effects { self.finish_flow_label(post_expression) } else { save_current_flow };
            self.has_flow_effects |= save_has_flow_effects;
        } else {
            self.bind_optional_chain(node, self.current_true_target, self.current_false_target);
        }
    }

    fn bind_call_expression_flow(&mut self, node: NodeId) {
        let callee = self.tree.child(node, F::Expression);
        if u::is_optional_chain(self.tree, node) {
            self.bind_optional_chain_flow(node);
        } else {
            let inner = u::skip_parentheses(self.tree, callee);
            if matches!(self.tree.kind(inner), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                self.bind_field(node, F::TypeArguments);
                self.bind_field(node, F::Arguments);
                self.bind(callee);
            } else {
                self.bind_each_child(node);
                if self.tree.kind(callee) == k::SUPER_KEYWORD {
                    self.current_flow = self.create_flow_call(self.current_flow, node);
                }
            }
        }
        if self.tree.kind(callee) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.tree.child(callee, F::Name);
            if u::is_identifier(self.tree, name)
                && is_narrowable_operand(self.tree, self.tree.child(callee, F::Expression))
                && (u::text_is(self.tree.text(name), "push") || u::text_is(self.tree.text(name), "unshift"))
            {
                self.current_flow = self.create_flow_mutation(flow::ARRAY_MUTATION, self.current_flow, node);
            }
        }
    }

    // ---- what each node declares -----------------------------------------------------------

    fn set_export_context_flag(&mut self, node: NodeId) {
        let tree = &*self.tree;
        let body = if tree.kind(node) == k::SOURCE_FILE {
            node
        } else {
            let body = tree.child(node, F::Body);
            if body != 0 && tree.kind(body) == k::MODULE_BLOCK {
                body
            } else {
                0
            }
        };
        let has_export_declarations = body != 0
            && tree.elements(body, F::Statements).iter().any(|&s| matches!(tree.kind(s), k::EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT));
        let ambient = tree.flags(node) & flags::AMBIENT != 0;
        let node_flags = &mut self.tree.node_mut(node).flags;
        if ambient && !has_export_declarations {
            *node_flags |= EXPORT_CONTEXT;
        } else {
            *node_flags &= !EXPORT_CONTEXT;
        }
    }

    fn bind_module_declaration(&mut self, node: NodeId) {
        self.set_export_context_flag(node);
        if u::is_ambient_module(self.tree, node) {
            if u::has_syntactic_modifier(self.tree, node, modifier::EXPORT) {
                self.error_on_first_token(
                    node,
                    d::export_modifier_cannot_be_applied_to_ambient_modules_and_module_augmentations_since_they_are_always_visible,
                    &[],
                );
            }
            if u::is_module_augmentation_external(self.tree, node, self.is_external_module()) {
                self.declare_module_symbol(node);
            } else {
                let name = self.tree.child(node, F::Name);
                let mut pattern = None;
                if self.tree.kind(name) == k::STRING_LITERAL {
                    let text = self.tree.text(name).to_vec();
                    let star = u16::from(b'*');
                    if let Some(at) = text.iter().position(|&c| c == star) {
                        if text[at + 1..].contains(&star) {
                            self.error_on_first_token(name, d::Pattern_0_can_have_at_most_one_Asterisk_character, &[&text]);
                        } else {
                            pattern = Some((text[..at].to_vec(), text[at + 1..].to_vec()));
                        }
                    }
                }
                let symbol = self.declare_symbol_and_add_to_symbol_table(node, sf::VALUE_MODULE, sf::VALUE_MODULE_EXCLUDES);
                if let Some((prefix, suffix)) = pattern {
                    self.out.pattern_ambient_modules.push(PatternAmbientModule { prefix, suffix, symbol });
                }
            }
        } else {
            let state = self.declare_module_symbol(node);
            if state != NON_INSTANTIATED {
                let symbol = self.data(node).symbol;
                let s = self.sym_mut(symbol);
                s.const_enum_only_module = Some(
                    s.flags & (sf::FUNCTION | sf::CLASS | sf::REGULAR_ENUM) == 0
                        && state == CONST_ENUM_ONLY
                        && s.const_enum_only_module != Some(false),
                );
            }
        }
    }

    fn declare_module_symbol(&mut self, node: NodeId) -> u8 {
        let state = self.instance_state(node);
        let instantiated = state != NON_INSTANTIATED;
        self.declare_symbol_and_add_to_symbol_table(
            node,
            if instantiated { sf::VALUE_MODULE } else { sf::NAMESPACE_MODULE },
            if instantiated { sf::VALUE_MODULE_EXCLUDES } else { sf::NAMESPACE_MODULE_EXCLUDES },
        );
        state
    }

    fn bind_function_or_constructor_type(&mut self, node: NodeId) {
        let name = self.get_declaration_name(node).unwrap_or(0);
        let signature = self.create_symbol(sf::SIGNATURE, name);
        self.add_declaration_to_symbol(signature, node, sf::SIGNATURE);
        let type_name = self.atom_str("__type");
        let literal = self.create_symbol(sf::TYPE_LITERAL, type_name);
        self.add_declaration_to_symbol(literal, node, sf::TYPE_LITERAL);
        let members = self.members_of(literal);
        self.out.tables[members as usize].set(name, signature);
    }

    fn bind_anonymous_declaration(&mut self, node: NodeId, symbol_flags: u32, name: Atom) -> SymbolId {
        let symbol = self.create_symbol(symbol_flags, name);
        if symbol_flags & (sf::ENUM_MEMBER | 106500) != 0 {
            let parent = self.data(self.container).symbol;
            self.sym_mut(symbol).parent = parent;
        }
        self.add_declaration_to_symbol(symbol, node, symbol_flags);
        symbol
    }

    fn bind_anonymous(&mut self, node: NodeId, symbol_flags: u32, name: &str) {
        let name = self.atom_str(name);
        self.bind_anonymous_declaration(node, symbol_flags, name);
    }

    fn bind_block_scoped_declaration(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) {
        match self.tree.kind(self.block_scope_container) {
            k::MODULE_DECLARATION => {
                self.declare_module_member(node, symbol_flags, symbol_excludes);
                return;
            }
            k::SOURCE_FILE => {
                let is_module = if self.tree.kind(self.container) == k::SOURCE_FILE {
                    self.is_external_or_common_js_module()
                } else {
                    false
                };
                if is_module {
                    self.declare_module_member(node, symbol_flags, symbol_excludes);
                    return;
                }
            }
            _ => {}
        }
        let block = self.block_scope_container;
        if self.data(block).locals == 0 {
            self.locals_of(block);
            self.add_to_container_chain(block);
        }
        self.declare_local(block, node, symbol_flags, symbol_excludes);
    }

    fn delayed_bind_js_doc_typedef_tags(&mut self) {
        if self.delayed_type_aliases.is_empty() {
            return;
        }
        let save_container = self.container;
        let save_last_container = self.last_container;
        let save_block_scope_container = self.block_scope_container;
        let save_parent = self.parent;
        let save_current_flow = self.current_flow;
        let file = self.tree.root;
        let mut index = 0;
        // Binding a type alias can find more of them, which are bound too.
        while index < self.delayed_type_aliases.len() {
            let alias = self.delayed_type_aliases[index];
            index += 1;
            let host = self.tree.node(self.tree.node(alias).parent).parent;
            self.container = self.enclosing_container(host).unwrap_or(file);
            self.block_scope_container = self.enclosing_block_scope_container(host).unwrap_or(file);
            self.current_flow = self.start_flow(0);
            self.parent = alias;
            self.bind_field(alias, F::TypeExpression);
            let declaration_name = u::name_of_declaration(self.tree, alias);
            let kind = self.tree.kind(alias);
            let full_name = if kind == k::JS_DOC_ENUM_TAG { 0 } else { self.tree.child(alias, F::FullName) };
            let name_parent = if declaration_name != 0 { self.tree.node(declaration_name).parent } else { 0 };
            if (kind == k::JS_DOC_ENUM_TAG || full_name == 0)
                && declaration_name != 0
                && u::is_property_access_entity_name_expression(self.tree, name_parent)
            {
                if self.is_top_level_namespace_assignment(name_parent) {
                    let in_prototype = u::find_ancestor(self.tree, declaration_name, |n| {
                        self.tree.kind(n) == k::PROPERTY_ACCESS_EXPRESSION
                            && u::text_is(self.tree.text(self.tree.child(n, F::Name)), "prototype")
                    }) != 0;
                    let file_symbol = self.data(file).symbol;
                    self.bind_potentially_missing_namespaces(file_symbol, name_parent, true, in_prototype, false);
                    let old_container = self.container;
                    let expression = self.tree.child(name_parent, F::Expression);
                    self.container = match u::assignment_declaration_property_access_kind(self.tree, name_parent) {
                        assignment::EXPORTS_PROPERTY | assignment::MODULE_EXPORTS => {
                            if self.is_external_or_common_js_module() {
                                file
                            } else {
                                0
                            }
                        }
                        assignment::THIS_PROPERTY => expression,
                        assignment::PROTOTYPE_PROPERTY => self.tree.child(expression, F::Name),
                        assignment::PROPERTY => {
                            if self.is_exports_or_module_exports_or_alias(file, expression) {
                                file
                            } else if self.tree.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION {
                                self.tree.child(expression, F::Name)
                            } else {
                                expression
                            }
                        }
                        _ => 0,
                    };
                    if self.container != 0 {
                        self.declare_module_member(alias, sf::TYPE_ALIAS, sf::TYPE_ALIAS_EXCLUDES);
                    }
                    self.container = old_container;
                }
            } else if kind == k::JS_DOC_ENUM_TAG || full_name == 0 || self.tree.kind(full_name) == k::IDENTIFIER {
                self.parent = self.tree.node(alias).parent;
                self.bind_block_scoped_declaration(alias, sf::TYPE_ALIAS, sf::TYPE_ALIAS_EXCLUDES);
            } else {
                self.bind(full_name);
            }
        }
        self.container = save_container;
        self.last_container = save_last_container;
        self.block_scope_container = save_block_scope_container;
        self.parent = save_parent;
        self.current_flow = save_current_flow;
    }

    fn enclosing_container(&self, node: NodeId) -> Option<NodeId> {
        let tree = &*self.tree;
        Some(u::find_ancestor(tree, tree.node(node).parent, |n| container_flags_of(tree, n) & cf::IS_CONTAINER != 0))
            .filter(|&n| n != 0)
    }

    fn enclosing_block_scope_container(&self, node: NodeId) -> Option<NodeId> {
        let tree = &*self.tree;
        Some(u::find_ancestor(tree, tree.node(node).parent, |n| u::is_block_scope(tree, n, tree.node(n).parent)))
            .filter(|&n| n != 0)
    }

    fn bind_js_doc_imports(&mut self) {
        if self.js_doc_imports.is_empty() {
            return;
        }
        let save_container = self.container;
        let save_last_container = self.last_container;
        let save_block_scope_container = self.block_scope_container;
        let save_parent = self.parent;
        let save_current_flow = self.current_flow;
        let file = self.tree.root;
        let mut index = 0;
        while index < self.js_doc_imports.len() {
            let tag = self.js_doc_imports[index];
            index += 1;
            let host = u::js_doc_host(self.tree, tag);
            let container = if host != 0 { self.enclosing_container(host) } else { None };
            let block = if host != 0 { self.enclosing_block_scope_container(host) } else { None };
            self.container = container.unwrap_or(file);
            self.block_scope_container = block.unwrap_or(file);
            self.current_flow = self.start_flow(0);
            self.parent = tag;
            self.bind_field(tag, F::ImportClause);
        }
        self.container = save_container;
        self.last_container = save_last_container;
        self.block_scope_container = save_block_scope_container;
        self.parent = save_parent;
        self.current_flow = save_current_flow;
    }

    fn class_symbol_is_in_the_way(&self, node: NodeId) -> bool {
        u::containing_class(self.tree, node) != 0
    }

    fn check_contextual_identifier(&mut self, node: NodeId) {
        let tree = &*self.tree;
        if !tree.parse_diagnostics.is_empty()
            || tree.flags(node) & (flags::AMBIENT | flags::JSDOC) != 0
            || u::is_identifier_name(tree, node)
        {
            return;
        }
        let Some(keyword) = u::identifier_to_keyword_kind(tree, node) else { return };
        if self.in_strict_mode && (k::IMPLEMENTS_KEYWORD..=k::YIELD_KEYWORD).contains(&keyword) {
            let message = if self.class_symbol_is_in_the_way(node) {
                d::Identifier_expected_0_is_a_reserved_word_in_strict_mode_Class_definitions_are_automatically_in_strict_mode
            } else if self.is_external_module() {
                d::Identifier_expected_0_is_a_reserved_word_in_strict_mode_Modules_are_automatically_in_strict_mode
            } else {
                d::Identifier_expected_0_is_a_reserved_word_in_strict_mode
            };
            let name = self.name_to_string(node);
            self.report_on_node(node, message, &[&name]);
        } else if keyword == k::AWAIT_KEYWORD {
            if self.is_external_module() && self.is_in_top_level_context(node) {
                let name = self.name_to_string(node);
                self.report_on_node(node, d::Identifier_expected_0_is_a_reserved_word_at_the_top_level_of_a_module, &[&name]);
            } else if self.tree.flags(node) & flags::AWAIT_CONTEXT != 0 {
                let name = self.name_to_string(node);
                self.report_on_node(node, d::Identifier_expected_0_is_a_reserved_word_that_cannot_be_used_here, &[&name]);
            }
        } else if keyword == k::YIELD_KEYWORD && self.tree.flags(node) & flags::YIELD_CONTEXT != 0 {
            let name = self.name_to_string(node);
            self.report_on_node(node, d::Identifier_expected_0_is_a_reserved_word_that_cannot_be_used_here, &[&name]);
        }
    }

    fn is_in_top_level_context(&self, mut node: NodeId) -> bool {
        let tree = &*self.tree;
        let parent = tree.node(node).parent;
        if u::is_identifier(tree, node)
            && matches!(tree.kind(parent), k::CLASS_DECLARATION | k::FUNCTION_DECLARATION)
            && tree.child(parent, F::Name) == node
        {
            node = parent;
        }
        tree.kind(u::this_container(tree, node, true, false)) == k::SOURCE_FILE
    }

    fn check_private_identifier(&mut self, node: NodeId) {
        if u::text_is(self.tree.text(node), "#constructor") && self.tree.parse_diagnostics.is_empty() {
            let name = self.name_to_string(node);
            self.report_on_node(node, d::constructor_is_a_reserved_word, &[&name]);
        }
    }

    fn check_strict_mode_eval_or_arguments(&mut self, context: NodeId, name: NodeId) {
        if name == 0 || !u::is_identifier(self.tree, name) {
            return;
        }
        let text = self.tree.text(name);
        if !u::text_is(text, "eval") && !u::text_is(text, "arguments") {
            return;
        }
        let text = text.to_vec();
        let message = if u::containing_class(self.tree, context) != 0 {
            d::Code_contained_in_a_class_is_evaluated_in_JavaScript_s_strict_mode_which_does_not_allow_this_use_of_0_For_more_information_see_https_Colon_Slash_Slashdeveloper_mozilla_org_Slashen_US_Slashdocs_SlashWeb_SlashJavaScript_SlashReference_SlashStrict_mode
        } else if self.is_external_module() {
            d::Invalid_use_of_0_Modules_are_automatically_in_strict_mode
        } else {
            d::Invalid_use_of_0_in_strict_mode
        };
        self.report_on_node(name, message, &[&text]);
    }

    fn check_strict_mode_function_name(&mut self, node: NodeId) {
        if self.in_strict_mode && self.tree.flags(node) & flags::AMBIENT == 0 {
            self.check_strict_mode_eval_or_arguments(node, self.tree.child(node, F::Name));
        }
    }

    fn check_strict_mode_function_declaration(&mut self, node: NodeId) {
        if self.options.target >= 2 {
            return;
        }
        let block = self.block_scope_container;
        if matches!(self.tree.kind(block), k::SOURCE_FILE | k::MODULE_DECLARATION)
            || u::is_function_like_or_class_static_block(self.tree, block)
        {
            return;
        }
        let message = if u::containing_class(self.tree, node) != 0 {
            d::Function_declarations_are_not_allowed_inside_blocks_in_strict_mode_when_targeting_ES5_Class_definitions_are_automatically_in_strict_mode
        } else if self.is_external_module() {
            d::Function_declarations_are_not_allowed_inside_blocks_in_strict_mode_when_targeting_ES5_Modules_are_automatically_in_strict_mode
        } else {
            d::Function_declarations_are_not_allowed_inside_blocks_in_strict_mode_when_targeting_ES5
        };
        self.report_on_node(node, message, &[]);
    }

    fn update_strict_mode_statement_list(&mut self, node: NodeId) {
        if self.in_strict_mode {
            return;
        }
        for &statement in self.tree.elements(node, F::Statements) {
            if !u::is_prologue_directive(self.tree, statement) {
                return;
            }
            let expression = self.tree.child(statement, F::Expression);
            let text = u::source_text_of_node(self.tree, self.text, expression);
            if u::text_is(text, "\"use strict\"") || u::text_is(text, "'use strict'") {
                self.in_strict_mode = true;
                return;
            }
        }
    }

    fn bind_worker(&mut self, node: NodeId) {
        let kind = self.tree.kind(node);
        match kind {
            k::IDENTIFIER | k::THIS_KEYWORD => {
                if kind == k::IDENTIFIER && self.tree.flags(node) & flags::IDENTIFIER_IS_IN_JSDOC_NAMESPACE != 0 {
                    let tree = &*self.tree;
                    let alias = u::find_ancestor(tree, tree.node(node).parent, |n| u::is_js_doc_type_alias(tree, n));
                    if alias != 0 {
                        self.bind_block_scoped_declaration(alias, sf::TYPE_ALIAS, sf::TYPE_ALIAS_EXCLUDES);
                    }
                    return;
                }
                if self.current_flow != 0
                    && (u::is_expression(self.tree, node) || self.tree.kind(self.parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT)
                {
                    self.data_mut(node).flow_node = self.current_flow;
                }
                self.check_contextual_identifier(node);
            }
            k::QUALIFIED_NAME => {
                if self.current_flow != 0 && u::is_part_of_type_query(self.tree, node) {
                    self.data_mut(node).flow_node = self.current_flow;
                }
            }
            k::META_PROPERTY | k::SUPER_KEYWORD => self.data_mut(node).flow_node = self.current_flow,
            k::PRIVATE_IDENTIFIER => self.check_private_identifier(node),
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if self.current_flow != 0 && is_narrowable_reference(self.tree, node) {
                    self.data_mut(node).flow_node = self.current_flow;
                }
                if self.is_special_property_declaration(node) {
                    self.bind_special_property_declaration(node);
                }
                if u::is_in_js_file(self.tree, node)
                    && self.out.common_js_module_indicator != 0
                    && u::is_module_exports_access_expression(self.tree, node)
                {
                    let module = self.atom_str("module");
                    if self.lookup_symbol_for_name(self.block_scope_container, module) == 0 {
                        let locals = self.locals_of(self.tree.root);
                        let expression = self.tree.child(node, F::Expression);
                        self.declare(
                            locals,
                            0,
                            expression,
                            sf::FUNCTION_SCOPED_VARIABLE | sf::MODULE_EXPORTS,
                            sf::FUNCTION_SCOPED_VARIABLE_EXCLUDES,
                        );
                    }
                }
            }
            k::BINARY_EXPRESSION => {
                match u::assignment_declaration_kind(self.tree, node) {
                    assignment::EXPORTS_PROPERTY => self.bind_exports_property_assignment(node),
                    assignment::MODULE_EXPORTS => self.bind_module_exports_assignment(node),
                    assignment::PROTOTYPE_PROPERTY => {
                        let left = self.tree.child(node, F::Left);
                        self.bind_prototype_property_assignment(left);
                    }
                    assignment::PROTOTYPE => self.bind_prototype_assignment(node),
                    assignment::THIS_PROPERTY => self.bind_this_property_assignment(node),
                    assignment::PROPERTY => {
                        let expression = self.tree.child(self.tree.child(node, F::Left), F::Expression);
                        let mut on_this = false;
                        if u::is_in_js_file(self.tree, node) && u::is_identifier(self.tree, expression) {
                            let name = self.tree.node(expression).text;
                            let symbol = self.lookup_symbol_for_name(self.block_scope_container, name);
                            if symbol != 0 {
                                let declaration = self.sym(symbol).value_declaration;
                                on_this = declaration != 0
                                    && self.tree.kind(declaration) == k::VARIABLE_DECLARATION
                                    && {
                                        let initializer = self.tree.child(declaration, F::Initializer);
                                        initializer != 0 && self.tree.kind(initializer) == k::THIS_KEYWORD
                                    };
                            }
                        }
                        if on_this {
                            self.bind_this_property_assignment(node);
                        } else {
                            self.bind_special_property_assignment(node);
                        }
                    }
                    _ => {}
                }
                if self.in_strict_mode
                    && u::is_left_hand_side_expression(self.tree, self.tree.child(node, F::Left))
                    && u::is_assignment_operator(u::binary_operator(self.tree, node))
                {
                    self.check_strict_mode_eval_or_arguments(node, self.tree.child(node, F::Left));
                }
            }
            k::CATCH_CLAUSE => {
                let declaration = self.tree.child(node, F::VariableDeclaration);
                if self.in_strict_mode && declaration != 0 {
                    self.check_strict_mode_eval_or_arguments(node, self.tree.child(declaration, F::Name));
                }
            }
            k::DELETE_EXPRESSION => {
                let expression = self.tree.child(node, F::Expression);
                if self.in_strict_mode && u::is_identifier(self.tree, expression) {
                    self.report_on_node(expression, d::delete_cannot_be_called_on_an_identifier_in_strict_mode, &[]);
                }
            }
            k::POSTFIX_UNARY_EXPRESSION => {
                if self.in_strict_mode {
                    self.check_strict_mode_eval_or_arguments(node, self.tree.child(node, F::Operand));
                }
            }
            k::PREFIX_UNARY_EXPRESSION => {
                if self.in_strict_mode && matches!(self.tree.node(node).aux as u16, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
                    self.check_strict_mode_eval_or_arguments(node, self.tree.child(node, F::Operand));
                }
            }
            k::WITH_STATEMENT => {
                if self.in_strict_mode {
                    self.error_on_first_token(node, d::with_statements_are_not_allowed_in_strict_mode, &[]);
                }
            }
            k::LABELED_STATEMENT => {
                let statement = self.tree.child(node, F::Statement);
                if self.in_strict_mode && self.options.target >= 2 {
                    let statement_kind = self.tree.kind(statement);
                    if u::is_declaration_statement_kind(statement_kind) || statement_kind == k::VARIABLE_STATEMENT {
                        self.error_on_first_token(self.tree.child(node, F::Label), d::A_label_is_not_allowed_here, &[]);
                    }
                }
            }
            k::THIS_TYPE => self.seen_this_keyword = true,
            k::TYPE_PARAMETER => self.bind_type_parameter(node),
            k::PARAMETER => self.bind_parameter(node),
            k::VARIABLE_DECLARATION => self.bind_variable_declaration_or_binding_element(node),
            k::BINDING_ELEMENT => {
                self.data_mut(node).flow_node = self.current_flow;
                self.bind_variable_declaration_or_binding_element(node);
            }
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => {
                let is_auto_accessor =
                    kind == k::PROPERTY_DECLARATION && u::has_syntactic_modifier(self.tree, node, modifier::ACCESSOR);
                let includes = if is_auto_accessor { sf::GET_ACCESSOR | sf::SET_ACCESSOR } else { sf::PROPERTY };
                let excludes = if is_auto_accessor { sf::ACCESSOR_EXCLUDES } else { sf::PROPERTY_EXCLUDES };
                let optional = self.optional_flag(node);
                self.bind_property_or_method_or_accessor(node, includes | optional, excludes);
            }
            k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                self.bind_property_or_method_or_accessor(node, sf::PROPERTY, sf::PROPERTY_EXCLUDES)
            }
            k::ENUM_MEMBER => self.bind_property_or_method_or_accessor(node, sf::ENUM_MEMBER, sf::ENUM_MEMBER_EXCLUDES),
            k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE => {
                self.declare_symbol_and_add_to_symbol_table(node, sf::SIGNATURE, sf::NONE);
            }
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                let optional = self.optional_flag(node);
                let excludes = if u::is_object_literal_method(self.tree, node) { sf::PROPERTY_EXCLUDES } else { sf::METHOD_EXCLUDES };
                self.bind_property_or_method_or_accessor(node, sf::METHOD | optional, excludes);
            }
            k::FUNCTION_DECLARATION => self.bind_function_declaration(node),
            k::CONSTRUCTOR => {
                self.declare_symbol_and_add_to_symbol_table(node, sf::CONSTRUCTOR, sf::NONE);
            }
            k::GET_ACCESSOR => self.bind_property_or_method_or_accessor(node, sf::GET_ACCESSOR, sf::GET_ACCESSOR_EXCLUDES),
            k::SET_ACCESSOR => self.bind_property_or_method_or_accessor(node, sf::SET_ACCESSOR, sf::SET_ACCESSOR_EXCLUDES),
            k::FUNCTION_TYPE | k::JS_DOC_FUNCTION_TYPE | k::JS_DOC_SIGNATURE | k::CONSTRUCTOR_TYPE => {
                self.bind_function_or_constructor_type(node)
            }
            k::TYPE_LITERAL | k::JS_DOC_TYPE_LITERAL | k::MAPPED_TYPE => self.bind_anonymous(node, sf::TYPE_LITERAL, "__type"),
            k::JS_DOC_CLASS_TAG => {
                self.bind_each_child(node);
                let host = u::host_signature_from_js_doc(self.tree, node);
                if host != 0 && self.tree.kind(host) != k::METHOD_DECLARATION {
                    let symbol = self.data(host).symbol;
                    if symbol != 0 {
                        self.add_declaration_to_symbol(symbol, host, sf::CLASS);
                    }
                }
            }
            k::OBJECT_LITERAL_EXPRESSION => self.bind_anonymous(node, sf::OBJECT_LITERAL, "__object"),
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => self.bind_function_expression(node),
            k::CALL_EXPRESSION => {
                match u::assignment_declaration_kind(self.tree, node) {
                    assignment::OBJECT_DEFINE_PROPERTY_VALUE => return self.bind_object_define_property_assignment(node),
                    assignment::OBJECT_DEFINE_PROPERTY_EXPORTS => return self.bind_object_define_property_export(node),
                    assignment::OBJECT_DEFINE_PROTOTYPE_PROPERTY => return self.bind_object_define_prototype_property(node),
                    _ => {}
                }
                if u::is_in_js_file(self.tree, node) {
                    self.bind_call_expression(node);
                }
            }
            k::CLASS_EXPRESSION | k::CLASS_DECLARATION => {
                self.in_strict_mode = true;
                self.bind_class_like_declaration(node);
            }
            k::INTERFACE_DECLARATION => self.bind_block_scoped_declaration(node, sf::INTERFACE, sf::INTERFACE_EXCLUDES),
            k::TYPE_ALIAS_DECLARATION => self.bind_block_scoped_declaration(node, sf::TYPE_ALIAS, sf::TYPE_ALIAS_EXCLUDES),
            k::ENUM_DECLARATION => {
                if u::is_enum_const(self.tree, node) {
                    self.bind_block_scoped_declaration(node, sf::CONST_ENUM, sf::CONST_ENUM_EXCLUDES);
                } else {
                    self.bind_block_scoped_declaration(node, sf::REGULAR_ENUM, sf::REGULAR_ENUM_EXCLUDES);
                }
            }
            k::MODULE_DECLARATION => self.bind_module_declaration(node),
            k::JSX_ATTRIBUTES => self.bind_anonymous(node, sf::OBJECT_LITERAL, "__jsxAttributes"),
            k::JSX_ATTRIBUTE => {
                self.declare_symbol_and_add_to_symbol_table(node, sf::PROPERTY, sf::PROPERTY_EXCLUDES);
            }
            k::IMPORT_EQUALS_DECLARATION | k::NAMESPACE_IMPORT | k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => {
                self.declare_symbol_and_add_to_symbol_table(node, sf::ALIAS, sf::ALIAS_EXCLUDES);
            }
            k::NAMESPACE_EXPORT_DECLARATION => self.bind_namespace_export_declaration(node),
            k::IMPORT_CLAUSE => {
                if self.tree.child(node, F::Name) != 0 {
                    self.declare_symbol_and_add_to_symbol_table(node, sf::ALIAS, sf::ALIAS_EXCLUDES);
                }
            }
            k::EXPORT_DECLARATION => self.bind_export_declaration(node),
            k::EXPORT_ASSIGNMENT => self.bind_export_assignment(node),
            k::SOURCE_FILE => {
                self.update_strict_mode_statement_list(node);
                self.bind_source_file_if_external_module();
            }
            k::BLOCK => {
                if u::is_function_like_or_class_static_block(self.tree, self.tree.node(node).parent) {
                    self.update_strict_mode_statement_list(node);
                }
            }
            k::MODULE_BLOCK => self.update_strict_mode_statement_list(node),
            k::JS_DOC_PARAMETER_TAG => {
                let parent_kind = self.tree.kind(self.tree.node(node).parent);
                if parent_kind == k::JS_DOC_SIGNATURE {
                    self.bind_parameter(node);
                } else if parent_kind == k::JS_DOC_TYPE_LITERAL {
                    self.bind_js_doc_property_tag(node);
                }
            }
            k::JS_DOC_PROPERTY_TAG => self.bind_js_doc_property_tag(node),
            k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG => self.delayed_type_aliases.push(node),
            k::JS_DOC_OVERLOAD_TAG => self.bind_field(node, F::TypeExpression),
            k::JS_DOC_IMPORT_TAG => self.js_doc_imports.push(node),
            _ => {}
        }
    }

    fn optional_flag(&self, node: NodeId) -> u32 {
        if self.tree.child(node, F::QuestionToken) != 0 {
            sf::OPTIONAL
        } else {
            0
        }
    }

    fn bind_js_doc_property_tag(&mut self, node: NodeId) {
        let expression = self.tree.child(node, F::TypeExpression);
        let optional_type = expression != 0 && {
            let ty = self.tree.child(expression, F::Type);
            ty != 0 && self.tree.kind(ty) == k::JS_DOC_OPTIONAL_TYPE
        };
        let flags = if self.tree.node(node).bits & bits::BRACKETED != 0 || optional_type {
            sf::PROPERTY | sf::OPTIONAL
        } else {
            sf::PROPERTY
        };
        self.declare_symbol_and_add_to_symbol_table(node, flags, sf::PROPERTY_EXCLUDES);
    }

    fn bind_source_file_if_external_module(&mut self) {
        let file = self.tree.root;
        self.set_export_context_flag(file);
        if self.is_external_module() {
            self.bind_source_file_as_external_module();
        }
    }

    fn bind_source_file_as_external_module(&mut self) {
        const EXTENSIONS: [&str; 12] =
            [".d.ts", ".d.mts", ".d.cts", ".mjs", ".mts", ".cjs", ".cts", ".ts", ".js", ".tsx", ".jsx", ".json"];
        let stem = EXTENSIONS.iter().find_map(|e| self.file_name.strip_suffix(e)).unwrap_or(self.file_name);
        let name = format!("\"{stem}\"");
        self.bind_anonymous(self.tree.root, sf::VALUE_MODULE, &name);
    }

    fn bind_export_assignment(&mut self, node: NodeId) {
        let container_symbol = self.data(self.container).symbol;
        let export_equals = self.tree.node(node).bits & bits::EXPORT_EQUALS != 0;
        if container_symbol == 0 || self.sym(container_symbol).exports == 0 {
            let name = self.get_declaration_name(node).unwrap_or(0);
            self.bind_anonymous_declaration(node, sf::VALUE, name);
        } else {
            let flags = if self.export_assignment_is_alias(node) { sf::ALIAS } else { sf::PROPERTY };
            let symbol = self.declare_export(container_symbol, node, flags, sf::ALL);
            if export_equals {
                self.set_value_declaration(symbol, node);
            }
        }
    }

    fn export_assignment_is_alias(&self, node: NodeId) -> bool {
        let field = if self.tree.kind(node) == k::EXPORT_ASSIGNMENT { F::Expression } else { F::Right };
        let e = self.tree.child(node, field);
        u::is_entity_name_expression(self.tree, e) || self.tree.kind(e) == k::CLASS_EXPRESSION
    }

    fn bind_namespace_export_declaration(&mut self, node: NodeId) {
        if !self.tree.elements(node, F::Modifiers).is_empty() {
            self.report_on_node(node, d::Modifiers_cannot_appear_here, &[]);
        }
        let parent = self.tree.node(node).parent;
        let message = if self.tree.kind(parent) != k::SOURCE_FILE {
            Some(d::Global_module_exports_may_only_appear_at_top_level)
        } else if !self.is_external_module() {
            Some(d::Global_module_exports_may_only_appear_in_module_files)
        } else if !self.tree.is_declaration_file {
            Some(d::Global_module_exports_may_only_appear_in_declaration_files)
        } else {
            None
        };
        match message {
            Some(message) => self.report_on_node(node, message, &[]),
            None => {
                let file_symbol = self.data(self.tree.root).symbol;
                if self.sym(file_symbol).global_exports == 0 {
                    let table = self.create_table();
                    self.sym_mut(file_symbol).global_exports = table;
                }
                let table = self.sym(file_symbol).global_exports;
                self.declare(table, file_symbol, node, sf::ALIAS, sf::ALIAS_EXCLUDES);
            }
        }
    }

    fn bind_export_declaration(&mut self, node: NodeId) {
        let container_symbol = self.data(self.container).symbol;
        let clause = self.tree.child(node, F::ExportClause);
        if container_symbol == 0 || self.sym(container_symbol).exports == 0 {
            let name = self.get_declaration_name(node).unwrap_or(0);
            self.bind_anonymous_declaration(node, sf::EXPORT_STAR, name);
        } else if clause == 0 {
            self.declare_export(container_symbol, node, sf::EXPORT_STAR, sf::NONE);
        } else if self.tree.kind(clause) == k::NAMESPACE_EXPORT {
            self.declare_export(container_symbol, clause, sf::ALIAS, sf::ALIAS_EXCLUDES);
        }
    }

    fn set_common_js_module_indicator(&mut self, node: NodeId) -> bool {
        let external = self.tree.external_module_indicator;
        if external != 0 && external != FORCED_MODULE {
            return false;
        }
        if self.out.common_js_module_indicator == 0 {
            self.out.common_js_module_indicator = node;
            if external == 0 {
                self.bind_source_file_as_external_module();
            }
        }
        true
    }

    /// The symbol that holds what `Object.defineProperty(exports.a, ...)` or `exports.a.b = ...`
    /// adds, after marking the namespaces on the way.
    fn namespaces_of_export(&mut self, entity: NodeId) -> SymbolId {
        self.for_each_identifier_in_entity_name(entity, 0, &mut |binder, id, symbol, _| {
            if symbol != 0 {
                binder.add_declaration_to_symbol(symbol, id, sf::MODULE | sf::ASSIGNMENT);
            }
            symbol
        })
    }

    fn bind_object_define_property_export(&mut self, node: NodeId) {
        if !self.set_common_js_module_indicator(node) {
            return;
        }
        let first = self.tree.elements(node, F::Arguments)[0];
        let symbol = self.namespaces_of_export(first);
        if symbol != 0 {
            self.declare_export(symbol, node, sf::PROPERTY | sf::EXPORT_VALUE, sf::NONE);
        }
    }

    fn bind_exports_property_assignment(&mut self, node: NodeId) {
        if !self.set_common_js_module_indicator(node) {
            return;
        }
        let left = self.tree.child(node, F::Left);
        let target = self.tree.child(left, F::Expression);
        let symbol = self.namespaces_of_export(target);
        if symbol != 0 {
            let right = self.tree.child(node, F::Right);
            let is_alias = (u::is_entity_name_expression(self.tree, right) || self.tree.kind(right) == k::CLASS_EXPRESSION)
                && (u::is_exports_identifier(self.tree, target) || u::is_module_exports_access_expression(self.tree, target));
            let flags = if is_alias { sf::ALIAS } else { sf::PROPERTY | sf::EXPORT_VALUE };
            self.declare_export(symbol, left, flags, sf::NONE);
        }
    }

    fn bind_module_exports_assignment(&mut self, node: NodeId) {
        if !self.set_common_js_module_indicator(node) {
            return;
        }
        let file = self.tree.root;
        let assigned = u::right_most_assigned_expression(self.tree, self.tree.child(node, F::Right));
        let is_object = self.tree.kind(assigned) == k::OBJECT_LITERAL_EXPRESSION;
        let empty_object = is_object && self.tree.elements(assigned, F::Properties).is_empty();
        if empty_object || (self.container == file && self.is_exports_or_module_exports_or_alias(file, assigned)) {
            return;
        }
        let file_symbol = self.data(file).symbol;
        if is_object {
            let properties = self.tree.elements(assigned, F::Properties).to_vec();
            if properties.iter().all(|&p| self.tree.kind(p) == k::SHORTHAND_PROPERTY_ASSIGNMENT) {
                for property in properties {
                    self.declare_export(file_symbol, property, sf::ALIAS | sf::ASSIGNMENT, sf::NONE);
                }
                return;
            }
        }
        let flags = if self.export_assignment_is_alias(node) {
            sf::ALIAS
        } else {
            sf::PROPERTY | sf::EXPORT_VALUE | sf::VALUE_MODULE
        };
        let symbol = self.declare_export(file_symbol, node, flags | sf::ASSIGNMENT, sf::NONE);
        self.set_value_declaration(symbol, node);
    }

    fn bind_this_property_assignment(&mut self, node: NodeId) {
        let tree = &*self.tree;
        let target = if u::is_binary(tree, node) { tree.child(node, F::Left) } else { node };
        if tree.kind(target) == k::PROPERTY_ACCESS_EXPRESSION && tree.kind(tree.child(target, F::Name)) == k::PRIVATE_IDENTIFIER {
            return;
        }
        let this_container = u::this_container(tree, node, false, false);
        match tree.kind(this_container) {
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                let mut constructor = self.data(this_container).symbol;
                let parent = tree.node(this_container).parent;
                if u::is_binary(tree, parent) && u::binary_operator(tree, parent) == k::EQUALS_TOKEN {
                    let left = tree.child(parent, F::Left);
                    if u::is_bindable_static_access_expression(tree, left, false)
                        && u::is_prototype_access(tree, tree.child(left, F::Expression))
                    {
                        let owner = tree.child(tree.child(left, F::Expression), F::Expression);
                        constructor = self.lookup_symbol_for_property_access(owner, self.this_parent_container);
                    }
                }
                if constructor != 0 && self.sym(constructor).value_declaration != 0 {
                    let members = self.members_of(constructor);
                    if u::has_dynamic_name(self.tree, node) {
                        self.bind_dynamically_named_this_property_assignment(node, constructor, members);
                    } else {
                        self.declare(members, constructor, node, sf::PROPERTY | sf::ASSIGNMENT, sf::NONE & !sf::PROPERTY);
                    }
                    let declaration = self.sym(constructor).value_declaration;
                    self.add_declaration_to_symbol(constructor, declaration, sf::CLASS);
                }
            }
            k::CONSTRUCTOR
            | k::PROPERTY_DECLARATION
            | k::METHOD_DECLARATION
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::CLASS_STATIC_BLOCK_DECLARATION => {
                let class = tree.node(this_container).parent;
                let is_static = u::is_static(tree, this_container);
                let class_symbol = self.data(class).symbol;
                if class_symbol == 0 {
                    return;
                }
                let table = if is_static { self.exports_of(class_symbol) } else { self.members_of(class_symbol) };
                if u::has_dynamic_name(self.tree, node) {
                    self.bind_dynamically_named_this_property_assignment(node, class_symbol, table);
                } else {
                    self.declare_symbol(table, class_symbol, node, sf::PROPERTY | sf::ASSIGNMENT, sf::NONE, true, false);
                }
            }
            k::SOURCE_FILE => {
                if u::has_dynamic_name(tree, node) {
                } else if self.out.common_js_module_indicator != 0 {
                    let file_symbol = self.data(this_container).symbol;
                    self.declare_export(file_symbol, node, sf::PROPERTY | sf::EXPORT_VALUE, sf::NONE);
                } else {
                    self.declare_symbol_and_add_to_symbol_table(
                        node,
                        sf::FUNCTION_SCOPED_VARIABLE,
                        sf::FUNCTION_SCOPED_VARIABLE_EXCLUDES,
                    );
                }
            }
            _ => {}
        }
    }

    fn bind_dynamically_named_this_property_assignment(&mut self, node: NodeId, symbol: SymbolId, table: TableId) {
        self.declare_symbol(table, symbol, node, sf::PROPERTY, sf::NONE, true, true);
        self.add_late_bound_assignment_declaration(node, symbol);
    }

    fn add_late_bound_assignment_declaration(&mut self, node: NodeId, symbol: SymbolId) {
        if symbol != 0 {
            let members = &mut self.sym_mut(symbol).assignment_declaration_members;
            if !members.contains(&node) {
                members.push(node);
            }
        }
    }

    fn is_special_property_declaration(&self, expr: NodeId) -> bool {
        let tree = &*self.tree;
        let parent = tree.node(expr).parent;
        u::is_in_js_file(tree, expr)
            && parent != 0
            && tree.kind(parent) == k::EXPRESSION_STATEMENT
            && (tree.kind(expr) != k::ELEMENT_ACCESS_EXPRESSION || u::is_literal_like_element_access(tree, expr))
            && u::js_doc_type_tag(tree, parent) != 0
    }

    fn bind_special_property_declaration(&mut self, node: NodeId) {
        let tree = &*self.tree;
        let expression = tree.child(node, F::Expression);
        if tree.kind(expression) == k::THIS_KEYWORD {
            self.bind_this_property_assignment(node);
        } else if u::is_bindable_static_access_expression(tree, node, false)
            && tree.kind(tree.node(tree.node(node).parent).parent) == k::SOURCE_FILE
        {
            if u::is_prototype_access(tree, expression) {
                self.bind_prototype_property_assignment(node);
            } else {
                self.bind_static_property_assignment(node);
            }
        }
    }

    fn bind_prototype_assignment(&mut self, node: NodeId) {
        let left = self.tree.child(node, F::Left);
        let expression = self.tree.child(left, F::Expression);
        self.bind_property_assignment(expression, left, false, true);
    }

    fn bind_object_define_prototype_property(&mut self, node: NodeId) {
        let first = self.tree.elements(node, F::Arguments)[0];
        let namespace = self.lookup_symbol_for_property_access(self.tree.child(first, F::Expression), self.container);
        if namespace != 0 && self.sym(namespace).value_declaration != 0 {
            let declaration = self.sym(namespace).value_declaration;
            self.add_declaration_to_symbol(namespace, declaration, sf::CLASS);
        }
        self.bind_potentially_new_expando_member_to_namespace(node, namespace, true);
    }

    fn bind_prototype_property_assignment(&mut self, lhs: NodeId) {
        let class_prototype = self.tree.child(lhs, F::Expression);
        let constructor = self.tree.child(class_prototype, F::Expression);
        self.bind_property_assignment(constructor, lhs, true, true);
    }

    fn bind_object_define_property_assignment(&mut self, node: NodeId) {
        let first = self.tree.elements(node, F::Arguments)[0];
        let namespace = self.lookup_symbol_for_property_access(first, self.container);
        let grandparent = self.tree.node(self.tree.node(node).parent).parent;
        let is_top_level = self.tree.kind(grandparent) == k::SOURCE_FILE;
        let namespace = self.bind_potentially_missing_namespaces(namespace, first, is_top_level, false, false);
        self.bind_potentially_new_expando_member_to_namespace(node, namespace, false);
    }

    fn bind_special_property_assignment(&mut self, node: NodeId) {
        let left = self.tree.child(node, F::Left);
        let target = self.tree.child(left, F::Expression);
        let mut parent_symbol = self.lookup_symbol_for_property_access(target, self.block_scope_container);
        if parent_symbol == 0 {
            parent_symbol = self.lookup_symbol_for_property_access(target, self.container);
        }
        if !u::is_in_js_file(self.tree, node) && !self.is_function_symbol(parent_symbol) {
            return;
        }
        let mut root = left;
        while u::is_access_expression(self.tree, root) {
            root = self.tree.child(root, F::Expression);
        }
        if u::is_identifier(self.tree, root) {
            let name = self.tree.node(root).text;
            let symbol = self.lookup_symbol_for_name(self.container, name);
            if symbol != 0 && self.sym(symbol).flags & sf::ALIAS != 0 {
                return;
            }
        }
        let file = self.tree.root;
        if u::is_identifier(self.tree, target)
            && self.container == file
            && self.is_exports_or_module_exports_or_alias(file, target)
        {
            self.bind_exports_property_assignment(node);
        } else if u::has_dynamic_name(self.tree, node) {
            self.bind_anonymous(node, sf::PROPERTY | sf::ASSIGNMENT, "__computed");
            let is_top_level = self.is_top_level_namespace_assignment(left);
            let symbol = self.bind_potentially_missing_namespaces(parent_symbol, target, is_top_level, false, false);
            self.add_late_bound_assignment_declaration(node, symbol);
        } else {
            self.bind_static_property_assignment(left);
        }
    }

    fn is_function_symbol(&self, symbol: SymbolId) -> bool {
        if symbol == 0 {
            return false;
        }
        let declaration = self.sym(symbol).value_declaration;
        if declaration == 0 {
            return false;
        }
        match self.tree.kind(declaration) {
            k::FUNCTION_DECLARATION => true,
            k::VARIABLE_DECLARATION => {
                let initializer = self.tree.child(declaration, F::Initializer);
                u::is_function_like(self.tree, initializer)
            }
            _ => false,
        }
    }

    fn bind_static_property_assignment(&mut self, node: NodeId) {
        let expression = self.tree.child(node, F::Expression);
        self.bind_property_assignment(expression, node, false, false);
    }

    fn bind_potentially_missing_namespaces(
        &mut self,
        mut namespace: SymbolId,
        entity: NodeId,
        is_top_level: bool,
        is_prototype_property: bool,
        container_is_class: bool,
    ) -> SymbolId {
        if namespace != 0 && self.sym(namespace).flags & sf::ALIAS != 0 {
            return namespace;
        }
        if is_top_level && !is_prototype_property {
            let includes = sf::MODULE | sf::ASSIGNMENT;
            let excludes = sf::VALUE_MODULE_EXCLUDES & !sf::ASSIGNMENT;
            namespace = self.for_each_identifier_in_entity_name(entity, namespace, &mut |binder, id, symbol, parent| {
                if symbol != 0 {
                    binder.add_declaration_to_symbol(symbol, id, includes);
                    symbol
                } else {
                    let table = if parent != 0 {
                        binder.exports_of(parent)
                    } else {
                        if binder.out.js_global_augmentations == 0 {
                            binder.out.js_global_augmentations = binder.create_table();
                        }
                        binder.out.js_global_augmentations
                    };
                    binder.declare(table, parent, id, includes, excludes)
                }
            });
        }
        if container_is_class && namespace != 0 && self.sym(namespace).value_declaration != 0 {
            let declaration = self.sym(namespace).value_declaration;
            self.add_declaration_to_symbol(namespace, declaration, sf::CLASS);
        }
        namespace
    }

    /// `getExpandoInitializer`
    fn expando_initializer(&self, initializer: NodeId, is_prototype_assignment: bool) -> NodeId {
        let tree = &*self.tree;
        match tree.kind(initializer) {
            k::CALL_EXPRESSION => {
                let e = u::skip_parentheses(tree, tree.child(initializer, F::Expression));
                if matches!(tree.kind(e), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                    initializer
                } else {
                    0
                }
            }
            k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION | k::ARROW_FUNCTION => initializer,
            k::OBJECT_LITERAL_EXPRESSION
                if tree.elements(initializer, F::Properties).is_empty() || is_prototype_assignment =>
            {
                initializer
            }
            _ => 0,
        }
    }

    fn is_same_entity_name(&self, name: NodeId, initializer: NodeId) -> bool {
        let tree = &*self.tree;
        if u::is_property_name_literal(tree, name) && u::is_property_name_literal(tree, initializer) {
            return u::text_of_identifier_or_literal(tree, name) == u::text_of_identifier_or_literal(tree, initializer);
        }
        let literal_like_access =
            |n| tree.kind(n) == k::PROPERTY_ACCESS_EXPRESSION || u::is_literal_like_element_access(tree, n);
        if u::is_member_name(tree, name) && literal_like_access(initializer) {
            let object = tree.child(initializer, F::Expression);
            let is_global = tree.kind(object) == k::THIS_KEYWORD
                || (u::is_identifier(tree, object)
                    && ["window", "self", "global"].iter().any(|g| u::text_is(tree.text(object), g)));
            if is_global {
                let next = if tree.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
                    tree.child(initializer, F::Name)
                } else {
                    tree.child(initializer, F::ArgumentExpression)
                };
                return self.is_same_entity_name(name, next);
            }
        }
        if literal_like_access(name) && literal_like_access(initializer) {
            return u::element_or_property_access_name(tree, name) == u::element_or_property_access_name(tree, initializer)
                && self.is_same_entity_name(tree.child(name, F::Expression), tree.child(initializer, F::Expression));
        }
        false
    }

    fn defaulted_expando_initializer(&self, name: NodeId, initializer: NodeId, is_prototype_assignment: bool) -> NodeId {
        let tree = &*self.tree;
        if u::is_binary(tree, initializer)
            && matches!(u::binary_operator(tree, initializer), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
        {
            let e = self.expando_initializer(tree.child(initializer, F::Right), is_prototype_assignment);
            if e != 0 && self.is_same_entity_name(name, tree.child(initializer, F::Left)) {
                return e;
            }
        }
        0
    }

    /// `hasExpandoValueProperty`
    fn expando_value_property(&self, object: NodeId, is_prototype_assignment: bool) -> NodeId {
        let tree = &*self.tree;
        for &p in tree.elements(object, F::Properties) {
            if tree.kind(p) == k::PROPERTY_ASSIGNMENT {
                let name = tree.child(p, F::Name);
                if u::is_identifier(tree, name) && u::text_is(tree.text(name), "value") {
                    let initializer = tree.child(p, F::Initializer);
                    if initializer != 0 {
                        let e = self.expando_initializer(initializer, is_prototype_assignment);
                        if e != 0 {
                            return e;
                        }
                    }
                }
            }
        }
        0
    }

    /// `getAssignedExpandoInitializer`
    fn assigned_expando_initializer(&self, node: NodeId) -> NodeId {
        let tree = &*self.tree;
        let parent = tree.node(node).parent;
        if parent != 0 && u::is_binary(tree, parent) && u::binary_operator(tree, parent) == k::EQUALS_TOKEN {
            let left = tree.child(parent, F::Left);
            let right = tree.child(parent, F::Right);
            let is_prototype_assignment = u::is_prototype_access(tree, left);
            return match self.expando_initializer(right, is_prototype_assignment) {
                0 => self.defaulted_expando_initializer(left, right, is_prototype_assignment),
                e => e,
            };
        }
        if tree.kind(node) == k::CALL_EXPRESSION && u::is_bindable_object_define_property_call(tree, node) {
            let arguments = tree.elements(node, F::Arguments);
            return self.expando_value_property(arguments[2], u::text_is(tree.text(arguments[1]), "prototype"));
        }
        0
    }

    fn is_expando_symbol(&self, symbol: SymbolId) -> bool {
        if self.sym(symbol).flags & (sf::FUNCTION | sf::CLASS | sf::NAMESPACE_MODULE) != 0 {
            return true;
        }
        let tree = &*self.tree;
        let node = self.sym(symbol).value_declaration;
        if node == 0 {
            return false;
        }
        let kind = tree.kind(node);
        if kind == k::CALL_EXPRESSION {
            return self.assigned_expando_initializer(node) != 0;
        }
        let parent = tree.node(node).parent;
        let mut init = match kind {
            k::VARIABLE_DECLARATION => tree.child(node, F::Initializer),
            k::BINARY_EXPRESSION => tree.child(node, F::Right),
            k::PROPERTY_ACCESS_EXPRESSION if u::is_binary(tree, parent) => tree.child(parent, F::Right),
            _ => 0,
        };
        if init == 0 {
            return false;
        }
        init = u::right_most_assigned_expression(tree, init);
        let name = match kind {
            k::VARIABLE_DECLARATION => tree.child(node, F::Name),
            k::BINARY_EXPRESSION => tree.child(node, F::Left),
            _ => node,
        };
        let is_prototype_assignment = u::is_prototype_access(tree, name);
        if u::is_binary(tree, init)
            && matches!(u::binary_operator(tree, init), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
        {
            init = tree.child(init, F::Right);
        }
        self.expando_initializer(init, is_prototype_assignment) != 0
    }

    fn bind_potentially_new_expando_member_to_namespace(
        &mut self,
        declaration: NodeId,
        namespace: SymbolId,
        is_prototype_property: bool,
    ) {
        if namespace == 0 || !self.is_expando_symbol(namespace) {
            return;
        }
        let table = if is_prototype_property { self.members_of(namespace) } else { self.exports_of(namespace) };
        let mut includes = sf::NONE;
        let mut excludes = sf::NONE;
        let initializer = self.assigned_expando_initializer(declaration);
        let tree = &*self.tree;
        if initializer != 0 && u::is_function_like_declaration_kind(tree.kind(initializer)) {
            includes = sf::METHOD;
            excludes = sf::METHOD_EXCLUDES;
        } else if tree.kind(declaration) == k::CALL_EXPRESSION && u::is_bindable_object_define_property_call(tree, declaration) {
            let descriptor = tree.elements(declaration, F::Arguments)[2];
            let has = |wanted: &str| {
                tree.elements(descriptor, F::Properties).iter().any(|&p| {
                    let id = u::name_of_declaration(tree, p);
                    id != 0 && u::is_identifier(tree, id) && u::text_is(tree.text(id), wanted)
                })
            };
            if has("set") {
                includes |= sf::SET_ACCESSOR | sf::PROPERTY;
                excludes |= sf::SET_ACCESSOR_EXCLUDES;
            }
            if has("get") {
                includes |= sf::GET_ACCESSOR | sf::PROPERTY;
                excludes |= sf::GET_ACCESSOR_EXCLUDES;
            }
        }
        if includes == sf::NONE {
            includes = sf::PROPERTY;
            excludes = sf::NONE;
        }
        self.declare(table, namespace, declaration, includes | sf::ASSIGNMENT, excludes & !sf::ASSIGNMENT);
    }

    fn is_top_level_namespace_assignment(&self, property_access: NodeId) -> bool {
        let tree = &*self.tree;
        let mut parent = tree.node(property_access).parent;
        let holder = if u::is_binary(tree, parent) {
            while u::is_binary(tree, tree.node(parent).parent) {
                parent = tree.node(parent).parent;
            }
            tree.node(tree.node(parent).parent).parent
        } else {
            tree.node(parent).parent
        };
        tree.kind(holder) == k::SOURCE_FILE
    }

    fn bind_property_assignment(&mut self, name: NodeId, property_access: NodeId, is_prototype_property: bool, container_is_class: bool) {
        let mut namespace = self.lookup_symbol_for_property_access(name, self.block_scope_container);
        if namespace == 0 {
            namespace = self.lookup_symbol_for_property_access(name, self.container);
        }
        let is_top_level = self.is_top_level_namespace_assignment(property_access);
        let entity = self.tree.child(property_access, F::Expression);
        let namespace =
            self.bind_potentially_missing_namespaces(namespace, entity, is_top_level, is_prototype_property, container_is_class);
        self.bind_potentially_new_expando_member_to_namespace(property_access, namespace, is_prototype_property);
    }

    fn lookup_symbol_for_name(&self, container: NodeId, name: Atom) -> SymbolId {
        let data = self.data(container);
        let local = self.out.lookup(data.locals, name);
        if local != 0 {
            let exported = self.sym(local).export_symbol;
            return if exported != 0 { exported } else { local };
        }
        if self.tree.kind(container) == k::SOURCE_FILE {
            let augmented = self.out.lookup(self.out.js_global_augmentations, name);
            if augmented != 0 {
                return augmented;
            }
        }
        match data.symbol {
            0 => 0,
            symbol => self.out.lookup(self.sym(symbol).exports, name),
        }
    }

    fn lookup_symbol_for_property_access(&mut self, node: NodeId, lookup_container: NodeId) -> SymbolId {
        if u::is_identifier(self.tree, node) {
            let name = self.tree.node(node).text;
            if lookup_container == 0 {
                return 0;
            }
            return self.lookup_symbol_for_name(lookup_container, name);
        }
        if !u::is_access_expression(self.tree, node) {
            return 0;
        }
        let symbol = self.lookup_symbol_for_property_access(self.tree.child(node, F::Expression), self.container);
        if symbol == 0 {
            return 0;
        }
        match u::element_or_property_access_name(self.tree, node) {
            Some(name) => {
                let name = self.atom(&name);
                self.out.lookup(self.sym(symbol).exports, name)
            }
            None => 0,
        }
    }

    fn is_exports_or_module_exports_or_alias(&mut self, file: NodeId, node: NodeId) -> bool {
        let mut queue = vec![node];
        let mut i = 0;
        while i < queue.len() && i < 100 {
            let node = queue[i];
            i += 1;
            if u::is_exports_identifier(self.tree, node) || u::is_module_exports_access_expression(self.tree, node) {
                return true;
            }
            if u::is_identifier(self.tree, node) {
                let symbol = self.lookup_symbol_for_name(file, self.tree.node(node).text);
                if symbol == 0 {
                    continue;
                }
                let declaration = self.sym(symbol).value_declaration;
                if declaration != 0 && self.tree.kind(declaration) == k::VARIABLE_DECLARATION {
                    let init = self.tree.child(declaration, F::Initializer);
                    if init != 0 {
                        queue.push(init);
                        if u::is_assignment_expression(self.tree, init, true) {
                            queue.push(self.tree.child(init, F::Left));
                            queue.push(self.tree.child(init, F::Right));
                        }
                    }
                }
            }
        }
        false
    }

    fn for_each_identifier_in_entity_name(
        &mut self,
        e: NodeId,
        parent: SymbolId,
        action: &mut dyn FnMut(&mut Self, NodeId, SymbolId, SymbolId) -> SymbolId,
    ) -> SymbolId {
        let file = self.tree.root;
        if self.is_exports_or_module_exports_or_alias(file, e) {
            return self.data(file).symbol;
        }
        if u::is_identifier(self.tree, e) {
            let symbol = self.lookup_symbol_for_property_access(e, self.container);
            return action(self, e, symbol, parent);
        }
        if !u::is_access_expression(self.tree, e) {
            return 0;
        }
        let s = self.for_each_identifier_in_entity_name(self.tree.child(e, F::Expression), parent, action);
        let name = if self.tree.kind(e) == k::PROPERTY_ACCESS_EXPRESSION {
            self.tree.child(e, F::Name)
        } else {
            self.tree.child(e, F::ArgumentExpression)
        };
        let existing = match u::element_or_property_access_name(self.tree, e) {
            Some(text) if s != 0 => {
                let text = self.atom(&text);
                self.out.lookup(self.sym(s).exports, text)
            }
            _ => 0,
        };
        action(self, name, existing, s)
    }

    fn bind_call_expression(&mut self, node: NodeId) {
        if self.out.common_js_module_indicator != 0 {
            return;
        }
        let tree = &*self.tree;
        let callee = tree.child(node, F::Expression);
        if u::is_identifier(tree, callee)
            && u::text_is(tree.text(callee), "require")
            && tree.elements(node, F::Arguments).len() == 1
        {
            self.set_common_js_module_indicator(node);
        }
    }

    fn bind_class_like_declaration(&mut self, node: NodeId) {
        if self.tree.kind(node) == k::CLASS_DECLARATION {
            self.bind_block_scoped_declaration(node, sf::CLASS, sf::CLASS_EXCLUDES);
        } else {
            let name = self.tree.child(node, F::Name);
            let binding_name = if name != 0 { self.tree.node(name).text } else { self.atom_str("__class") };
            self.bind_anonymous_declaration(node, sf::CLASS, binding_name);
            if name != 0 && self.classifiable.insert(binding_name) {
                self.out.classifiable_names.push(binding_name);
            }
        }
        let symbol = self.data(node).symbol;
        let prototype_name = self.atom_str("prototype");
        let prototype = self.create_symbol(sf::PROPERTY | sf::PROTOTYPE, prototype_name);
        let exports = self.exports_of(symbol);
        let existing = self.out.tables[exports as usize].get(prototype_name);
        if existing != 0 {
            let declaration = self.sym(existing).declarations.first().copied().unwrap_or(node);
            let text = utf16("prototype");
            self.report_on_node(declaration, d::Duplicate_identifier_0, &[&text]);
        }
        self.out.tables[exports as usize].set(prototype_name, prototype);
        self.sym_mut(prototype).parent = symbol;
    }

    fn bind_variable_declaration_or_binding_element(&mut self, node: NodeId) {
        let name = self.tree.child(node, F::Name);
        if self.in_strict_mode {
            self.check_strict_mode_eval_or_arguments(node, name);
        }
        if name != 0 && u::is_binding_pattern(self.tree, name) {
            return;
        }
        let tree = &*self.tree;
        let possible_declaration = if tree.kind(node) == k::VARIABLE_DECLARATION {
            node
        } else {
            tree.node(tree.node(node).parent).parent
        };
        let is_require = u::is_in_js_file(tree, node)
            && tree.kind(possible_declaration) == k::VARIABLE_DECLARATION
            && {
                let mut init = tree.child(possible_declaration, F::Initializer);
                while init != 0 && u::is_access_expression(tree, init) {
                    init = tree.child(init, F::Expression);
                }
                init != 0 && tree.kind(init) == k::CALL_EXPRESSION && {
                    let callee = tree.child(init, F::Expression);
                    let arguments = tree.elements(init, F::Arguments);
                    u::is_identifier(tree, callee)
                        && u::text_is(tree.text(callee), "require")
                        && arguments.len() == 1
                        && u::is_string_literal_like(tree, arguments[0])
                }
            }
            && u::js_doc_type_tag(tree, node) == 0
            && u::combined_modifier_flags(tree, node) & modifier::EXPORT == 0;
        if is_require {
            self.declare_symbol_and_add_to_symbol_table(node, sf::ALIAS, sf::ALIAS_EXCLUDES);
        } else if u::is_block_or_catch_scoped(self.tree, node) {
            self.bind_block_scoped_declaration(node, sf::BLOCK_SCOPED_VARIABLE, sf::BLOCK_SCOPED_VARIABLE_EXCLUDES);
        } else if u::is_part_of_parameter_declaration(self.tree, node) {
            self.declare_symbol_and_add_to_symbol_table(node, sf::FUNCTION_SCOPED_VARIABLE, sf::PARAMETER_EXCLUDES);
        } else {
            self.declare_symbol_and_add_to_symbol_table(
                node,
                sf::FUNCTION_SCOPED_VARIABLE,
                sf::FUNCTION_SCOPED_VARIABLE_EXCLUDES,
            );
        }
    }

    fn bind_parameter(&mut self, node: NodeId) {
        if self.tree.kind(node) == k::JS_DOC_PARAMETER_TAG && self.tree.kind(self.container) != k::JS_DOC_SIGNATURE {
            return;
        }
        let name = self.tree.child(node, F::Name);
        if self.in_strict_mode && self.tree.flags(node) & flags::AMBIENT == 0 {
            self.check_strict_mode_eval_or_arguments(node, name);
        }
        let parent = self.tree.node(node).parent;
        if name != 0 && u::is_binding_pattern(self.tree, name) {
            let index = self.tree.elements(parent, F::Parameters).iter().position(|&p| p == node).map_or(-1, |i| i as i64);
            self.bind_anonymous(node, sf::FUNCTION_SCOPED_VARIABLE, &format!("__{index}"));
        } else {
            self.declare_symbol_and_add_to_symbol_table(node, sf::FUNCTION_SCOPED_VARIABLE, sf::PARAMETER_EXCLUDES);
        }
        if u::is_parameter_property_declaration(self.tree, node, parent) {
            let class = self.tree.node(parent).parent;
            let class_symbol = self.data(class).symbol;
            if class_symbol != 0 {
                let members = self.members_of(class_symbol);
                let optional = self.optional_flag(node);
                self.declare(members, class_symbol, node, sf::PROPERTY | optional, sf::PROPERTY_EXCLUDES);
            }
        }
    }

    fn note_async_function(&mut self, node: NodeId) {
        if !self.tree.is_declaration_file && self.tree.flags(node) & flags::AMBIENT == 0 && u::is_async_function(self.tree, node) {
            self.emit_flags |= HAS_ASYNC_FUNCTIONS;
        }
    }

    fn bind_function_declaration(&mut self, node: NodeId) {
        self.note_async_function(node);
        self.check_strict_mode_function_name(node);
        if self.in_strict_mode {
            self.check_strict_mode_function_declaration(node);
            self.bind_block_scoped_declaration(node, sf::FUNCTION, sf::FUNCTION_EXCLUDES);
        } else {
            self.declare_symbol_and_add_to_symbol_table(node, sf::FUNCTION, sf::FUNCTION_EXCLUDES);
        }
    }

    fn bind_function_expression(&mut self, node: NodeId) {
        self.note_async_function(node);
        if self.current_flow != 0 {
            self.data_mut(node).flow_node = self.current_flow;
        }
        self.check_strict_mode_function_name(node);
        let name = if self.tree.kind(node) == k::ARROW_FUNCTION { 0 } else { self.tree.child(node, F::Name) };
        let binding_name = if name != 0 { self.tree.node(name).text } else { self.atom_str("__function") };
        self.bind_anonymous_declaration(node, sf::FUNCTION, binding_name);
    }

    fn bind_property_or_method_or_accessor(&mut self, node: NodeId, symbol_flags: u32, symbol_excludes: u32) {
        self.note_async_function(node);
        if self.current_flow != 0 && u::is_object_literal_or_class_expression_method_or_accessor(self.tree, node) {
            self.data_mut(node).flow_node = self.current_flow;
        }
        if u::has_dynamic_name(self.tree, node) {
            self.bind_anonymous(node, symbol_flags, "__computed");
        } else {
            self.declare_symbol_and_add_to_symbol_table(node, symbol_flags, symbol_excludes);
        }
    }

    fn bind_type_parameter(&mut self, node: NodeId) {
        let parent = self.tree.node(node).parent;
        if self.tree.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
            let container = u::effective_container_for_js_doc_template_tag(self.tree, parent);
            if container != 0 {
                self.declare_local(container, node, sf::TYPE_PARAMETER, sf::TYPE_PARAMETER_EXCLUDES);
            } else {
                self.declare_symbol_and_add_to_symbol_table(node, sf::TYPE_PARAMETER, sf::TYPE_PARAMETER_EXCLUDES);
            }
        } else if self.tree.kind(parent) == k::INFER_TYPE {
            let tree = &*self.tree;
            let extends = u::find_ancestor(tree, parent, |n| {
                let up = tree.node(n).parent;
                up != 0 && tree.kind(up) == k::CONDITIONAL_TYPE && tree.child(up, F::ExtendsType) == n
            });
            let container = if extends != 0 { tree.node(extends).parent } else { 0 };
            if container != 0 {
                self.declare_local(container, node, sf::TYPE_PARAMETER, sf::TYPE_PARAMETER_EXCLUDES);
            } else {
                let name = self.get_declaration_name(node).unwrap_or(0);
                self.bind_anonymous_declaration(node, sf::TYPE_PARAMETER, name);
            }
        } else {
            self.declare_symbol_and_add_to_symbol_table(node, sf::TYPE_PARAMETER, sf::TYPE_PARAMETER_EXCLUDES);
        }
    }
}
