//! Lists and their error recovery (`ParsingContext`).

use super::Parser;
use crate::ast::NodeId;
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{is_keyword, token_is_identifier_or_keyword, token_to_string};

pub(super) const SOURCE_ELEMENTS: u32 = 0;
pub(super) const BLOCK_STATEMENTS: u32 = 1;
pub(super) const SWITCH_CLAUSES: u32 = 2;
pub(super) const SWITCH_CLAUSE_STATEMENTS: u32 = 3;
pub(super) const TYPE_MEMBERS: u32 = 4;
pub(super) const CLASS_MEMBERS: u32 = 5;
pub(super) const ENUM_MEMBERS: u32 = 6;
pub(super) const HERITAGE_CLAUSE_ELEMENT: u32 = 7;
pub(super) const VARIABLE_DECLARATIONS: u32 = 8;
pub(super) const OBJECT_BINDING_ELEMENTS: u32 = 9;
pub(super) const ARRAY_BINDING_ELEMENTS: u32 = 10;
pub(super) const ARGUMENT_EXPRESSIONS: u32 = 11;
pub(super) const OBJECT_LITERAL_MEMBERS: u32 = 12;
pub(super) const JSX_ATTRIBUTES: u32 = 13;
pub(super) const JSX_CHILDREN: u32 = 14;
pub(super) const ARRAY_LITERAL_MEMBERS: u32 = 15;
pub(super) const PARAMETERS: u32 = 16;
pub(super) const JS_DOC_PARAMETERS: u32 = 17;
pub(super) const REST_PROPERTIES: u32 = 18;
pub(super) const TYPE_PARAMETERS: u32 = 19;
pub(super) const TYPE_ARGUMENTS: u32 = 20;
pub(super) const TUPLE_ELEMENT_TYPES: u32 = 21;
pub(super) const HERITAGE_CLAUSES: u32 = 22;
pub(super) const IMPORT_OR_EXPORT_SPECIFIERS: u32 = 23;
pub(super) const IMPORT_ATTRIBUTES: u32 = 24;
pub(super) const JS_DOC_COMMENT_CONTEXT: u32 = 25;
const COUNT: u32 = 26;

