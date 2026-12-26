//! `services/formatting/rules.ts`, `ruleContext.ts` and `rulesMap.ts`.

use std::sync::OnceLock;

use rustaco_ts_syntax::ast::NodeId;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities::{self as u};

use super::context::{Context, Range, RequestKind};

// `RuleAction`
pub const STOP_PROCESSING_SPACE_ACTIONS: u8 = 1;
pub const STOP_PROCESSING_TOKEN_ACTIONS: u8 = 2;
pub const INSERT_SPACE: u8 = 4;
pub const INSERT_NEW_LINE: u8 = 8;
pub const DELETE_SPACE: u8 = 16;
pub const DELETE_TOKEN: u8 = 32;
pub const INSERT_TRAILING_SEMICOLON: u8 = 64;
const STOP_ACTION: u8 = 3;
const MODIFY_SPACE_ACTION: u8 = 28;
const MODIFY_TOKEN_ACTION: u8 = 96;

pub const CAN_DELETE_NEW_LINES: u8 = 1;

type Predicate = fn(&mut Context) -> bool;

pub struct Rule {
    pub action: u8,
    pub flags: u8,
    context: Vec<Predicate>,
}

struct Tokens {
    kinds: Vec<u16>,
    specific: bool,
}

struct Spec {
    left: Tokens,
    right: Tokens,
    rule: Rule,
}

fn specific(kinds: &[u16]) -> Tokens {
    Tokens { kinds: kinds.to_vec(), specific: true }
}

fn one(kind: u16) -> Tokens {
    specific(&[kind])
}

fn range(from: u16, to: u16) -> Tokens {
    Tokens { kinds: (from..=to).collect(), specific: true }
}

fn any_except(excluded: &[u16]) -> Tokens {
    Tokens { kinds: (0..=u::LAST_TOKEN).filter(|t| *t != k::END_OF_FILE_TOKEN && !excluded.contains(t)).collect(), specific: false }
}

fn any() -> Tokens {
    any_except(&[])
}

fn any_and(extra: u16) -> Tokens {
    let mut kinds = any().kinds;
    kinds.push(extra);
    Tokens { kinds, specific: true }
}

macro_rules! rule {
    ($left:expr, $right:expr, [$($context:expr),*], $action:expr) => {
        rule!($left, $right, [$($context),*], $action, 0)
    };
    ($left:expr, $right:expr, [$($context:expr),*], $action:expr, $flags:expr) => {
        Spec { left: $left, right: $right, rule: Rule { action: $action, flags: $flags, context: vec![$($context),*] } }
    };
}

/// An option that is set and true.
macro_rules! enabled {
    ($name:ident) => {
        (|c: &mut Context| c.options.$name == Some(true)) as Predicate
    };
}
/// An option that is set and false.
macro_rules! disabled {
    ($name:ident) => {
        (|c: &mut Context| c.options.$name == Some(false)) as Predicate
    };
}
macro_rules! disabled_or_unset {
    ($name:ident) => {
        (|c: &mut Context| c.options.$name != Some(true)) as Predicate
    };
}
macro_rules! disabled_unset_or_same_line {
    ($name:ident) => {
        (|c: &mut Context| c.options.$name != Some(true) || c.tokens_on_same_line()) as Predicate
    };
}
macro_rules! enabled_or_unset {
    ($name:ident) => {
        (|c: &mut Context| c.options.$name != Some(false)) as Predicate
    };
}

