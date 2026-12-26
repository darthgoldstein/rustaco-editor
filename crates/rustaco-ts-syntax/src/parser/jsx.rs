//! JSX.

use super::lists::*;
use super::Parser;
use crate::ast::{bits, flags, NodeId};
use crate::diagnostics as d;
use crate::kind as k;
use crate::schema::F;

impl Parser<'_> {
    pub(super) fn parse_jsx_element_or_self_closing_element_or_fragment(
        &mut self,
        in_expression_context: bool,
        top_invalid_node_position: Option<usize>,
        opening_tag: NodeId,
        must_be_unary: bool,
    ) -> NodeId {
        let pos = self.node_pos();
        let opening = self.parse_jsx_opening_or_self_closing_element_or_opening_fragment(in_expression_context);
        let result = match self.tree.kind(opening) {
            k::JSX_OPENING_ELEMENT => {
                let mut children = self.parse_jsx_children(opening);
                let closing_element;
                let last_child = self.tree.list_of(children).nodes.last().copied().unwrap_or(0);
                let opening_name = self.tree.child(opening, F::TagName);
                if last_child != 0
                    && self.tree.kind(last_child) == k::JSX_ELEMENT
                    && !self.tag_names_are_equivalent(
                        self.tree.child(self.tree.child(last_child, F::OpeningElement), F::TagName),
                        self.tree.child(self.tree.child(last_child, F::ClosingElement), F::TagName),
                    )
                    && self.tag_names_are_equivalent(
                        opening_name,
                        self.tree.child(self.tree.child(last_child, F::ClosingElement), F::TagName),
                    )
                {
                    // The last child took our closing tag: give it an empty one and take the tag back.
                    let last_opening = self.tree.child(last_child, F::OpeningElement);
                    let last_children = self.tree.slot(last_child, F::Children);
                    let end = self.tree.list_of(last_children).end.max(0) as usize;
                    let name = self.new_identifier(&[]);
                    let name = self.finish_end(name, end, end);
                    let closing = self.make(k::JSX_CLOSING_ELEMENT, &[(F::TagName, name)]);
                    let closing = self.finish_end(closing, end, end);
                    let new_last = self.make(
                        k::JSX_ELEMENT,
                        &[(F::OpeningElement, last_opening), (F::Children, last_children), (F::ClosingElement, closing)],
                    );
                    let last_pos = self.tree.node(last_opening).pos as usize;
                    let new_last = self.finish_end(new_last, last_pos, end);
                    let (mut nodes, list_pos) = {
                        let list = self.tree.list_of(children);
                        (list.nodes.clone(), list.pos)
                    };
                    nodes.pop();
                    nodes.push(new_last);
                    children = self.node_array_range(nodes, list_pos, end as i32, false);
                    closing_element = self.tree.child(last_child, F::ClosingElement);
                } else {
                    closing_element = self.parse_jsx_closing_element(opening, in_expression_context);
                    let closing_name = self.tree.child(closing_element, F::TagName);
                    if !self.tag_names_are_equivalent(opening_name, closing_name) {
                        let text = self.source_text_of(opening_name);
                        if opening_tag != 0
                            && self.tree.kind(opening_tag) == k::JSX_OPENING_ELEMENT
                            && self.tag_names_are_equivalent(closing_name, self.tree.child(opening_tag, F::TagName))
                        {
                            self.parse_error_at_node(opening_name, d::JSX_element_0_has_no_corresponding_closing_tag, &[&text]);
                        } else {
                            self.parse_error_at_node(closing_name, d::Expected_corresponding_JSX_closing_tag_for_0, &[&text]);
                        }
                    }
                }
                let node = self.make(
                    k::JSX_ELEMENT,
                    &[(F::OpeningElement, opening), (F::Children, children), (F::ClosingElement, closing_element)],
                );
                self.finish(node, pos)
            }
            k::JSX_OPENING_FRAGMENT => {
                let children = self.parse_jsx_children(opening);
                let closing = self.parse_jsx_closing_fragment(in_expression_context);
                let node = self.make(
                    k::JSX_FRAGMENT,
                    &[(F::OpeningFragment, opening), (F::Children, children), (F::ClosingFragment, closing)],
                );
                self.finish(node, pos)
            }
            _ => opening,
        };
        if !must_be_unary && in_expression_context && self.token == k::LESS_THAN_TOKEN {
            let top_bad_pos = top_invalid_node_position.unwrap_or(self.tree.node(result).pos as usize);
            let invalid = self.try_parse(|p| {
                Some(p.parse_jsx_element_or_self_closing_element_or_fragment(true, Some(top_bad_pos), 0, false))
            });
            if let Some(invalid) = invalid {
                let operator = self.create_missing_node(k::COMMA_TOKEN, false, None, &[]);
                let (invalid_pos, invalid_end) = {
                    let node = self.tree.node(invalid);
                    (node.pos as usize, node.end as usize)
                };
                self.set_range(operator, invalid_pos, invalid_pos);
                let start = crate::chars::skip_trivia(self.text, top_bad_pos);
                self.parse_error_at(start, invalid_end, d::JSX_expressions_must_have_one_parent_element, &[]);
                let node = self.make(k::BINARY_EXPRESSION, &[(F::Left, result), (F::OperatorToken, operator), (F::Right, invalid)]);
                return self.finish(node, pos);
            }
        }
        result
    }

    fn tag_names_are_equivalent(&self, lhs: NodeId, rhs: NodeId) -> bool {
        if self.tree.kind(lhs) != self.tree.kind(rhs) {
            return false;
        }
        match self.tree.kind(lhs) {
            k::IDENTIFIER => self.tree.node(lhs).text == self.tree.node(rhs).text,
            k::THIS_KEYWORD => true,
            k::JSX_NAMESPACED_NAME => {
                self.tag_names_are_equivalent(self.tree.child(lhs, F::Namespace), self.tree.child(rhs, F::Namespace))
                    && self.tag_names_are_equivalent(self.tree.child(lhs, F::Name), self.tree.child(rhs, F::Name))
            }
            _ => {
                self.tree.node(self.tree.child(lhs, F::Name)).text == self.tree.node(self.tree.child(rhs, F::Name)).text
                    && self.tag_names_are_equivalent(self.tree.child(lhs, F::Expression), self.tree.child(rhs, F::Expression))
            }
        }
    }

    fn parse_jsx_text(&mut self) -> NodeId {
        let pos = self.node_pos();
        let value = self.scan.token_value.clone();
        let only_white_space = self.token == k::JSX_TEXT_ALL_WHITE_SPACES;
        let node = self.tree.alloc(k::JSX_TEXT);
        self.set_text(node, &value);
        self.set_bits(node, bits::ONLY_TRIVIA_WHITE_SPACES, only_white_space);
        self.scan_jsx_text();
        self.finish(node, pos)
    }

    /// 0 ends the children.
    fn parse_jsx_child(&mut self, opening_tag: NodeId, token: u16) -> NodeId {
        match token {
            k::END_OF_FILE_TOKEN => {
                if self.tree.kind(opening_tag) == k::JSX_OPENING_FRAGMENT {
                    self.parse_error_at_node(opening_tag, d::JSX_fragment_has_no_corresponding_closing_tag, &[]);
                } else {
                    let tag = self.tree.child(opening_tag, F::TagName);
                    let (tag_pos, tag_end) = {
                        let node = self.tree.node(tag);
                        (node.pos as usize, node.end as usize)
                    };
                    let start = crate::chars::skip_trivia(self.text, tag_pos).min(tag_end);
                    let text = self.source_text_of(tag);
                    self.parse_error_at(start, tag_end, d::JSX_element_0_has_no_corresponding_closing_tag, &[&text]);
                }
                0
            }
            k::LESS_THAN_SLASH_TOKEN | k::CONFLICT_MARKER_TRIVIA => 0,
            k::JSX_TEXT | k::JSX_TEXT_ALL_WHITE_SPACES => self.parse_jsx_text(),
            k::OPEN_BRACE_TOKEN => self.parse_jsx_expression(false),
            k::LESS_THAN_TOKEN => self.parse_jsx_element_or_self_closing_element_or_fragment(false, None, opening_tag, false),
            _ => unreachable!("token {token} in JSX children"),
        }
    }

    fn parse_jsx_children(&mut self, opening_tag: NodeId) -> u32 {
        let mut list = Vec::new();
        let list_pos = self.node_pos();
        let saved = self.parsing_context;
        self.parsing_context |= 1 << JSX_CHILDREN;
        loop {
            let token = self.re_scan_jsx_token();
            let child = self.parse_jsx_child(opening_tag, token);
            if child == 0 {
                break;
            }
            list.push(child);
            if self.tree.kind(opening_tag) == k::JSX_OPENING_ELEMENT && self.tree.kind(child) == k::JSX_ELEMENT {
                let child_opening = self.tree.child(self.tree.child(child, F::OpeningElement), F::TagName);
                let child_closing = self.tree.child(self.tree.child(child, F::ClosingElement), F::TagName);
                if !self.tag_names_are_equivalent(child_opening, child_closing)
                    && self.tag_names_are_equivalent(self.tree.child(opening_tag, F::TagName), child_closing)
                {
                    break;
                }
            }
        }
        self.parsing_context = saved;
        self.node_array(list, list_pos)
    }

    fn parse_jsx_attributes(&mut self) -> NodeId {
        let pos = self.node_pos();
        let properties = self.parse_list(JSX_ATTRIBUTES, Self::parse_jsx_attribute);
        let node = self.make(k::JSX_ATTRIBUTES, &[(F::Properties, properties)]);
        self.finish(node, pos)
    }

    fn parse_jsx_opening_or_self_closing_element_or_opening_fragment(&mut self, in_expression_context: bool) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::LESS_THAN_TOKEN);
        if self.token == k::GREATER_THAN_TOKEN {
            self.scan_jsx_text();
            let node = self.tree.alloc(k::JSX_OPENING_FRAGMENT);
            return self.finish(node, pos);
        }
        let tag_name = self.parse_jsx_element_name();
        let type_arguments = if self.context_flags & flags::JAVASCRIPT_FILE == 0 { self.try_parse_type_arguments() } else { 0 };
        let attributes = self.parse_jsx_attributes();
        let kind;
        if self.token == k::GREATER_THAN_TOKEN {
            self.scan_jsx_text();
            kind = k::JSX_OPENING_ELEMENT;
        } else {
            self.parse_expected(k::SLASH_TOKEN);
            if self.parse_expected_with(k::GREATER_THAN_TOKEN, None, false) {
                if in_expression_context {
                    self.next_token();
                } else {
                    self.scan_jsx_text();
                }
            }
            kind = k::JSX_SELF_CLOSING_ELEMENT;
        }
        let node = self.make(kind, &[(F::TagName, tag_name), (F::TypeArguments, type_arguments), (F::Attributes, attributes)]);
        self.finish(node, pos)
    }

    fn parse_jsx_element_name(&mut self) -> NodeId {
        let pos = self.node_pos();
        let mut expression = self.parse_jsx_tag_name();
        if self.tree.kind(expression) == k::JSX_NAMESPACED_NAME {
            return expression;
        }
        while self.parse_optional(k::DOT_TOKEN) {
            let name = self.parse_right_side_of_dot(true, false, false);
            let node = self.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, expression), (F::Name, name)]);
            expression = self.finish(node, pos);
        }
        expression
    }

    fn parse_jsx_tag_name(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.scan_jsx_identifier();
        let is_this = self.token == k::THIS_KEYWORD;
        let tag_name = self.parse_identifier_name_error_on_unicode_escape_sequence();
        if self.parse_optional(k::COLON_TOKEN) {
            self.scan_jsx_identifier();
            let name = self.parse_identifier_name_error_on_unicode_escape_sequence();
            let node = self.make(k::JSX_NAMESPACED_NAME, &[(F::Namespace, tag_name), (F::Name, name)]);
            return self.finish(node, pos);
        }
        if is_this {
            let node = self.tree.alloc(k::THIS_KEYWORD);
            return self.finish(node, pos);
        }
        tag_name
    }

    fn parse_jsx_expression(&mut self, in_expression_context: bool) -> NodeId {
        let pos = self.node_pos();
        if !self.parse_expected(k::OPEN_BRACE_TOKEN) {
            return 0;
        }
        let mut dot_dot_dot = 0;
        let mut expression = 0;
        if self.token != k::CLOSE_BRACE_TOKEN {
            if !in_expression_context {
                dot_dot_dot = self.parse_optional_token(k::DOT_DOT_DOT_TOKEN);
            }
            expression = self.parse_expression();
        }
        if in_expression_context {
            self.parse_expected(k::CLOSE_BRACE_TOKEN);
        } else if self.parse_expected_with(k::CLOSE_BRACE_TOKEN, None, false) {
            self.scan_jsx_text();
        }
        let node = self.make(k::JSX_EXPRESSION, &[(F::DotDotDotToken, dot_dot_dot), (F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn parse_jsx_attribute(&mut self) -> NodeId {
        if self.token == k::OPEN_BRACE_TOKEN {
            return self.parse_jsx_spread_attribute();
        }
        let pos = self.node_pos();
        let name = self.parse_jsx_attribute_name();
        let initializer = self.parse_jsx_attribute_value();
        let node = self.make(k::JSX_ATTRIBUTE, &[(F::Name, name), (F::Initializer, initializer)]);
        self.finish(node, pos)
    }

    fn parse_jsx_attribute_value(&mut self) -> NodeId {
        if self.token == k::EQUALS_TOKEN {
            if self.scan_jsx_attribute_value() == k::STRING_LITERAL {
                return self.parse_literal_node();
            }
            if self.token == k::OPEN_BRACE_TOKEN {
                return self.parse_jsx_expression(true);
            }
            if self.token == k::LESS_THAN_TOKEN {
                return self.parse_jsx_element_or_self_closing_element_or_fragment(true, None, 0, false);
            }
            self.parse_error_at_current_token(d::or_JSX_element_expected, &[]);
        }
        0
    }

    fn parse_jsx_attribute_name(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.scan_jsx_identifier();
        let name = self.parse_identifier_name_error_on_unicode_escape_sequence();
        if self.parse_optional(k::COLON_TOKEN) {
            self.scan_jsx_identifier();
            let local = self.parse_identifier_name_error_on_unicode_escape_sequence();
            let node = self.make(k::JSX_NAMESPACED_NAME, &[(F::Namespace, name), (F::Name, local)]);
            return self.finish(node, pos);
        }
        name
    }

    fn parse_jsx_spread_attribute(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACE_TOKEN);
        self.parse_expected(k::DOT_DOT_DOT_TOKEN);
        let expression = self.parse_expression();
        self.parse_expected(k::CLOSE_BRACE_TOKEN);
        let node = self.make(k::JSX_SPREAD_ATTRIBUTE, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn parse_jsx_closing_element(&mut self, open: NodeId, in_expression_context: bool) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::LESS_THAN_SLASH_TOKEN);
        let tag_name = self.parse_jsx_element_name();
        if self.parse_expected_with(k::GREATER_THAN_TOKEN, None, false) {
            if in_expression_context || !self.tag_names_are_equivalent(self.tree.child(open, F::TagName), tag_name) {
                self.next_token();
            } else {
                self.scan_jsx_text();
            }
        }
        let node = self.make(k::JSX_CLOSING_ELEMENT, &[(F::TagName, tag_name)]);
        self.finish(node, pos)
    }

    fn parse_jsx_closing_fragment(&mut self, in_expression_context: bool) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::LESS_THAN_SLASH_TOKEN);
        if self.parse_expected_with(k::GREATER_THAN_TOKEN, Some(d::Expected_corresponding_closing_tag_for_JSX_fragment), false) {
            if in_expression_context {
                self.next_token();
            } else {
                self.scan_jsx_text();
            }
        }
        let node = self.tree.alloc(k::JSX_CLOSING_FRAGMENT);
        self.finish(node, pos)
    }
}
