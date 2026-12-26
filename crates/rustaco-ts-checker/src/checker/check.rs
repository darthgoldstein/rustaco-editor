//! The semantic diagnostics of a file: the program's steps around the checker, and the checker's
//! walk over statements and declarations.

use std::collections::HashMap;

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::{Diagnostic as SyntaxDiagnostic, Message};
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::diagnostics::{sort_and_deduplicate, Diagnostic, MessageChain};
use crate::generated::flags::symbol_flags as sf;

pub(crate) fn from_syntax(file: usize, d: &SyntaxDiagnostic) -> Diagnostic {
    let chain = MessageChain { code: d.code, category: d.category, text: d.message.clone(), next: Vec::new(), canonical_head: None };
    let mut out = Diagnostic::new(Some(file), d.start, d.length, chain);
    out.related = d.related.iter().map(|r| from_syntax(file, r)).collect();
    out
}

fn line_starts(text: &[u16]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        if c == 13 {
            if i < text.len() && text[i] == 10 {
                i += 1;
            }
            starts.push(i);
        } else if c == 10 || c == 0x2028 || c == 0x2029 {
            starts.push(i);
        }
    }
    starts
}

fn line_of(starts: &[usize], position: usize) -> usize {
    starts.partition_point(|&s| s <= position) - 1
}

impl<'p> Checker<'p> {
    /// `program.getSemanticDiagnostics` for one file.
    pub fn semantic_diagnostics(&mut self, file: usize) -> Vec<Diagnostic> {
        let program = self.program;
        let source = &program.files[file];
        let tree = &source.tree;
        let options = &program.options;
        if options.skip_lib_check && tree.is_declaration_file || options.skip_default_lib_check && tree.has_no_default_lib {
            return Vec::new();
        }
        let mut result = self.bind_and_check_diagnostics(file);
        // The program recorded them before it put the files in their order.
        let references: Vec<Diagnostic> =
            source.reference_errors.iter().map(|d| Diagnostic { file: Some(file), ..d.clone() }).collect();
        if tree.comment_directives.is_empty() {
            result.extend(references);
        } else {
            result.extend(self.without_directed(file, references).0);
        }
        let names: Vec<&str> = program.files.iter().map(|f| f.file_name.as_str()).collect();
        sort_and_deduplicate(result, &names)
    }

    /// `getBindAndCheckDiagnosticsForFile`.
    fn bind_and_check_diagnostics(&mut self, file: usize) -> Vec<Diagnostic> {
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        let tree = &source.tree;
        if options.skip_lib_check && tree.is_declaration_file || options.skip_default_lib_check && tree.has_no_default_lib {
            return Vec::new();
        }
        let is_js = tree.script_kind == 1 || tree.script_kind == 2;
        let is_plain_js = self.is_plain_js_file(file as u32);
        let check_js_enabled = tree.check_js_directive.map_or(options.check_js == Some(true), |c| c.enabled);
        let is_check_js = is_js && check_js_enabled;
        if tree.check_js_directive.is_some_and(|c| !c.enabled) {
            return Vec::new();
        }
        if !(tree.script_kind == 3 || tree.script_kind == 4 || tree.script_kind == 5 || is_plain_js || is_check_js || tree.script_kind == 6) {
            return Vec::new();
        }
        let mut bind: Vec<Diagnostic> = source.bound.bind_diagnostics.iter().map(|d| from_syntax(file, d)).collect();
        let mut check = self.checker_diagnostics(file);
        if is_plain_js {
            self.unported("plain JavaScript diagnostics");
        }
        bind.append(&mut check);
        if is_check_js {
            bind.extend(tree.js_doc_diagnostics.iter().map(|d| from_syntax(file, d)));
        }
        if is_plain_js || tree.comment_directives.is_empty() {
            return bind;
        }
        let (mut kept, directives) = self.without_directed(file, bind);
        for (index, used) in directives {
            let directive = &tree.comment_directives[index];
            if directive.kind == 0 && !used {
                let chain = MessageChain::new(d::Unused_ts_expect_error_directive, &[]);
                kept.push(Diagnostic::new(Some(file), directive.pos as u32, (directive.end - directive.pos) as u32, chain));
            }
        }
        kept
    }

    /// The diagnostics no `// @ts-ignore` or `// @ts-expect-error` comment covers, and whether each
    /// of those comments covered one.
    fn without_directed(&self, file: usize, diagnostics: Vec<Diagnostic>) -> (Vec<Diagnostic>, Vec<(usize, bool)>) {
        let program = self.program;
        let source = &program.files[file];
        let tree = &source.tree;
        // `// @ts-ignore` and `// @ts-expect-error`.
        let text = &source.text;
        let starts = line_starts(text);
        let mut by_line: Vec<(usize, usize, bool)> = Vec::new();
        for (index, directive) in tree.comment_directives.iter().enumerate() {
            let line = line_of(&starts, directive.end);
            match by_line.iter_mut().find(|(l, _, _)| *l == line) {
                Some(entry) => entry.1 = index,
                None => by_line.push((line, index, false)),
            }
        }
        let mut kept: Vec<Diagnostic> = Vec::new();
        for diagnostic in diagnostics {
            let mut marked = false;
            if let Some(f) = diagnostic.file {
                if f == file {
                    let mut line = line_of(&starts, diagnostic.start as usize) as isize - 1;
                    while line >= 0 {
                        if let Some(entry) = by_line.iter_mut().find(|(l, _, _)| *l == line as usize) {
                            entry.2 = true;
                            marked = true;
                            break;
                        }
                        let from = starts[line as usize];
                        let to = starts.get(line as usize + 1).copied().unwrap_or(text.len());
                        let line_text = String::from_utf16_lossy(&text[from..to]);
                        let trimmed = line_text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
                        if !trimmed.is_empty() && !trimmed.starts_with("//") {
                            break;
                        }
                        line -= 1;
                    }
                }
            }
            if !marked {
                kept.push(diagnostic);
            }
        }
        (kept, by_line.into_iter().map(|(_, index, used)| (index, used)).collect())
    }