#[rustfmt::skip]
fn all_rules() -> Vec<Spec> {
    use k::*;
    let keywords = || range(BREAK_KEYWORD, DEFER_KEYWORD);
    let binary_operators = || range(LESS_THAN_TOKEN, CARET_EQUALS_TOKEN);
    let binary_keyword_operators = || specific(&[IN_KEYWORD, INSTANCE_OF_KEYWORD, OF_KEYWORD, AS_KEYWORD, IS_KEYWORD, SATISFIES_KEYWORD]);
    let unary_prefix_operators = || specific(&[PLUS_PLUS_TOKEN, MINUS_MINUS_TOKEN, TILDE_TOKEN, EXCLAMATION_TOKEN]);
    let unary_prefix_expressions = || specific(&[NUMERIC_LITERAL, BIG_INT_LITERAL, IDENTIFIER, OPEN_PAREN_TOKEN, OPEN_BRACKET_TOKEN, OPEN_BRACE_TOKEN, THIS_KEYWORD, NEW_KEYWORD]);
    let unary_preincrement = || specific(&[IDENTIFIER, OPEN_PAREN_TOKEN, THIS_KEYWORD, NEW_KEYWORD]);
    let unary_postincrement = || specific(&[IDENTIFIER, CLOSE_PAREN_TOKEN, CLOSE_BRACKET_TOKEN, NEW_KEYWORD]);
    let comments = || specific(&[SINGLE_LINE_COMMENT_TRIVIA, MULTI_LINE_COMMENT_TRIVIA]);
    let type_names = || specific(&[IDENTIFIER, ANY_KEYWORD, ASSERTS_KEYWORD, BIG_INT_KEYWORD, BOOLEAN_KEYWORD, FALSE_KEYWORD, INFER_KEYWORD, KEY_OF_KEYWORD, NEVER_KEYWORD, NULL_KEYWORD, NUMBER_KEYWORD, OBJECT_KEYWORD, READONLY_KEYWORD, STRING_KEYWORD, SYMBOL_KEYWORD, TYPE_OF_KEYWORD, TRUE_KEYWORD, VOID_KEYWORD, UNDEFINED_KEYWORD, UNIQUE_KEYWORD, UNKNOWN_KEYWORD]);
    let function_open_brace_left = || any_and(MULTI_LINE_COMMENT_TRIVIA);
    let type_script_open_brace_left = || specific(&[IDENTIFIER, GREATER_THAN_TOKEN, MULTI_LINE_COMMENT_TRIVIA, CLASS_KEYWORD, EXPORT_KEYWORD, IMPORT_KEYWORD]);
    let control_open_brace_left = || specific(&[CLOSE_PAREN_TOKEN, MULTI_LINE_COMMENT_TRIVIA, DO_KEYWORD, TRY_KEYWORD, FINALLY_KEYWORD, ELSE_KEYWORD, CATCH_KEYWORD]);
    let same_line = non_jsx_same_line as Predicate;

    vec![
        // ---- high priority -------------------------------------------------------------------
        rule!(any(), comments(), [], STOP_PROCESSING_SPACE_ACTIONS),
        rule!(one(SINGLE_LINE_COMMENT_TRIVIA), any(), [], STOP_PROCESSING_SPACE_ACTIONS),
        rule!(any(), one(COLON_TOKEN), [same_line, not_binary_op, not_type_annotation], DELETE_SPACE),
        rule!(one(COLON_TOKEN), any(), [same_line, not_binary_op, next_parent_not_jsx_namespaced], INSERT_SPACE),
        rule!(any(), one(QUESTION_TOKEN), [same_line, not_binary_op, not_type_annotation], DELETE_SPACE),
        rule!(one(QUESTION_TOKEN), any(), [same_line, conditional_operator], INSERT_SPACE),
        rule!(one(QUESTION_TOKEN), any(), [same_line, non_optional_property], DELETE_SPACE),
        rule!(any(), specific(&[DOT_TOKEN, QUESTION_DOT_TOKEN]), [same_line, not_property_access_on_integer], DELETE_SPACE),
        rule!(specific(&[DOT_TOKEN, QUESTION_DOT_TOKEN]), any(), [same_line], DELETE_SPACE),
        rule!(one(IMPORT_KEYWORD), one(OPEN_PAREN_TOKEN), [same_line, import_type], DELETE_SPACE),
        rule!(unary_prefix_operators(), unary_prefix_expressions(), [same_line, not_binary_op], DELETE_SPACE),
        rule!(one(PLUS_PLUS_TOKEN), unary_preincrement(), [same_line], DELETE_SPACE),
        rule!(one(MINUS_MINUS_TOKEN), unary_preincrement(), [same_line], DELETE_SPACE),
        rule!(unary_postincrement(), one(PLUS_PLUS_TOKEN), [same_line, not_statement_condition], DELETE_SPACE),
        rule!(unary_postincrement(), one(MINUS_MINUS_TOKEN), [same_line, not_statement_condition], DELETE_SPACE),
        rule!(one(PLUS_PLUS_TOKEN), one(PLUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(PLUS_TOKEN), one(PLUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(PLUS_TOKEN), one(PLUS_PLUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(MINUS_MINUS_TOKEN), one(MINUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(MINUS_TOKEN), one(MINUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(MINUS_TOKEN), one(MINUS_MINUS_TOKEN), [same_line, binary_op], INSERT_SPACE),
        rule!(one(CLOSE_BRACE_TOKEN), specific(&[COMMA_TOKEN, SEMICOLON_TOKEN]), [same_line], DELETE_SPACE),
        rule!(any_and(MULTI_LINE_COMMENT_TRIVIA), one(CLOSE_BRACE_TOKEN), [multiline_block], INSERT_NEW_LINE),
        rule!(one(CLOSE_BRACE_TOKEN), any_except(&[CLOSE_PAREN_TOKEN]), [same_line, after_code_block], INSERT_SPACE),
        rule!(one(CLOSE_BRACE_TOKEN), one(ELSE_KEYWORD), [same_line], INSERT_SPACE),
        rule!(one(CLOSE_BRACE_TOKEN), one(WHILE_KEYWORD), [same_line], INSERT_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), one(CLOSE_BRACE_TOKEN), [same_line, object_context], DELETE_SPACE),
        rule!(one(CLOSE_PAREN_TOKEN), one(OPEN_BRACKET_TOKEN), [control_declaration], INSERT_SPACE),
        rule!(one(FUNCTION_KEYWORD), one(ASTERISK_TOKEN), [function_declaration_or_expression], DELETE_SPACE),
        rule!(one(ASTERISK_TOKEN), one(IDENTIFIER), [function_declaration_or_expression], INSERT_SPACE),
        rule!(one(FUNCTION_KEYWORD), any(), [function_declaration], INSERT_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), any(), [multiline_block], INSERT_NEW_LINE),
        rule!(specific(&[GET_KEYWORD, SET_KEYWORD]), one(IDENTIFIER), [function_declaration], INSERT_SPACE),
        rule!(one(YIELD_KEYWORD), one(ASTERISK_TOKEN), [same_line, yield_with_operand], DELETE_SPACE),
        rule!(specific(&[YIELD_KEYWORD, ASTERISK_TOKEN]), any(), [same_line, yield_with_operand], INSERT_SPACE),
        rule!(one(RETURN_KEYWORD), one(SEMICOLON_TOKEN), [same_line], DELETE_SPACE),
        rule!(specific(&[VAR_KEYWORD, THROW_KEYWORD, NEW_KEYWORD, DELETE_KEYWORD, RETURN_KEYWORD, TYPE_OF_KEYWORD, AWAIT_KEYWORD]), any(), [same_line], INSERT_SPACE),
        rule!(specific(&[LET_KEYWORD, CONST_KEYWORD]), any(), [same_line, start_of_variable_declaration_list], INSERT_SPACE),
        rule!(any(), one(OPEN_PAREN_TOKEN), [same_line, call_or_new, previous_not_comma], DELETE_SPACE),
        rule!(any(), binary_keyword_operators(), [same_line, binary_op], INSERT_SPACE),
        rule!(binary_keyword_operators(), any(), [same_line, binary_op], INSERT_SPACE),
        rule!(one(VOID_KEYWORD), any(), [same_line, void_operator], INSERT_SPACE),
        rule!(one(ASYNC_KEYWORD), one(OPEN_PAREN_TOKEN), [arrow_function, same_line], INSERT_SPACE),
        rule!(one(ASYNC_KEYWORD), specific(&[FUNCTION_KEYWORD, IDENTIFIER]), [same_line], INSERT_SPACE),
        rule!(specific(&[IDENTIFIER, CLOSE_PAREN_TOKEN]), specific(&[NO_SUBSTITUTION_TEMPLATE_LITERAL, TEMPLATE_HEAD]), [same_line], DELETE_SPACE),
        rule!(any(), one(IDENTIFIER), [next_parent_jsx_attribute, same_line], INSERT_SPACE),
        rule!(any(), one(SLASH_TOKEN), [jsx_self_closing, same_line], INSERT_SPACE),
        rule!(one(SLASH_TOKEN), one(GREATER_THAN_TOKEN), [jsx_self_closing, same_line], DELETE_SPACE),
        rule!(any(), one(EQUALS_TOKEN), [jsx_attribute, same_line], DELETE_SPACE),
        rule!(one(EQUALS_TOKEN), any(), [jsx_attribute, same_line], DELETE_SPACE),
        rule!(one(IDENTIFIER), one(COLON_TOKEN), [next_parent_jsx_namespaced], DELETE_SPACE),
        rule!(one(COLON_TOKEN), one(IDENTIFIER), [next_parent_jsx_namespaced], DELETE_SPACE),
        rule!(specific(&[MODULE_KEYWORD, REQUIRE_KEYWORD]), one(OPEN_PAREN_TOKEN), [same_line], DELETE_SPACE),
        rule!(specific(&[ABSTRACT_KEYWORD, ACCESSOR_KEYWORD, CLASS_KEYWORD, DECLARE_KEYWORD, DEFAULT_KEYWORD, ENUM_KEYWORD, EXPORT_KEYWORD, EXTENDS_KEYWORD, GET_KEYWORD, IMPLEMENTS_KEYWORD, IMPORT_KEYWORD, INTERFACE_KEYWORD, MODULE_KEYWORD, NAMESPACE_KEYWORD, PRIVATE_KEYWORD, PUBLIC_KEYWORD, PROTECTED_KEYWORD, READONLY_KEYWORD, SET_KEYWORD, STATIC_KEYWORD, TYPE_KEYWORD, FROM_KEYWORD, KEY_OF_KEYWORD, INFER_KEYWORD]), any(), [same_line], INSERT_SPACE),
        rule!(any(), specific(&[EXTENDS_KEYWORD, IMPLEMENTS_KEYWORD, FROM_KEYWORD]), [same_line], INSERT_SPACE),
        rule!(one(STRING_LITERAL), one(OPEN_BRACE_TOKEN), [module_declaration], INSERT_SPACE),
        rule!(any(), one(EQUALS_GREATER_THAN_TOKEN), [same_line], INSERT_SPACE),
        rule!(one(EQUALS_GREATER_THAN_TOKEN), any(), [same_line], INSERT_SPACE),
        rule!(one(DOT_DOT_DOT_TOKEN), one(IDENTIFIER), [same_line], DELETE_SPACE),
        rule!(one(QUESTION_TOKEN), specific(&[CLOSE_PAREN_TOKEN, COMMA_TOKEN]), [same_line, not_binary_op], DELETE_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), one(CLOSE_BRACE_TOKEN), [same_line, object_type], DELETE_SPACE),
        rule!(type_names(), one(LESS_THAN_TOKEN), [same_line, type_argument_context], DELETE_SPACE),
        rule!(one(CLOSE_PAREN_TOKEN), one(LESS_THAN_TOKEN), [same_line, type_argument_context], DELETE_SPACE),
        rule!(one(LESS_THAN_TOKEN), any(), [same_line, type_argument_context], DELETE_SPACE),
        rule!(any(), one(GREATER_THAN_TOKEN), [same_line, type_argument_context], DELETE_SPACE),
        rule!(one(GREATER_THAN_TOKEN), specific(&[OPEN_PAREN_TOKEN, OPEN_BRACKET_TOKEN, GREATER_THAN_TOKEN, COMMA_TOKEN]), [same_line, type_argument_context, not_function_declaration, not_type_assertion], DELETE_SPACE),
        rule!(specific(&[CLOSE_PAREN_TOKEN, IDENTIFIER]), one(AT_TOKEN), [same_line], INSERT_SPACE),
        rule!(one(AT_TOKEN), any(), [same_line], DELETE_SPACE),
        rule!(any(), specific(&[ABSTRACT_KEYWORD, IDENTIFIER, EXPORT_KEYWORD, DEFAULT_KEYWORD, CLASS_KEYWORD, STATIC_KEYWORD, PUBLIC_KEYWORD, PRIVATE_KEYWORD, PROTECTED_KEYWORD, GET_KEYWORD, SET_KEYWORD, OPEN_BRACKET_TOKEN, ASTERISK_TOKEN]), [end_of_decorator_on_same_line], INSERT_SPACE),
        rule!(any(), one(EXCLAMATION_TOKEN), [same_line, non_null_assertion], DELETE_SPACE),
        rule!(one(NEW_KEYWORD), one(OPEN_PAREN_TOKEN), [same_line, constructor_signature], DELETE_SPACE),
        rule!(one(LESS_THAN_TOKEN), one(LESS_THAN_TOKEN), [same_line], INSERT_SPACE),
        // ---- user configurable ---------------------------------------------------------------
        rule!(one(CONSTRUCTOR_KEYWORD), one(OPEN_PAREN_TOKEN), [enabled!(insert_space_after_constructor), same_line], INSERT_SPACE),
        rule!(one(CONSTRUCTOR_KEYWORD), one(OPEN_PAREN_TOKEN), [disabled_or_unset!(insert_space_after_constructor), same_line], DELETE_SPACE),
        rule!(one(COMMA_TOKEN), any(), [enabled!(insert_space_after_comma_delimiter), same_line, not_jsx_element_or_fragment, next_not_close_bracket, next_not_close_paren], INSERT_SPACE),
        rule!(one(COMMA_TOKEN), any(), [disabled_or_unset!(insert_space_after_comma_delimiter), same_line, not_jsx_element_or_fragment], DELETE_SPACE),
        rule!(specific(&[FUNCTION_KEYWORD, ASTERISK_TOKEN]), one(OPEN_PAREN_TOKEN), [enabled!(insert_space_after_function_keyword_for_anonymous_functions), function_declaration], INSERT_SPACE),
        rule!(specific(&[FUNCTION_KEYWORD, ASTERISK_TOKEN]), one(OPEN_PAREN_TOKEN), [disabled_or_unset!(insert_space_after_function_keyword_for_anonymous_functions), function_declaration], DELETE_SPACE),
        rule!(keywords(), one(OPEN_PAREN_TOKEN), [enabled!(insert_space_after_keywords_in_control_flow_statements), control_declaration], INSERT_SPACE),
        rule!(keywords(), one(OPEN_PAREN_TOKEN), [disabled_or_unset!(insert_space_after_keywords_in_control_flow_statements), control_declaration], DELETE_SPACE),
        rule!(one(OPEN_PAREN_TOKEN), any(), [enabled!(insert_space_after_opening_and_before_closing_nonempty_parenthesis), same_line], INSERT_SPACE),
        rule!(any(), one(CLOSE_PAREN_TOKEN), [enabled!(insert_space_after_opening_and_before_closing_nonempty_parenthesis), same_line], INSERT_SPACE),
        rule!(one(OPEN_PAREN_TOKEN), one(OPEN_PAREN_TOKEN), [enabled!(insert_space_after_opening_and_before_closing_nonempty_parenthesis), same_line], INSERT_SPACE),
        rule!(one(OPEN_PAREN_TOKEN), one(CLOSE_PAREN_TOKEN), [same_line], DELETE_SPACE),
        rule!(one(OPEN_PAREN_TOKEN), any(), [disabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_parenthesis), same_line], DELETE_SPACE),
        rule!(any(), one(CLOSE_PAREN_TOKEN), [disabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_parenthesis), same_line], DELETE_SPACE),
        rule!(one(OPEN_BRACKET_TOKEN), any(), [enabled!(insert_space_after_opening_and_before_closing_nonempty_brackets), same_line], INSERT_SPACE),
        rule!(any(), one(CLOSE_BRACKET_TOKEN), [enabled!(insert_space_after_opening_and_before_closing_nonempty_brackets), same_line], INSERT_SPACE),
        rule!(one(OPEN_BRACKET_TOKEN), one(CLOSE_BRACKET_TOKEN), [same_line], DELETE_SPACE),
        rule!(one(OPEN_BRACKET_TOKEN), any(), [disabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_brackets), same_line], DELETE_SPACE),
        rule!(any(), one(CLOSE_BRACKET_TOKEN), [disabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_brackets), same_line], DELETE_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), any(), [enabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_braces), brace_wrapped], INSERT_SPACE),
        rule!(any(), one(CLOSE_BRACE_TOKEN), [enabled_or_unset!(insert_space_after_opening_and_before_closing_nonempty_braces), brace_wrapped], INSERT_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), one(CLOSE_BRACE_TOKEN), [same_line, object_context], DELETE_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), any(), [disabled!(insert_space_after_opening_and_before_closing_nonempty_braces), same_line], DELETE_SPACE),
        rule!(any(), one(CLOSE_BRACE_TOKEN), [disabled!(insert_space_after_opening_and_before_closing_nonempty_braces), same_line], DELETE_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), one(CLOSE_BRACE_TOKEN), [enabled!(insert_space_after_opening_and_before_closing_empty_braces)], INSERT_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), one(CLOSE_BRACE_TOKEN), [disabled!(insert_space_after_opening_and_before_closing_empty_braces), same_line], DELETE_SPACE),
        rule!(specific(&[TEMPLATE_HEAD, TEMPLATE_MIDDLE]), any(), [enabled!(insert_space_after_opening_and_before_closing_template_string_braces), non_jsx_text], INSERT_SPACE, CAN_DELETE_NEW_LINES),
        rule!(any(), specific(&[TEMPLATE_MIDDLE, TEMPLATE_TAIL]), [enabled!(insert_space_after_opening_and_before_closing_template_string_braces), same_line], INSERT_SPACE),
        rule!(specific(&[TEMPLATE_HEAD, TEMPLATE_MIDDLE]), any(), [disabled_or_unset!(insert_space_after_opening_and_before_closing_template_string_braces), non_jsx_text], DELETE_SPACE, CAN_DELETE_NEW_LINES),
        rule!(any(), specific(&[TEMPLATE_MIDDLE, TEMPLATE_TAIL]), [disabled_or_unset!(insert_space_after_opening_and_before_closing_template_string_braces), same_line], DELETE_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), any(), [enabled!(insert_space_after_opening_and_before_closing_jsx_expression_braces), same_line, jsx_expression], INSERT_SPACE),
        rule!(any(), one(CLOSE_BRACE_TOKEN), [enabled!(insert_space_after_opening_and_before_closing_jsx_expression_braces), same_line, jsx_expression], INSERT_SPACE),
        rule!(one(OPEN_BRACE_TOKEN), any(), [disabled_or_unset!(insert_space_after_opening_and_before_closing_jsx_expression_braces), same_line, jsx_expression], DELETE_SPACE),
        rule!(any(), one(CLOSE_BRACE_TOKEN), [disabled_or_unset!(insert_space_after_opening_and_before_closing_jsx_expression_braces), same_line, jsx_expression], DELETE_SPACE),
        rule!(one(SEMICOLON_TOKEN), any(), [enabled!(insert_space_after_semicolon_in_for_statements), same_line, for_context], INSERT_SPACE),
        rule!(one(SEMICOLON_TOKEN), any(), [disabled_or_unset!(insert_space_after_semicolon_in_for_statements), same_line, for_context], DELETE_SPACE),
        rule!(any(), binary_operators(), [enabled!(insert_space_before_and_after_binary_operators), same_line, binary_op], INSERT_SPACE),
        rule!(binary_operators(), any(), [enabled!(insert_space_before_and_after_binary_operators), same_line, binary_op], INSERT_SPACE),
        rule!(any(), binary_operators(), [disabled_or_unset!(insert_space_before_and_after_binary_operators), same_line, binary_op], DELETE_SPACE),
        rule!(binary_operators(), any(), [disabled_or_unset!(insert_space_before_and_after_binary_operators), same_line, binary_op], DELETE_SPACE),
        rule!(any(), one(OPEN_PAREN_TOKEN), [enabled!(insert_space_before_function_parenthesis), same_line, function_declaration], INSERT_SPACE),
        rule!(any(), one(OPEN_PAREN_TOKEN), [disabled_or_unset!(insert_space_before_function_parenthesis), same_line, function_declaration], DELETE_SPACE),
        rule!(control_open_brace_left(), one(OPEN_BRACE_TOKEN), [enabled!(place_open_brace_on_new_line_for_control_blocks), control_declaration, before_multiline_block], INSERT_NEW_LINE, CAN_DELETE_NEW_LINES),
        rule!(function_open_brace_left(), one(OPEN_BRACE_TOKEN), [enabled!(place_open_brace_on_new_line_for_functions), function_declaration, before_multiline_block], INSERT_NEW_LINE, CAN_DELETE_NEW_LINES),
        rule!(type_script_open_brace_left(), one(OPEN_BRACE_TOKEN), [enabled!(place_open_brace_on_new_line_for_functions), type_script_declaration_with_block, before_multiline_block], INSERT_NEW_LINE, CAN_DELETE_NEW_LINES),
        rule!(one(GREATER_THAN_TOKEN), any(), [enabled!(insert_space_after_type_assertion), same_line, type_assertion], INSERT_SPACE),
        rule!(one(GREATER_THAN_TOKEN), any(), [disabled_or_unset!(insert_space_after_type_assertion), same_line, type_assertion], DELETE_SPACE),
        rule!(any(), specific(&[QUESTION_TOKEN, COLON_TOKEN]), [enabled!(insert_space_before_type_annotation), same_line, type_annotation], INSERT_SPACE),
        rule!(any(), specific(&[QUESTION_TOKEN, COLON_TOKEN]), [disabled_or_unset!(insert_space_before_type_annotation), same_line, type_annotation], DELETE_SPACE),
        rule!(one(SEMICOLON_TOKEN), any_and(END_OF_FILE_TOKEN), [(|c: &mut Context| c.options.semicolons == Some(false)) as Predicate, semicolon_deletion], DELETE_TOKEN),
        rule!(any(), any_and(END_OF_FILE_TOKEN), [(|c: &mut Context| c.options.semicolons == Some(true)) as Predicate, semicolon_insertion], INSERT_TRAILING_SEMICOLON),
        // ---- low priority --------------------------------------------------------------------
        rule!(any(), one(SEMICOLON_TOKEN), [same_line], DELETE_SPACE),
        rule!(control_open_brace_left(), one(OPEN_BRACE_TOKEN), [disabled_unset_or_same_line!(place_open_brace_on_new_line_for_control_blocks), control_declaration, not_format_on_enter, same_line_or_before_block], INSERT_SPACE, CAN_DELETE_NEW_LINES),
        rule!(function_open_brace_left(), one(OPEN_BRACE_TOKEN), [disabled_unset_or_same_line!(place_open_brace_on_new_line_for_functions), function_declaration, before_block, not_format_on_enter, same_line_or_before_block], INSERT_SPACE, CAN_DELETE_NEW_LINES),
        rule!(type_script_open_brace_left(), one(OPEN_BRACE_TOKEN), [disabled_unset_or_same_line!(place_open_brace_on_new_line_for_functions), type_script_declaration_with_block, not_format_on_enter, same_line_or_before_block], INSERT_SPACE, CAN_DELETE_NEW_LINES),
        rule!(any(), one(COMMA_TOKEN), [same_line], DELETE_SPACE),
        rule!(any_except(&[ASYNC_KEYWORD, CASE_KEYWORD]), one(OPEN_BRACKET_TOKEN), [same_line], DELETE_SPACE),
        rule!(one(CLOSE_BRACKET_TOKEN), any(), [same_line, not_before_block_in_function_declaration], DELETE_SPACE),
        rule!(one(SEMICOLON_TOKEN), any(), [same_line], INSERT_SPACE),
        rule!(one(FOR_KEYWORD), one(AWAIT_KEYWORD), [same_line], INSERT_SPACE),
        rule!(one(DOT_DOT_DOT_TOKEN), type_names(), [same_line], DELETE_SPACE),
        rule!(specific(&[CLOSE_PAREN_TOKEN, DO_KEYWORD, ELSE_KEYWORD, CASE_KEYWORD]), any(), [same_line, not_jsx_element_or_fragment, not_for_context], INSERT_SPACE),
        rule!(specific(&[TRY_KEYWORD, CATCH_KEYWORD, FINALLY_KEYWORD]), one(OPEN_BRACE_TOKEN), [same_line], INSERT_SPACE),
    ]
}

