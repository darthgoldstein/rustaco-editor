//! Suggestion diagnostics: what the checker suggests while it checks, and what the language
//! service's `computeSuggestionDiagnostics` adds. The editor fades or strikes these through.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::diagnostics::Diagnostic;
use crate::generated::flags::{modifier_flags as mf, signature_flags as sig_flags, symbol_flags as sf};

const SUGGESTION: u32 = 2;

impl<'p> Checker<'p> {
    pub(crate) fn add_suggestion(&mut self, mut diagnostic: Diagnostic) {
        diagnostic.message.category = SUGGESTION;
        self.suggestion_diagnostics.push(diagnostic);
    }

    pub(crate) fn suggestion(&mut self, location: Node, message: Message, args: &[&[u16]]) {
        let diagnostic = self.diagnostic_for_node(location, message, args);
        self.add_suggestion(diagnostic);
    }

    pub(crate) fn is_deprecated_declaration(&self, declaration: Node) -> bool {
        self.combined_node_flags(declaration) & node_flags::DEPRECATED != 0
    }

    pub(crate) fn is_deprecated_symbol(&mut self, symbol: SymbolId) -> bool {
        let parent = self.get_parent_of_symbol(symbol);
        let declarations = self.symbol(symbol).declarations.clone();
        if parent != 0 && declarations.len() > 1 {
            return if self.symbol(parent).flags & sf::INTERFACE != 0 {
                declarations.iter().any(|&d| self.is_deprecated_declaration(d))
            } else {
                declarations.iter().all(|&d| self.is_deprecated_declaration(d))
            };
        }
        let value = self.symbol(symbol).value_declaration;
        value.is_some() && self.is_deprecated_declaration(value)
            || !declarations.is_empty() && declarations.iter().all(|&d| self.is_deprecated_declaration(d))
    }

    fn js_doc_deprecated_tag(&self, declarations: &[Node]) -> Node {
        for &declaration in declarations {
            let tags = u::js_doc_tags(self.tree(declaration), declaration.id);
            if let Some(&tag) = tags.iter().find(|&&t| self.tree(declaration).kind(t) == k::JS_DOC_DEPRECATED_TAG) {
                return self.at(declaration, tag);
            }
        }
        Node::NONE
    }

    fn add_deprecated(&mut self, declarations: &[Node], mut diagnostic: Diagnostic) {
        let tag = self.js_doc_deprecated_tag(declarations);
        if tag.is_some() {
            let related = self.diagnostic_for_node(tag, d::The_declaration_was_marked_as_deprecated_here, &[]);
            diagnostic.related.push(related);
        }
        self.suggestion_diagnostics.push(diagnostic);
    }

    pub(crate) fn add_deprecated_suggestion(&mut self, location: Node, declarations: &[Node], entity: &[u16]) {
        let diagnostic = self.diagnostic_for_node(location, d::_0_is_deprecated, &[entity]);
        self.add_deprecated(declarations, diagnostic);
    }

    /// `checkDeprecatedSignature`: a call of an overload marked `@deprecated`.
    pub(crate) fn check_deprecated_signature(&mut self, signature: SignatureId, node: Node) {
        if self.signatures[signature as usize].flags & sig_flags::IS_SIGNATURE_CANDIDATE_FOR_OVERLOAD_FAILURE != 0 {
            return;
        }
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_none() || self.node_flags(declaration) & node_flags::DEPRECATED == 0 {
            return;
        }
        let location = self.deprecated_suggestion_node(node);
        let invoked = self.invoked_expression(node);
        let name = self.property_access_or_identifier_to_string(invoked);
        let text = self.signature_to_string(signature, false);
        let diagnostic = match name {
            Some(name) if !name.is_empty() => {
                self.diagnostic_for_node(location, d::The_signature_0_of_1_is_deprecated, &[&text, &name])
            }
            _ => self.diagnostic_for_node(location, d::_0_is_deprecated, &[&text]),
        };
        self.add_deprecated(&[declaration], diagnostic);
    }

    fn invoked_expression(&self, node: Node) -> Node {
        match self.kind(node) {
            k::TAGGED_TEMPLATE_EXPRESSION => self.child(node, F::Tag),
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => self.child(node, F::TagName),
            k::BINARY_EXPRESSION => self.child(node, F::Right),
            _ => self.expression(node),
        }
    }

