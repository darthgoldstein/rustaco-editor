//! Statements, and the predicates that tell them apart from declarations.

use super::lists::*;
use super::types::{SIG_AWAIT, SIG_IGNORE_MISSING_OPEN_BRACE, SIG_YIELD};
use super::Parser;
use crate::ast::{bits, flags, NodeId};
use crate::diagnostic::Message;
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::token_is_identifier_or_keyword;
use crate::schema::F;

impl Parser<'_> {
    pub(super) fn parse_block(&mut self, ignore_missing_open_brace: bool, message: Option<Message>) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let open_position = self.scan.token_start;
        let open_parsed = self.parse_expected_with(k::OPEN_BRACE_TOKEN, message, true);
        if open_parsed || ignore_missing_open_brace {
            let multi_line = self.scan.has_preceding_line_break();
            let statements = self.parse_list(BLOCK_STATEMENTS, Self::parse_statement);
            self.parse_expected_matching_brackets(k::OPEN_BRACE_TOKEN, k::CLOSE_BRACE_TOKEN, open_parsed, open_position);
            let node = self.make(k::BLOCK, &[(F::Statements, statements)]);
            self.set_bits(node, bits::MULTI_LINE, multi_line);
            let node = self.finish(node, pos);
            let result = self.with_js_doc(node, has_js_doc);
            if self.token == k::EQUALS_TOKEN {
                self.parse_error_at_current_token(
                    d::Declaration_or_statement_expected_This_follows_a_block_of_statements_so_if_you_intended_to_write_a_destructuring_assignment_you_might_need_to_wrap_the_whole_assignment_in_parentheses,
                    &[],
                );
                self.next_token();
            }
            result
        } else {
            let statements = self.missing_list();
            let node = self.make(k::BLOCK, &[(F::Statements, statements)]);
            let node = self.finish(node, pos);
            self.with_js_doc(node, has_js_doc)
        }
    }

    pub(super) fn parse_function_block(&mut self, signature_flags: u32, message: Option<Message>) -> NodeId {
        let saved_yield = self.in_yield_context();
        self.set_context_flag(signature_flags & SIG_YIELD != 0, flags::YIELD_CONTEXT);
        let saved_await = self.in_await_context();
        self.set_context_flag(signature_flags & SIG_AWAIT != 0, flags::AWAIT_CONTEXT);
        let saved_top_level = self.top_level;
        self.top_level = false;
        let saved_decorator = self.in_decorator_context();
        if saved_decorator {
            self.set_context_flag(false, flags::DECORATOR_CONTEXT);
        }
        let block = self.parse_block(signature_flags & SIG_IGNORE_MISSING_OPEN_BRACE != 0, message);
        if saved_decorator {
            self.set_context_flag(true, flags::DECORATOR_CONTEXT);
        }
        self.top_level = saved_top_level;
        self.set_context_flag(saved_yield, flags::YIELD_CONTEXT);
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        block
    }

    fn parse_empty_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::SEMICOLON_TOKEN);
        let node = self.tree.alloc(k::EMPTY_STATEMENT);
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    /// `( expression )` with the matching-bracket hint.
    fn parse_parenthesized_condition(&mut self) -> NodeId {
        let open_position = self.scan.token_start;
        let open_parsed = self.parse_expected(k::OPEN_PAREN_TOKEN);
        let expression = self.allow_in_and(Self::parse_expression);
        self.parse_expected_matching_brackets(k::OPEN_PAREN_TOKEN, k::CLOSE_PAREN_TOKEN, open_parsed, open_position);
        expression
    }

    fn finish_statement(&mut self, node: NodeId, pos: usize, has_js_doc: bool) -> NodeId {
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    fn parse_if_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::IF_KEYWORD);
        let expression = self.parse_parenthesized_condition();
        let then_statement = self.parse_statement();
        let else_statement = if self.parse_optional(k::ELSE_KEYWORD) { self.parse_statement() } else { 0 };
        let node = self.make(
            k::IF_STATEMENT,
            &[(F::Expression, expression), (F::ThenStatement, then_statement), (F::ElseStatement, else_statement)],
        );
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_do_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::DO_KEYWORD);
        let statement = self.parse_statement();
        self.parse_expected(k::WHILE_KEYWORD);
        let expression = self.parse_parenthesized_condition();
        self.parse_optional(k::SEMICOLON_TOKEN);
        let node = self.make(k::DO_STATEMENT, &[(F::Statement, statement), (F::Expression, expression)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_while_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::WHILE_KEYWORD);
        let expression = self.parse_parenthesized_condition();
        let statement = self.parse_statement();
        let node = self.make(k::WHILE_STATEMENT, &[(F::Expression, expression), (F::Statement, statement)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_for_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::FOR_KEYWORD);
        let await_token = self.parse_optional_token(k::AWAIT_KEYWORD);
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let mut initializer = 0;
        if self.token != k::SEMICOLON_TOKEN {
            let is_declaration = self.token == k::VAR_KEYWORD
                || self.token == k::LET_KEYWORD
                || self.token == k::CONST_KEYWORD
                || (self.token == k::USING_KEYWORD
                    && self.look_ahead(|p| p.next_token_is_binding_identifier_or_start_of_destructuring_on_same_line(true)))
                || (self.token == k::AWAIT_KEYWORD
                    && self.look_ahead(|p| p.next_token_is_using_then_binding_identifier_on_same_line()));
            initializer = if is_declaration {
                self.parse_variable_declaration_list(true)
            } else {
                self.disallow_in_and(Self::parse_expression)
            };
        }
        let is_for_of = if await_token != 0 {
            self.parse_expected(k::OF_KEYWORD)
        } else {
            self.parse_optional(k::OF_KEYWORD)
        };
        let node = if is_for_of {
            let expression = self.allow_in_and(|p| p.parse_assignment_expression_or_higher(true));
            self.parse_expected(k::CLOSE_PAREN_TOKEN);
            let statement = self.parse_statement();
            self.make(
                k::FOR_OF_STATEMENT,
                &[
                    (F::AwaitModifier, await_token),
                    (F::Initializer, initializer),
                    (F::Expression, expression),
                    (F::Statement, statement),
                ],
            )
        } else if self.parse_optional(k::IN_KEYWORD) {
            let expression = self.allow_in_and(Self::parse_expression);
            self.parse_expected(k::CLOSE_PAREN_TOKEN);
            let statement = self.parse_statement();
            self.make(k::FOR_IN_STATEMENT, &[(F::Initializer, initializer), (F::Expression, expression), (F::Statement, statement)])
        } else {
            self.parse_expected(k::SEMICOLON_TOKEN);
            let condition = if self.token != k::SEMICOLON_TOKEN && self.token != k::CLOSE_PAREN_TOKEN {
                self.allow_in_and(Self::parse_expression)
            } else {
                0
            };
            self.parse_expected(k::SEMICOLON_TOKEN);
            let incrementor = if self.token != k::CLOSE_PAREN_TOKEN { self.allow_in_and(Self::parse_expression) } else { 0 };
            self.parse_expected(k::CLOSE_PAREN_TOKEN);
            let statement = self.parse_statement();
            self.make(
                k::FOR_STATEMENT,
                &[(F::Initializer, initializer), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, statement)],
            )
        };
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_break_or_continue_statement(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(if kind == k::BREAK_STATEMENT { k::BREAK_KEYWORD } else { k::CONTINUE_KEYWORD });
        let label = if self.can_parse_semicolon() { 0 } else { self.parse_identifier() };
        self.parse_semicolon();
        let node = self.make(kind, &[(F::Label, label)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_return_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::RETURN_KEYWORD);
        let expression = if self.can_parse_semicolon() { 0 } else { self.allow_in_and(Self::parse_expression) };
        self.parse_semicolon();
        let node = self.make(k::RETURN_STATEMENT, &[(F::Expression, expression)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_with_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::WITH_KEYWORD);
        let expression = self.parse_parenthesized_condition();
        let statement = self.inside(flags::IN_WITH_STATEMENT, Self::parse_statement);
        let node = self.make(k::WITH_STATEMENT, &[(F::Expression, expression), (F::Statement, statement)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_case_or_default_clause(&mut self) -> NodeId {
        let pos = self.node_pos();
        if self.token == k::CASE_KEYWORD {
            let has_js_doc = self.has_preceding_js_doc_comment();
            self.parse_expected(k::CASE_KEYWORD);
            let expression = self.allow_in_and(Self::parse_expression);
            self.parse_expected(k::COLON_TOKEN);
            let statements = self.parse_list(SWITCH_CLAUSE_STATEMENTS, Self::parse_statement);
            let node = self.make(k::CASE_CLAUSE, &[(F::Expression, expression), (F::Statements, statements)]);
            return self.finish_statement(node, pos, has_js_doc);
        }
        self.parse_expected(k::DEFAULT_KEYWORD);
        self.parse_expected(k::COLON_TOKEN);
        let statements = self.parse_list(SWITCH_CLAUSE_STATEMENTS, Self::parse_statement);
        let node = self.make(k::DEFAULT_CLAUSE, &[(F::Statements, statements)]);
        self.finish(node, pos)
    }

    fn parse_case_block(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACE_TOKEN);
        let clauses = self.parse_list(SWITCH_CLAUSES, Self::parse_case_or_default_clause);
        self.parse_expected(k::CLOSE_BRACE_TOKEN);
        let node = self.make(k::CASE_BLOCK, &[(F::Clauses, clauses)]);
        self.finish(node, pos)
    }

    fn parse_switch_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::SWITCH_KEYWORD);
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let expression = self.allow_in_and(Self::parse_expression);
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        let case_block = self.parse_case_block();
        let node = self.make(k::SWITCH_STATEMENT, &[(F::Expression, expression), (F::CaseBlock, case_block)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_throw_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::THROW_KEYWORD);
        let mut expression = if self.scan.has_preceding_line_break() { 0 } else { self.allow_in_and(Self::parse_expression) };
        if expression == 0 {
            let identifier_pos = self.node_pos();
            let identifier = self.new_identifier(&[]);
            expression = self.finish(identifier, identifier_pos);
        }
        if !self.try_parse_semicolon() {
            self.parse_error_for_missing_semicolon_after(expression);
        }
        let node = self.make(k::THROW_STATEMENT, &[(F::Expression, expression)]);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_try_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::TRY_KEYWORD);
        let try_block = self.parse_block(false, None);
        let catch_clause = if self.token == k::CATCH_KEYWORD { self.parse_catch_clause() } else { 0 };
        let mut finally_block = 0;
        if catch_clause == 0 || self.token == k::FINALLY_KEYWORD {
            self.parse_expected_with(k::FINALLY_KEYWORD, Some(d::catch_or_finally_expected), true);
            finally_block = self.parse_block(false, None);
        }
        let node = self.make(
            k::TRY_STATEMENT,
            &[(F::TryBlock, try_block), (F::CatchClause, catch_clause), (F::FinallyBlock, finally_block)],
        );
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_catch_clause(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::CATCH_KEYWORD);
        let variable = if self.parse_optional(k::OPEN_PAREN_TOKEN) {
            let variable = self.parse_variable_declaration();
            self.parse_expected(k::CLOSE_PAREN_TOKEN);
            variable
        } else {
            0
        };
        let block = self.parse_block(false, None);
        let node = self.make(k::CATCH_CLAUSE, &[(F::VariableDeclaration, variable), (F::Block, block)]);
        self.finish(node, pos)
    }

    fn parse_debugger_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::DEBUGGER_KEYWORD);
        self.parse_semicolon();
        let node = self.tree.alloc(k::DEBUGGER_STATEMENT);
        self.finish_statement(node, pos, has_js_doc)
    }

    fn parse_expression_or_labeled_statement(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut has_js_doc = self.has_preceding_js_doc_comment();
        let has_paren = self.token == k::OPEN_PAREN_TOKEN;
        let expression = self.allow_in_and(Self::parse_expression);
        let node = if self.tree.kind(expression) == k::IDENTIFIER && self.parse_optional(k::COLON_TOKEN) {
            let statement = self.parse_statement();
            self.make(k::LABELED_STATEMENT, &[(F::Label, expression), (F::Statement, statement)])
        } else {
            if !self.try_parse_semicolon() {
                self.parse_error_for_missing_semicolon_after(expression);
            }
            if has_paren {
                has_js_doc = false;
            }
            self.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
        };
        self.finish_statement(node, pos, has_js_doc)
    }

    // ---- which kind of statement ----

    fn next_token_is_identifier_or_string_literal_on_same_line(&mut self) -> bool {
        self.next_token();
        !self.scan.has_preceding_line_break() && (self.is_identifier() || self.token == k::STRING_LITERAL)
    }

    fn is_declaration(&mut self) -> bool {
        loop {
            match self.token {
                k::VAR_KEYWORD
                | k::LET_KEYWORD
                | k::CONST_KEYWORD
                | k::FUNCTION_KEYWORD
                | k::CLASS_KEYWORD
                | k::ENUM_KEYWORD => return true,
                k::USING_KEYWORD => return self.is_using_declaration(),
                k::AWAIT_KEYWORD => return self.is_await_using_declaration(),
                k::INTERFACE_KEYWORD | k::TYPE_KEYWORD | k::DEFER_KEYWORD => return self.next_token_is_identifier_on_same_line(),
                k::MODULE_KEYWORD | k::NAMESPACE_KEYWORD => return self.next_token_is_identifier_or_string_literal_on_same_line(),
                k::ABSTRACT_KEYWORD
                | k::ACCESSOR_KEYWORD
                | k::ASYNC_KEYWORD
                | k::DECLARE_KEYWORD
                | k::PRIVATE_KEYWORD
                | k::PROTECTED_KEYWORD
                | k::PUBLIC_KEYWORD
                | k::READONLY_KEYWORD => {
                    let previous = self.token;
                    self.next_token();
                    if self.scan.has_preceding_line_break() {
                        return false;
                    }
                    if previous == k::DECLARE_KEYWORD && self.token == k::TYPE_KEYWORD {
                        return true;
                    }
                }
                k::GLOBAL_KEYWORD => {
                    self.next_token();
                    return matches!(self.token, k::OPEN_BRACE_TOKEN | k::IDENTIFIER | k::EXPORT_KEYWORD);
                }
                k::IMPORT_KEYWORD => {
                    self.next_token();
                    return self.token == k::DEFER_KEYWORD
                        || self.token == k::STRING_LITERAL
                        || self.token == k::ASTERISK_TOKEN
                        || self.token == k::OPEN_BRACE_TOKEN
                        || token_is_identifier_or_keyword(self.token);
                }
                k::EXPORT_KEYWORD => {
                    let mut current = self.next_token();
                    if current == k::TYPE_KEYWORD {
                        current = self.look_ahead(Self::next_token);
                    }
                    if matches!(
                        current,
                        k::EQUALS_TOKEN
                            | k::ASTERISK_TOKEN
                            | k::OPEN_BRACE_TOKEN
                            | k::DEFAULT_KEYWORD
                            | k::AS_KEYWORD
                            | k::AT_TOKEN
                    ) {
                        return true;
                    }
                }
                k::STATIC_KEYWORD => {
                    self.next_token();
                }
                _ => return false,
            }
        }
    }

    pub(super) fn is_start_of_declaration(&mut self) -> bool {
        self.look_ahead(Self::is_declaration)
    }

    pub(super) fn is_start_of_statement(&mut self) -> bool {
        match self.token {
            k::AT_TOKEN
            | k::SEMICOLON_TOKEN
            | k::OPEN_BRACE_TOKEN
            | k::VAR_KEYWORD
            | k::LET_KEYWORD
            | k::USING_KEYWORD
            | k::FUNCTION_KEYWORD
            | k::CLASS_KEYWORD
            | k::ENUM_KEYWORD
            | k::IF_KEYWORD
            | k::DO_KEYWORD
            | k::WHILE_KEYWORD
            | k::FOR_KEYWORD
            | k::CONTINUE_KEYWORD
            | k::BREAK_KEYWORD
            | k::RETURN_KEYWORD
            | k::WITH_KEYWORD
            | k::SWITCH_KEYWORD
            | k::THROW_KEYWORD
            | k::TRY_KEYWORD
            | k::DEBUGGER_KEYWORD
            | k::CATCH_KEYWORD
            | k::FINALLY_KEYWORD => true,
            k::IMPORT_KEYWORD => {
                self.is_start_of_declaration() || self.look_ahead(Self::next_token_is_open_paren_or_less_than_or_dot)
            }
            k::CONST_KEYWORD | k::EXPORT_KEYWORD => self.is_start_of_declaration(),
            k::ASYNC_KEYWORD
            | k::DECLARE_KEYWORD
            | k::INTERFACE_KEYWORD
            | k::MODULE_KEYWORD
            | k::NAMESPACE_KEYWORD
            | k::TYPE_KEYWORD
            | k::GLOBAL_KEYWORD
            | k::DEFER_KEYWORD => true,
            k::ACCESSOR_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::STATIC_KEYWORD
            | k::READONLY_KEYWORD => {
                self.is_start_of_declaration() || !self.look_ahead(Self::next_token_is_identifier_or_keyword_on_same_line)
            }
            _ => self.is_start_of_expression(),
        }
    }

    fn next_token_is_binding_identifier_or_start_of_destructuring(&mut self) -> bool {
        self.next_token();
        self.is_binding_identifier() || self.token == k::OPEN_BRACE_TOKEN || self.token == k::OPEN_BRACKET_TOKEN
    }

    pub(super) fn is_let_declaration(&mut self) -> bool {
        self.look_ahead(Self::next_token_is_binding_identifier_or_start_of_destructuring)
    }

    fn next_token_is_equals_or_semicolon_or_colon(&mut self) -> bool {
        self.next_token();
        matches!(self.token, k::EQUALS_TOKEN | k::SEMICOLON_TOKEN | k::COLON_TOKEN)
    }

    fn next_token_is_binding_identifier_or_start_of_destructuring_on_same_line(&mut self, disallow_of: bool) -> bool {
        self.next_token();
        if disallow_of && self.token == k::OF_KEYWORD {
            return self.look_ahead(Self::next_token_is_equals_or_semicolon_or_colon);
        }
        (self.is_binding_identifier() || self.token == k::OPEN_BRACE_TOKEN) && !self.scan.has_preceding_line_break()
    }

    pub(super) fn is_using_declaration(&mut self) -> bool {
        self.look_ahead(|p| p.next_token_is_binding_identifier_or_start_of_destructuring_on_same_line(false))
    }

    fn next_token_is_using_then_binding_identifier_on_same_line(&mut self) -> bool {
        if self.next_token() == k::USING_KEYWORD {
            return self.next_token_is_binding_identifier_or_start_of_destructuring_on_same_line(false);
        }
        false
    }

    pub(super) fn is_await_using_declaration(&mut self) -> bool {
        self.look_ahead(Self::next_token_is_using_then_binding_identifier_on_same_line)
    }

    fn parse_variable_statement_here(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_variable_statement(pos, has_js_doc, 0)
    }

    pub(super) fn parse_statement(&mut self) -> NodeId {
        match self.token {
            k::SEMICOLON_TOKEN => return self.parse_empty_statement(),
            k::OPEN_BRACE_TOKEN => return self.parse_block(false, None),
            k::VAR_KEYWORD => return self.parse_variable_statement_here(),
            k::LET_KEYWORD => {
                if self.is_let_declaration() {
                    return self.parse_variable_statement_here();
                }
            }
            k::AWAIT_KEYWORD => {
                if self.is_await_using_declaration() {
                    return self.parse_variable_statement_here();
                }
            }
            k::USING_KEYWORD => {
                if self.is_using_declaration() {
                    return self.parse_variable_statement_here();
                }
            }
            k::FUNCTION_KEYWORD => {
                let pos = self.node_pos();
                let has_js_doc = self.has_preceding_js_doc_comment();
                return self.parse_function_declaration(pos, has_js_doc, 0);
            }
            k::CLASS_KEYWORD => {
                let pos = self.node_pos();
                let has_js_doc = self.has_preceding_js_doc_comment();
                return self.parse_class_declaration(pos, has_js_doc, 0);
            }
            k::IF_KEYWORD => return self.parse_if_statement(),
            k::DO_KEYWORD => return self.parse_do_statement(),
            k::WHILE_KEYWORD => return self.parse_while_statement(),
            k::FOR_KEYWORD => return self.parse_for_statement(),
            k::CONTINUE_KEYWORD => return self.parse_break_or_continue_statement(k::CONTINUE_STATEMENT),
            k::BREAK_KEYWORD => return self.parse_break_or_continue_statement(k::BREAK_STATEMENT),
            k::RETURN_KEYWORD => return self.parse_return_statement(),
            k::WITH_KEYWORD => return self.parse_with_statement(),
            k::SWITCH_KEYWORD => return self.parse_switch_statement(),
            k::THROW_KEYWORD => return self.parse_throw_statement(),
            k::TRY_KEYWORD | k::CATCH_KEYWORD | k::FINALLY_KEYWORD => return self.parse_try_statement(),
            k::DEBUGGER_KEYWORD => return self.parse_debugger_statement(),
            k::AT_TOKEN => return self.parse_declaration(),
            k::ASYNC_KEYWORD
            | k::INTERFACE_KEYWORD
            | k::TYPE_KEYWORD
            | k::MODULE_KEYWORD
            | k::NAMESPACE_KEYWORD
            | k::DECLARE_KEYWORD
            | k::CONST_KEYWORD
            | k::ENUM_KEYWORD
            | k::EXPORT_KEYWORD
            | k::IMPORT_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::ABSTRACT_KEYWORD
            | k::ACCESSOR_KEYWORD
            | k::STATIC_KEYWORD
            | k::READONLY_KEYWORD
            | k::GLOBAL_KEYWORD => {
                if self.is_start_of_declaration() {
                    return self.parse_declaration();
                }
            }
            _ => {}
        }
        self.parse_expression_or_labeled_statement()
    }
}