// ---- the map ---------------------------------------------------------------------------------

const ROW: usize = u::LAST_TOKEN as usize + 1;

pub struct RulesMap {
    rules: Vec<Rule>,
    buckets: Vec<Vec<u16>>,
}

impl RulesMap {
    fn build() -> Self {
        let specs = all_rules();
        let mut buckets: Vec<Vec<u16>> = vec![Vec::new(); ROW * ROW];
        let mut states = vec![0u32; ROW * ROW];
        let mut rules = Vec::new();
        for (index, spec) in specs.into_iter().enumerate() {
            let both = spec.left.specific && spec.right.specific;
            // The position of the rule's sub-bucket, in bits.
            let position: u32 = if spec.rule.action & STOP_ACTION != 0 {
                if both { 0 } else { 5 }
            } else if !spec.rule.context.is_empty() {
                if both { 10 } else { 15 }
            } else if both {
                20
            } else {
                25
            };
            for &left in &spec.left.kinds {
                for &right in &spec.right.kinds {
                    let bucket = left as usize * ROW + right as usize;
                    let state = states[bucket];
                    let mut at = 0;
                    let mut remaining = state;
                    for _ in (0..=position).step_by(5) {
                        at += (remaining & 31) as usize;
                        remaining >>= 5;
                    }
                    buckets[bucket].insert(at, index as u16);
                    let count = (state >> position & 31) + 1;
                    states[bucket] = state & !(31 << position) | count << position;
                }
            }
            rules.push(spec.rule);
        }
        RulesMap { rules, buckets }
    }