impl Parser<'_> {
    fn is_list_element(&mut self, context: u32, in_error_recovery: bool) -> bool {
        if self.reusable_node(context, None).is_some() {
            return true;
        }
        match context {
            SOURCE_ELEMENTS | BLOCK_STATEMENTS | SWITCH_CLAUSE_STATEMENTS => {
                !(self.token == k::SEMICOLON_TOKEN && in_error_recovery) && self.is_start_of_statement()
            }
            SWITCH_CLAUSES => self.token == k::CASE_KEYWORD || self.token == k::DEFAULT_KEYWORD,
            TYPE_MEMBERS => self.look_ahead(Self::is_type_member_start),
            CLASS_MEMBERS => self.look_ahead(Self::is_class_member_start) || (self.token == k::SEMICOLON_TOKEN && !in_error_recovery),
            ENUM_MEMBERS => self.token == k::OPEN_BRACKET_TOKEN || self.is_literal_property_name(),
            OBJECT_LITERAL_MEMBERS => match self.token {
                k::OPEN_BRACKET_TOKEN | k::ASTERISK_TOKEN | k::DOT_DOT_DOT_TOKEN | k::DOT_TOKEN => true,
                _ => self.is_literal_property_name(),
            },
            REST_PROPERTIES => self.is_literal_property_name(),
            OBJECT_BINDING_ELEMENTS => {
                self.token == k::OPEN_BRACKET_TOKEN || self.token == k::DOT_DOT_DOT_TOKEN || self.is_literal_property_name()
            }
            IMPORT_ATTRIBUTES => token_is_identifier_or_keyword(self.token) || self.token == k::STRING_LITERAL,
            HERITAGE_CLAUSE_ELEMENT => {
                if self.token == k::OPEN_BRACE_TOKEN {
                    return self.look_ahead(Self::is_valid_heritage_clause_object_literal);
                }
                if !in_error_recovery {
                    self.is_start_of_left_hand_side_expression() && !self.is_heritage_clause_extends_or_implements_keyword()
                } else {
                    self.is_identifier() && !self.is_heritage_clause_extends_or_implements_keyword()
                }
            }
            VARIABLE_DECLARATIONS => self.is_binding_identifier_or_private_identifier_or_pattern(),
            ARRAY_BINDING_ELEMENTS => {
                self.token == k::COMMA_TOKEN
                    || self.token == k::DOT_DOT_DOT_TOKEN
                    || self.is_binding_identifier_or_private_identifier_or_pattern()
            }
            TYPE_PARAMETERS => self.token == k::IN_KEYWORD || self.token == k::CONST_KEYWORD || self.is_identifier(),
            ARRAY_LITERAL_MEMBERS => match self.token {
                k::COMMA_TOKEN | k::DOT_TOKEN => true,
                _ => self.token == k::DOT_DOT_DOT_TOKEN || self.is_start_of_expression(),
            },
            ARGUMENT_EXPRESSIONS => self.token == k::DOT_DOT_DOT_TOKEN || self.is_start_of_expression(),
            PARAMETERS => self.is_start_of_parameter(false),
            JS_DOC_PARAMETERS => self.is_start_of_parameter(true),
            TYPE_ARGUMENTS | TUPLE_ELEMENT_TYPES => self.token == k::COMMA_TOKEN || self.is_start_of_type(false),
            HERITAGE_CLAUSES => self.is_heritage_clause(),
            IMPORT_OR_EXPORT_SPECIFIERS => {
                if self.token == k::FROM_KEYWORD && self.look_ahead(|p| p.next_token() == k::STRING_LITERAL) {
                    return false;
                }
                if self.token == k::STRING_LITERAL {
                    return true;
                }
                token_is_identifier_or_keyword(self.token)
            }
            JSX_ATTRIBUTES => token_is_identifier_or_keyword(self.token) || self.token == k::OPEN_BRACE_TOKEN,
            JSX_CHILDREN | JS_DOC_COMMENT_CONTEXT => true,
            _ => false,
        }
    }

    fn is_valid_heritage_clause_object_literal(&mut self) -> bool {
        if self.next_token() == k::CLOSE_BRACE_TOKEN {
            let next = self.next_token();
            return matches!(next, k::COMMA_TOKEN | k::OPEN_BRACE_TOKEN | k::EXTENDS_KEYWORD | k::IMPLEMENTS_KEYWORD);
        }
        true
    }

    fn is_heritage_clause_extends_or_implements_keyword(&mut self) -> bool {
        if self.token == k::IMPLEMENTS_KEYWORD || self.token == k::EXTENDS_KEYWORD {
            return self.look_ahead(|p| {
                p.next_token();
                p.is_start_of_expression()
            });
        }
        false
    }

    fn is_list_terminator(&mut self, context: u32) -> bool {
        if self.token == k::END_OF_FILE_TOKEN {
            return true;
        }
        let token = self.token;
        match context {
            BLOCK_STATEMENTS | SWITCH_CLAUSES | TYPE_MEMBERS | CLASS_MEMBERS | ENUM_MEMBERS | OBJECT_LITERAL_MEMBERS
            | OBJECT_BINDING_ELEMENTS | IMPORT_OR_EXPORT_SPECIFIERS | IMPORT_ATTRIBUTES => token == k::CLOSE_BRACE_TOKEN,
            SWITCH_CLAUSE_STATEMENTS => matches!(token, k::CLOSE_BRACE_TOKEN | k::CASE_KEYWORD | k::DEFAULT_KEYWORD),
            HERITAGE_CLAUSE_ELEMENT => matches!(token, k::OPEN_BRACE_TOKEN | k::EXTENDS_KEYWORD | k::IMPLEMENTS_KEYWORD),
            VARIABLE_DECLARATIONS => self.is_variable_declarator_list_terminator(),
            TYPE_PARAMETERS => matches!(
                token,
                k::GREATER_THAN_TOKEN | k::OPEN_PAREN_TOKEN | k::OPEN_BRACE_TOKEN | k::EXTENDS_KEYWORD | k::IMPLEMENTS_KEYWORD
            ),
            ARGUMENT_EXPRESSIONS => token == k::CLOSE_PAREN_TOKEN || token == k::SEMICOLON_TOKEN,
            ARRAY_LITERAL_MEMBERS | TUPLE_ELEMENT_TYPES | ARRAY_BINDING_ELEMENTS => token == k::CLOSE_BRACKET_TOKEN,
            JS_DOC_PARAMETERS | PARAMETERS | REST_PROPERTIES => token == k::CLOSE_PAREN_TOKEN || token == k::CLOSE_BRACKET_TOKEN,
            TYPE_ARGUMENTS => token != k::COMMA_TOKEN,
            HERITAGE_CLAUSES => token == k::OPEN_BRACE_TOKEN || token == k::CLOSE_BRACE_TOKEN,
            JSX_ATTRIBUTES => token == k::GREATER_THAN_TOKEN || token == k::SLASH_TOKEN,
            JSX_CHILDREN => token == k::LESS_THAN_TOKEN && self.look_ahead(|p| p.next_token() == k::SLASH_TOKEN),
            _ => false,
        }
    }

    fn is_variable_declarator_list_terminator(&self) -> bool {
        self.can_parse_semicolon() || is_in_or_of_keyword(self.token) || self.token == k::EQUALS_GREATER_THAN_TOKEN
    }

    fn is_in_some_parsing_context(&mut self) -> bool {
        for context in 0..COUNT {
            if self.parsing_context & (1 << context) != 0 && (self.is_list_element(context, true) || self.is_list_terminator(context)) {
                return true;
            }
        }
        false
    }

    pub(super) fn parse_list(&mut self, context: u32, element: fn(&mut Self) -> NodeId) -> u32 {
        let saved = self.parsing_context;
        self.parsing_context |= 1 << context;
        let mut list = Vec::new();
        let pos = self.node_pos();
        while !self.is_list_terminator(context) {
            if self.is_list_element(context, false) {
                list.push(self.parse_list_element(context, element));
                continue;
            }
            if self.abort_parsing_list_or_move_to_next_token(context) {
                break;
            }
        }
        self.parsing_context = saved;
        self.node_array(list, pos)
    }

    fn abort_parsing_list_or_move_to_next_token(&mut self, context: u32) -> bool {
        self.parsing_context_errors(context);
        if self.is_in_some_parsing_context() {
            return true;
        }
        self.next_token();
        false
    }

    fn parsing_context_errors(&mut self, context: u32) {
        let message = match context {
            SOURCE_ELEMENTS => {
                if self.token == k::DEFAULT_KEYWORD {
                    self.error_expected(k::EXPORT_KEYWORD);
                    return;
                }
                d::Declaration_or_statement_expected
            }
            BLOCK_STATEMENTS => d::Declaration_or_statement_expected,
            SWITCH_CLAUSES => d::case_or_default_expected,
            SWITCH_CLAUSE_STATEMENTS => d::Statement_expected,
            REST_PROPERTIES | TYPE_MEMBERS => d::Property_or_signature_expected,
            CLASS_MEMBERS => d::Unexpected_token_A_constructor_method_accessor_or_property_was_expected,
            ENUM_MEMBERS => d::Enum_member_expected,
            HERITAGE_CLAUSE_ELEMENT => d::Expression_expected,
            VARIABLE_DECLARATIONS | PARAMETERS => {
                if is_keyword(self.token) {
                    let text = crate::utf16(token_to_string(self.token));
                    let message = if context == PARAMETERS {
                        d::_0_is_not_allowed_as_a_parameter_name
                    } else {
                        d::_0_is_not_allowed_as_a_variable_declaration_name
                    };
                    self.parse_error_at_current_token(message, &[&text]);
                    return;
                }
                if context == PARAMETERS {
                    d::Parameter_declaration_expected
                } else {
                    d::Variable_declaration_expected
                }
            }
            OBJECT_BINDING_ELEMENTS => d::Property_destructuring_pattern_expected,
            ARRAY_BINDING_ELEMENTS => d::Array_element_destructuring_pattern_expected,
            ARGUMENT_EXPRESSIONS => d::Argument_expression_expected,
            OBJECT_LITERAL_MEMBERS => d::Property_assignment_expected,
            ARRAY_LITERAL_MEMBERS => d::Expression_or_comma_expected,
            JS_DOC_PARAMETERS => d::Parameter_declaration_expected,
            TYPE_PARAMETERS => d::Type_parameter_declaration_expected,
            TYPE_ARGUMENTS => d::Type_argument_expected,
            TUPLE_ELEMENT_TYPES => d::Type_expected,
            HERITAGE_CLAUSES => d::Unexpected_token_expected,
            IMPORT_OR_EXPORT_SPECIFIERS => {
                if self.token == k::FROM_KEYWORD {
                    let brace = crate::utf16("}");
                    self.parse_error_at_current_token(d::_0_expected, &[&brace]);
                    return;
                }
                d::Identifier_expected
            }
            IMPORT_ATTRIBUTES => d::Identifier_or_string_literal_expected,
            _ => d::Identifier_expected,
        };
        self.parse_error_at_current_token(message, &[]);
    }

    /// Returns 0 (`undefined`) when an element gives no node, as speculative parameters do.
    pub(super) fn parse_delimited_list_with(
        &mut self,
        context: u32,
        element: &dyn Fn(&mut Self) -> NodeId,
        consider_semicolon_as_delimiter: bool,
    ) -> u32 {
        let saved = self.parsing_context;
        self.parsing_context |= 1 << context;
        let mut list = Vec::new();
        let pos = self.node_pos();
        let mut comma_start = None;
        loop {
            if self.is_list_element(context, false) {
                let start_pos = self.scan.full_start_pos;
                let result = self.parse_list_element(context, element);
                if result == 0 {
                    self.parsing_context = saved;
                    return 0;
                }
                list.push(result);
                comma_start = Some(self.scan.token_start);
                if self.parse_optional(k::COMMA_TOKEN) {
                    continue;
                }
                comma_start = None;
                if self.is_list_terminator(context) {
                    break;
                }
                let message = (context == ENUM_MEMBERS).then_some(d::An_enum_member_name_must_be_followed_by_a_or);
                self.parse_expected_with(k::COMMA_TOKEN, message, true);
                if consider_semicolon_as_delimiter && self.token == k::SEMICOLON_TOKEN && !self.scan.has_preceding_line_break() {
                    self.next_token();
                }
                if start_pos == self.scan.full_start_pos {
                    self.next_token();
                }
                continue;
            }
            if self.is_list_terminator(context) {
                break;
            }
            if self.abort_parsing_list_or_move_to_next_token(context) {
                break;
            }
        }
        self.parsing_context = saved;
        let end = self.scan.full_start_pos;
        self.node_array_range(list, pos as i32, end as i32, comma_start.is_some())
    }

    pub(super) fn parse_delimited_list(&mut self, context: u32, element: fn(&mut Self) -> NodeId) -> u32 {
        self.parse_delimited_list_with(context, &element, false)
    }

    pub(super) fn parse_bracketed_list(&mut self, context: u32, element: fn(&mut Self) -> NodeId, open: u16, close: u16) -> u32 {
        if self.parse_expected(open) {
            let result = self.parse_delimited_list(context, element);
            self.parse_expected(close);
            return result;
        }
        self.missing_list()
    }
}

pub(super) fn is_in_or_of_keyword(token: u16) -> bool {
    token == k::IN_KEYWORD || token == k::OF_KEYWORD
}
