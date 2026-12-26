//! The helpers of flow analysis: which expressions are the same reference, which values a type
//! can have (`TypeFacts`), and what was assigned where.

use rustaco_ts_binder::flow as ff;
use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, modifier_flags as mf, node_check_flags as ncf, object_flags as of, symbol_flags as sf,
    type_facts as facts, type_flags as tf, union_reduction,
};

impl<'p> Checker<'p> {
    pub(crate) fn strict_null_checks(&self) -> bool {
        self.program.options.strict_null_checks()
    }

    /// The constituents of a union, or the type itself.
    pub(crate) fn constituents(&self, t: TypeId) -> Vec<TypeId> {
        if self.flags(t) & tf::UNION != 0 {
            self.types_of(t)
        } else {
            vec![t]
        }
    }

    pub(crate) fn get_flow_cache_key(&mut self, node: Node, declared: TypeId, initial: TypeId, container: Node) -> Option<String> {
        let container_key = if container.is_some() { format!("{}:{}", container.file, container.id) } else { "-1".to_string() };
        match self.kind(node) {
            k::IDENTIFIER if !self.is_this_in_type_query(node) => {
                let symbol = self.get_resolved_symbol(node);
                (symbol != self.unknown_symbol).then(|| format!("{container_key}|{declared}|{initial}|{symbol}"))
            }
            k::IDENTIFIER | k::THIS_KEYWORD => Some(format!("0|{container_key}|{declared}|{initial}")),
            k::NON_NULL_EXPRESSION | k::PARENTHESIZED_EXPRESSION => {
                let expression = self.expression(node);
                self.get_flow_cache_key(expression, declared, initial, container)
            }
            k::QUALIFIED_NAME => {
                let left = self.child(node, F::Left);
                let right = self.child(node, F::Right);
                let text = String::from_utf16_lossy(self.text_u16(right));
                self.get_flow_cache_key(left, declared, initial, container).map(|k| format!("{k}.{text}"))
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if let Some(name) = self.get_accessed_property_name(node) {
                    let expression = self.expression(node);
                    let text = String::from_utf16_lossy(&name);
                    return self.get_flow_cache_key(expression, declared, initial, container).map(|k| format!("{k}.{text}"));
                }
                if self.kind(node) == k::ELEMENT_ACCESS_EXPRESSION {
                    let argument = self.child(node, F::ArgumentExpression);
                    if self.kind(argument) == k::IDENTIFIER {
                        let symbol = self.get_resolved_symbol(argument);
                        if self.is_constant_variable(symbol)
                            || self.is_parameter_or_mutable_local_variable(symbol) && !self.is_symbol_assigned(symbol)
                        {
                            let expression = self.expression(node);
                            return self
                                .get_flow_cache_key(expression, declared, initial, container)
                                .map(|k| format!("{k}.@{symbol}"));
                        }
                    }
                }
                None
            }
            k::OBJECT_BINDING_PATTERN
            | k::ARRAY_BINDING_PATTERN
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::METHOD_DECLARATION => Some(format!("{}:{}#{declared}", node.file, node.id)),
            _ => None,
        }
    }

    pub(crate) fn is_this_in_type_query(&self, node: Node) -> bool {
        if self.kind(node) != k::IDENTIFIER || self.text_u16(node) != super::declared::utf16("this").as_slice() {
            return false;
        }
        let mut current = node;
        while self.kind(self.parent(current)) == k::QUALIFIED_NAME && self.child(self.parent(current), F::Left) == current {
            current = self.parent(current);
        }
        self.kind(self.parent(current)) == k::TYPE_QUERY
    }

    fn is_assignment_expression(&self, node: Node) -> bool {
        self.kind(node) == k::BINARY_EXPRESSION && (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&self.operator(node))
    }

    pub(crate) fn is_matching_reference(&mut self, source: Node, target: Node) -> bool {
        match self.kind(target) {
            k::PARENTHESIZED_EXPRESSION | k::NON_NULL_EXPRESSION => {
                let expression = self.expression(target);
                return self.is_matching_reference(source, expression);
            }
            k::BINARY_EXPRESSION => {
                if self.is_assignment_expression(target) {
                    let left = self.child(target, F::Left);
                    if self.is_matching_reference(source, left) {
                        return true;
                    }
                }
                return self.operator(target) == k::COMMA_TOKEN && {
                    let right = self.child(target, F::Right);
                    self.is_matching_reference(source, right)
                };
            }
            _ => {}
        }
        match self.kind(source) {
            k::META_PROPERTY => {
                self.kind(target) == k::META_PROPERTY && {
                    let (a, b) = (self.name(source), self.name(target));
                    self.tree(source).node(source.id).aux == self.tree(target).node(target.id).aux && self.text(a) == self.text(b)
                }
            }
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER => {
                if self.is_this_in_type_query(source) {
                    return self.kind(target) == k::THIS_KEYWORD;
                }
                if self.kind(target) == k::IDENTIFIER {
                    let a = self.get_resolved_symbol(source);
                    if a == self.get_resolved_symbol(target) {
                        return true;
                    }
                }
                matches!(self.kind(target), k::VARIABLE_DECLARATION | k::BINDING_ELEMENT) && {
                    let resolved = self.get_resolved_symbol(source);
                    let exported = self.get_export_symbol_of_value_symbol_if_exported(resolved);
                    exported == self.get_symbol_of_declaration(target)
                }
            }
            k::THIS_KEYWORD => self.kind(target) == k::THIS_KEYWORD,
            k::SUPER_KEYWORD => self.kind(target) == k::SUPER_KEYWORD,
            k::NON_NULL_EXPRESSION | k::PARENTHESIZED_EXPRESSION | k::SATISFIES_EXPRESSION => {
                let expression = self.expression(source);
                self.is_matching_reference(expression, target)
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if let Some(source_name) = self.get_accessed_property_name(source) {
                    let target_name = if u::is_access_expression(self.tree(target), target.id) {
                        self.get_accessed_property_name(target)
                    } else {
                        None
                    };
                    if let Some(target_name) = target_name {
                        return target_name == source_name && {
                            let (a, b) = (self.expression(source), self.expression(target));
                            self.is_matching_reference(a, b)
                        };
                    }
                }
                if self.kind(source) == k::ELEMENT_ACCESS_EXPRESSION && self.kind(target) == k::ELEMENT_ACCESS_EXPRESSION {
                    let a = self.child(source, F::ArgumentExpression);
                    let b = self.child(target, F::ArgumentExpression);
                    if self.kind(a) == k::IDENTIFIER && self.kind(b) == k::IDENTIFIER {
                        let symbol = self.get_resolved_symbol(a);
                        if symbol == self.get_resolved_symbol(b)
                            && (self.is_constant_variable(symbol)
                                || self.is_parameter_or_mutable_local_variable(symbol) && !self.is_symbol_assigned(symbol))
                        {
                            let (a, b) = (self.expression(source), self.expression(target));
                            return self.is_matching_reference(a, b);
                        }
                    }
                }
                false
            }
            k::QUALIFIED_NAME => {
                u::is_access_expression(self.tree(target), target.id) && {
                    let right = self.child(source, F::Right);
                    let name = self.text_u16(right).to_vec();
                    self.get_accessed_property_name(target) == Some(name) && {
                        let left = self.child(source, F::Left);
                        let expression = self.expression(target);
                        self.is_matching_reference(left, expression)
                    }
                }
            }
            k::BINARY_EXPRESSION => {
                self.operator(source) == k::COMMA_TOKEN && {
                    let right = self.child(source, F::Right);
                    self.is_matching_reference(right, target)
                }
            }
            _ => false,
        }
    }

