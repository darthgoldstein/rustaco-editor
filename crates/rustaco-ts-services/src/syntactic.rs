//! `getSyntacticDiagnostics`: the parser's diagnostics and, for a JavaScript file, the ones for
//! TypeScript syntax (`getJSSyntacticDiagnosticsForFile` of `program.ts`).

use std::cmp::Ordering;

use rustaco_ts_syntax::ast::{bits, NodeId, Tree, LIST_BIT};
use rustaco_ts_syntax::diagnostic::{Diagnostic, Message};
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::{slots, F};
use rustaco_ts_syntax::utilities::error_span_for_node;

/// The diagnostics of one file, sorted and without duplicates, as `program.getSyntacticDiagnostics`
/// returns them.
pub fn syntactic_diagnostics(tree: &Tree, text: &[u16], experimental_decorators: bool) -> Vec<Diagnostic> {
    let mut all = Vec::new();
    if matches!(tree.script_kind, 1 | 2) {
        let mut walker = JsWalker { tree, text, experimental_decorators, out: &mut all };
        walker.run();
    }
    all.extend_from_slice(&tree.parse_diagnostics);
    sort_and_deduplicate(all)
}

/// `compareDiagnostics` for diagnostics of one file with flat messages.
pub fn compare_diagnostics(a: &Diagnostic, b: &Diagnostic) -> Ordering {
    (a.start, a.length, a.code)
        .cmp(&(b.start, b.length, b.code))
        .then_with(|| a.message.cmp(&b.message))
        // The one with more related information goes first.
        .then_with(|| b.related.len().cmp(&a.related.len()))
        .then_with(|| {
            a.related
                .iter()
                .zip(&b.related)
                .map(|(x, y)| compare_diagnostics(x, y))
                .find(|&o| o != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        })
}

/// `sortAndDeduplicateDiagnostics`.
pub fn sort_and_deduplicate(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diagnostics.sort_by(compare_diagnostics);
    diagnostics.dedup_by(|next, last| {
        (next.start, next.length, next.code) == (last.start, last.length, last.code) && next.message == last.message
    });
    diagnostics
}

struct JsWalker<'a> {
    tree: &'a Tree,
    text: &'a [u16],
    experimental_decorators: bool,
    out: &'a mut Vec<Diagnostic>,
}

