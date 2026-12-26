//! The checks of control flow statements.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::chars::skip_trivia;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_facts as facts, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn check_if_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let expression = self.expression(node);
        let t = self.check_truthiness_expression(expression, 0);
        let then = self.child(node, F::ThenStatement);
        self.check_testing_known_truthy_callable_or_awaitable_or_enum_member_type(expression, t, then);
        self.check_source_element(then);
        if self.kind(then) == k::EMPTY_STATEMENT {
            self.error(then, d::The_body_of_an_if_statement_cannot_be_the_empty_statement, &[]);
        }
        let otherwise = self.child(node, F::ElseStatement);
        self.check_source_element(otherwise);
    }

    fn is_logical_or_coalescing_binary_expression(&self, node: Node) -> bool {
        self.kind(node) == k::BINARY_EXPRESSION
            && matches!(self.operator(node), k::AMPERSAND_AMPERSAND_TOKEN | k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
    }

    pub(crate) fn check_testing_known_truthy_callable_or_awaitable_or_enum_member_type(&mut self, condition: Node, t: TypeId, body: Node) {
        if !self.strict_null_checks() {
            return;
        }
        self.check_known_truthy_chain(condition, t, body);
    }

    fn check_known_truthy_chain(&mut self, condition: Node, condition_type: TypeId, body: Node) {
        let mut current = self.skip_parentheses(condition);
        self.check_known_truthy(current, condition_type, body);
        while self.kind(current) == k::BINARY_EXPRESSION && matches!(self.operator(current), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN) {
            let left = self.child(current, F::Left);
            current = self.skip_parentheses(left);
            self.check_known_truthy(current, condition_type, body);
        }
    }

    fn check_known_truthy(&mut self, condition: Node, condition_type: TypeId, body: Node) {
        let location = if self.is_logical_or_coalescing_binary_expression(condition) {
            let right = self.child(condition, F::Right);
            self.skip_parentheses(right)
        } else {
            condition
        };
        if self.is_in_js_file(location) {
            self.unported("truthiness tests in JavaScript");
        }
        if self.is_logical_or_coalescing_binary_expression(location) {
            self.check_known_truthy_chain(location, condition_type, body);
            return;
        }
        let t = if location == condition { condition_type } else { self.check_expression(location, 0) };
        if self.flags(t) & tf::ENUM_LITERAL != 0 && self.kind(location) == k::PROPERTY_ACCESS_EXPRESSION {
            let expression = self.expression(location);
            let symbol = self.node_links(expression).resolved_symbol.unwrap_or(self.unknown_symbol);
            if self.symbol(symbol).flags & sf::ENUM != 0 {
                let value = self.has_type_facts(t, facts::TRUTHY);
                let text: Vec<u16> = super::declared::utf16(if value { "true" } else { "false" });
                self.error(location, d::This_condition_will_always_return_0, &[&text]);
                return;
            }
        }
        let cast = self.kind(location) == k::PROPERTY_ACCESS_EXPRESSION
            && matches!(self.kind(self.expression(location)), k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION);
        if !self.has_type_facts(t, facts::TRUTHY) || cast {
            return;
        }
        let call_signatures = self.get_signatures_of_type(t, false);
        let is_promise = self.get_awaited_type_of_promise(t).is_some();
        if call_signatures.is_empty() && !is_promise {
            return;
        }
        let tested_node = match self.kind(location) {
            k::IDENTIFIER => location,
            k::PROPERTY_ACCESS_EXPRESSION => self.name(location),
            _ => Node::NONE,
        };
        let tested_symbol = if tested_node.is_some() { self.symbol_of_tested_name(tested_node) } else { 0 };
        if tested_symbol == 0 && !is_promise {
            return;
        }
        let parent = self.parent(condition);
        let used = tested_symbol != 0 && self.kind(parent) == k::BINARY_EXPRESSION && self.is_symbol_used_in_binary_expression_chain(parent, tested_symbol)
            || tested_symbol != 0 && body.is_some() && self.is_symbol_used_in_condition_body(condition, body, tested_node, tested_symbol);
        if !used {
            if is_promise {
                self.unported("errorAndMaybeSuggestAwait");
            } else {
                self.error(location, d::This_condition_will_always_return_true_since_this_function_is_always_defined_Did_you_mean_to_call_it_instead, &[]);
            }
        }
    }

    /// `getSymbolAtLocation` of a name in an expression.
    fn symbol_of_tested_name(&mut self, name: Node) -> SymbolId {
        let parent = self.parent(name);
        match self.kind(parent) {
            k::PROPERTY_ACCESS_EXPRESSION if self.name(parent) == name => {
                if self.node_links(parent).resolved_symbol.is_none() {
                    self.check_expression(parent, 0);
                }
                self.node_links(parent).resolved_symbol.unwrap_or(0)
            }
            _ if self.kind(name) == k::IDENTIFIER => {
                let symbol = self.get_resolved_symbol(name);
                if symbol == self.unknown_symbol {
                    0
                } else {
                    symbol
                }
            }
            _ => 0,
        }
    }

    fn children_of(&self, node: Node) -> Vec<Node> {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |child| {
            children.push(self.at(node, child));
            false
        });
        children
    }

    fn any_identifier_is(&mut self, node: Node, symbol: SymbolId) -> bool {
        for child in self.children_of(node) {
            if self.kind(child) == k::IDENTIFIER && self.symbol_of_tested_name(child) == symbol {
                return true;
            }
            if self.any_identifier_is(child, symbol) {
                return true;
            }
        }
        false
    }

    fn is_symbol_used_in_binary_expression_chain(&mut self, mut node: Node, symbol: SymbolId) -> bool {
        while self.kind(node) == k::BINARY_EXPRESSION && self.operator(node) == k::AMPERSAND_AMPERSAND_TOKEN {
            let right = self.child(node, F::Right);
            if self.any_identifier_is(right, symbol) {
                return true;
            }
            node = self.parent(node);
        }
        false
    }

    fn is_symbol_used_in_condition_body(&mut self, expression: Node, body: Node, tested_node: Node, tested_symbol: SymbolId) -> bool {
        for child in self.children_of(body) {
            if self.kind(child) == k::IDENTIFIER && self.symbol_of_tested_name(child) == tested_symbol {
                if self.kind(expression) == k::IDENTIFIER
                    || self.kind(tested_node) == k::IDENTIFIER && self.kind(self.parent(tested_node)) == k::BINARY_EXPRESSION
                {
                    return true;
                }
                let mut tested = self.parent(tested_node);
                let mut current = self.parent(child);
                while tested.is_some() && current.is_some() {
                    let (a, b) = (self.kind(tested), self.kind(current));
                    if a == k::IDENTIFIER && b == k::IDENTIFIER || a == k::THIS_KEYWORD && b == k::THIS_KEYWORD {
                        return self.symbol_of_tested_name(tested) == self.symbol_of_tested_name(current);
                    } else if a == k::PROPERTY_ACCESS_EXPRESSION && b == k::PROPERTY_ACCESS_EXPRESSION {
                        let (x, y) = (self.name(tested), self.name(current));
                        if self.symbol_of_tested_name(x) != self.symbol_of_tested_name(y) {
                            return false;
                        }
                        current = self.expression(current);
                        tested = self.expression(tested);
                    } else if a == k::CALL_EXPRESSION && b == k::CALL_EXPRESSION {
                        current = self.expression(current);
                        tested = self.expression(tested);
                    } else {
                        return false;
                    }
                }
            }
            if self.is_symbol_used_in_condition_body(expression, child, tested_node, tested_symbol) {
                return true;
            }
        }
        false
    }

    pub(crate) fn check_do_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
        let expression = self.expression(node);
        self.check_truthiness_expression(expression, 0);
    }

    pub(crate) fn check_while_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let expression = self.expression(node);
        self.check_truthiness_expression(expression, 0);
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
    }

    pub(crate) fn check_for_statement(&mut self, node: Node) {
        let initializer = self.initializer(node);
        if !self.check_grammar_statement_in_ambient_context(node) && initializer.is_some() && self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            self.check_grammar_variable_declaration_list(initializer);
        }
        if initializer.is_some() {
            if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
                self.check_variable_declaration_list(initializer);
            } else {
                self.check_expression(initializer, 0);
            }
        }
        let condition = self.child(node, F::Condition);
        if condition.is_some() {
            self.check_truthiness_expression(condition, 0);
        }
        let incrementor = self.child(node, F::Incrementor);
        if incrementor.is_some() {
            self.check_expression(incrementor, 0);
        }
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
        if self.node_locals(node) != 0 {
            self.register_for_unused_identifiers_check(node);
        }
    }

    pub(crate) fn check_for_of_statement(&mut self, node: Node) {
        self.check_grammar_for_in_or_for_of_statement(node);
        let container = self.containing_function_or_static_block(node);
        let await_modifier = self.child(node, F::AwaitModifier);
        if await_modifier.is_some() {
            if container.is_some() && self.kind(container) == k::CLASS_STATIC_BLOCK_DECLARATION {
                self.grammar_error_on_node(await_modifier, d::for_await_loops_cannot_be_used_inside_a_class_static_block, &[]);
            } else {
                let flags = self.function_flags(container);
                if flags & 6 == 2 && self.program.options.emit_script_target() < 5 {
                    self.check_external_emit_helpers(node);
                }
            }
        } else if self.program.options.downlevel_iteration && self.program.options.emit_script_target() < 2 {
            self.check_external_emit_helpers(node);
        }
        let initializer = self.initializer(node);
        if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            self.check_variable_declaration_list(initializer);
        } else {
            let iterated = self.check_right_hand_side_of_for_of(node);
            if matches!(self.kind(initializer), k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION) {
                let source = if iterated != 0 { iterated } else { self.intrinsics.error };
                self.check_destructuring_assignment(initializer, source, 0);
            } else {
                let left = self.check_expression(initializer, 0);
                self.check_reference_expression(
                    initializer,
                    d::The_left_hand_side_of_a_for_of_statement_must_be_a_variable_or_a_property_access,
                    d::The_left_hand_side_of_a_for_of_statement_may_not_be_an_optional_property_access,
                );
                if iterated != 0 {
                    let expression = self.expression(node);
                    self.check_type_assignable_to_and_optionally_elaborate(iterated, left, initializer, expression, None);
                }
            }
        }
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
        if self.node_locals(node) != 0 {
            self.register_for_unused_identifiers_check(node);
        }
    }

    pub(crate) fn check_for_in_statement(&mut self, node: Node) {
        self.check_grammar_for_in_or_for_of_statement(node);
        let expression = self.expression(node);
        let right = self.check_expression(expression, 0);
        let right = self.get_non_nullable_type_if_needed(right);
        let initializer = self.initializer(node);
        if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            if let Some(variable) = self.elements(initializer, F::Declarations).first().copied() {
                let name = self.name(variable);
                if u::is_binding_pattern(self.tree(name), name.id) {
                    self.error(name, d::The_left_hand_side_of_a_for_in_statement_cannot_be_a_destructuring_pattern, &[]);
                }
            }
            self.check_variable_declaration_list(initializer);
        } else {
            let left = self.check_expression(initializer, 0);
            if matches!(self.kind(initializer), k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION) {
                self.error(initializer, d::The_left_hand_side_of_a_for_in_statement_cannot_be_a_destructuring_pattern, &[]);
            } else {
                let keys = self.get_index_type_or_string(right);
                if !self.is_type_assignable_to(keys, left) {
                    self.error(initializer, d::The_left_hand_side_of_a_for_in_statement_must_be_of_type_string_or_any, &[]);
                } else {
                    self.check_reference_expression(
                        initializer,
                        d::The_left_hand_side_of_a_for_in_statement_must_be_a_variable_or_a_property_access,
                        d::The_left_hand_side_of_a_for_in_statement_may_not_be_an_optional_property_access,
                    );
                }
            }
        }
        if right == self.intrinsics.never || !self.is_type_assignable_to_kind(right, tf::NON_PRIMITIVE | tf::INSTANTIABLE_NON_PRIMITIVE) {
            let text = self.type_to_string(right);
            self.error(expression, d::The_right_hand_side_of_a_for_in_statement_must_be_of_type_any_an_object_type_or_a_type_parameter_but_here_has_type_0, &[&text]);
        }
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
        if self.node_locals(node) != 0 {
            self.register_for_unused_identifiers_check(node);
        }
    }

    fn get_index_type_or_string(&mut self, t: TypeId) -> TypeId {
        let keys = self.get_index_type(t);
        let keys = self.get_extract_string_type(keys);
        if self.flags(keys) & tf::NEVER != 0 {
            self.intrinsics.string
        } else {
            keys
        }
    }

    pub(crate) fn containing_function_or_static_block(&self, node: Node) -> Node {
        let parent = self.parent(node);
        self.find_ancestor(parent, |c, n| u::is_function_like_or_class_static_block(c.tree(n), n.id))
    }

    pub(crate) fn check_break_or_continue_statement(&mut self, node: Node) {
        if !self.check_grammar_statement_in_ambient_context(node) {
            self.check_grammar_break_or_continue_statement(node);
        }
    }

    fn is_iteration_statement(&self, node: Node, look_in_labels: bool) -> bool {
        match self.kind(node) {
            k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::DO_STATEMENT | k::WHILE_STATEMENT => true,
            k::LABELED_STATEMENT => look_in_labels && self.is_iteration_statement(self.child(node, F::Statement), look_in_labels),
            _ => false,
        }
    }

    fn check_grammar_break_or_continue_statement(&mut self, node: Node) -> bool {
        let is_break = self.kind(node) == k::BREAK_STATEMENT;
        let label = self.child(node, F::Label);
        let mut current = node;
        while current.is_some() {
            if u::is_function_like_or_class_static_block(self.tree(current), current.id) {
                return self.grammar_error_on_node(node, d::Jump_target_cannot_cross_function_boundary, &[]);
            }
            match self.kind(current) {
                k::LABELED_STATEMENT => {
                    let own = self.child(current, F::Label);
                    if label.is_some() && self.text(own) == self.text(label) {
                        let statement = self.child(current, F::Statement);
                        if self.kind(node) == k::CONTINUE_STATEMENT && !self.is_iteration_statement(statement, true) {
                            return self.grammar_error_on_node(node, d::A_continue_statement_can_only_jump_to_a_label_of_an_enclosing_iteration_statement, &[]);
                        }
                        return false;
                    }
                }
                k::SWITCH_STATEMENT => {
                    if is_break && label.is_none() {
                        return false;
                    }
                }
                _ => {
                    if self.is_iteration_statement(current, false) && label.is_none() {
                        return false;
                    }
                }
            }
            current = self.parent(current);
        }
        let message = match (label.is_some(), is_break) {
            (true, true) => d::A_break_statement_can_only_jump_to_a_label_of_an_enclosing_statement,
            (true, false) => d::A_continue_statement_can_only_jump_to_a_label_of_an_enclosing_iteration_statement,
            (false, true) => d::A_break_statement_can_only_be_used_within_an_enclosing_iteration_or_switch_statement,
            (false, false) => d::A_continue_statement_can_only_be_used_within_an_enclosing_iteration_statement,
        };
        self.grammar_error_on_node(node, message, &[])
    }

    pub(crate) fn check_with_statement(&mut self, node: Node) {
        if !self.check_grammar_statement_in_ambient_context(node) && self.node_flags(node) & node_flags::AWAIT_CONTEXT != 0 {
            self.grammar_error_on_first_token(node, d::with_statements_are_not_allowed_in_an_async_function_block);
        }
        let expression = self.expression(node);
        self.check_expression(expression, 0);
        if !self.has_parse_diagnostics(node.file) {
            let start = skip_trivia(self.source(node), self.pos(node) as usize);
            let statement = self.child(node, F::Statement);
            let end = self.pos(statement) as usize;
            self.grammar_error_at(node, start, end - start, d::The_with_statement_is_not_supported_All_symbols_in_a_with_block_will_have_type_any);
        }
    }

    pub(crate) fn check_switch_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let mut first_default = false;
        let mut duplicate_default = false;
        let expression = self.expression(node);
        let expression_type = self.check_expression(expression, 0);
        let block = self.child(node, F::CaseBlock);
        for clause in self.elements(block, F::Clauses) {
            if self.kind(clause) == k::DEFAULT_CLAUSE && !duplicate_default {
                if !first_default {
                    first_default = true;
                } else {
                    self.grammar_error_on_node(clause, d::A_default_clause_cannot_appear_more_than_once_in_a_switch_statement, &[]);
                    duplicate_default = true;
                }
            }
            if self.kind(clause) == k::CASE_CLAUSE {
                let case = self.expression(clause);
                let case_type = self.check_expression(case, 0);
                if !self.is_type_equality_comparable_to(expression_type, case_type) {
                    self.check_type_comparable_to(case_type, expression_type, case, None);
                }
            }
            for statement in self.elements(clause, F::Statements) {
                self.check_source_element(statement);
            }
            if self.program.options.no_fallthrough_cases_in_switch {
                let flow = self.bound(clause).node(clause.id).fallthrough_flow_node;
                if flow != 0 && self.is_reachable_flow_node(clause.file, flow) {
                    self.error(clause, d::Fallthrough_case_in_switch, &[]);
                }
            }
        }
        if self.node_locals(block) != 0 {
            self.register_for_unused_identifiers_check(block);
        }
    }

    pub(crate) fn is_type_equality_comparable_to(&mut self, source: TypeId, target: TypeId) -> bool {
        self.flags(target) & tf::NULLABLE != 0 || self.is_type_comparable_to(source, target)
    }

    pub(crate) fn check_labeled_statement(&mut self, node: Node) {
        if !self.check_grammar_statement_in_ambient_context(node) {
            let label = self.child(node, F::Label);
            let mut current = self.parent(node);
            while current.is_some() {
                if self.is_function_like(current) {
                    break;
                }
                if self.kind(current) == k::LABELED_STATEMENT {
                    let other = self.child(current, F::Label);
                    if self.text(other) == self.text(label) {
                        let text = self.text_u16(label).to_vec();
                        self.grammar_error_on_node(label, d::Duplicate_label_0, &[&text]);
                        break;
                    }
                }
                current = self.parent(current);
            }
        }
        let statement = self.child(node, F::Statement);
        self.check_source_element(statement);
    }

    pub(crate) fn check_throw_statement(&mut self, node: Node) {
        let expression = self.expression(node);
        if !self.check_grammar_statement_in_ambient_context(node)
            && expression.is_some()
            && self.kind(expression) == k::IDENTIFIER
            && self.text_u16(expression).is_empty()
            && !self.has_parse_diagnostics(node.file)
        {
            let start = skip_trivia(self.source(node), self.pos(node) as usize);
            self.grammar_error_at(node, start + "throw".len(), 0, d::Line_break_not_permitted_here);
        }
        if expression.is_some() {
            self.check_expression(expression, 0);
        }
    }

    pub(crate) fn check_try_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let block = self.child(node, F::TryBlock);
        self.check_block(block);
        let catch = self.child(node, F::CatchClause);
        if catch.is_some() {
            let declaration = self.child(catch, F::VariableDeclaration);
            let catch_block = self.child(catch, F::Block);
            if declaration.is_some() {
                self.check_variable_like_declaration(declaration);
                let type_node = self.get_effective_type_annotation_node(declaration);
                let initializer = self.initializer(declaration);
                if type_node.is_some() {
                    let t = self.get_type_from_type_node(type_node);
                    if t != 0 && self.flags(t) & tf::ANY_OR_UNKNOWN == 0 {
                        self.grammar_error_on_first_token(type_node, d::Catch_clause_variable_type_annotation_must_be_any_or_unknown_if_specified);
                    }
                } else if initializer.is_some() {
                    self.grammar_error_on_first_token(initializer, d::Catch_clause_variable_cannot_have_an_initializer);
                } else {
                    let block_locals = self.node_locals(catch_block);
                    let catch_locals = self.node_locals(catch);
                    if block_locals != 0 && catch_locals != 0 {
                        for (name, _) in self.table_entries(catch_locals) {
                            let local = self.table_get(block_locals, name);
                            if local == 0 {
                                continue;
                            }
                            let value = self.symbol(local).value_declaration;
                            if value.is_some() && self.symbol(local).flags & sf::BLOCK_SCOPED_VARIABLE != 0 {
                                let text = self.atoms.get(name).to_vec();
                                self.grammar_error_on_node(value, d::Cannot_redeclare_identifier_0_in_catch_clause, &[&text]);
                            }
                        }
                    }
                }
            }
            self.check_block(catch_block);
        }
        let finally = self.child(node, F::FinallyBlock);
        if finally.is_some() {
            self.check_block(finally);
        }
    }

    fn check_grammar_for_in_or_for_of_statement(&mut self, node: Node) -> bool {
        if self.check_grammar_statement_in_ambient_context(node) {
            return true;
        }
        let await_modifier = if self.kind(node) == k::FOR_OF_STATEMENT { self.child(node, F::AwaitModifier) } else { Node::NONE };
        let in_await = self.node_flags(node) & node_flags::AWAIT_CONTEXT != 0;
        if await_modifier.is_some() && !in_await {
            if self.is_in_top_level_context(node) {
                if !self.has_parse_diagnostics(node.file) {
                    if !self.is_external_module(node.file) {
                        self.error(await_modifier, d::for_await_loops_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module, &[]);
                    }
                    let module_kind = self.program.options.emit_module_kind();
                    if (100..=199).contains(&module_kind) && module_kind != 99 {
                        self.unported("top level for await under Node module kinds");
                    }
                    let allowed = matches!(module_kind, 7 | 99 | 200 | 4) && self.program.options.emit_script_target() >= 4;
                    if !allowed {
                        self.error(await_modifier, d::Top_level_for_await_loops_are_only_allowed_when_the_module_option_is_set_to_es2022_esnext_system_node16_node18_node20_nodenext_or_preserve_and_the_target_option_is_set_to_es2017_or_higher, &[]);
                    }
                }
            } else if !self.has_parse_diagnostics(node.file) {
                let parent = self.parent(node);
                let function = self.find_ancestor(parent, |c, n| c.is_function_like(n));
                let related = if function.is_some() && self.kind(function) != k::CONSTRUCTOR {
                    Some(self.diagnostic_for_node(function, d::Did_you_mean_to_mark_this_function_as_async, &[]))
                } else {
                    None
                };
                let index = self.error(await_modifier, d::for_await_loops_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules, &[]);
                if let Some(related) = related {
                    self.diagnostics[index].related.push(related);
                }
                return true;
            }
        }
        let initializer = self.initializer(node);
        if self.kind(node) == k::FOR_OF_STATEMENT
            && !in_await
            && self.kind(initializer) == k::IDENTIFIER
            && self.text_u16(initializer) == super::declared::utf16("async").as_slice()
        {
            self.grammar_error_on_node(initializer, d::The_left_hand_side_of_a_for_of_statement_may_not_be_async, &[]);
            return false;
        }
        if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST && !self.check_grammar_variable_declaration_list(initializer) {
            let declarations = self.elements(initializer, F::Declarations);
            let Some(&first) = declarations.first() else {
                return false;
            };
            let is_for_in = self.kind(node) == k::FOR_IN_STATEMENT;
            if declarations.len() > 1 {
                let message: Message = if is_for_in {
                    d::Only_a_single_variable_declaration_is_allowed_in_a_for_in_statement
                } else {
                    d::Only_a_single_variable_declaration_is_allowed_in_a_for_of_statement
                };
                return self.grammar_error_on_first_token(declarations[1], message);
            }
            if self.initializer(first).is_some() {
                let message = if is_for_in {
                    d::The_variable_declaration_of_a_for_in_statement_cannot_have_an_initializer
                } else {
                    d::The_variable_declaration_of_a_for_of_statement_cannot_have_an_initializer
                };
                let name = self.name(first);
                return self.grammar_error_on_node(name, message, &[]);
            }
            if self.type_node(first).is_some() {
                let message = if is_for_in {
                    d::The_left_hand_side_of_a_for_in_statement_cannot_use_a_type_annotation
                } else {
                    d::The_left_hand_side_of_a_for_of_statement_cannot_use_a_type_annotation
                };
                return self.grammar_error_on_node(first, message, &[]);
            }
        }
        false
    }

    fn is_in_top_level_context(&self, mut node: Node) -> bool {
        let parent = self.parent(node);
        if self.kind(node) == k::IDENTIFIER && matches!(self.kind(parent), k::CLASS_DECLARATION | k::FUNCTION_DECLARATION) && self.name(parent) == node {
            node = parent;
        }
        let container = u::this_container(self.tree(node), node.id, true, false);
        self.kind(self.at(node, container)) == k::SOURCE_FILE
    }

    pub(crate) fn check_grammar_binding_element(&mut self, node: Node) -> bool {
        let dots = self.child(node, F::DotDotDotToken);
        if dots.is_some() {
            let parent = self.parent(node);
            if self.elements(parent, F::Elements).last() != Some(&node) {
                return self.grammar_error_on_node(node, d::A_rest_element_must_be_last_in_a_destructuring_pattern, &[]);
            }
            self.check_grammar_for_disallowed_trailing_comma(parent, F::Elements, d::A_rest_parameter_or_binding_pattern_may_not_have_a_trailing_comma);
            if self.child(node, F::PropertyName).is_some() {
                let name = self.name(node);
                return self.grammar_error_on_node(name, d::A_rest_element_cannot_have_a_property_name, &[]);
            }
        }
        let initializer = self.initializer(node);
        if dots.is_some() && initializer.is_some() {
            let start = self.pos(initializer) as usize - 1;
            return self.grammar_error_at(node, start, 1, d::A_rest_element_cannot_have_an_initializer);
        }
        false
    }
}