    fn property_access_or_identifier_to_string(&mut self, node: Node) -> Option<Vec<u16>> {
        match self.kind(node) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                let expression = self.expression(node);
                let mut base = self.property_access_or_identifier_to_string(expression)?;
                base.push(u16::from(b'.'));
                let name = self.name(node);
                base.extend(self.entity_name_to_string(name));
                Some(base)
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let expression = self.expression(node);
                let mut base = self.property_access_or_identifier_to_string(expression)?;
                let argument = self.child(node, F::ArgumentExpression);
                if !matches!(
                    self.kind(argument),
                    k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::PRIVATE_IDENTIFIER | k::COMPUTED_PROPERTY_NAME
                ) {
                    return None;
                }
                base.push(u16::from(b'.'));
                base.extend(self.text_u16(argument).to_vec());
                Some(base)
            }
            k::IDENTIFIER => Some(self.text_u16(node).to_vec()),
            k::JSX_NAMESPACED_NAME => Some(self.text_of_node(node).to_vec()),
            _ => None,
        }
    }

    pub(crate) fn deprecated_suggestion_node(&self, node: Node) -> Node {
        let node = self.skip_parentheses(node);
        match self.kind(node) {
            k::CALL_EXPRESSION | k::DECORATOR | k::NEW_EXPRESSION => self.deprecated_suggestion_node(self.expression(node)),
            k::TAGGED_TEMPLATE_EXPRESSION => self.deprecated_suggestion_node(self.child(node, F::Tag)),
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => self.deprecated_suggestion_node(self.child(node, F::TagName)),
            k::ELEMENT_ACCESS_EXPRESSION => self.child(node, F::ArgumentExpression),
            k::PROPERTY_ACCESS_EXPRESSION => self.name(node),
            k::TYPE_REFERENCE => {
                let name = self.child(node, F::TypeName);
                if self.kind(name) == k::QUALIFIED_NAME {
                    self.child(name, F::Right)
                } else {
                    node
                }
            }
            _ => node,
        }
    }

    /// Whether a mention of a function that does not call it counts as using it.
    pub(crate) fn is_uncalled_function_reference(&mut self, node: Node, symbol: SymbolId) -> bool {
        if self.symbol(symbol).flags & (sf::FUNCTION | sf::METHOD) == 0 {
            return true;
        }
        let mut parent = self.parent(node);
        while parent.is_some() && self.is_access(parent) {
            parent = self.parent(parent);
        }
        let parent = if parent.is_some() { parent } else { self.parent(node) };
        let call_like = match self.kind(parent) {
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION | k::DECORATOR | k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => true,
            k::BINARY_EXPRESSION => self.operator(parent) == k::INSTANCE_OF_KEYWORD,
            _ => false,
        };
        if call_like {
            return matches!(self.kind(parent), k::CALL_EXPRESSION | k::NEW_EXPRESSION)
                && self.kind(node) == k::IDENTIFIER
                && {
                    let arguments = self.elements(parent, F::Arguments);
                    arguments.iter().any(|&a| self.is_matching_reference(node, a))
                };
        }
        let declarations = self.symbol(symbol).declarations.clone();
        declarations.iter().all(|&d| !self.is_function_like(d) || self.is_deprecated_declaration(d))
    }

    /// `resolveAliasWithDeprecationCheck`: the target of an alias, reporting a deprecated step on the way.
    pub(crate) fn resolve_alias_with_deprecation_check(&mut self, symbol: SymbolId, location: Node) -> SymbolId {
        if self.symbol(symbol).flags & sf::ALIAS == 0
            || self.is_deprecated_symbol(symbol)
            || self.get_declaration_of_alias_symbol(symbol).is_none()
        {
            return symbol;
        }
        let target = self.resolve_alias(symbol);
        if target == self.unknown_symbol {
            return target;
        }
        let mut current = symbol;
        while self.symbol(current).flags & sf::ALIAS != 0 {
            let next = self.get_immediate_aliased_symbol(current);
            if next == 0 || next == target {
                break;
            }
            if !self.symbol(next).declarations.is_empty() {
                if self.is_deprecated_symbol(next) {
                    let declarations = self.symbol(next).declarations.clone();
                    let escaped = self.atoms.get(self.symbol(next).name).to_vec();
                    self.add_deprecated_suggestion(location, &declarations, &escaped);
                    break;
                } else if current == target {
                    break;
                }
            }
            current = next;
        }
        target
    }

    /// The suggestion for a mention of something marked `@deprecated`, under the name written.
    pub(crate) fn check_deprecated_mention(&mut self, symbol: SymbolId, node: Node, at: Node, name: &[u16]) {
        if self.is_deprecated_symbol(symbol) && self.is_uncalled_function_reference(node, symbol) {
            let declarations = self.symbol(symbol).declarations.clone();
            if !declarations.is_empty() {
                self.add_deprecated_suggestion(at, &declarations, name);
            }
        }
    }

    /// `languageService.getSuggestionDiagnostics`.
    pub fn suggestion_diagnostics_of(&mut self, file: usize) -> Vec<Diagnostic> {
        let program = self.program;
        let tree = &program.files[file].tree;
        let options = &program.options;
        if options.skip_lib_check && tree.is_declaration_file || options.skip_default_lib_check && tree.has_no_default_lib {
            return Vec::new();
        }
        self.semantic_diagnostics(file);
        let mut result = Vec::new();
        let id = file as u32;
        let root = self.source_file_node(id);
        let is_js = tree.script_kind == 1 || tree.script_kind == 2;
        self.visit_for_suggestions(root, is_js, &mut result);
        if options.allow_synthetic_default_imports() {
            self.suggest_default_imports(root, &mut result);
        }
        result.extend(program.files[file].bound.bind_suggestion_diagnostics.iter().map(|d| super::check::from_syntax(file, d)));

        // `checker.getSuggestionDiagnostics`.
        let names: Vec<&str> = program.files.iter().map(|f| f.file_name.as_str()).collect();
        let own: Vec<Diagnostic> = self.suggestion_diagnostics.iter().filter(|d| d.file == Some(file)).cloned().collect();
        result.extend(crate::diagnostics::sort_and_deduplicate(own, &names));
        for unused in self.unused_identifiers(id) {
            if !self.contains_parse_error(unused.containing) && !self.unused_is_error(&unused) {
                let mut diagnostic = unused.diagnostic;
                diagnostic.message.category = SUGGESTION;
                result.push(diagnostic);
            }
        }
        result.sort_by_key(|d| d.start);
        result
    }

    fn service_diagnostic(&mut self, node: Node, message: Message, out: &mut Vec<Diagnostic>) {
        let diagnostic = self.diagnostic_for_node(node, message, &[]);
        out.push(diagnostic);
    }

    fn visit_for_suggestions(&mut self, node: Node, is_js: bool, out: &mut Vec<Diagnostic>) {
        if !is_js {
            if self.kind(node) == k::VARIABLE_STATEMENT && self.kind(self.parent(node)) == k::SOURCE_FILE {
                let list = self.child(node, F::DeclarationList);
                let declarations = self.elements(list, F::Declarations);
                if self.node_flags(list) & node_flags::CONST != 0 && declarations.len() == 1 {
                    let initializer = self.initializer(declarations[0]);
                    if initializer.is_some() && self.is_require_call(initializer, true) {
                        self.service_diagnostic(initializer, d::require_call_may_be_converted_to_an_import, out);
                    }
                }
            }
            let comments = self.tree(node).js_doc(node.id).to_vec();
            for comment in comments {
                let comment = self.at(node, comment);
                for tag in self.elements(comment, F::Tags) {
                    if self.kind(tag) == k::JS_DOC_TYPEDEF_TAG {
                        self.service_diagnostic(tag, d::JSDoc_typedef_may_be_converted_to_TypeScript_type, out);
                    }
                }
            }
            if self.parameter_should_get_type_from_js_doc(node) {
                let name = self.name(node);
                let at = if name.is_some() { name } else { node };
                self.service_diagnostic(at, d::JSDoc_types_may_be_moved_to_TypeScript_types, out);
            }
        }
        if matches!(self.kind(node), k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            && self.is_convertible_to_async(node)
            && !self.nested_convertible_functions.contains(&node)
        {
            let parent = self.parent(node);
            let mut at = node;
            if self.name(node).is_none() && self.kind(parent) == k::VARIABLE_DECLARATION {
                let name = self.name(parent);
                if self.kind(name) == k::IDENTIFIER {
                    at = name;
                }
            }
            self.service_diagnostic(at, d::This_may_be_converted_to_an_async_function, out);
        }
        for child in self.children(node) {
            self.visit_for_suggestions(child, is_js, out);
        }
    }

    fn children(&self, node: Node) -> Vec<Node> {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |id| {
            children.push(Node { file: node.file, id });
            false
        });
        children
    }

    fn parameter_should_get_type_from_js_doc(&mut self, node: Node) -> bool {
        let kind = self.kind(node);
        let declaration_with_type = self.is_function_like_declaration(node)
            || matches!(kind, k::VARIABLE_DECLARATION | k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION);
        declaration_with_type && self.has_usable_js_doc(node)
    }

    fn has_usable_js_doc(&mut self, node: Node) -> bool {
        if self.is_function_like_declaration(node) {
            if self.parameters_of(node).iter().any(|&p| self.has_usable_js_doc(p)) {
                return true;
            }
            return self.type_node(node).is_none() && self.has_js_doc_return_type(node);
        }
        if self.type_node(node).is_some() {
            return false;
        }
        let tags = u::js_doc_tags(self.tree(node), node.id);
        let tree = self.tree(node);
        let typed = |t: u32| tree.child(t, F::TypeExpression) != 0 && tree.child(tree.child(t, F::TypeExpression), F::Type) != 0;
        match tags.iter().copied().find(|&t| tree.kind(t) == k::JS_DOC_TYPE_TAG) {
            Some(tag) => typed(tag),
            None => self.kind(node) == k::PARAMETER && tags.iter().any(|&t| tree.kind(t) == k::JS_DOC_PARAMETER_TAG && typed(t)),
        }
    }

    fn has_js_doc_return_type(&mut self, node: Node) -> bool {
        let tree = self.tree(node);
        let tags = u::js_doc_tags(tree, node.id);
        let type_of = |t: u32| {
            let expression = tree.child(t, F::TypeExpression);
            if expression == 0 {
                0
            } else {
                tree.child(expression, F::Type)
            }
        };
        if let Some(tag) = tags.iter().copied().find(|&t| tree.kind(t) == k::JS_DOC_RETURN_TAG) {
            if type_of(tag) != 0 {
                return true;
            }
        }
        let Some(tag) = tags.iter().copied().find(|&t| tree.kind(t) == k::JS_DOC_TYPE_TAG) else {
            return false;
        };
        let written = type_of(tag);
        if written == 0 {
            return false;
        }
        match tree.kind(written) {
            k::TYPE_LITERAL => tree
                .elements(written, F::Members)
                .iter()
                .copied()
                .find(|&m| tree.kind(m) == k::CALL_SIGNATURE)
                .is_some_and(|m| tree.child(m, F::Type) != 0),
            k::FUNCTION_TYPE | k::JS_DOC_FUNCTION_TYPE => tree.child(written, F::Type) != 0,
            _ => false,
        }
    }

    fn is_convertible_to_async(&mut self, node: Node) -> bool {
        let body = self.child(node, F::Body);
        if self.has_modifier(node, mf::ASYNC) || body.is_none() || self.kind(body) != k::BLOCK {
            return false;
        }
        if !self.returns_promise_handler(body) {
            return false;
        }
        let signature = self.get_signature_from_declaration(node);
        let return_type = self.get_return_type_of_signature(signature);
        self.get_promised_type_of_promise(return_type, Node::NONE).is_some()
    }

    fn returns_promise_handler(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::RETURN_STATEMENT => {
                let expression = self.expression(node);
                expression.is_some() && self.is_fixable_promise_handler(expression)
            }
            k::CASE_BLOCK
            | k::BLOCK
            | k::IF_STATEMENT
            | k::DO_STATEMENT
            | k::WHILE_STATEMENT
            | k::FOR_STATEMENT
            | k::FOR_IN_STATEMENT
            | k::FOR_OF_STATEMENT
            | k::WITH_STATEMENT
            | k::SWITCH_STATEMENT
            | k::CASE_CLAUSE
            | k::DEFAULT_CLAUSE
            | k::LABELED_STATEMENT
            | k::TRY_STATEMENT
            | k::CATCH_CLAUSE => self.children(node).into_iter().any(|c| self.returns_promise_handler(c)),
            _ => false,
        }
    }

    /// The name of the method of a call of `then`, `catch` or `finally`.
    fn promise_handler_name(&self, node: Node) -> Option<String> {
        if self.kind(node) != k::CALL_EXPRESSION {
            return None;
        }
        let expression = self.expression(node);
        if self.kind(expression) != k::PROPERTY_ACCESS_EXPRESSION {
            return None;
        }
        let name = String::from_utf16_lossy(self.text_u16(self.name(expression)));
        matches!(name.as_str(), "then" | "catch" | "finally").then_some(name)
    }

    fn has_supported_promise_arguments(&mut self, node: Node) -> bool {
        let expression = self.expression(node);
        let name = String::from_utf16_lossy(self.text_u16(self.name(expression)));
        let maximum = match name.as_str() {
            "then" => 2,
            "catch" | "finally" => 1,
            _ => 0,
        };
        let arguments = self.elements(node, F::Arguments);
        if arguments.len() != maximum {
            return arguments.len() < maximum;
        }
        maximum == 1
            || arguments.iter().any(|&a| {
                self.kind(a) == k::NULL_KEYWORD
                    || self.kind(a) == k::IDENTIFIER && String::from_utf16_lossy(self.text_u16(a)) == "undefined"
            })
    }

    fn is_fixable_promise_handler(&mut self, node: Node) -> bool {
        if self.promise_handler_name(node).is_none() || !self.has_supported_promise_arguments(node) {
            return false;
        }
        for argument in self.elements(node, F::Arguments) {
            if !self.is_fixable_promise_argument(argument) {
                return false;
            }
        }
        let mut current = self.expression(self.expression(node));
        while self.promise_handler_name(current).is_some() || self.kind(current) == k::PROPERTY_ACCESS_EXPRESSION {
            if self.kind(current) == k::CALL_EXPRESSION {
                if !self.has_supported_promise_arguments(current) {
                    return false;
                }
                for argument in self.elements(current, F::Arguments) {
                    if !self.is_fixable_promise_argument(argument) {
                        return false;
                    }
                }
                current = self.expression(self.expression(current));
            } else {
                current = self.expression(current);
            }
        }
        true
    }

    fn is_fixable_promise_argument(&mut self, argument: Node) -> bool {
        match self.kind(argument) {
            // A function passed along is part of this conversion, not a suggestion of its own.
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                let plain = self.child(argument, F::AsteriskToken).is_none();
                if plain {
                    self.nested_convertible_functions.insert(argument);
                }
                plain
            }
            k::ARROW_FUNCTION => {
                self.nested_convertible_functions.insert(argument);
                true
            }
            k::NULL_KEYWORD => true,
            k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION => {
                let symbol = if self.kind(argument) == k::IDENTIFIER {
                    self.get_resolved_symbol(argument)
                } else {
                    self.check_expression_cached(argument, 0);
                    self.node_links(argument).resolved_symbol.unwrap_or(0)
                };
                if symbol == 0 || symbol == self.unknown_symbol {
                    return false;
                }
                if symbol == self.undefined_symbol {
                    return true;
                }
                let symbol = if self.symbol(symbol).flags & sf::ALIAS != 0 { self.resolve_alias(symbol) } else { symbol };
                self.symbol(symbol).declarations.clone().iter().any(|&d| {
                    self.is_function_like(d) || {
                        let initializer = self.initializer(d);
                        initializer.is_some() && self.is_function_like(initializer)
                    }
                })
            }
            _ => false,
        }
    }

    fn suggest_default_imports(&mut self, parent: Node, out: &mut Vec<Diagnostic>) {
        let statements = self.elements(parent, F::Statements);
        for statement in statements {
            let (name, specifier) = match self.kind(statement) {
                k::IMPORT_DECLARATION => {
                    let clause = self.child(statement, F::ImportClause);
                    let specifier = self.child(statement, F::ModuleSpecifier);
                    if clause.is_none() || self.name(clause).is_some() || self.kind(specifier) != k::STRING_LITERAL {
                        continue;
                    }
                    let bindings = self.child(clause, F::NamedBindings);
                    if self.kind(bindings) != k::NAMESPACE_IMPORT {
                        continue;
                    }
                    (self.name(bindings), specifier)
                }
                k::IMPORT_EQUALS_DECLARATION => {
                    let reference = self.child(statement, F::ModuleReference);
                    if self.kind(reference) != k::EXTERNAL_MODULE_REFERENCE || self.has_modifier(statement, mf::EXPORT) {
                        continue;
                    }
                    (self.name(statement), self.expression(reference))
                }
                k::MODULE_DECLARATION => {
                    let mut body = self.child(statement, F::Body);
                    while self.kind(body) == k::MODULE_DECLARATION {
                        body = self.child(body, F::Body);
                    }
                    if self.kind(body) == k::MODULE_BLOCK {
                        self.suggest_default_imports(body, out);
                    }
                    continue;
                }
                _ => continue,
            };
            let module = self.resolve_external_module_name(statement, specifier, true);
            if module == 0 {
                continue;
            }
            let Some(&file) = self.symbol(module).declarations.iter().find(|&&d| self.kind(d) == k::SOURCE_FILE) else {
                continue;
            };
            let export_equals = self
                .elements(file, F::Statements)
                .iter()
                .any(|&s| self.kind(s) == k::EXPORT_ASSIGNMENT && self.is_export_equals(s));
            if export_equals {
                self.service_diagnostic(name, d::Import_may_be_converted_to_a_default_import, out);
            }
        }
    }
}
