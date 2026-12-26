//! Declarations, modifiers on class members, modules, imports and exports.

use super::lists::*;
use super::types::{SIG_AWAIT, SIG_TYPE, SIG_YIELD};
use super::{is_modifier_kind, Parser};
use crate::ast::{bits, flags, NodeId};
use crate::chars;
use crate::diagnostic::Message;
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{is_keyword, token_is_identifier_or_keyword, token_to_string, KEYWORDS};
use crate::schema::F;
use crate::spelling::spelling_suggestion;

/// `isClassMemberModifier`
fn is_class_member_modifier(token: u16) -> bool {
    matches!(
        token,
        k::PUBLIC_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::READONLY_KEYWORD
            | k::OVERRIDE_KEYWORD
            | k::STATIC_KEYWORD
            | k::ACCESSOR_KEYWORD
    )
}

impl Parser<'_> {
    /// Finishes `node` and attaches its JSDoc.
    fn finish_declaration(&mut self, node: NodeId, pos: usize, has_js_doc: bool) -> NodeId {
        let node = self.finish(node, pos);
        self.with_js_doc(node, has_js_doc)
    }

    pub(super) fn parse_declaration(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = self.parse_modifiers(true, false, false);
        if self.has_modifier(modifiers, k::DECLARE_KEYWORD) {
            // `tryReuseAmbientDeclaration`, which passes the context set where one context goes.
            let reused = self.inside(flags::AMBIENT, |p| {
                let context = p.parsing_context;
                p.reusable_node(context, Some(pos)).map(|node| p.consume_node(node))
            });
            if let Some(node) = reused {
                return node;
            }
            self.add_flags_to_list(modifiers, flags::AMBIENT);
            self.inside(flags::AMBIENT, |p| p.parse_declaration_worker(pos, has_js_doc, modifiers))
        } else {
            self.parse_declaration_worker(pos, has_js_doc, modifiers)
        }
    }

    fn add_flags_to_list(&mut self, list: u32, value: u32) {
        let nodes = self.tree.list_of(list).nodes.clone();
        for node in nodes {
            self.add_flags(node, value);
        }
    }

    fn parse_declaration_worker(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        match self.token {
            k::VAR_KEYWORD | k::LET_KEYWORD | k::CONST_KEYWORD | k::USING_KEYWORD | k::AWAIT_KEYWORD => {
                self.parse_variable_statement(pos, has_js_doc, modifiers)
            }
            k::FUNCTION_KEYWORD => self.parse_function_declaration(pos, has_js_doc, modifiers),
            k::CLASS_KEYWORD => self.parse_class_declaration(pos, has_js_doc, modifiers),
            k::INTERFACE_KEYWORD => self.parse_interface_declaration(pos, has_js_doc, modifiers),
            k::TYPE_KEYWORD => self.parse_type_alias_declaration(pos, has_js_doc, modifiers),
            k::ENUM_KEYWORD => self.parse_enum_declaration(pos, has_js_doc, modifiers),
            k::GLOBAL_KEYWORD | k::MODULE_KEYWORD | k::NAMESPACE_KEYWORD => {
                self.parse_module_declaration(pos, has_js_doc, modifiers)
            }
            k::IMPORT_KEYWORD => self.parse_import_declaration_or_import_equals_declaration(pos, has_js_doc, modifiers),
            k::EXPORT_KEYWORD => {
                self.next_token();
                match self.token {
                    k::DEFAULT_KEYWORD | k::EQUALS_TOKEN => self.parse_export_assignment(pos, has_js_doc, modifiers),
                    k::AS_KEYWORD => self.parse_namespace_export_declaration(pos, has_js_doc, modifiers),
                    _ => self.parse_export_declaration(pos, has_js_doc, modifiers),
                }
            }
            _ => {
                if modifiers != 0 {
                    self.parse_missing_declaration(pos, modifiers, d::Declaration_expected)
                } else {
                    0
                }
            }
        }
    }

    fn parse_missing_declaration(&mut self, pos: usize, modifiers: u32, message: Message) -> NodeId {
        let missing = self.create_missing_node(k::MISSING_DECLARATION, true, Some(message), &[]);
        let end = self.tree.node(missing).end as usize;
        self.set_range(missing, pos, end);
        self.tree.set(missing, F::Modifiers, modifiers);
        missing
    }

    pub(super) fn parse_function_block_or_semicolon(&mut self, signature_flags: u32, message: Option<Message>) -> NodeId {
        if self.token != k::OPEN_BRACE_TOKEN {
            if signature_flags & SIG_TYPE != 0 {
                self.parse_type_member_semicolon();
                return 0;
            }
            if self.can_parse_semicolon() {
                self.parse_semicolon();
                return 0;
            }
        }
        self.parse_function_block(signature_flags, message)
    }

    // ---- binding patterns and variables ----

    fn parse_array_binding_element(&mut self) -> NodeId {
        let pos = self.node_pos();
        if self.token == k::COMMA_TOKEN {
            let node = self.tree.alloc(k::OMITTED_EXPRESSION);
            return self.finish(node, pos);
        }
        let dot_dot_dot = self.parse_optional_token(k::DOT_DOT_DOT_TOKEN);
        let name = self.parse_identifier_or_pattern(None);
        let initializer = self.parse_initializer();
        let node = self.make(
            k::BINDING_ELEMENT,
            &[(F::DotDotDotToken, dot_dot_dot), (F::Name, name), (F::Initializer, initializer)],
        );
        self.finish(node, pos)
    }

    fn parse_object_binding_element(&mut self) -> NodeId {
        let pos = self.node_pos();
        let dot_dot_dot = self.parse_optional_token(k::DOT_DOT_DOT_TOKEN);
        let token_is_identifier = self.is_binding_identifier();
        let mut property_name = self.parse_property_name();
        let name;
        if token_is_identifier && self.token != k::COLON_TOKEN {
            name = property_name;
            property_name = 0;
        } else {
            self.parse_expected(k::COLON_TOKEN);
            name = self.parse_identifier_or_pattern(None);
        }
        let initializer = self.parse_initializer();
        let node = self.make(
            k::BINDING_ELEMENT,
            &[
                (F::DotDotDotToken, dot_dot_dot),
                (F::PropertyName, property_name),
                (F::Name, name),
                (F::Initializer, initializer),
            ],
        );
        self.finish(node, pos)
    }

    fn parse_object_binding_pattern(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACE_TOKEN);
        let elements =
            self.allow_in_and(|p| p.parse_delimited_list(OBJECT_BINDING_ELEMENTS, Self::parse_object_binding_element));
        self.parse_expected(k::CLOSE_BRACE_TOKEN);
        let node = self.make(k::OBJECT_BINDING_PATTERN, &[(F::Elements, elements)]);
        self.finish(node, pos)
    }

    fn parse_array_binding_pattern(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACKET_TOKEN);
        let elements = self.allow_in_and(|p| p.parse_delimited_list(ARRAY_BINDING_ELEMENTS, Self::parse_array_binding_element));
        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        let node = self.make(k::ARRAY_BINDING_PATTERN, &[(F::Elements, elements)]);
        self.finish(node, pos)
    }

    pub(super) fn is_binding_identifier_or_private_identifier_or_pattern(&mut self) -> bool {
        self.token == k::OPEN_BRACE_TOKEN
            || self.token == k::OPEN_BRACKET_TOKEN
            || self.token == k::PRIVATE_IDENTIFIER
            || self.is_binding_identifier()
    }

    pub(super) fn parse_identifier_or_pattern(&mut self, private_identifier_message: Option<Message>) -> NodeId {
        if self.token == k::OPEN_BRACKET_TOKEN {
            return self.parse_array_binding_pattern();
        }
        if self.token == k::OPEN_BRACE_TOKEN {
            return self.parse_object_binding_pattern();
        }
        self.parse_binding_identifier(private_identifier_message)
    }

    pub(super) fn parse_variable_declaration(&mut self) -> NodeId {
        self.parse_variable_declaration_worker(false)
    }

    fn parse_variable_declaration_allow_exclamation(&mut self) -> NodeId {
        self.parse_variable_declaration_worker(true)
    }

    fn parse_variable_declaration_worker(&mut self, allow_exclamation: bool) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let name = self.parse_identifier_or_pattern(Some(d::Private_identifiers_are_not_allowed_in_variable_declarations));
        let mut exclamation = 0;
        if allow_exclamation
            && self.tree.kind(name) == k::IDENTIFIER
            && self.token == k::EXCLAMATION_TOKEN
            && !self.scan.has_preceding_line_break()
        {
            exclamation = self.parse_token_node();
        }
        let type_ = self.parse_type_annotation();
        let initializer = if super::lists::is_in_or_of_keyword(self.token) { 0 } else { self.parse_initializer() };
        let node = self.make(
            k::VARIABLE_DECLARATION,
            &[(F::Name, name), (F::ExclamationToken, exclamation), (F::Type, type_), (F::Initializer, initializer)],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    pub(super) fn parse_variable_declaration_list(&mut self, in_for_statement_initializer: bool) -> NodeId {
        let pos = self.node_pos();
        let mut list_flags = 0;
        match self.token {
            k::LET_KEYWORD => list_flags |= flags::LET,
            k::CONST_KEYWORD => list_flags |= flags::CONST,
            k::USING_KEYWORD => list_flags |= flags::USING,
            k::AWAIT_KEYWORD => {
                list_flags |= flags::CONST | flags::USING;
                self.next_token();
            }
            _ => {}
        }
        self.next_token();
        let declarations = if self.token == k::OF_KEYWORD && self.look_ahead(Self::can_follow_contextual_of_keyword) {
            self.missing_list()
        } else {
            let saved = self.in_disallow_in_context();
            self.set_context_flag(in_for_statement_initializer, flags::DISALLOW_IN_CONTEXT);
            let element: fn(&mut Self) -> NodeId = if in_for_statement_initializer {
                Self::parse_variable_declaration
            } else {
                Self::parse_variable_declaration_allow_exclamation
            };
            let declarations = self.parse_delimited_list(VARIABLE_DECLARATIONS, element);
            self.set_context_flag(saved, flags::DISALLOW_IN_CONTEXT);
            declarations
        };
        let node = self.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.add_flags(node, list_flags);
        self.finish(node, pos)
    }

    fn can_follow_contextual_of_keyword(&mut self) -> bool {
        self.next_token_is_identifier() && self.next_token() == k::CLOSE_PAREN_TOKEN
    }

    pub(super) fn parse_variable_statement(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let list = self.parse_variable_declaration_list(false);
        self.parse_semicolon();
        let node = self.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]);
        self.finish_declaration(node, pos, has_js_doc)
    }

    // ---- functions and class members ----

    pub(super) fn parse_function_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let saved_await = self.in_await_context();
        let is_default = self.has_modifier(modifiers, k::DEFAULT_KEYWORD);
        let async_flags = if self.has_modifier(modifiers, k::ASYNC_KEYWORD) { SIG_AWAIT } else { 0 };
        let is_export = self.has_modifier(modifiers, k::EXPORT_KEYWORD);
        self.parse_expected(k::FUNCTION_KEYWORD);
        let asterisk = self.parse_optional_token(k::ASTERISK_TOKEN);
        let name = if is_default { self.parse_optional_binding_identifier() } else { self.parse_binding_identifier(None) };
        let generator_flags = if asterisk != 0 { SIG_YIELD } else { 0 };
        let type_parameters = self.parse_type_parameters();
        if is_export {
            self.set_context_flag(true, flags::AWAIT_CONTEXT);
        }
        let parameters = self.parse_parameters(generator_flags | async_flags);
        let type_ = self.parse_return_type(k::COLON_TOKEN, false);
        let body = self.parse_function_block_or_semicolon(generator_flags | async_flags, Some(d::or_expected));
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        let node = self.make(
            k::FUNCTION_DECLARATION,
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
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_constructor_name(&mut self) -> bool {
        if self.token == k::CONSTRUCTOR_KEYWORD {
            return self.parse_expected(k::CONSTRUCTOR_KEYWORD);
        }
        if self.token == k::STRING_LITERAL && self.look_ahead(Self::next_token) == k::OPEN_PAREN_TOKEN {
            return self
                .try_parse(|p| {
                    let literal = p.parse_literal_node();
                    crate::scanner::eq_str(p.tree.text(literal), "constructor").then_some(literal)
                })
                .is_some();
        }
        false
    }

    fn try_parse_constructor_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> Option<NodeId> {
        self.try_parse(|p| {
            if !p.parse_constructor_name() {
                return None;
            }
            let type_parameters = p.parse_type_parameters();
            let parameters = p.parse_parameters(0);
            let type_ = p.parse_return_type(k::COLON_TOKEN, false);
            let body = p.parse_function_block_or_semicolon(0, Some(d::or_expected));
            let node = p.make(
                k::CONSTRUCTOR,
                &[
                    (F::Modifiers, modifiers),
                    (F::TypeParameters, type_parameters),
                    (F::Parameters, parameters),
                    (F::Type, type_),
                    (F::Body, body),
                ],
            );
            Some(p.finish_declaration(node, pos, has_js_doc))
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn parse_method_declaration(
        &mut self,
        pos: usize,
        has_js_doc: bool,
        modifiers: u32,
        asterisk: NodeId,
        name: NodeId,
        question: NodeId,
        exclamation: NodeId,
        message: Option<Message>,
    ) -> NodeId {
        let generator_flags = if asterisk != 0 { SIG_YIELD } else { 0 };
        let async_flags = if self.has_modifier(modifiers, k::ASYNC_KEYWORD) { SIG_AWAIT } else { 0 };
        let type_parameters = self.parse_type_parameters();
        let parameters = self.parse_parameters(generator_flags | async_flags);
        let type_ = self.parse_return_type(k::COLON_TOKEN, false);
        let body = self.parse_function_block_or_semicolon(generator_flags | async_flags, message);
        let node = self.make(
            k::METHOD_DECLARATION,
            &[
                (F::Modifiers, modifiers),
                (F::AsteriskToken, asterisk),
                (F::Name, name),
                (F::QuestionToken, question),
                (F::ExclamationToken, exclamation),
                (F::TypeParameters, type_parameters),
                (F::Parameters, parameters),
                (F::Type, type_),
                (F::Body, body),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_property_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32, name: NodeId, question: NodeId) -> NodeId {
        let exclamation = if question == 0 && !self.scan.has_preceding_line_break() {
            self.parse_optional_token(k::EXCLAMATION_TOKEN)
        } else {
            0
        };
        let type_ = self.parse_type_annotation();
        let initializer = self.outside(
            flags::YIELD_CONTEXT | flags::AWAIT_CONTEXT | flags::DISALLOW_IN_CONTEXT,
            Self::parse_initializer,
        );
        self.parse_semicolon_after_property_name(name, type_, initializer);
        let node = self.make(
            k::PROPERTY_DECLARATION,
            &[
                (F::Modifiers, modifiers),
                (F::Name, name),
                (F::QuestionToken, question),
                (F::ExclamationToken, exclamation),
                (F::Type, type_),
                (F::Initializer, initializer),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_property_or_method_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let asterisk = self.parse_optional_token(k::ASTERISK_TOKEN);
        let name = self.parse_property_name();
        let question = self.parse_optional_token(k::QUESTION_TOKEN);
        if asterisk != 0 || self.token == k::OPEN_PAREN_TOKEN || self.token == k::LESS_THAN_TOKEN {
            return self.parse_method_declaration(pos, has_js_doc, modifiers, asterisk, name, question, 0, Some(d::or_expected));
        }
        self.parse_property_declaration(pos, has_js_doc, modifiers, name, question)
    }

    pub(super) fn parse_accessor_declaration(
        &mut self,
        pos: usize,
        has_js_doc: bool,
        modifiers: u32,
        kind: u16,
        signature_flags: u32,
    ) -> NodeId {
        let name = self.parse_property_name();
        let type_parameters = self.parse_type_parameters();
        let parameters = self.parse_parameters(0);
        let type_ = self.parse_return_type(k::COLON_TOKEN, false);
        let body = self.parse_function_block_or_semicolon(signature_flags, None);
        let node = self.make(
            kind,
            &[
                (F::Modifiers, modifiers),
                (F::Name, name),
                (F::TypeParameters, type_parameters),
                (F::Parameters, parameters),
                (F::Type, type_),
                (F::Body, body),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    pub(super) fn is_class_member_start(&mut self) -> bool {
        let mut id_token = None;
        if self.token == k::AT_TOKEN {
            return true;
        }
        while is_modifier_kind(self.token) {
            id_token = Some(self.token);
            if is_class_member_modifier(self.token) {
                return true;
            }
            self.next_token();
        }
        if self.token == k::ASTERISK_TOKEN {
            return true;
        }
        if self.is_literal_property_name() {
            id_token = Some(self.token);
            self.next_token();
        }
        if self.token == k::OPEN_BRACKET_TOKEN {
            return true;
        }
        if let Some(id_token) = id_token {
            if !is_keyword(id_token) || id_token == k::SET_KEYWORD || id_token == k::GET_KEYWORD {
                return true;
            }
            return match self.token {
                k::OPEN_PAREN_TOKEN
                | k::LESS_THAN_TOKEN
                | k::EXCLAMATION_TOKEN
                | k::COLON_TOKEN
                | k::EQUALS_TOKEN
                | k::QUESTION_TOKEN => true,
                _ => self.can_parse_semicolon(),
            };
        }
        false
    }

    fn parse_class_static_block_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected_token(k::STATIC_KEYWORD);
        let saved_yield = self.in_yield_context();
        let saved_await = self.in_await_context();
        self.set_context_flag(false, flags::YIELD_CONTEXT);
        self.set_context_flag(true, flags::AWAIT_CONTEXT);
        let body = self.parse_block(false, None);
        self.set_context_flag(saved_yield, flags::YIELD_CONTEXT);
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        let node = self.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
        let node = self.finish_declaration(node, pos, has_js_doc);
        self.tree.set(node, F::Modifiers, modifiers);
        node
    }

    fn next_token_is_open_brace(&mut self) -> bool {
        self.next_token() == k::OPEN_BRACE_TOKEN
    }

    fn parse_class_element(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        if self.token == k::SEMICOLON_TOKEN {
            self.next_token();
            let node = self.tree.alloc(k::SEMICOLON_CLASS_ELEMENT);
            return self.finish_declaration(node, pos, has_js_doc);
        }
        let modifiers = self.parse_modifiers(true, true, true);
        if self.token == k::STATIC_KEYWORD && self.look_ahead(Self::next_token_is_open_brace) {
            return self.parse_class_static_block_declaration(pos, has_js_doc, modifiers);
        }
        if self.parse_contextual_modifier(k::GET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::GET_ACCESSOR, 0);
        }
        if self.parse_contextual_modifier(k::SET_KEYWORD) {
            return self.parse_accessor_declaration(pos, has_js_doc, modifiers, k::SET_ACCESSOR, 0);
        }
        if self.token == k::CONSTRUCTOR_KEYWORD || self.token == k::STRING_LITERAL {
            if let Some(node) = self.try_parse_constructor_declaration(pos, has_js_doc, modifiers) {
                return node;
            }
        }
        if self.is_index_signature() {
            return self.parse_index_signature_declaration(pos, has_js_doc, modifiers);
        }
        if token_is_identifier_or_keyword(self.token)
            || matches!(
                self.token,
                k::STRING_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::ASTERISK_TOKEN | k::OPEN_BRACKET_TOKEN
            )
        {
            return if self.has_modifier(modifiers, k::DECLARE_KEYWORD) {
                self.add_flags_to_list(modifiers, flags::AMBIENT);
                self.inside(flags::AMBIENT, |p| p.parse_property_or_method_declaration(pos, has_js_doc, modifiers))
            } else {
                self.parse_property_or_method_declaration(pos, has_js_doc, modifiers)
            };
        }
        let name = self.create_missing_node(k::IDENTIFIER, true, Some(d::Declaration_expected), &[]);
        self.parse_property_declaration(pos, has_js_doc, modifiers, name, 0)
    }

    // ---- classes and interfaces ----

    pub(super) fn parse_decorated_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let modifiers = self.parse_modifiers(true, false, false);
        if self.token == k::CLASS_KEYWORD {
            return self.parse_class_declaration_or_expression(pos, has_js_doc, modifiers, k::CLASS_EXPRESSION);
        }
        self.parse_missing_declaration(pos, modifiers, d::Expression_expected)
    }

    pub(super) fn parse_class_expression(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        self.parse_class_declaration_or_expression(pos, has_js_doc, 0, k::CLASS_EXPRESSION)
    }

    pub(super) fn parse_class_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_class_declaration_or_expression(pos, has_js_doc, modifiers, k::CLASS_DECLARATION)
    }

    fn parse_class_declaration_or_expression(&mut self, pos: usize, has_js_doc: bool, modifiers: u32, kind: u16) -> NodeId {
        let saved_await = self.in_await_context();
        self.parse_expected(k::CLASS_KEYWORD);
        let name = self.parse_name_of_class_declaration_or_expression();
        let type_parameters = self.parse_type_parameters();
        if self.has_modifier(modifiers, k::EXPORT_KEYWORD) {
            self.set_context_flag(true, flags::AWAIT_CONTEXT);
        }
        let heritage_clauses = self.parse_heritage_clauses();
        let members = if self.parse_expected(k::OPEN_BRACE_TOKEN) {
            let members = self.parse_list(CLASS_MEMBERS, Self::parse_class_element);
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
            members
        } else {
            self.missing_list()
        };
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        let node = self.make(
            kind,
            &[
                (F::Modifiers, modifiers),
                (F::Name, name),
                (F::TypeParameters, type_parameters),
                (F::HeritageClauses, heritage_clauses),
                (F::Members, members),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_name_of_class_declaration_or_expression(&mut self) -> NodeId {
        if self.is_binding_identifier() && !self.is_implements_clause() {
            let is = self.is_binding_identifier();
            self.create_identifier(is, None, None)
        } else {
            0
        }
    }

    fn is_implements_clause(&mut self) -> bool {
        self.token == k::IMPLEMENTS_KEYWORD && self.look_ahead(Self::next_token_is_identifier_or_keyword)
    }

    fn parse_heritage_clauses(&mut self) -> u32 {
        if self.is_heritage_clause() {
            return self.parse_list(HERITAGE_CLAUSES, Self::parse_heritage_clause);
        }
        0
    }

    fn parse_heritage_clause(&mut self) -> NodeId {
        let pos = self.node_pos();
        let token = self.token;
        self.next_token();
        let types = self.parse_delimited_list(HERITAGE_CLAUSE_ELEMENT, Self::parse_expression_with_type_arguments);
        let node = self.make(k::HERITAGE_CLAUSE, &[(F::Types, types)]);
        self.set_aux(node, u32::from(token));
        self.finish(node, pos)
    }

    pub(super) fn parse_expression_with_type_arguments(&mut self) -> NodeId {
        let pos = self.node_pos();
        let expression = self.parse_left_hand_side_expression_or_higher();
        if self.tree.kind(expression) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            return expression;
        }
        let type_arguments = self.try_parse_type_arguments();
        let node = self.make(
            k::EXPRESSION_WITH_TYPE_ARGUMENTS,
            &[(F::Expression, expression), (F::TypeArguments, type_arguments)],
        );
        self.finish(node, pos)
    }

    pub(super) fn is_heritage_clause(&self) -> bool {
        self.token == k::EXTENDS_KEYWORD || self.token == k::IMPLEMENTS_KEYWORD
    }

    fn parse_interface_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected(k::INTERFACE_KEYWORD);
        let name = self.parse_identifier();
        let type_parameters = self.parse_type_parameters();
        let heritage_clauses = self.parse_heritage_clauses();
        let members = self.parse_object_type_members();
        let node = self.make(
            k::INTERFACE_DECLARATION,
            &[
                (F::Modifiers, modifiers),
                (F::Name, name),
                (F::TypeParameters, type_parameters),
                (F::HeritageClauses, heritage_clauses),
                (F::Members, members),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_type_alias_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected(k::TYPE_KEYWORD);
        if self.scan.has_preceding_line_break() {
            self.parse_error_at_current_token(d::Line_break_not_permitted_here, &[]);
        }
        let name = self.parse_identifier();
        let type_parameters = self.parse_type_parameters();
        self.parse_expected(k::EQUALS_TOKEN);
        let intrinsic = if self.token == k::INTRINSIC_KEYWORD { self.try_parse(Self::parse_keyword_and_no_dot) } else { None };
        let type_ = match intrinsic {
            Some(type_) => type_,
            None => self.parse_type(),
        };
        self.parse_semicolon();
        let node = self.make(
            k::TYPE_ALIAS_DECLARATION,
            &[(F::Modifiers, modifiers), (F::Name, name), (F::TypeParameters, type_parameters), (F::Type, type_)],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_enum_member(&mut self) -> NodeId {
        let pos = self.node_pos();
        let has_js_doc = self.has_preceding_js_doc_comment();
        let name = self.parse_property_name();
        let initializer = self.allow_in_and(Self::parse_initializer);
        let node = self.make(k::ENUM_MEMBER, &[(F::Name, name), (F::Initializer, initializer)]);
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_enum_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected(k::ENUM_KEYWORD);
        let name = self.parse_identifier();
        let members = if self.parse_expected(k::OPEN_BRACE_TOKEN) {
            let members = self.outside(flags::YIELD_CONTEXT | flags::AWAIT_CONTEXT, |p| {
                p.parse_delimited_list(ENUM_MEMBERS, Self::parse_enum_member)
            });
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
            members
        } else {
            self.missing_list()
        };
        let node = self.make(k::ENUM_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Members, members)]);
        self.finish_declaration(node, pos, has_js_doc)
    }

    // ---- modules ----

    fn parse_module_block(&mut self) -> NodeId {
        let pos = self.node_pos();
        let statements = if self.parse_expected(k::OPEN_BRACE_TOKEN) {
            let statements = self.parse_list(BLOCK_STATEMENTS, Self::parse_statement);
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
            statements
        } else {
            self.missing_list()
        };
        let node = self.make(k::MODULE_BLOCK, &[(F::Statements, statements)]);
        self.finish(node, pos)
    }

    fn parse_module_or_namespace_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32, module_flags: u32) -> NodeId {
        let namespace_flag = module_flags & flags::NAMESPACE;
        let name = if module_flags & flags::NESTED_NAMESPACE != 0 {
            self.parse_identifier_name()
        } else {
            self.parse_identifier()
        };
        let body = if self.parse_optional(k::DOT_TOKEN) {
            let nested_pos = self.node_pos();
            self.parse_module_or_namespace_declaration(nested_pos, false, 0, flags::NESTED_NAMESPACE | namespace_flag)
        } else {
            self.parse_module_block()
        };
        self.make_module_declaration(pos, has_js_doc, modifiers, name, body, module_flags)
    }

    fn make_module_declaration(
        &mut self,
        pos: usize,
        has_js_doc: bool,
        modifiers: u32,
        name: NodeId,
        body: NodeId,
        module_flags: u32,
    ) -> NodeId {
        let node = self.make(k::MODULE_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Body, body)]);
        self.add_flags(node, module_flags & (flags::NAMESPACE | flags::NESTED_NAMESPACE | flags::GLOBAL_AUGMENTATION));
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_ambient_external_module_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let mut module_flags = 0;
        let name = if self.token == k::GLOBAL_KEYWORD {
            module_flags |= flags::GLOBAL_AUGMENTATION;
            self.parse_identifier()
        } else {
            self.parse_literal_node()
        };
        let mut body = 0;
        if self.token == k::OPEN_BRACE_TOKEN {
            body = self.parse_module_block();
        } else {
            self.parse_semicolon();
        }
        self.make_module_declaration(pos, has_js_doc, modifiers, name, body, module_flags)
    }

    fn parse_module_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let mut module_flags = 0;
        if self.token == k::GLOBAL_KEYWORD {
            return self.parse_ambient_external_module_declaration(pos, has_js_doc, modifiers);
        } else if self.parse_optional(k::NAMESPACE_KEYWORD) {
            module_flags |= flags::NAMESPACE;
        } else {
            self.parse_expected(k::MODULE_KEYWORD);
            if self.token == k::STRING_LITERAL {
                return self.parse_ambient_external_module_declaration(pos, has_js_doc, modifiers);
            }
        }
        self.parse_module_or_namespace_declaration(pos, has_js_doc, modifiers, module_flags)
    }

    // ---- imports and exports ----

    fn is_external_module_reference(&mut self) -> bool {
        self.token == k::REQUIRE_KEYWORD && self.look_ahead(|p| p.next_token() == k::OPEN_PAREN_TOKEN)
    }

    fn parse_namespace_export_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected(k::AS_KEYWORD);
        self.parse_expected(k::NAMESPACE_KEYWORD);
        let name = self.parse_identifier();
        self.parse_semicolon();
        let node = self.make(k::NAMESPACE_EXPORT_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name)]);
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn next_token_is_from_keyword_or_equals(&mut self) -> bool {
        self.next_token();
        self.token == k::FROM_KEYWORD || self.token == k::EQUALS_TOKEN
    }

    fn parse_import_declaration_or_import_equals_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        self.parse_expected(k::IMPORT_KEYWORD);
        let after_import_pos = self.scan.full_start_pos;
        let mut identifier = 0;
        if self.is_identifier() {
            identifier = self.parse_identifier();
        }
        let mut phase_modifier = 0;
        let is_named = |p: &Self, id: NodeId, name: &str| id != 0 && crate::scanner::eq_str(p.tree.text(id), name);
        if is_named(self, identifier, "type")
            && (self.token != k::FROM_KEYWORD
                || self.is_identifier() && self.look_ahead(Self::next_token_is_from_keyword_or_equals))
            && (self.is_identifier() || self.token_after_import_definitely_produces_import_declaration())
        {
            phase_modifier = k::TYPE_KEYWORD;
            identifier = if self.is_identifier() { self.parse_identifier() } else { 0 };
        } else if is_named(self, identifier, "defer")
            && (if self.token == k::FROM_KEYWORD {
                !self.look_ahead(|p| p.next_token() == k::STRING_LITERAL)
            } else {
                self.token != k::COMMA_TOKEN && self.token != k::EQUALS_TOKEN
            })
        {
            phase_modifier = k::DEFER_KEYWORD;
            identifier = if self.is_identifier() { self.parse_identifier() } else { 0 };
        }
        if identifier != 0
            && !(self.token == k::COMMA_TOKEN || self.token == k::FROM_KEYWORD)
            && phase_modifier != k::DEFER_KEYWORD
        {
            return self.parse_import_equals_declaration(
                pos,
                has_js_doc,
                modifiers,
                identifier,
                phase_modifier == k::TYPE_KEYWORD,
            );
        }
        let import_clause = self.try_parse_import_clause(identifier, after_import_pos, phase_modifier, false);
        let module_specifier = self.parse_module_specifier();
        let attributes = self.try_parse_import_attributes();
        self.parse_semicolon();
        let node = self.make(
            k::IMPORT_DECLARATION,
            &[
                (F::Modifiers, modifiers),
                (F::ImportClause, import_clause),
                (F::ModuleSpecifier, module_specifier),
                (F::Attributes, attributes),
            ],
        );
        self.finish_declaration(node, pos, has_js_doc)
    }

    pub(super) fn try_parse_import_clause(
        &mut self,
        identifier: NodeId,
        pos: usize,
        phase_modifier: u16,
        skip_js_doc_leading_asterisks: bool,
    ) -> NodeId {
        let mut import_clause = 0;
        if identifier != 0 || self.token == k::ASTERISK_TOKEN || self.token == k::OPEN_BRACE_TOKEN {
            import_clause = self.parse_import_clause(identifier, pos, phase_modifier, skip_js_doc_leading_asterisks);
            self.parse_expected(k::FROM_KEYWORD);
        }
        import_clause
    }

    pub(super) fn try_parse_import_attributes(&mut self) -> NodeId {
        let current = self.token;
        if (current == k::WITH_KEYWORD || current == k::ASSERT_KEYWORD) && !self.scan.has_preceding_line_break() {
            return self.parse_import_attributes(current, false);
        }
        0
    }

    fn parse_import_attribute(&mut self) -> NodeId {
        let pos = self.node_pos();
        let name = if token_is_identifier_or_keyword(self.token) {
            self.parse_identifier_name()
        } else {
            self.parse_literal_like_node(k::STRING_LITERAL)
        };
        self.parse_expected(k::COLON_TOKEN);
        let value = self.parse_assignment_expression_or_higher(true);
        let node = self.make(k::IMPORT_ATTRIBUTE, &[(F::Name, name), (F::Value, value)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_import_attributes(&mut self, token: u16, skip_keyword: bool) -> NodeId {
        let pos = self.node_pos();
        if !skip_keyword {
            self.parse_expected(token);
        }
        let open_brace_position = self.scan.token_start;
        let elements;
        let mut multi_line = false;
        if self.parse_expected(k::OPEN_BRACE_TOKEN) {
            multi_line = self.scan.has_preceding_line_break();
            elements = self.parse_delimited_list_with(IMPORT_ATTRIBUTES, &|p| p.parse_import_attribute(), true);
            if !self.parse_expected(k::CLOSE_BRACE_TOKEN) {
                self.add_brace_related(open_brace_position);
            }
        } else {
            let at = self.node_pos();
            elements = self.node_array(Vec::new(), at);
        }
        let node = self.make(k::IMPORT_ATTRIBUTES, &[(F::Elements, elements)]);
        self.set_aux(node, u32::from(token));
        self.set_bits(node, bits::MULTI_LINE, multi_line);
        self.finish(node, pos)
    }

    fn token_after_import_definitely_produces_import_declaration(&self) -> bool {
        self.token == k::ASTERISK_TOKEN || self.token == k::OPEN_BRACE_TOKEN
    }

    fn parse_import_equals_declaration(
        &mut self,
        pos: usize,
        has_js_doc: bool,
        modifiers: u32,
        identifier: NodeId,
        is_type_only: bool,
    ) -> NodeId {
        self.parse_expected(k::EQUALS_TOKEN);
        let module_reference = if self.is_external_module_reference() {
            self.parse_external_module_reference()
        } else {
            self.parse_entity_name(false, None)
        };
        self.parse_semicolon();
        let node = self.make(
            k::IMPORT_EQUALS_DECLARATION,
            &[(F::Modifiers, modifiers), (F::Name, identifier), (F::ModuleReference, module_reference)],
        );
        self.set_bits(node, bits::TYPE_ONLY, is_type_only);
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_import_clause(
        &mut self,
        identifier: NodeId,
        pos: usize,
        phase_modifier: u16,
        skip_js_doc_leading_asterisks: bool,
    ) -> NodeId {
        let mut named_bindings = 0;
        if identifier == 0 || self.parse_optional(k::COMMA_TOKEN) {
            if skip_js_doc_leading_asterisks {
                self.scan.set_skip_js_doc_leading_asterisks(true);
            }
            named_bindings = if self.token == k::ASTERISK_TOKEN {
                self.parse_namespace_import()
            } else {
                self.parse_named_imports_or_exports(k::NAMED_IMPORTS)
            };
            if skip_js_doc_leading_asterisks {
                self.scan.set_skip_js_doc_leading_asterisks(false);
            }
        }
        let node = self.make(k::IMPORT_CLAUSE, &[(F::Name, identifier), (F::NamedBindings, named_bindings)]);
        self.set_aux(node, u32::from(phase_modifier));
        self.set_bits(node, bits::TYPE_ONLY, phase_modifier == k::TYPE_KEYWORD);
        self.finish(node, pos)
    }

    fn parse_external_module_reference(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::REQUIRE_KEYWORD);
        self.parse_expected(k::OPEN_PAREN_TOKEN);
        let expression = self.parse_module_specifier();
        self.parse_expected(k::CLOSE_PAREN_TOKEN);
        let node = self.make(k::EXTERNAL_MODULE_REFERENCE, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    pub(super) fn parse_module_specifier(&mut self) -> NodeId {
        if self.token == k::STRING_LITERAL {
            self.parse_literal_node()
        } else {
            self.parse_expression()
        }
    }

    fn parse_namespace_import(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::ASTERISK_TOKEN);
        self.parse_expected(k::AS_KEYWORD);
        let name = self.parse_identifier();
        let node = self.make(k::NAMESPACE_IMPORT, &[(F::Name, name)]);
        self.finish(node, pos)
    }

    fn can_parse_module_export_name(&self) -> bool {
        token_is_identifier_or_keyword(self.token) || self.token == k::STRING_LITERAL
    }

    fn parse_named_imports_or_exports(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        let element: fn(&mut Self) -> NodeId = if kind == k::NAMED_IMPORTS {
            Self::parse_import_specifier
        } else {
            Self::parse_export_specifier
        };
        let elements =
            self.parse_bracketed_list(IMPORT_OR_EXPORT_SPECIFIERS, element, k::OPEN_BRACE_TOKEN, k::CLOSE_BRACE_TOKEN);
        let node = self.make(kind, &[(F::Elements, elements)]);
        self.finish(node, pos)
    }

    fn parse_export_specifier(&mut self) -> NodeId {
        let has_js_doc = self.has_preceding_js_doc_comment();
        let node = self.parse_import_or_export_specifier(k::EXPORT_SPECIFIER);
        self.with_js_doc(node, has_js_doc)
    }

    fn parse_import_specifier(&mut self) -> NodeId {
        self.parse_import_or_export_specifier(k::IMPORT_SPECIFIER)
    }

    /// The name's reserved-word check state: (is reserved, start, end).
    fn keyword_check(&mut self) -> (bool, usize, usize) {
        (is_keyword(self.token) && !self.is_identifier(), self.scan.token_start, self.scan.pos)
    }

    fn parse_module_export_name(&mut self) -> NodeId {
        if self.token == k::STRING_LITERAL {
            self.parse_literal_node()
        } else {
            self.parse_identifier_name()
        }
    }

    /// `parseModuleExportName(parseNameWithKeywordCheck)`
    fn parse_checked_module_export_name(&mut self, check: &mut (bool, usize, usize)) -> NodeId {
        if self.token == k::STRING_LITERAL {
            return self.parse_literal_node();
        }
        *check = self.keyword_check();
        self.parse_identifier_name()
    }

    fn parse_import_or_export_specifier(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        let mut check = self.keyword_check();
        let mut is_type_only = false;
        let mut property_name = 0;
        let mut can_parse_as_keyword = true;
        let mut name = self.parse_module_export_name();
        if self.tree.kind(name) == k::IDENTIFIER && crate::scanner::eq_str(self.tree.text(name), "type") {
            if self.token == k::AS_KEYWORD {
                let first_as = self.parse_identifier_name();
                if self.token == k::AS_KEYWORD {
                    let second_as = self.parse_identifier_name();
                    if self.can_parse_module_export_name() {
                        is_type_only = true;
                        property_name = first_as;
                        name = self.parse_checked_module_export_name(&mut check);
                        can_parse_as_keyword = false;
                    } else {
                        property_name = name;
                        name = second_as;
                        can_parse_as_keyword = false;
                    }
                } else if self.can_parse_module_export_name() {
                    property_name = name;
                    can_parse_as_keyword = false;
                    name = self.parse_checked_module_export_name(&mut check);
                } else {
                    is_type_only = true;
                    name = first_as;
                }
            } else if self.can_parse_module_export_name() {
                is_type_only = true;
                name = self.parse_checked_module_export_name(&mut check);
            }
        }
        if can_parse_as_keyword && self.token == k::AS_KEYWORD {
            property_name = name;
            self.parse_expected(k::AS_KEYWORD);
            name = self.parse_checked_module_export_name(&mut check);
        }
        if kind == k::IMPORT_SPECIFIER {
            if self.tree.kind(name) != k::IDENTIFIER {
                let (name_pos, name_end) = {
                    let node = self.tree.node(name);
                    (node.pos as usize, node.end as usize)
                };
                let start = chars::skip_trivia(self.text, name_pos);
                self.parse_error_at(start, name_end, d::Identifier_expected, &[]);
                name = self.create_missing_node(k::IDENTIFIER, false, None, &[]);
                self.set_range(name, name_pos, name_pos);
            } else if check.0 {
                self.parse_error_at(check.1, check.2, d::Identifier_expected, &[]);
            }
        }
        let node = self.make(kind, &[(F::PropertyName, property_name), (F::Name, name)]);
        self.set_bits(node, bits::TYPE_ONLY, is_type_only);
        self.finish(node, pos)
    }

    fn parse_export_declaration(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let saved_await = self.in_await_context();
        self.set_context_flag(true, flags::AWAIT_CONTEXT);
        let mut export_clause = 0;
        let mut module_specifier = 0;
        let mut attributes = 0;
        let is_type_only = self.parse_optional(k::TYPE_KEYWORD);
        let namespace_export_pos = self.node_pos();
        if self.parse_optional(k::ASTERISK_TOKEN) {
            if self.parse_optional(k::AS_KEYWORD) {
                let name = self.parse_module_export_name();
                let node = self.make(k::NAMESPACE_EXPORT, &[(F::Name, name)]);
                export_clause = self.finish(node, namespace_export_pos);
            }
            self.parse_expected(k::FROM_KEYWORD);
            module_specifier = self.parse_module_specifier();
        } else {
            export_clause = self.parse_named_imports_or_exports(k::NAMED_EXPORTS);
            if self.token == k::FROM_KEYWORD || (self.token == k::STRING_LITERAL && !self.scan.has_preceding_line_break()) {
                self.parse_expected(k::FROM_KEYWORD);
                module_specifier = self.parse_module_specifier();
            }
        }
        let current = self.token;
        if module_specifier != 0
            && (current == k::WITH_KEYWORD || current == k::ASSERT_KEYWORD)
            && !self.scan.has_preceding_line_break()
        {
            attributes = self.parse_import_attributes(current, false);
        }
        self.parse_semicolon();
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        let node = self.make(
            k::EXPORT_DECLARATION,
            &[
                (F::Modifiers, modifiers),
                (F::ExportClause, export_clause),
                (F::ModuleSpecifier, module_specifier),
                (F::Attributes, attributes),
            ],
        );
        self.set_bits(node, bits::TYPE_ONLY, is_type_only);
        self.finish_declaration(node, pos, has_js_doc)
    }

    fn parse_export_assignment(&mut self, pos: usize, has_js_doc: bool, modifiers: u32) -> NodeId {
        let saved_await = self.in_await_context();
        self.set_context_flag(true, flags::AWAIT_CONTEXT);
        let mut is_export_equals = false;
        if self.parse_optional(k::EQUALS_TOKEN) {
            is_export_equals = true;
        } else {
            self.parse_expected(k::DEFAULT_KEYWORD);
        }
        let expression = self.parse_assignment_expression_or_higher(true);
        self.parse_semicolon();
        self.set_context_flag(saved_await, flags::AWAIT_CONTEXT);
        let node = self.make(k::EXPORT_ASSIGNMENT, &[(F::Modifiers, modifiers), (F::Expression, expression)]);
        self.set_bits(node, bits::EXPORT_EQUALS, is_export_equals);
        self.finish_declaration(node, pos, has_js_doc)
    }

    // ---- missing semicolons ----

    fn parse_error_for_invalid_name(&mut self, name_message: Message, blank_message: Message, token_if_blank_name: u16) {
        if self.token == token_if_blank_name {
            self.parse_error_at_current_token(blank_message, &[]);
        } else {
            let value = self.scan.token_value.clone();
            self.parse_error_at_current_token(name_message, &[&value]);
        }
    }

    pub(super) fn parse_error_for_missing_semicolon_after(&mut self, node: NodeId) {
        let (kind, node_pos, node_end) = {
            let n = self.tree.node(node);
            (n.kind, n.pos as usize, n.end as usize)
        };
        if kind == k::TAGGED_TEMPLATE_EXPRESSION {
            let template = self.tree.child(node, F::Template);
            let (template_pos, template_end) = {
                let n = self.tree.node(template);
                (n.pos as usize, n.end as usize)
            };
            let start = chars::skip_trivia(self.text, template_pos);
            self.parse_error_at(start, template_end, d::Module_declaration_names_may_only_use_or_quoted_strings, &[]);
            return;
        }
        let mut text: Vec<u16> = if kind == k::IDENTIFIER { self.tree.text(node).to_vec() } else { Vec::new() };
        // unescapeLeadingUnderscores
        if text.len() >= 3 && text[..3].iter().all(|&c| c == u16::from(b'_')) {
            text.remove(0);
        }
        if text.is_empty() || !chars::is_identifier_text(&text, self.language_version) {
            let semicolon = crate::utf16(token_to_string(k::SEMICOLON_TOKEN));
            self.parse_error_at_current_token(d::_0_expected, &[&semicolon]);
            return;
        }
        let pos = chars::skip_trivia(self.text, node_pos);
        let word = String::from_utf16_lossy(&text);
        match word.as_str() {
            "const" | "let" | "var" => {
                self.parse_error_at(pos, node_end, d::Variable_declaration_not_allowed_at_this_location, &[]);
                return;
            }
            "declare" => return,
            "interface" => {
                self.parse_error_for_invalid_name(
                    d::Interface_name_cannot_be_0,
                    d::Interface_must_be_given_a_name,
                    k::OPEN_BRACE_TOKEN,
                );
                return;
            }
            "is" => {
                let end = self.scan.token_start;
                self.parse_error_at(pos, end, d::A_type_predicate_is_only_allowed_in_return_type_position_for_functions_and_methods, &[]);
                return;
            }
            "module" | "namespace" => {
                self.parse_error_for_invalid_name(
                    d::Namespace_name_cannot_be_0,
                    d::Namespace_must_be_given_a_name,
                    k::OPEN_BRACE_TOKEN,
                );
                return;
            }
            "type" => {
                self.parse_error_for_invalid_name(
                    d::Type_alias_name_cannot_be_0,
                    d::Type_alias_must_be_given_a_name,
                    k::EQUALS_TOKEN,
                );
                return;
            }
            _ => {}
        }
        let viable = || KEYWORDS.iter().map(|&(keyword, _)| keyword).filter(|keyword| keyword.len() > 2);
        let suggestion = spelling_suggestion(&text, viable()).map(str::to_string).or_else(|| {
            viable()
                .find(|keyword| text.len() > keyword.len() + 2 && text.iter().zip(keyword.bytes()).all(|(&a, b)| a == u16::from(b)))
                .map(|keyword| format!("{keyword} {}", String::from_utf16_lossy(&text[keyword.len()..])))
        });
        if let Some(suggestion) = suggestion {
            // The rest of the name is kept as UTF-16, so a lone surrogate survives.
            let suggestion = match suggestion.split_once(' ') {
                Some((keyword, _)) => {
                    let mut units = crate::utf16(keyword);
                    units.push(u16::from(b' '));
                    units.extend_from_slice(&text[keyword.len()..]);
                    units
                }
                None => crate::utf16(&suggestion),
            };
            self.parse_error_at(pos, node_end, d::Unknown_keyword_or_identifier_Did_you_mean_0, &[&suggestion]);
            return;
        }
        if self.token == k::UNKNOWN {
            return;
        }
        self.parse_error_at(pos, node_end, d::Unexpected_keyword_or_identifier, &[]);
    }

    fn parse_semicolon_after_property_name(&mut self, name: NodeId, type_: NodeId, initializer: NodeId) {
        if self.token == k::AT_TOKEN && !self.scan.has_preceding_line_break() {
            self.parse_error_at_current_token(d::Decorators_must_precede_the_name_and_all_keywords_of_property_declarations, &[]);
            return;
        }
        if self.token == k::OPEN_PAREN_TOKEN {
            self.parse_error_at_current_token(d::Cannot_start_a_function_call_in_a_type_annotation, &[]);
            self.next_token();
            return;
        }
        if type_ != 0 && !self.can_parse_semicolon() {
            if initializer != 0 {
                let semicolon = crate::utf16(token_to_string(k::SEMICOLON_TOKEN));
                self.parse_error_at_current_token(d::_0_expected, &[&semicolon]);
            } else {
                self.parse_error_at_current_token(d::Expected_for_property_initializer, &[]);
            }
            return;
        }
        if self.try_parse_semicolon() {
            return;
        }
        if initializer != 0 {
            let semicolon = crate::utf16(token_to_string(k::SEMICOLON_TOKEN));
            self.parse_error_at_current_token(d::_0_expected, &[&semicolon]);
            return;
        }
        self.parse_error_for_missing_semicolon_after(name);
    }
}