    pub(crate) fn get_accessed_property_name(&mut self, access: Node) -> Option<Vec<u16>> {
        if access.file == super::data::SYNTHETIC_NODE {
            return Some(self.synthetic_access(access).name.clone());
        }
        match self.kind(access) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                let name = self.name(access);
                Some(self.text_u16(name).to_vec())
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let argument = self.child(access, F::ArgumentExpression);
                if u::is_string_literal_like(self.tree(argument), argument.id) || self.kind(argument) == k::NUMERIC_LITERAL {
                    Some(self.text_u16(argument).to_vec())
                } else if u::is_entity_name_expression(self.tree(argument), argument.id) {
                    self.try_get_name_from_entity_name_expression(argument)
                } else {
                    None
                }
            }
            k::BINDING_ELEMENT => {
                self.unported("the property name of a binding element in flow analysis");
            }
            k::PARAMETER => {
                let parameters = self.parameters_of(self.parent(access));
                let index = parameters.iter().position(|&p| p == access)?;
                Some(super::declared::utf16(&index.to_string()))
            }
            _ => None,
        }
    }

    fn try_get_name_from_entity_name_expression(&mut self, node: Node) -> Option<Vec<u16>> {
        let symbol = self.resolve_entity_name(node, sf::VALUE, true, false, Node::NONE);
        if symbol == 0 || !(self.is_constant_variable(symbol) || self.symbol(symbol).flags & sf::ENUM_MEMBER != 0) {
            return None;
        }
        self.unported("a property name from a constant")
    }

    pub(crate) fn contains_matching_reference(&mut self, mut source: Node, target: Node) -> bool {
        while self.is_access(source) {
            source = self.expression(source);
            if self.is_matching_reference(source, target) {
                return true;
            }
        }
        false
    }

    pub(crate) fn optional_chain_contains_reference(&mut self, mut source: Node, target: Node) -> bool {
        while u::is_optional_chain(self.tree(source), source.id) {
            source = self.expression(source);
            if self.is_matching_reference(source, target) {
                return true;
            }
        }
        false
    }

    pub(crate) fn is_constant_reference(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::THIS_KEYWORD => true,
            k::IDENTIFIER => {
                if self.is_this_in_type_query(node) {
                    return false;
                }
                let symbol = self.get_resolved_symbol(node);
                self.is_constant_variable(symbol)
                    || self.is_parameter_or_mutable_local_variable(symbol) && !self.is_symbol_assigned(symbol)
                    || {
                        let declaration = self.symbol(symbol).value_declaration;
                        declaration.is_some() && self.kind(declaration) == k::FUNCTION_EXPRESSION
                    }
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if node.file == super::data::SYNTHETIC_NODE {
                    return false;
                }
                let expression = self.expression(node);
                self.is_constant_reference(expression) && {
                    let symbol = self.node_links(node).resolved_symbol.unwrap_or(self.unknown_symbol);
                    self.is_readonly_symbol(symbol)
                }
            }
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => {
                let parent = self.parent(node);
                let root = self.at(parent, u::root_declaration(self.tree(parent), parent.id));
                let is_catch = self.kind(root) == k::VARIABLE_DECLARATION && self.kind(self.parent(root)) == k::CATCH_CLAUSE;
                if self.kind(root) == k::PARAMETER || is_catch {
                    !self.is_some_symbol_assigned(root)
                } else {
                    self.kind(root) == k::VARIABLE_DECLARATION && self.combined_node_flags(root) & 6 != 0
                }
            }
            _ => false,
        }
    }

    pub(crate) fn is_readonly_symbol(&mut self, symbol: SymbolId) -> bool {
        let flags = self.symbol(symbol).flags;
        if self.get_check_flags(symbol) & cf::READONLY != 0 {
            return true;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if flags & sf::PROPERTY != 0 && declaration.is_some() && self.modifier_flags(declaration) & mf::READONLY != 0 {
            return true;
        }
        if flags & sf::VARIABLE != 0 && declaration.is_some() && self.combined_node_flags(declaration) & 6 != 0 {
            return true;
        }
        flags & sf::ACCESSOR != 0 && flags & sf::SET_ACCESSOR == 0 || flags & sf::ENUM_MEMBER != 0
    }

    pub(crate) fn is_constant_variable(&self, symbol: SymbolId) -> bool {
        let s = self.symbol(symbol);
        s.flags & sf::VARIABLE != 0 && s.value_declaration.is_some() && self.combined_node_flags(s.value_declaration) & 6 != 0
    }

    pub(crate) fn is_parameter_or_mutable_local_variable(&self, symbol: SymbolId) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() {
            return false;
        }
        let root = self.at(declaration, u::root_declaration(self.tree(declaration), declaration.id));
        self.kind(root) == k::PARAMETER
            || self.kind(root) == k::VARIABLE_DECLARATION
                && (self.kind(self.parent(root)) == k::CATCH_CLAUSE || self.is_mutable_local_variable_declaration(root))
    }

    pub(crate) fn is_mutable_local_variable_declaration(&self, declaration: Node) -> bool {
        let list = self.parent(declaration);
        self.node_flags(list) & node_flags::LET != 0 && {
            let statement = self.parent(list);
            !(u::combined_modifier_flags(self.tree(declaration), declaration.id) & mf::EXPORT != 0
                || self.kind(statement) == k::VARIABLE_STATEMENT && self.is_global_source_file(self.parent(statement)))
        }
    }

    fn function_or_source_file_of(&self, mut node: Node) -> Node {
        while node.is_some() {
            if matches!(
                self.kind(node),
                k::SOURCE_FILE
                    | k::FUNCTION_DECLARATION
                    | k::FUNCTION_EXPRESSION
                    | k::ARROW_FUNCTION
                    | k::METHOD_DECLARATION
                    | k::CONSTRUCTOR
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
            ) {
                return node;
            }
            node = self.parent(node);
        }
        node
    }

    pub(crate) fn is_symbol_assigned(&mut self, symbol: SymbolId) -> bool {
        !self.is_past_last_assignment(symbol, Node::NONE)
    }

    pub(crate) fn is_symbol_assigned_definitely(&mut self, symbol: SymbolId) -> bool {
        if let Some(&position) = self.flow.last_assignment.get(&symbol) {
            return position < 0;
        }
        self.is_symbol_assigned(symbol) && self.flow.last_assignment.get(&symbol).is_some_and(|&p| p < 0)
    }

    pub(crate) fn is_past_last_assignment(&mut self, symbol: SymbolId, location: Node) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        let parent = self.function_or_source_file_of(declaration);
        if parent.is_none() {
            return false;
        }
        if self.node_links(parent).flags & ncf::ASSIGNMENTS_MARKED == 0 {
            self.node_links_mut(parent).flags |= ncf::ASSIGNMENTS_MARKED;
            if !self.has_parent_with_assignments_marked(parent) {
                self.mark_node_assignments(parent);
            }
        }
        match self.flow.last_assignment.get(&symbol) {
            None => true,
            Some(&position) => location.is_some() && position.unsigned_abs() < u64::from(self.pos(location)),
        }
    }

    fn has_parent_with_assignments_marked(&mut self, node: Node) -> bool {
        let mut current = self.parent(node);
        while current.is_some() {
            if self.function_or_source_file_of(current) == current && self.node_links(current).flags & ncf::ASSIGNMENTS_MARKED != 0 {
                return true;
            }
            current = self.parent(current);
        }
        false
    }

    pub(crate) fn is_some_symbol_assigned(&mut self, root: Node) -> bool {
        let name = self.name(root);
        self.is_some_symbol_assigned_worker(name)
    }

    fn is_some_symbol_assigned_worker(&mut self, node: Node) -> bool {
        if self.kind(node) == k::IDENTIFIER {
            let symbol = self.get_symbol_of_declaration(self.parent(node));
            return self.is_symbol_assigned(symbol);
        }
        for element in self.elements(node, F::Elements) {
            if self.kind(element) != k::OMITTED_EXPRESSION {
                let name = self.name(element);
                if self.is_some_symbol_assigned_worker(name) {
                    return true;
                }
            }
        }
        false
    }

    fn mark_node_assignments(&mut self, node: Node) {
        const UNBOUNDED: i64 = i64::MAX;
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            match self.kind(node) {
                k::IDENTIFIER => {
                    let kind = self.assignment_target_kind(node);
                    if kind != 0 {
                        let symbol = self.get_resolved_symbol(node);
                        let previous = self.flow.last_assignment.get(&symbol).copied();
                        let definite = kind == 1 || previous.is_some_and(|p| p < 0);
                        if self.is_parameter_or_mutable_local_variable(symbol) {
                            let mut position = previous;
                            if previous.is_none_or(|p| p.unsigned_abs() != UNBOUNDED as u64) {
                                let referencing = self.function_or_source_file_of(node);
                                let declaration = self.symbol(symbol).value_declaration;
                                let declaring = self.function_or_source_file_of(declaration);
                                position = Some(if referencing == declaring {
                                    self.extend_assignment_position(node, declaration)
                                } else {
                                    UNBOUNDED
                                });
                            }
                            if let Some(mut position) = position {
                                if definite && position > 0 {
                                    position = -position;
                                }
                                self.flow.last_assignment.insert(symbol, position);
                            }
                        }
                    }
                    continue;
                }
                k::EXPORT_SPECIFIER => {
                    let declaration = self.parent(self.parent(node));
                    let property = self.child(node, F::PropertyName);
                    let name = if property.is_some() { property } else { self.name(node) };
                    let type_only = (self.tree(node).node(node.id).bits | self.tree(declaration).node(declaration.id).bits)
                        & rustaco_ts_syntax::ast::bits::TYPE_ONLY
                        != 0;
                    if !type_only && self.child(declaration, F::ModuleSpecifier).is_none() && self.kind(name) != k::STRING_LITERAL {
                        let symbol = self.resolve_entity_name(name, sf::VALUE, true, true, Node::NONE);
                        if symbol != 0 && self.is_parameter_or_mutable_local_variable(symbol) {
                            let negative = self.flow.last_assignment.get(&symbol).is_some_and(|&p| p < 0);
                            self.flow.last_assignment.insert(symbol, if negative { -UNBOUNDED } else { UNBOUNDED });
                        }
                    }
                    continue;
                }
                k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::ENUM_DECLARATION => continue,
                _ => {}
            }
            if self.is_type_node_kind(node) {
                continue;
            }
            let mut children = Vec::new();
            self.tree(node).for_each_child(node.id, &mut |c| {
                children.push(c);
                false
            });
            stack.extend(children.into_iter().rev().map(|c| self.at(node, c)));
        }
    }

    fn extend_assignment_position(&mut self, node: Node, declaration: Node) -> i64 {
        let mut position = self.pos(node);
        let declaration_position = self.pos(declaration);
        let mut current = node;
        while current.is_some() && self.pos(current) > declaration_position {
            if matches!(
                self.kind(current),
                k::VARIABLE_STATEMENT
                    | k::EXPRESSION_STATEMENT
                    | k::IF_STATEMENT
                    | k::DO_STATEMENT
                    | k::WHILE_STATEMENT
                    | k::FOR_STATEMENT
                    | k::FOR_IN_STATEMENT
                    | k::FOR_OF_STATEMENT
                    | k::WITH_STATEMENT
                    | k::SWITCH_STATEMENT
                    | k::TRY_STATEMENT
                    | k::CLASS_DECLARATION
            ) {
                position = self.end(current);
            }
            current = self.parent(current);
        }
        i64::from(position)
    }

    /// `getAssignmentTarget`: the expression that assigns to `node`.
    pub(crate) fn assignment_target(&self, mut node: Node) -> Node {
        let mut parent = self.parent(node);
        loop {
            if parent.is_none() {
                return Node::NONE;
            }
            match self.kind(parent) {
                k::BINARY_EXPRESSION => {
                    return if self.child(parent, F::Left) == node && self.is_assignment_expression(parent) {
                        parent
                    } else {
                        Node::NONE
                    };
                }
                k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => {
                    return if matches!(self.operator(parent), k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
                        parent
                    } else {
                        Node::NONE
                    };
                }
                k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                    return if self.initializer(parent) == node { parent } else { Node::NONE };
                }
                k::PARENTHESIZED_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION | k::SPREAD_ELEMENT | k::NON_NULL_EXPRESSION => {
                    node = parent;
                }
                k::SPREAD_ASSIGNMENT => node = self.parent(parent),
                k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                    if self.name(parent) != node {
                        return Node::NONE;
                    }
                    node = self.parent(parent);
                }
                k::PROPERTY_ASSIGNMENT => {
                    if self.name(parent) == node {
                        return Node::NONE;
                    }
                    node = self.parent(parent);
                }
                _ => return Node::NONE,
            }
            parent = self.parent(node);
        }
    }

    /// 0 is no assignment, 1 sets the value, 2 changes it.
    pub(crate) fn assignment_target_kind(&self, node: Node) -> u8 {
        let target = self.assignment_target(node);
        if target.is_none() {
            return 0;
        }
        match self.kind(target) {
            k::BINARY_EXPRESSION => {
                let operator = self.operator(target);
                u8::from(
                    !matches!(
                        operator,
                        k::EQUALS_TOKEN
                            | k::BAR_BAR_EQUALS_TOKEN
                            | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                            | k::QUESTION_QUESTION_EQUALS_TOKEN
                    ),
                ) + 1
            }
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => 2,
            _ => 1,
        }
    }

    pub(crate) fn is_in_compound_like_assignment(&self, node: Node) -> bool {
        let target = self.assignment_target(node);
        target.is_some() && self.kind(target) == k::BINARY_EXPRESSION && self.operator(target) == k::EQUALS_TOKEN && {
            let right = self.child(target, F::Right);
            let right = self.skip_parentheses(right);
            // `isShiftOperatorOrHigher`: shifts, additive and multiplicative operators.
            self.kind(right) == k::BINARY_EXPRESSION
                && matches!(
                    self.operator(right),
                    k::LESS_THAN_LESS_THAN_TOKEN
                        | k::GREATER_THAN_GREATER_THAN_TOKEN
                        | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
                        | k::PLUS_TOKEN
                        | k::MINUS_TOKEN
                        | k::ASTERISK_TOKEN
                        | k::SLASH_TOKEN
                        | k::PERCENT_TOKEN
                        | k::ASTERISK_ASTERISK_TOKEN
                )
        }
    }

    pub(crate) fn get_control_flow_container(&self, node: Node) -> Node {
        let mut current = self.parent(node);
        while current.is_some() {
            if self.is_function_like(current) && u::immediately_invoked_function_expression(self.tree(current), current.id) == 0
                || matches!(self.kind(current), k::MODULE_BLOCK | k::SOURCE_FILE | k::PROPERTY_DECLARATION)
            {
                break;
            }
            current = self.parent(current);
        }
        current
    }

    // ---- values ----------------------------------------------------------------------------

    pub(crate) fn filter_type(&mut self, t: TypeId, mut keep: impl FnMut(&mut Self, TypeId) -> bool) -> TypeId {
        if self.flags(t) & tf::UNION != 0 {
            let types = self.types_of(t);
            let mut filtered = Vec::with_capacity(types.len());
            for &constituent in &types {
                if keep(self, constituent) {
                    filtered.push(constituent);
                }
            }
            if filtered.len() == types.len() {
                return t;
            }
            let origin = self.union(t).origin;
            let mut new_origin = 0;
            if origin != 0 && self.flags(origin) & tf::UNION != 0 {
                let origin_types = self.types_of(origin);
                let mut origin_filtered = Vec::new();
                for &constituent in &origin_types {
                    if self.flags(constituent) & tf::UNION != 0 || keep(self, constituent) {
                        origin_filtered.push(constituent);
                    }
                }
                if origin_types.len() - origin_filtered.len() == types.len() - filtered.len() {
                    if origin_filtered.len() == 1 {
                        return origin_filtered[0];
                    }
                    new_origin = self.create_origin_union(origin_filtered);
                }
            }
            let flags = self.object_flags(t) & (of::PRIMITIVE_UNION | of::CONTAINS_INTERSECTIONS);
            return self.get_union_type_from_sorted_list(filtered, flags, 0, None, new_origin);
        }
        if self.flags(t) & tf::NEVER != 0 || keep(self, t) {
            t
        } else {
            self.intrinsics.never
        }
    }

    pub(crate) fn remove_type(&mut self, t: TypeId, target: TypeId) -> TypeId {
        self.filter_type(t, |_, constituent| constituent != target)
    }

    pub(crate) fn is_type_subset_of(&mut self, source: TypeId, target: TypeId) -> bool {
        source == target
            || self.flags(source) & tf::NEVER != 0
            || self.flags(target) & tf::UNION != 0 && self.is_type_subset_of_union(source, target)
    }

    fn is_type_subset_of_union(&mut self, source: TypeId, target: TypeId) -> bool {
        let targets = self.types_of(target);
        if self.flags(source) & tf::UNION != 0 {
            return self.types_of(source).iter().all(|t| targets.binary_search(t).is_ok());
        }
        if self.flags(source) & tf::ENUM_LIKE != 0 && self.get_base_type_of_enum_like_type(source) == target {
            return true;
        }
        targets.binary_search(&source).is_ok()
    }

    pub(crate) fn replace_primitives_with_literals(&mut self, primitives: TypeId, literals: TypeId) -> TypeId {
        if self.maybe_type_of_kind(primitives, tf::STRING | tf::TEMPLATE_LITERAL | tf::NUMBER | tf::BIG_INT)
            && self.maybe_type_of_kind(
                literals,
                tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING | tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL,
            )
        {
            return self.map_type(primitives, |c, t| {
                let flags = c.flags(t);
                if flags & tf::STRING != 0 {
                    c.extract_types_of_kind(literals, tf::STRING | tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING)
                } else if c.is_pattern_literal_type(t) && !c.maybe_type_of_kind(literals, tf::STRING | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) {
                    c.extract_types_of_kind(literals, tf::STRING_LITERAL)
                } else if flags & tf::NUMBER != 0 {
                    c.extract_types_of_kind(literals, tf::NUMBER | tf::NUMBER_LITERAL)
                } else if flags & tf::BIG_INT != 0 {
                    c.extract_types_of_kind(literals, tf::BIG_INT | tf::BIG_INT_LITERAL)
                } else {
                    t
                }
            });
        }
        primitives
    }

    pub(crate) fn extract_types_of_kind(&mut self, t: TypeId, kind: u32) -> TypeId {
        self.filter_type(t, |c, constituent| c.flags(constituent) & kind != 0)
    }

    pub(crate) fn maybe_type_of_kind(&self, t: TypeId, kind: u32) -> bool {
        if self.flags(t) & kind != 0 {
            return true;
        }
        self.flags(t) & tf::UNION_OR_INTERSECTION != 0 && self.types_of(t).iter().any(|&c| self.maybe_type_of_kind(c, kind))
    }

    pub(crate) fn is_unit_type(&self, t: TypeId) -> bool {
        self.flags(t) & tf::UNIT != 0
    }

    pub(crate) fn is_unit_like_type(&mut self, t: TypeId) -> bool {
        let base = self.get_base_constraint_or_type(t);
        if self.flags(base) & tf::INTERSECTION != 0 {
            self.types_of(base).iter().any(|&c| self.is_unit_type(c))
        } else {
            self.is_unit_type(base)
        }
    }

    pub(crate) fn get_base_constraint_or_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & (tf::INSTANTIABLE | tf::UNION_OR_INTERSECTION) == 0 {
            return t;
        }
        match self.get_base_constraint_of_type(t) {
            0 => t,
            constraint => constraint,
        }
    }

    pub(crate) fn extract_unit_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::INTERSECTION != 0 {
            self.types_of(t).into_iter().find(|&c| self.is_unit_type(c)).unwrap_or(t)
        } else {
            t
        }
    }

    pub(crate) fn get_base_type_of_literal_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::ENUM_LIKE != 0 {
            self.get_base_type_of_enum_like_type(t)
        } else if flags & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0 {
            self.intrinsics.string
        } else if flags & tf::NUMBER_LITERAL != 0 {
            self.intrinsics.number
        } else if flags & tf::BIG_INT_LITERAL != 0 {
            self.intrinsics.bigint
        } else if flags & tf::BOOLEAN_LITERAL != 0 {
            self.intrinsics.boolean
        } else if flags & tf::UNION != 0 {
            self.map_type(t, |c, constituent| c.get_base_type_of_literal_type(constituent))
        } else {
            t
        }
    }

    pub(crate) fn get_widened_literal_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        let fresh = |c: &mut Self| c.is_fresh_literal_type(t);
        if flags & tf::ENUM_LIKE != 0 && fresh(self) {
            self.get_base_type_of_enum_like_type(t)
        } else if flags & tf::STRING_LITERAL != 0 && fresh(self) {
            self.intrinsics.string
        } else if flags & tf::NUMBER_LITERAL != 0 && fresh(self) {
            self.intrinsics.number
        } else if flags & tf::BIG_INT_LITERAL != 0 && fresh(self) {
            self.intrinsics.bigint
        } else if flags & tf::BOOLEAN_LITERAL != 0 && fresh(self) {
            self.intrinsics.boolean
        } else if flags & tf::UNION != 0 {
            self.map_type(t, |c, constituent| c.get_widened_literal_type(constituent))
        } else {
            t
        }
    }

    pub(crate) fn is_coercible_under_double_equals(&self, source: TypeId, target: TypeId) -> bool {
        self.flags(source) & (tf::NUMBER | tf::STRING | tf::BOOLEAN_LITERAL) != 0
            && self.flags(target) & (tf::NUMBER | tf::STRING | tf::BOOLEAN) != 0
    }

    pub(crate) fn contains_missing_type(&self, t: TypeId) -> bool {
        let first = if self.flags(t) & tf::UNION != 0 { self.types_of(t)[0] } else { t };
        first == self.intrinsics.missing
    }

    pub(crate) fn contains_undefined_type(&self, t: TypeId) -> bool {
        let first = if self.flags(t) & tf::UNION != 0 { self.types_of(t)[0] } else { t };
        self.flags(first) & tf::UNDEFINED != 0
    }

    pub(crate) fn recombine_unknown_type(&self, t: TypeId) -> TypeId {
        if t == self.intrinsics.unknown_union {
            self.intrinsics.unknown
        } else {
            t
        }
    }

    pub(crate) fn get_optional_type(&mut self, t: TypeId, is_property: bool) -> TypeId {
        let missing = if is_property { self.intrinsics.undefined_or_missing } else { self.intrinsics.undefined };
        if t == missing || self.flags(t) & tf::UNION != 0 && self.types_of(t)[0] == missing {
            t
        } else {
            self.get_union_type(&[t, missing])
        }
    }

    pub(crate) fn convert_auto_to_any(&self, t: TypeId) -> TypeId {
        if t == self.intrinsics.auto {
            self.intrinsics.any
        } else if t == self.auto_array_type {
            self.any_array_type
        } else {
            t
        }
    }

    pub(crate) fn get_type_facts(&mut self, t: TypeId, mask: u32) -> u32 {
        self.get_type_facts_worker(t, mask) & mask
    }

    pub(crate) fn has_type_facts(&mut self, t: TypeId, mask: u32) -> bool {
        self.get_type_facts(t, mask) != 0
    }

    fn get_type_facts_worker(&mut self, mut t: TypeId, needed: u32) -> u32 {
        if self.flags(t) & (tf::INTERSECTION | tf::INSTANTIABLE) != 0 {
            t = match self.get_base_constraint_of_type(t) {
                0 => self.intrinsics.unknown,
                constraint => constraint,
            };
        }
        let flags = self.flags(t);
        let strict = self.strict_null_checks();
        let pick = |a: u32, b: u32| if strict { a } else { b };
        if flags & (tf::STRING | tf::STRING_MAPPING) != 0 {
            return pick(facts::STRING_STRICT_FACTS, facts::STRING_FACTS);
        }
        if flags & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL) != 0 {
            let empty = flags & tf::STRING_LITERAL != 0
                && matches!(self.literal_value(t), Some(LiteralValue::String(s)) if self.atoms.get(*s).is_empty());
            return if empty {
                pick(facts::EMPTY_STRING_STRICT_FACTS, facts::EMPTY_STRING_FACTS)
            } else {
                pick(facts::NON_EMPTY_STRING_STRICT_FACTS, facts::NON_EMPTY_STRING_FACTS)
            };
        }
        if flags & (tf::NUMBER | tf::ENUM) != 0 {
            return pick(facts::NUMBER_STRICT_FACTS, facts::NUMBER_FACTS);
        }
        if flags & tf::NUMBER_LITERAL != 0 {
            let zero = matches!(self.literal_value(t), Some(LiteralValue::Number(n)) if *n == 0.0);
            return if zero {
                pick(facts::ZERO_NUMBER_STRICT_FACTS, facts::ZERO_NUMBER_FACTS)
            } else {
                pick(facts::NON_ZERO_NUMBER_STRICT_FACTS, facts::NON_ZERO_NUMBER_FACTS)
            };
        }
        if flags & tf::BIG_INT != 0 {
            return pick(facts::BIG_INT_STRICT_FACTS, facts::BIG_INT_FACTS);
        }
        if flags & tf::BIG_INT_LITERAL != 0 {
            let zero = self.is_zero_big_int(t);
            return if zero {
                pick(facts::ZERO_BIG_INT_STRICT_FACTS, facts::ZERO_BIG_INT_FACTS)
            } else {
                pick(facts::NON_ZERO_BIG_INT_STRICT_FACTS, facts::NON_ZERO_BIG_INT_FACTS)
            };
        }
        if flags & tf::BOOLEAN != 0 {
            return pick(facts::BOOLEAN_STRICT_FACTS, facts::BOOLEAN_FACTS);
        }
        if flags & tf::BOOLEAN_LIKE != 0 {
            let is_false = t == self.intrinsics.false_ || t == self.intrinsics.regular_false;
            return if is_false {
                pick(facts::FALSE_STRICT_FACTS, facts::FALSE_FACTS)
            } else {
                pick(facts::TRUE_STRICT_FACTS, facts::TRUE_FACTS)
            };
        }
        if flags & tf::OBJECT != 0 {
            let possible = pick(
                facts::EMPTY_OBJECT_STRICT_FACTS | facts::FUNCTION_STRICT_FACTS | facts::OBJECT_STRICT_FACTS,
                facts::EMPTY_OBJECT_FACTS | facts::FUNCTION_FACTS | facts::OBJECT_FACTS,
            );
            if needed & possible == 0 {
                return 0;
            }
            return if self.object_flags(t) & of::ANONYMOUS != 0 && self.is_empty_object_type(t) {
                pick(facts::EMPTY_OBJECT_STRICT_FACTS, facts::EMPTY_OBJECT_FACTS)
            } else if self.is_function_object_type(t) {
                pick(facts::FUNCTION_STRICT_FACTS, facts::FUNCTION_FACTS)
            } else {
                pick(facts::OBJECT_STRICT_FACTS, facts::OBJECT_FACTS)
            };
        }
        if flags & tf::VOID != 0 {
            return facts::VOID_FACTS;
        }
        if flags & tf::UNDEFINED != 0 {
            return facts::UNDEFINED_FACTS;
        }
        if flags & tf::NULL != 0 {
            return facts::NULL_FACTS;
        }
        if flags & tf::ES_SYMBOL_LIKE != 0 {
            return pick(facts::SYMBOL_STRICT_FACTS, facts::SYMBOL_FACTS);
        }
        if flags & tf::NON_PRIMITIVE != 0 {
            return pick(facts::OBJECT_STRICT_FACTS, facts::OBJECT_FACTS);
        }
        if flags & tf::NEVER != 0 {
            return 0;
        }
        if flags & tf::UNION != 0 {
            let mut result = 0;
            for constituent in self.types_of(t) {
                result |= self.get_type_facts_worker(constituent, needed);
            }
            return result;
        }
        if flags & tf::INTERSECTION != 0 {
            let ignore_objects = self.maybe_type_of_kind(t, tf::PRIMITIVE);
            let mut ored = 0;
            let mut anded = facts::ALL;
            for constituent in self.types_of(t) {
                if !(ignore_objects && self.flags(constituent) & tf::OBJECT != 0) {
                    let f = self.get_type_facts_worker(constituent, needed);
                    ored |= f;
                    anded &= f;
                }
            }
            return ored & facts::OR_FACTS_MASK | anded & facts::AND_FACTS_MASK;
        }
        facts::UNKNOWN_FACTS
    }

    fn is_zero_big_int(&self, t: TypeId) -> bool {
        matches!(self.literal_value(t), Some(LiteralValue::BigInt(_, base10)) if self.atoms.get(*base10) == [u16::from(b'0')])
    }

    pub(crate) fn is_function_object_type(&mut self, t: TypeId) -> bool {
        if self.object_flags(t) & of::EVOLVING_ARRAY != 0 {
            return false;
        }
        let resolved = self.resolve_structured_type_members(t);
        if !resolved.call_signatures.is_empty() || !resolved.construct_signatures.is_empty() {
            return true;
        }
        let bind = self.atom("bind");
        self.table_get(resolved.members, bind) != 0 && self.is_type_subtype_of(t, self.global_function_type)
    }

    pub(crate) fn get_type_with_facts(&mut self, t: TypeId, include: u32) -> TypeId {
        self.filter_type(t, |c, constituent| c.has_type_facts(constituent, include))
    }

    pub(crate) fn get_adjusted_type_with_facts(&mut self, t: TypeId, wanted: u32) -> TypeId {
        let source = if self.strict_null_checks() && self.flags(t) & tf::UNKNOWN != 0 { self.intrinsics.unknown_union } else { t };
        let filtered = self.get_type_with_facts(source, wanted);
        let reduced = self.recombine_unknown_type(filtered);
        if self.strict_null_checks() {
            let (null, undefined) = (self.intrinsics.null, self.intrinsics.undefined);
            match wanted {
                facts::NE_UNDEFINED => {
                    return self.remove_nullable_by_intersection(reduced, facts::EQ_UNDEFINED, facts::EQ_NULL, facts::IS_NULL, null);
                }
                facts::NE_NULL => {
                    return self.remove_nullable_by_intersection(reduced, facts::EQ_NULL, facts::EQ_UNDEFINED, facts::IS_UNDEFINED, undefined);
                }
                facts::NE_UNDEFINED_OR_NULL | facts::TRUTHY => {
                    return self.map_type(reduced, |c, constituent| {
                        if c.has_type_facts(constituent, facts::EQ_UNDEFINED_OR_NULL) {
                            c.get_global_non_nullable_type_instantiation(constituent)
                        } else {
                            constituent
                        }
                    });
                }
                _ => {}
            }
        }
        reduced
    }

    fn remove_nullable_by_intersection(&mut self, t: TypeId, target: u32, other: u32, includes_other: u32, other_type: TypeId) -> TypeId {
        let present = self.get_type_facts(t, facts::EQ_UNDEFINED | facts::EQ_NULL | facts::IS_UNDEFINED | facts::IS_NULL);
        if present & target == 0 {
            return t;
        }
        let empty = self.intrinsics.empty_object;
        let empty_and_other = self.get_union_type(&[empty, other_type]);
        self.map_type(t, |c, constituent| {
            if c.has_type_facts(constituent, target) {
                let second = if present & includes_other == 0 && c.has_type_facts(constituent, other) { empty_and_other } else { empty };
                c.get_intersection_type(&[constituent, second])
            } else {
                constituent
            }
        })
    }

    pub(crate) fn get_global_non_nullable_type_instantiation(&mut self, t: TypeId) -> TypeId {
        let symbol = self.get_global_symbol("NonNullable", sf::TYPE_ALIAS, false);
        if symbol != 0 {
            return self.get_type_alias_instantiation(symbol, Some(vec![t].into()), 0, None);
        }
        let empty = self.intrinsics.empty_object;
        self.get_intersection_type(&[t, empty])
    }

    pub(crate) fn get_non_nullable_type(&mut self, t: TypeId) -> TypeId {
        if self.strict_null_checks() {
            self.get_adjusted_type_with_facts(t, facts::NE_UNDEFINED_OR_NULL)
        } else {
            t
        }
    }

    pub(crate) fn get_non_nullable_type_if_needed(&mut self, t: TypeId) -> TypeId {
        if self.has_type_facts(t, facts::IS_UNDEFINED_OR_NULL) {
            self.get_non_nullable_type(t)
        } else {
            t
        }
    }

    pub(crate) fn get_assignment_reduced_type(&mut self, declared: TypeId, assigned: TypeId) -> TypeId {
        if declared == assigned {
            return declared;
        }
        if self.flags(assigned) & tf::NEVER != 0 {
            return assigned;
        }
        let key = format!("A{declared},{assigned}");
        if let Some(&cached) = self.flow.cached_types.get(&key) {
            return cached;
        }
        let filtered = self.filter_type(declared, |c, t| c.type_maybe_assignable_to(assigned, t));
        let reduced = if self.flags(assigned) & tf::BOOLEAN_LITERAL != 0 && self.is_fresh_literal_type(assigned) {
            self.map_type(filtered, |c, t| c.get_fresh_type_of_literal_type(t))
        } else {
            filtered
        };
        let result = if self.is_type_assignable_to(assigned, reduced) { reduced } else { declared };
        self.flow.cached_types.insert(key, result);
        result
    }

    fn type_maybe_assignable_to(&mut self, source: TypeId, target: TypeId) -> bool {
        if self.flags(source) & tf::UNION == 0 {
            return self.is_type_assignable_to(source, target);
        }
        for t in self.types_of(source) {
            if self.is_type_assignable_to(t, target) {
                return true;
            }
        }
        false
    }

    // ---- what was assigned ------------------------------------------------------------------

    pub(crate) fn get_initial_type(&mut self, node: Node) -> TypeId {
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let initializer = self.initializer(node);
            if initializer.is_some() {
                return match self.node_links(initializer).resolved_type {
                    Some(t) => t,
                    None => self.get_type_of_expression(initializer),
                };
            }
            let statement = self.parent(self.parent(node));
            if self.kind(statement) == k::FOR_IN_STATEMENT {
                return self.intrinsics.string;
            }
            if self.kind(statement) == k::FOR_OF_STATEMENT {
                let t = self.check_right_hand_side_of_for_of(statement);
                return if t == 0 { self.intrinsics.error } else { t };
            }
            return self.intrinsics.error;
        }
        let pattern = self.parent(node);
        let declaration = self.parent(pattern);
        let parent_type = self.get_initial_type(declaration);
        let t = if self.kind(pattern) == k::OBJECT_BINDING_PATTERN {
            let name = self.child(node, F::PropertyName);
            let name = if name.is_some() { name } else { self.name(node) };
            self.destructured_property_type(parent_type, name)
        } else if self.child(node, F::DotDotDotToken).is_none() {
            let index = self.elements(pattern, F::Elements).iter().position(|&e| e == node).unwrap_or(0);
            self.destructured_element_type(parent_type, index)
        } else {
            self.destructured_spread_type(parent_type)
        };
        let initializer = self.initializer(node);
        self.type_with_default(t, initializer)
    }

    fn type_with_default(&mut self, t: TypeId, default: Node) -> TypeId {
        if default.is_none() {
            return t;
        }
        let defined = self.get_non_undefined_type(t);
        let other = self.get_type_of_expression(default);
        self.get_union_type(&[defined, other])
    }

    fn destructured_property_type(&mut self, t: TypeId, name: Node) -> TypeId {
        let name_type = self.get_literal_type_from_property_name(name);
        if !self.is_type_usable_as_property_name(name_type) {
            return self.intrinsics.error;
        }
        let text = self.get_property_name_from_type(name_type);
        if let Some(t) = self.get_type_of_property_of_type(t, text) {
            return t;
        }
        match self.get_applicable_index_info_for_name(t, text) {
            Some(info) => {
                let value = self.index_infos[info as usize].type_;
                self.include_undefined_in_index_signature(value)
            }
            None => self.intrinsics.error,
        }
    }

    fn destructured_element_type(&mut self, t: TypeId, index: usize) -> TypeId {
        if self.every_type(t, |c, t| c.is_tuple_like_type(t)) {
            if let Some(element) = self.get_tuple_element_type(t, index) {
                return element;
            }
        }
        let undefined = self.intrinsics.undefined;
        let element = self.check_iterated_type_or_element_type(65, t, undefined, Node::NONE);
        if element == 0 {
            return self.intrinsics.error;
        }
        self.include_undefined_in_index_signature(element)
    }

    fn destructured_spread_type(&mut self, t: TypeId) -> TypeId {
        let undefined = self.intrinsics.undefined;
        let element = self.check_iterated_type_or_element_type(65, t, undefined, Node::NONE);
        let element = if element == 0 { self.intrinsics.error } else { element };
        self.create_array_type(element, false)
    }

    pub(crate) fn get_assigned_type(&mut self, node: Node) -> TypeId {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::FOR_IN_STATEMENT => self.intrinsics.string,
            k::FOR_OF_STATEMENT => {
                let t = self.check_right_hand_side_of_for_of(parent);
                if t == 0 {
                    self.intrinsics.error
                } else {
                    t
                }
            }
            k::BINARY_EXPRESSION => {
                let grandparent = self.parent(parent);
                let destructuring_default = self.kind(grandparent) == k::ARRAY_LITERAL_EXPRESSION
                    && self.is_destructuring_assignment_target(grandparent)
                    || self.kind(grandparent) == k::PROPERTY_ASSIGNMENT && self.is_destructuring_assignment_target(self.parent(grandparent));
                let right = self.child(parent, F::Right);
                if destructuring_default {
                    let assigned = self.get_assigned_type(parent);
                    self.type_with_default(assigned, right)
                } else {
                    self.get_type_of_expression(right)
                }
            }
            k::DELETE_EXPRESSION => self.intrinsics.undefined,
            k::ARRAY_LITERAL_EXPRESSION => {
                let index = self.elements(parent, F::Elements).iter().position(|&e| e == node).unwrap_or(0);
                let assigned = self.get_assigned_type(parent);
                self.destructured_element_type(assigned, index)
            }
            k::SPREAD_ELEMENT => {
                let array = self.parent(parent);
                let assigned = self.get_assigned_type(array);
                self.destructured_spread_type(assigned)
            }
            k::PROPERTY_ASSIGNMENT => self.assigned_property_type(parent),
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let t = self.assigned_property_type(parent);
                let default = self.child(parent, F::ObjectAssignmentInitializer);
                self.type_with_default(t, default)
            }
            _ => self.intrinsics.error,
        }
    }

    fn assigned_property_type(&mut self, property: Node) -> TypeId {
        let literal = self.parent(property);
        let assigned = self.get_assigned_type(literal);
        let name = self.name(property);
        self.destructured_property_type(assigned, name)
    }

    fn is_destructuring_assignment_target(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(parent) == k::BINARY_EXPRESSION && self.child(parent, F::Left) == node
            || self.kind(parent) == k::FOR_OF_STATEMENT && self.initializer(parent) == node
    }

    pub(crate) fn is_empty_array_assignment(&mut self, node: Node) -> bool {
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let initializer = self.initializer(node);
            if initializer.is_some() && self.is_empty_array_literal(initializer) {
                return true;
            }
        }
        if self.kind(node) != k::BINDING_ELEMENT {
            let parent = self.parent(node);
            if self.kind(parent) == k::BINARY_EXPRESSION {
                let right = self.child(parent, F::Right);
                return self.is_empty_array_literal(right);
            }
        }
        false
    }

    pub(crate) fn is_empty_array_literal(&self, node: Node) -> bool {
        let expression = self.skip_parentheses(node);
        self.kind(expression) == k::ARRAY_LITERAL_EXPRESSION && self.elements(expression, F::Elements).is_empty()
    }

    pub(crate) fn get_reference_candidate(&self, node: Node) -> Node {
        match self.kind(node) {
            k::PARENTHESIZED_EXPRESSION => self.get_reference_candidate(self.expression(node)),
            k::BINARY_EXPRESSION => match self.operator(node) {
                k::EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN => {
                    self.get_reference_candidate(self.child(node, F::Left))
                }
                k::COMMA_TOKEN => self.get_reference_candidate(self.child(node, F::Right)),
                _ => node,
            },
            _ => node,
        }
    }

    fn get_reference_root(&self, node: Node) -> Node {
        let parent = self.parent(node);
        let goes_up = self.kind(parent) == k::PARENTHESIZED_EXPRESSION
            || self.kind(parent) == k::BINARY_EXPRESSION
                && (self.operator(parent) == k::EQUALS_TOKEN && self.child(parent, F::Left) == node
                    || self.operator(parent) == k::COMMA_TOKEN && self.child(parent, F::Right) == node);
        if goes_up {
            self.get_reference_root(parent)
        } else {
            node
        }
    }

    pub(crate) fn get_switch_clause_types(&mut self, statement: Node) -> Vec<TypeId> {
        if let Some(types) = &self.node_links(statement).switch_types {
            return types.to_vec();
        }
        let block = self.child(statement, F::CaseBlock);
        let mut types = Vec::new();
        for clause in self.elements(block, F::Clauses) {
            types.push(if self.kind(clause) == k::CASE_CLAUSE {
                let expression = self.expression(clause);
                let t = self.get_type_of_expression(expression);
                self.get_regular_type_of_literal_type(t)
            } else {
                self.intrinsics.never
            });
        }
        self.node_links_mut(statement).switch_types = Some(types.clone().into());
        types
    }

    // ---- evolving arrays -------------------------------------------------------------------

    pub(crate) fn get_evolving_array_type(&mut self, element: TypeId) -> TypeId {
        if let Some(&t) = self.flow.evolving.get(&element) {
            return t;
        }
        let t = self.create_object_type(of::EVOLVING_ARRAY, 0);
        self.flow.evolving_elements.insert(t, element);
        self.flow.evolving.insert(element, t);
        t
    }

    pub(crate) fn add_evolving_array_element_type(&mut self, evolving: TypeId, node: Node) -> TypeId {
        let context_free = self.get_context_free_type_of_expression(node);
        let base = self.get_base_type_of_literal_type(context_free);
        let element = self.get_regular_type_of_object_literal(base);
        let current = self.flow.evolving_elements[&evolving];
        if self.is_type_subset_of(element, current) {
            evolving
        } else {
            let union = self.get_union_type(&[current, element]);
            self.get_evolving_array_type(union)
        }
    }

    pub(crate) fn finalize_evolving_array_type(&mut self, t: TypeId) -> TypeId {
        if self.object_flags(t) & of::EVOLVING_ARRAY == 0 {
            return t;
        }
        if let Some(&array) = self.flow.final_arrays.get(&t) {
            return array;
        }
        let element = self.flow.evolving_elements[&t];
        let array = if self.flags(element) & tf::NEVER != 0 {
            self.auto_array_type
        } else {
            let element = if self.flags(element) & tf::UNION != 0 {
                let types = self.types_of(element);
                self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0)
            } else {
                element
            };
            self.create_array_type(element, false)
        };
        self.flow.final_arrays.insert(t, array);
        array
    }

    pub(crate) fn get_element_type_of_evolving_array_type(&mut self, t: TypeId) -> TypeId {
        if self.object_flags(t) & of::EVOLVING_ARRAY != 0 {
            self.flow.evolving_elements[&t]
        } else {
            self.intrinsics.never
        }
    }

    pub(crate) fn is_evolving_array_type_list(&self, types: &[TypeId]) -> bool {
        let mut any = false;
        for &t in types {
            if self.flags(t) & tf::NEVER == 0 {
                if self.object_flags(t) & of::EVOLVING_ARRAY == 0 {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    pub(crate) fn is_evolving_array_operation_target(&mut self, node: Node) -> bool {
        let root = self.get_reference_root(node);
        let parent = self.parent(root);
        if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.name(parent);
            let text = String::from_utf16_lossy(self.text_u16(name));
            if text == "length"
                || self.kind(self.parent(parent)) == k::CALL_EXPRESSION
                    && self.kind(name) == k::IDENTIFIER
                    && (text == "push" || text == "unshift")
            {
                return true;
            }
        }
        if self.kind(parent) == k::ELEMENT_ACCESS_EXPRESSION && self.expression(parent) == root {
            let outer = self.parent(parent);
            if self.kind(outer) == k::BINARY_EXPRESSION
                && self.operator(outer) == k::EQUALS_TOKEN
                && self.child(outer, F::Left) == parent
                && self.assignment_target(outer).is_none()
            {
                let index = self.child(parent, F::ArgumentExpression);
                let index_type = self.get_type_of_expression(index);
                return self.is_type_assignable_to_kind(index_type, tf::NUMBER_LIKE);
            }
        }
        false
    }

    pub(crate) fn is_non_null_access(&self, node: Node) -> bool {
        u::is_access_expression(self.tree(node), node.id) && self.kind(self.expression(node)) == k::NON_NULL_EXPRESSION
    }

    pub(crate) fn is_empty_anonymous_object_type(&mut self, t: TypeId) -> bool {
        if self.object_flags(t) & of::ANONYMOUS == 0 {
            return false;
        }
        if self.resolved_of(t).is_some_and(|r| self.is_empty_resolved(&r)) {
            return true;
        }
        let symbol = self.ty(t).symbol;
        symbol != 0 && self.symbol(symbol).flags & sf::TYPE_LITERAL != 0 && {
            let members = self.get_members_of_symbol(symbol);
            self.table_len(members) == 0
        }
    }

    pub(crate) fn is_empty_resolved(&self, resolved: &Resolved) -> bool {
        resolved.properties.is_empty()
            && resolved.call_signatures.is_empty()
            && resolved.construct_signatures.is_empty()
            && resolved.index_infos.is_empty()
    }

    pub(crate) fn is_empty_object_type(&mut self, t: TypeId) -> bool {
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            if self.is_generic_mapped_type(t) {
                return false;
            }
            let resolved = self.resolve_structured_type_members(t);
            return self.is_empty_resolved(&resolved);
        }
        if flags & tf::NON_PRIMITIVE != 0 {
            return true;
        }
        if flags & tf::UNION != 0 {
            for c in self.types_of(t) {
                if self.is_empty_object_type(c) {
                    return true;
                }
            }
            return false;
        }
        if flags & tf::INTERSECTION != 0 {
            for c in self.types_of(t) {
                if !self.is_empty_object_type(c) {
                    return false;
                }
            }
            return true;
        }
        false
    }

    /// The type a reference is narrowed from: constraints stand in for type parameters where
    /// their members matter.
    pub(crate) fn get_narrowable_type_for_reference(&mut self, mut t: TypeId, reference: Node, check_mode: u32) -> TypeId {
        if self.is_no_infer_type(t) {
            t = self.no_infer_base_type(t);
        }
        if check_mode & 2 != 0 {
            return t;
        }
        let mut generic = false;
        for constituent in self.constituents(t) {
            generic = generic || self.is_generic_type_with_union_constraint(constituent);
        }
        if generic && (self.is_constraint_position(t, reference) || self.has_contextual_type_with_no_generic_types(reference, check_mode)) {
            return self.map_type(t, |c, constituent| c.get_base_constraint_or_type(constituent));
        }
        t
    }

    fn has_contextual_type_with_no_generic_types(&mut self, node: Node, check_mode: u32) -> bool {
        if !matches!(self.kind(node), k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            return false;
        }
        let parent = self.parent(node);
        if matches!(self.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT) && self.child(parent, F::TagName) == node {
            return false;
        }
        let flags = if check_mode & crate::generated::flags::check_mode::REST_BINDING_ELEMENT != 0 {
            super::contextual::context_flags::SKIP_BINDING_PATTERNS
        } else {
            0
        };
        match self.get_contextual_type(node, flags) {
            Some(contextual) => !self.is_generic_type(contextual),
            None => false,
        }
    }

    fn is_generic_type_with_union_constraint(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|c| self.is_generic_type_with_union_constraint(c));
        }
        self.flags(t) & tf::INSTANTIABLE != 0 && {
            let constraint = self.get_base_constraint_or_type(t);
            self.flags(constraint) & (tf::NULLABLE | tf::UNION) != 0
        }
    }

    fn is_constraint_position(&mut self, t: TypeId, node: Node) -> bool {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME => true,
            k::CALL_EXPRESSION | k::NEW_EXPRESSION => self.expression(parent) == node,
            k::ELEMENT_ACCESS_EXPRESSION => {
                self.expression(parent) == node
                    && !(self.constituents(t).into_iter().any(|c| self.is_generic_type_without_nullable_constraint(c)) && {
                        let argument = self.child(parent, F::ArgumentExpression);
                        let index = self.get_type_of_expression(argument);
                        self.is_generic_index_type(index)
                    })
            }
            _ => false,
        }
    }

    fn is_generic_type_without_nullable_constraint(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|c| self.is_generic_type_without_nullable_constraint(c));
        }
        self.flags(t) & tf::INSTANTIABLE != 0 && {
            let constraint = self.get_base_constraint_or_type(t);
            !self.maybe_type_of_kind(constraint, tf::NULLABLE)
        }
    }

    pub(crate) fn is_flow_condition(&self, flags: u32) -> bool {
        flags & ff::CONDITION != 0
    }
}