    /// `checker.getDiagnostics(sourceFile)`.
    fn checker_diagnostics(&mut self, file: usize) -> Vec<Diagnostic> {
        // Global diagnostics belong to the file only if checking it made them.
        let before: Vec<Diagnostic> = self.diagnostics.iter().filter(|d| d.file.is_none()).cloned().collect();
        self.check_source_file(file as u32);
        let names: Vec<&str> = self.program.files.iter().map(|f| f.file_name.as_str()).collect();
        let own: Vec<Diagnostic> = self.diagnostics.iter().filter(|d| d.file == Some(file)).cloned().collect();
        let mut result: Vec<Diagnostic> = self
            .diagnostics
            .iter()
            .filter(|d| d.file.is_none() && !before.iter().any(|b| b.message.text == d.message.text))
            .cloned()
            .collect();
        result = sort_and_deduplicate(result, &names);
        result.extend(sort_and_deduplicate(own, &names));
        result
    }

    pub(crate) fn check_source_file(&mut self, file: u32) {
        let root = self.source_file_node(file);
        if self.node_links(root).flags & 1 != 0 {
            return;
        }
        self.check_grammar_source_file(root);
        for statement in self.elements(root, F::Statements) {
            self.check_source_element(statement);
        }
        let end = self.child(root, F::EndOfFileToken);
        self.check_source_element(end);
        self.check_deferred_nodes(root);
        if self.is_external_or_common_js_module(file) {
            self.register_for_unused_identifiers_check(root);
        }
        let tree = &self.program.files[file as usize].tree;
        if !tree.is_declaration_file && (self.program.options.no_unused_locals || self.program.options.no_unused_parameters) {
            self.check_unused_identifiers(file);
        }
        if !self.program.files[file as usize].tree.is_declaration_file {
            self.check_renamed_binding_elements_in_types();
        }
        if self.is_external_or_common_js_module(file) {
            self.check_external_module_exports(root);
        }
        self.node_links_mut(root).flags |= 1;
    }

    fn check_grammar_source_file(&mut self, node: Node) {
        if self.node_flags(node) & node_flags::AMBIENT != 0 {
            for statement in self.elements(node, F::Statements) {
                if u::is_declaration(self.tree(statement), statement.id) || self.kind(statement) == k::VARIABLE_STATEMENT {
                    if !matches!(
                        self.kind(statement),
                        k::INTERFACE_DECLARATION
                            | k::TYPE_ALIAS_DECLARATION
                            | k::IMPORT_DECLARATION
                            | k::IMPORT_EQUALS_DECLARATION
                            | k::EXPORT_DECLARATION
                            | k::EXPORT_ASSIGNMENT
                            | k::NAMESPACE_EXPORT_DECLARATION
                    ) && !self.has_modifier(statement, 128 | 32 | 2048)
                    {
                        self.grammar_error_on_first_token(
                            statement,
                            d::Top_level_declarations_in_d_ts_files_must_start_with_either_a_declare_or_export_modifier,
                        );
                        return;
                    }
                }
            }
        }
    }

    pub(crate) fn has_parse_diagnostics(&self, file: u32) -> bool {
        !self.program.files[file as usize].tree.parse_diagnostics.is_empty()
    }

    pub(crate) fn grammar_error_on_first_token(&mut self, node: Node, message: Message) -> bool {
        if !self.has_parse_diagnostics(node.file) {
            let (start, end) = u::span_of_token_at(self.tree(node), self.source(node), self.pos(node) as usize);
            let chain = MessageChain::new(message, &[]);
            let diagnostic = Diagnostic::new(Some(node.file as usize), start as u32, (end - start) as u32, chain);
            self.add_diagnostic(diagnostic);
            return true;
        }
        false
    }

    pub(crate) fn grammar_error_on_node(&mut self, node: Node, message: Message, args: &[&[u16]]) -> bool {
        if !self.has_parse_diagnostics(node.file) {
            self.error(node, message, args);
            return true;
        }
        false
    }

    pub(crate) fn check_source_element(&mut self, node: Node) {
        if node.is_none() {
            return;
        }
        let save = self.current_node;
        self.current_node = node;
        self.instantiation_count = 0;
        self.check_source_element_worker(node);
        self.current_node = save;
    }