impl JsWalker<'_> {
    /// `forEachChildRecursively` with the visitors `walk` and `walkArray`.
    fn run(&mut self) {
        let root = self.tree.root;
        self.walk(root, root);
        let mut stack = vec![root];
        while let Some(parent) = stack.pop() {
            let kind = self.tree.kind(parent);
            for (&field, &value) in slots(kind).iter().zip(self.tree.slot_values(parent)) {
                if value == 0 {
                    continue;
                }
                if value & LIST_BIT == 0 {
                    if !self.walk(value, parent) {
                        stack.push(value);
                    }
                } else if !self.walk_array(field, value, parent) {
                    for &child in &self.tree.list_of(value).nodes {
                        if !self.walk(child, parent) {
                            stack.push(child);
                        }
                    }
                }
            }
        }
    }

    fn error(&mut self, node: NodeId, message: Message, args: &[&[u16]]) {
        let diagnostic = self.diagnostic(node, message, args);
        self.out.push(diagnostic);
    }

    fn diagnostic(&self, node: NodeId, message: Message, args: &[&[u16]]) -> Diagnostic {
        let (start, length) = error_span_for_node(self.tree, self.text, node);
        Diagnostic::new(start as u32, length as u32, message, args)
    }

    fn error_on_list(&mut self, list: u32, message: Message) {
        let list = self.tree.list_of(list);
        let (pos, end) = (list.pos.max(0) as u32, list.end.max(0) as u32);
        self.out.push(Diagnostic::new(pos, end - pos, message, &[]));
    }

    fn only_in_ts(&mut self, node: NodeId, what: &str) {
        let what: Vec<u16> = what.encode_utf16().collect();
        self.error(node, d::_0_declarations_can_only_be_used_in_TypeScript_files, &[&what]);
    }

    /// Returns true for TypeScript's `"skip"`.
    fn walk(&mut self, node: NodeId, parent: NodeId) -> bool {
        let tree = self.tree;
        let parent_kind = tree.kind(parent);
        if matches!(parent_kind, k::PARAMETER | k::PROPERTY_DECLARATION | k::METHOD_DECLARATION)
            && tree.child(parent, F::QuestionToken) == node
        {
            self.error(node, d::The_0_modifier_can_only_be_used_in_TypeScript_files, &[&[u16::from(b'?')]]);
            return true;
        }
        if matches!(
            parent_kind,
            k::PARAMETER
                | k::PROPERTY_DECLARATION
                | k::METHOD_DECLARATION
                | k::METHOD_SIGNATURE
                | k::CONSTRUCTOR
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::FUNCTION_EXPRESSION
                | k::FUNCTION_DECLARATION
                | k::ARROW_FUNCTION
                | k::VARIABLE_DECLARATION
        ) && tree.child(parent, F::Type) == node
        {
            self.error(node, d::Type_annotations_can_only_be_used_in_TypeScript_files, &[]);
            return true;
        }

        let type_only = tree.node(node).bits & bits::TYPE_ONLY != 0;
        match tree.kind(node) {
            k::IMPORT_CLAUSE if type_only => {
                self.only_in_ts(parent, "import type");
                true
            }
            k::EXPORT_DECLARATION if type_only => {
                self.only_in_ts(node, "export type");
                true
            }
            k::IMPORT_SPECIFIER if type_only => {
                self.only_in_ts(node, "import...type");
                true
            }
            k::EXPORT_SPECIFIER if type_only => {
                self.only_in_ts(node, "export...type");
                true
            }
            k::IMPORT_EQUALS_DECLARATION => {
                self.error(node, d::import_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::EXPORT_ASSIGNMENT if tree.node(node).bits & bits::EXPORT_EQUALS != 0 => {
                self.error(node, d::export_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::HERITAGE_CLAUSE if tree.node(node).aux == u32::from(k::IMPLEMENTS_KEYWORD) => {
                self.error(node, d::implements_clauses_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::INTERFACE_DECLARATION => {
                self.only_in_ts(node, "interface");
                true
            }
            k::MODULE_DECLARATION => {
                let namespace = tree.flags(node) & rustaco_ts_syntax::ast::flags::NAMESPACE != 0;
                self.only_in_ts(node, if namespace { "namespace" } else { "module" });
                true
            }
            k::TYPE_ALIAS_DECLARATION => {
                self.error(node, d::Type_aliases_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::CONSTRUCTOR | k::METHOD_DECLARATION | k::FUNCTION_DECLARATION if tree.child(node, F::Body) == 0 => {
                self.error(node, d::Signature_declarations_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::ENUM_DECLARATION => {
                self.only_in_ts(node, "enum");
                true
            }
            k::NON_NULL_EXPRESSION => {
                self.error(node, d::Non_null_assertions_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::AS_EXPRESSION => {
                let ty = tree.child(node, F::Type);
                self.error(ty, d::Type_assertion_expressions_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            k::SATISFIES_EXPRESSION => {
                let ty = tree.child(node, F::Type);
                self.error(ty, d::Type_satisfaction_expressions_can_only_be_used_in_TypeScript_files, &[]);
                true
            }
            _ => false,
        }
    }

    fn walk_array(&mut self, field: F, list: u32, parent: NodeId) -> bool {
        let tree = self.tree;
        let kind = tree.kind(parent);
        self.check_decorators(parent);
        let is_modifiers = field == F::Modifiers;
        match kind {
            k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::METHOD_DECLARATION
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_EXPRESSION
            | k::FUNCTION_DECLARATION
            | k::ARROW_FUNCTION
            | k::VARIABLE_STATEMENT => {
                if kind != k::VARIABLE_STATEMENT && field == F::TypeParameters {
                    self.error_on_list(list, d::Type_parameter_declarations_can_only_be_used_in_TypeScript_files);
                    return true;
                }
                if is_modifiers {
                    self.check_modifiers(list, kind == k::VARIABLE_STATEMENT);
                    return true;
                }
            }
            k::PROPERTY_DECLARATION if is_modifiers => {
                for &modifier in &tree.list_of(list).nodes {
                    let token = tree.kind(modifier);
                    if is_modifier_kind(token) && token != k::STATIC_KEYWORD && token != k::ACCESSOR_KEYWORD {
                        self.modifier_error(modifier);
                    }
                }
                return true;
            }
            k::PARAMETER if is_modifiers && tree.list_of(list).nodes.iter().any(|&m| is_modifier_kind(tree.kind(m))) => {
                self.error_on_list(list, d::Parameter_modifiers_can_only_be_used_in_TypeScript_files);
                return true;
            }
            k::CALL_EXPRESSION
            | k::NEW_EXPRESSION
            | k::EXPRESSION_WITH_TYPE_ARGUMENTS
            | k::JSX_SELF_CLOSING_ELEMENT
            | k::JSX_OPENING_ELEMENT
            | k::TAGGED_TEMPLATE_EXPRESSION
                if field == F::TypeArguments =>
            {
                self.error_on_list(list, d::Type_arguments_can_only_be_used_in_TypeScript_files);
                return true;
            }
            _ => {}
        }
        false
    }

    fn check_decorators(&mut self, parent: NodeId) {
        let tree = self.tree;
        let kind = tree.kind(parent);
        let modifiers = tree.elements(parent, F::Modifiers);
        let decorator_from = |from: usize| modifiers.iter().skip(from).position(|&m| tree.kind(m) == k::DECORATOR).map(|i| i + from);
        if can_have_illegal_decorators(kind) {
            if let Some(i) = decorator_from(0) {
                self.error(modifiers[i], d::Decorators_are_not_valid_here, &[]);
            }
        } else if can_have_decorators(kind) {
            let Some(decorator) = decorator_from(0) else { return };
            if kind == k::PARAMETER && !self.experimental_decorators {
                self.error(modifiers[decorator], d::Decorators_are_not_valid_here, &[]);
            } else if kind == k::CLASS_DECLARATION {
                let find = |keyword: u16| modifiers.iter().position(|&m| tree.kind(m) == keyword);
                let Some(export) = find(k::EXPORT_KEYWORD) else { return };
                let default = find(k::DEFAULT_KEYWORD);
                if decorator > export && default.is_some_and(|default| decorator < default) {
                    self.error(modifiers[decorator], d::Decorators_are_not_valid_here, &[]);
                } else if decorator < export {
                    if let Some(trailing) = decorator_from(export) {
                        let mut diagnostic = self.diagnostic(
                            modifiers[trailing],
                            d::Decorators_may_not_appear_after_export_or_export_default_if_they_also_appear_before_export,
                            &[],
                        );
                        diagnostic.related.push(self.diagnostic(modifiers[decorator], d::Decorator_used_before_export_here, &[]));
                        self.out.push(diagnostic);
                    }
                }
            }
        }
    }

    fn check_modifiers(&mut self, list: u32, const_is_valid: bool) {
        for &modifier in &self.tree.list_of(list).nodes {
            match self.tree.kind(modifier) {
                k::CONST_KEYWORD if const_is_valid => {}
                k::CONST_KEYWORD
                | k::DECLARE_KEYWORD
                | k::PRIVATE_KEYWORD
                | k::PROTECTED_KEYWORD
                | k::PUBLIC_KEYWORD
                | k::ABSTRACT_KEYWORD
                | k::READONLY_KEYWORD
                | k::OVERRIDE_KEYWORD
                | k::IN_KEYWORD
                | k::OUT_KEYWORD => self.modifier_error(modifier),
                _ => {}
            }
        }
    }

    fn modifier_error(&mut self, modifier: NodeId) {
        let text = rustaco_ts_syntax::scanner::token_to_string(self.tree.kind(modifier));
        let text: Vec<u16> = text.encode_utf16().collect();
        self.error(modifier, d::The_0_modifier_can_only_be_used_in_TypeScript_files, &[&text]);
    }
}

pub(crate) fn is_modifier_kind(kind: u16) -> bool {
    matches!(
        kind,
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

fn can_have_illegal_decorators(kind: u16) -> bool {
    matches!(
        kind,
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

fn can_have_decorators(kind: u16) -> bool {
    matches!(
        kind,
        k::PARAMETER
            | k::PROPERTY_DECLARATION
            | k::METHOD_DECLARATION
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::CLASS_EXPRESSION
            | k::CLASS_DECLARATION
    )
}
