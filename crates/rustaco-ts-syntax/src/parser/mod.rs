//! `namespace Parser` of the pinned TypeScript. The function names follow TypeScript's.
//!
//! The incremental parser is not ported: the worker's script snapshots give no change range
//! (`getChangeRange` returns `undefined`), so the language service parses each version in full.

mod declarations;
mod expressions;
mod jsdoc;
mod jsx;
mod lists;
mod reuse;
mod statements;
mod types;

use std::collections::HashSet;

use crate::ast::{FORCED_MODULE, bits, flags, NodeId, NodeList, Tree, LIST_BIT};
use crate::chars;
use crate::diagnostic::{Diagnostic, Message};
use crate::diagnostics as d;
use crate::kind as k;
use crate::scanner::{is_keyword, token_is_identifier_or_keyword, token_to_string, Scanner, ScannerState};
use crate::schema::F;

/// `ScriptKind`
pub const SCRIPT_KIND_JS: u8 = 1;
pub const SCRIPT_KIND_JSX: u8 = 2;
pub const SCRIPT_KIND_TS: u8 = 3;
pub const SCRIPT_KIND_TSX: u8 = 4;
pub const SCRIPT_KIND_JSON: u8 = 6;

#[derive(Clone, Copy, Debug)]
pub struct ParseOptions {
    /// `ScriptTarget`; 99 is ESNext.
    pub language_version: u32,
    /// `ScriptKind`, or 0 to take it from the file name.
    pub script_kind: u8,
    pub module_detection: ModuleDetection,
}

/// Which files are modules: `setExternalModuleIndicator`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum ModuleDetection {
    /// By their imports and exports only, as `createSourceFile` and `moduleDetection: legacy` do.
    #[default]
    Syntax,
    /// `moduleDetection: auto`, the language service's default: also a JSX tag under `jsx: react-jsx`
    /// and the extensions `.cjs`, `.cts`, `.mjs` and `.mts`.
    Auto { react_jsx: bool },
    /// `moduleDetection: force`: every file that is not a declaration file.
    Force,
}

impl Default for ParseOptions {
    fn default() -> Self {
        ParseOptions { language_version: 99, script_kind: 0, module_detection: ModuleDetection::Syntax }
    }
}

fn script_kind_of(file_name: &str) -> u8 {
    let lower = file_name.to_ascii_lowercase();
    match lower.rfind('.').map(|i| &lower[i..]) {
        Some(".js" | ".cjs" | ".mjs") => SCRIPT_KIND_JS,
        Some(".jsx") => SCRIPT_KIND_JSX,
        Some(".tsx") => SCRIPT_KIND_TSX,
        Some(".json") => SCRIPT_KIND_JSON,
        _ => SCRIPT_KIND_TS,
    }
}

fn is_declaration_file_name(file_name: &str) -> bool {
    if [".d.ts", ".d.cts", ".d.mts"].iter().any(|e| file_name.ends_with(e)) {
        return true;
    }
    if file_name.ends_with(".ts") {
        let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
        return base.contains(".d.");
    }
    false
}

/// Parses a file as `ts.createSourceFile(fileName, text, languageVersion, true)` does.
/// JSON files are not supported: no editor model is given `ScriptKind.JSON` by the worker.
pub fn parse_source_file(file_name: &str, text: &[u16], options: ParseOptions) -> Tree {
    let script_kind = if options.script_kind != 0 { options.script_kind } else { script_kind_of(file_name) };
    let jsx_variant = matches!(script_kind, SCRIPT_KIND_TSX | SCRIPT_KIND_JSX | SCRIPT_KIND_JS | SCRIPT_KIND_JSON);
    let mut parser = Parser::new(text, options.language_version, jsx_variant);
    parser.tree.script_kind = script_kind;
    parser.tree.language_version = options.language_version;
    parser.tree.is_declaration_file = is_declaration_file_name(file_name);
    parser.module_detection = options.module_detection;
    parser.module_extension = [".cjs", ".cts", ".mjs", ".mts"].iter().any(|e| file_name.ends_with(e));
    parser.context_flags = match script_kind {
        SCRIPT_KIND_JS | SCRIPT_KIND_JSX => flags::JAVASCRIPT_FILE,
        SCRIPT_KIND_JSON => flags::JAVASCRIPT_FILE | flags::JSON_FILE,
        _ => 0,
    };
    parser.parse_source_file_worker();
    parser.tree
}

pub(crate) struct Parser<'a> {
    scan: Scanner<'a>,
    text: &'a [u16],
    tree: Tree,
    token: u16,
    context_flags: u32,
    parsing_context: u32,
    parse_error_before_next_finished_node: bool,
    source_flags: u32,
    jsx_variant: bool,
    language_version: u32,
    module_detection: ModuleDetection,
    module_extension: bool,
    not_parenthesized_arrow: HashSet<usize>,
    has_deprecated_tag: bool,
    /// The tags of the doc comment being parsed.
    doc_tags: Vec<NodeId>,
    /// Outside every function body.
    top_level: bool,
    /// Set while `reparse_top_level_await` reuses nodes of the first parse.
    cursor: Option<reuse::SyntaxCursor>,
    /// Nodes that may not be reused.
    intersecting: HashSet<NodeId>,
}

struct Speculation {
    token: u16,
    diagnostics: usize,
    error_before_next: bool,
    scanner: ScannerState,
}

impl<'a> Parser<'a> {
    fn new(text: &'a [u16], language_version: u32, jsx_variant: bool) -> Self {
        Parser {
            scan: Scanner::new(text, language_version, jsx_variant),
            text,
            tree: Tree::default(),
            token: k::UNKNOWN,
            context_flags: 0,
            parsing_context: 0,
            parse_error_before_next_finished_node: false,
            source_flags: 0,
            jsx_variant,
            module_detection: ModuleDetection::Syntax,
            module_extension: false,
            language_version,
            not_parenthesized_arrow: HashSet::new(),
            has_deprecated_tag: false,
            doc_tags: Vec::new(),
            top_level: true,
            cursor: None,
            intersecting: HashSet::new(),
        }
    }

    // ---- the source file ----

