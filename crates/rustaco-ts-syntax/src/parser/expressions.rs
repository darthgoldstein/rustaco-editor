//! Expressions.

use super::lists::*;
use super::types::{SIG_AWAIT, SIG_IGNORE_MISSING_OPEN_BRACE, SIG_YIELD};
use super::{is_modifier_kind, Parser};
use crate::ast::{bits, flags, NodeId};
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{
    token_is_identifier_or_keyword, token_to_string, CONTAINS_INVALID_ESCAPE, CONTAINS_INVALID_SEPARATOR,
    CONTAINS_LEADING_ZERO, OCTAL,
};
use crate::schema::F;

/// `OperatorPrecedence.Lowest`
const LOWEST: i32 = 0;

/// `Tristate`
const NO: u8 = 0;
const YES: u8 = 1;
const UNKNOWN: u8 = 2;

/// `getBinaryOperatorPrecedence`
fn binary_operator_precedence(token: u16) -> i32 {
    match token {
        k::QUESTION_QUESTION_TOKEN | k::BAR_BAR_TOKEN => 5,
        k::AMPERSAND_AMPERSAND_TOKEN => 6,
        k::BAR_TOKEN => 7,
        k::CARET_TOKEN => 8,
        k::AMPERSAND_TOKEN => 9,
        k::EQUALS_EQUALS_TOKEN
        | k::EXCLAMATION_EQUALS_TOKEN
        | k::EQUALS_EQUALS_EQUALS_TOKEN
        | k::EXCLAMATION_EQUALS_EQUALS_TOKEN => 10,
        k::LESS_THAN_TOKEN
        | k::GREATER_THAN_TOKEN
        | k::LESS_THAN_EQUALS_TOKEN
        | k::GREATER_THAN_EQUALS_TOKEN
        | k::INSTANCE_OF_KEYWORD
        | k::IN_KEYWORD
        | k::AS_KEYWORD
        | k::SATISFIES_KEYWORD => 11,
        k::LESS_THAN_LESS_THAN_TOKEN | k::GREATER_THAN_GREATER_THAN_TOKEN | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN => 12,
        k::PLUS_TOKEN | k::MINUS_TOKEN => 13,
        k::ASTERISK_TOKEN | k::SLASH_TOKEN | k::PERCENT_TOKEN => 14,
        k::ASTERISK_ASTERISK_TOKEN => 15,
        _ => -1,
    }
}

fn is_assignment_operator(token: u16) -> bool {
    (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&token)
}

