//! Binary expressions.

use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::{type_facts as facts, type_flags as tf, union_reduction};

/// What a failed operator check asks of the two operand types.
type Related<'p> = fn(&mut Checker<'p>, TypeId, TypeId) -> bool;

const SKIP_ALL_OUTER: u32 = 63;

fn operator_text(operator: u16) -> Vec<u16> {
    utf16(rustaco_ts_syntax::scanner::token_to_string(operator))
}

fn is_assignment_operator(operator: u16) -> bool {
    (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator)
}

fn is_binary_logical_operator(operator: u16) -> bool {
    matches!(operator, k::BAR_BAR_TOKEN | k::AMPERSAND_AMPERSAND_TOKEN)
}

fn is_logical_or_coalescing_operator(operator: u16) -> bool {
    is_binary_logical_operator(operator) || operator == k::QUESTION_QUESTION_TOKEN
}

struct Pending {
    node: Node,
    left_type: TypeId,
    stage: u8,
}

impl<'p> Checker<'p> {
    /// Walks a chain of binary expressions without recursion, since generated code has long ones.
    pub(crate) fn check_binary_expression(&mut self, node: Node, mode: u32) -> TypeId {
        let mut stack = vec![Pending { node, left_type: 0, stage: 0 }];
        let mut last = 0;
        while let Some(top) = stack.last_mut() {
            let node = top.node;
            match top.stage {
                0 => {
                    top.stage = 1;
                    if self.is_in_js_file(node) {
                        self.unported("binary expressions in JavaScript");
                    }
                    self.check_nullish_coalesce_operands(node);
                    let left = self.child(node, F::Left);
                    if self.operator(node) == k::EQUALS_TOKEN
                        && matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION)
                    {
                        let right = self.child(node, F::Right);
                        let source = self.check_expression(right, mode);
                        let this = self.kind(right) == k::THIS_KEYWORD;
                        last = self.check_destructuring_assignment(left, source, mode, this);
                        stack.pop();
                        continue;
                    }
                    if self.kind(left) == k::BINARY_EXPRESSION {
                        stack.push(Pending { node: left, left_type: 0, stage: 0 });
                    } else {
                        last = self.check_expression(left, mode);
                    }
                }
                1 => {
                    top.stage = 2;
                    top.left_type = last;
                    let left_type = last;
                    let operator = self.operator(node);
                    if is_logical_or_coalescing_operator(operator) {
                        let mut parent = self.parent(node);
                        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION
                            || self.kind(parent) == k::BINARY_EXPRESSION && is_logical_or_coalescing_operator(self.operator(parent))
                        {
                            parent = self.parent(parent);
                        }
                        let in_if = self.kind(parent) == k::IF_STATEMENT;
                        let left = self.child(node, F::Left);
                        if operator == k::AMPERSAND_AMPERSAND_TOKEN || in_if {
                            let body = if in_if { self.child(parent, F::ThenStatement) } else { Node::NONE };
                            self.check_testing_known_truthy_callable_or_awaitable_or_enum_member_type(left, left_type, body);
                        }
                        if is_binary_logical_operator(operator) {
                            self.check_truthiness_of_type(left_type, left);
                        }
                    }
                    let right = self.child(node, F::Right);
                    if self.kind(right) == k::BINARY_EXPRESSION {
                        stack.push(Pending { node: right, left_type: 0, stage: 0 });
                    } else {
                        last = self.check_expression(right, mode);
                    }
                }
                _ => {
                    let left_type = top.left_type;
                    let left = self.child(node, F::Left);
                    let token = self.child(node, F::OperatorToken);
                    let right = self.child(node, F::Right);
                    last = self.check_binary_like_expression_worker(left, token, right, left_type, last, mode, node);
                    stack.pop();
                }
            }
        }
        last
    }

    pub(crate) fn check_binary_like_expression(
        &mut self,
        left: Node,
        token: Node,
        right: Node,
        mode: u32,
        error_node: Node,
    ) -> TypeId {
        let operator = self.kind(token);
        if operator == k::EQUALS_TOKEN && matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            let source = self.check_expression(right, mode);
            let this = self.kind(right) == k::THIS_KEYWORD;
            return self.check_destructuring_assignment(left, source, mode, this);
        }
        let left_type = if is_binary_logical_operator(operator) {
            self.check_truthiness_expression(left, mode)
        } else {
            self.check_expression(left, mode)
        };
        let right_type = self.check_expression(right, mode);
        self.check_binary_like_expression_worker(left, token, right, left_type, right_type, mode, error_node)
    }

    #[allow(clippy::too_many_arguments)]
    fn check_binary_like_expression_worker(
        &mut self,
        left: Node,
        token: Node,
        right: Node,
        mut left_type: TypeId,
        mut right_type: TypeId,
        mode: u32,
        error_node: Node,
    ) -> TypeId {
        let operator = self.kind(token);
        let report_node = if error_node.is_some() { error_node } else { token };
        let silent_never = self.intrinsics.silent_never;
        let number = self.intrinsics.number;
        match operator {
            k::ASTERISK_TOKEN
            | k::ASTERISK_ASTERISK_TOKEN
            | k::ASTERISK_EQUALS_TOKEN
            | k::ASTERISK_ASTERISK_EQUALS_TOKEN
            | k::SLASH_TOKEN
            | k::SLASH_EQUALS_TOKEN
            | k::PERCENT_TOKEN
            | k::PERCENT_EQUALS_TOKEN
            | k::MINUS_TOKEN
            | k::MINUS_EQUALS_TOKEN
            | k::LESS_THAN_LESS_THAN_TOKEN
            | k::LESS_THAN_LESS_THAN_EQUALS_TOKEN
            | k::GREATER_THAN_GREATER_THAN_TOKEN
            | k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
            | k::AMPERSAND_TOKEN
            | k::AMPERSAND_EQUALS_TOKEN
            | k::BAR_TOKEN
            | k::BAR_EQUALS_TOKEN
            | k::CARET_TOKEN
            | k::CARET_EQUALS_TOKEN => {
                if left_type == silent_never || right_type == silent_never {
                    return silent_never;
                }
                left_type = self.check_non_null_type(left_type, left);
                right_type = self.check_non_null_type(right_type, right);
                let suggested = match operator {
                    k::BAR_TOKEN | k::BAR_EQUALS_TOKEN => Some(k::BAR_BAR_TOKEN),
                    k::CARET_TOKEN | k::CARET_EQUALS_TOKEN => Some(k::EXCLAMATION_EQUALS_EQUALS_TOKEN),
                    k::AMPERSAND_TOKEN | k::AMPERSAND_EQUALS_TOKEN => Some(k::AMPERSAND_AMPERSAND_TOKEN),
                    _ => None,
                };
                if let Some(suggested) = suggested {
                    if self.flags(left_type) & tf::BOOLEAN_LIKE != 0 && self.flags(right_type) & tf::BOOLEAN_LIKE != 0 {
                        self.error(
                            report_node,
                            d::The_0_operator_is_not_allowed_for_boolean_types_Consider_using_1_instead,
                            &[&operator_text(operator), &operator_text(suggested)],
                        );
                        return number;
                    }
                }
                let left_ok = self.check_arithmetic_operand_type(
                    left,
                    left_type,
                    d::The_left_hand_side_of_an_arithmetic_operation_must_be_of_type_any_number_bigint_or_an_enum_type,
                );
                let right_ok = self.check_arithmetic_operand_type(
                    right,
                    right_type,
                    d::The_right_hand_side_of_an_arithmetic_operation_must_be_of_type_any_number_bigint_or_an_enum_type,
                );
                let result = if self.is_type_assignable_to_kind(left_type, tf::ANY_OR_UNKNOWN)
                    && self.is_type_assignable_to_kind(right_type, tf::ANY_OR_UNKNOWN)
                    || !(self.maybe_type_of_kind(left_type, tf::BIG_INT_LIKE) || self.maybe_type_of_kind(right_type, tf::BIG_INT_LIKE))
                {
                    number
                } else if self.both_are_big_int_like(left_type, right_type) {
                    match operator {
                        k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN => {
                            self.report_operator_error(left_type, right_type, token, report_node, None);
                        }
                        k::ASTERISK_ASTERISK_TOKEN | k::ASTERISK_ASTERISK_EQUALS_TOKEN => {
                            if self.program.options.emit_script_target() < 3 {
                                self.error(report_node, d::Exponentiation_cannot_be_performed_on_bigint_values_unless_the_target_option_is_set_to_es2016_or_later, &[]);
                            }
                        }
                        _ => {}
                    }
                    self.intrinsics.bigint
                } else {
                    let related: Related<'p> = |c, a, b| c.both_are_big_int_like(a, b);
                    self.report_operator_error(left_type, right_type, token, report_node, Some(related));
                    self.intrinsics.error
                };
                if left_ok && right_ok {
                    self.check_assignment_operator(left, token, right, left_type, result);
                    if matches!(
                        operator,
                        k::LESS_THAN_LESS_THAN_TOKEN
                            | k::LESS_THAN_LESS_THAN_EQUALS_TOKEN
                            | k::GREATER_THAN_GREATER_THAN_TOKEN
                            | k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
                            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
                            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
                    ) {
                        // An oversized shift is an error only as an enum member's value.
                        let mut outer = self.parent(self.parent(right));
                        while self.kind(outer) == k::PARENTHESIZED_EXPRESSION {
                            outer = self.parent(outer);
                        }
                        if self.kind(outer) == k::ENUM_MEMBER {
                            self.unported("oversized shifts in enum members");
                        }
                    }
                }
                result
            }
            k::PLUS_TOKEN | k::PLUS_EQUALS_TOKEN => {
                if left_type == silent_never || right_type == silent_never {
                    return silent_never;
                }
                if !self.is_type_assignable_to_kind(left_type, tf::STRING_LIKE) && !self.is_type_assignable_to_kind(right_type, tf::STRING_LIKE) {
                    left_type = self.check_non_null_type(left_type, left);
                    right_type = self.check_non_null_type(right_type, right);
                }
                let result = if self.is_type_assignable_to_kind_strict(left_type, tf::NUMBER_LIKE, true)
                    && self.is_type_assignable_to_kind_strict(right_type, tf::NUMBER_LIKE, true)
                {
                    number
                } else if self.is_type_assignable_to_kind_strict(left_type, tf::BIG_INT_LIKE, true)
                    && self.is_type_assignable_to_kind_strict(right_type, tf::BIG_INT_LIKE, true)
                {
                    self.intrinsics.bigint
                } else if self.is_type_assignable_to_kind_strict(left_type, tf::STRING_LIKE, true)
                    || self.is_type_assignable_to_kind_strict(right_type, tf::STRING_LIKE, true)
                {
                    self.intrinsics.string
                } else if self.flags(left_type) & tf::ANY != 0 || self.flags(right_type) & tf::ANY != 0 {
                    if self.is_error_type(left_type) || self.is_error_type(right_type) {
                        self.intrinsics.error
                    } else {
                        self.intrinsics.any
                    }
                } else {
                    0
                };
                if result != 0 && !self.check_for_disallowed_es_symbol_operand(left, right, left_type, right_type, operator) {
                    return result;
                }
                if result == 0 {
                    let related: Related<'p> = |c, a, b| {
                        let close = tf::NUMBER_LIKE | tf::BIG_INT_LIKE | tf::STRING_LIKE | tf::ANY_OR_UNKNOWN;
                        c.is_type_assignable_to_kind(a, close) && c.is_type_assignable_to_kind(b, close)
                    };
                    self.report_operator_error(left_type, right_type, token, report_node, Some(related));
                    return self.intrinsics.any;
                }
                if operator == k::PLUS_EQUALS_TOKEN {
                    self.check_assignment_operator(left, token, right, left_type, result);
                }
                result
            }
            k::LESS_THAN_TOKEN | k::GREATER_THAN_TOKEN | k::LESS_THAN_EQUALS_TOKEN | k::GREATER_THAN_EQUALS_TOKEN => {
                if self.check_for_disallowed_es_symbol_operand(left, right, left_type, right_type, operator) {
                    let checked = self.check_non_null_type(left_type, left);
                    left_type = self.get_base_type_of_literal_type_for_comparison(checked);
                    let checked = self.check_non_null_type(right_type, right);
                    right_type = self.get_base_type_of_literal_type_for_comparison(checked);
                    let related: Related<'p> = |c, a, b| {
                        if c.flags(a) & tf::ANY != 0 || c.flags(b) & tf::ANY != 0 {
                            return true;
                        }
                        let number_or_big_int = c.intrinsics.number_or_big_int;
                        let first = c.is_type_assignable_to(a, number_or_big_int);
                        let second = c.is_type_assignable_to(b, number_or_big_int);
                        first && second || !first && !second && c.are_types_comparable(a, b)
                    };
                    if !related(self, left_type, right_type) {
                        self.report_operator_error(left_type, right_type, token, report_node, Some(related));
                    }
                }
                self.intrinsics.boolean
            }
            k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN => {
                if mode & 64 == 0 {
                    let object_literal = |c: &Checker, n: Node| {
                        matches!(
                            c.kind(n),
                            k::OBJECT_LITERAL_EXPRESSION
                                | k::ARRAY_LITERAL_EXPRESSION
                                | k::REGULAR_EXPRESSION_LITERAL
                                | k::FUNCTION_EXPRESSION
                                | k::CLASS_EXPRESSION
                        )
                    };
                    if object_literal(self, left) || object_literal(self, right) {
                        let equality = matches!(operator, k::EQUALS_EQUALS_TOKEN | k::EQUALS_EQUALS_EQUALS_TOKEN);
                        let text = utf16(if equality { "false" } else { "true" });
                        self.error(report_node, d::This_condition_will_always_return_0_since_JavaScript_compares_objects_by_reference_not_value, &[&text]);
                    }
                    self.check_nan_equality(report_node, operator, left, right);
                    let related: Related<'p> = |c, a, b| c.is_type_equality_comparable_to(a, b) || c.is_type_equality_comparable_to(b, a);
                    if !related(self, left_type, right_type) {
                        self.report_operator_error(left_type, right_type, token, report_node, Some(related));
                    }
                }
                self.intrinsics.boolean
            }
            k::INSTANCE_OF_KEYWORD => self.check_instance_of_expression(left, right, left_type, right_type, mode),
            k::IN_KEYWORD => self.check_in_expression(left, right, left_type, right_type),
            k::AMPERSAND_AMPERSAND_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN => {
                let result = if self.has_type_facts(left_type, facts::TRUTHY) {
                    let source = if self.strict_null_checks() { left_type } else { self.get_base_type_of_literal_type(right_type) };
                    let falsy = self.map_type(source, |c, t| c.definitely_falsy_part(t));
                    self.get_union_type(&[falsy, right_type])
                } else {
                    left_type
                };
                if operator == k::AMPERSAND_AMPERSAND_EQUALS_TOKEN {
                    self.check_assignment_operator(left, token, right, left_type, right_type);
                }
                result
            }
            k::BAR_BAR_TOKEN | k::BAR_BAR_EQUALS_TOKEN => {
                let result = if self.has_type_facts(left_type, facts::FALSY) {
                    let truthy = self.filter_type(left_type, |c, t| c.has_type_facts(t, facts::TRUTHY));
                    let truthy = self.get_non_nullable_type(truthy);
                    self.get_union_type_ex(&[truthy, right_type], union_reduction::SUBTYPE, 0, None, 0)
                } else {
                    left_type
                };
                if operator == k::BAR_BAR_EQUALS_TOKEN {
                    self.check_assignment_operator(left, token, right, left_type, right_type);
                }
                result
            }
            k::QUESTION_QUESTION_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN => {
                let result = if self.has_type_facts(left_type, facts::EQ_UNDEFINED_OR_NULL) {
                    let present = self.get_non_nullable_type(left_type);
                    self.get_union_type_ex(&[present, right_type], union_reduction::SUBTYPE, 0, None, 0)
                } else {
                    left_type
                };
                if operator == k::QUESTION_QUESTION_EQUALS_TOKEN {
                    self.check_assignment_operator(left, token, right, left_type, right_type);
                }
                result
            }
            k::EQUALS_TOKEN => {
                self.check_assignment_operator(left, token, right, left_type, right_type);
                right_type
            }
            k::COMMA_TOKEN => {
                if self.program.options.allow_unreachable_code != Some(true) && self.is_side_effect_free(left) && !self.is_indirect_call(self.parent(left)) {
                    let start = rustaco_ts_syntax::chars::skip_trivia(self.source(left), self.pos(left) as usize);
                    let excused = self.tree(left).parse_diagnostics.iter().any(|diagnostic| {
                        diagnostic.code == d::JSX_expressions_must_have_one_parent_element.code
                            && (diagnostic.start as usize..diagnostic.start as usize + diagnostic.length as usize).contains(&start)
                    });
                    if !excused {
                        self.error(left, d::Left_side_of_comma_operator_is_unused_and_has_no_side_effects, &[]);
                    }
                }
                right_type
            }
            _ => self.unported("this binary operator"),
        }
    }

    fn both_are_big_int_like(&mut self, left: TypeId, right: TypeId) -> bool {
        self.is_type_assignable_to_kind(left, tf::BIG_INT_LIKE) && self.is_type_assignable_to_kind(right, tf::BIG_INT_LIKE)
    }

    fn is_indirect_call(&self, node: Node) -> bool {
        let parent = self.parent(node);
        let left = self.child(node, F::Left);
        if self.kind(parent) != k::PARENTHESIZED_EXPRESSION || self.kind(left) != k::NUMERIC_LITERAL || self.text_u16(left) != utf16("0").as_slice() {
            return false;
        }
        let outer = self.parent(parent);
        let called = self.kind(outer) == k::CALL_EXPRESSION && self.expression(outer) == parent || self.kind(outer) == k::TAGGED_TEMPLATE_EXPRESSION;
        let right = self.child(node, F::Right);
        called
            && (matches!(self.kind(right), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
                || self.kind(right) == k::IDENTIFIER && self.text_u16(right) == utf16("eval").as_slice())
    }

    fn is_side_effect_free(&self, node: Node) -> bool {
        let node = self.skip_parentheses(node);
        match self.kind(node) {
            k::IDENTIFIER
            | k::STRING_LITERAL
            | k::REGULAR_EXPRESSION_LITERAL
            | k::TAGGED_TEMPLATE_EXPRESSION
            | k::TEMPLATE_EXPRESSION
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::NULL_KEYWORD
            | k::UNDEFINED_KEYWORD
            | k::FUNCTION_EXPRESSION
            | k::CLASS_EXPRESSION
            | k::ARROW_FUNCTION
            | k::ARRAY_LITERAL_EXPRESSION
            | k::OBJECT_LITERAL_EXPRESSION
            | k::TYPE_OF_EXPRESSION
            | k::NON_NULL_EXPRESSION
            | k::JSX_SELF_CLOSING_ELEMENT
            | k::JSX_ELEMENT => true,
            k::CONDITIONAL_EXPRESSION => {
                self.is_side_effect_free(self.child(node, F::WhenTrue)) && self.is_side_effect_free(self.child(node, F::WhenFalse))
            }
            k::BINARY_EXPRESSION => {
                !is_assignment_operator(self.operator(node))
                    && self.is_side_effect_free(self.child(node, F::Left))
                    && self.is_side_effect_free(self.child(node, F::Right))
            }
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => matches!(
                self.tree(node).node(node.id).aux as u16,
                k::EXCLAMATION_TOKEN | k::PLUS_TOKEN | k::MINUS_TOKEN | k::TILDE_TOKEN
            ),
            _ => false,
        }
    }

    pub(crate) fn get_base_type_of_literal_type_for_comparison(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & (tf::STRING_LITERAL | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING) != 0 {
            self.intrinsics.string
        } else if flags & (tf::NUMBER_LITERAL | tf::ENUM) != 0 {
            self.intrinsics.number
        } else if flags & tf::BIG_INT_LITERAL != 0 {
            self.intrinsics.bigint
        } else if flags & tf::BOOLEAN_LITERAL != 0 {
            self.intrinsics.boolean
        } else if flags & tf::UNION != 0 {
            self.map_type(t, |c, t| c.get_base_type_of_literal_type_for_comparison(t))
        } else {
            t
        }
    }

    fn definitely_falsy_part(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::STRING != 0 {
            let empty = self.atom("");
            return self.get_string_literal_type(empty);
        }
        if flags & tf::NUMBER != 0 {
            return self.get_number_literal_type(0.0);
        }
        if flags & tf::BIG_INT != 0 {
            let zero = self.atom("0");
            return self.get_big_int_literal_type(false, zero);
        }
        let is_false = t == self.intrinsics.regular_false || t == self.intrinsics.false_;
        let falsy_literal = flags & (tf::STRING_LITERAL | tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL) != 0 && !self.has_type_facts(t, facts::TRUTHY);
        if is_false || flags & (tf::VOID | tf::UNDEFINED | tf::NULL | tf::ANY_OR_UNKNOWN) != 0 || falsy_literal {
            t
        } else {
            self.intrinsics.never
        }
    }

    fn check_assignment_operator(&mut self, left: Node, token: Node, right: Node, left_type: TypeId, value_type: TypeId) {
        let operator = self.kind(token);
        if !is_assignment_operator(operator) {
            return;
        }
        let mut assignee = left_type;
        if operator != k::EQUALS_TOKEN && self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION {
            assignee = self.check_property_access_expression(left, 0, true);
        }
        if self.check_reference_expression(
            left,
            d::The_left_hand_side_of_an_assignment_expression_must_be_a_variable_or_a_property_access,
            d::The_left_hand_side_of_an_assignment_expression_may_not_be_an_optional_property_access,
        ) {
            if self.program.options.exact_optional_property_types
                && self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION
                && self.maybe_type_of_kind(value_type, tf::UNDEFINED)
            {
                self.unported("exact optional property assignment");
            }
            self.check_type_assignable_to_and_optionally_elaborate(value_type, assignee, left, right, None);
        }
    }

    fn check_for_disallowed_es_symbol_operand(
        &mut self,
        left: Node,
        right: Node,
        left_type: TypeId,
        right_type: TypeId,
        operator: u16,
    ) -> bool {
        let offending = if self.maybe_type_of_kind_considering_base_constraint(left_type, tf::ES_SYMBOL_LIKE) {
            left
        } else if self.maybe_type_of_kind_considering_base_constraint(right_type, tf::ES_SYMBOL_LIKE) {
            right
        } else {
            return true;
        };
        self.error(offending, d::The_0_operator_cannot_be_applied_to_type_symbol, &[&operator_text(operator)]);
        false
    }

    /// `getAwaitedTypeNoAlias` for what has no `then`; the rest is not ported.
    fn awaited_type_for_operator(&mut self, t: TypeId) -> TypeId {
        let parts = if self.flags(t) & tf::UNION != 0 { self.types_of(t) } else { vec![t] };
        let then = self.atom("then");
        for part in parts {
            if self.flags(part) & (tf::OBJECT | tf::INSTANTIABLE) != 0 && self.get_property_of_type(part, then) != 0 {
                self.unported("awaited types of thenables");
            }
        }
        t
    }

    fn report_operator_error(&mut self, left: TypeId, right: TypeId, token: Node, node: Node, related: Option<Related<'p>>) {
        let mut would_work_with_await = false;
        if let Some(related) = related {
            let awaited_left = self.awaited_type_for_operator(left);
            let awaited_right = self.awaited_type_for_operator(right);
            would_work_with_await = !(awaited_left == left && awaited_right == right) && related(self, awaited_left, awaited_right);
        }
        let (mut effective_left, mut effective_right) = (left, right);
        if let (false, Some(related)) = (would_work_with_await, related) {
            let left_base = self.get_base_type_of_literal_type(left);
            let right_base = self.get_base_type_of_literal_type(right);
            if !related(self, left_base, right_base) {
                effective_left = left_base;
                effective_right = right_base;
            }
        }
        let (left_text, right_text) = self.get_type_names_for_error_display(effective_left, effective_right);
        let operator = self.kind(token);
        let index = if matches!(
            operator,
            k::EQUALS_EQUALS_EQUALS_TOKEN | k::EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN
        ) {
            self.error(node, d::This_comparison_appears_to_be_unintentional_because_the_types_0_and_1_have_no_overlap, &[&left_text, &right_text])
        } else {
            let message: Message = d::Operator_0_cannot_be_applied_to_types_1_and_2;
            self.error(node, message, &[&operator_text(operator), &left_text, &right_text])
        };
        if would_work_with_await {
            let related = self.diagnostic_for_node(node, d::Did_you_forget_to_use_await, &[]);
            self.diagnostics[index].related.push(related);
        }
    }

    fn check_nan_equality(&mut self, node: Node, operator: u16, left: Node, right: Node) {
        let left_nan = self.is_global_nan(left);
        let right_nan = self.is_global_nan(right);
        if !left_nan && !right_nan {
            return;
        }
        let equality = matches!(operator, k::EQUALS_EQUALS_EQUALS_TOKEN | k::EQUALS_EQUALS_TOKEN);
        let text = utf16(if equality { "false" } else { "true" });
        let index = self.error(node, d::This_condition_will_always_return_0, &[&text]);
        if left_nan && right_nan {
            return;
        }
        let negation = matches!(operator, k::EXCLAMATION_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN);
        let location = if left_nan { right } else { left };
        let expression = self.skip_parentheses(location);
        let mut suggestion = utf16(if negation { "!Number.isNaN(" } else { "Number.isNaN(" });
        if u::is_entity_name_expression(self.tree(expression), expression.id) {
            suggestion.extend(self.text_of_node(expression));
        } else {
            suggestion.extend(utf16("..."));
        }
        suggestion.push(u16::from(b')'));
        let related = self.diagnostic_for_node(location, d::Did_you_mean_0, &[&suggestion]);
        self.diagnostics[index].related.push(related);
    }

    fn is_global_nan(&mut self, expression: Node) -> bool {
        let expression = self.skip_parentheses(expression);
        if self.kind(expression) != k::IDENTIFIER || self.text_u16(expression) != utf16("NaN").as_slice() {
            return false;
        }
        let name = self.atom("NaN");
        let global = self.resolve_name(Node::NONE, name, crate::generated::flags::symbol_flags::VALUE, None, false, false);
        global != 0 && global == self.get_resolved_symbol(expression)
    }

    fn check_instance_of_expression(&mut self, left: Node, right: Node, left_type: TypeId, right_type: TypeId, mode: u32) -> TypeId {
        let silent_never = self.intrinsics.silent_never;
        if left_type == silent_never || right_type == silent_never {
            return silent_never;
        }
        if self.flags(left_type) & tf::ANY == 0 && self.all_types_assignable_to_kind(left_type, tf::PRIMITIVE) {
            self.error(left, d::The_left_hand_side_of_an_instanceof_expression_must_be_of_type_any_an_object_type_or_a_type_parameter, &[]);
        }
        let parent = self.parent(left);
        if mode != 0 {
            self.unported("instanceof under inference");
        }
        let signature = self.get_resolved_signature(parent);
        let returned = self.get_return_type_of_signature(signature);
        let boolean = self.intrinsics.boolean;
        self.check_type_assignable_to(
            returned,
            boolean,
            right,
            Some(d::An_object_s_Symbol_hasInstance_method_must_return_a_boolean_value_for_it_to_be_used_on_the_right_hand_side_of_an_instanceof_expression),
        );
        boolean
    }

    pub(crate) fn all_types_assignable_to_kind(&mut self, t: TypeId, kind: u32) -> bool {
        if self.flags(t) & tf::UNION != 0 {
            for part in self.types_of(t) {
                if !self.all_types_assignable_to_kind(part, kind) {
                    return false;
                }
            }
            true
        } else {
            self.is_type_assignable_to_kind(t, kind)
        }
    }

    fn check_in_expression(&mut self, left: Node, right: Node, left_type: TypeId, right_type: TypeId) -> TypeId {
        let silent_never = self.intrinsics.silent_never;
        if left_type == silent_never || right_type == silent_never {
            return silent_never;
        }
        if self.kind(left) == k::PRIVATE_IDENTIFIER {
            if self.program.options.emit_script_target() < 9 || !self.program.options.use_define_for_class_fields() {
                self.check_external_emit_helpers(left);
            }
            if self.node_links(left).resolved_symbol.is_none() && self.containing_class(left).is_some() {
                self.report_nonexistent_property(left, right_type);
            }
        } else {
            let checked = self.check_non_null_type(left_type, left);
            let keys = self.intrinsics.string_number_symbol;
            self.check_type_assignable_to(checked, keys, left, None);
        }
        let checked = self.check_non_null_type(right_type, right);
        let non_primitive = self.intrinsics.non_primitive;
        if self.check_type_assignable_to(checked, non_primitive, right, None) && self.has_empty_object_intersection(right_type) {
            let text = self.type_to_string(right_type);
            self.error(right, d::Type_0_may_represent_a_primitive_value_which_is_not_permitted_as_the_right_operand_of_the_in_operator, &[&text]);
        }
        self.intrinsics.boolean
    }

    fn has_empty_object_intersection(&mut self, t: TypeId) -> bool {
        self.some_type(t, |c, t| {
            t == c.intrinsics.unknown_empty_object
                || c.flags(t) & tf::INTERSECTION != 0 && {
                    let base = c.get_base_constraint_of_type(t);
                    let base = if base != 0 { base } else { t };
                    c.is_empty_anonymous_object_type(base)
                }
        })
    }

    // `??`.

    fn check_nullish_coalesce_operands(&mut self, node: Node) {
        if self.operator(node) != k::QUESTION_QUESTION_TOKEN {
            return;
        }
        let question = operator_text(k::QUESTION_QUESTION_TOKEN);
        let parent = self.parent(node);
        let left = self.child(node, F::Left);
        let right = self.child(node, F::Right);
        if self.kind(parent) == k::BINARY_EXPRESSION {
            let parent_left = self.child(parent, F::Left);
            let operator = self.operator(parent);
            if self.kind(parent_left) == k::BINARY_EXPRESSION && operator == k::BAR_BAR_TOKEN {
                let text = operator_text(operator);
                self.grammar_error_on_node(parent_left, d::_0_and_1_operations_cannot_be_mixed_without_parentheses, &[&question, &text]);
            }
        } else if self.kind(left) == k::BINARY_EXPRESSION {
            let operator = self.operator(left);
            if matches!(operator, k::BAR_BAR_TOKEN | k::AMPERSAND_AMPERSAND_TOKEN) {
                let text = operator_text(operator);
                self.grammar_error_on_node(left, d::_0_and_1_operations_cannot_be_mixed_without_parentheses, &[&text, &question]);
            }
        } else if self.kind(right) == k::BINARY_EXPRESSION {
            let operator = self.operator(right);
            if operator == k::AMPERSAND_AMPERSAND_TOKEN {
                let text = operator_text(operator);
                self.grammar_error_on_node(right, d::_0_and_1_operations_cannot_be_mixed_without_parentheses, &[&question, &text]);
            }
        }
        let left_target = self.at(left, u::skip_outer_expressions(self.tree(left), left.id, SKIP_ALL_OUTER));
        let semantics = self.syntactic_nullishness(left_target);
        if semantics != 3 {
            let message = if semantics == 1 {
                d::This_expression_is_always_nullish
            } else {
                d::Right_operand_of_is_unreachable_because_the_left_operand_is_never_nullish
            };
            self.error(left_target, message, &[]);
        }
        let right_target = self.at(right, u::skip_outer_expressions(self.tree(right), right.id, SKIP_ALL_OUTER));
        let semantics = self.syntactic_nullishness(right_target);
        let outside = self.kind(parent) != k::BINARY_EXPRESSION || self.operator(parent) != k::QUESTION_QUESTION_TOKEN;
        if !outside {
            if semantics == 1 {
                self.error(right_target, d::This_expression_is_always_nullish, &[]);
            } else if semantics == 2 {
                self.error(right_target, d::This_expression_is_never_nullish, &[]);
            }
        }
    }

    fn syntactic_nullishness(&mut self, node: Node) -> u8 {
        let node = self.at(node, u::skip_outer_expressions(self.tree(node), node.id, SKIP_ALL_OUTER));
        match self.kind(node) {
            k::AWAIT_EXPRESSION
            | k::CALL_EXPRESSION
            | k::TAGGED_TEMPLATE_EXPRESSION
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::META_PROPERTY
            | k::NEW_EXPRESSION
            | k::PROPERTY_ACCESS_EXPRESSION
            | k::YIELD_EXPRESSION
            | k::THIS_KEYWORD => 3,
            k::BINARY_EXPRESSION => match self.operator(node) {
                k::EQUALS_TOKEN
                | k::QUESTION_QUESTION_TOKEN
                | k::QUESTION_QUESTION_EQUALS_TOKEN
                | k::BAR_BAR_TOKEN
                | k::BAR_BAR_EQUALS_TOKEN
                | k::AMPERSAND_AMPERSAND_TOKEN
                | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN => 3,
                k::COMMA_TOKEN => {
                    let right = self.child(node, F::Right);
                    self.syntactic_nullishness(right)
                }
                _ => 2,
            },
            k::CONDITIONAL_EXPRESSION => {
                let when_true = self.child(node, F::WhenTrue);
                let when_false = self.child(node, F::WhenFalse);
                self.syntactic_nullishness(when_true) | self.syntactic_nullishness(when_false)
            }
            k::NULL_KEYWORD => 1,
            k::IDENTIFIER => {
                if self.get_resolved_symbol(node) == self.undefined_symbol {
                    1
                } else {
                    3
                }
            }
            _ => 2,
        }
    }
}
