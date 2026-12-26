//! The grammar rules the checker enforces.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::token_to_string;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::modifier_flags as mf;

impl<'p> Checker<'p> {
    pub(crate) fn grammar_error_at_with(&mut self, node: Node, start: usize, length: usize, message: Message, args: &[&[u16]]) -> bool {
        if self.has_parse_diagnostics(node.file) {
            return false;
        }
        let chain = crate::diagnostics::MessageChain::new(message, args);
        self.add_diagnostic(crate::diagnostics::Diagnostic::new(Some(node.file as usize), start as u32, length as u32, chain));
        true
    }

    pub(crate) fn get_index_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if self.symbol(symbol).members == 0 {
            return 0;
        }
        let members = self.get_members_of_symbol(symbol);
        let name = self.atom("__index");
        self.table_get(members, name)
    }

    fn modifier_error(&mut self, node: Node, message: Message, args: &[&str]) -> bool {
        let args: Vec<Vec<u16>> = args.iter().map(|a| utf16(a)).collect();
        let args: Vec<&[u16]> = args.iter().map(Vec::as_slice).collect();
        self.grammar_error_on_node(node, message, &args)
    }

    pub(crate) fn node_can_be_decorated(&mut self, node: Node) -> bool {
        let legacy = self.program.options.experimental_decorators;
        if legacy {
            let name = self.name(node);
            if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
                return false;
            }
        }
        let parent = self.parent(node);
        match self.kind(node) {
            k::CLASS_DECLARATION => true,
            k::CLASS_EXPRESSION => !legacy,
            k::PROPERTY_DECLARATION => {
                if legacy {
                    self.kind(parent) == k::CLASS_DECLARATION
                } else {
                    self.is_class_like(parent) && !self.has_modifier(node, mf::ABSTRACT) && !self.has_modifier(node, mf::AMBIENT)
                }
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION => {
                self.body(node).is_some()
                    && if legacy {
                        self.kind(parent) == k::CLASS_DECLARATION
                    } else {
                        self.is_class_like(parent)
                    }
            }
            k::PARAMETER => {
                legacy
                    && self.body(parent).is_some()
                    && matches!(self.kind(parent), k::CONSTRUCTOR | k::METHOD_DECLARATION | k::SET_ACCESSOR)
                    && !self.is_this_parameter(node)
                    && self.kind(self.parent(parent)) == k::CLASS_DECLARATION
            }
            _ => false,
        }
    }

    pub(crate) fn is_this_parameter(&self, node: Node) -> bool {
        let name = self.name(node);
        name.is_some() && self.kind(name) == k::IDENTIFIER && self.text_u16(name) == utf16("this").as_slice()
    }

    /// The modifier a node of a kind that takes none, or only one, has anyway.
    fn find_first_illegal_modifier(&self, node: Node) -> Node {
        let modifiers = self.elements(node, F::Modifiers);
        let first = modifiers.iter().copied().find(|&m| self.kind(m) != k::DECORATOR);
        let except = |allowed: u16| first.filter(|&m| self.kind(m) != allowed).unwrap_or(Node::NONE);
        let any = first.unwrap_or(Node::NONE);
        match self.kind(node) {
            k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::CONSTRUCTOR
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::MODULE_DECLARATION
            | k::IMPORT_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::EXPORT_DECLARATION
            | k::EXPORT_ASSIGNMENT
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::PARAMETER
            | k::TYPE_PARAMETER => Node::NONE,
            k::CLASS_STATIC_BLOCK_DECLARATION
            | k::PROPERTY_ASSIGNMENT
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::MISSING_DECLARATION => any,
            kind => {
                let parent = self.kind(self.parent(node));
                if parent == k::MODULE_BLOCK || parent == k::SOURCE_FILE {
                    return Node::NONE;
                }
                match kind {
                    k::FUNCTION_DECLARATION => except(k::ASYNC_KEYWORD),
                    k::CLASS_DECLARATION | k::CONSTRUCTOR_TYPE => except(k::ABSTRACT_KEYWORD),
                    k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => any,
                    k::VARIABLE_STATEMENT => {
                        let list = self.child(node, F::DeclarationList);
                        if self.node_flags(list) & 4 != 0 {
                            except(k::AWAIT_KEYWORD)
                        } else {
                            any
                        }
                    }
                    k::ENUM_DECLARATION => except(k::CONST_KEYWORD),
                    _ => Node::NONE,
                }
            }
        }
    }

    fn can_have_illegal_decorators(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::PROPERTY_ASSIGNMENT
                | k::SHORTHAND_PROPERTY_ASSIGNMENT
                | k::FUNCTION_DECLARATION
                | k::CONSTRUCTOR
                | k::INDEX_SIGNATURE
                | k::CLASS_STATIC_BLOCK_DECLARATION
                | k::MISSING_DECLARATION
                | k::VARIABLE_STATEMENT
                | k::INTERFACE_DECLARATION
                | k::TYPE_ALIAS_DECLARATION
                | k::ENUM_DECLARATION
                | k::MODULE_DECLARATION
                | k::IMPORT_EQUALS_DECLARATION
                | k::IMPORT_DECLARATION
                | k::NAMESPACE_EXPORT_DECLARATION
                | k::EXPORT_DECLARATION
                | k::EXPORT_ASSIGNMENT
        )
    }

    /// Returns whether an error was reported.
    pub(crate) fn check_grammar_modifiers(&mut self, node: Node) -> bool {
        let modifiers = self.elements(node, F::Modifiers);
        if self.can_have_illegal_decorators(node) {
            if let Some(&decorator) = modifiers.iter().find(|&&m| self.kind(m) == k::DECORATOR) {
                if self.grammar_error_on_first_token(decorator, d::Decorators_are_not_valid_here) {
                    return true;
                }
            }
        }
        if modifiers.is_empty() {
            return false;
        }
        let illegal = self.find_first_illegal_modifier(node);
        if illegal.is_some() {
            return self.grammar_error_on_first_token(illegal, d::Modifiers_cannot_appear_here);
        }
        let kind = self.kind(node);
        if kind == k::PARAMETER && self.is_this_parameter(node) {
            return self.grammar_error_on_first_token(node, d::Neither_decorators_nor_modifiers_may_be_applied_to_this_parameters);
        }
        let block_scope = if kind == k::VARIABLE_STATEMENT {
            let list = self.child(node, F::DeclarationList);
            self.node_flags(list) & 7
        } else {
            0
        };
        let legacy = self.program.options.experimental_decorators;
        let parent = self.parent(node);
        let parent_kind = self.kind(parent);
        let in_module = parent_kind == k::MODULE_BLOCK || parent_kind == k::SOURCE_FILE;
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        let parent_is_class = self.is_class_like(parent);
        let (mut last_static, mut last_declare, mut last_async, mut last_override, mut first_decorator) =
            (Node::NONE, Node::NONE, Node::NONE, Node::NONE, Node::NONE);
        let mut flags = 0u32;
        let mut export_before_decorators = false;
        let mut leading_decorators = false;
        let already = d::_0_modifier_already_seen;
        let precede = d::_0_modifier_must_precede_1_modifier;
        let together = d::_0_modifier_cannot_be_used_with_1_modifier;
        for &modifier in modifiers.iter() {
            let token = self.kind(modifier);
            if token == k::DECORATOR {
                if !self.node_can_be_decorated(node) {
                    return if kind == k::METHOD_DECLARATION && self.node_is_missing(self.body(node)) {
                        self.grammar_error_on_first_token(node, d::A_decorator_can_only_decorate_a_method_implementation_not_an_overload)
                    } else {
                        self.grammar_error_on_first_token(node, d::Decorators_are_not_valid_here)
                    };
                } else if legacy && matches!(kind, k::GET_ACCESSOR | k::SET_ACCESSOR) {
                    self.unported("decorators on accessor pairs");
                }
                if flags & !(mf::EXPORT | mf::DEFAULT | mf::DECORATOR) != 0 {
                    return self.grammar_error_on_node(modifier, d::Decorators_are_not_valid_here, &[]);
                }
                if leading_decorators && flags & mf::MODIFIER != 0 {
                    if !self.has_parse_diagnostics(modifier.file) {
                        let index = self.error(modifier, d::Decorators_may_not_appear_after_export_or_export_default_if_they_also_appear_before_export, &[]);
                        let related = self.diagnostic_for_node(first_decorator, d::Decorator_used_before_export_here, &[]);
                        self.diagnostics[index].related.push(related);
                        return true;
                    }
                    return false;
                }
                flags |= mf::DECORATOR;
                if flags & mf::MODIFIER == 0 {
                    leading_decorators = true;
                } else if flags & mf::EXPORT != 0 {
                    export_before_decorators = true;
                }
                if first_decorator.is_none() {
                    first_decorator = modifier;
                }
                continue;
            }
            let text = token_to_string(token);
            if token != k::READONLY_KEYWORD {
                if matches!(kind, k::PROPERTY_SIGNATURE | k::METHOD_SIGNATURE) {
                    return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_type_member, &[text]);
                }
                if kind == k::INDEX_SIGNATURE && (token != k::STATIC_KEYWORD || !parent_is_class) {
                    return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_an_index_signature, &[text]);
                }
            }
            if !matches!(token, k::IN_KEYWORD | k::OUT_KEYWORD | k::CONST_KEYWORD) && kind == k::TYPE_PARAMETER {
                return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_type_parameter, &[text]);
            }
            match token {
                k::CONST_KEYWORD => {
                    if kind != k::ENUM_DECLARATION && kind != k::TYPE_PARAMETER {
                        return self.modifier_error(node, d::A_class_member_cannot_have_the_0_keyword, &["const"]);
                    }
                    if kind == k::TYPE_PARAMETER {
                        if self.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
                            self.unported("const type parameters in JSDoc");
                        }
                        let allowed = self.is_function_like(parent)
                            && !matches!(self.kind(parent), k::INDEX_SIGNATURE | k::GET_ACCESSOR | k::SET_ACCESSOR | k::CONSTRUCTOR | k::JS_DOC_SIGNATURE)
                            || parent_is_class;
                        if !allowed {
                            return self.modifier_error(modifier, d::_0_modifier_can_only_appear_on_a_type_parameter_of_a_function_method_or_class, &[text]);
                        }
                    }
                }
                k::OVERRIDE_KEYWORD => {
                    if flags & mf::OVERRIDE != 0 {
                        return self.modifier_error(modifier, already, &["override"]);
                    } else if flags & mf::AMBIENT != 0 {
                        return self.modifier_error(modifier, together, &["override", "declare"]);
                    } else if flags & mf::READONLY != 0 {
                        return self.modifier_error(modifier, precede, &["override", "readonly"]);
                    } else if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, precede, &["override", "accessor"]);
                    } else if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, precede, &["override", "async"]);
                    }
                    flags |= mf::OVERRIDE;
                    last_override = modifier;
                }
                k::PUBLIC_KEYWORD | k::PROTECTED_KEYWORD | k::PRIVATE_KEYWORD => {
                    if flags & mf::ACCESSIBILITY_MODIFIER != 0 {
                        return self.grammar_error_on_node(modifier, d::Accessibility_modifier_already_seen, &[]);
                    } else if flags & mf::OVERRIDE != 0 {
                        return self.modifier_error(modifier, precede, &[text, "override"]);
                    } else if flags & mf::STATIC != 0 {
                        return self.modifier_error(modifier, precede, &[text, "static"]);
                    } else if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, precede, &[text, "accessor"]);
                    } else if flags & mf::READONLY != 0 {
                        return self.modifier_error(modifier, precede, &[text, "readonly"]);
                    } else if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, precede, &[text, "async"]);
                    } else if in_module {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_module_or_namespace_element, &[text]);
                    } else if flags & mf::ABSTRACT != 0 {
                        let message = if token == k::PRIVATE_KEYWORD { together } else { precede };
                        return self.modifier_error(modifier, message, &[text, "abstract"]);
                    } else if self.is_private_identifier_class_element_declaration(node) {
                        return self.grammar_error_on_node(modifier, d::An_accessibility_modifier_cannot_be_used_with_a_private_identifier, &[]);
                    }
                    flags |= u::modifier_to_flag(token);
                }
                k::STATIC_KEYWORD => {
                    if flags & mf::STATIC != 0 {
                        return self.modifier_error(modifier, already, &["static"]);
                    } else if flags & mf::READONLY != 0 {
                        return self.modifier_error(modifier, precede, &["static", "readonly"]);
                    } else if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, precede, &["static", "async"]);
                    } else if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, precede, &["static", "accessor"]);
                    } else if in_module {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_module_or_namespace_element, &["static"]);
                    } else if kind == k::PARAMETER {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_parameter, &["static"]);
                    } else if flags & mf::ABSTRACT != 0 {
                        return self.modifier_error(modifier, together, &["static", "abstract"]);
                    } else if flags & mf::OVERRIDE != 0 {
                        return self.modifier_error(modifier, precede, &["static", "override"]);
                    }
                    flags |= mf::STATIC;
                    last_static = modifier;
                }
                k::ACCESSOR_KEYWORD => {
                    if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, already, &["accessor"]);
                    } else if flags & mf::READONLY != 0 {
                        return self.modifier_error(modifier, together, &["accessor", "readonly"]);
                    } else if flags & mf::AMBIENT != 0 {
                        return self.modifier_error(modifier, together, &["accessor", "declare"]);
                    } else if kind != k::PROPERTY_DECLARATION {
                        return self.grammar_error_on_node(modifier, d::accessor_modifier_can_only_appear_on_a_property_declaration, &[]);
                    }
                    flags |= mf::ACCESSOR;
                }
                k::READONLY_KEYWORD => {
                    if flags & mf::READONLY != 0 {
                        return self.modifier_error(modifier, already, &["readonly"]);
                    } else if !matches!(kind, k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::INDEX_SIGNATURE | k::PARAMETER) {
                        return self.grammar_error_on_node(modifier, d::readonly_modifier_can_only_appear_on_a_property_declaration_or_index_signature, &[]);
                    } else if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, together, &["readonly", "accessor"]);
                    }
                    flags |= mf::READONLY;
                }
                k::EXPORT_KEYWORD => {
                    if self.program.options.verbatim_module_syntax {
                        self.unported("export modifiers under verbatimModuleSyntax");
                    }
                    if flags & mf::EXPORT != 0 {
                        return self.modifier_error(modifier, already, &["export"]);
                    } else if flags & mf::AMBIENT != 0 {
                        return self.modifier_error(modifier, precede, &["export", "declare"]);
                    } else if flags & mf::ABSTRACT != 0 {
                        return self.modifier_error(modifier, precede, &["export", "abstract"]);
                    } else if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, precede, &["export", "async"]);
                    } else if parent_is_class {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_class_elements_of_this_kind, &["export"]);
                    } else if kind == k::PARAMETER {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_parameter, &["export"]);
                    } else if block_scope == 4 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_using_declaration, &["export"]);
                    } else if block_scope == 6 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_an_await_using_declaration, &["export"]);
                    }
                    flags |= mf::EXPORT;
                }
                k::DEFAULT_KEYWORD => {
                    let container = if parent_kind == k::SOURCE_FILE { parent } else { self.parent(parent) };
                    if self.kind(container) == k::MODULE_DECLARATION && !self.is_ambient_module(container) {
                        return self.grammar_error_on_node(modifier, d::A_default_export_can_only_be_used_in_an_ECMAScript_style_module, &[]);
                    } else if block_scope == 4 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_using_declaration, &["default"]);
                    } else if block_scope == 6 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_an_await_using_declaration, &["default"]);
                    } else if flags & mf::EXPORT == 0 {
                        return self.modifier_error(modifier, precede, &["export", "default"]);
                    } else if export_before_decorators {
                        return self.grammar_error_on_node(first_decorator, d::Decorators_are_not_valid_here, &[]);
                    }
                    flags |= mf::DEFAULT;
                }
                k::DECLARE_KEYWORD => {
                    if flags & mf::AMBIENT != 0 {
                        return self.modifier_error(modifier, already, &["declare"]);
                    } else if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_be_used_in_an_ambient_context, &["async"]);
                    } else if flags & mf::OVERRIDE != 0 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_be_used_in_an_ambient_context, &["override"]);
                    } else if parent_is_class && kind != k::PROPERTY_DECLARATION {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_class_elements_of_this_kind, &["declare"]);
                    } else if kind == k::PARAMETER {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_parameter, &["declare"]);
                    } else if block_scope == 4 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_using_declaration, &["declare"]);
                    } else if block_scope == 6 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_an_await_using_declaration, &["declare"]);
                    } else if self.node_flags(parent) & node_flags::AMBIENT != 0 && parent_kind == k::MODULE_BLOCK {
                        return self.grammar_error_on_node(modifier, d::A_declare_modifier_cannot_be_used_in_an_already_ambient_context, &[]);
                    } else if self.is_private_identifier_class_element_declaration(node) {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_be_used_with_a_private_identifier, &["declare"]);
                    } else if flags & mf::ACCESSOR != 0 {
                        return self.modifier_error(modifier, together, &["declare", "accessor"]);
                    }
                    flags |= mf::AMBIENT;
                    last_declare = modifier;
                }
                k::ABSTRACT_KEYWORD => {
                    if flags & mf::ABSTRACT != 0 {
                        return self.modifier_error(modifier, already, &["abstract"]);
                    }
                    if kind != k::CLASS_DECLARATION && kind != k::CONSTRUCTOR_TYPE {
                        if !matches!(kind, k::METHOD_DECLARATION | k::PROPERTY_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) {
                            return self.grammar_error_on_node(modifier, d::abstract_modifier_can_only_appear_on_a_class_method_or_property_declaration, &[]);
                        }
                        if !(parent_kind == k::CLASS_DECLARATION && self.has_modifier(parent, mf::ABSTRACT)) {
                            let message = if kind == k::PROPERTY_DECLARATION {
                                d::Abstract_properties_can_only_appear_within_an_abstract_class
                            } else {
                                d::Abstract_methods_can_only_appear_within_an_abstract_class
                            };
                            return self.grammar_error_on_node(modifier, message, &[]);
                        }
                        if flags & mf::STATIC != 0 {
                            return self.modifier_error(modifier, together, &["static", "abstract"]);
                        }
                        if flags & mf::PRIVATE != 0 {
                            return self.modifier_error(modifier, together, &["private", "abstract"]);
                        }
                        if flags & mf::ASYNC != 0 && last_async.is_some() {
                            return self.modifier_error(last_async, together, &["async", "abstract"]);
                        }
                        if flags & mf::OVERRIDE != 0 {
                            return self.modifier_error(modifier, precede, &["abstract", "override"]);
                        }
                        if flags & mf::ACCESSOR != 0 {
                            return self.modifier_error(modifier, precede, &["abstract", "accessor"]);
                        }
                    }
                    let name = self.name(node);
                    if name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_be_used_with_a_private_identifier, &["abstract"]);
                    }
                    flags |= mf::ABSTRACT;
                }
                k::ASYNC_KEYWORD => {
                    if flags & mf::ASYNC != 0 {
                        return self.modifier_error(modifier, already, &["async"]);
                    } else if flags & mf::AMBIENT != 0 || self.node_flags(parent) & node_flags::AMBIENT != 0 {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_be_used_in_an_ambient_context, &["async"]);
                    } else if kind == k::PARAMETER {
                        return self.modifier_error(modifier, d::_0_modifier_cannot_appear_on_a_parameter, &["async"]);
                    }
                    if flags & mf::ABSTRACT != 0 {
                        return self.modifier_error(modifier, together, &["async", "abstract"]);
                    }
                    flags |= mf::ASYNC;
                    last_async = modifier;
                }
                k::IN_KEYWORD | k::OUT_KEYWORD => {
                    let (flag, text) = if token == k::IN_KEYWORD { (mf::IN, "in") } else { (mf::OUT, "out") };
                    if self.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
                        self.unported("variance modifiers in JSDoc");
                    }
                    let allowed = kind == k::TYPE_PARAMETER
                        && (parent.is_none()
                            || self.kind(parent) == k::INTERFACE_DECLARATION
                            || parent_is_class
                            || self.kind(parent) == k::TYPE_ALIAS_DECLARATION);
                    if !allowed {
                        return self.modifier_error(modifier, d::_0_modifier_can_only_appear_on_a_type_parameter_of_a_class_interface_or_type_alias, &[text]);
                    }
                    if flags & flag != 0 {
                        return self.modifier_error(modifier, already, &[text]);
                    }
                    if flag & mf::IN != 0 && flags & mf::OUT != 0 {
                        return self.modifier_error(modifier, precede, &["in", "out"]);
                    }
                    flags |= flag;
                }
                _ => {}
            }
        }
        let _ = ambient;
        if kind == k::CONSTRUCTOR {
            if flags & mf::STATIC != 0 {
                return self.modifier_error(last_static, d::_0_modifier_cannot_appear_on_a_constructor_declaration, &["static"]);
            }
            if flags & mf::OVERRIDE != 0 {
                return self.modifier_error(last_override, d::_0_modifier_cannot_appear_on_a_constructor_declaration, &["override"]);
            }
            if flags & mf::ASYNC != 0 {
                return self.modifier_error(last_async, d::_0_modifier_cannot_appear_on_a_constructor_declaration, &["async"]);
            }
            return false;
        } else if (kind == k::IMPORT_DECLARATION || kind == k::IMPORT_EQUALS_DECLARATION) && flags & mf::AMBIENT != 0 {
            return self.modifier_error(last_declare, d::A_0_modifier_cannot_be_used_with_an_import_declaration, &["declare"]);
        } else if kind == k::PARAMETER && flags & mf::PARAMETER_PROPERTY_MODIFIER != 0 {
            let name = self.name(node);
            if u::is_binding_pattern(self.tree(name), name.id) {
                return self.grammar_error_on_node(node, d::A_parameter_property_may_not_be_declared_using_a_binding_pattern, &[]);
            }
            if self.child(node, F::DotDotDotToken).is_some() {
                return self.grammar_error_on_node(node, d::A_parameter_property_cannot_be_declared_using_a_rest_parameter, &[]);
            }
        }
        if flags & mf::ASYNC != 0 {
            return self.check_grammar_async_modifier(node, last_async);
        }
        false
    }

    fn check_grammar_async_modifier(&mut self, node: Node, modifier: Node) -> bool {
        match self.kind(node) {
            k::METHOD_DECLARATION | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => false,
            _ => self.modifier_error(modifier, d::_0_modifier_cannot_be_used_here, &["async"]),
        }
    }
}