    pub fn get() -> &'static RulesMap {
        static MAP: OnceLock<RulesMap> = OnceLock::new();
        MAP.get_or_init(RulesMap::build)
    }

    /// The rules that apply to the context's pair of tokens, in order.
    pub fn matching(&'static self, context: &mut Context) -> Vec<&'static Rule> {
        let (left, right) = (context.current.kind as usize, context.next.kind as usize);
        let mut out: Vec<&'static Rule> = Vec::new();
        let mut mask = 0u8;
        for &index in &self.buckets[left * ROW + right] {
            let rule = &self.rules[index as usize];
            let mut excluded = 0;
            if mask & STOP_PROCESSING_SPACE_ACTIONS != 0 {
                excluded |= MODIFY_SPACE_ACTION;
            }
            if mask & STOP_PROCESSING_TOKEN_ACTIONS != 0 {
                excluded |= MODIFY_TOKEN_ACTION;
            }
            if mask & MODIFY_SPACE_ACTION != 0 {
                excluded |= MODIFY_SPACE_ACTION;
            }
            if mask & MODIFY_TOKEN_ACTION != 0 {
                excluded |= MODIFY_TOKEN_ACTION;
            }
            if rule.action & !excluded != 0 && rule.context.iter().all(|predicate| predicate(context)) {
                out.push(rule);
                mask |= rule.action;
            }
        }
        out
    }
}