impl Parser<'_> {
    // ---- look-ahead predicates ----

    pub(super) fn next_token_is_identifier_or_keyword(&mut self) -> bool {
        token_is_identifier_or_keyword(self.next_token())
    }

    pub(super) fn next_token_is_identifier_or_keyword_on_same_line(&mut self) -> bool {
        self.next_token();
        token_is_identifier_or_keyword(self.token) && !self.scan.has_preceding_line_break()
    }

    pub(super) fn next_token_is_identifier_or_keyword_or_literal_on_same_line(&mut self) -> bool {
        self.next_token();
        (token_is_identifier_or_keyword(self.token)
            || matches!(self.token, k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL))
            && !self.scan.has_preceding_line_break()
    }

    pub(super) fn next_token_is_identifier(&mut self) -> bool {
        self.next_token();
        self.is_identifier()
    }

    pub(super) fn next_token_is_identifier_on_same_line(&mut self) -> bool {
        self.next_token();
        !self.scan.has_preceding_line_break() && self.is_identifier()
    }

    pub(super) fn next_token_is_class_keyword_on_same_line(&mut self) -> bool {
        self.next_token() == k::CLASS_KEYWORD && !self.scan.has_preceding_line_break()
    }

    pub(super) fn next_token_is_function_keyword_on_same_line(&mut self) -> bool {
        self.next_token() == k::FUNCTION_KEYWORD && !self.scan.has_preceding_line_break()
    }

    pub(super) fn next_token_is_open_paren_or_less_than_or_dot(&mut self) -> bool {
        matches!(self.next_token(), k::OPEN_PAREN_TOKEN | k::LESS_THAN_TOKEN | k::DOT_TOKEN)
    }

    fn next_token_is_dot(&mut self) -> bool {
        self.next_token() == k::DOT_TOKEN
    }

    fn next_token_is_identifier_or_keyword_or_greater_than(&mut self) -> bool {
        self.next_token();
        token_is_identifier_or_keyword(self.token) || self.token == k::GREATER_THAN_TOKEN
    }

    fn is_template_start_of_tagged_template(&self) -> bool {
        self.token == k::NO_SUBSTITUTION_TEMPLATE_LITERAL || self.token == k::TEMPLATE_HEAD
    }

    fn next_token_is_identifier_or_keyword_or_open_bracket_or_template(&mut self) -> bool {
        self.next_token();
        token_is_identifier_or_keyword(self.token)
            || self.token == k::OPEN_BRACKET_TOKEN
            || self.is_template_start_of_tagged_template()
    }

    // ---- start-of predicates ----

    pub(super) fn is_start_of_left_hand_side_expression(&mut self) -> bool {
        match self.token {
            k::THIS_KEYWORD
            | k::SUPER_KEYWORD
            | k::NULL_KEYWORD
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::STRING_LITERAL
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::TEMPLATE_HEAD
            | k::OPEN_PAREN_TOKEN
            | k::OPEN_BRACKET_TOKEN
            | k::OPEN_BRACE_TOKEN
            | k::FUNCTION_KEYWORD
            | k::CLASS_KEYWORD
            | k::NEW_KEYWORD
            | k::SLASH_TOKEN
            | k::SLASH_EQUALS_TOKEN
            | k::IDENTIFIER => true,
            k::IMPORT_KEYWORD => self.look_ahead(Self::next_token_is_open_paren_or_less_than_or_dot),
            _ => self.is_identifier(),
        }
    }

    pub(super) fn is_start_of_expression(&mut self) -> bool {
        if self.is_start_of_left_hand_side_expression() {
            return true;
        }
        match self.token {
            k::PLUS_TOKEN
            | k::MINUS_TOKEN
            | k::TILDE_TOKEN
            | k::EXCLAMATION_TOKEN
            | k::DELETE_KEYWORD
            | k::TYPE_OF_KEYWORD
            | k::VOID_KEYWORD
            | k::PLUS_PLUS_TOKEN
            | k::MINUS_MINUS_TOKEN
            | k::LESS_THAN_TOKEN
            | k::AWAIT_KEYWORD
            | k::YIELD_KEYWORD
            | k::PRIVATE_IDENTIFIER
            | k::AT_TOKEN => true,
            _ => self.is_binary_operator() || self.is_identifier(),
        }
    }

    pub(super) fn is_start_of_expression_statement(&mut self) -> bool {
        self.token != k::OPEN_BRACE_TOKEN
            && self.token != k::FUNCTION_KEYWORD
            && self.token != k::CLASS_KEYWORD
            && self.token != k::AT_TOKEN
            && self.is_start_of_expression()
    }

    // ---- assignment level ----

    pub(super) fn parse_expression(&mut self) -> NodeId {
        let save_decorator_context = self.in_decorator_context();
        if save_decorator_context {
            self.set_context_flag(false, flags::DECORATOR_CONTEXT);
        }
        let pos = self.node_pos();
        let mut expr = self.parse_assignment_expression_or_higher(true);
        loop {
            let operator = self.parse_optional_token(k::COMMA_TOKEN);
            if operator == 0 {
                break;
            }
            let right = self.parse_assignment_expression_or_higher(true);
            expr = self.make_binary_expression(expr, operator, right, pos);
        }
        if save_decorator_context {
            self.set_context_flag(true, flags::DECORATOR_CONTEXT);
        }
        expr
    }

    pub(super) fn parse_initializer(&mut self) -> NodeId {
        if self.parse_optional(k::EQUALS_TOKEN) {
            self.parse_assignment_expression_or_higher(true)
        } else {
            0
        }
    }

    pub(super) fn parse_assignment_expression_or_higher(&mut self, allow_return_type_in_arrow_function: bool) -> NodeId {
        if self.is_yield_expression() {
            return self.parse_yield_expression();
        }
        if let Some(arrow) = self.try_parse_parenthesized_arrow_function_expression(allow_return_type_in_arrow_function) {
            return arrow;
        }
        if let Some(arrow) = self.try_parse_async_simple_arrow_function_expression(allow_return_type_in_arrow_function) {
            return arrow;
        }
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let expr = self.parse_binary_expression_or_higher(LOWEST);
        if self.tree.kind(expr) == k::IDENTIFIER && self.token == k::EQUALS_GREATER_THAN_TOKEN {
            return self.parse_simple_arrow_function_expression(pos, expr, allow_return_type_in_arrow_function, has_js_doc, 0);
        }
        if self.is_left_hand_side_expression(expr) && is_assignment_operator(self.re_scan_greater_token()) {
            let operator = self.parse_token_node();
            let right = self.parse_assignment_expression_or_higher(allow_return_type_in_arrow_function);
            return self.make_binary_expression(expr, operator, right, pos);
        }
        self.parse_conditional_expression_rest(expr, pos, allow_return_type_in_arrow_function)
    }

    fn is_left_hand_side_expression(&self, node: NodeId) -> bool {
        matches!(
            self.tree.kind(node),
            k::PROPERTY_ACCESS_EXPRESSION
                | k::ELEMENT_ACCESS_EXPRESSION
                | k::NEW_EXPRESSION
                | k::CALL_EXPRESSION
                | k::JSX_ELEMENT
                | k::JSX_SELF_CLOSING_ELEMENT
                | k::JSX_FRAGMENT
                | k::TAGGED_TEMPLATE_EXPRESSION
                | k::ARRAY_LITERAL_EXPRESSION
                | k::PARENTHESIZED_EXPRESSION
                | k::OBJECT_LITERAL_EXPRESSION
                | k::CLASS_EXPRESSION
                | k::FUNCTION_EXPRESSION
                | k::IDENTIFIER
                | k::PRIVATE_IDENTIFIER
                | k::REGULAR_EXPRESSION_LITERAL
                | k::NUMERIC_LITERAL
                | k::BIG_INT_LITERAL
                | k::STRING_LITERAL
                | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | k::TEMPLATE_EXPRESSION
                | k::FALSE_KEYWORD
                | k::NULL_KEYWORD
                | k::THIS_KEYWORD
                | k::TRUE_KEYWORD
                | k::SUPER_KEYWORD
                | k::NON_NULL_EXPRESSION
                | k::EXPRESSION_WITH_TYPE_ARGUMENTS
                | k::META_PROPERTY
                | k::IMPORT_KEYWORD
                | k::MISSING_DECLARATION
        )
    }

    fn is_yield_expression(&mut self) -> bool {
        if self.token == k::YIELD_KEYWORD {
            if self.in_yield_context() {
                return true;
            }
            return self.look_ahead(Self::next_token_is_identifier_or_keyword_or_literal_on_same_line);
        }
        false
    }

    fn parse_yield_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        if !self.scan.has_preceding_line_break() && (self.token == k::ASTERISK_TOKEN || self.is_start_of_expression()) {
            let asterisk = self.parse_optional_token(k::ASTERISK_TOKEN);
            let expression = self.parse_assignment_expression_or_higher(true);
            let node = self.make(k::YIELD_EXPRESSION, &[(F::AsteriskToken, asterisk), (F::Expression, expression)]);
            self.finish(node, pos)
        } else {
            let node = self.tree.alloc(k::YIELD_EXPRESSION);
            self.finish(node, pos)
        }
    }

    // ---- arrow functions ----

    fn parse_simple_arrow_function_expression(
        &mut self,
        pos: usize,
        identifier: NodeId,
        allow_return_type_in_arrow_function: bool,
        has_js_doc: bool,
        async_modifier: u32,
    ) -> NodeId {
        let parameter = self.make(k::PARAMETER, &[(F::Name, identifier)]);
        let parameter_pos = self.tree.node(identifier).pos as usize;
        let parameter = self.finish(parameter, parameter_pos);
        let parameter_end = self.tree.node(parameter).end;
        let parameters = self.node_array_range(vec![parameter], parameter_pos as i32, parameter_end as i32, false);
        let equals_greater_than = self.parse_expected_token(k::EQUALS_GREATER_THAN_TOKEN);
        let body = self.parse_arrow_function_expression_body(async_modifier != 0, allow_return_type_in_arrow_function);
        let node = self.make(
            k::ARROW_FUNCTION,
            &[
                (F::Modifiers, async_modifier),
                (F::Parameters, parameters),
                (F::EqualsGreaterThanToken, equals_greater_than),
                (F::Body, body),
            ],
        );
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    fn try_parse_parenthesized_arrow_function_expression(&mut self, allow_return_type_in_arrow_function: bool) -> Option<NodeId> {
        match self.is_parenthesized_arrow_function_expression() {
            NO => None,
            YES => self.parse_parenthesized_arrow_function_expression(true, true),
            _ => self.try_parse(|p| p.parse_possible_parenthesized_arrow_function_expression(allow_return_type_in_arrow_function)),
        }
    }

    fn is_parenthesized_arrow_function_expression(&mut self) -> u8 {
        if matches!(self.token, k::OPEN_PAREN_TOKEN | k::LESS_THAN_TOKEN | k::ASYNC_KEYWORD) {
            return self.look_ahead(Self::is_parenthesized_arrow_function_expression_worker);
        }
        if self.token == k::EQUALS_GREATER_THAN_TOKEN {
            return YES;
        }
        NO
    }

    fn is_parenthesized_arrow_function_expression_worker(&mut self) -> u8 {
        if self.token == k::ASYNC_KEYWORD {
            self.next_token();
            if self.scan.has_preceding_line_break() {
                return NO;
            }
            if self.token != k::OPEN_PAREN_TOKEN && self.token != k::LESS_THAN_TOKEN {
                return NO;
            }
        }
        let first = self.token;
        let second = self.next_token();
        if first == k::OPEN_PAREN_TOKEN {
            if second == k::CLOSE_PAREN_TOKEN {
                return match self.next_token() {
                    k::EQUALS_GREATER_THAN_TOKEN | k::COLON_TOKEN | k::OPEN_BRACE_TOKEN => YES,
                    _ => NO,
                };
            }
            if second == k::OPEN_BRACKET_TOKEN || second == k::OPEN_BRACE_TOKEN {
                return UNKNOWN;
            }
            if second == k::DOT_DOT_DOT_TOKEN {
                return YES;
            }
            if is_modifier_kind(second) && second != k::ASYNC_KEYWORD && self.look_ahead(Self::next_token_is_identifier) {
                if self.next_token() == k::AS_KEYWORD {
                    return NO;
                }
                return YES;
            }
            if !self.is_identifier() && second != k::THIS_KEYWORD {
                return NO;
            }
            match self.next_token() {
                k::COLON_TOKEN => YES,
                k::QUESTION_TOKEN => {
                    self.next_token();
                    if matches!(self.token, k::COLON_TOKEN | k::COMMA_TOKEN | k::EQUALS_TOKEN | k::CLOSE_PAREN_TOKEN) {
                        YES
                    } else {
                        NO
                    }
                }
                k::COMMA_TOKEN | k::EQUALS_TOKEN | k::CLOSE_PAREN_TOKEN => UNKNOWN,
                _ => NO,
            }
        } else {
            if !self.is_identifier() && self.token != k::CONST_KEYWORD {
                return NO;
            }
            if self.jsx_variant {
                let is_arrow_function_in_jsx = self.look_ahead(|p| {
                    p.parse_optional(k::CONST_KEYWORD);
                    let third = p.next_token();
                    if third == k::EXTENDS_KEYWORD {
                        !matches!(p.next_token(), k::EQUALS_TOKEN | k::GREATER_THAN_TOKEN | k::SLASH_TOKEN)
                    } else {
                        third == k::COMMA_TOKEN || third == k::EQUALS_TOKEN
                    }
                });
                return if is_arrow_function_in_jsx { YES } else { NO };
            }
            UNKNOWN
        }
    }

    fn parse_possible_parenthesized_arrow_function_expression(
        &mut self,
        allow_return_type_in_arrow_function: bool,
    ) -> Option<NodeId> {
        let token_pos = self.scan.token_start;
        if self.not_parenthesized_arrow.contains(&token_pos) {
            return None;
        }
        let result = self.parse_parenthesized_arrow_function_expression(false, allow_return_type_in_arrow_function);
        if result.is_none() {
            self.not_parenthesized_arrow.insert(token_pos);
        }
        result
    }

    fn try_parse_async_simple_arrow_function_expression(&mut self, allow_return_type_in_arrow_function: bool) -> Option<NodeId> {
        if self.token == k::ASYNC_KEYWORD && self.look_ahead(Self::is_un_parenthesized_async_arrow_function_worker) == YES {
            let pos = self.node_pos();
            let has_js_doc = self.has_preceding_js_doc_comment();
            let async_modifier = self.parse_modifiers_for_arrow_function();
            let expr = self.parse_binary_expression_or_higher(LOWEST);
            return Some(self.parse_simple_arrow_function_expression(
                pos,
                expr,
                allow_return_type_in_arrow_function,
                has_js_doc,
                async_modifier,
            ));
        }
        None
    }

    fn is_un_parenthesized_async_arrow_function_worker(&mut self) -> u8 {
        if self.token == k::ASYNC_KEYWORD {
            self.next_token();
            if self.scan.has_preceding_line_break() || self.token == k::EQUALS_GREATER_THAN_TOKEN {
                return NO;
            }
            let expr = self.parse_binary_expression_or_higher(LOWEST);
            if !self.scan.has_preceding_line_break()
                && self.tree.kind(expr) == k::IDENTIFIER
                && self.token == k::EQUALS_GREATER_THAN_TOKEN
            {
                return YES;
            }
        }
        NO
    }

    fn parse_parenthesized_arrow_function_expression(
        &mut self,
        allow_ambiguity: bool,
        allow_return_type_in_arrow_function: bool,
    ) -> Option<NodeId> {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = self.parse_modifiers_for_arrow_function();
        let is_async = self.has_modifier(modifiers, k::ASYNC_KEYWORD);
        let async_flags = if is_async { SIG_AWAIT } else { 0 };
        let type_parameters = self.parse_type_parameters();
        let parameters;
        if !self.parse_expected(k::OPEN_PAREN_TOKEN) {
            if !allow_ambiguity {
                return None;
            }
            parameters = self.missing_list();
        } else {
            parameters = self.parse_parameters_worker(async_flags, allow_ambiguity);
            if parameters == 0 {
                return None;
            }
            if !self.parse_expected(k::CLOSE_PAREN_TOKEN) && !allow_ambiguity {
                return None;
            }
        }
        let has_return_colon = self.token == k::COLON_TOKEN;
        let type_ = self.parse_return_type(k::COLON_TOKEN, false);
        if !allow_ambiguity && self.return_type_blocks_arrow_function(type_) {
            return None;
        }
        let mut unwrapped = type_;
        while unwrapped != 0 && self.tree.kind(unwrapped) == k::PARENTHESIZED_TYPE {
            unwrapped = self.tree.child(unwrapped, F::Type);
        }
        let has_js_doc_function_type = unwrapped != 0 && self.tree.kind(unwrapped) == k::JS_DOC_FUNCTION_TYPE;
        if !allow_ambiguity
            && self.token != k::EQUALS_GREATER_THAN_TOKEN
            && (has_js_doc_function_type || self.token != k::OPEN_BRACE_TOKEN)
        {
            return None;
        }
        let last_token = self.token;
        let equals_greater_than = self.parse_expected_token(k::EQUALS_GREATER_THAN_TOKEN);
        let body = if last_token == k::EQUALS_GREATER_THAN_TOKEN || last_token == k::OPEN_BRACE_TOKEN {
            self.parse_arrow_function_expression_body(is_async, allow_return_type_in_arrow_function)
        } else {
            self.parse_identifier()
        };
        if !allow_return_type_in_arrow_function && has_return_colon && self.token != k::COLON_TOKEN {
            return None;
        }
        let node = self.make(
            k::ARROW_FUNCTION,
            &[
                (F::Modifiers, modifiers),
                (F::TypeParameters, type_parameters),
                (F::Parameters, parameters),
                (F::Type, type_),
                (F::EqualsGreaterThanToken, equals_greater_than),
                (F::Body, body),
            ],
        );
        let node = self.finish(node, pos);
        Some(self.with_js_doc(node, has_js_doc))
    }

    fn parse_arrow_function_expression_body(&mut self, is_async: bool, allow_return_type_in_arrow_function: bool) -> NodeId {
        let async_flags = if is_async { SIG_AWAIT } else { 0 };
        if self.token == k::OPEN_BRACE_TOKEN {
            return self.parse_function_block(async_flags, None);
        }
        if self.token != k::SEMICOLON_TOKEN
            && self.token != k::FUNCTION_KEYWORD
            && self.token != k::CLASS_KEYWORD
            && self.is_start_of_statement()
            && !self.is_start_of_expression_statement()
        {
            return self.parse_function_block(SIG_IGNORE_MISSING_OPEN_BRACE | async_flags, None);
        }
        let saved_yield_context = self.in_yield_context();
        self.set_context_flag(false, flags::YIELD_CONTEXT);
        let saved_top_level = self.top_level;
        self.top_level = false;
        let node = if is_async {
            self.inside(flags::AWAIT_CONTEXT, |p| p.parse_assignment_expression_or_higher(allow_return_type_in_arrow_function))
        } else {
            self.outside(flags::AWAIT_CONTEXT, |p| p.parse_assignment_expression_or_higher(allow_return_type_in_arrow_function))
        };
        self.top_level = saved_top_level;
        self.set_context_flag(saved_yield_context, flags::YIELD_CONTEXT);
        node
    }

    // ---- conditional and binary ----

    fn parse_conditional_expression_rest(
        &mut self,
        left_operand: NodeId,
        pos: usize,
        allow_return_type_in_arrow_function: bool,
    ) -> NodeId {
        let question = self.parse_optional_token(k::QUESTION_TOKEN);
        if question == 0 {
            return left_operand;
        }
        let when_true = self.outside(flags::DISALLOW_IN_CONTEXT | flags::DECORATOR_CONTEXT, |p| {
            p.parse_assignment_expression_or_higher(false)
        });
        let colon = self.parse_expected_token(k::COLON_TOKEN);
        let when_false = if !self.node_is_missing(colon) {
            self.parse_assignment_expression_or_higher(allow_return_type_in_arrow_function)
        } else {
            let text = crate::utf16(token_to_string(k::COLON_TOKEN));
            self.create_missing_node(k::IDENTIFIER, false, Some(d::_0_expected), &[&text])
        };
        let node = self.make(
            k::CONDITIONAL_EXPRESSION,
            &[
                (F::Condition, left_operand),
                (F::QuestionToken, question),
                (F::WhenTrue, when_true),
                (F::ColonToken, colon),
                (F::WhenFalse, when_false),
            ],
        );
        self.finish(node, pos)
    }

    fn parse_binary_expression_or_higher(&mut self, precedence: i32) -> NodeId {
        let pos = self.node_pos();
        let left_operand = self.parse_unary_expression_or_higher();
        self.parse_binary_expression_rest(precedence, left_operand, pos)
    }

    fn parse_binary_expression_rest(&mut self, precedence: i32, mut left_operand: NodeId, pos: usize) -> NodeId {
        loop {
            self.re_scan_greater_token();
            let new_precedence = binary_operator_precedence(self.token);
            let consume = if self.token == k::ASTERISK_ASTERISK_TOKEN {
                new_precedence >= precedence
            } else {
                new_precedence > precedence
            };
            if !consume {
                break;
            }
            if self.token == k::IN_KEYWORD && self.in_disallow_in_context() {
                break;
            }
            if self.token == k::AS_KEYWORD || self.token == k::SATISFIES_KEYWORD {
                if self.scan.has_preceding_line_break() {
                    break;
                }
                let keyword = self.token;
                self.next_token();
                let type_ = self.parse_type();
                let kind = if keyword == k::SATISFIES_KEYWORD { k::SATISFIES_EXPRESSION } else { k::AS_EXPRESSION };
                let node = self.make(kind, &[(F::Expression, left_operand), (F::Type, type_)]);
                let left_pos = self.tree.node(left_operand).pos as usize;
                left_operand = self.finish(node, left_pos);
            } else {
                let operator = self.parse_token_node();
                let right = self.parse_binary_expression_or_higher(new_precedence);
                left_operand = self.make_binary_expression(left_operand, operator, right, pos);
            }
        }
        left_operand
    }

    fn is_binary_operator(&self) -> bool {
        if self.in_disallow_in_context() && self.token == k::IN_KEYWORD {
            return false;
        }
        binary_operator_precedence(self.token) > 0
    }

    fn make_binary_expression(&mut self, left: NodeId, operator: NodeId, right: NodeId, pos: usize) -> NodeId {
        let node = self.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, operator), (F::Right, right)]);
        self.finish(node, pos)
    }

    // ---- unary ----

    fn parse_prefix_unary_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let operator = self.token;
        self.next_token();
        let operand = self.parse_simple_unary_expression();
        let node = self.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, operand)]);
        self.set_aux(node, u32::from(operator));
        self.finish(node, pos)
    }

    /// `delete`, `typeof`, `void` and `await`.
    fn parse_keyword_unary_expression(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        let expression = self.parse_simple_unary_expression();
        let node = self.make(kind, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn is_await_expression(&mut self) -> bool {
        if self.token == k::AWAIT_KEYWORD {
            if self.in_await_context() {
                return true;
            }
            return self.look_ahead(Self::next_token_is_identifier_or_keyword_or_literal_on_same_line);
        }
        false
    }

    pub(super) fn parse_unary_expression_or_higher(&mut self) -> NodeId {
        if self.is_update_expression() {
            let pos = self.node_pos();
            let update = self.parse_update_expression();
            return if self.token == k::ASTERISK_ASTERISK_TOKEN {
                self.parse_binary_expression_rest(binary_operator_precedence(self.token), update, pos)
            } else {
                update
            };
        }
        let unary_operator = self.token;
        let simple = self.parse_simple_unary_expression();
        if self.token == k::ASTERISK_ASTERISK_TOKEN {
            let (start, end, kind) = {
                let node = self.tree.node(simple);
                (node.pos as usize, node.end as usize, node.kind)
            };
            let pos = crate::chars::skip_trivia(self.text, start);
            if kind == k::TYPE_ASSERTION_EXPRESSION {
                self.parse_error_at(
                    pos,
                    end,
                    d::A_type_assertion_expression_is_not_allowed_in_the_left_hand_side_of_an_exponentiation_expression_Consider_enclosing_the_expression_in_parentheses,
                    &[],
                );
            } else {
                let text = crate::utf16(token_to_string(unary_operator));
                self.parse_error_at(
                    pos,
                    end,
                    d::An_unary_expression_with_the_0_operator_is_not_allowed_in_the_left_hand_side_of_an_exponentiation_expression_Consider_enclosing_the_expression_in_parentheses,
                    &[&text],
                );
            }
        }
        simple
    }

    fn parse_simple_unary_expression(&mut self) -> NodeId {
        match self.token {
            k::PLUS_TOKEN | k::MINUS_TOKEN | k::TILDE_TOKEN | k::EXCLAMATION_TOKEN => self.parse_prefix_unary_expression(),
            k::DELETE_KEYWORD => self.parse_keyword_unary_expression(k::DELETE_EXPRESSION),
            k::TYPE_OF_KEYWORD => self.parse_keyword_unary_expression(k::TYPE_OF_EXPRESSION),
            k::VOID_KEYWORD => self.parse_keyword_unary_expression(k::VOID_EXPRESSION),
            k::LESS_THAN_TOKEN => {
                if self.jsx_variant {
                    return self.parse_jsx_element_or_self_closing_element_or_fragment(true, None, 0, true);
                }
                self.parse_type_assertion()
            }
            k::AWAIT_KEYWORD => {
                if self.is_await_expression() {
                    self.parse_keyword_unary_expression(k::AWAIT_EXPRESSION)
                } else {
                    self.parse_update_expression()
                }
            }
            _ => self.parse_update_expression(),
        }
    }

    fn is_update_expression(&self) -> bool {
        match self.token {
            k::PLUS_TOKEN
            | k::MINUS_TOKEN
            | k::TILDE_TOKEN
            | k::EXCLAMATION_TOKEN
            | k::DELETE_KEYWORD
            | k::TYPE_OF_KEYWORD
            | k::VOID_KEYWORD
            | k::AWAIT_KEYWORD => false,
            k::LESS_THAN_TOKEN => self.jsx_variant,
            _ => true,
        }
    }

    fn parse_update_expression(&mut self) -> NodeId {
        if self.token == k::PLUS_PLUS_TOKEN || self.token == k::MINUS_MINUS_TOKEN {
            let pos = self.node_pos();
            let operator = self.token;
            self.next_token();
            let operand = self.parse_left_hand_side_expression_or_higher();
            let node = self.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, operand)]);
            self.set_aux(node, u32::from(operator));
            return self.finish(node, pos);
        } else if self.jsx_variant
            && self.token == k::LESS_THAN_TOKEN
            && self.look_ahead(Self::next_token_is_identifier_or_keyword_or_greater_than)
        {
            return self.parse_jsx_element_or_self_closing_element_or_fragment(true, None, 0, false);
        }
        let expression = self.parse_left_hand_side_expression_or_higher();
        if (self.token == k::PLUS_PLUS_TOKEN || self.token == k::MINUS_MINUS_TOKEN) && !self.scan.has_preceding_line_break() {
            let operator = self.token;
            self.next_token();
            let node = self.make(k::POSTFIX_UNARY_EXPRESSION, &[(F::Operand, expression)]);
            self.set_aux(node, u32::from(operator));
            let pos = self.tree.node(expression).pos as usize;
            return self.finish(node, pos);
        }
        expression
    }

    // ---- left-hand side ----

    pub(super) fn parse_left_hand_side_expression_or_higher(&mut self) -> NodeId {
        let pos = self.node_pos();
        let expression;
        if self.token == k::IMPORT_KEYWORD {
            if self.look_ahead(Self::next_token_is_open_paren_or_less_than) {
                self.source_flags |= flags::POSSIBLY_CONTAINS_DYNAMIC_IMPORT;
                expression = self.parse_token_node();
            } else if self.look_ahead(Self::next_token_is_dot) {
                self.next_token();
                self.next_token();
                let name = self.parse_identifier_name();
                let node = self.make(k::META_PROPERTY, &[(F::Name, name)]);
                self.set_aux(node, u32::from(k::IMPORT_KEYWORD));
                expression = self.finish(node, pos);
                if crate::scanner::eq_str(self.tree.text(name), "defer") {
                    if self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN {
                        self.source_flags |= flags::POSSIBLY_CONTAINS_DYNAMIC_IMPORT;
                    }
                } else {
                    self.source_flags |= flags::POSSIBLY_CONTAINS_IMPORT_META;
                }
            } else {
                expression = self.parse_member_expression_or_higher();
            }
        } else {
            expression = if self.token == k::SUPER_KEYWORD {
                self.parse_super_expression()
            } else {
                self.parse_member_expression_or_higher()
            };
        }
        self.parse_call_expression_rest(pos, expression)
    }

    fn parse_member_expression_or_higher(&mut self) -> NodeId {
        let pos = self.node_pos();
        let expression = self.parse_primary_expression();
        self.parse_member_expression_rest(pos, expression, true)
    }

    fn parse_super_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut expression = self.parse_token_node();
        if self.token == k::LESS_THAN_TOKEN {
            let start_pos = self.node_pos();
            if let Some(type_arguments) = self.try_parse(Self::parse_type_arguments_in_expression) {
                let end = self.node_pos();
                self.parse_error_at(start_pos, end, d::super_may_not_use_type_arguments, &[]);
                if !self.is_template_start_of_tagged_template() {
                    // Left unfinished, as in TypeScript.
                    expression = self.make(
                        k::EXPRESSION_WITH_TYPE_ARGUMENTS,
                        &[(F::Expression, expression), (F::TypeArguments, type_arguments)],
                    );
                }
            }
        }
        if matches!(self.token, k::OPEN_PAREN_TOKEN | k::DOT_TOKEN | k::OPEN_BRACKET_TOKEN) {
            return expression;
        }
        self.parse_expected_token_with(k::DOT_TOKEN, d::super_must_be_followed_by_an_argument_list_or_member_access, &[]);
        let name = self.parse_right_side_of_dot(true, true, true);
        let node = self.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, expression), (F::Name, name)]);
        self.finish(node, pos)
    }

    fn parse_type_assertion(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::LESS_THAN_TOKEN);
        let type_ = self.parse_type();
        self.parse_expected(k::GREATER_THAN_TOKEN);
        let expression = self.parse_simple_unary_expression();
        let node = self.make(k::TYPE_ASSERTION_EXPRESSION, &[(F::Type, type_), (F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn is_start_of_optional_property_or_element_access_chain(&mut self) -> bool {
        self.token == k::QUESTION_DOT_TOKEN
            && self.look_ahead(Self::next_token_is_identifier_or_keyword_or_open_bracket_or_template)
    }

    fn try_reparse_optional_chain(&mut self, mut node: NodeId) -> bool {
        if self.tree.flags(node) & flags::OPTIONAL_CHAIN != 0 {
            return true;
        }
        if self.tree.kind(node) == k::NON_NULL_EXPRESSION {
            let mut expr = self.tree.child(node, F::Expression);
            while self.tree.kind(expr) == k::NON_NULL_EXPRESSION && self.tree.flags(expr) & flags::OPTIONAL_CHAIN == 0 {
                expr = self.tree.child(expr, F::Expression);
            }
            if self.tree.flags(expr) & flags::OPTIONAL_CHAIN != 0 {
                while self.tree.kind(node) == k::NON_NULL_EXPRESSION {
                    self.add_flags(node, flags::OPTIONAL_CHAIN);
                    node = self.tree.child(node, F::Expression);
                }
                return true;
            }
        }
        false
    }

    fn parse_property_access_expression_rest(&mut self, pos: usize, expression: NodeId, question_dot: NodeId) -> NodeId {
        let name = self.parse_right_side_of_dot(true, true, true);
        let is_optional_chain = question_dot != 0 || self.try_reparse_optional_chain(expression);
        let node = self.make(
            k::PROPERTY_ACCESS_EXPRESSION,
            &[(F::Expression, expression), (F::QuestionDotToken, question_dot), (F::Name, name)],
        );
        if is_optional_chain {
            self.add_flags(node, flags::OPTIONAL_CHAIN);
            if self.tree.kind(name) == k::PRIVATE_IDENTIFIER {
                self.parse_error_at_node(name, d::An_optional_chain_cannot_contain_private_identifiers, &[]);
            }
        }
        if self.tree.kind(expression) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            let type_arguments = self.tree.slot(expression, F::TypeArguments);
            if type_arguments != 0 {
                let (list_pos, list_end) = {
                    let list = self.tree.list_of(type_arguments);
                    (list.pos, list.end)
                };
                let start = (list_pos - 1).max(0) as usize;
                let end = crate::chars::skip_trivia(self.text, list_end.max(0) as usize) + 1;
                self.parse_error_at(start, end, d::An_instantiation_expression_cannot_be_followed_by_a_property_access, &[]);
            }
        }
        self.finish(node, pos)
    }

    fn parse_element_access_expression_rest(&mut self, pos: usize, expression: NodeId, question_dot: NodeId) -> NodeId {
        let argument = if self.token == k::CLOSE_BRACKET_TOKEN {
            self.create_missing_node(k::IDENTIFIER, true, Some(d::An_element_access_expression_should_take_an_argument), &[])
        } else {
            self.allow_in_and(Self::parse_expression)
        };
        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        let is_optional_chain = question_dot != 0 || self.try_reparse_optional_chain(expression);
        let node = self.make(
            k::ELEMENT_ACCESS_EXPRESSION,
            &[(F::Expression, expression), (F::QuestionDotToken, question_dot), (F::ArgumentExpression, argument)],
        );
        if is_optional_chain {
            self.add_flags(node, flags::OPTIONAL_CHAIN);
        }
        self.finish(node, pos)
    }

    pub(super) fn parse_member_expression_rest(&mut self, pos: usize, mut expression: NodeId, allow_optional_chain: bool) -> NodeId {
        loop {
            let mut question_dot = 0;
            let is_property_access;
            if allow_optional_chain && self.is_start_of_optional_property_or_element_access_chain() {
                question_dot = self.parse_expected_token(k::QUESTION_DOT_TOKEN);
                is_property_access = token_is_identifier_or_keyword(self.token);
            } else {
                is_property_access = self.parse_optional(k::DOT_TOKEN);
            }
            if is_property_access {
                expression = self.parse_property_access_expression_rest(pos, expression, question_dot);
                continue;
            }
            if (question_dot != 0 || !self.in_decorator_context()) && self.parse_optional(k::OPEN_BRACKET_TOKEN) {
                expression = self.parse_element_access_expression_rest(pos, expression, question_dot);
                continue;
            }
            if self.is_template_start_of_tagged_template() {
                expression = if question_dot == 0 && self.tree.kind(expression) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
                    let tag = self.tree.child(expression, F::Expression);
                    let type_arguments = self.tree.slot(expression, F::TypeArguments);
                    self.parse_tagged_template_rest(pos, tag, question_dot, type_arguments)
                } else {
                    self.parse_tagged_template_rest(pos, expression, question_dot, 0)
                };
                continue;
            }
            if question_dot == 0 {
                if self.token == k::EXCLAMATION_TOKEN && !self.scan.has_preceding_line_break() {
                    self.next_token();
                    let node = self.make(k::NON_NULL_EXPRESSION, &[(F::Expression, expression)]);
                    expression = self.finish(node, pos);
                    continue;
                }
                if let Some(type_arguments) = self.try_parse(Self::parse_type_arguments_in_expression) {
                    let node = self.make(
                        k::EXPRESSION_WITH_TYPE_ARGUMENTS,
                        &[(F::Expression, expression), (F::TypeArguments, type_arguments)],
                    );
                    expression = self.finish(node, pos);
                    continue;
                }
            }
            return expression;
        }
    }

    fn parse_tagged_template_rest(&mut self, pos: usize, tag: NodeId, question_dot: NodeId, type_arguments: u32) -> NodeId {
        let template = if self.token == k::NO_SUBSTITUTION_TEMPLATE_LITERAL {
            self.re_scan_template_token(true);
            self.parse_literal_node()
        } else {
            self.parse_template_expression(true)
        };
        let node = self.make(
            k::TAGGED_TEMPLATE_EXPRESSION,
            &[(F::Tag, tag), (F::QuestionDotToken, question_dot), (F::TypeArguments, type_arguments), (F::Template, template)],
        );
        if question_dot != 0 || self.tree.flags(tag) & flags::OPTIONAL_CHAIN != 0 {
            self.add_flags(node, flags::OPTIONAL_CHAIN);
        }
        self.finish(node, pos)
    }

    fn parse_template_expression(&mut self, is_tagged_template: bool) -> NodeId {
        let pos = self.node_pos();
        let head = self.parse_template_head(is_tagged_template);
        let spans_pos = self.node_pos();
        let mut list = Vec::new();
        loop {
            let span_pos = self.node_pos();
            let expression = self.allow_in_and(Self::parse_expression);
            let literal = self.parse_literal_of_template_span(is_tagged_template);
            let node = self.make(k::TEMPLATE_SPAN, &[(F::Expression, expression), (F::Literal, literal)]);
            list.push(self.finish(node, span_pos));
            if self.tree.kind(literal) != k::TEMPLATE_MIDDLE {
                break;
            }
        }
        let spans = self.node_array(list, spans_pos);
        let node = self.make(k::TEMPLATE_EXPRESSION, &[(F::Head, head), (F::TemplateSpans, spans)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_call_expression_rest(&mut self, pos: usize, mut expression: NodeId) -> NodeId {
        loop {
            expression = self.parse_member_expression_rest(pos, expression, true);
            let mut type_arguments = 0;
            let question_dot = self.parse_optional_token(k::QUESTION_DOT_TOKEN);
            if question_dot != 0 {
                type_arguments = self.try_parse(Self::parse_type_arguments_in_expression).unwrap_or(0);
                if self.is_template_start_of_tagged_template() {
                    expression = self.parse_tagged_template_rest(pos, expression, question_dot, type_arguments);
                    continue;
                }
            }
            if type_arguments != 0 || self.token == k::OPEN_PAREN_TOKEN {
                if question_dot == 0 && self.tree.kind(expression) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
                    type_arguments = self.tree.slot(expression, F::TypeArguments);
                    expression = self.tree.child(expression, F::Expression);
                }
                let arguments = self.parse_argument_list();
                let is_optional_chain = question_dot != 0 || self.try_reparse_optional_chain(expression);
                let node = self.make(
                    k::CALL_EXPRESSION,
                    &[
                        (F::Expression, expression),
                        (F::QuestionDotToken, question_dot),
                        (F::TypeArguments, type_arguments),
                        (F::Arguments, arguments),
                    ],
                );
                if is_optional_chain {
                    self.add_flags(node, flags::OPTIONAL_CHAIN);
                }
                expression = self.finish(node, pos);
                continue;
            }
            if question_dot != 0 {
                let name = self.create_missing_node(k::IDENTIFIER, false, Some(d::Identifier_expected), &[]);
                let node = self.make(
                    k::PROPERTY_ACCESS_EXPRESSION,
                    &[(F::Expression, expression), (F::QuestionDotToken, question_dot), (F::Name, name)],
                );
                self.add_flags(node, flags::OPTIONAL_CHAIN);
                expression = self.finish(node, pos);
            }
            break;
        }
        expression
    }

    fn parse_argument_list(&mut self) -> u32 {
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let result = self.parse_delimited_list(ARGUMENT_EXPRESSIONS, Self::parse_argument_expression);
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        result
    }

    /// `None` when what follows is not a type argument list.
    fn parse_type_arguments_in_expression(&mut self) -> Option<u32> {
        if self.context_flags & flags::JAVASCRIPT_FILE != 0 {
            return None;
        }
        if self.re_scan_less_than_token() != k::LESS_THAN_TOKEN {
            return None;
        }
        self.next_token();
        let type_arguments = self.parse_delimited_list(TYPE_ARGUMENTS, Self::parse_type);
        if self.re_scan_greater_token() != k::GREATER_THAN_TOKEN {
            return None;
        }
        self.next_token();
        (type_arguments != 0 && self.can_follow_type_arguments_in_expression()).then_some(type_arguments)
    }

    fn can_follow_type_arguments_in_expression(&mut self) -> bool {
        match self.token {
            k::OPEN_PAREN_TOKEN | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD => true,
            k::LESS_THAN_TOKEN | k::GREATER_THAN_TOKEN | k::PLUS_TOKEN | k::MINUS_TOKEN => false,
            _ => self.scan.has_preceding_line_break() || self.is_binary_operator() || !self.is_start_of_expression(),
        }
    }

    // ---- primary ----

    pub(super) fn parse_primary_expression(&mut self) -> NodeId {
        const IS_INVALID: u32 = OCTAL | CONTAINS_LEADING_ZERO | CONTAINS_INVALID_SEPARATOR | CONTAINS_INVALID_ESCAPE;
        match self.token {
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL => {
                if self.scan.token_flags & IS_INVALID != 0 {
                    self.re_scan_template_token(false);
                }
                return self.parse_literal_node();
            }
            k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL => return self.parse_literal_node(),
            k::THIS_KEYWORD | k::SUPER_KEYWORD | k::NULL_KEYWORD | k::TRUE_KEYWORD | k::FALSE_KEYWORD => {
                return self.parse_token_node()
            }
            k::OPEN_PAREN_TOKEN => return self.parse_parenthesized_expression(),
            k::OPEN_BRACKET_TOKEN => return self.parse_array_literal_expression(),
            k::OPEN_BRACE_TOKEN => return self.parse_object_literal_expression(),
            k::ASYNC_KEYWORD => {
                if self.look_ahead(Self::next_token_is_function_keyword_on_same_line) {
                    return self.parse_function_expression();
                }
            }
            k::AT_TOKEN => return self.parse_decorated_expression(),
            k::CLASS_KEYWORD => return self.parse_class_expression(),
            k::FUNCTION_KEYWORD => return self.parse_function_expression(),
            k::NEW_KEYWORD => return self.parse_new_expression_or_new_dot_target(),
            k::SLASH_TOKEN | k::SLASH_EQUALS_TOKEN => {
                if self.re_scan_slash_token() == k::REGULAR_EXPRESSION_LITERAL {
                    return self.parse_literal_node();
                }
            }
            k::TEMPLATE_HEAD => return self.parse_template_expression(false),
            k::PRIVATE_IDENTIFIER => return self.parse_private_identifier(),
            _ => {}
        }
        self.parse_identifier_message(d::Expression_expected)
    }

    fn parse_parenthesized_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let expression = self.allow_in_and(Self::parse_expression);
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        let node = self.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, expression)]);
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    fn parse_spread_element(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::DOT_DOT_DOT_TOKEN);
        let expression = self.parse_assignment_expression_or_higher(true);
        let node = self.make(k::SPREAD_ELEMENT, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn parse_argument_or_array_literal_element(&mut self) -> NodeId {
        match self.token {
            k::DOT_DOT_DOT_TOKEN => self.parse_spread_element(),
            k::COMMA_TOKEN => {
                let node = self.tree.alloc(k::OMITTED_EXPRESSION);
                let pos = self.node_pos();
                self.finish(node, pos)
            }
            _ => self.parse_assignment_expression_or_higher(true),
        }
    }

    pub(super) fn parse_argument_expression(&mut self) -> NodeId {
        self.outside(
            flags::DISALLOW_IN_CONTEXT | flags::DECORATOR_CONTEXT,
            Self::parse_argument_or_array_literal_element,
        )
    }

    fn parse_array_literal_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let open_position = self.scan.token_start;
        let open_parsed = self.parse_expected(k::OPEN_BRACKET_TOKEN);
        let multi_line = self.scan.has_preceding_line_break();
        let elements = self.parse_delimited_list(ARRAY_LITERAL_MEMBERS, Self::parse_argument_or_array_literal_element);
        self.parse_expected_matching_brackets(k::OPEN_BRACKET_TOKEN, k::CLOSE_BRACKET_TOKEN, open_parsed, open_position);
        let node = self.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
        self.set_bits(node, bits::MULTI_LINE, multi_line);
        self.finish(node, pos)
    }

    pub(super) fn parse_object_literal_element(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        if self.parse_optional_token(k::DOT_DOT_DOT_TOKEN) != 0 {
            let expression = self.parse_assignment_expression_or_higher(true);
            let node = self.make(k::SPREAD_ASSIGNMENT, &[(F::Expression, expression)]);
            let node = self.finish(node, pos);
            return self.with_js_doc(node, has_js_doc);
        }
        let modifiers = self.parse_modifiers(true, false, false);
        if self.parse_contextual_modifier(k::GET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::GET_ACCESSOR, 0);
        }
        if self.parse_contextual_modifier(k::SET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::SET_ACCESSOR, 0);
        }
        let asterisk = self.parse_optional_token(k::ASTERISK_TOKEN);
        let token_is_identifier = self.is_identifier();
        let name = self.parse_property_name();
        let question = self.parse_optional_token(k::QUESTION_TOKEN);
        let exclamation = self.parse_optional_token(k::EXCLAMATION_TOKEN);
        if asterisk != 0 || self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN {
            return self.parse_method_declaration(pos, has_js_doc, modifiers, asterisk, name, question, exclamation, None);
        }
        let node;
        let is_shorthand = token_is_identifier && self.token != k::COLON_TOKEN;
        if is_shorthand {
            let equals = self.parse_optional_token(k::EQUALS_TOKEN);
            let initializer = if equals != 0 {
                self.allow_in_and(|p| p.parse_assignment_expression_or_higher(true))
            } else {
                0
            };
            node = self.make(
                k::SHORTHAND_PROPERTY_ASSIGNMENT,
                &[(F::Name, name), (F::ObjectAssignmentInitializer, initializer), (F::EqualsToken, equals)],
            );
        } else {
            self.parse_expected(k::COLON_TOKEN);
            let initializer = self.allow_in_and(|p| p.parse_assignment_expression_or_higher(true));
            node = self.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, initializer)]);
        }
        self.tree.set(node, F::Modifiers, modifiers);
        self.tree.set(node, F::QuestionToken, question);
        self.tree.set(node, F::ExclamationToken, exclamation);
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn parse_object_literal_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let open_position = self.scan.token_start;
        let open_parsed = self.parse_expected(k::OPEN_BRACE_TOKEN);
        let multi_line = self.scan.has_preceding_line_break();
        let properties = self.parse_delimited_list_with(OBJECT_LITERAL_MEMBERS, &|p| p.parse_object_literal_element(), true);
        self.parse_expected_matching_brackets(k::OPEN_BRACE_TOKEN, k::CLOSE_BRACE_TOKEN, open_parsed, open_position);
        let node = self.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        self.set_bits(node, bits::MULTI_LINE, multi_line);
        self.finish(node, pos)
    }

    fn parse_function_expression(&mut self) -> NodeId {
        let saved_decorator_context = self.in_decorator_context();
        self.set_context_flag(false, flags::DECORATOR_CONTEXT);
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = self.parse_modifiers(false, false, false);
        self.parse_expected(k::FUNCTION_KEYWORD);
        let asterisk = self.parse_optional_token(k::ASTERISK_TOKEN);
        let is_generator = if asterisk != 0 { SIG_YIELD } else { 0 };
        let is_async = if self.has_modifier(modifiers, k::ASYNC_KEYWORD) { SIG_AWAIT } else { 0 };
        let name = if is_generator != 0 && is_async != 0 {
            self.inside(flags::YIELD_CONTEXT | flags::AWAIT_CONTEXT, Self::parse_optional_binding_identifier)
        } else if is_generator != 0 {
            self.inside(flags::YIELD_CONTEXT, Self::parse_optional_binding_identifier)
        } else if is_async != 0 {
            self.inside(flags::AWAIT_CONTEXT, Self::parse_optional_binding_identifier)
        } else {
            self.parse_optional_binding_identifier()
        };
        let type_parameters = self.parse_type_parameters();
        let parameters = self.parse_parameters(is_generator | is_async);
        let type_ = self.parse_return_type(k::COLON_TOKEN, false);
        let body = self.parse_function_block(is_generator | is_async, None);
        self.set_context_flag(saved_decorator_context, flags::DECORATOR_CONTEXT);
        let node = self.make(
            k::FUNCTION_EXPRESSION,
            &[
                (F::Modifiers, modifiers),
                (F::AsteriskToken, asterisk),
                (F::Name, name),
                (F::TypeParameters, type_parameters),
                (F::Parameters, parameters),
                (F::Type, type_),
                (F::Body, body),
            ],
        );
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn parse_optional_binding_identifier(&mut self) -> NodeId {
        if self.is_binding_identifier() {
            self.parse_binding_identifier(None)
        } else {
            0
        }
    }

    fn parse_new_expression_or_new_dot_target(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::NEW_KEYWORD);
        if self.parse_optional(k::DOT_TOKEN) {
            let name = self.parse_identifier_name();
            let node = self.make(k::META_PROPERTY, &[(F::Name, name)]);
            self.set_aux(node, u32::from(k::NEW_KEYWORD));
            return self.finish(node, pos);
        }
        let expression_pos = self.node_pos();
        let primary = self.parse_primary_expression();
        let mut expression = self.parse_member_expression_rest(expression_pos, primary, false);
        let mut type_arguments = 0;
        if self.tree.kind(expression) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            type_arguments = self.tree.slot(expression, F::TypeArguments);
            expression = self.tree.child(expression, F::Expression);
        }
        if self.token == k::QUESTION_DOT_TOKEN {
            let text = self.source_text_of(expression);
            self.parse_error_at_current_token(d::Invalid_optional_chain_from_new_expression_Did_you_mean_to_call_0, &[&text]);
        }
        let arguments = if self.token == k::OPEN_PAREN_TOKEN { self.parse_argument_list() } else { 0 };
        let node = self.make(
            k::NEW_EXPRESSION,
            &[(F::Expression, expression), (F::TypeArguments, type_arguments), (F::Arguments, arguments)],
        );
        self.finish(node, pos)
    }

    /// `getTextOfNodeFromSourceText`
    pub(super) fn source_text_of(&self, node: NodeId) -> Vec<u16> {
        if self.node_is_missing(node) {
            return Vec::new();
        }
        let (pos, end) = (self.tree.node(node).pos as usize, self.tree.node(node).end as usize);
        let start = crate::chars::skip_trivia(self.text, pos).min(end);
        self.text[start..end.min(self.text.len())].to_vec()
    }
}