impl Checker<'_> {
    /// The errors inside a regular expression literal, which the parser only reads past.
    pub(crate) fn check_grammar_regular_expression_literal(&mut self, node: Node) {
        let (pos, end, bits) = {
            let data = self.tree(node).node(node.id);
            (data.pos as usize, data.end as usize, data.bits)
        };
        if self.has_parse_diagnostics(node.file) || bits & rustaco_ts_syntax::ast::bits::UNTERMINATED != 0 {
            return;
        }
        let program = self.program;
        let source = &program.files[node.file as usize];
        let jsx_variant = matches!(source.tree.script_kind, 1 | 2 | 4 | 6);
        let errors = rustaco_ts_syntax::scanner::check_regular_expression_literal(
            &source.text,
            source.tree.language_version,
            jsx_variant,
            pos,
            end,
        );
        // The last diagnostic added here, and where it is.
        let mut last: Option<(usize, usize, usize)> = None;
        for error in errors {
            let args: Vec<&[u16]> = error.arg.iter().map(Vec::as_slice).collect();
            let chain = crate::diagnostics::MessageChain::new(error.message, &args);
            let diagnostic =
                crate::diagnostics::Diagnostic::new(Some(node.file as usize), error.pos as u32, error.length as u32, chain);
            match last {
                Some((index, start, length)) if error.message.category == 3 && error.pos == start && error.length == length => {
                    // Related information of this kind names its file without holding it.
                    let mut related = diagnostic;
                    related.detached = true;
                    self.diagnostics[index].related.push(related);
                }
                Some((_, start, _)) if error.pos == start => {}
                _ => {
                    let index = self.diagnostics.len();
                    self.add_diagnostic(diagnostic);
                    last = Some((index, error.pos, error.length));
                }
            }
        }
    }
}