// ---- contexts --------------------------------------------------------------------------------

fn context_kind(c: &Context) -> u16 {
    c.cst.kind(c.context_node)
}

fn for_context(c: &mut Context) -> bool {
    context_kind(c) == k::FOR_STATEMENT
}

fn not_for_context(c: &mut Context) -> bool {
    !for_context(c)
}

fn binary_op(c: &mut Context) -> bool {
    let (current, next) = (c.current.kind, c.next.kind);
    let either = |kind: u16| current == kind || next == kind;
    match context_kind(c) {
        k::BINARY_EXPRESSION => u::binary_operator(c.cst.tree, c.context_node) != k::COMMA_TOKEN,
        k::CONDITIONAL_EXPRESSION
        | k::CONDITIONAL_TYPE
        | k::AS_EXPRESSION
        | k::EXPORT_SPECIFIER
        | k::IMPORT_SPECIFIER
        | k::TYPE_PREDICATE
        | k::UNION_TYPE
        | k::INTERSECTION_TYPE
        | k::SATISFIES_EXPRESSION => true,
        k::BINDING_ELEMENT
        | k::TYPE_ALIAS_DECLARATION
        | k::IMPORT_EQUALS_DECLARATION
        | k::EXPORT_ASSIGNMENT
        | k::VARIABLE_DECLARATION
        | k::PARAMETER
        | k::ENUM_MEMBER
        | k::PROPERTY_DECLARATION
        | k::PROPERTY_SIGNATURE => either(k::EQUALS_TOKEN),
        k::FOR_IN_STATEMENT | k::TYPE_PARAMETER => either(k::IN_KEYWORD) || either(k::EQUALS_TOKEN),
        k::FOR_OF_STATEMENT => either(k::OF_KEYWORD),
        _ => false,
    }
}