    fn check_source_element_worker(&mut self, node: Node) {
        if self.node_links(node).flags & 8388608 != 0 {
            return;
        }
        let kind = self.kind(node);
        if u::can_have_js_doc(kind) && !self.js_docs(node).is_empty() {
            self.check_js_doc(node);
        }
        if (k::VARIABLE_STATEMENT..=k::DEBUGGER_STATEMENT).contains(&kind) {
            let flow = self.bound(node).node(node.id).flow_node;
            if flow != 0 && !self.is_reachable_flow_node(node.file, flow) {
                let error = self.program.options.allow_unreachable_code == Some(false);
                self.error_or_suggestion(error, node, d::Unreachable_code_detected, &[]);
            }
        }
        match kind {
            k::TYPE_PARAMETER => self.check_type_parameter(node),
            k::PARAMETER => self.check_parameter(node),
            k::PROPERTY_DECLARATION => self.check_property_declaration(node),
            k::PROPERTY_SIGNATURE => self.check_property_signature(node),
            k::CONSTRUCTOR_TYPE | k::FUNCTION_TYPE | k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE => {
                self.check_signature_declaration(node)
            }
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE => self.check_method_declaration(node),
            k::CLASS_STATIC_BLOCK_DECLARATION => self.check_class_static_block_declaration(node),
            k::CONSTRUCTOR => self.check_constructor_declaration(node),
            k::GET_ACCESSOR | k::SET_ACCESSOR => self.check_accessor_declaration(node),
            k::TYPE_REFERENCE => self.check_type_reference_node(node),
            k::TYPE_PREDICATE => self.check_type_predicate(node),
            k::TYPE_QUERY => self.check_type_query(node),
            k::TYPE_LITERAL => self.check_type_literal(node),
            k::ARRAY_TYPE => self.check_array_type(node),
            k::TUPLE_TYPE => self.check_tuple_type(node),
            k::UNION_TYPE | k::INTERSECTION_TYPE => self.check_union_or_intersection_type(node),
            k::PARENTHESIZED_TYPE | k::OPTIONAL_TYPE | k::REST_TYPE => self.check_source_element(self.type_node(node)),
            k::THIS_TYPE => {
                self.get_type_from_type_node(node);
            }
            k::TYPE_OPERATOR => self.check_type_operator(node),
            k::CONDITIONAL_TYPE => self.check_conditional_type(node),
            k::INFER_TYPE => self.check_infer_type(node),
            k::TEMPLATE_LITERAL_TYPE => self.check_template_literal_type(node),
            k::IMPORT_TYPE => self.check_import_type(node),
            k::NAMED_TUPLE_MEMBER => self.check_named_tuple_member(node),
            k::INDEXED_ACCESS_TYPE => self.check_indexed_access_type(node),
            k::MAPPED_TYPE => self.check_mapped_type(node),
            k::FUNCTION_DECLARATION => self.check_function_declaration(node),
            k::BLOCK | k::MODULE_BLOCK => self.check_block(node),
            k::VARIABLE_STATEMENT => self.check_variable_statement(node),
            k::EXPRESSION_STATEMENT => self.check_expression_statement(node),
            k::IF_STATEMENT => self.check_if_statement(node),
            k::DO_STATEMENT => self.check_do_statement(node),
            k::WHILE_STATEMENT => self.check_while_statement(node),
            k::FOR_STATEMENT => self.check_for_statement(node),
            k::FOR_IN_STATEMENT => self.check_for_in_statement(node),
            k::FOR_OF_STATEMENT => self.check_for_of_statement(node),
            k::CONTINUE_STATEMENT | k::BREAK_STATEMENT => self.check_break_or_continue_statement(node),
            k::RETURN_STATEMENT => self.check_return_statement(node),
            k::WITH_STATEMENT => self.check_with_statement(node),
            k::SWITCH_STATEMENT => self.check_switch_statement(node),
            k::LABELED_STATEMENT => self.check_labeled_statement(node),
            k::THROW_STATEMENT => self.check_throw_statement(node),
            k::TRY_STATEMENT => self.check_try_statement(node),
            k::VARIABLE_DECLARATION => self.check_variable_declaration(node),
            k::BINDING_ELEMENT => self.check_binding_element(node),
            k::CLASS_DECLARATION => self.check_class_declaration(node),
            k::INTERFACE_DECLARATION => self.check_interface_declaration(node),
            k::TYPE_ALIAS_DECLARATION => self.check_type_alias_declaration(node),
            k::ENUM_DECLARATION => self.check_enum_declaration(node),
            k::ENUM_MEMBER => self.check_enum_member(node),
            k::MODULE_DECLARATION => self.check_module_declaration(node),
            k::IMPORT_DECLARATION => self.check_import_declaration(node),
            k::IMPORT_EQUALS_DECLARATION => self.check_import_equals_declaration(node),
            k::EXPORT_DECLARATION => self.check_export_declaration(node),
            k::EXPORT_ASSIGNMENT => self.check_export_assignment(node),
            k::EMPTY_STATEMENT | k::DEBUGGER_STATEMENT => {
                self.check_grammar_statement_in_ambient_context(node);
            }
            k::MISSING_DECLARATION => self.check_missing_declaration(node),
            k::JS_DOC_ALL_TYPE
            | k::JS_DOC_UNKNOWN_TYPE
            | k::JS_DOC_NULLABLE_TYPE
            | k::JS_DOC_NON_NULLABLE_TYPE
            | k::JS_DOC_TYPE_LITERAL => self.check_js_doc_type(node),
            k::JS_DOC_FUNCTION_TYPE => {
                self.check_signature_declaration(node);
                if self.type_node(node).is_none() && !self.is_js_doc_construct_signature(node) {
                    let any = self.intrinsics.any;
                    self.report_implicit_any(node, any, None);
                }
                self.check_js_doc_type(node);
            }
            k::JS_DOC_VARIADIC_TYPE => self.check_js_doc_variadic_type(node),
            _ => {
                if (k::JS_DOC_TYPE_EXPRESSION..=k::JS_DOC_IMPORT_TAG).contains(&kind) {
                    self.check_js_doc(node);
                }
            }
        }
    }

