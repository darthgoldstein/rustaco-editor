//! `super`, `new.target`, `import.meta`, `import()` calls and `import()` types.

use rustaco_ts_syntax::ast::bits;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::token_to_string;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn get_type_from_import_type_node(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).resolved_type {
            return t;
        }
        let t = self.resolve_import_type(node);
        self.node_links_mut(node).resolved_type = Some(t);
        t
    }

    fn resolve_import_type(&mut self, node: Node) -> TypeId {
        let argument = self.child(node, F::Argument);
        let literal = if self.kind(argument) == k::LITERAL_TYPE { self.child(argument, F::Literal) } else { Node::NONE };
        if literal.is_none() || self.kind(literal) != k::STRING_LITERAL {
            self.error(argument, d::String_literal_expected, &[]);
            self.node_links_mut(node).resolved_symbol = Some(self.unknown_symbol);
            return self.intrinsics.error;
        }
        let is_type_of = self.tree(node).node(node.id).bits & rustaco_ts_syntax::ast::bits::TYPE_OF != 0;
        let meaning = if is_type_of {
            sf::VALUE
        } else if self.node_flags(node) & rustaco_ts_syntax::ast::flags::JSDOC != 0 {
            sf::VALUE | sf::TYPE
        } else {
            sf::TYPE
        };
        let inner = self.resolve_external_module_name(node, literal, false);
        if inner == 0 {
            self.node_links_mut(node).resolved_symbol = Some(self.unknown_symbol);
            return self.intrinsics.error;
        }
        let module = self.resolve_external_module_symbol(inner, false);
        let qualifier = self.child(node, F::Qualifier);
        if qualifier.is_none() || self.node_is_missing(qualifier) {
            if self.symbol(module).flags & meaning != 0 {
                return self.resolve_import_symbol_type(node, module, meaning);
            }
            let message = if meaning == sf::VALUE {
                d::Module_0_does_not_refer_to_a_value_but_is_used_as_a_value_here
            } else {
                d::Module_0_does_not_refer_to_a_type_but_is_used_as_a_type_here_Did_you_mean_typeof_import_0
            };
            let text = self.text_u16(literal).to_vec();
            self.error(node, message, &[&text]);
            self.node_links_mut(node).resolved_symbol = Some(self.unknown_symbol);
            return self.intrinsics.error;
        }
        let mut names = Vec::new();
        let mut current = qualifier;
        while self.kind(current) == k::QUALIFIED_NAME {
            names.push(self.child(current, F::Right));
            current = self.child(current, F::Left);
        }
        names.push(current);
        let mut namespace = module;
        while let Some(current) = names.pop() {
            let wanted = if names.is_empty() { meaning } else { sf::NAMESPACE };
            let resolved = self.resolve_symbol(namespace);
            let merged = self.get_merged_symbol(resolved);
            let name = self.text(current);
            let from_variable = if is_type_of {
                let t = self.get_type_of_symbol(merged);
                self.get_property_of_type(t, name)
            } else {
                0
            };
            let from_module = if is_type_of {
                0
            } else {
                let exports = self.get_exports_of_symbol(merged);
                self.get_symbol(exports, name, wanted)
            };
            let next = if from_module != 0 { from_module } else { from_variable };
            if next == 0 {
                let namespace_name = self.get_fully_qualified_name(namespace);
                let declaration_name = self.declaration_name_to_string(current);
                self.error(current, d::Namespace_0_has_no_exported_member_1, &[&namespace_name, &declaration_name]);
                return self.intrinsics.error;
            }
            self.node_links_mut(current).resolved_symbol = Some(next);
            let parent = self.parent(current);
            self.node_links_mut(parent).resolved_symbol = Some(next);
            namespace = next;
        }
        self.resolve_import_symbol_type(node, namespace, meaning)
    }

    fn resolve_import_symbol_type(&mut self, node: Node, symbol: SymbolId, meaning: u32) -> TypeId {
        let resolved = self.resolve_symbol(symbol);
        self.node_links_mut(node).resolved_symbol = Some(resolved);
        if meaning == sf::VALUE {
            let t = self.get_type_of_symbol(symbol);
            self.get_instantiation_expression_type(t, node)
        } else {
            self.get_type_reference_type(node, resolved)
        }
    }

    pub(crate) fn check_import_type(&mut self, node: Node) {
        let argument = self.child(node, F::Argument);
        self.check_source_element(argument);
        let attributes = self.child(node, F::Attributes);
        if attributes.is_some() {
            self.resolution_mode_override(attributes, true);
        }
        self.check_type_reference_or_import(node);
    }

    pub(crate) fn check_import_call_expression(&mut self, node: Node) -> TypeId {
        self.check_grammar_import_call(node);
        let arguments = self.elements(node, F::Arguments);
        let any = self.intrinsics.any;
        if arguments.is_empty() {
            return self.create_promise_return_type(node, any);
        }
        let specifier = arguments[0];
        let specifier_type = self.check_expression_cached(specifier, 0);
        let options_type = arguments.get(1).map(|&a| self.check_expression_cached(a, 0));
        for &argument in arguments.iter().skip(2) {
            self.check_expression_cached(argument, 0);
        }
        let string = self.intrinsics.string;
        if self.flags(specifier_type) & (tf::UNDEFINED | tf::NULL) != 0 || !self.is_type_assignable_to(specifier_type, string) {
            let text = self.type_to_string(specifier_type);
            self.error(specifier, d::Dynamic_import_s_specifier_must_be_of_type_string_but_here_has_type_0, &[&text]);
        }
        if let Some(options_type) = options_type {
            let options = self.get_global_type("ImportCallOptions", 0, true);
            if options != self.intrinsics.empty_object {
                let undefined = self.intrinsics.undefined;
                let target = self.get_union_type(&[options, undefined]);
                self.check_type_assignable_to(options_type, target, arguments[1], None);
            }
        }
        let module = self.resolve_external_module_name(node, specifier, false);
        if module != 0 {
            let symbol = self.resolve_es_module_symbol(module, specifier, true, false);
            if symbol != 0 {
                if self.program.options.allow_synthetic_default_imports() {
                    let file = self.get_declaration_of_kind(module, k::SOURCE_FILE);
                    let export_equals = self.atom("export=");
                    let exports = self.symbol(module).exports;
                    if file.is_none() || self.program.files[file.file as usize].tree.is_declaration_file
                        || exports != 0 && self.table_get(exports, export_equals) != 0
                    {
                        self.unported("synthetic default of a dynamic import");
                    }
                }
                let t = self.get_type_of_symbol(symbol);
                return self.create_promise_return_type(node, t);
            }
        }
        self.create_promise_return_type(node, any)
    }

    fn check_grammar_import_call(&mut self, node: Node) -> bool {
        let module_kind = self.program.options.emit_module_kind();
        if self.program.options.verbatim_module_syntax && module_kind == 1 {
            self.unported("verbatimModuleSyntax dynamic imports");
        }
        let expression = self.expression(node);
        if self.kind(expression) == k::META_PROPERTY {
            if module_kind != 99 && module_kind != 200 {
                return self.grammar_error_on_node(node, d::Deferred_imports_are_only_supported_when_the_module_flag_is_set_to_esnext_or_preserve, &[]);
            }
        } else if module_kind == 5 {
            return self.grammar_error_on_node(node, d::Dynamic_imports_are_only_supported_when_the_module_flag_is_set_to_es2020_es2022_esnext_commonjs_amd_system_umd_node16_node18_node20_or_nodenext, &[]);
        }
        if self.has_list(node, F::TypeArguments) {
            return self.grammar_error_on_node(node, d::This_use_of_import_is_invalid_import_calls_can_be_written_but_they_must_have_parentheses_and_cannot_have_type_arguments, &[]);
        }
        let arguments = self.elements(node, F::Arguments);
        if !(100..=199).contains(&module_kind) && module_kind != 99 && module_kind != 200 {
            self.check_grammar_for_disallowed_trailing_comma(node, F::Arguments, d::Trailing_comma_not_allowed);
            if arguments.len() > 1 {
                return self.grammar_error_on_node(arguments[1], d::Dynamic_imports_only_support_a_second_argument_when_the_module_option_is_set_to_esnext_node16_node18_node20_nodenext_or_preserve, &[]);
            }
        }
        if arguments.is_empty() || arguments.len() > 2 {
            return self.grammar_error_on_node(node, d::Dynamic_imports_can_only_accept_a_module_specifier_and_an_optional_set_of_attributes_as_arguments, &[]);
        }
        if let Some(&spread) = arguments.iter().find(|&&a| self.kind(a) == k::SPREAD_ELEMENT) {
            return self.grammar_error_on_node(spread, d::Argument_of_dynamic_import_cannot_be_spread_element, &[]);
        }
        false
    }

    pub(crate) fn check_meta_property(&mut self, node: Node) -> TypeId {
        let keyword = self.tree(node).node(node.id).aux as u16;
        let name = self.name(node);
        let text = self.text_u16(name).to_vec();
        let is = |s: &str| text.iter().copied().eq(s.encode_utf16());
        let parent = self.parent(node);
        let callee = self.kind(parent) == k::CALL_EXPRESSION && self.expression(parent) == node;
        let keyword_text: Vec<u16> = token_to_string(keyword).encode_utf16().collect();
        // `checkGrammarMetaProperty`.
        if keyword == k::NEW_KEYWORD {
            if !is("target") {
                let meant: Vec<u16> = "target".encode_utf16().collect();
                self.grammar_error_on_node(name, d::_0_is_not_a_valid_meta_property_for_keyword_1_Did_you_mean_2, &[&text, &keyword_text, &meant]);
            }
        } else if !is("meta") {
            if is("defer") {
                if !callee {
                    let end = self.tree(node).node(node.id).end as usize;
                    let paren: Vec<u16> = vec![u16::from(b'(')];
                    self.grammar_error_at_with(node, end, 0, d::_0_expected, &[&paren]);
                }
            } else if callee {
                self.grammar_error_on_node(name, d::_0_is_not_a_valid_meta_property_for_keyword_import_Did_you_mean_meta_or_defer, &[&text]);
            } else {
                let meant: Vec<u16> = "meta".encode_utf16().collect();
                self.grammar_error_on_node(name, d::_0_is_not_a_valid_meta_property_for_keyword_1_Did_you_mean_2, &[&text, &keyword_text, &meant]);
            }
        }
        if keyword == k::NEW_KEYWORD {
            let container = u::this_container(self.tree(node), node.id, false, false);
            let container = self.at(node, container);
            let target = match self.kind(container) {
                k::CONSTRUCTOR => self.parent(container),
                k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => container,
                _ => {
                    let text: Vec<u16> = "new.target".encode_utf16().collect();
                    self.error(node, d::Meta_property_0_is_only_allowed_in_the_body_of_a_function_declaration_function_expression_or_constructor, &[&text]);
                    return self.intrinsics.error;
                }
            };
            let symbol = self.get_symbol_of_declaration(target);
            return self.get_type_of_symbol(symbol);
        }
        if is("defer") {
            return self.intrinsics.error;
        }
        let module_kind = self.program.options.emit_module_kind();
        if (100..=199).contains(&module_kind) {
            self.unported("import.meta under node module resolution");
        } else if module_kind < 6 && module_kind != 4 {
            self.error(node, d::The_import_meta_meta_property_is_only_allowed_when_the_module_option_is_es2020_es2022_esnext_system_node16_node18_node20_or_nodenext, &[]);
        }
        if is("meta") {
            self.get_global_type("ImportMeta", 0, true)
        } else {
            self.intrinsics.error
        }
    }

    /// The class member or object literal method that `super` refers from.
    fn super_container(&self, mut node: Node, stop_on_functions: bool) -> Node {
        loop {
            node = self.parent(node);
            if node.is_none() {
                return node;
            }
            match self.kind(node) {
                k::COMPUTED_PROPERTY_NAME => node = self.parent(node),
                k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION if !stop_on_functions => {}
                k::FUNCTION_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::PROPERTY_DECLARATION
                | k::PROPERTY_SIGNATURE
                | k::METHOD_DECLARATION
                | k::METHOD_SIGNATURE
                | k::CONSTRUCTOR
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::CLASS_STATIC_BLOCK_DECLARATION => return node,
                k::DECORATOR => {
                    let parent = self.parent(node);
                    let element = |c: &Checker, n: Node| {
                        matches!(c.kind(n), k::CONSTRUCTOR | k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::INDEX_SIGNATURE | k::CLASS_STATIC_BLOCK_DECLARATION | k::SEMICOLON_CLASS_ELEMENT)
                    };
                    if self.kind(parent) == k::PARAMETER && element(self, self.parent(parent)) {
                        node = self.parent(parent);
                    } else if element(self, parent) {
                        node = parent;
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn check_super_expression(&mut self, node: Node) -> TypeId {
        let parent = self.parent(node);
        let is_call = self.kind(parent) == k::CALL_EXPRESSION && self.expression(parent) == node;
        let immediate = self.super_container(node, true);
        let mut container = immediate;
        if !is_call {
            while container.is_some() && self.kind(container) == k::ARROW_FUNCTION {
                container = self.super_container(container, true);
            }
        }
        let legal = container.is_some() && {
            let kind = self.kind(container);
            let owner = self.parent(container);
            if is_call {
                kind == k::CONSTRUCTOR
            } else if owner.is_some() && (self.is_class_like(owner) || self.kind(owner) == k::OBJECT_LITERAL_EXPRESSION) {
                let shared = matches!(kind, k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION);
                if self.has_modifier(container, mf::STATIC) || kind == k::CLASS_STATIC_BLOCK_DECLARATION {
                    shared || kind == k::CLASS_STATIC_BLOCK_DECLARATION
                } else {
                    shared || matches!(kind, k::PROPERTY_SIGNATURE | k::CONSTRUCTOR)
                }
            } else {
                false
            }
        };
        if !legal {
            let mut current = node;
            while current.is_some() && current != container && self.kind(current) != k::COMPUTED_PROPERTY_NAME {
                current = self.parent(current);
            }
            let owner = if container.is_some() { self.parent(container) } else { Node::NONE };
            let message = if current.is_some() && self.kind(current) == k::COMPUTED_PROPERTY_NAME {
                d::super_cannot_be_referenced_in_a_computed_property_name
            } else if is_call {
                d::Super_calls_are_not_permitted_outside_constructors_or_in_nested_functions_inside_constructors
            } else if owner.is_none() || !(self.is_class_like(owner) || self.kind(owner) == k::OBJECT_LITERAL_EXPRESSION) {
                d::super_can_only_be_referenced_in_members_of_derived_classes_or_object_literal_expressions
            } else {
                d::super_property_access_is_permitted_only_in_a_constructor_member_function_or_member_accessor_of_a_derived_class
            };
            self.error(node, message, &[]);
            return self.intrinsics.error;
        }
        if !is_call && self.kind(immediate) == k::CONSTRUCTOR {
            self.check_super_access_after_super_call(node, container);
        }
        let is_static = self.has_modifier(container, mf::STATIC) || self.kind(container) == k::CLASS_STATIC_BLOCK_DECLARATION;
        let class = self.parent(container);
        if self.kind(class) == k::OBJECT_LITERAL_EXPRESSION {
            if self.program.options.emit_script_target() < 2 {
                self.error(node, d::super_is_only_allowed_in_members_of_object_literal_expressions_when_option_target_is_ES2015_or_higher, &[]);
                return self.intrinsics.error;
            }
            return self.intrinsics.any;
        }
        let extends = self.elements(class, F::HeritageClauses).iter().any(|&clause| {
            self.tree(clause).node(clause.id).aux == u32::from(k::EXTENDS_KEYWORD) && !self.elements(clause, F::Types).is_empty()
        });
        if !extends {
            self.error(node, d::super_can_only_be_referenced_in_a_derived_class, &[]);
            return self.intrinsics.error;
        }
        if self.class_declaration_extends_null(class) {
            return if is_call { self.intrinsics.error } else { self.intrinsics.null_widening };
        }
        let symbol = self.get_symbol_of_declaration(class);
        let class_type = self.get_declared_type_of_symbol(symbol);
        let Some(&base) = self.get_base_types(class_type).first() else {
            return self.intrinsics.error;
        };
        if self.kind(container) == k::CONSTRUCTOR {
            let mut current = node;
            while current.is_some() && !u::is_function_like_declaration_kind(self.kind(current)) {
                if self.kind(current) == k::PARAMETER && self.parent(current) == container {
                    self.error(node, d::super_cannot_be_referenced_in_constructor_arguments, &[]);
                    return self.intrinsics.error;
                }
                current = self.parent(current);
            }
        }
        if is_static || is_call {
            self.get_base_constructor_type_of_class(class_type)
        } else {
            let this = self.object(class_type).this_type;
            self.get_type_with_this_argument(base, this, false)
        }
    }

    /// `getResolutionModeOverride`: the `resolution-mode` a type import asks for.
    pub(crate) fn resolution_mode_override(&mut self, attributes: Node, report: bool) -> Option<u32> {
        let with = self.tree(attributes).node(attributes.id).aux == u32::from(k::WITH_KEYWORD);
        let elements = self.elements(attributes, F::Elements);
        if elements.len() != 1 {
            if report {
                let message = if with {
                    d::Type_import_attributes_should_have_exactly_one_key_resolution_mode_with_value_import_or_require
                } else {
                    d::Type_import_assertions_should_have_exactly_one_key_resolution_mode_with_value_import_or_require
                };
                self.grammar_error_on_node(attributes, message, &[]);
            }
            return None;
        }
        let name = self.name(elements[0]);
        if self.kind(name) != k::STRING_LITERAL {
            return None;
        }
        if !self.text_u16(name).iter().copied().eq("resolution-mode".encode_utf16()) {
            if report {
                let message = if with {
                    d::resolution_mode_is_the_only_valid_key_for_type_import_attributes
                } else {
                    d::resolution_mode_is_the_only_valid_key_for_type_import_assertions
                };
                self.grammar_error_on_node(name, message, &[]);
            }
            return None;
        }
        let value = self.child(elements[0], F::Value);
        if !matches!(self.kind(value), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            return None;
        }
        let text = String::from_utf16_lossy(self.text_u16(value));
        match text.as_str() {
            "import" => Some(99),
            "require" => Some(1),
            _ => {
                if report {
                    self.grammar_error_on_node(value, d::resolution_mode_should_be_either_require_or_import, &[]);
                }
                None
            }
        }
    }

    fn type_of_import_attributes(&mut self, attributes: Node) -> TypeId {
        if let Some(t) = self.node_links(attributes).resolved_type {
            return t;
        }
        let name = self.atom("__importAttributes");
        let symbol = self.create_symbol(sf::OBJECT_LITERAL, name);
        let members = self.create_symbol_table();
        for attribute in self.elements(attributes, F::Elements) {
            let written = self.name(attribute);
            let name = self.text(written);
            let member = self.create_symbol(sf::PROPERTY, name);
            self.sym(member).parent = symbol;
            let value = self.child(attribute, F::Value);
            let t = self.check_expression_cached(value, 0);
            let t = self.get_regular_type_of_literal_type(t);
            let links = self.links_mut(member);
            links.type_ = Some(t);
            links.target = member;
            self.table_set(members, name, member);
        }
        let t = self.create_anonymous_type(symbol, members, empty_list(), empty_list(), empty_list());
        self.ty_mut(t).object_flags |= of::OBJECT_LITERAL | of::NON_INFERRABLE_TYPE;
        self.node_links_mut(attributes).resolved_type = Some(t);
        t
    }

    pub(crate) fn check_import_attributes(&mut self, declaration: Node) {
        let attributes = self.child(declaration, F::Attributes);
        if attributes.is_none() {
            return;
        }
        let global = self.get_global_type("ImportAttributes", 0, true);
        if global != self.intrinsics.empty_object {
            let source = self.type_of_import_attributes(attributes);
            let undefined = self.intrinsics.undefined;
            let target = self.get_union_type(&[global, undefined]);
            self.check_type_assignable_to(source, target, attributes, None);
        }
        // Whether the whole import or export is only of types.
        let type_only = match self.kind(declaration) {
            k::EXPORT_DECLARATION => self.tree(declaration).node(declaration.id).bits & bits::TYPE_ONLY != 0,
            k::IMPORT_DECLARATION => {
                let clause = self.child(declaration, F::ImportClause);
                clause.is_some() && self.tree(clause).node(clause.id).bits & bits::TYPE_ONLY != 0
            }
            _ => false,
        };
        let mode = self.resolution_mode_override(attributes, type_only);
        let with = self.tree(attributes).node(attributes.id).aux == u32::from(k::WITH_KEYWORD);
        if type_only && mode.is_some() {
            return;
        }
        let module_kind = self.program.options.emit_module_kind();
        if !((101..=199).contains(&module_kind) || module_kind == 200 || module_kind == 99) {
            let message = if with {
                d::Import_attributes_are_only_supported_when_the_module_option_is_set_to_esnext_node18_node20_nodenext_or_preserve
            } else {
                d::Import_assertions_are_only_supported_when_the_module_option_is_set_to_esnext_node18_node20_nodenext_or_preserve
            };
            self.grammar_error_on_node(attributes, message, &[]);
            return;
        }
        if (101..=199).contains(&module_kind) {
            self.unported("import attributes under node module resolution");
        }
        if type_only {
            let message = if with {
                d::Import_attributes_cannot_be_used_with_type_only_imports_or_exports
            } else {
                d::Import_assertions_cannot_be_used_with_type_only_imports_or_exports
            };
            self.grammar_error_on_node(attributes, message, &[]);
        } else if mode.is_some() {
            self.grammar_error_on_node(attributes, d::resolution_mode_can_only_be_set_for_type_only_imports, &[]);
        }
    }
}