fn not_binary_op(c: &mut Context) -> bool {
    !binary_op(c)
}

fn type_annotation(c: &mut Context) -> bool {
    let kind = context_kind(c);
    matches!(kind, k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::PARAMETER | k::VARIABLE_DECLARATION)
        || u::is_function_like_kind(kind)
}

fn not_type_annotation(c: &mut Context) -> bool {
    !type_annotation(c)
}

fn non_optional_property(c: &mut Context) -> bool {
    !(context_kind(c) == k::PROPERTY_DECLARATION && c.cst.child(c.context_node, F::QuestionToken) != 0)
}

fn conditional_operator(c: &mut Context) -> bool {
    matches!(context_kind(c), k::CONDITIONAL_EXPRESSION | k::CONDITIONAL_TYPE)
}

fn same_line_or_before_block(c: &mut Context) -> bool {
    c.tokens_on_same_line() || before_block(c)
}

fn brace_wrapped(c: &mut Context) -> bool {
    matches!(context_kind(c), k::OBJECT_BINDING_PATTERN | k::MAPPED_TYPE) || single_line_block(c)
}

fn before_multiline_block(c: &mut Context) -> bool {
    before_block(c) && !(c.next_node_on_one_line() || c.next_block_on_one_line())
}

fn multiline_block(c: &mut Context) -> bool {
    block_context(c) && !(c.context_node_on_one_line() || c.context_block_on_one_line())
}

