//! Types, type members and parameters.

use super::lists::*;
use super::{is_modifier_kind, Parser};
use crate::ast::{bits, flags, NodeId};
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{token_is_identifier_or_keyword, token_to_string};
use crate::schema::F;

/// `SignatureFlags`
pub(super) const SIG_YIELD: u32 = 1;
pub(super) const SIG_AWAIT: u32 = 2;
pub(super) const SIG_TYPE: u32 = 4;
pub(super) const SIG_IGNORE_MISSING_OPEN_BRACE: u32 = 16;
pub(super) const SIG_JSDOC: u32 = 32;

impl Parser<'_> {
    fn parse_entity_name_of_type_reference(&mut self) -> NodeId {
        self.parse_entity_name(true, Some(d::Type_expected))
    }

    pub(super) fn parse_entity_name(&mut self, allow_reserved_words: bool, message: Option<crate::diagnostic::Message>) -> NodeId {
        let pos = self.node_pos();
        let mut entity = if allow_reserved_words {
            let is = token_is_identifier_or_keyword(self.token);
            self.create_identifier(is, message, None)
        } else {
            let is = self.is_identifier();
            self.create_identifier(is, message, None)
        };
        while self.parse_optional(k::DOT_TOKEN) {
            if self.token == k::LESS_THAN_TOKEN {
                break;
            }
            let right = self.parse_right_side_of_dot(allow_reserved_words, false, true);
            let node = self.make(k::QUALIFIED_NAME, &[(F::Left, entity), (F::Right, right)]);
            entity = self.finish(node, pos);
        }
        entity
    }

    pub(super) fn parse_right_side_of_dot(
        &mut self,
        allow_identifier_names: bool,
        allow_private_identifiers: bool,
        allow_unicode_escape_sequence_in_identifier_name: bool,
    ) -> NodeId {
        if self.scan.has_preceding_line_break() && token_is_identifier_or_keyword(self.token) {
            let matches_pattern = self.look_ahead(Self::next_token_is_identifier_or_keyword_on_same_line);
            if matches_pattern {
                return self.create_missing_node(k::IDENTIFIER, true, Some(d::Identifier_expected), &[]);
            }
        }
        if self.token == k::PRIVATE_IDENTIFIER {
            let node = self.parse_private_identifier();
            return if allow_private_identifiers {
                node
            } else {
                self.create_missing_node(k::IDENTIFIER, true, Some(d::Identifier_expected), &[])
            };
        }
        if allow_identifier_names {
            return if allow_unicode_escape_sequence_in_identifier_name {
                self.parse_identifier_name()
            } else {
                self.parse_identifier_name_error_on_unicode_escape_sequence()
            };
        }
        self.parse_identifier()
    }

    fn parse_type_arguments_of_type_reference(&mut self) -> u32 {
        if !self.scan.has_preceding_line_break() && self.re_scan_less_than_token() == k::LESS_THAN_TOKEN {
            return self.parse_bracketed_list(TYPE_ARGUMENTS, Self::parse_type, k::LESS_THAN_TOKEN, k::GREATER_THAN_TOKEN);
        }
        0
    }

    fn parse_type_reference(&mut self) -> NodeId {
        let pos = self.node_pos();
        let name = self.parse_entity_name_of_type_reference();
        let type_arguments = self.parse_type_arguments_of_type_reference();
        let node = self.make(k::TYPE_REFERENCE, &[(F::TypeName, name), (F::TypeArguments, type_arguments)]);
        self.finish(node, pos)
    }

    fn type_has_arrow_function_blocking_parse_error(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            k::TYPE_REFERENCE => self.node_is_missing(self.tree.child(node, F::TypeName)),
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => {
                self.is_missing_list(self.tree.slot(node, F::Parameters))
                    || self.type_has_arrow_function_blocking_parse_error(self.tree.child(node, F::Type))
            }
            k::PARENTHESIZED_TYPE => self.type_has_arrow_function_blocking_parse_error(self.tree.child(node, F::Type)),
            _ => false,
        }
    }

    pub(super) fn return_type_blocks_arrow_function(&self, node: NodeId) -> bool {
        node != 0 && self.type_has_arrow_function_blocking_parse_error(node)
    }

    fn parse_this_type_predicate(&mut self, lhs: NodeId) -> NodeId {
        self.next_token();
        let type_ = self.parse_type();
        let node = self.make(k::TYPE_PREDICATE, &[(F::ParameterName, lhs), (F::Type, type_)]);
        let pos = self.tree.node(lhs).pos as usize;
        self.finish(node, pos)
    }

    fn parse_this_type_node(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        let node = self.tree.alloc(k::THIS_TYPE);
        self.finish(node, pos)
    }

    fn parse_js_doc_all_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        let node = self.tree.alloc(k::JS_DOC_ALL_TYPE);
        self.finish(node, pos)
    }

    fn parse_js_doc_non_nullable_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        let type_ = self.parse_non_array_type();
        let node = self.make(k::JS_DOC_NON_NULLABLE_TYPE, &[(F::Type, type_)]);
        self.finish(node, pos)
    }

    fn parse_js_doc_unknown_or_nullable_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.next_token();
        if matches!(
            self.token,
            k::COMMA_TOKEN | k::CLOSE_BRACE_TOKEN | k::CLOSE_PAREN_TOKEN | k::GREATER_THAN_TOKEN | k::EQUALS_TOKEN | k::BAR_TOKEN
        ) {
            let node = self.tree.alloc(k::JS_DOC_UNKNOWN_TYPE);
            self.finish(node, pos)
        } else {
            let type_ = self.parse_type();
            let node = self.make(k::JS_DOC_NULLABLE_TYPE, &[(F::Type, type_)]);
            self.finish(node, pos)
        }
    }

    fn parse_js_doc_function_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        if self.try_parse_bool(|p| p.next_token() == k::OPEN_PAREN_TOKEN) {
            let parameters = self.parse_parameters(SIG_TYPE | SIG_JSDOC);
            let type_ = self.parse_return_type(k::COLON_TOKEN, false);
            let node = self.make(k::JS_DOC_FUNCTION_TYPE, &[(F::Parameters, parameters), (F::Type, type_)]);
            let node = self.finish(node, pos);
            return self.with_js_doc(node, has_js_doc);
        }
        let name = self.parse_identifier_name();
        let node = self.make(k::TYPE_REFERENCE, &[(F::TypeName, name)]);
        self.finish(node, pos)
    }

    fn parse_js_doc_parameter(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut name = 0;
        if self.token == k::THIS_KEYWORD || self.token == k::NEW_KEYWORD {
            name = self.parse_identifier_name();
            self.parse_expected(k::COLON_TOKEN);
        }
        let type_ = self.parse_js_doc_type();
        let node = self.make(k::PARAMETER, &[(F::Name, name), (F::Type, type_)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_js_doc_type(&mut self) -> NodeId {
        self.scan.set_skip_js_doc_leading_asterisks(true);
        let pos = self.node_pos();
        if self.parse_optional(k::MODULE_KEYWORD) {
            let module_tag = self.tree.alloc(k::JS_DOC_NAMEPATH_TYPE);
            while !matches!(self.token, k::CLOSE_BRACE_TOKEN | k::END_OF_FILE_TOKEN | k::COMMA_TOKEN | k::WHITESPACE_TRIVIA) {
                self.next_token_js_doc();
            }
            self.scan.set_skip_js_doc_leading_asterisks(false);
            return self.finish(module_tag, pos);
        }
        let has_dot_dot_dot = self.parse_optional(k::DOT_DOT_DOT_TOKEN);
        let mut type_ = self.parse_type_or_type_predicate();
        self.scan.set_skip_js_doc_leading_asterisks(false);
        if has_dot_dot_dot {
            let node = self.make(k::JS_DOC_VARIADIC_TYPE, &[(F::Type, type_)]);
            type_ = self.finish(node, pos);
        }
        if self.token == k::EQUALS_TOKEN {
            self.next_token();
            let node = self.make(k::JS_DOC_OPTIONAL_TYPE, &[(F::Type, type_)]);
            return self.finish(node, pos);
        }
        type_
    }

    fn parse_type_query(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::TYPE_OF_KEYWORD);
        let name = self.parse_entity_name(true, None);
        let type_arguments = if !self.scan.has_preceding_line_break() { self.try_parse_type_arguments() } else { 0 };
        let node = self.make(k::TYPE_QUERY, &[(F::ExprName, name), (F::TypeArguments, type_arguments)]);
        self.finish(node, pos)
    }

    fn parse_type_parameter(&mut self) -> NodeId {
        let pos = self.node_pos();
        let modifiers = self.parse_modifiers(false, true, false);
        let name = self.parse_identifier();
        let mut constraint = 0;
        let mut expression = 0;
        if self.parse_optional(k::EXTENDS_KEYWORD) {
            if self.is_start_of_type(false) || !self.is_start_of_expression() {
                constraint = self.parse_type();
            } else {
                expression = self.parse_unary_expression_or_higher();
            }
        }
        let default = if self.parse_optional(k::EQUALS_TOKEN) { self.parse_type() } else { 0 };
        let node = self.make(
            k::TYPE_PARAMETER,
            &[(F::Modifiers, modifiers), (F::Name, name), (F::Constraint, constraint), (F::Default, default), (F::Expression, expression)],
        );
        self.finish(node, pos)
    }

    pub(super) fn parse_type_parameters(&mut self) -> u32 {
        if self.token == k::LESS_THAN_TOKEN {
            return self.parse_bracketed_list(TYPE_PARAMETERS, Self::parse_type_parameter, k::LESS_THAN_TOKEN, k::GREATER_THAN_TOKEN);
        }
        0
    }

    pub(super) fn is_start_of_parameter(&mut self, is_js_doc_parameter: bool) -> bool {
        self.token == k::DOT_DOT_DOT_TOKEN
            || self.is_binding_identifier_or_private_identifier_or_pattern()
            || is_modifier_kind(self.token)
            || self.token == k::AT_TOKEN
            || self.is_start_of_type(!is_js_doc_parameter)
    }

    fn parse_name_of_parameter(&mut self, modifiers: u32) -> NodeId {
        let name = self.parse_identifier_or_pattern(Some(d::Private_identifiers_cannot_be_used_as_parameters));
        let width = self.tree.node(name).end - self.tree.node(name).pos;
        if width == 0 && modifiers == 0 && is_modifier_kind(self.token) {
            self.next_token();
        }
        name
    }

    fn is_parameter_name_start(&self) -> bool {
        self.is_binding_identifier() || self.token == k::OPEN_BRACKET_TOKEN || self.token == k::OPEN_BRACE_TOKEN
    }

    pub(super) fn parse_parameter(&mut self, in_outer_await_context: bool) -> NodeId {
        self.parse_parameter_worker(in_outer_await_context, true)
    }

    /// Returns 0 when `allow_ambiguity` is false and there is no parameter name.
    fn parse_parameter_worker(&mut self, in_outer_await_context: bool, allow_ambiguity: bool) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = if in_outer_await_context {
            self.inside(flags::AWAIT_CONTEXT, |p| p.parse_modifiers(true, false, false))
        } else {
            self.outside(flags::AWAIT_CONTEXT, |p| p.parse_modifiers(true, false, false))
        };
        if self.token == k::THIS_KEYWORD {
            let name = self.create_identifier(true, None, None);
            let type_ = self.parse_type_annotation();
            let node = self.make(k::PARAMETER, &[(F::Modifiers, modifiers), (F::Name, name), (F::Type, type_)]);
            if modifiers != 0 {
                if let Some(&modifier) = self.tree.list_of(modifiers).nodes.first() {
                    self.parse_error_at_node(modifier, d::Neither_decorators_nor_modifiers_may_be_applied_to_this_parameters, &[]);
                }
            }
            let node = self.finish(node, pos);
            return self.with_js_doc(node, has_js_doc);
        }
        let dot_dot_dot = self.parse_optional_token(k::DOT_DOT_DOT_TOKEN);
        if !allow_ambiguity && !self.is_parameter_name_start() {
            return 0;
        }
        let name = self.parse_name_of_parameter(modifiers);
        let question = self.parse_optional_token(k::QUESTION_TOKEN);
        let type_ = self.parse_type_annotation();
        let initializer = self.parse_initializer();
        let node = self.make(
            k::PARAMETER,
            &[
                (F::Modifiers, modifiers),
                (F::DotDotDotToken, dot_dot_dot),
                (F::Name, name),
                (F::QuestionToken, question),
                (F::Type, type_),
                (F::Initializer, initializer),
            ],
        );
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn parse_return_type(&mut self, return_token: u16, is_type: bool) -> NodeId {
        if self.should_parse_return_type(return_token, is_type) {
            return self.allow_conditional_types_and(Self::parse_type_or_type_predicate);
        }
        0
    }

    fn should_parse_return_type(&mut self, return_token: u16, is_type: bool) -> bool {
        if return_token == k::EQUALS_GREATER_THAN_TOKEN {
            self.parse_expected(return_token);
            return true;
        } else if self.parse_optional(k::COLON_TOKEN) {
            return true;
        } else if is_type && self.token == k::EQUALS_GREATER_THAN_TOKEN {
            self.error_expected(k::COLON_TOKEN);
            self.next_token();
            return true;
        }
        false
    }

    pub(super) fn parse_parameters_worker(&mut self, signature_flags: u32, allow_ambiguity: bool) -> u32 {
        let saved_yield = self.in_yield_context();
        let saved_await = self.in_await_context();
        self.set_context_flag(signature_flags & SIG_YIELD != 0, flags::YIELD_CONTEXT);
        self.set_context_flag(signature_flags & SIG_AWAIT != 0, flags::AWAIT_CONTEXT);
        let parameters = if signature_flags & SIG_JSDOC != 0 {
            self.parse_delimited_list(JS_DOC_PARAMETERS, Self::parse_js_doc_parameter)
        } else {
            self.parse_delimited_list_with(PARAMETERS, &|p| p.parse_parameter_worker(saved_await, allow_ambiguity), false)
        };
        self.set_context_flag(saved_yield, flags::YIELD_CONTEXT);
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        parameters
    }

    pub(super) fn parse_parameters(&mut self, signature_flags: u32) -> u32 {
        if !self.parse_expected(k::OPEN_PAREN_TOKEN) {
            return self.missing_list();
        }
        let parameters = self.parse_parameters_worker(signature_flags, true);
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        parameters
    }

    pub(super) fn parse_type_member_semicolon(&mut self) {
        if self.parse_optional(k::COMMA_TOKEN) {
            return;
        }
        self.parse_semicolon();
    }

    fn parse_signature_member(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        if kind == k::CONSTRUCT_SIGNATURE {
            self.parse_expected(k::NEW_KEYWORD);
        }
        let type_parameters = self.parse_type_parameters();
        let parameters = self.parse_parameters(SIG_TYPE);
        let type_ = self.parse_return_type(k::COLON_TOKEN, true);
        self.parse_type_member_semicolon();
        let node = self.make(kind, &[(F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, type_)]);
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn is_index_signature(&mut self) -> bool {
        self.token == k::OPEN_BRACKET_TOKEN && self.look_ahead(Self::is_unambiguously_index_signature)
    }

    fn is_unambiguously_index_signature(&mut self) -> bool {
        self.next_token();
        if self.token == k::DOT_DOT_DOT_TOKEN || self.token == k::CLOSE_BRACKET_TOKEN {
            return true;
        }
        if is_modifier_kind(self.token) {
            self.next_token();
            if self.is_identifier() {
                return true;
            }
        } else if !self.is_identifier() {
            return false;
        } else {
            self.next_token();
        }
        if self.token == k::COLON_TOKEN || self.token == k::COMMA_TOKEN {
            return true;
        }
        if self.token != k::QUESTION_TOKEN {
            return false;
        }
        self.next_token();
        matches!(self.token, k::COLON_TOKEN | k::COMMA_TOKEN | k::CLOSE_BRACKET_TOKEN)
    }

    pub(super) fn parse_index_signature_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let parameters = self.parse_bracketed_list(PARAMETERS, |p| p.parse_parameter(false), k::OPEN_BRACKET_TOKEN, k::CLOSE_BRACKET_TOKEN);
        let type_ = self.parse_type_annotation();
        self.parse_type_member_semicolon();
        let node = self.make(k::INDEX_SIGNATURE, &[(F::Modifiers, modifiers), (F::Parameters, parameters), (F::Type, type_)]);
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    fn parse_property_or_method_signature(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let name = self.parse_property_name();
        let question = self.parse_optional_token(k::QUESTION_TOKEN);
        let node = if self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN {
            let type_parameters = self.parse_type_parameters();
            let parameters = self.parse_parameters(SIG_TYPE);
            let type_ = self.parse_return_type(k::COLON_TOKEN, true);
            self.make(
                k::METHOD_SIGNATURE,
                &[
                    (F::Modifiers, modifiers),
                    (F::Name, name),
                    (F::QuestionToken, question),
                    (F::TypeParameters, type_parameters),
                    (F::Parameters, parameters),
                    (F::Type, type_),
                ],
            )
        } else {
            let type_ = self.parse_type_annotation();
            let node = self.make(
                k::PROPERTY_SIGNATURE,
                &[(F::Modifiers, modifiers), (F::Name, name), (F::QuestionToken, question), (F::Type, type_)],
            );
            if self.token == k::EQUALS_TOKEN {
                let initializer = self.parse_initializer();
                self.tree.set(node, F::Initializer, initializer);
            }
            node
        };
        self.parse_type_member_semicolon();
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn is_type_member_start(&mut self) -> bool {
        if matches!(self.token, k::OPEN_PAREN_TOKEN | k::LESS_THAN_TOKEN | k::GET_KEYWORD | k::SET_KEYWORD) {
            return true;
        }
        let mut id_token = false;
        while is_modifier_kind(self.token) {
            id_token = true;
            self.next_token();
        }
        if self.token == k::OPEN_BRACKET_TOKEN {
            return true;
        }
        if self.is_literal_property_name() {
            id_token = true;
            self.next_token();
        }
        if id_token {
            return matches!(
                self.token,
                k::OPEN_PAREN_TOKEN | k::LESS_THAN_TOKEN | k::QUESTION_TOKEN | k::COLON_TOKEN | k::COMMA_TOKEN
            ) || self.can_parse_semicolon();
        }
        false
    }

    fn parse_type_member(&mut self) -> NodeId {
        if self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN {
            return self.parse_signature_member(k::CALL_SIGNATURE);
        }
        if self.token == k::NEW_KEYWORD && self.look_ahead(Self::next_token_is_open_paren_or_less_than) {
            return self.parse_signature_member(k::CONSTRUCT_SIGNATURE);
        }
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = self.parse_modifiers(false, false, false);
        if self.parse_contextual_modifier(k::GET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::GET_ACCESSOR, SIG_TYPE);
        }
        if self.parse_contextual_modifier(k::SET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::SET_ACCESSOR, SIG_TYPE);
        }
        if self.is_index_signature() {
            return self.parse_index_signature_declaration(pos, has_js_doc, modifiers);
        }
        self.parse_property_or_method_signature(pos, has_js_doc, modifiers)
    }

    pub(super) fn next_token_is_open_paren_or_less_than(&mut self) -> bool {
        self.next_token();
        self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN
    }

    fn parse_type_literal(&mut self) -> NodeId {
        let pos = self.node_pos();
        let members = self.parse_object_type_members();
        let node = self.make(k::TYPE_LITERAL, &[(F::Members, members)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_object_type_members(&mut self) -> u32 {
        if self.parse_expected(k::OPEN_BRACE_TOKEN) {
            let members = self.parse_list(TYPE_MEMBERS, Self::parse_type_member);
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
            members
        } else {
            self.missing_list()
        }
    }

    fn is_start_of_mapped_type(&mut self) -> bool {
        self.next_token();
        if self.token == k::PLUS_TOKEN || self.token == k::MINUS_TOKEN {
            return self.next_token() == k::READONLY_KEYWORD;
        }
        if self.token == k::READONLY_KEYWORD {
            self.next_token();
        }
        if self.token != k::OPEN_BRACKET_TOKEN {
            return false;
        }
        self.next_token();
        self.is_identifier() && self.next_token() == k::IN_KEYWORD
    }

    fn parse_mapped_type_parameter(&mut self) -> NodeId {
        let pos = self.node_pos();
        let name = self.parse_identifier_name();
        self.parse_expected(k::IN_KEYWORD);
        let type_ = self.parse_type();
        let node = self.make(k::TYPE_PARAMETER, &[(F::Name, name), (F::Constraint, type_)]);
        self.finish(node, pos)
    }

    fn parse_mapped_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACE_TOKEN);
        let mut readonly = 0;
        if matches!(self.token, k::READONLY_KEYWORD | k::PLUS_TOKEN | k::MINUS_TOKEN) {
            readonly = self.parse_token_node();
            if self.tree.kind(readonly) != k::READONLY_KEYWORD {
                self.parse_expected(k::READONLY_KEYWORD);
            }
        }
        self.parse_expected(k::OPEN_BRACKET_TOKEN);
        let type_parameter = self.parse_mapped_type_parameter();
        let name_type = if self.parse_optional(k::AS_KEYWORD) { self.parse_type() } else { 0 };
        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        let mut question = 0;
        if matches!(self.token, k::QUESTION_TOKEN | k::PLUS_TOKEN | k::MINUS_TOKEN) {
            question = self.parse_token_node();
            if self.tree.kind(question) != k::QUESTION_TOKEN {
                self.parse_expected(k::QUESTION_TOKEN);
            }
        }
        let type_ = self.parse_type_annotation();
        self.parse_semicolon();
        let members = self.parse_list(TYPE_MEMBERS, Self::parse_type_member);
        self.parse_expected(k::CLOSE_BRACE_TOKEN);
        let node = self.make(
            k::MAPPED_TYPE,
            &[
                (F::ReadonlyToken, readonly),
                (F::TypeParameter, type_parameter),
                (F::NameType, name_type),
                (F::QuestionToken, question),
                (F::Type, type_),
                (F::Members, members),
            ],
        );
        self.finish(node, pos)
    }

    fn parse_tuple_element_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        if self.parse_optional(k::DOT_DOT_DOT_TOKEN) {
            let type_ = self.parse_type();
            let node = self.make(k::REST_TYPE, &[(F::Type, type_)]);
            return self.finish(node, pos);
        }
        let type_ = self.parse_type();
        if self.tree.kind(type_) == k::JS_DOC_NULLABLE_TYPE {
            let inner = self.tree.child(type_, F::Type);
            if self.tree.node(type_).pos == self.tree.node(inner).pos {
                let node = self.make(k::OPTIONAL_TYPE, &[(F::Type, inner)]);
                let (pos, end, node_flags) = {
                    let t = self.tree.node(type_);
                    (t.pos as usize, t.end as usize, t.flags)
                };
                self.set_range(node, pos, end);
                self.tree.node_mut(node).flags = node_flags;
                return node;
            }
        }
        type_
    }

    fn is_next_token_colon_or_question_colon(&mut self) -> bool {
        self.next_token() == k::COLON_TOKEN || (self.token == k::QUESTION_TOKEN && self.next_token() == k::COLON_TOKEN)
    }

    fn is_tuple_element_name(&mut self) -> bool {
        if self.token == k::DOT_DOT_DOT_TOKEN {
            let next = self.next_token();
            return token_is_identifier_or_keyword(next) && self.is_next_token_colon_or_question_colon();
        }
        token_is_identifier_or_keyword(self.token) && self.is_next_token_colon_or_question_colon()
    }

    fn parse_tuple_element_name_or_tuple_element_type(&mut self) -> NodeId {
        if self.look_ahead(Self::is_tuple_element_name) {
            let pos = self.node_pos();
            let has_js_doc = self.has_preceding_js_doc_comment();
            let dot_dot_dot = self.parse_optional_token(k::DOT_DOT_DOT_TOKEN);
            let name = self.parse_identifier_name();
            let question = self.parse_optional_token(k::QUESTION_TOKEN);
            self.parse_expected(k::COLON_TOKEN);
            let type_ = self.parse_tuple_element_type();
            let node = self.make(
                k::NAMED_TUPLE_MEMBER,
                &[(F::DotDotDotToken, dot_dot_dot), (F::Name, name), (F::QuestionToken, question), (F::Type, type_)],
            );
            let node = self.finish(node, pos);
            return self.with_js_doc(node, has_js_doc);
        }
        self.parse_tuple_element_type()
    }

    fn parse_tuple_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        let elements = self.parse_bracketed_list(
            TUPLE_ELEMENT_TYPES,
            Self::parse_tuple_element_name_or_tuple_element_type,
            k::OPEN_BRACKET_TOKEN,
            k::CLOSE_BRACKET_TOKEN,
        );
        let node = self.make(k::TUPLE_TYPE, &[(F::Elements, elements)]);
        self.finish(node, pos)
    }

    fn parse_parenthesized_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let type_ = self.parse_type();
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        let node = self.make(k::PARENTHESIZED_TYPE, &[(F::Type, type_)]);
        self.finish(node, pos)
    }

    fn parse_function_or_constructor_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let mut modifiers = 0;
        if self.token == k::ABSTRACT_KEYWORD {
            let modifier_pos = self.node_pos();
            self.next_token();
            let modifier = self.tree.alloc(k::ABSTRACT_KEYWORD);
            let modifier = self.finish(modifier, modifier_pos);
            modifiers = self.node_array(vec![modifier], modifier_pos);
        }
        let is_constructor = self.parse_optional(k::NEW_KEYWORD);
        let type_parameters = self.parse_type_parameters();
        let parameters = self.parse_parameters(SIG_TYPE);
        let type_ = self.parse_return_type(k::EQUALS_GREATER_THAN_TOKEN, false);
        let kind = if is_constructor { k::CONSTRUCTOR_TYPE } else { k::FUNCTION_TYPE };
        let node = self.make(kind, &[(F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, type_)]);
        if is_constructor {
            self.tree.set(node, F::Modifiers, modifiers);
        }
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn parse_keyword_and_no_dot(&mut self) -> Option<NodeId> {
        let node = self.parse_token_node();
        (self.token != k::DOT_TOKEN).then_some(node)
    }

    fn parse_literal_type_node(&mut self, negative: bool) -> NodeId {
        let pos = self.node_pos();
        if negative {
            self.next_token();
        }
        let mut expression = if matches!(self.token, k::TRUE_KEYWORD | k::FALSE_KEYWORD | k::NULL_KEYWORD) {
            self.parse_token_node()
        } else {
            self.parse_literal_like_node(self.token)
        };
        if negative {
            let node = self.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, expression)]);
            self.set_aux(node, u32::from(k::MINUS_TOKEN));
            expression = self.finish(node, pos);
        }
        let node = self.make(k::LITERAL_TYPE, &[(F::Literal, expression)]);
        self.finish(node, pos)
    }

    fn parse_import_type(&mut self) -> NodeId {
        self.source_flags |= flags::POSSIBLY_CONTAINS_DYNAMIC_IMPORT;
        let pos = self.node_pos();
        let is_type_of = self.parse_optional(k::TYPE_OF_KEYWORD);
        self.parse_expected(k::IMPORT_KEYWORD);
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let type_ = self.parse_type();
        let mut attributes = 0;
        if self.parse_optional(k::COMMA_TOKEN) {
            let open_brace_position = self.scan.token_start;
            self.parse_expected(k::OPEN_BRACE_TOKEN);
            let current = self.token;
            if current == k::WITH_KEYWORD || current == k::ASSERT_KEYWORD {
                self.next_token();
            } else {
                self.error_expected(k::WITH_KEYWORD);
            }
            self.parse_expected(k::COLON_TOKEN);
            attributes = self.parse_import_attributes(current, true);
            self.parse_optional(k::COMMA_TOKEN);
            if !self.parse_expected(k::CLOSE_BRACE_TOKEN) {
                self.add_brace_related(open_brace_position);
            }
        }
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        let qualifier = if self.parse_optional(k::DOT_TOKEN) { self.parse_entity_name_of_type_reference() } else { 0 };
        let type_arguments = self.parse_type_arguments_of_type_reference();
        let node = self.make(
            k::IMPORT_TYPE,
            &[(F::Argument, type_), (F::Attributes, attributes), (F::Qualifier, qualifier), (F::TypeArguments, type_arguments)],
        );
        self.set_bits(node, bits::TYPE_OF, is_type_of);
        self.finish(node, pos)
    }

    /// Points a missing `}` back to its `{`.
    pub(super) fn add_brace_related(&mut self, open_brace_position: usize) {
        if self.tree.parse_diagnostics.last().is_some_and(|last| last.code == d::_0_expected.code) {
            let related = self.detached_diagnostic(
                open_brace_position,
                1,
                d::The_parser_expected_to_find_a_1_to_match_the_0_token_here,
                &[&crate::utf16("{"), &crate::utf16("}")],
            );
            let last = self.tree.parse_diagnostics.len() - 1;
            self.add_related(Some(last), related);
        }
    }

    fn next_token_is_numeric_or_big_int_literal(&mut self) -> bool {
        self.next_token();
        self.token == k::NUMERIC_LITERAL || self.token == k::BIG_INT_LITERAL
    }

    fn parse_non_array_type(&mut self) -> NodeId {
        match self.token {
            k::ANY_KEYWORD
            | k::UNKNOWN_KEYWORD
            | k::STRING_KEYWORD
            | k::NUMBER_KEYWORD
            | k::BIG_INT_KEYWORD
            | k::SYMBOL_KEYWORD
            | k::BOOLEAN_KEYWORD
            | k::UNDEFINED_KEYWORD
            | k::NEVER_KEYWORD
            | k::OBJECT_KEYWORD => match self.try_parse(Self::parse_keyword_and_no_dot) {
                Some(node) => node,
                None => self.parse_type_reference(),
            },
            k::ASTERISK_EQUALS_TOKEN => {
                self.scan.re_scan_asterisk_equals_token();
                self.parse_js_doc_all_type()
            }
            k::ASTERISK_TOKEN => self.parse_js_doc_all_type(),
            k::QUESTION_QUESTION_TOKEN => {
                self.scan.re_scan_question_token();
                self.parse_js_doc_unknown_or_nullable_type()
            }
            k::QUESTION_TOKEN => self.parse_js_doc_unknown_or_nullable_type(),
            k::FUNCTION_KEYWORD => self.parse_js_doc_function_type(),
            k::EXCLAMATION_TOKEN => self.parse_js_doc_non_nullable_type(),
            k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::STRING_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::NULL_KEYWORD => self.parse_literal_type_node(false),
            k::MINUS_TOKEN => {
                if self.look_ahead(Self::next_token_is_numeric_or_big_int_literal) {
                    self.parse_literal_type_node(true)
                } else {
                    self.parse_type_reference()
                }
            }
            k::VOID_KEYWORD => self.parse_token_node(),
            k::THIS_KEYWORD => {
                let this_keyword = self.parse_this_type_node();
                if self.token == k::IS_KEYWORD && !self.scan.has_preceding_line_break() {
                    self.parse_this_type_predicate(this_keyword)
                } else {
                    this_keyword
                }
            }
            k::TYPE_OF_KEYWORD => {
                if self.look_ahead(|p| p.next_token() == k::IMPORT_KEYWORD) {
                    self.parse_import_type()
                } else {
                    self.parse_type_query()
                }
            }
            k::OPEN_BRACE_TOKEN => {
                if self.look_ahead(Self::is_start_of_mapped_type) {
                    self.parse_mapped_type()
                } else {
                    self.parse_type_literal()
                }
            }
            k::OPEN_BRACKET_TOKEN => self.parse_tuple_type(),
            k::OPEN_PAREN_TOKEN => self.parse_parenthesized_type(),
            k::IMPORT_KEYWORD => self.parse_import_type(),
            k::ASSERTS_KEYWORD => {
                if self.look_ahead(Self::next_token_is_identifier_or_keyword_on_same_line) {
                    self.parse_asserts_type_predicate()
                } else {
                    self.parse_type_reference()
                }
            }
            k::TEMPLATE_HEAD => self.parse_template_type(),
            _ => self.parse_type_reference(),
        }
    }

    pub(super) fn is_start_of_type(&mut self, in_start_of_parameter: bool) -> bool {
        match self.token {
            k::ANY_KEYWORD
            | k::UNKNOWN_KEYWORD
            | k::STRING_KEYWORD
            | k::NUMBER_KEYWORD
            | k::BIG_INT_KEYWORD
            | k::BOOLEAN_KEYWORD
            | k::READONLY_KEYWORD
            | k::SYMBOL_KEYWORD
            | k::UNIQUE_KEYWORD
            | k::VOID_KEYWORD
            | k::UNDEFINED_KEYWORD
            | k::NULL_KEYWORD
            | k::THIS_KEYWORD
            | k::TYPE_OF_KEYWORD
            | k::NEVER_KEYWORD
            | k::OPEN_BRACE_TOKEN
            | k::OPEN_BRACKET_TOKEN
            | k::LESS_THAN_TOKEN
            | k::BAR_TOKEN
            | k::AMPERSAND_TOKEN
            | k::NEW_KEYWORD
            | k::STRING_LITERAL
            | k::NUMERIC_LITERAL
            | k::BIG_INT_LITERAL
            | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD
            | k::OBJECT_KEYWORD
            | k::ASTERISK_TOKEN
            | k::QUESTION_TOKEN
            | k::EXCLAMATION_TOKEN
            | k::DOT_DOT_DOT_TOKEN
            | k::INFER_KEYWORD
            | k::IMPORT_KEYWORD
            | k::ASSERTS_KEYWORD
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::TEMPLATE_HEAD => true,
            k::FUNCTION_KEYWORD => !in_start_of_parameter,
            k::MINUS_TOKEN => !in_start_of_parameter && self.look_ahead(Self::next_token_is_numeric_or_big_int_literal),
            k::OPEN_PAREN_TOKEN => !in_start_of_parameter && self.look_ahead(Self::is_start_of_parenthesized_or_function_type),
            _ => self.is_identifier(),
        }
    }

    fn is_start_of_parenthesized_or_function_type(&mut self) -> bool {
        self.next_token();
        self.token == k::CLOSE_PAREN_TOKEN || self.is_start_of_parameter(false) || self.is_start_of_type(false)
    }

    fn parse_postfix_type_or_higher(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut type_ = self.parse_non_array_type();
        while !self.scan.has_preceding_line_break() {
            match self.token {
                k::EXCLAMATION_TOKEN => {
                    self.next_token();
                    let node = self.make(k::JS_DOC_NON_NULLABLE_TYPE, &[(F::Type, type_)]);
                    self.set_bits(node, bits::POSTFIX, true);
                    type_ = self.finish(node, pos);
                }
                k::QUESTION_TOKEN => {
                    if self.look_ahead(|p| {
                        p.next_token();
                        p.is_start_of_type(false)
                    }) {
                        return type_;
                    }
                    self.next_token();
                    let node = self.make(k::JS_DOC_NULLABLE_TYPE, &[(F::Type, type_)]);
                    self.set_bits(node, bits::POSTFIX, true);
                    type_ = self.finish(node, pos);
                }
                k::OPEN_BRACKET_TOKEN => {
                    self.parse_expected(k::OPEN_BRACKET_TOKEN);
                    if self.is_start_of_type(false) {
                        let index_type = self.parse_type();
                        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
                        let node = self.make(k::INDEXED_ACCESS_TYPE, &[(F::ObjectType, type_), (F::IndexType, index_type)]);
                        type_ = self.finish(node, pos);
                    } else {
                        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
                        let node = self.make(k::ARRAY_TYPE, &[(F::ElementType, type_)]);
                        type_ = self.finish(node, pos);
                    }
                }
                _ => return type_,
            }
        }
        type_
    }

    fn parse_type_operator(&mut self, operator: u16) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(operator);
        let type_ = self.parse_type_operator_or_higher();
        let node = self.make(k::TYPE_OPERATOR, &[(F::Type, type_)]);
        self.set_aux(node, u32::from(operator));
        self.finish(node, pos)
    }

    fn try_parse_constraint_of_infer_type(&mut self) -> Option<NodeId> {
        if self.parse_optional(k::EXTENDS_KEYWORD) {
            let constraint = self.disallow_conditional_types_and(Self::parse_type);
            if self.in_context(flags::DISALLOW_CONDITIONAL_TYPES_CONTEXT) || self.token != k::QUESTION_TOKEN {
                return Some(constraint);
            }
        }
        None
    }

    fn parse_infer_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::INFER_KEYWORD);
        let parameter_pos = self.node_pos();
        let name = self.parse_identifier();
        let constraint = self.try_parse(Self::try_parse_constraint_of_infer_type).unwrap_or(0);
        let parameter = self.make(k::TYPE_PARAMETER, &[(F::Name, name), (F::Constraint, constraint)]);
        let parameter = self.finish(parameter, parameter_pos);
        let node = self.make(k::INFER_TYPE, &[(F::TypeParameter, parameter)]);
        self.finish(node, pos)
    }

    fn parse_type_operator_or_higher(&mut self) -> NodeId {
        let operator = self.token;
        match operator {
            k::KEY_OF_KEYWORD | k::UNIQUE_KEYWORD | k::READONLY_KEYWORD => self.parse_type_operator(operator),
            k::INFER_KEYWORD => self.parse_infer_type(),
            _ => self.allow_conditional_types_and(Self::parse_postfix_type_or_higher),
        }
    }

    fn parse_function_or_constructor_type_to_error(&mut self, is_in_union_type: bool) -> NodeId {
        if self.is_start_of_function_type_or_constructor_type() {
            let type_ = self.parse_function_or_constructor_type();
            let message = if self.tree.kind(type_) == k::FUNCTION_TYPE {
                if is_in_union_type {
                    d::Function_type_notation_must_be_parenthesized_when_used_in_a_union_type
                } else {
                    d::Function_type_notation_must_be_parenthesized_when_used_in_an_intersection_type
                }
            } else if is_in_union_type {
                d::Constructor_type_notation_must_be_parenthesized_when_used_in_a_union_type
            } else {
                d::Constructor_type_notation_must_be_parenthesized_when_used_in_an_intersection_type
            };
            self.parse_error_at_node(type_, message, &[]);
            return type_;
        }
        0
    }

    fn parse_union_or_intersection_type(&mut self, operator: u16, kind: u16, constituent: fn(&mut Self) -> NodeId) -> NodeId {
        let pos = self.node_pos();
        let is_union = operator == k::BAR_TOKEN;
        let has_leading_operator = self.parse_optional(operator);
        let mut type_ = if has_leading_operator { self.parse_function_or_constructor_type_to_error(is_union) } else { 0 };
        if type_ == 0 {
            type_ = constituent(self);
        }
        if self.token == operator || has_leading_operator {
            let mut types = vec![type_];
            while self.parse_optional(operator) {
                let mut next = self.parse_function_or_constructor_type_to_error(is_union);
                if next == 0 {
                    next = constituent(self);
                }
                types.push(next);
            }
            let types = self.node_array(types, pos);
            let node = self.make(kind, &[(F::Types, types)]);
            type_ = self.finish(node, pos);
        }
        type_
    }

    fn parse_intersection_type_or_higher(&mut self) -> NodeId {
        self.parse_union_or_intersection_type(k::AMPERSAND_TOKEN, k::INTERSECTION_TYPE, Self::parse_type_operator_or_higher)
    }

    fn parse_union_type_or_higher(&mut self) -> NodeId {
        self.parse_union_or_intersection_type(k::BAR_TOKEN, k::UNION_TYPE, Self::parse_intersection_type_or_higher)
    }

    fn is_start_of_function_type_or_constructor_type(&mut self) -> bool {
        if self.token == k::LESS_THAN_TOKEN {
            return true;
        }
        if self.token == k::OPEN_PAREN_TOKEN && self.look_ahead(Self::is_unambiguously_start_of_function_type) {
            return true;
        }
        self.token == k::NEW_KEYWORD
            || (self.token == k::ABSTRACT_KEYWORD && self.look_ahead(|p| p.next_token() == k::NEW_KEYWORD))
    }

    fn skip_parameter_start(&mut self) -> bool {
        if is_modifier_kind(self.token) {
            self.parse_modifiers(false, false, false);
        }
        if self.is_identifier() || self.token == k::THIS_KEYWORD {
            self.next_token();
            return true;
        }
        if self.token == k::OPEN_BRACKET_TOKEN || self.token == k::OPEN_BRACE_TOKEN {
            let previous = self.tree.parse_diagnostics.len();
            self.parse_identifier_or_pattern(None);
            return previous == self.tree.parse_diagnostics.len();
        }
        false
    }

    fn is_unambiguously_start_of_function_type(&mut self) -> bool {
        self.next_token();
        if self.token == k::CLOSE_PAREN_TOKEN || self.token == k::DOT_DOT_DOT_TOKEN {
            return true;
        }
        if self.skip_parameter_start() {
            if matches!(self.token, k::COLON_TOKEN | k::COMMA_TOKEN | k::QUESTION_TOKEN | k::EQUALS_TOKEN) {
                return true;
            }
            if self.token == k::CLOSE_PAREN_TOKEN {
                self.next_token();
                if self.token == k::EQUALS_GREATER_THAN_TOKEN {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn parse_type_or_type_predicate(&mut self) -> NodeId {
        let pos = self.node_pos();
        let variable = if self.is_identifier() { self.try_parse(Self::parse_type_predicate_prefix).unwrap_or(0) } else { 0 };
        let type_ = self.parse_type();
        if variable != 0 {
            let node = self.make(k::TYPE_PREDICATE, &[(F::ParameterName, variable), (F::Type, type_)]);
            self.finish(node, pos)
        } else {
            type_
        }
    }

    fn parse_type_predicate_prefix(&mut self) -> Option<NodeId> {
        let id = self.parse_identifier();
        if self.token == k::IS_KEYWORD && !self.scan.has_preceding_line_break() {
            self.next_token();
            return Some(id);
        }
        None
    }

    fn parse_asserts_type_predicate(&mut self) -> NodeId {
        let pos = self.node_pos();
        let asserts = self.parse_expected_token(k::ASSERTS_KEYWORD);
        let parameter_name = if self.token == k::THIS_KEYWORD { self.parse_this_type_node() } else { self.parse_identifier() };
        let type_ = if self.parse_optional(k::IS_KEYWORD) { self.parse_type() } else { 0 };
        let node = self.make(k::TYPE_PREDICATE, &[(F::AssertsModifier, asserts), (F::ParameterName, parameter_name), (F::Type, type_)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_type(&mut self) -> NodeId {
        let context = flags::YIELD_CONTEXT | flags::AWAIT_CONTEXT;
        if self.context_flags & context != 0 {
            return self.outside(context, Self::parse_type);
        }
        if self.is_start_of_function_type_or_constructor_type() {
            return self.parse_function_or_constructor_type();
        }
        let pos = self.node_pos();
        let type_ = self.parse_union_type_or_higher();
        if !self.in_context(flags::DISALLOW_CONDITIONAL_TYPES_CONTEXT)
            && !self.scan.has_preceding_line_break()
            && self.parse_optional(k::EXTENDS_KEYWORD)
        {
            let extends_type = self.disallow_conditional_types_and(Self::parse_type);
            self.parse_expected(k::QUESTION_TOKEN);
            let true_type = self.allow_conditional_types_and(Self::parse_type);
            self.parse_expected(k::COLON_TOKEN);
            let false_type = self.allow_conditional_types_and(Self::parse_type);
            let node = self.make(
                k::CONDITIONAL_TYPE,
                &[(F::CheckType, type_), (F::ExtendsType, extends_type), (F::TrueType, true_type), (F::FalseType, false_type)],
            );
            return self.finish(node, pos);
        }
        type_
    }

    pub(super) fn parse_type_annotation(&mut self) -> NodeId {
        if self.parse_optional(k::COLON_TOKEN) {
            self.parse_type()
        } else {
            0
        }
    }

    pub(super) fn try_parse_type_arguments(&mut self) -> u32 {
        if self.token == k::LESS_THAN_TOKEN {
            self.parse_bracketed_list(TYPE_ARGUMENTS, Self::parse_type, k::LESS_THAN_TOKEN, k::GREATER_THAN_TOKEN)
        } else {
            0
        }
    }

    // ---- template literal types ----

    fn parse_template_type(&mut self) -> NodeId {
        let pos = self.node_pos();
        let head = self.parse_template_head(false);
        let spans_pos = self.node_pos();
        let mut list = Vec::new();
        loop {
            let span_pos = self.node_pos();
            let type_ = self.parse_type();
            let literal = self.parse_literal_of_template_span(false);
            let node = self.make(k::TEMPLATE_LITERAL_TYPE_SPAN, &[(F::Type, type_), (F::Literal, literal)]);
            list.push(self.finish(node, span_pos));
            if self.tree.kind(literal) != k::TEMPLATE_MIDDLE {
                break;
            }
        }
        let spans = self.node_array(list, spans_pos);
        let node = self.make(k::TEMPLATE_LITERAL_TYPE, &[(F::Head, head), (F::TemplateSpans, spans)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_literal_of_template_span(&mut self, is_tagged_template: bool) -> NodeId {
        if self.token == k::CLOSE_BRACE_TOKEN {
            self.re_scan_template_token(is_tagged_template);
            self.parse_literal_like_node(self.token)
        } else {
            let text = crate::utf16(token_to_string(k::CLOSE_BRACE_TOKEN));
            self.parse_expected_token_with(k::TEMPLATE_TAIL, d::_0_expected, &text)
        }
    }

    pub(super) fn parse_template_head(&mut self, is_tagged_template: bool) -> NodeId {
        use crate::scanner::{CONTAINS_INVALID_ESCAPE, CONTAINS_INVALID_SEPARATOR, CONTAINS_LEADING_ZERO, OCTAL};
        const IS_INVALID: u32 = OCTAL | CONTAINS_LEADING_ZERO | CONTAINS_INVALID_SEPARATOR | CONTAINS_INVALID_ESCAPE;
        if !is_tagged_template && self.scan.token_flags & IS_INVALID != 0 {
            let token = self.scan.re_scan_template_head_or_no_substitution();
            self.scanned(token);
        }
        self.parse_literal_like_node(self.token)
    }
}