    fn parse_source_file_worker(&mut self) {
        if self.tree.is_declaration_file {
            self.context_flags |= flags::AMBIENT;
        }
        self.source_flags = self.context_flags;
        self.next_token();
        let statements = self.parse_list(lists::SOURCE_ELEMENTS, Self::parse_statement);
        debug_assert_eq!(self.token, k::END_OF_FILE_TOKEN);
        let end_has_js_doc = self.has_preceding_js_doc_comment();
        let end_of_file_token = self.parse_token_node();
        let end_of_file_token = self.with_js_doc(end_of_file_token, end_has_js_doc);
        let root = self.tree.alloc(k::SOURCE_FILE);
        self.tree.set(root, F::Statements, statements);
        self.tree.set(root, F::EndOfFileToken, end_of_file_token);
        {
            let flags = self.source_flags;
            let length = self.text.len() as u32;
            let node = self.tree.node_mut(root);
            node.flags = flags;
            node.pos = 0;
            node.end = length;
        }
        self.tree.root = root;
        self.tree.external_module_indicator = self.external_module_indicator(root);
        if !self.tree.is_declaration_file && self.tree.external_module_indicator != 0 && self.contains_await(root) {
            self.reparse_top_level_await();
            self.tree.external_module_indicator = self.external_module_indicator(self.tree.root);
        }
        crate::pragmas::process(self.text, &mut self.tree);
        self.tree.comment_directives = std::mem::take(&mut self.scan.comment_directives);
        self.tree.set_parents();
    }

    /// The `setExternalModuleIndicator` of the options.
    fn external_module_indicator(&self, root: NodeId) -> NodeId {
        let probably = self.probably_external_module(root);
        let may_force = probably == 0 && !self.tree.is_declaration_file;
        match self.module_detection {
            ModuleDetection::Auto { react_jsx } if probably == 0 => {
                let tag = if react_jsx && !self.tree.is_declaration_file { self.find_jsx_tag(root) } else { 0 };
                if tag == 0 && may_force && self.module_extension {
                    FORCED_MODULE
                } else {
                    tag
                }
            }
            ModuleDetection::Force if may_force => FORCED_MODULE,
            _ => probably,
        }
    }

    /// `walkTreeForJSXTags`
    fn find_jsx_tag(&self, id: NodeId) -> NodeId {
        if self.hides_jsx(id) {
            return 0;
        }
        if matches!(self.tree.kind(id), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_FRAGMENT) {
            return id;
        }
        let mut found = 0;
        self.tree.for_each_child(id, &mut |child| {
            found = self.find_jsx_tag(child);
            found != 0
        });
        found
    }

    /// Whether TypeScript's factory gives the node transform flags without `ContainsJsx`, so that
    /// `walkTreeForJSXTags` does not look inside it: types, and declarations that emit nothing.
    fn hides_jsx(&self, id: NodeId) -> bool {
        let kind = self.tree.kind(id);
        let declared = || self.has_modifier(self.tree.slot(id, F::Modifiers), k::DECLARE_KEYWORD);
        match kind {
            k::TYPE_PREDICATE..=k::IMPORT_TYPE
            | k::TYPE_PARAMETER
            | k::PROPERTY_SIGNATURE
            | k::METHOD_SIGNATURE
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION => true,
            k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR => self.tree.child(id, F::Body) == 0,
            k::FUNCTION_DECLARATION => self.tree.child(id, F::Body) == 0 || declared(),
            k::VARIABLE_STATEMENT | k::CLASS_DECLARATION | k::MODULE_DECLARATION => declared(),
            k::PARAMETER => {
                let name = self.tree.child(id, F::Name);
                self.tree.kind(name) == k::IDENTIFIER && crate::scanner::eq_str(self.tree.text(name), "this")
            }
            _ => false,
        }
    }