fn single_line_block(c: &mut Context) -> bool {
    block_context(c) && (c.context_node_on_one_line() || c.context_block_on_one_line())
}

fn block_context(c: &mut Context) -> bool {
    node_is_block_context(c, c.context_node)
}

fn before_block(c: &mut Context) -> bool {
    node_is_block_context(c, c.next_parent)
}

fn node_is_block_context(c: &Context, node: NodeId) -> bool {
    node_is_type_script_declaration_with_block(c, node)
        || matches!(c.cst.kind(node), k::BLOCK | k::CASE_BLOCK | k::OBJECT_LITERAL_EXPRESSION | k::MODULE_BLOCK)
}

fn function_declaration(c: &mut Context) -> bool {
    matches!(
        context_kind(c),
        k::FUNCTION_DECLARATION
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::CALL_SIGNATURE
            | k::FUNCTION_EXPRESSION
            | k::CONSTRUCTOR
            | k::ARROW_FUNCTION
            | k::INTERFACE_DECLARATION
    )
}

fn not_function_declaration(c: &mut Context) -> bool {
    !function_declaration(c)
}

fn function_declaration_or_expression(c: &mut Context) -> bool {
    matches!(context_kind(c), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION)
}

fn type_script_declaration_with_block(c: &mut Context) -> bool {
    node_is_type_script_declaration_with_block(c, c.context_node)
}

fn node_is_type_script_declaration_with_block(c: &Context, node: NodeId) -> bool {
    matches!(
        c.cst.kind(node),
        k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::INTERFACE_DECLARATION
            | k::ENUM_DECLARATION
            | k::TYPE_LITERAL
            | k::MODULE_DECLARATION
            | k::EXPORT_DECLARATION
            | k::NAMED_EXPORTS
            | k::IMPORT_DECLARATION
            | k::NAMED_IMPORTS
    )
}

fn after_code_block(c: &mut Context) -> bool {
    match c.cst.kind(c.current_parent) {
        k::CLASS_DECLARATION | k::MODULE_DECLARATION | k::ENUM_DECLARATION | k::CATCH_CLAUSE | k::MODULE_BLOCK | k::SWITCH_STATEMENT => true,
        k::BLOCK => {
            let parent = c.cst.parent(c.current_parent);
            parent == 0 || !matches!(c.cst.kind(parent), k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION)
        }
        _ => false,
    }
}

fn control_declaration(c: &mut Context) -> bool {
    matches!(
        context_kind(c),
        k::IF_STATEMENT
            | k::SWITCH_STATEMENT
            | k::FOR_STATEMENT
            | k::FOR_IN_STATEMENT
            | k::FOR_OF_STATEMENT
            | k::WHILE_STATEMENT
            | k::TRY_STATEMENT
            | k::DO_STATEMENT
            | k::WITH_STATEMENT
            | k::CATCH_CLAUSE
    )
}

fn object_context(c: &mut Context) -> bool {
    context_kind(c) == k::OBJECT_LITERAL_EXPRESSION
}

fn call_or_new(c: &mut Context) -> bool {
    matches!(context_kind(c), k::CALL_EXPRESSION | k::NEW_EXPRESSION)
}

fn previous_not_comma(c: &mut Context) -> bool {
    c.current.kind != k::COMMA_TOKEN
}

fn next_not_close_bracket(c: &mut Context) -> bool {
    c.next.kind != k::CLOSE_BRACKET_TOKEN
}

fn next_not_close_paren(c: &mut Context) -> bool {
    c.next.kind != k::CLOSE_PAREN_TOKEN
}

fn arrow_function(c: &mut Context) -> bool {
    context_kind(c) == k::ARROW_FUNCTION
}

fn import_type(c: &mut Context) -> bool {
    context_kind(c) == k::IMPORT_TYPE
}

fn non_jsx_same_line(c: &mut Context) -> bool {
    c.tokens_on_same_line() && context_kind(c) != k::JSX_TEXT
}

fn non_jsx_text(c: &mut Context) -> bool {
    context_kind(c) != k::JSX_TEXT
}

fn not_jsx_element_or_fragment(c: &mut Context) -> bool {
    !matches!(context_kind(c), k::JSX_ELEMENT | k::JSX_FRAGMENT)
}

fn jsx_expression(c: &mut Context) -> bool {
    matches!(context_kind(c), k::JSX_EXPRESSION | k::JSX_SPREAD_ATTRIBUTE)
}

fn next_parent_jsx_attribute(c: &mut Context) -> bool {
    let kind = c.cst.kind(c.next_parent);
    kind == k::JSX_ATTRIBUTE
        || kind == k::JSX_NAMESPACED_NAME && c.cst.kind(c.cst.parent(c.next_parent)) == k::JSX_ATTRIBUTE
}

fn jsx_attribute(c: &mut Context) -> bool {
    context_kind(c) == k::JSX_ATTRIBUTE
}

fn next_parent_not_jsx_namespaced(c: &mut Context) -> bool {
    c.cst.kind(c.next_parent) != k::JSX_NAMESPACED_NAME
}

fn next_parent_jsx_namespaced(c: &mut Context) -> bool {
    c.cst.kind(c.next_parent) == k::JSX_NAMESPACED_NAME
}

fn jsx_self_closing(c: &mut Context) -> bool {
    context_kind(c) == k::JSX_SELF_CLOSING_ELEMENT
}

fn not_before_block_in_function_declaration(c: &mut Context) -> bool {
    !function_declaration(c) && !before_block(c)
}

fn end_of_decorator_on_same_line(c: &mut Context) -> bool {
    c.tokens_on_same_line()
        && u::has_syntactic_modifier(c.cst.tree, c.context_node, u::modifier::DECORATOR)
        && in_decorator(c, c.current_parent)
        && !in_decorator(c, c.next_parent)
}