    /// The type syntax of documentation comments, written in code.
    fn check_js_doc_type(&mut self, node: Node) {
        self.check_js_doc_type_is_in_js_file(node);
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |c| {
            children.push(c);
            false
        });
        for child in children {
            let child = self.at(node, child);
            self.check_source_element(child);
        }
    }

    fn check_js_doc_type_is_in_js_file(&mut self, node: Node) {
        if self.is_in_js_file(node) {
            self.unported("JSDoc types in JavaScript");
        }
        let kind = self.kind(node);
        if !matches!(kind, k::JS_DOC_NON_NULLABLE_TYPE | k::JS_DOC_NULLABLE_TYPE) {
            self.grammar_error_on_node(node, d::JSDoc_types_can_only_be_used_inside_documentation_comments, &[]);
            return;
        }
        let token = if kind == k::JS_DOC_NON_NULLABLE_TYPE { "!" } else { "?" };
        let postfix = self.tree(node).node(node.id).bits & rustaco_ts_syntax::ast::bits::POSTFIX != 0;
        let message = if postfix {
            d::_0_at_the_end_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1
        } else {
            d::_0_at_the_start_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1
        };
        let type_node = self.type_node(node);
        let mut t = self.get_type_from_type_node(type_node);
        if kind == k::JS_DOC_NULLABLE_TYPE && t != self.intrinsics.never && t != self.intrinsics.void {
            let mut types = vec![t, self.intrinsics.undefined];
            if !postfix {
                types.push(self.intrinsics.null);
            }
            t = self.get_union_type(&types);
        }
        let name = self.type_to_string(t);
        let token: Vec<u16> = token.encode_utf16().collect();
        self.grammar_error_on_node(node, message, &[&token, &name]);
    }

    fn check_js_doc_variadic_type(&mut self, node: Node) {
        self.check_js_doc_type_is_in_js_file(node);
        let type_node = self.type_node(node);
        self.check_source_element(type_node);
        let parent = self.parent(node);
        if self.kind(parent) == k::PARAMETER && self.kind(self.parent(parent)) == k::JS_DOC_FUNCTION_TYPE {
            if self.elements(self.parent(parent), F::Parameters).last() != Some(&parent) {
                self.error(node, d::A_rest_parameter_must_be_last_in_a_parameter_list, &[]);
            }
            return;
        }
        if self.kind(parent) != k::JS_DOC_TYPE_EXPRESSION {
            self.error(node, d::JSDoc_may_only_appear_in_the_last_parameter_of_a_signature, &[]);
        }
        let tag = self.parent(parent);
        if tag.is_none() || self.kind(self.parent(tag)) != k::JS_DOC_PARAMETER_TAG {
            self.error(node, d::JSDoc_may_only_appear_in_the_last_parameter_of_a_signature, &[]);
        }
    }

    fn is_js_doc_construct_signature(&self, node: Node) -> bool {
        let parameters = self.elements(node, F::Parameters);
        parameters.first().is_some_and(|&p| {
            let name = self.name(p);
            name.is_some() && self.kind(name) == k::IDENTIFIER && self.text_u16(name) == "new".encode_utf16().collect::<Vec<_>>()
        })
    }

    fn check_js_doc(&mut self, node: Node) {
        // Comment links resolve names; tags only matter in JavaScript.
        if self.is_in_js_file(node) {
            self.unported("JSDoc checks in JavaScript");
        }
        for doc in self.js_docs(node) {
            let mut stack = vec![doc];
            while let Some(n) = stack.pop() {
                if matches!(self.kind(n), k::JS_DOC_LINK | k::JS_DOC_LINK_CODE | k::JS_DOC_LINK_PLAIN) {
                    self.check_js_doc_link_like(n);
                }
                let mut children = Vec::new();
                self.tree(n).for_each_child(n.id, &mut |c| {
                    children.push(c);
                    false
                });
                stack.extend(children.into_iter().map(|c| self.at(n, c)));
            }
        }
    }

    /// `resolveJSDocMemberName`, with errors ignored: only what it marks as used matters here.
    fn resolve_js_doc_member_name(&mut self, name: Node) -> SymbolId {
        let kind = self.kind(name);
        if kind == k::IDENTIFIER || kind == k::QUALIFIED_NAME {
            let meaning = sf::TYPE | sf::NAMESPACE | sf::VALUE;
            let symbol = self.resolve_entity_name(name, meaning, true, true, Node::NONE);
            if symbol != 0 {
                return symbol;
            }
        }
        if kind == k::IDENTIFIER {
            return 0;
        }
        let left = self.child(name, F::Left);
        let left = self.resolve_js_doc_member_name(left);
        if left == 0 {
            return 0;
        }
        let right = self.child(name, F::Right);
        let right = self.text(right);
        let mut prototype = 0;
        if self.symbol(left).flags & sf::VALUE != 0 {
            let t = self.get_type_of_symbol(left);
            let atom = self.atom("prototype");
            prototype = self.get_property_of_type(t, atom);
        }
        let t = if prototype != 0 { self.get_type_of_symbol(prototype) } else { self.get_declared_type_of_symbol(left) };
        self.get_property_of_type(t, right)
    }

    fn check_js_doc_link_like(&mut self, node: Node) {
        let name = self.name(node);
        if name.is_some() {
            self.resolve_js_doc_member_name(name);
        }
    }

    pub(crate) fn check_grammar_statement_in_ambient_context(&mut self, node: Node) -> bool {
        if self.node_flags(node) & node_flags::AMBIENT == 0 {
            return false;
        }
        let parent = self.parent(node);
        let accessor = matches!(self.kind(parent), k::GET_ACCESSOR | k::SET_ACCESSOR);
        if !self.node_links(node).has_reported_statement_in_ambient_context && (self.is_function_like(parent) || accessor) {
            let reported = self.grammar_error_on_first_token(node, d::An_implementation_cannot_be_declared_in_ambient_contexts);
            self.node_links_mut(node).has_reported_statement_in_ambient_context = reported;
            return reported;
        }
        if matches!(self.kind(parent), k::BLOCK | k::MODULE_BLOCK | k::SOURCE_FILE)
            && !self.node_links(parent).has_reported_statement_in_ambient_context
        {
            let reported = self.grammar_error_on_first_token(node, d::Statements_are_not_allowed_in_ambient_contexts);
            self.node_links_mut(parent).has_reported_statement_in_ambient_context = reported;
            return reported;
        }
        false
    }

    pub(crate) fn check_block(&mut self, node: Node) {
        if self.kind(node) == k::BLOCK {
            self.check_grammar_statement_in_ambient_context(node);
        }
        for statement in self.elements(node, F::Statements) {
            self.check_source_element(statement);
        }
        if self.node_locals(node) != 0 {
            self.register_for_unused_identifiers_check(node);
        }
    }

    pub(crate) fn register_for_unused_identifiers_check(&mut self, node: Node) {
        self.potentially_unused.entry(node.file).or_default().push(node);
    }

    fn check_variable_statement(&mut self, node: Node) {
        let list = self.child(node, F::DeclarationList);
        if !self.check_grammar_modifiers(node) && !self.check_grammar_variable_declaration_list(list) {
            self.check_grammar_for_disallowed_block_scoped_variable_statement(node);
        }
        self.check_variable_declaration_list(list);
    }

    pub(crate) fn check_variable_declaration_list(&mut self, node: Node) {
        let block_scope = self.combined_node_flags(node) & 7;
        if (block_scope == 4 || block_scope == 6) && self.program.options.emit_script_target() < 99 {
            self.check_external_emit_helpers(node);
        }
        for declaration in self.elements(node, F::Declarations) {
            self.check_source_element(declaration);
        }
    }

    pub(crate) fn combined_node_flags(&self, node: Node) -> u32 {
        u::combined_node_flags(self.tree(node), node.id)
    }

    fn check_expression_statement(&mut self, node: Node) {
        self.check_grammar_statement_in_ambient_context(node);
        let expression = self.expression(node);
        self.check_expression(expression, 0);
    }

    fn check_variable_declaration(&mut self, node: Node) {
        self.check_grammar_variable_declaration(node);
        self.check_variable_like_declaration(node);
    }

    fn check_binding_element(&mut self, node: Node) {
        self.check_grammar_binding_element(node);
        self.check_variable_like_declaration(node);
    }

    pub(crate) fn has_only_expression_initializer(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT | k::PROPERTY_DECLARATION | k::PROPERTY_ASSIGNMENT | k::ENUM_MEMBER
        )
    }

    fn check_disposable_initializer(&mut self, node: Node, initializer: Node, initializer_type: TypeId, awaited: bool) {
        let disposable = self.get_global_type("Disposable", 0, true);
        let mut types = vec![disposable];
        let mut wanted = disposable != self.intrinsics.empty_object;
        if awaited {
            let asynchronous = self.get_global_type("AsyncDisposable", 0, true);
            types.insert(0, asynchronous);
            wanted &= asynchronous != self.intrinsics.empty_object;
        }
        if !wanted {
            return;
        }
        types.push(self.intrinsics.null);
        types.push(self.intrinsics.undefined);
        let target = self.get_union_type(&types);
        let source = self.widen_type_for_variable_like_declaration(Some(initializer_type), node, false);
        let message = if awaited {
            d::The_initializer_of_an_await_using_declaration_must_be_either_an_object_with_a_Symbol_asyncDispose_or_Symbol_dispose_method_or_be_null_or_undefined
        } else {
            d::The_initializer_of_a_using_declaration_must_be_either_an_object_with_a_Symbol_dispose_method_or_be_null_or_undefined
        };
        self.check_type_assignable_to(source, target, initializer, Some(message));
    }

    pub(crate) fn check_variable_like_declaration(&mut self, node: Node) {
        self.check_decorators(node);
        if self.kind(node) != k::BINDING_ELEMENT {
            self.check_source_element(self.type_node(node));
        }
        let name = self.name(node);
        if name.is_none() {
            return;
        }
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name);
            if self.has_only_expression_initializer(node) && self.initializer(node).is_some() {
                let initializer = self.initializer(node);
                self.check_expression_cached(initializer, 0);
            }
        }
        let is_pattern = u::is_binding_pattern(self.tree(name), name.id);
        if self.kind(node) == k::BINDING_ELEMENT {
            let property_name = self.child(node, F::PropertyName);
            if property_name.is_some() && self.kind(name) == k::IDENTIFIER && self.is_part_of_parameter_declaration(node) {
                let function = u::containing_function(self.tree(node), node.id);
                let function = self.at(node, function);
                if function.is_some() && self.child(function, F::Body).is_none() {
                    self.renamed_binding_elements_in_types.push(node);
                    return;
                }
            }
            let parent_pattern = self.parent(node);
            if self.kind(parent_pattern) == k::OBJECT_BINDING_PATTERN
                && self.child(node, F::DotDotDotToken).is_some()
                && self.program.options.emit_script_target() < 5
            {
                self.check_external_emit_helpers(node);
            }
            if property_name.is_some() && self.kind(property_name) == k::COMPUTED_PROPERTY_NAME {
                self.check_computed_property_name(property_name);
            }
            let container = self.parent(parent_pattern);
            let mode = if self.child(node, F::DotDotDotToken).is_some() { crate::generated::flags::check_mode::REST_BINDING_ELEMENT } else { 0 };
            let parent_type = self.get_type_for_binding_element_parent(container, mode);
            let used_name = if property_name.is_some() { property_name } else { name };
            if let Some(parent_type) = parent_type {
                if !u::is_binding_pattern(self.tree(used_name), used_name.id) {
                    let name_type = self.get_literal_type_from_property_name(used_name);
                    if self.is_type_usable_as_property_name(name_type) {
                        let text = self.get_property_name_from_type(name_type);
                        let property = self.get_property_of_type(parent_type, text);
                        if property != 0 {
                            self.mark_property_as_referenced(property, Node::NONE, Node::NONE, None);
                            let from_super = self.has_only_expression_initializer(container)
                                && self.initializer(container).is_some()
                                && self.kind(self.initializer(container)) == k::SUPER_KEYWORD;
                            self.check_property_accessibility(node, from_super, false, parent_type, property);
                        }
                    }
                }
            }
        }
        if is_pattern {
            if self.kind(name) == k::ARRAY_BINDING_PATTERN
                && self.program.options.emit_script_target() < 2
                && self.program.options.downlevel_iteration
            {
                self.check_external_emit_helpers(node);
            }
            for element in self.elements(name, F::Elements) {
                self.check_source_element(element);
            }
        }
        if self.has_only_expression_initializer(node) && self.initializer(node).is_some() && self.is_part_of_parameter_declaration(node) {
            let function = u::containing_function(self.tree(node), node.id);
            let function = self.at(node, function);
            if function.is_some() && self.child(function, F::Body).is_none() {
                self.error(node, d::A_parameter_initializer_is_only_allowed_in_a_function_or_constructor_implementation, &[]);
                return;
            }
        }
        if is_pattern {
            if self.is_in_ambient_or_type_node(node) {
                return;
            }
            let container = self.parent(self.parent(node));
            let need_initializer = self.has_only_expression_initializer(node)
                && self.initializer(node).is_some()
                && self.kind(container) != k::FOR_IN_STATEMENT;
            let need_widened = !self.elements(name, F::Elements).iter().any(|&e| self.kind(e) != k::OMITTED_EXPRESSION);
            if need_initializer || need_widened {
                let widened = self.get_widened_type_for_variable_like_declaration(node, false);
                if need_initializer {
                    let initializer = self.initializer(node);
                    let initializer_type = self.check_expression_cached(initializer, 0);
                    if self.strict_null_checks() && need_widened {
                        self.check_non_null_non_void_type(initializer_type, node);
                    } else {
                        let target = self.get_widened_type_for_variable_like_declaration(node, false);
                        self.check_type_assignable_to_and_optionally_elaborate(initializer_type, target, node, initializer, None);
                    }
                }
                if need_widened {
                    if self.kind(name) == k::ARRAY_BINDING_PATTERN {
                        let undefined = self.intrinsics.undefined;
                        self.check_iterated_type_or_element_type(65, widened, undefined, node);
                    } else if self.strict_null_checks() {
                        self.check_non_null_non_void_type(widened, node);
                    }
                }
            }
            return;
        }
        let symbol = self.get_symbol_of_declaration(node);
        if self.symbol(symbol).flags & sf::ALIAS != 0 && self.is_variable_declaration_initialized_to_require(node) {
            self.check_alias_symbol(node);
            return;
        }
        if self.kind(name) == k::BIG_INT_LITERAL {
            self.error(name, d::A_bigint_literal_cannot_be_used_as_a_property_name, &[]);
        }
        let declared = self.get_type_of_symbol(symbol);
        let t = self.convert_auto_to_any(declared);
        let value_declaration = self.symbol(symbol).value_declaration;
        if node == value_declaration {
            let initializer = if self.has_only_expression_initializer(node) { self.get_effective_initializer(node) } else { Node::NONE };
            if initializer.is_some() {
                let is_js_object_literal = self.is_in_js_file(node)
                    && self.kind(initializer) == k::OBJECT_LITERAL_EXPRESSION
                    && (self.elements(initializer, F::Properties).is_empty() || u::is_prototype_access(self.tree(node), name.id))
                    && self.table_len(self.symbol(symbol).exports) != 0;
                if !is_js_object_literal && self.kind(self.parent(self.parent(node))) != k::FOR_IN_STATEMENT {
                    let initializer_type = self.check_expression_cached(initializer, 0);
                    self.check_type_assignable_to_and_optionally_elaborate(initializer_type, t, node, initializer, None);
                    let block_scope = self.combined_node_flags(node) & 7;
                    if block_scope == 6 || block_scope == 4 {
                        self.check_disposable_initializer(node, initializer, initializer_type, block_scope == 6);
                    }
                }
            }
            let declarations = self.symbol(symbol).declarations.clone();
            if declarations.len() > 1
                && declarations.iter().any(|&d| d != node && self.is_variable_like(d) && !self.are_declaration_flags_identical(d, node))
            {
                let text = self.declaration_name_to_string(name);
                self.error(name, d::All_declarations_of_0_must_have_identical_modifiers, &[&text]);
            }
        } else {
            let declared = self.get_widened_type_for_variable_like_declaration(node, false);
            let declaration_type = self.convert_auto_to_any(declared);
            if !self.is_error_type(t)
                && !self.is_error_type(declaration_type)
                && !self.is_type_identical_to(t, declaration_type)
                && self.symbol(symbol).flags & sf::ASSIGNMENT == 0
            {
                self.error_next_variable_or_property_declaration_must_have_same_type(value_declaration, t, node, declaration_type);
            }
            if self.has_only_expression_initializer(node) && self.initializer(node).is_some() {
                let initializer = self.initializer(node);
                let source = self.check_expression_cached(initializer, 0);
                self.check_type_assignable_to_and_optionally_elaborate(source, declaration_type, node, initializer, None);
            }
            if value_declaration.is_some() && !self.are_declaration_flags_identical(node, value_declaration) {
                let text = self.declaration_name_to_string(name);
                self.error(name, d::All_declarations_of_0_must_have_identical_modifiers, &[&text]);
            }
        }
        let kind = self.kind(node);
        if kind != k::PROPERTY_DECLARATION && kind != k::PROPERTY_SIGNATURE {
            self.check_exports_on_merged_declarations(node);
            if kind == k::VARIABLE_DECLARATION || kind == k::BINDING_ELEMENT {
                self.check_var_declared_names_not_shadowed(node);
            }
            self.check_collisions_for_declaration_name(node, name);
        }
    }

    pub(crate) fn is_part_of_parameter_declaration(&self, node: Node) -> bool {
        let root = self.walk_up_binding_elements_and_patterns(node);
        self.kind(root) == k::PARAMETER
    }

    pub(crate) fn is_variable_like(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::BINDING_ELEMENT
                | k::ENUM_MEMBER
                | k::PARAMETER
                | k::PROPERTY_ASSIGNMENT
                | k::PROPERTY_DECLARATION
                | k::PROPERTY_SIGNATURE
                | k::SHORTHAND_PROPERTY_ASSIGNMENT
                | k::VARIABLE_DECLARATION
        )
    }

    pub(crate) fn get_effective_initializer(&mut self, node: Node) -> Node {
        if self.is_in_js_file(node) {
            self.unported("getEffectiveInitializer in JavaScript");
        }
        self.initializer(node)
    }

    fn is_variable_declaration_initialized_to_require(&self, node: Node) -> bool {
        if self.kind(node) != k::VARIABLE_DECLARATION || !self.is_in_js_file(node) {
            return false;
        }
        let initializer = self.initializer(node);
        initializer.is_some() && self.is_require_call(initializer, true)
    }

    fn error_next_variable_or_property_declaration_must_have_same_type(
        &mut self,
        first: Node,
        first_type: TypeId,
        next: Node,
        next_type: TypeId,
    ) {
        let name = self.name_of_declaration(next);
        let message = if matches!(self.kind(next), k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE) {
            d::Subsequent_property_declarations_must_have_the_same_type_Property_0_must_be_of_type_1_but_here_has_type_2
        } else {
            d::Subsequent_variable_declarations_must_have_the_same_type_Variable_0_must_be_of_type_1_but_here_has_type_2
        };
        let text = self.declaration_name_to_string(name);
        let a = self.type_to_string(first_type);
        let b = self.type_to_string(next_type);
        let index = self.error(name, message, &[&text, &a, &b]);
        if first.is_some() {
            let related = self.diagnostic_for_node(first, d::_0_was_also_declared_here, &[&text]);
            self.diagnostics[index].related.push(related);
        }
    }

    fn are_declaration_flags_identical(&self, left: Node, right: Node) -> bool {
        let (lk, rk) = (self.kind(left), self.kind(right));
        if lk == k::PARAMETER && rk == k::VARIABLE_DECLARATION || lk == k::VARIABLE_DECLARATION && rk == k::PARAMETER {
            return true;
        }
        if self.has_question_token(left) != self.has_question_token(right) {
            return false;
        }
        let interesting = 2 | 4 | 1024 | 64 | 8 | 256;
        self.modifier_flags(left) & interesting == self.modifier_flags(right) & interesting
    }

    pub(crate) fn has_question_token(&self, node: Node) -> bool {
        self.child(node, F::QuestionToken).is_some()
    }

    pub(crate) fn get_type_nodes_cache(&self) -> HashMap<Node, TypeId> {
        HashMap::new()
    }

    fn check_type_alias_declaration(&mut self, node: Node) {
        self.check_grammar_modifiers(node);
        let name = self.name(node);
        self.check_type_name_is_reserved(name, d::Type_alias_name_cannot_be_0);
        if !self.allow_block_declarations(self.parent(node)) {
            let text = super::declared::utf16("type");
            self.grammar_error_on_node(node, d::_0_declarations_can_only_be_declared_inside_a_block, &[&text]);
        }
        self.check_exports_on_merged_declarations(node);
        let parameters = self.elements(node, F::TypeParameters);
        self.check_type_parameters(&parameters);
        let type_node = self.type_node(node);
        if self.kind(type_node) == k::INTRINSIC_KEYWORD {
            let count = parameters.len();
            let text = String::from_utf16_lossy(self.atoms.get(self.text(name)));
            let valid = if count == 0 {
                text == "BuiltinIteratorReturn"
            } else {
                count == 1 && matches!(text.as_str(), "Uppercase" | "Lowercase" | "Capitalize" | "Uncapitalize" | "NoInfer")
            };
            if !valid {
                self.error(type_node, d::The_intrinsic_keyword_can_only_be_used_to_declare_compiler_provided_intrinsic_types, &[]);
            }
        } else {
            self.check_source_element(type_node);
            self.register_for_unused_identifiers_check(node);
        }
    }

    pub(crate) fn allow_block_declarations(&self, parent: Node) -> bool {
        match self.kind(parent) {
            k::IF_STATEMENT | k::DO_STATEMENT | k::WHILE_STATEMENT | k::WITH_STATEMENT | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => false,
            k::LABELED_STATEMENT => self.allow_block_declarations(self.parent(parent)),
            _ => true,
        }
    }

    pub(crate) fn check_type_name_is_reserved(&mut self, name: Node, message: Message) {
        let text = self.text_u16(name);
        if matches!(
            String::from_utf16_lossy(text).as_str(),
            "any" | "unknown" | "never" | "bigint" | "boolean" | "number" | "symbol" | "object" | "string" | "void" | "undefined"
        ) {
            let text = text.to_vec();
            self.error(name, message, &[&text]);
        }
    }

    fn check_grammar_variable_declaration(&mut self, node: Node) -> bool {
        let flags = self.combined_node_flags(node);
        let block_scope = flags & 7;
        let name = self.name(node);
        if u::is_binding_pattern(self.tree(name), name.id) && (block_scope == 6 || block_scope == 4) {
            let text = super::declared::utf16(if block_scope == 6 { "await using" } else { "using" });
            return self.grammar_error_on_node(node, d::_0_declarations_may_not_have_binding_patterns, &[&text]);
        }
        let grandparent = self.kind(self.parent(self.parent(node)));
        if grandparent != k::FOR_IN_STATEMENT && grandparent != k::FOR_OF_STATEMENT {
            if flags & node_flags::AMBIENT != 0 {
                self.check_ambient_initializer(node);
            } else if self.initializer(node).is_none() {
                let parent = self.parent(node);
                if u::is_binding_pattern(self.tree(name), name.id) && !u::is_binding_pattern(self.tree(parent), parent.id) {
                    return self.grammar_error_on_node(node, d::A_destructuring_declaration_must_have_an_initializer, &[]);
                }
                if matches!(block_scope, 6 | 4 | 2) {
                    let text = super::declared::utf16(match block_scope {
                        6 => "await using",
                        4 => "using",
                        _ => "const",
                    });
                    return self.grammar_error_on_node(node, d::_0_declarations_must_be_initialized, &[&text]);
                }
            }
        }
        let exclamation = self.child(node, F::ExclamationToken);
        if exclamation.is_some()
            && (grandparent != k::VARIABLE_STATEMENT
                || self.type_node(node).is_none()
                || self.initializer(node).is_some()
                || flags & node_flags::AMBIENT != 0)
        {
            let message = if self.initializer(node).is_some() {
                d::Declarations_with_initializers_cannot_also_have_definite_assignment_assertions
            } else if self.type_node(node).is_none() {
                d::Declarations_with_definite_assignment_assertions_must_also_have_type_annotations
            } else {
                d::A_definite_assignment_assertion_is_not_permitted_in_this_context
            };
            return self.grammar_error_on_node(exclamation, message, &[]);
        }
        if self.program.options.emit_module_kind() < 5 {
            let file = node.file;
            if self.is_external_module(file) && self.node_flags(self.parent(self.parent(node))) & node_flags::AMBIENT == 0 {
                let has_export = self.has_modifier(self.parent(self.parent(node)), 32);
                if has_export {
                    self.check_es_module_marker(name);
                }
            }
        }
        block_scope != 0 && self.check_grammar_name_in_let_or_const_declarations(name)
    }

    fn check_es_module_marker(&mut self, name: Node) {
        if self.kind(name) == k::IDENTIFIER {
            if String::from_utf16_lossy(self.text_u16(name)) == "__esModule" {
                self.grammar_error_on_node(name, d::Identifier_expected_esModule_is_reserved_as_an_exported_marker_when_transforming_ECMAScript_modules, &[]);
            }
        }
    }

    fn check_grammar_name_in_let_or_const_declarations(&mut self, name: Node) -> bool {
        if self.kind(name) == k::IDENTIFIER {
            if String::from_utf16_lossy(self.text_u16(name)) == "let" {
                return self.grammar_error_on_node(name, d::let_is_not_allowed_to_be_used_as_a_name_in_let_or_const_declarations, &[]);
            }
        } else {
            for element in self.elements(name, F::Elements) {
                if self.kind(element) != k::OMITTED_EXPRESSION {
                    let n = self.name(element);
                    return self.check_grammar_name_in_let_or_const_declarations(n);
                }
            }
        }
        false
    }

    pub(crate) fn check_grammar_variable_declaration_list(&mut self, list: Node) -> bool {
        let slot = self.tree(list).slot(list.id, F::Declarations);
        let node_list = self.tree(list).list_of(slot);
        let (pos, end, trailing) = (node_list.pos, node_list.end, node_list.has_trailing_comma);
        let declarations = self.elements(list, F::Declarations);
        if trailing && !self.has_parse_diagnostics(list.file) {
            let chain = MessageChain::new(d::Trailing_comma_not_allowed, &[]);
            let diagnostic = Diagnostic::new(Some(list.file as usize), (end - 1) as u32, 1, chain);
            self.add_diagnostic(diagnostic);
            return true;
        }
        if declarations.is_empty() {
            if !self.has_parse_diagnostics(list.file) {
                let chain = MessageChain::new(d::Variable_declaration_list_cannot_be_empty, &[]);
                let diagnostic = Diagnostic::new(Some(list.file as usize), pos as u32, (end - pos) as u32, chain);
                self.add_diagnostic(diagnostic);
                return true;
            }
            return false;
        }
        let block_scope = self.node_flags(list) & 7;
        if block_scope == 4 || block_scope == 6 {
            let awaited = block_scope == 6;
            if self.kind(self.parent(list)) == k::FOR_IN_STATEMENT {
                let message = if awaited {
                    d::The_left_hand_side_of_a_for_in_statement_cannot_be_an_await_using_declaration
                } else {
                    d::The_left_hand_side_of_a_for_in_statement_cannot_be_a_using_declaration
                };
                return self.grammar_error_on_node(list, message, &[]);
            }
            if self.node_flags(list) & node_flags::AMBIENT != 0 {
                let message = if awaited {
                    d::await_using_declarations_are_not_allowed_in_ambient_contexts
                } else {
                    d::using_declarations_are_not_allowed_in_ambient_contexts
                };
                return self.grammar_error_on_node(list, message, &[]);
            }
            if awaited {
                return self.check_await_grammar(list);
            }
        }
        false
    }

    fn check_grammar_for_disallowed_block_scoped_variable_statement(&mut self, node: Node) {
        if !self.allow_block_declarations(self.parent(node)) {
            let list = self.child(node, F::DeclarationList);
            let block_scope = self.combined_node_flags(list) & 7;
            if block_scope != 0 {
                let keyword = super::declared::utf16(match block_scope {
                    1 => "let",
                    2 => "const",
                    4 => "using",
                    _ => "await using",
                });
                self.error(node, d::_0_declarations_can_only_be_declared_inside_a_block, &[&keyword]);
            }
        }
    }

    pub(crate) fn check_deferred_nodes(&mut self, context: Node) {
        // Checking a deferred node can defer more, which are checked in turn.
        let mut next = 0;
        while let Some(&node) = self.deferred_nodes.get(&context).and_then(|nodes| nodes.get(next)) {
            self.check_deferred_node(node);
            next += 1;
        }
        self.deferred_nodes.remove(&context);
    }

    pub(crate) fn check_node_deferred(&mut self, node: Node) {
        let root = self.source_file_of(node);
        if self.node_links(root).flags & 1 != 0 {
            return;
        }
        let list = self.deferred_nodes.entry(root).or_default();
        if !list.contains(&node) {
            list.push(node);
        }
    }

    fn check_deferred_node(&mut self, node: Node) {
        let save = self.current_node;
        self.current_node = node;
        self.instantiation_count = 0;
        match self.kind(node) {
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION | k::DECORATOR | k::JSX_OPENING_ELEMENT => {
                self.resolve_untyped_call(node);
            }
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                self.check_function_expression_or_object_literal_method_deferred(node);
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => self.check_accessor_declaration(node),
            k::CLASS_EXPRESSION => self.check_class_expression_deferred(node),
            k::TYPE_PARAMETER => self.check_type_parameter_deferred(node),
            k::JSX_SELF_CLOSING_ELEMENT => self.check_jsx_self_closing_element_deferred(node),
            k::JSX_ELEMENT => self.check_jsx_element_deferred(node),
            k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION | k::PARENTHESIZED_EXPRESSION => self.check_assertion_deferred(node),
            k::VOID_EXPRESSION => {
                let expression = self.expression(node);
                self.check_expression(expression, 0);
            }
            k::BINARY_EXPRESSION => {
                if self.operator(node) == k::INSTANCE_OF_KEYWORD {
                    self.resolve_untyped_call(node);
                }
            }
            _ => {}
        }
        self.current_node = save;
    }

    fn check_missing_declaration(&mut self, node: Node) {
        self.check_decorators(node);
    }
}