    /// `isFileProbablyExternalModule`
    fn probably_external_module(&self, root: NodeId) -> NodeId {
        for &statement in self.tree.elements(root, F::Statements) {
            let kind = self.tree.kind(statement);
            // `canHaveModifiers` leaves out these two, whatever modifiers they were given.
            let is_indicator = !matches!(kind, k::MISSING_DECLARATION | k::NAMESPACE_EXPORT_DECLARATION)
                && self.has_modifier(self.tree.slot(statement, F::Modifiers), k::EXPORT_KEYWORD)
                || (kind == k::IMPORT_EQUALS_DECLARATION && self.tree.kind(self.tree.child(statement, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE)
                || matches!(kind, k::IMPORT_DECLARATION | k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION);
            if is_indicator {
                return statement;
            }
        }
        if self.tree.flags(root) & flags::POSSIBLY_CONTAINS_IMPORT_META != 0 {
            return self.find_import_meta(root);
        }
        0
    }

    fn find_import_meta(&self, id: NodeId) -> NodeId {
        let node = self.tree.node(id);
        if node.kind == k::META_PROPERTY
            && node.aux == u32::from(k::IMPORT_KEYWORD)
            && crate::scanner::eq_str(self.tree.text(self.tree.child(id, F::Name)), "meta")
        {
            return id;
        }
        let mut found = 0;
        self.tree.for_each_child(id, &mut |child| {
            found = self.find_import_meta(child);
            found != 0
        });
        found
    }

    /// The `ContainsPossibleTopLevelAwait` transform flag: whether an identifier `await` is in
    /// the subtree, at a place whose flag TypeScript's node factory passes up to the parents.
    fn contains_await(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        let kind = node.kind;
        if kind == k::IDENTIFIER {
            return crate::scanner::eq_str(self.tree.text(id), "await");
        }
        if matches!(
            kind,
            k::ENUM_DECLARATION
                | k::MODULE_DECLARATION
                | k::IMPORT_EQUALS_DECLARATION
                | k::IMPORT_DECLARATION
                | k::IMPORT_CLAUSE
                | k::NAMESPACE_IMPORT
                | k::NAMESPACE_EXPORT
                | k::NAMED_IMPORTS
                | k::IMPORT_SPECIFIER
                | k::EXPORT_ASSIGNMENT
                | k::EXPORT_DECLARATION
                | k::NAMED_EXPORTS
                | k::EXPORT_SPECIFIER
                | k::EXTERNAL_MODULE_REFERENCE
                | k::INTERFACE_DECLARATION
                | k::TYPE_ALIAS_DECLARATION
                | k::IMPORT_TYPE
        ) {
            return false;
        }
        let ambient = self.has_modifier(self.tree.slot(id, F::Modifiers), k::DECLARE_KEYWORD);
        if ambient && matches!(kind, k::VARIABLE_STATEMENT | k::CLASS_DECLARATION | k::FUNCTION_DECLARATION | k::PROPERTY_DECLARATION) {
            return false;
        }
        let function_like = matches!(
            kind,
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR
        );
        if function_like && kind != k::ARROW_FUNCTION && kind != k::FUNCTION_EXPRESSION && self.tree.child(id, F::Body) == 0 {
            return false;
        }
        let name_field = match kind {
            k::PARAMETER
            | k::PROPERTY_DECLARATION
            | k::METHOD_DECLARATION
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_EXPRESSION
            | k::CLASS_EXPRESSION
            | k::VARIABLE_DECLARATION
            | k::FUNCTION_DECLARATION
            | k::CLASS_DECLARATION
            | k::NAMESPACE_EXPORT_DECLARATION
            | k::PROPERTY_ASSIGNMENT
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::PROPERTY_ACCESS_EXPRESSION => Some(F::Name),
            k::BINDING_ELEMENT => Some(F::PropertyName),
            k::QUALIFIED_NAME => Some(F::Right),
            _ => None,
        };
        let name = name_field.map_or(0, |f| self.tree.child(id, f));
        // A binding element's own name does not count either.
        let second_name = if kind == k::BINDING_ELEMENT { self.tree.child(id, F::Name) } else { 0 };
        let body = if function_like { self.tree.child(id, F::Body) } else { 0 };
        // Modifiers that the parser assigns after the factory has made the node add no flags.
        let late_modifiers = if matches!(
            kind,
            k::MISSING_DECLARATION
                | k::PROPERTY_ASSIGNMENT
                | k::SHORTHAND_PROPERTY_ASSIGNMENT
                | k::NAMESPACE_EXPORT_DECLARATION
                | k::CLASS_STATIC_BLOCK_DECLARATION
        ) {
            self.tree.slot(id, F::Modifiers)
        } else {
            0
        };
        let late: Vec<NodeId> = if late_modifiers == 0 { Vec::new() } else { self.tree.list_of(late_modifiers).nodes.clone() };
        let mut found = false;
        self.tree.for_each_child(id, &mut |child| {
            let child_kind = self.tree.kind(child);
            let hidden = child == body
                || ((child == name || child == second_name) && child_kind == k::IDENTIFIER)
                || late.contains(&child)
                // Kinds whose subtree exclusions drop the flag.
                || (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&child_kind)
                || matches!(
                    child_kind,
                    k::MODULE_DECLARATION
                        | k::ARROW_FUNCTION
                        | k::FUNCTION_EXPRESSION
                        | k::FUNCTION_DECLARATION
                        | k::CONSTRUCTOR
                        | k::TYPE_PARAMETER
                        | k::PROPERTY_SIGNATURE
                        | k::METHOD_SIGNATURE
                        | k::CALL_SIGNATURE
                        | k::CONSTRUCT_SIGNATURE
                        | k::INDEX_SIGNATURE
                        | k::INTERFACE_DECLARATION
                        | k::TYPE_ALIAS_DECLARATION
                );
            found = !hidden && self.contains_await(child);
            found
        });
        found
    }

    /// `reparseTopLevelAwait`: in a module, statements that name `await` are parsed again in an
    /// await context.
    fn reparse_top_level_await(&mut self) {
        let old_root = self.tree.root;
        let old_list = self.tree.slot(old_root, F::Statements);
        let old: Vec<NodeId> = self.tree.list_of(old_list).nodes.clone();
        let (list_pos, list_end) = (self.tree.list_of(old_list).pos, self.tree.list_of(old_list).end);
        let saved_diagnostics = std::mem::take(&mut self.tree.parse_diagnostics);
        let contains: Vec<bool> = old
            .iter()
            .map(|&s| self.tree.flags(s) & flags::AWAIT_CONTEXT == 0 && self.contains_await(s))
            .collect();
        let next_with = |from: usize| (from..old.len()).find(|&i| contains[i]);
        let next_without = |from: usize| (from..old.len()).find(|&i| !contains[i]);
        self.start_reuse(old_root);
        let mut statements: Vec<NodeId> = Vec::new();
        let mut pos = Some(0usize);
        let mut start = next_with(0);
        while let Some(first) = start {
            let from = pos.unwrap_or(0);
            let prev_pos = self.tree.node(old[from]).pos;
            let next_pos = self.tree.node(old[first]).pos;
            statements.extend_from_slice(&old[from..first]);
            pos = next_without(first);
            if let Some(diagnostic_start) = saved_diagnostics.iter().position(|d| d.start >= prev_pos) {
                let diagnostic_end = saved_diagnostics[diagnostic_start..]
                    .iter()
                    .position(|d| d.start >= next_pos)
                    .map(|i| i + diagnostic_start);
                let range = &saved_diagnostics[diagnostic_start..diagnostic_end.unwrap_or(saved_diagnostics.len())];
                self.tree.parse_diagnostics.extend_from_slice(range);
            }
            // Speculation of kind `Reparse`: the diagnostics stay.
            let saved_token = self.token;
            let saved_error = self.parse_error_before_next_finished_node;
            let saved_scanner = self.scan.save();
            let saved_context = self.context_flags;
            self.context_flags |= flags::AWAIT_CONTEXT;
            self.scan.reset_token_state(next_pos as usize);
            self.next_token();
            while self.token != k::END_OF_FILE_TOKEN {
                let start_pos = self.scan.full_start_pos;
                let statement = self.parse_list_element(lists::SOURCE_ELEMENTS, Self::parse_statement);
                statements.push(statement);
                if start_pos == self.scan.full_start_pos {
                    self.next_token();
                }
                if let Some(i) = pos {
                    let non_await_pos = self.tree.node(old[i]).pos;
                    let end = self.tree.node(statement).end;
                    if end == non_await_pos {
                        break;
                    }
                    if end > non_await_pos {
                        pos = next_without(i + 1);
                    }
                }
            }
            self.context_flags = saved_context;
            self.token = saved_token;
            self.parse_error_before_next_finished_node = saved_error;
            self.scan.restore(saved_scanner);
            start = pos.and_then(next_with);
        }
        if let Some(rest) = pos {
            let prev_pos = self.tree.node(old[rest]).pos;
            statements.extend_from_slice(&old[rest..]);
            if let Some(diagnostic_start) = saved_diagnostics.iter().position(|d| d.start >= prev_pos) {
                self.tree.parse_diagnostics.extend_from_slice(&saved_diagnostics[diagnostic_start..]);
            }
        }
        self.cursor = None;
        let new_list = self.tree.add_list(NodeList { pos: list_pos, end: list_end, has_trailing_comma: false, is_missing: false, nodes: statements });
        self.tree.set(old_root, F::Statements, new_list);
    }

    // ---- context ----

    fn set_context_flag(&mut self, value: bool, flag: u32) {
        if value {
            self.context_flags |= flag;
        } else {
            self.context_flags &= !flag;
        }
    }

    fn outside<T>(&mut self, context: u32, f: impl FnOnce(&mut Self) -> T) -> T {
        let to_clear = context & self.context_flags;
        if to_clear != 0 {
            self.set_context_flag(false, to_clear);
            let result = f(self);
            self.set_context_flag(true, to_clear);
            return result;
        }
        f(self)
    }

    fn inside<T>(&mut self, context: u32, f: impl FnOnce(&mut Self) -> T) -> T {
        let to_set = context & !self.context_flags;
        if to_set != 0 {
            self.set_context_flag(true, to_set);
            let result = f(self);
            self.set_context_flag(false, to_set);
            return result;
        }
        f(self)
    }

    fn allow_in_and<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.outside(flags::DISALLOW_IN_CONTEXT, f)
    }
    fn disallow_in_and<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.inside(flags::DISALLOW_IN_CONTEXT, f)
    }
    fn allow_conditional_types_and<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.outside(flags::DISALLOW_CONDITIONAL_TYPES_CONTEXT, f)
    }
    fn disallow_conditional_types_and<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.inside(flags::DISALLOW_CONDITIONAL_TYPES_CONTEXT, f)
    }

    fn in_context(&self, flag: u32) -> bool {
        self.context_flags & flag != 0
    }
    fn in_yield_context(&self) -> bool {
        self.in_context(flags::YIELD_CONTEXT)
    }
    fn in_await_context(&self) -> bool {
        self.in_context(flags::AWAIT_CONTEXT)
    }
    fn in_decorator_context(&self) -> bool {
        self.in_context(flags::DECORATOR_CONTEXT)
    }
    fn in_disallow_in_context(&self) -> bool {
        self.in_context(flags::DISALLOW_IN_CONTEXT)
    }

    // ---- diagnostics ----

    /// Returns the index of the new diagnostic, if one was added.
    fn parse_error_at_position(&mut self, start: usize, length: usize, message: Message, args: &[&[u16]]) -> Option<usize> {
        let mut result = None;
        if self.tree.parse_diagnostics.last().is_none_or(|last| last.start != start as u32) {
            let diagnostic = self.detached_diagnostic(start, length, message, args);
            self.tree.parse_diagnostics.push(diagnostic);
            result = Some(self.tree.parse_diagnostics.len() - 1);
        }
        self.parse_error_before_next_finished_node = true;
        result
    }

    fn detached_diagnostic(&self, start: usize, length: usize, message: Message, args: &[&[u16]]) -> Diagnostic {
        let length = if start + length > self.text.len() { self.text.len().saturating_sub(start) } else { length };
        Diagnostic::new(start as u32, length as u32, message, args)
    }

    fn add_related(&mut self, index: Option<usize>, related: Diagnostic) {
        if let Some(i) = index {
            self.tree.parse_diagnostics[i].related.push(related);
        }
    }

    fn parse_error_at(&mut self, start: usize, end: usize, message: Message, args: &[&[u16]]) -> Option<usize> {
        self.parse_error_at_position(start, end.saturating_sub(start), message, args)
    }

    fn parse_error_at_node(&mut self, node: NodeId, message: Message, args: &[&[u16]]) -> Option<usize> {
        let (pos, end) = (self.tree.node(node).pos as usize, self.tree.node(node).end as usize);
        self.parse_error_at(pos, end, message, args)
    }

    fn parse_error_at_current_token(&mut self, message: Message, args: &[&[u16]]) -> Option<usize> {
        let (start, end) = (self.scan.token_start, self.scan.pos);
        self.parse_error_at(start, end, message, args)
    }

    fn error_expected(&mut self, token: u16) -> Option<usize> {
        let text = crate::utf16(token_to_string(token));
        self.parse_error_at_current_token(d::_0_expected, &[&text])
    }

    fn drain_scan_errors(&mut self) {
        if self.scan.errors.is_empty() {
            return;
        }
        for error in std::mem::take(&mut self.scan.errors) {
            match &error.arg {
                Some(arg) => self.parse_error_at_position(error.pos, error.length, error.message, &[arg]),
                None => self.parse_error_at_position(error.pos, error.length, error.message, &[]),
            };
        }
    }

    // ---- tokens ----

    fn scanned(&mut self, token: u16) -> u16 {
        self.drain_scan_errors();
        self.token = token;
        token
    }

    fn next_token_without_check(&mut self) -> u16 {
        let token = self.scan.scan();
        self.scanned(token)
    }

    fn next_token(&mut self) -> u16 {
        if is_keyword(self.token) && (self.scan.has_unicode_escape() || self.scan.has_extended_unicode_escape()) {
            let (start, end) = (self.scan.token_start, self.scan.pos);
            self.parse_error_at(start, end, d::Keywords_cannot_contain_escape_characters, &[]);
        }
        self.next_token_without_check()
    }

    fn next_token_js_doc(&mut self) -> u16 {
        let token = self.scan.scan_js_doc_token();
        self.scanned(token)
    }

    fn next_js_doc_comment_text_token(&mut self, in_backticks: bool) -> u16 {
        let token = self.scan.scan_js_doc_comment_text_token(in_backticks);
        self.scanned(token)
    }

    fn re_scan_greater_token(&mut self) -> u16 {
        let token = self.scan.re_scan_greater_token();
        self.scanned(token)
    }

    fn re_scan_slash_token(&mut self) -> u16 {
        let token = self.scan.re_scan_slash_token();
        self.scanned(token)
    }

    fn re_scan_template_token(&mut self, is_tagged_template: bool) -> u16 {
        let token = self.scan.re_scan_template_token(is_tagged_template);
        self.scanned(token)
    }

    fn re_scan_jsx_token(&mut self) -> u16 {
        let token = self.scan.re_scan_jsx_token();
        self.scanned(token)
    }

    fn re_scan_less_than_token(&mut self) -> u16 {
        let token = self.scan.re_scan_less_than_token();
        self.scanned(token)
    }

    fn re_scan_hash_token(&mut self) -> u16 {
        let token = self.scan.re_scan_hash_token();
        self.scanned(token)
    }

    fn scan_jsx_identifier(&mut self) -> u16 {
        let token = self.scan.scan_jsx_identifier();
        self.scanned(token)
    }

    fn scan_jsx_text(&mut self) -> u16 {
        let token = self.scan.scan_jsx_token();
        self.scanned(token)
    }

    fn scan_jsx_attribute_value(&mut self) -> u16 {
        let token = self.scan.scan_jsx_attribute_value();
        self.scanned(token)
    }

    // ---- speculation ----

    fn speculation_start(&self) -> Speculation {
        Speculation {
            token: self.token,
            diagnostics: self.tree.parse_diagnostics.len(),
            error_before_next: self.parse_error_before_next_finished_node,
            scanner: self.scan.save(),
        }
    }

    fn rewind(&mut self, saved: Speculation) {
        self.token = saved.token;
        self.tree.parse_diagnostics.truncate(saved.diagnostics);
        self.parse_error_before_next_finished_node = saved.error_before_next;
        self.scan.restore(saved.scanner);
    }

    fn look_ahead<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.speculation_start();
        let result = f(self);
        self.rewind(saved);
        result
    }

    fn try_parse<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let saved = self.speculation_start();
        let result = f(self);
        if result.is_none() {
            self.rewind(saved);
        }
        result
    }

    fn try_parse_bool(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        self.try_parse(|p| f(p).then_some(())).is_some()
    }

    // ---- identifiers and expected tokens ----

    fn is_binding_identifier(&self) -> bool {
        self.token == k::IDENTIFIER || self.token > k::WITH_KEYWORD
    }

    fn is_identifier(&self) -> bool {
        if self.token == k::IDENTIFIER {
            return true;
        }
        if self.token == k::YIELD_KEYWORD && self.in_yield_context() {
            return false;
        }
        if self.token == k::AWAIT_KEYWORD && self.in_await_context() {
            return false;
        }
        self.token > k::WITH_KEYWORD
    }

    fn parse_expected(&mut self, kind: u16) -> bool {
        self.parse_expected_with(kind, None, true)
    }

    fn parse_expected_with(&mut self, kind: u16, message: Option<Message>, should_advance: bool) -> bool {
        if self.token == kind {
            if should_advance {
                self.next_token();
            }
            return true;
        }
        match message {
            Some(message) => {
                self.parse_error_at_current_token(message, &[]);
            }
            None => {
                self.error_expected(kind);
            }
        }
        false
    }

    fn parse_optional(&mut self, token: u16) -> bool {
        if self.token == token {
            self.next_token();
            return true;
        }
        false
    }

    fn parse_optional_token(&mut self, token: u16) -> NodeId {
        if self.token == token {
            self.parse_token_node()
        } else {
            0
        }
    }

    fn parse_expected_token(&mut self, token: u16) -> NodeId {
        let text = crate::utf16(token_to_string(token));
        self.parse_expected_token_with(token, d::_0_expected, &text)
    }

    fn parse_expected_token_with(&mut self, token: u16, message: Message, arg: &[u16]) -> NodeId {
        match self.parse_optional_token(token) {
            0 => self.create_missing_node(token, false, Some(message), &[arg]),
            node => node,
        }
    }

    fn parse_token_node(&mut self) -> NodeId {
        let pos = self.node_pos();
        let kind = self.token;
        self.next_token();
        let node = self.tree.alloc(kind);
        self.finish(node, pos)
    }

    fn can_parse_semicolon(&self) -> bool {
        self.token == k::SEMICOLON_TOKEN
            || self.token == k::CLOSE_BRACE_TOKEN
            || self.token == k::END_OF_FILE_TOKEN
            || self.scan.has_preceding_line_break()
    }

    fn try_parse_semicolon(&mut self) -> bool {
        if !self.can_parse_semicolon() {
            return false;
        }
        if self.token == k::SEMICOLON_TOKEN {
            self.next_token();
        }
        true
    }

    fn parse_semicolon(&mut self) -> bool {
        self.try_parse_semicolon() || self.parse_expected(k::SEMICOLON_TOKEN)
    }

    fn parse_expected_matching_brackets(&mut self, open: u16, close: u16, open_parsed: bool, open_position: usize) {
        if self.token == close {
            self.next_token();
            return;
        }
        let last_error = self.error_expected(close);
        if !open_parsed {
            return;
        }
        if last_error.is_some() {
            let related = self.detached_diagnostic(
                open_position,
                1,
                d::The_parser_expected_to_find_a_1_to_match_the_0_token_here,
                &[&crate::utf16(token_to_string(open)), &crate::utf16(token_to_string(close))],
            );
            self.add_related(last_error, related);
        }
    }

    // ---- nodes ----

    fn node_pos(&self) -> usize {
        self.scan.full_start_pos
    }

    fn has_preceding_js_doc_comment(&self) -> bool {
        self.scan.has_preceding_jsdoc_comment()
    }

    /// A new node with the given children; [`Self::finish`] gives it its range.
    fn make(&mut self, kind: u16, children: &[(F, u32)]) -> NodeId {
        let node = self.tree.alloc(kind);
        for &(field, value) in children {
            self.tree.set(node, field, value);
        }
        node
    }

    fn finish(&mut self, node: NodeId, pos: usize) -> NodeId {
        let end = self.scan.full_start_pos;
        self.finish_end(node, pos, end)
    }

    fn finish_end(&mut self, id: NodeId, pos: usize, end: usize) -> NodeId {
        let context = self.context_flags;
        let error = std::mem::take(&mut self.parse_error_before_next_finished_node);
        let node = self.tree.node_mut(id);
        node.pos = pos as u32;
        node.end = end as u32;
        node.flags |= context;
        if error {
            node.flags |= flags::THIS_NODE_HAS_ERROR;
        }
        id
    }

    fn set_range(&mut self, id: NodeId, pos: usize, end: usize) {
        let node = self.tree.node_mut(id);
        node.pos = pos as u32;
        node.end = end as u32;
    }

    fn add_flags(&mut self, id: NodeId, flags: u32) {
        self.tree.node_mut(id).flags |= flags;
    }

    fn set_aux(&mut self, id: NodeId, aux: u32) {
        self.tree.node_mut(id).aux = aux;
    }

    fn set_bits(&mut self, id: NodeId, value: u16, on: bool) {
        if on {
            self.tree.node_mut(id).bits |= value;
        }
    }

    fn set_text(&mut self, id: NodeId, text: &[u16]) {
        let atom = self.tree.atoms.intern(text);
        self.tree.node_mut(id).text = atom;
    }

    fn node_is_missing(&self, id: NodeId) -> bool {
        if id == 0 {
            return true;
        }
        let node = self.tree.node(id);
        node.pos == node.end && node.kind != k::END_OF_FILE_TOKEN
    }

    /// A node array that ends at the next token.
    fn node_array(&mut self, nodes: Vec<NodeId>, pos: usize) -> u32 {
        let end = self.scan.full_start_pos;
        self.node_array_range(nodes, pos as i32, end as i32, false)
    }

    fn node_array_range(&mut self, nodes: Vec<NodeId>, pos: i32, end: i32, has_trailing_comma: bool) -> u32 {
        self.tree.add_list(NodeList { pos, end, has_trailing_comma, is_missing: false, nodes })
    }

    /// An array that the node factory makes from a plain one, with no range.
    fn synthetic_array(&mut self, nodes: Vec<NodeId>) -> u32 {
        self.node_array_range(nodes, -1, -1, false)
    }

    fn missing_list(&mut self) -> u32 {
        let pos = self.node_pos() as i32;
        let list = self.node_array_range(Vec::new(), pos, pos, false);
        let end = self.scan.full_start_pos as i32;
        let entry = &mut self.tree.lists[(list & !LIST_BIT) as usize];
        entry.end = end;
        entry.is_missing = true;
        list
    }

    fn is_missing_list(&self, list: u32) -> bool {
        list != 0 && self.tree.list_of(list).is_missing
    }

    fn create_missing_node(&mut self, kind: u16, report_at_current_position: bool, message: Option<Message>, args: &[&[u16]]) -> NodeId {
        if report_at_current_position {
            if let Some(message) = message {
                let start = self.scan.full_start_pos;
                self.parse_error_at_position(start, 0, message, args);
            }
        } else if let Some(message) = message {
            self.parse_error_at_current_token(message, args);
        }
        let pos = self.node_pos();
        let node = self.tree.alloc(kind);
        if kind == k::IDENTIFIER || (k::NO_SUBSTITUTION_TEMPLATE_LITERAL..=k::TEMPLATE_TAIL).contains(&kind) || kind == k::NUMERIC_LITERAL || kind == k::STRING_LITERAL {
            self.set_text(node, &[]);
            if (k::NO_SUBSTITUTION_TEMPLATE_LITERAL..=k::TEMPLATE_TAIL).contains(&kind) {
                let empty = self.tree.atoms.intern(&[]);
                self.tree.node_mut(node).raw = empty;
            }
        }
        self.finish(node, pos)
    }

    /// An identifier node with `text` as its name (`escapeLeadingUnderscores`).
    fn new_identifier(&mut self, text: &[u16]) -> NodeId {
        let node = self.tree.alloc(k::IDENTIFIER);
        if text.len() >= 2 && text[0] == u16::from(b'_') && text[1] == u16::from(b'_') {
            let mut escaped = vec![u16::from(b'_')];
            escaped.extend_from_slice(text);
            self.set_text(node, &escaped);
        } else {
            self.set_text(node, text);
        }
        node
    }

    fn create_identifier(&mut self, is_identifier: bool, message: Option<Message>, private_identifier_message: Option<Message>) -> NodeId {
        if is_identifier {
            let pos = if self.scan.has_preceding_jsdoc_leading_asterisks() { self.scan.token_start } else { self.node_pos() };
            let text = self.scan.token_value.clone();
            let extended = self.scan.has_extended_unicode_escape();
            self.next_token_without_check();
            let node = self.new_identifier(&text);
            if extended {
                self.add_flags(node, flags::IDENTIFIER_HAS_EXTENDED_UNICODE_ESCAPE);
            }
            return self.finish(node, pos);
        }
        if self.token == k::PRIVATE_IDENTIFIER {
            let message = private_identifier_message.unwrap_or(d::Private_identifiers_are_not_allowed_outside_class_bodies);
            self.parse_error_at_current_token(message, &[]);
            return self.create_identifier(true, None, None);
        }
        if self.token == k::UNKNOWN && self.try_parse_bool(|p| p.scan.re_scan_invalid_identifier() == k::IDENTIFIER) {
            self.drain_scan_errors();
            return self.create_identifier(true, None, None);
        }
        let report_at_current_position = self.token == k::END_OF_FILE_TOKEN;
        let is_reserved_word = self.scan.is_reserved_word();
        let msg_arg = self.scan.token_text().to_vec();
        let default_message = if is_reserved_word {
            d::Identifier_expected_0_is_a_reserved_word_that_cannot_be_used_here
        } else {
            d::Identifier_expected
        };
        self.create_missing_node(k::IDENTIFIER, report_at_current_position, Some(message.unwrap_or(default_message)), &[&msg_arg])
    }

    fn parse_binding_identifier(&mut self, private_identifier_message: Option<Message>) -> NodeId {
        let is = self.is_binding_identifier();
        self.create_identifier(is, None, private_identifier_message)
    }

    fn parse_identifier(&mut self) -> NodeId {
        let is = self.is_identifier();
        self.create_identifier(is, None, None)
    }

    fn parse_identifier_message(&mut self, message: Message) -> NodeId {
        let is = self.is_identifier();
        self.create_identifier(is, Some(message), None)
    }

    fn parse_identifier_name(&mut self) -> NodeId {
        self.create_identifier(token_is_identifier_or_keyword(self.token), None, None)
    }

    fn parse_identifier_name_error_on_unicode_escape_sequence(&mut self) -> NodeId {
        if self.scan.has_unicode_escape() || self.scan.has_extended_unicode_escape() {
            self.parse_error_at_current_token(d::Unicode_escape_sequence_cannot_appear_here, &[]);
        }
        self.create_identifier(token_is_identifier_or_keyword(self.token), None, None)
    }

    fn is_literal_property_name(&self) -> bool {
        token_is_identifier_or_keyword(self.token)
            || matches!(self.token, k::STRING_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL)
    }

    fn parse_property_name(&mut self) -> NodeId {
        if matches!(self.token, k::STRING_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL) {
            return self.parse_literal_node();
        }
        if self.token == k::OPEN_BRACKET_TOKEN {
            return self.parse_computed_property_name();
        }
        if self.token == k::PRIVATE_IDENTIFIER {
            return self.parse_private_identifier();
        }
        self.parse_identifier_name()
    }

    fn parse_computed_property_name(&mut self) -> NodeId {
        let pos = self.node_pos();
        self.parse_expected(k::OPEN_BRACKET_TOKEN);
        let expression = self.allow_in_and(Self::parse_expression);
        self.parse_expected(k::CLOSE_BRACKET_TOKEN);
        let node = self.make(k::COMPUTED_PROPERTY_NAME, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn parse_private_identifier(&mut self) -> NodeId {
        let pos = self.node_pos();
        let node = self.tree.alloc(k::PRIVATE_IDENTIFIER);
        let text = self.scan.token_value.clone();
        self.set_text(node, &text);
        self.next_token();
        self.finish(node, pos)
    }

    // ---- modifiers ----

    fn has_modifier(&self, modifiers: u32, kind: u16) -> bool {
        modifiers != 0 && self.tree.list_of(modifiers).nodes.iter().any(|&m| self.tree.kind(m) == kind)
    }

    fn next_token_is_on_same_line_and_can_follow_modifier(&mut self) -> bool {
        self.next_token();
        if self.scan.has_preceding_line_break() {
            return false;
        }
        self.can_follow_modifier()
    }

    fn next_token_can_follow_modifier(&mut self) -> bool {
        match self.token {
            k::CONST_KEYWORD => self.next_token() == k::ENUM_KEYWORD,
            k::EXPORT_KEYWORD => {
                self.next_token();
                if self.token == k::DEFAULT_KEYWORD {
                    return self.look_ahead(Self::next_token_can_follow_default_keyword);
                }
                if self.token == k::TYPE_KEYWORD {
                    return self.look_ahead(|p| {
                        p.next_token();
                        p.can_follow_export_modifier()
                    });
                }
                self.can_follow_export_modifier()
            }
            k::DEFAULT_KEYWORD => self.next_token_can_follow_default_keyword(),
            k::STATIC_KEYWORD => {
                self.next_token();
                self.can_follow_modifier()
            }
            k::GET_KEYWORD | k::SET_KEYWORD => {
                self.next_token();
                self.token == k::OPEN_BRACKET_TOKEN || self.is_literal_property_name()
            }
            _ => self.next_token_is_on_same_line_and_can_follow_modifier(),
        }
    }

    fn can_follow_export_modifier(&self) -> bool {
        self.token == k::AT_TOKEN
            || (self.token != k::ASTERISK_TOKEN && self.token != k::AS_KEYWORD && self.token != k::OPEN_BRACE_TOKEN && self.can_follow_modifier())
    }

    fn can_follow_modifier(&self) -> bool {
        matches!(self.token, k::OPEN_BRACKET_TOKEN | k::OPEN_BRACE_TOKEN | k::ASTERISK_TOKEN | k::DOT_DOT_DOT_TOKEN)
            || self.is_literal_property_name()
    }

    fn next_token_can_follow_default_keyword(&mut self) -> bool {
        self.next_token();
        matches!(self.token, k::CLASS_KEYWORD | k::FUNCTION_KEYWORD | k::INTERFACE_KEYWORD | k::AT_TOKEN)
            || (self.token == k::ABSTRACT_KEYWORD && self.look_ahead(Self::next_token_is_class_keyword_on_same_line))
            || (self.token == k::ASYNC_KEYWORD && self.look_ahead(Self::next_token_is_function_keyword_on_same_line))
    }

    fn parse_any_contextual_modifier(&mut self) -> bool {
        is_modifier_kind(self.token) && self.try_parse_bool(Self::next_token_can_follow_modifier)
    }

    fn parse_contextual_modifier(&mut self, token: u16) -> bool {
        self.token == token && self.try_parse_bool(Self::next_token_can_follow_modifier)
    }

    fn try_parse_decorator(&mut self) -> NodeId {
        let pos = self.node_pos();
        if !self.parse_optional(k::AT_TOKEN) {
            return 0;
        }
        let expression = self.inside(flags::DECORATOR_CONTEXT, Self::parse_decorator_expression);
        let node = self.make(k::DECORATOR, &[(F::Expression, expression)]);
        self.finish(node, pos)
    }

    fn parse_decorator_expression(&mut self) -> NodeId {
        if self.in_await_context() && self.token == k::AWAIT_KEYWORD {
            let pos = self.node_pos();
            let await_expression = self.parse_identifier_message(d::Expression_expected);
            self.next_token();
            let member_expression = self.parse_member_expression_rest(pos, await_expression, true);
            return self.parse_call_expression_rest(pos, member_expression);
        }
        self.parse_left_hand_side_expression_or_higher()
    }

    fn try_parse_modifier(&mut self, has_seen_static: bool, permit_const_as_modifier: bool, stop_on_static_block: bool) -> NodeId {
        let pos = self.node_pos();
        let kind = self.token;
        if self.token == k::CONST_KEYWORD && permit_const_as_modifier {
            if !self.try_parse_bool(Self::next_token_is_on_same_line_and_can_follow_modifier) {
                return 0;
            }
        } else if stop_on_static_block && self.token == k::STATIC_KEYWORD && self.look_ahead(|p| p.next_token() == k::OPEN_BRACE_TOKEN) {
            return 0;
        } else if has_seen_static && self.token == k::STATIC_KEYWORD {
            return 0;
        } else if !self.parse_any_contextual_modifier() {
            return 0;
        }
        let node = self.tree.alloc(kind);
        self.finish(node, pos)
    }

    /// Returns the modifier array, or 0 for `undefined`.
    fn parse_modifiers(&mut self, allow_decorators: bool, permit_const_as_modifier: bool, stop_on_static_block: bool) -> u32 {
        let pos = self.node_pos();
        let mut list = Vec::new();
        let mut has_seen_static = false;
        let mut has_leading_modifier = false;
        let mut has_trailing_decorator = false;
        if allow_decorators && self.token == k::AT_TOKEN {
            loop {
                let decorator = self.try_parse_decorator();
                if decorator == 0 {
                    break;
                }
                list.push(decorator);
            }
        }
        loop {
            let modifier = self.try_parse_modifier(has_seen_static, permit_const_as_modifier, stop_on_static_block);
            if modifier == 0 {
                break;
            }
            if self.tree.kind(modifier) == k::STATIC_KEYWORD {
                has_seen_static = true;
            }
            list.push(modifier);
            has_leading_modifier = true;
        }
        if has_leading_modifier && allow_decorators && self.token == k::AT_TOKEN {
            loop {
                let decorator = self.try_parse_decorator();
                if decorator == 0 {
                    break;
                }
                list.push(decorator);
                has_trailing_decorator = true;
            }
        }
        if has_trailing_decorator {
            loop {
                let modifier = self.try_parse_modifier(has_seen_static, permit_const_as_modifier, stop_on_static_block);
                if modifier == 0 {
                    break;
                }
                if self.tree.kind(modifier) == k::STATIC_KEYWORD {
                    has_seen_static = true;
                }
                list.push(modifier);
            }
        }
        if list.is_empty() {
            0
        } else {
            self.node_array(list, pos)
        }
    }

    fn parse_modifiers_for_arrow_function(&mut self) -> u32 {
        if self.token != k::ASYNC_KEYWORD {
            return 0;
        }
        let pos = self.node_pos();
        self.next_token();
        let modifier = self.tree.alloc(k::ASYNC_KEYWORD);
        let modifier = self.finish(modifier, pos);
        self.node_array(vec![modifier], pos)
    }

    // ---- literals ----

    fn parse_literal_node(&mut self) -> NodeId {
        self.parse_literal_like_node(self.token)
    }

    fn template_literal_raw_text(&self, kind: u16) -> Vec<u16> {
        let is_last = kind == k::NO_SUBSTITUTION_TEMPLATE_LITERAL || kind == k::TEMPLATE_TAIL;
        let text = self.scan.token_text();
        let cut = if self.scan.is_unterminated() { 0 } else if is_last { 1 } else { 2 };
        let end = text.len().saturating_sub(cut);
        text[1.min(end)..end].to_vec()
    }

    fn parse_literal_like_node(&mut self, kind: u16) -> NodeId {
        let pos = self.node_pos();
        let node;
        if (k::NO_SUBSTITUTION_TEMPLATE_LITERAL..=k::TEMPLATE_TAIL).contains(&kind) {
            let raw = self.template_literal_raw_text(kind);
            let value = self.scan.token_value.clone();
            let template_flags = self.scan.token_flags & crate::scanner::TEMPLATE_LITERAL_LIKE_FLAGS;
            node = self.tree.alloc(kind);
            self.set_text(node, &value);
            let raw = self.tree.atoms.intern(&raw);
            self.tree.node_mut(node).raw = raw;
            self.set_aux(node, template_flags);
        } else {
            let value = self.scan.token_value.clone();
            node = self.tree.alloc(kind);
            self.set_text(node, &value);
            if kind == k::NUMERIC_LITERAL {
                let literal_flags = self.scan.token_flags & crate::scanner::NUMERIC_LITERAL_FLAGS;
                self.set_aux(node, literal_flags);
            }
        }
        let extended = self.scan.has_extended_unicode_escape();
        self.set_bits(node, bits::EXTENDED_UNICODE_ESCAPE, extended);
        let unterminated = self.scan.is_unterminated();
        self.set_bits(node, bits::UNTERMINATED, unterminated);
        self.next_token();
        self.finish(node, pos)
    }

    // ---- JSDoc attachment ----

    fn with_js_doc(&mut self, node: NodeId, has_js_doc: bool) -> NodeId {
        if !has_js_doc {
            return node;
        }
        let (kind, pos, end) = {
            let n = self.tree.node(node);
            (n.kind, n.pos as usize, n.end as usize)
        };
        let mut ranges = Vec::new();
        if matches!(
            kind,
            k::PARAMETER
                | k::TYPE_PARAMETER
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::PARENTHESIZED_EXPRESSION
                | k::VARIABLE_DECLARATION
                | k::EXPORT_SPECIFIER
        ) {
            ranges = chars::trailing_comment_ranges(self.text, pos);
        }
        ranges.extend(chars::leading_comment_ranges(self.text, pos));
        let text = self.text;
        ranges.retain(|c| {
            c.end <= end
                && chars::at(text, c.pos + 1) == chars::u(b'*')
                && chars::at(text, c.pos + 2) == chars::u(b'*')
                && chars::at(text, c.pos + 3) != chars::u(b'/')
        });
        let mut js_doc = Vec::new();
        for comment in ranges {
            let doc = self.parse_js_doc_comment(comment.pos, comment.end - comment.pos);
            if doc != 0 {
                js_doc.push(doc);
            }
        }
        if !js_doc.is_empty() {
            let list = self.synthetic_array(js_doc);
            self.tree.node_mut(node).js_doc = list;
        }
        if self.has_deprecated_tag {
            self.has_deprecated_tag = false;
            self.add_flags(node, flags::DEPRECATED);
        }
        node
    }
}

pub(crate) fn is_modifier_kind(token: u16) -> bool {
    matches!(
        token,
        k::ABSTRACT_KEYWORD
            | k::ACCESSOR_KEYWORD
            | k::ASYNC_KEYWORD
            | k::CONST_KEYWORD
            | k::DECLARE_KEYWORD
            | k::DEFAULT_KEYWORD
            | k::EXPORT_KEYWORD
            | k::IN_KEYWORD
            | k::PUBLIC_KEYWORD
            | k::PRIVATE_KEYWORD
            | k::PROTECTED_KEYWORD
            | k::READONLY_KEYWORD
            | k::STATIC_KEYWORD
            | k::OUT_KEYWORD
            | k::OVERRIDE_KEYWORD
    )
}