fn in_decorator(c: &Context, mut node: NodeId) -> bool {
    while node != 0 && u::is_expression(c.cst.tree, node) {
        node = c.cst.parent(node);
    }
    node != 0 && c.cst.kind(node) == k::DECORATOR
}

fn start_of_variable_declaration_list(c: &mut Context) -> bool {
    c.cst.kind(c.current_parent) == k::VARIABLE_DECLARATION_LIST && c.cst.start(c.current_parent) == c.current.pos
}

fn not_format_on_enter(c: &mut Context) -> bool {
    c.request != RequestKind::OnEnter
}

fn module_declaration(c: &mut Context) -> bool {
    context_kind(c) == k::MODULE_DECLARATION
}

fn object_type(c: &mut Context) -> bool {
    context_kind(c) == k::TYPE_LITERAL
}

fn constructor_signature(c: &mut Context) -> bool {
    context_kind(c) == k::CONSTRUCT_SIGNATURE
}

fn is_type_argument_or_parameter_or_assertion(c: &Context, token: Range, parent: NodeId) -> bool {
    matches!(token.kind, k::LESS_THAN_TOKEN | k::GREATER_THAN_TOKEN)
        && matches!(
            c.cst.kind(parent),
            k::TYPE_REFERENCE
                | k::TYPE_ASSERTION_EXPRESSION
                | k::TYPE_ALIAS_DECLARATION
                | k::CLASS_DECLARATION
                | k::CLASS_EXPRESSION
                | k::INTERFACE_DECLARATION
                | k::FUNCTION_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::METHOD_DECLARATION
                | k::METHOD_SIGNATURE
                | k::CALL_SIGNATURE
                | k::CONSTRUCT_SIGNATURE
                | k::CALL_EXPRESSION
                | k::NEW_EXPRESSION
                | k::EXPRESSION_WITH_TYPE_ARGUMENTS
        )
}

fn type_argument_context(c: &mut Context) -> bool {
    is_type_argument_or_parameter_or_assertion(c, c.current, c.current_parent)
        || is_type_argument_or_parameter_or_assertion(c, c.next, c.next_parent)
}

fn type_assertion(c: &mut Context) -> bool {
    context_kind(c) == k::TYPE_ASSERTION_EXPRESSION
}

fn not_type_assertion(c: &mut Context) -> bool {
    !type_assertion(c)
}

fn void_operator(c: &mut Context) -> bool {
    c.current.kind == k::VOID_KEYWORD && c.cst.kind(c.current_parent) == k::VOID_EXPRESSION
}

fn yield_with_operand(c: &mut Context) -> bool {
    context_kind(c) == k::YIELD_EXPRESSION && c.cst.child(c.context_node, F::Expression) != 0
}

fn non_null_assertion(c: &mut Context) -> bool {
    context_kind(c) == k::NON_NULL_EXPRESSION
}

fn not_statement_condition(c: &mut Context) -> bool {
    !matches!(
        context_kind(c),
        k::IF_STATEMENT | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::DO_STATEMENT | k::WHILE_STATEMENT
    )
}

fn semicolon_deletion(c: &mut Context) -> bool {
    let mut next_kind = c.next.kind;
    let mut next_start = c.next.pos;
    if (k::SINGLE_LINE_COMMENT_TRIVIA..=k::CONFLICT_MARKER_TRIVIA).contains(&next_kind) {
        let real = if c.next_parent == c.current_parent {
            let root = c.cst.root();
            c.cst.next_token(c.current_parent, root)
        } else {
            c.cst.first_token(c.next_parent)
        };
        let Some(real) = real else { return true };
        next_kind = c.cst.kind(real);
        next_start = c.cst.start(real);
    }
    if c.cst.line(c.current.pos) == c.cst.line(next_start) {
        return next_kind == k::CLOSE_BRACE_TOKEN || next_kind == k::END_OF_FILE_TOKEN;
    }
    if next_kind == k::SEMICOLON_TOKEN && c.current.kind == k::SEMICOLON_TOKEN {
        return true;
    }
    if next_kind == k::SEMICOLON_CLASS_ELEMENT || next_kind == k::SEMICOLON_TOKEN {
        return false;
    }
    let parent = c.current_parent;
    let parent_kind = c.cst.kind(parent);
    if matches!(context_kind(c), k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION) {
        return parent_kind != k::PROPERTY_SIGNATURE || c.cst.child(parent, F::Type) != 0 || next_kind != k::OPEN_PAREN_TOKEN;
    }
    if parent_kind == k::PROPERTY_DECLARATION {
        return c.cst.child(parent, F::Initializer) == 0;
    }
    !matches!(parent_kind, k::FOR_STATEMENT | k::EMPTY_STATEMENT | k::SEMICOLON_CLASS_ELEMENT)
        && !matches!(
            next_kind,
            k::OPEN_BRACKET_TOKEN
                | k::OPEN_PAREN_TOKEN
                | k::PLUS_TOKEN
                | k::MINUS_TOKEN
                | k::SLASH_TOKEN
                | k::REGULAR_EXPRESSION_LITERAL
                | k::COMMA_TOKEN
                | k::TEMPLATE_EXPRESSION
                | k::TEMPLATE_HEAD
                | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | k::DOT_TOKEN
        )
}

fn semicolon_insertion(c: &mut Context) -> bool {
    super::position_is_asi_candidate(c.cst, c.current.end, c.current_parent)
}

fn not_property_access_on_integer(c: &mut Context) -> bool {
    if context_kind(c) != k::PROPERTY_ACCESS_EXPRESSION {
        return true;
    }
    let expression = c.cst.child(c.context_node, F::Expression);
    if c.cst.kind(expression) != k::NUMERIC_LITERAL {
        return true;
    }
    u::source_text_of_node(c.cst.tree, c.cst.text, expression).contains(&u16::from(b'.'))
}
