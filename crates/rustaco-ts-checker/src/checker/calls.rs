//! Call and `new` expressions: overload resolution, applicability and the errors of a call that
//! no signature accepts.

use rustaco_ts_syntax::chars;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::relations::{ErrorOutput, Relation};
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{
    check_mode, context_flags, element_flags as ef, inference_flags as iflags, modifier_flags as mf,
    object_flags as of, signature_flags as sg, symbol_flags as sf, type_flags as tf, union_reduction,
};

/// An effective argument of a call. TypeScript makes synthetic expression nodes for the arguments
/// that have no node of their own.
#[derive(Clone, Copy)]
pub(crate) enum Arg {
    Node(Node),
    Synthetic { at: Node, type_: TypeId, spread: bool, name: Node },
}

/// Why `chooseOverload` rejected every candidate.
#[derive(Clone, Default)]
struct Rejected {
    argument_errors: Vec<SignatureId>,
    arity_error: Option<SignatureId>,
    type_argument_error: Option<SignatureId>,
}

struct Call {
    node: Node,
    args: Vec<Arg>,
    type_arguments: Vec<Node>,
    arg_check_mode: u32,
}

impl<'p> Checker<'p> {
    pub(crate) fn check_call_expression(&mut self, node: Node, mode: u32) -> TypeId {
        if self.has_list(node, F::TypeArguments) {
            self.check_grammar_type_arguments(node);
        }
        let signature = self.get_resolved_signature_ex(node, mode);
        if signature == self.resolving_signature {
            return self.intrinsics.silent_never;
        }
        self.check_deprecated_signature(signature, node);
        let expression = self.expression(node);
        if self.kind(expression) == k::SUPER_KEYWORD {
            return self.intrinsics.void;
        }
        if self.kind(node) == k::NEW_EXPRESSION {
            let declaration = self.signatures[signature as usize].declaration;
            if declaration.is_some()
                && !matches!(self.kind(declaration), k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CONSTRUCTOR_TYPE)
            {
                if self.is_in_js_file(declaration) {
                    self.unported("constructor functions in JavaScript");
                }
                if self.program.options.no_implicit_any() {
                    self.error(node, d::new_expression_whose_target_lacks_a_construct_signature_implicitly_has_an_any_type, &[]);
                }
                return self.intrinsics.any;
            }
        }
        if self.is_in_js_file(node) {
            self.unported("calls in JavaScript");
        }
        let return_type = self.get_return_type_of_signature(signature);
        if self.flags(return_type) & tf::ES_SYMBOL_LIKE != 0 && self.is_symbol_or_symbol_for_call(node) {
            let mut parent = self.parent(node);
            while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
                parent = self.parent(parent);
            }
            return self.get_es_symbol_like_type_for_node(parent);
        }
        let parent = self.parent(node);
        if self.kind(node) == k::CALL_EXPRESSION
            && self.child(node, F::QuestionDotToken).is_none()
            && self.kind(parent) == k::EXPRESSION_STATEMENT
            && self.flags(return_type) & tf::VOID != 0
            && self.get_type_predicate_of_signature(signature).is_some()
        {
            if !u::is_dotted_name(self.tree(expression), expression.id) {
                self.error(expression, d::Assertions_require_the_call_target_to_be_an_identifier_or_qualified_name, &[]);
            } else if self.get_effects_signature(node).is_none() {
                self.unported("assertion calls without explicit annotations");
            }
        }
        return_type
    }

    pub(crate) fn is_symbol_or_symbol_for_call(&mut self, node: Node) -> bool {
        if self.kind(node) != k::CALL_EXPRESSION {
            return false;
        }
        let mut left = self.expression(node);
        if self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.name(left);
            if self.atoms.get(self.text(name)) == "for".encode_utf16().collect::<Vec<u16>>().as_slice() {
                left = self.expression(left);
            }
        }
        if self.kind(left) != k::IDENTIFIER
            || self.atoms.get(self.text(left)) != "Symbol".encode_utf16().collect::<Vec<u16>>().as_slice()
        {
            return false;
        }
        let constructor = self.get_global_symbol("Symbol", sf::VALUE, false);
        if constructor == 0 {
            return false;
        }
        let name = self.text(left);
        constructor == self.resolve_name(left, name, sf::VALUE, None, false, false)
    }

    pub(crate) fn get_resolved_signature(&mut self, node: Node) -> SignatureId {
        self.get_resolved_signature_ex(node, 0)
    }

    fn get_resolved_signature_ex(&mut self, node: Node, mode: u32) -> SignatureId {
        let cached = self.node_links(node).resolved_signature;
        if let Some(cached) = cached {
            if cached != self.resolving_signature {
                return cached;
            }
        }
        let save_start = self.resolution_start;
        if cached.is_none() {
            self.resolution_start = self.resolution_targets.len();
        }
        self.node_links_mut(node).resolved_signature = Some(self.resolving_signature);
        let result = match self.kind(node) {
            k::CALL_EXPRESSION => self.resolve_call_expression(node, mode),
            k::NEW_EXPRESSION => self.resolve_new_expression(node, mode),
            k::TAGGED_TEMPLATE_EXPRESSION => self.resolve_tagged_template_expression(node, mode),
            k::DECORATOR => self.resolve_decorator(node),
            k::BINARY_EXPRESSION => self.resolve_instanceof_expression(node, mode),
            _ => self.resolve_jsx_opening_like(node, mode),
        };
        self.resolution_start = save_start;
        if result != self.resolving_signature {
            let settled = self.flow.loop_start == self.flow.loops.len();
            self.node_links_mut(node).resolved_signature = if settled { Some(result) } else { cached };
        }
        result
    }

    pub(crate) fn resolve_untyped_call(&mut self, node: Node) {
        self.untyped_call(node);
    }

    pub(crate) fn untyped_call(&mut self, node: Node) -> SignatureId {
        if matches!(
            self.kind(node),
            k::CALL_EXPRESSION
                | k::NEW_EXPRESSION
                | k::TAGGED_TEMPLATE_EXPRESSION
                | k::JSX_OPENING_ELEMENT
                | k::JSX_SELF_CLOSING_ELEMENT
        ) {
            for argument in self.elements(node, F::TypeArguments) {
                self.check_source_element(argument);
            }
        }
        match self.kind(node) {
            k::CALL_EXPRESSION | k::NEW_EXPRESSION => {
                for argument in self.elements(node, F::Arguments) {
                    self.check_expression(argument, 0);
                }
            }
            k::BINARY_EXPRESSION => {
                let left = self.child(node, F::Left);
                self.check_expression(left, 0);
            }
            k::DECORATOR | k::JSX_OPENING_FRAGMENT => {}
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => {
                let attributes = self.child(node, F::Attributes);
                self.check_expression(attributes, 0);
            }
            k::TAGGED_TEMPLATE_EXPRESSION => {
                let template = self.child(node, F::Template);
                self.check_expression(template, 0);
            }
            _ => self.unported("untyped calls of this kind"),
        }
        self.any_signature
    }

    pub(crate) fn resolve_error_call(&mut self, node: Node) -> SignatureId {
        self.untyped_call(node);
        self.unknown_signature
    }

    fn resolve_tagged_template_expression(&mut self, node: Node, mode: u32) -> SignatureId {
        let tag = self.child(node, F::Tag);
        let tag_type = self.check_expression(tag, 0);
        let apparent = self.get_apparent_type(tag_type);
        if self.is_error_type(apparent) {
            return self.resolve_error_call(node);
        }
        let calls = self.get_signatures_of_type(apparent, false).to_vec();
        let constructs = self.get_signatures_of_type(apparent, true).len();
        if self.is_untyped_function_call(tag_type, apparent, calls.len(), constructs) {
            return self.untyped_call(node);
        }
        if calls.is_empty() {
            if self.kind(self.parent(node)) == k::ARRAY_LITERAL_EXPRESSION {
                self.error(tag, d::It_is_likely_that_you_are_missing_a_comma_to_separate_these_two_template_expressions_They_form_a_tagged_template_expression_which_cannot_be_invoked, &[]);
                return self.resolve_error_call(node);
            }
            self.invocation_error(tag, apparent, false, None, None);
            return self.resolve_error_call(node);
        }
        self.resolve_call(node, calls, mode, 0, None)
    }

    fn resolve_call_expression(&mut self, node: Node, mode: u32) -> SignatureId {
        let expression = self.expression(node);
        if self.kind(expression) == k::SUPER_KEYWORD {
            let super_type = self.check_super_expression(expression);
            if self.flags(super_type) & tf::ANY != 0 {
                for argument in self.elements(node, F::Arguments) {
                    self.check_expression(argument, 0);
                }
                return self.any_signature;
            }
            if !self.is_error_type(super_type) {
                let class = self.at(node, u::containing_class(self.tree(node), node.id));
                let base = self.get_effective_base_type_node(class);
                if base.is_some() {
                    let arguments = self.elements(base, F::TypeArguments);
                    let constructors =
                        self.get_instantiated_constructors_for_type_arguments(super_type, &arguments, base);
                    return self.resolve_call(node, constructors, mode, 0, None);
                }
            }
            return self.untyped_call(node);
        }
        let mut func_type = self.check_expression(expression, 0);
        let mut chain_flags = 0;
        if u::is_optional_chain(self.tree(node), node.id) {
            let non_optional = self.get_optional_expression_type(func_type, expression);
            if non_optional != func_type {
                chain_flags = if u::is_outermost_optional_chain(self.tree(node), node.id) {
                    sg::IS_OUTER_CALL_CHAIN
                } else {
                    sg::IS_INNER_CALL_CHAIN
                };
            }
            func_type = non_optional;
        }
        func_type = self.check_non_null_type_with_reporter(func_type, expression, true);
        if func_type == self.intrinsics.silent_never {
            return self.silent_never_signature;
        }
        let apparent = self.get_apparent_type(func_type);
        if self.is_error_type(apparent) {
            return self.resolve_error_call(node);
        }
        let calls = self.get_signatures_of_type(apparent, false);
        let constructs = self.get_signatures_of_type(apparent, true).len();
        if self.is_untyped_function_call(func_type, apparent, calls.len(), constructs) {
            if !self.is_error_type(func_type) && self.has_list(node, F::TypeArguments) {
                self.error(node, d::Untyped_function_calls_may_not_accept_type_arguments, &[]);
            }
            return self.untyped_call(node);
        }
        if calls.is_empty() {
            if constructs != 0 {
                let text = self.type_to_string(func_type);
                self.error(node, d::Value_of_type_0_is_not_callable_Did_you_mean_to_include_new, &[&text]);
            } else {
                let mut related = None;
                if self.elements(node, F::Arguments).len() == 1 {
                    let source = &self.program.files[node.file as usize].text;
                    let end = self.tree(expression).node(expression.id).end as usize;
                    let at = chars::skip_trivia_ex(source, end, true, false, false);
                    if at > 0 && chars::is_line_break(i32::from(source[at - 1])) {
                        related = Some(self.diagnostic_for_node(expression, d::Are_you_missing_a_semicolon, &[]));
                    }
                }
                self.invocation_error(expression, apparent, false, related, None);
            }
            return self.resolve_error_call(node);
        }
        if mode & check_mode::SKIP_GENERIC_FUNCTIONS != 0
            && !self.has_list(node, F::TypeArguments)
            && calls.iter().any(|&s| {
                self.signatures[s as usize].type_parameters.is_some() && {
                    let returned = self.get_return_type_of_signature(s);
                    !self.get_signatures_of_type(returned, false).is_empty()
                }
            })
        {
            self.unported("skipped generic functions");
        }
        let calls = calls.to_vec();
        self.resolve_call(node, calls, mode, chain_flags, None)
    }

    pub(crate) fn is_untyped_function_call(&mut self, func_type: TypeId, apparent: TypeId, calls: usize, constructs: usize) -> bool {
        self.flags(func_type) & tf::ANY != 0
            || self.flags(apparent) & tf::ANY != 0 && self.flags(func_type) & tf::TYPE_PARAMETER != 0
            || calls == 0
                && constructs == 0
                && self.flags(apparent) & tf::UNION == 0
                && {
                    let reduced = self.get_reduced_type(apparent);
                    self.flags(reduced) & tf::NEVER == 0
                }
                && {
                    let function = self.global_function_type;
                    self.is_type_assignable_to(func_type, function)
                }
    }

    fn resolve_new_expression(&mut self, node: Node, mode: u32) -> SignatureId {
        let expression = self.expression(node);
        let mut t = self.check_non_null_expression(expression);
        if t == self.intrinsics.silent_never {
            return self.silent_never_signature;
        }
        t = self.get_apparent_type(t);
        if self.is_error_type(t) {
            return self.resolve_error_call(node);
        }
        if self.flags(t) & tf::ANY != 0 {
            if self.has_list(node, F::TypeArguments) {
                self.error(node, d::Untyped_function_calls_may_not_accept_type_arguments, &[]);
            }
            return self.untyped_call(node);
        }
        let constructs = self.get_signatures_of_type(t, true);
        if !constructs.is_empty() {
            if !self.is_constructor_accessible(node, constructs[0]) {
                return self.resolve_error_call(node);
            }
            if constructs.iter().any(|&s| self.signatures[s as usize].flags & sg::ABSTRACT != 0) {
                self.error(node, d::Cannot_create_an_instance_of_an_abstract_class, &[]);
                return self.resolve_error_call(node);
            }
            let symbol = self.ty(t).symbol;
            if symbol != 0 {
                let class = self.get_class_like_declaration_of_symbol(symbol);
                if class.is_some() && u::has_syntactic_modifier(self.tree(class), class.id, mf::ABSTRACT) {
                    self.error(node, d::Cannot_create_an_instance_of_an_abstract_class, &[]);
                    return self.resolve_error_call(node);
                }
            }
            let constructs = constructs.to_vec();
            return self.resolve_call(node, constructs, mode, 0, None);
        }
        let calls = self.get_signatures_of_type(t, false);
        if !calls.is_empty() {
            let calls = calls.to_vec();
            let signature = self.resolve_call(node, calls, mode, 0, None);
            if !self.program.options.no_implicit_any() {
                let declaration = self.signatures[signature as usize].declaration;
                let void = self.intrinsics.void;
                if declaration.is_some() && self.get_return_type_of_signature(signature) != void {
                    self.error(node, d::Only_a_void_function_can_be_called_with_the_new_keyword, &[]);
                }
                if self.get_this_type_of_signature(signature) == Some(void) {
                    self.error(node, d::A_function_that_is_called_with_the_new_keyword_cannot_have_a_this_type_that_is_void, &[]);
                }
            }
            return signature;
        }
        self.invocation_error(expression, t, true, None, None);
        self.resolve_error_call(node)
    }

    fn is_constructor_accessible(&mut self, node: Node, signature: SignatureId) -> bool {
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_none() {
            return true;
        }
        let tree = self.tree(declaration);
        let private = u::has_syntactic_modifier(tree, declaration.id, mf::PRIVATE);
        let protected = u::has_syntactic_modifier(tree, declaration.id, mf::PROTECTED);
        if !(private || protected) || self.kind(declaration) != k::CONSTRUCTOR {
            return true;
        }
        let parent = self.parent(declaration);
        let class_symbol = self.get_symbol_of_declaration(parent);
        let class_declaration = self.get_class_like_declaration_of_symbol(class_symbol);
        let declaring = self.get_declared_type_of_symbol(class_symbol);
        if !self.is_node_within_class(node, class_declaration) {
            let containing = self.at(node, u::containing_class(self.tree(node), node.id));
            if containing.is_some() && protected {
                let containing_symbol = self.get_symbol_of_declaration(containing);
                let containing_type = self.get_declared_type_of_symbol(containing_symbol);
                if self.type_has_protected_accessible_base(class_symbol, containing_type) {
                    return true;
                }
            }
            let text = self.type_to_string(declaring);
            if private {
                self.error(node, d::Constructor_of_class_0_is_private_and_only_accessible_within_the_class_declaration, &[&text]);
            }
            if protected {
                self.error(node, d::Constructor_of_class_0_is_protected_and_only_accessible_within_the_class_declaration, &[&text]);
            }
            return false;
        }
        true
    }

    fn type_has_protected_accessible_base(&mut self, target: SymbolId, t: TypeId) -> bool {
        let bases = self.get_base_types(t);
        let Some(&first) = bases.first() else { return false };
        if self.flags(first) & tf::INTERSECTION != 0 {
            let types = self.types_of(first);
            let mixins: Vec<bool> = types.iter().map(|&t| self.is_mixin_constructor_type(t)).collect();
            for (i, &member) in types.iter().enumerate() {
                if !mixins[i] && self.object_flags(member) & of::CLASS_OR_INTERFACE != 0 {
                    if self.ty(member).symbol == target {
                        return true;
                    }
                    if self.type_has_protected_accessible_base(target, member) {
                        return true;
                    }
                }
            }
            return false;
        }
        self.ty(first).symbol == target || self.type_has_protected_accessible_base(target, first)
    }

    pub(crate) fn invocation_error(
        &mut self,
        target: Node,
        apparent: TypeId,
        construct: bool,
        related: Option<Diagnostic>,
        outer: Option<Message>,
    ) {
        let call = !construct;
        let then = self.atoms.intern(&"then".encode_utf16().collect::<Vec<u16>>());
        let maybe_missing_await = if self.get_property_of_type(apparent, then) != 0 {
            let awaited = self.get_awaited_type(apparent);
            awaited != 0 && !self.get_signatures_of_type(awaited, construct).is_empty()
        } else {
            false
        };
        let no_signatures = if call { d::Type_0_has_no_call_signatures } else { d::Type_0_has_no_construct_signatures };
        let mut info: Option<MessageChain> = None;
        if self.flags(apparent) & tf::UNION != 0 {
            let mut has_signatures = false;
            for constituent in self.types_of(apparent) {
                if !self.get_signatures_of_type(constituent, construct).is_empty() {
                    has_signatures = true;
                    if info.is_some() {
                        break;
                    }
                } else {
                    if info.is_none() {
                        let text = self.type_to_string(constituent);
                        let first = MessageChain::new(no_signatures, &[&text]);
                        let whole = self.type_to_string(apparent);
                        let message = if call {
                            d::Not_all_constituents_of_type_0_are_callable
                        } else {
                            d::Not_all_constituents_of_type_0_are_constructable
                        };
                        info = Some(MessageChain::chain(Some(first), message, &[&whole]));
                    }
                    if has_signatures {
                        break;
                    }
                }
            }
            if !has_signatures {
                let whole = self.type_to_string(apparent);
                let message = if call {
                    d::No_constituent_of_type_0_is_callable
                } else {
                    d::No_constituent_of_type_0_is_constructable
                };
                info = Some(MessageChain::new(message, &[&whole]));
            }
            if info.is_none() {
                let whole = self.type_to_string(apparent);
                let message = if call {
                    d::Each_member_of_the_union_type_0_has_signatures_but_none_of_those_signatures_are_compatible_with_each_other
                } else {
                    d::Each_member_of_the_union_type_0_has_construct_signatures_but_none_of_those_signatures_are_compatible_with_each_other
                };
                info = Some(MessageChain::new(message, &[&whole]));
            }
        } else {
            let whole = self.type_to_string(apparent);
            info = Some(MessageChain::new(no_signatures, &[&whole]));
        }
        let mut head = if call { d::This_expression_is_not_callable } else { d::This_expression_is_not_constructable };
        let parent = self.parent(target);
        if self.kind(parent) == k::CALL_EXPRESSION && self.elements(parent, F::Arguments).is_empty() {
            let symbol = self.node_links(target).resolved_symbol.unwrap_or(0);
            if symbol != 0 && self.symbol(symbol).flags & sf::GET_ACCESSOR != 0 {
                head = d::This_expression_is_not_callable_because_it_is_a_get_accessor_Did_you_mean_to_use_it_without;
            }
        }
        let mut chain = MessageChain::chain(info, head, &[]);
        if let Some(outer) = outer {
            chain = MessageChain::chain(Some(chain), outer, &[]);
        }
        let mut diagnostic = self.diagnostic_for_node_from_chain(target, chain);
        if maybe_missing_await {
            let await_hint = self.diagnostic_for_node(target, d::Did_you_forget_to_use_await, &[]);
            diagnostic.related.push(await_hint);
        }
        if self.kind(parent) == k::CALL_EXPRESSION {
            let at = self.call_error_node(parent);
            let spanned = self.diagnostic_for_node(at, head, &[]);
            diagnostic.start = spanned.start;
            diagnostic.length = spanned.length;
        }
        diagnostic.related.extend(related);
        // `invocationErrorRecovery`.
        let symbol = self.ty(apparent).symbol;
        if symbol != 0 {
            let import = self.links(symbol).originating_import;
            if import.is_some() && !u::is_import_call(self.tree(import), import.id) {
                let link_target = self.links(symbol).target;
                let t = self.get_type_of_symbol(link_target);
                if !self.get_signatures_of_type(t, construct).is_empty() {
                    let hint = self.diagnostic_for_node(
                        import,
                        d::Type_originates_at_this_import_A_namespace_style_import_cannot_be_called_or_constructed_and_will_cause_a_failure_at_runtime_Consider_using_a_default_import_or_import_require_here_instead,
                        &[],
                    );
                    diagnostic.related.push(hint);
                }
            }
        }
        self.add_diagnostic(diagnostic);
    }

    /// The node an error about a whole call is reported at.
    fn call_error_node(&mut self, node: Node) -> Node {
        if matches!(self.kind(node), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            let expression = self.expression(node);
            if self.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION {
                self.name(expression)
            } else {
                expression
            }
        } else if self.is_jsx_opening_like(node) {
            self.child(node, F::TagName)
        } else {
            node
        }
    }

    /// `getDiagnosticForCallNode`: call expressions report at their callee.
    fn diagnostic_for_call(&mut self, node: Node, chain: MessageChain) -> Diagnostic {
        let at = if self.kind(node) == k::CALL_EXPRESSION { self.call_error_node(node) } else { node };
        self.diagnostic_for_node_from_chain(at, chain)
    }

    // Candidates.

    fn get_optional_call_signature(&mut self, signature: SignatureId, chain_flags: u32) -> SignatureId {
        let flags = self.signatures[signature as usize].flags;
        if flags & (sg::IS_INNER_CALL_CHAIN | sg::IS_OUTER_CALL_CHAIN) == chain_flags {
            return signature;
        }
        let (inner, outer) = self.signatures[signature as usize].optional_call_signature_cache;
        let cached = if chain_flags == sg::IS_INNER_CALL_CHAIN { inner } else { outer };
        if cached != 0 {
            return cached;
        }
        let result = self.clone_signature(signature);
        self.signatures[result as usize].flags |= chain_flags;
        let cache = &mut self.signatures[signature as usize].optional_call_signature_cache;
        if chain_flags == sg::IS_INNER_CALL_CHAIN {
            cache.0 = result;
        } else {
            cache.1 = result;
        }
        result
    }

    fn reorder_candidates(&mut self, signatures: &[SignatureId], chain_flags: u32) -> Vec<SignatureId> {
        let mut result: Vec<SignatureId> = Vec::new();
        let mut last_parent: Option<Node> = None;
        let mut last_symbol: Option<SymbolId> = None;
        let mut cutoff = 0;
        let mut index = 0;
        let mut specialized: isize = -1;
        for &signature in signatures {
            let declaration = self.signatures[signature as usize].declaration;
            let symbol = if declaration.is_some() { self.get_symbol_of_declaration(declaration) } else { 0 };
            let parent = declaration.is_some().then(|| self.parent(declaration));
            if last_symbol.is_none_or(|s| s == 0 || s == symbol) {
                if last_parent.is_some() && parent == last_parent {
                    index += 1;
                } else {
                    last_parent = parent;
                    index = cutoff;
                }
            } else {
                cutoff = result.len();
                index = cutoff;
                last_parent = parent;
            }
            last_symbol = Some(symbol);
            let at = if self.signatures[signature as usize].flags & sg::HAS_LITERAL_TYPES != 0 {
                specialized += 1;
                cutoff += 1;
                specialized as usize
            } else {
                index
            };
            let signature = if chain_flags != 0 { self.get_optional_call_signature(signature, chain_flags) } else { signature };
            result.insert(at.min(result.len()), signature);
        }
        result
    }

    fn is_spread_argument(&self, arg: Arg) -> bool {
        match arg {
            Arg::Node(n) => self.kind(n) == k::SPREAD_ELEMENT,
            Arg::Synthetic { spread, .. } => spread,
        }
    }

    fn spread_argument_index(&self, args: &[Arg]) -> Option<usize> {
        args.iter().position(|&a| self.is_spread_argument(a))
    }

    fn arg_node(&self, arg: Arg) -> Node {
        match arg {
            Arg::Node(n) => n,
            Arg::Synthetic { at, .. } => at,
        }
    }

    /// `getEffectiveCheckNode`: a made-up argument is its own node.
    fn argument_check_node(&mut self, arg: Arg) -> Node {
        match arg {
            Arg::Node(n) => self.at(n, u::skip_outer_expressions(self.tree(n), n.id, u::outer::PARENTHESES | u::outer::SATISFIES)),
            Arg::Synthetic { at, .. } => at,
        }
    }

    fn check_argument(&mut self, arg: Arg, contextual: TypeId, context: u32, mode: u32) -> TypeId {
        match arg {
            Arg::Node(n) => self.check_expression_in_inference(n, contextual, context, mode),
            Arg::Synthetic { type_, spread, .. } => {
                let mut t = type_;
                if spread {
                    let number = self.intrinsics.number;
                    t = self.get_indexed_access_type(type_, number);
                }
                if self.maybe_type_of_kind(t, tf::LITERAL) && self.is_literal_of_contextual_type(t, Some(contextual)) {
                    t = self.get_regular_type_of_literal_type(t);
                }
                t
            }
        }
    }

    fn has_correct_arity(&mut self, call: &Call, signature: SignatureId) -> bool {
        let node = call.node;
        if self.kind(node) == k::JSX_OPENING_FRAGMENT {
            return true;
        }
        let args = call.args.len();
        let parameters = self.get_parameter_count(signature);
        let minimum = self.get_min_argument_count(signature, 0);
        if self.is_jsx_opening_like(node) {
            let attributes = self.child(node, F::Attributes);
            if self.tree(attributes).node(attributes.id).end == self.tree(node).node(node.id).end {
                return true;
            }
            let count = if minimum == 0 { args } else { 1 };
            let parameters = if args == 0 { parameters } else { 1 };
            let minimum = minimum.min(1);
            if !self.has_effective_rest_parameter(signature) && count > parameters {
                return false;
            }
            if count >= minimum {
                return true;
            }
            return self.missing_arguments_accept_void(signature, count, minimum);
        }
        let (args, incomplete) = if self.kind(node) == k::BINARY_EXPRESSION {
            (1, false)
        } else if self.kind(node) == k::DECORATOR {
            (self.decorator_argument_count(node, signature), false)
        } else if self.kind(node) == k::TAGGED_TEMPLATE_EXPRESSION {
            let template = self.child(node, F::Template);
            let literal = if self.kind(template) == k::TEMPLATE_EXPRESSION {
                let spans = self.elements(template, F::TemplateSpans);
                spans.last().map_or(Node::NONE, |&span| self.child(span, F::Literal))
            } else {
                template
            };
            let incomplete = literal.is_none()
                || self.node_is_missing(literal)
                || self.tree(literal).node(literal.id).bits & rustaco_ts_syntax::ast::bits::UNTERMINATED != 0;
            (args, incomplete)
        } else {
            if !self.has_list(node, F::Arguments) {
                return minimum == 0;
            }
            let incomplete = self
                .list_info(node, F::Arguments)
                .is_some_and(|(_, end, _)| end == self.tree(node).node(node.id).end as usize);
            (args, incomplete)
        };
        if let Some(spread) = self.spread_argument_index(&call.args) {
            return spread >= minimum && (self.has_effective_rest_parameter(signature) || spread < parameters);
        }
        if !self.has_effective_rest_parameter(signature) && args > parameters {
            return false;
        }
        if incomplete || args >= minimum {
            return true;
        }
        self.missing_arguments_accept_void(signature, args, minimum)
    }

    fn missing_arguments_accept_void(&mut self, signature: SignatureId, args: usize, minimum: usize) -> bool {
        for i in args..minimum {
            let t = self.get_type_at_position(signature, i);
            let accepted = self.filter_type(t, |c, t| c.flags(t) & tf::VOID != 0);
            if self.flags(accepted) & tf::NEVER != 0 {
                return false;
            }
        }
        true
    }

    pub(crate) fn has_correct_type_argument_arity(&mut self, signature: SignatureId, type_arguments: usize) -> bool {
        let parameters = self.signatures[signature as usize].type_parameters.clone().unwrap_or_else(empty_list);
        let min = self.get_min_type_argument_count(&parameters);
        type_arguments == 0 || type_arguments >= min && type_arguments <= parameters.len()
    }

    pub(crate) fn get_symbol_has_instance_method_of_object_type(&mut self, t: TypeId) -> Option<TypeId> {
        let name = self.known_symbol_property_name("hasInstance");
        if !self.all_types_assignable_to_kind(t, tf::NON_PRIMITIVE) {
            return None;
        }
        let property = self.get_property_of_type(t, name);
        if property == 0 {
            return None;
        }
        let method = self.get_type_of_symbol(property);
        (!self.get_signatures_of_type(method, false).is_empty()).then_some(method)
    }

    fn resolve_instanceof_expression(&mut self, node: Node, mode: u32) -> SignatureId {
        let right = self.child(node, F::Right);
        let right_type = self.check_expression(right, 0);
        if self.flags(right_type) & tf::ANY == 0 {
            if let Some(method) = self.get_symbol_has_instance_method_of_object_type(right_type) {
                let apparent = self.get_apparent_type(method);
                if self.is_error_type(apparent) {
                    return self.resolve_error_call(node);
                }
                let calls = self.get_signatures_of_type(apparent, false);
                let constructs = self.get_signatures_of_type(apparent, true);
                if self.is_untyped_function_call(method, apparent, calls.len(), constructs.len()) {
                    return self.untyped_call(node);
                }
                if !calls.is_empty() {
                    return self.resolve_call(node, calls.to_vec(), mode, 0, None);
                }
            } else {
                let function = self.global_function_type;
                if !(self.type_has_call_or_construct_signatures(right_type)
                    || self.is_type_related_to(right_type, function, Relation::Subtype))
                {
                    self.error(right, d::The_right_hand_side_of_an_instanceof_expression_must_be_either_of_type_any_a_class_function_or_other_type_assignable_to_the_Function_interface_type_or_an_object_type_with_a_Symbol_hasInstance_method, &[]);
                    return self.resolve_error_call(node);
                }
            }
        }
        self.any_signature
    }

    fn get_this_argument_of_call(&mut self, node: Node) -> Node {
        if self.kind(node) == k::BINARY_EXPRESSION {
            return self.child(node, F::Right);
        }
        if matches!(self.kind(node), k::CALL_EXPRESSION) {
            let expression = self.expression(node);
            let callee = self.at(expression, u::skip_outer_expressions(self.tree(expression), expression.id, u::outer::ALL));
            if matches!(self.kind(callee), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                return self.expression(callee);
            }
        }
        Node::NONE
    }

    fn get_this_argument_type(&mut self, node: Node) -> TypeId {
        if node.is_none() {
            return self.intrinsics.void;
        }
        let t = self.check_expression(node, 0);
        let parent = self.parent(node);
        let instanceof_right = self.kind(parent) == k::BINARY_EXPRESSION && self.child(parent, F::Right) == node;
        if !instanceof_right && u::is_optional_chain(self.tree(parent), parent.id) {
            self.unported("this arguments in optional chains");
        }
        t
    }

    fn infer_type_arguments(&mut self, call: &Call, signature: SignatureId, mode: u32, context: u32) -> Vec<TypeId> {
        let node = call.node;
        if self.is_jsx_opening_like(node) {
            return self.infer_jsx_type_arguments(node, signature, mode, context);
        }
        let type_parameters = self.signatures[signature as usize].type_parameters.clone().unwrap_or_else(empty_list);
        let skip_binding_patterns = type_parameters.iter().all(|&p| self.get_default_from_type_parameter(p) != 0);
        let contextual_flags = if skip_binding_patterns { context_flags::SKIP_BINDING_PATTERNS } else { context_flags::NONE };
        if let Some(contextual) = self.get_contextual_type(node, contextual_flags) {
            let target = self.get_return_type_of_signature(signature);
            if self.could_contain_type_variables(target) {
                let outer = self.get_inference_context(node);
                let from_binding_pattern = !skip_binding_patterns
                    && self.get_contextual_type(node, context_flags::SKIP_BINDING_PATTERNS) != Some(contextual);
                if !from_binding_pattern {
                    let clone = self.clone_inference_context(outer, iflags::NO_DEFAULT);
                    let outer_mapper = self.mapper_of_context(clone);
                    let instantiated = self.instantiate_type(contextual, outer_mapper);
                    let single = self.get_single_call_signature(instantiated);
                    let source = match single {
                        Some(s) if self.signatures[s as usize].type_parameters.is_some() => {
                            self.unported("generic contextual return signatures")
                        }
                        _ => instantiated,
                    };
                    self.infer_types(context, source, target, crate::generated::flags::inference_priority::RETURN_TYPE, false);
                }
                let flags = self.inference_contexts[context as usize].flags;
                let return_context = self.create_inference_context(&type_parameters, signature, flags, Relation::Assignable);
                let outer_return = if outer != 0 { self.create_outer_return_mapper(outer) } else { 0 };
                let return_source = self.instantiate_type(contextual, outer_return);
                self.infer_types(return_context, return_source, target, 0, false);
                let return_mapper = if self.context_has_inference_candidates(return_context) {
                    let part = self.clone_inferred_part_of_context(return_context);
                    self.mapper_of_context(part)
                } else {
                    0
                };
                self.inference_contexts[context as usize].return_mapper = return_mapper;
            }
        }
        let rest = self.get_non_array_rest_type(signature);
        let count = match rest {
            Some(_) => (self.get_parameter_count(signature) - 1).min(call.args.len()),
            None => call.args.len(),
        };
        if let Some(rest) = rest {
            if self.flags(rest) & tf::TYPE_PARAMETER != 0 {
                let spread = call.args.iter().skip(count).any(|&a| self.is_spread_argument(a));
                let arity = (!spread).then(|| call.args.len() - count);
                if let Some(info) = self.inference_contexts[context as usize]
                    .inferences
                    .iter_mut()
                    .find(|i| i.type_parameter == rest)
                {
                    info.implied_arity = arity;
                }
            }
        }
        if let Some(this_type) = self.get_this_type_of_signature(signature) {
            if self.could_contain_type_variables(this_type) {
                let this_node = self.get_this_argument_of_call(node);
                let t = self.get_this_argument_type(this_node);
                self.infer_types(context, t, this_type, 0, false);
            }
        }
        for i in 0..count {
            let arg = call.args[i];
            if matches!(arg, Arg::Node(n) if self.kind(n) == k::OMITTED_EXPRESSION) {
                continue;
            }
            let parameter = self.get_type_at_position(signature, i);
            if self.could_contain_type_variables(parameter) {
                let t = self.check_argument(arg, parameter, context, mode);
                self.infer_types(context, t, parameter, 0, false);
            }
        }
        if let Some(rest) = rest {
            if self.could_contain_type_variables(rest) {
                let spread = self.get_spread_argument_type(&call.args, count, rest, context, mode);
                self.infer_types(context, spread, rest, 0, false);
            }
        }
        self.get_inferred_types(context)
    }

    fn get_mutable_array_or_tuple_type(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::UNION != 0 {
            return self.map_type(t, |c, t| c.get_mutable_array_or_tuple_type(t));
        }
        let constraint = self.get_base_constraint_of_type(t);
        let constraint = if constraint != 0 { constraint } else { t };
        if self.flags(t) & tf::ANY != 0 || self.is_mutable_array_or_tuple(constraint) {
            return t;
        }
        if self.is_tuple_type(t) {
            let elements = self.get_type_arguments(t);
            let target = self.get_target_type(t);
            let flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list).to_vec();
            let names = self.object(target).labeled_element_declarations.clone().unwrap_or_else(empty_list).to_vec();
            let arity = self.get_type_reference_arity(t);
            return self.create_tuple_type(elements[..arity].to_vec(), Some(flags), false, names);
        }
        self.create_tuple_type(vec![t], Some(vec![ef::VARIADIC]), false, Vec::new())
    }

    pub(crate) fn get_spread_argument_type(&mut self, args: &[Arg], index: usize, rest: TypeId, context: u32, mode: u32) -> TypeId {
        let count = args.len();
        let const_context = self.is_const_type_variable(rest, 0);
        if count > 0 && index >= count - 1 {
            let arg = args[count - 1];
            if self.is_spread_argument(arg) {
                let (spread_type, error_node) = match arg {
                    Arg::Synthetic { type_, at, .. } => (type_, at),
                    Arg::Node(n) => {
                        let expression = self.expression(n);
                        (self.check_expression_in_inference(expression, rest, context, mode), expression)
                    }
                };
                if self.is_array_like_type(spread_type) {
                    return self.get_mutable_array_or_tuple_type(spread_type);
                }
                let undefined = self.intrinsics.undefined;
                let element = self.check_iterated_type_or_element_type(33, spread_type, undefined, error_node);
                return self.create_array_type(element, const_context);
            }
        }
        let mut types = Vec::new();
        let mut flags = Vec::new();
        let mut names = Vec::new();
        for i in index..count {
            let arg = args[i];
            if self.is_spread_argument(arg) {
                let (spread_type, error_node) = match arg {
                    Arg::Synthetic { type_, at, .. } => (type_, at),
                    Arg::Node(n) => {
                        let expression = self.expression(n);
                        (self.check_expression(expression, 0), expression)
                    }
                };
                if self.is_array_like_type(spread_type) {
                    types.push(spread_type);
                    flags.push(ef::VARIADIC);
                } else {
                    let undefined = self.intrinsics.undefined;
                    types.push(self.check_iterated_type_or_element_type(33, spread_type, undefined, error_node));
                    flags.push(ef::REST);
                }
            } else {
                let contextual = if self.is_tuple_type(rest) {
                    let unknown = self.intrinsics.unknown;
                    self.get_contextual_type_for_element_expression(
                        Some(rest),
                        (i - index) as isize,
                        Some(count - index),
                        None,
                        None,
                    )
                        .unwrap_or(unknown)
                } else {
                    let number = self.get_number_literal_type((i - index) as f64);
                    self.get_indexed_access_type_ex(
                        rest,
                        number,
                        crate::generated::flags::access_flags::CONTEXTUAL,
                        Node::NONE,
                        0,
                        None,
                    )
                };
                let t = self.check_argument(arg, contextual, context, mode);
                let primitive = const_context
                    || self.maybe_type_of_kind(
                        contextual,
                        tf::PRIMITIVE | tf::INDEX | tf::TEMPLATE_LITERAL | tf::STRING_MAPPING,
                    );
                types.push(if primitive {
                    self.get_regular_type_of_literal_type(t)
                } else {
                    self.get_widened_literal_type(t)
                });
                flags.push(ef::REQUIRED);
            }
            names.push(match arg {
                Arg::Synthetic { name, .. } => name,
                Arg::Node(_) => Node::NONE,
            });
        }
        if names.iter().any(|n| n.is_none()) {
            if names.iter().any(|n| n.is_some()) {
                self.unported("partly labelled spread arguments");
            }
            names.clear();
        }
        let readonly = const_context && !self.some_type(rest, |c, t| c.is_mutable_array_like_type(t));
        self.create_tuple_type(types, Some(flags), readonly, names)
    }

    pub(crate) fn check_type_arguments(
        &mut self,
        signature: SignatureId,
        nodes: &[Node],
        report: bool,
        head: Option<Message>,
    ) -> Option<Vec<TypeId>> {
        let declaration = self.signatures[signature as usize].declaration;
        let js = declaration.is_some() && self.is_in_js_file(declaration);
        let parameters = self.signatures[signature as usize].type_parameters.clone().unwrap_or_else(empty_list);
        let arguments: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
        let min = self.get_min_type_argument_count(&parameters);
        let filled = self.fill_missing_type_arguments(Some(arguments), &parameters, min, js);
        let mut mapper = 0;
        for i in 0..nodes.len() {
            if let Some(constraint) = self.get_constraint_of_type_parameter(parameters[i]) {
                let chain = (report && head.is_some())
                    .then(|| MessageChain::new(d::Type_0_does_not_satisfy_the_constraint_1, &[]));
                let message = head.unwrap_or(d::Type_0_does_not_satisfy_the_constraint_1);
                if mapper == 0 {
                    mapper = self.create_type_mapper(parameters.clone(), Some(filled.clone().into()));
                }
                let argument = filled[i];
                let instantiated = self.instantiate_type(constraint, mapper);
                let target = self.get_type_with_this_argument(instantiated, argument, false);
                let error_node = if report { nodes[i] } else { Node::NONE };
                if chain.is_some() {
                    self.unported("type argument errors under a head message");
                }
                if !self.check_type_related_to(argument, target, Relation::Assignable, error_node, Some(message), None, None) {
                    return None;
                }
            }
        }
        Some(filled)
    }

    /// The errors of passing the arguments to a signature; `None` where it accepts them.
    fn signature_applicability_error(
        &mut self,
        call: &Call,
        signature: SignatureId,
        relation: Relation,
        mode: u32,
        report: bool,
        chain: Option<&MessageChain>,
    ) -> Option<Vec<Diagnostic>> {
        let node = call.node;
        if self.is_jsx_opening_like(node) || self.kind(node) == k::JSX_OPENING_FRAGMENT {
            return self.jsx_applicability_error(node, signature, relation, mode, report, chain);
        }
        let mut output = ErrorOutput { errors: Vec::new(), skip_logging: true };
        let void = self.intrinsics.void;
        if let Some(this_type) = self.get_this_type_of_signature(signature) {
            let super_property = self.kind(node) == k::CALL_EXPRESSION && {
                let expression = self.expression(node);
                matches!(self.kind(expression), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) && {
                    let object = self.expression(expression);
                    self.kind(object) == k::SUPER_KEYWORD
                }
            };
            if this_type != void && !(self.kind(node) == k::NEW_EXPRESSION || super_property) {
                let this_node = self.get_this_argument_of_call(node);
                let t = self.get_this_argument_type(this_node);
                let error_node = if !report {
                    Node::NONE
                } else if this_node.is_some() {
                    this_node
                } else {
                    node
                };
                if !self.check_type_related_to(
                    t,
                    this_type,
                    relation,
                    error_node,
                    Some(d::The_this_context_of_type_0_is_not_assignable_to_method_s_this_of_type_1),
                    chain,
                    Some(&mut output),
                ) {
                    return Some(output.errors);
                }
            }
        }
        let head = d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1;
        let rest = self.get_non_array_rest_type(signature);
        let count = match rest {
            Some(_) => (self.get_parameter_count(signature) - 1).min(call.args.len()),
            None => call.args.len(),
        };
        for i in 0..count {
            let arg = call.args[i];
            if matches!(arg, Arg::Node(n) if self.kind(n) == k::OMITTED_EXPRESSION) {
                continue;
            }
            let parameter = self.get_type_at_position(signature, i);
            let t = self.check_argument(arg, parameter, 0, mode);
            let checked = if mode & check_mode::SKIP_CONTEXT_SENSITIVE != 0 {
                self.get_regular_type_of_object_literal(t)
            } else {
                t
            };
            let at = self.argument_check_node(arg);
            let error_node = if report { at } else { Node::NONE };
            if !self.check_type_related_to_and_optionally_elaborate(
                checked,
                parameter,
                relation,
                error_node,
                at,
                Some(head),
                chain,
                Some(&mut output),
            ) {
                self.maybe_add_missing_await(report, &mut output, error_node, checked, parameter, relation);
                return Some(output.errors);
            }
        }
        if let Some(rest) = rest {
            let spread = self.get_spread_argument_type(&call.args, count, rest, 0, mode);
            let remaining = call.args.len().saturating_sub(count);
            let mut error_node = Node::NONE;
            let mut span = None;
            if report {
                if remaining == 0 {
                    error_node = node;
                } else {
                    let first = self.arg_node(call.args[count]);
                    error_node = if remaining == 1 {
                        self.argument_check_node(call.args[count])
                    } else {
                        // A synthetic expression spanning the remaining arguments.
                        let last = self.arg_node(call.args[call.args.len() - 1]);
                        let start = self.diagnostic_for_node(first, head, &[]).start;
                        let end = self.tree(last).node(last.id).end;
                        span = Some((start, end - start));
                        first
                    };
                }
            }
            let ok = self.check_type_related_to(spread, rest, relation, error_node, Some(head), None, Some(&mut output));
            if !ok {
                if let (Some((start, length)), Some(diagnostic)) = (span, output.errors.first_mut()) {
                    diagnostic.start = start;
                    diagnostic.length = length;
                }
                self.maybe_add_missing_await(report, &mut output, error_node, spread, rest, relation);
                return Some(output.errors);
            }
        }
        None
    }

    fn maybe_add_missing_await(
        &mut self,
        report: bool,
        output: &mut ErrorOutput,
        error_node: Node,
        source: TypeId,
        target: TypeId,
        relation: Relation,
    ) {
        if error_node.is_none() || !report || output.errors.is_empty() {
            return;
        }
        let then = self.atoms.intern(&"then".encode_utf16().collect::<Vec<u16>>());
        if self.get_property_of_type(source, then) == 0 {
            return;
        }
        if self.get_property_of_type(target, then) != 0 && self.get_awaited_type_of_promise(target).is_some() {
            return;
        }
        if let Some(awaited) = self.get_awaited_type_of_promise(source) {
            if self.is_type_related_to(awaited, target, relation) {
                let hint = self.diagnostic_for_node(error_node, d::Did_you_forget_to_use_await, &[]);
                output.errors[0].related.push(hint);
            }
        }
    }

    /// Where `argument` is among the effective arguments of a call.
    pub(crate) fn effective_argument_index(&mut self, call: Node, argument: Node) -> Option<usize> {
        if !matches!(self.kind(call), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            self.unported("effective arguments of this call");
        }
        let arguments = self.get_effective_call_arguments(call);
        arguments.iter().position(|&a| matches!(a, Arg::Node(n) if n == argument))
    }

    pub(crate) fn get_effective_call_arguments(&mut self, node: Node) -> Vec<Arg> {
        if self.kind(node) == k::BINARY_EXPRESSION {
            return vec![Arg::Node(self.child(node, F::Left))];
        }
        if self.is_jsx_opening_like(node) || self.kind(node) == k::JSX_OPENING_FRAGMENT {
            return self.jsx_call_arguments(node);
        }
        if self.kind(node) == k::DECORATOR {
            return self.get_effective_decorator_arguments(node);
        }
        if self.kind(node) == k::TAGGED_TEMPLATE_EXPRESSION {
            let template = self.child(node, F::Template);
            let strings = self.get_global_type("TemplateStringsArray", 0, true);
            let mut args = vec![Arg::Synthetic { at: template, type_: strings, spread: false, name: Node::NONE }];
            if self.kind(template) == k::TEMPLATE_EXPRESSION {
                for span in self.elements(template, F::TemplateSpans) {
                    args.push(Arg::Node(self.expression(span)));
                }
            }
            return args;
        }
        let arguments = self.elements(node, F::Arguments);
        let Some(spread) = arguments.iter().position(|&a| self.kind(a) == k::SPREAD_ELEMENT) else {
            return arguments.into_iter().map(Arg::Node).collect();
        };
        let mut effective: Vec<Arg> = arguments[..spread].iter().map(|&a| Arg::Node(a)).collect();
        for &argument in &arguments[spread..] {
            let spread_type = if self.kind(argument) == k::SPREAD_ELEMENT {
                let expression = self.expression(argument);
                let t = if self.flow.loops.is_empty() {
                    self.check_expression_cached(expression, 0)
                } else {
                    self.check_expression(expression, 0)
                };
                Some(t)
            } else {
                None
            };
            match spread_type {
                Some(t) if self.is_tuple_type(t) => {
                    let elements = self.get_type_arguments(t);
                    let target = self.get_target_type(t);
                    let flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list);
                    let names = self.object(target).labeled_element_declarations.clone();
                    let arity = self.get_type_reference_arity(t);
                    for (i, &element) in elements.iter().take(arity).enumerate() {
                        let type_ = if flags[i] & ef::REST != 0 { self.create_array_type(element, false) } else { element };
                        effective.push(Arg::Synthetic {
                            at: argument,
                            type_,
                            spread: flags[i] & ef::VARIABLE != 0,
                            name: names.as_ref().map_or(Node::NONE, |n| n[i]),
                        });
                    }
                }
                _ => effective.push(Arg::Node(argument)),
            }
        }
        effective
    }

    fn argument_arity_error(&mut self, call: &Call, signatures: &[SignatureId], head: Option<Message>) -> Diagnostic {
        let node = call.node;
        let args = call.args.len();
        if let Some(spread) = self.spread_argument_index(&call.args) {
            let at = self.arg_node(call.args[spread]);
            return self.diagnostic_for_node(
                at,
                d::A_spread_argument_must_either_have_a_tuple_type_or_be_passed_to_a_rest_parameter,
                &[],
            );
        }
        let mut min = usize::MAX;
        let mut max = 0;
        let mut max_below: isize = isize::MIN;
        let mut min_above = usize::MAX;
        let mut closest = None;
        let mut has_rest = false;
        for &signature in signatures {
            let min_parameter = self.get_min_argument_count(signature, 0);
            let max_parameter = self.get_parameter_count(signature);
            if min_parameter < min {
                min = min_parameter;
                closest = Some(signature);
            }
            max = max.max(max_parameter);
            if min_parameter < args && min_parameter as isize > max_below {
                max_below = min_parameter as isize;
            }
            if args < max_parameter && max_parameter < min_above {
                min_above = max_parameter;
            }
        }
        for &signature in signatures {
            has_rest |= self.has_effective_rest_parameter(signature);
        }
        let range = if has_rest || min >= max { min.to_string() } else { format!("{min}-{max}") };
        let void_promise = !has_rest && range == "1" && args == 0 && self.is_promise_resolve_arity_error(node);
        let message = if self.kind(node) == k::DECORATOR {
            if has_rest {
                d::The_runtime_will_invoke_the_decorator_with_1_arguments_but_the_decorator_expects_at_least_0
            } else {
                d::The_runtime_will_invoke_the_decorator_with_1_arguments_but_the_decorator_expects_0
            }
        } else if has_rest {
            d::Expected_at_least_0_arguments_but_got_1
        } else if void_promise {
            d::Expected_0_arguments_but_got_1_Did_you_forget_to_include_void_in_your_type_argument_to_Promise
        } else {
            d::Expected_0_arguments_but_got_1
        };
        let range: Vec<u16> = range.encode_utf16().collect();
        let count: Vec<u16> = args.to_string().encode_utf16().collect();
        if min < args && args < max {
            let below: Vec<u16> = max_below.to_string().encode_utf16().collect();
            let above: Vec<u16> = min_above.to_string().encode_utf16().collect();
            let mut chain = MessageChain::new(
                d::No_overload_expects_0_arguments_but_overloads_do_exist_that_expect_either_1_or_2_arguments,
                &[&count, &below, &above],
            );
            if let Some(head) = head {
                chain = MessageChain::chain(Some(chain), head, &[]);
            }
            self.diagnostic_for_call(node, chain)
        } else if args < min {
            let mut chain = MessageChain::new(message, &[&range, &count]);
            if let Some(head) = head {
                chain = MessageChain::chain(Some(chain), head, &[]);
            }
            let mut diagnostic = self.diagnostic_for_call(node, chain);
            let declaration = closest.map_or(Node::NONE, |s| self.signatures[s as usize].declaration);
            if declaration.is_some() {
                let this = closest.is_some_and(|s| self.signatures[s as usize].this_parameter != 0);
                let parameters = self.elements(declaration, F::Parameters);
                if let Some(&parameter) = parameters.get(if this { args + 1 } else { args }) {
                    let name = self.name(parameter);
                    let rest = self.child(parameter, F::DotDotDotToken).is_some();
                    let related = if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                        self.diagnostic_for_node(parameter, d::An_argument_matching_this_binding_pattern_was_not_provided, &[])
                    } else if rest {
                        let text = self.atoms.get(self.text(name)).to_vec();
                        self.diagnostic_for_node(parameter, d::Arguments_for_the_rest_parameter_0_were_not_provided, &[&text])
                    } else {
                        let text = if name.is_some() { self.atoms.get(self.text(name)).to_vec() } else { count.clone() };
                        self.diagnostic_for_node(parameter, d::An_argument_for_0_was_not_provided, &[&text])
                    };
                    diagnostic.related.push(related);
                }
            }
            diagnostic
        } else {
            let first = self.arg_node(call.args[max]);
            let last = self.arg_node(call.args[call.args.len() - 1]);
            let source = &self.program.files[first.file as usize].text;
            let pos = self.tree(first).node(first.id).pos as usize;
            let mut end = self.tree(last).node(last.id).end as usize;
            if end == pos {
                end += 1;
            }
            let start = chars::skip_trivia(source, pos);
            let mut chain = MessageChain::new(message, &[&range, &count]);
            if let Some(head) = head {
                chain = MessageChain::chain(Some(chain), head, &[]);
            }
            let mut diagnostic = self.diagnostic_for_node_from_chain(first, chain);
            diagnostic.start = start as u32;
            diagnostic.length = (end - start) as u32;
            diagnostic
        }
    }

    fn is_promise_resolve_arity_error(&mut self, node: Node) -> bool {
        if self.kind(node) != k::CALL_EXPRESSION {
            return false;
        }
        let expression = self.expression(node);
        if self.kind(expression) != k::IDENTIFIER {
            return false;
        }
        let name = self.text(expression);
        let symbol = self.resolve_name(expression, name, sf::VALUE, None, false, false);
        if symbol == 0 {
            return false;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || self.kind(declaration) != k::PARAMETER {
            return false;
        }
        let function = self.parent(declaration);
        if !matches!(self.kind(function), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
            return false;
        }
        let new = self.parent(function);
        if self.kind(new) != k::NEW_EXPRESSION {
            return false;
        }
        let constructor = self.expression(new);
        if self.kind(constructor) != k::IDENTIFIER {
            return false;
        }
        let global = self.get_global_symbol("Promise", sf::VALUE, false);
        if global == 0 {
            return false;
        }
        self.get_resolved_symbol(constructor) == global
    }

    fn type_argument_arity_error(
        &mut self,
        node: Node,
        signatures: &[SignatureId],
        head: Option<Message>,
    ) -> Diagnostic {
        let nodes = self.elements(node, F::TypeArguments);
        let count = nodes.len();
        let count_text: Vec<u16> = count.to_string().encode_utf16().collect();
        let (message, arguments): (Message, Vec<Vec<u16>>) = if signatures.len() == 1 {
            let parameters =
                self.signatures[signatures[0] as usize].type_parameters.clone().unwrap_or_else(empty_list);
            let min = self.get_min_type_argument_count(&parameters);
            let max = parameters.len();
            let range = if min < max { format!("{min}-{max}") } else { min.to_string() };
            (d::Expected_0_type_arguments_but_got_1, vec![range.encode_utf16().collect(), count_text])
        } else {
            let mut below: Option<usize> = None;
            let mut above: Option<usize> = None;
            for &signature in signatures {
                let parameters =
                    self.signatures[signature as usize].type_parameters.clone().unwrap_or_else(empty_list);
                let min = self.get_min_type_argument_count(&parameters);
                let max = parameters.len();
                if min > count {
                    above = Some(above.map_or(min, |a| a.min(min)));
                } else if max < count {
                    below = Some(below.map_or(max, |b| b.max(max)));
                }
            }
            match (below, above) {
                (Some(below), Some(above)) => (
                    d::No_overload_expects_0_type_arguments_but_overloads_do_exist_that_expect_either_1_or_2_type_arguments,
                    vec![count_text, below.to_string().encode_utf16().collect(), above.to_string().encode_utf16().collect()],
                ),
                _ => (
                    d::Expected_0_type_arguments_but_got_1,
                    vec![below.or(above).unwrap_or(0).to_string().encode_utf16().collect(), count_text],
                ),
            }
        };
        let arguments: Vec<&[u16]> = arguments.iter().map(|a| a.as_slice()).collect();
        let mut chain = MessageChain::new(message, &arguments);
        if let Some(head) = head {
            chain = MessageChain::chain(Some(chain), head, &[]);
        }
        let (pos, end, _) = self.list_info(node, F::TypeArguments).unwrap_or((0, 0, false));
        let start = chars::skip_trivia(&self.program.files[node.file as usize].text, pos);
        let mut diagnostic = self.diagnostic_for_node_from_chain(node, chain);
        diagnostic.start = start as u32;
        diagnostic.length = (end.max(start) - start) as u32;
        diagnostic
    }

    pub(crate) fn resolve_call(
        &mut self,
        node: Node,
        signatures: Vec<SignatureId>,
        mode: u32,
        chain_flags: u32,
        mut head: Option<Message>,
    ) -> SignatureId {
        let mut type_arguments = Vec::new();
        let is_super = self.kind(node) == k::CALL_EXPRESSION && {
            let expression = self.expression(node);
            self.kind(expression) == k::SUPER_KEYWORD
        };
        if !is_super {
            type_arguments = self.elements(node, F::TypeArguments);
            for &argument in &type_arguments {
                self.check_source_element(argument);
            }
        }
        let mut candidates = self.reorder_candidates(&signatures, chain_flags);
        if candidates.is_empty() {
            let chain = MessageChain::new(d::Call_target_does_not_contain_any_signatures, &[]);
            let diagnostic = self.diagnostic_for_call(node, chain);
            self.add_diagnostic(diagnostic);
            return self.resolve_error_call(node);
        }
        let args = self.get_effective_call_arguments(node);
        let single_non_generic =
            candidates.len() == 1 && self.signatures[candidates[0] as usize].type_parameters.is_none();
        let mut arg_check_mode = 0;
        if !single_non_generic
            && args.iter().any(|&a| match a {
                Arg::Node(n) => self.is_context_sensitive(n),
                Arg::Synthetic { .. } => false,
            })
        {
            arg_check_mode = check_mode::SKIP_CONTEXT_SENSITIVE;
        }
        let mut call = Call { node, args, type_arguments, arg_check_mode };
        let mut rejected = Rejected::default();
        let mut result = None;
        if candidates.len() > 1 {
            result = self.choose_overload(&mut call, &mut candidates, Relation::Subtype, single_non_generic, &mut rejected);
        }
        if result.is_none() {
            result = self.choose_overload(&mut call, &mut candidates, Relation::Assignable, single_non_generic, &mut rejected);
        }
        let cached = self.node_links(node).resolved_signature;
        if cached != Some(self.resolving_signature) {
            return cached.expect("a resolved signature");
        }
        if let Some(result) = result {
            return result;
        }
        let result = self.candidate_for_overload_failure(&mut call, &mut candidates);
        self.node_links_mut(node).resolved_signature = Some(result);
        if head.is_none() && self.kind(node) == k::BINARY_EXPRESSION {
            head = Some(d::The_left_hand_side_of_an_instanceof_expression_must_be_assignable_to_the_first_argument_of_the_right_hand_side_s_Symbol_hasInstance_method);
        }
        if !rejected.argument_errors.is_empty() {
            self.report_argument_errors(&mut call, &candidates, &rejected.argument_errors, head);
        } else if let Some(candidate) = rejected.arity_error {
            let diagnostic = self.argument_arity_error(&call, &[candidate], head);
            self.add_diagnostic(diagnostic);
        } else if let Some(candidate) = rejected.type_argument_error {
            let nodes = self.elements(node, F::TypeArguments);
            self.check_type_arguments(candidate, &nodes, true, head);
        } else {
            let count = call.type_arguments.len();
            let fitting: Vec<SignatureId> =
                signatures.iter().copied().filter(|&s| self.has_correct_type_argument_arity(s, count)).collect();
            let diagnostic = if fitting.is_empty() {
                self.type_argument_arity_error(node, &signatures, head)
            } else {
                self.argument_arity_error(&call, &fitting, head)
            };
            self.add_diagnostic(diagnostic);
        }
        result
    }

    fn report_argument_errors(
        &mut self,
        call: &mut Call,
        candidates: &[SignatureId],
        rejected: &[SignatureId],
        head: Option<Message>,
    ) {
        let node = call.node;
        if rejected.len() == 1 || rejected.len() > 3 {
            let last = rejected[rejected.len() - 1];
            let mut chain: Option<MessageChain> = None;
            if rejected.len() > 3 {
                chain = Some(MessageChain::new(d::The_last_overload_gave_the_following_error, &[]));
                chain = Some(MessageChain::chain(chain, d::No_overload_matches_this_call, &[]));
            }
            if let Some(head) = head {
                chain = Some(MessageChain::chain(chain, head, &[]));
            }
            let diagnostics = self
                .signature_applicability_error(call, last, Relation::Assignable, 0, true, chain.as_ref())
                .expect("an error for the last overload");
            for mut diagnostic in diagnostics {
                let declaration = self.signatures[last as usize].declaration;
                if declaration.is_some() && rejected.len() > 3 {
                    let related = self.diagnostic_for_node(declaration, d::The_last_overload_is_declared_here, &[]);
                    diagnostic.related.push(related);
                }
                self.add_implementation_success(call, last, &mut diagnostic);
                self.add_diagnostic(diagnostic);
            }
            return;
        }
        let mut all: Vec<Vec<Diagnostic>> = Vec::new();
        let mut max = 0;
        let mut min = usize::MAX;
        let mut min_index = 0;
        for (i, &candidate) in rejected.iter().enumerate() {
            let signature = self.signature_to_string(candidate, false);
            let number: Vec<u16> = (i + 1).to_string().encode_utf16().collect();
            let total: Vec<u16> = candidates.len().to_string().encode_utf16().collect();
            let chain = MessageChain::new(d::Overload_0_of_1_2_gave_the_following_error, &[&number, &total, &signature]);
            let diagnostics = self
                .signature_applicability_error(call, candidate, Relation::Assignable, 0, true, Some(&chain))
                .expect("an error for the overload");
            if diagnostics.len() <= min {
                min = diagnostics.len();
                min_index = i;
            }
            max = max.max(diagnostics.len());
            all.push(diagnostics);
        }
        let diagnostics: Vec<Diagnostic> =
            if max > 1 { all.swap_remove(min_index) } else { all.into_iter().flatten().collect() };
        let mut chain = MessageChain::new(d::No_overload_matches_this_call, &[]);
        chain.next = diagnostics.iter().map(|d| d.message.clone()).collect();
        if let Some(head) = head {
            chain = MessageChain::chain(Some(chain), head, &[]);
        }
        let related: Vec<Diagnostic> = diagnostics.iter().flat_map(|d| d.related.clone()).collect();
        let first = diagnostics[0].clone();
        let mut diagnostic = if diagnostics
            .iter()
            .all(|d| d.start == first.start && d.length == first.length && d.file == first.file)
        {
            Diagnostic::new(first.file, first.start, first.length, chain)
        } else {
            let at = self.call_error_node(node);
            self.diagnostic_for_node_from_chain(at, chain)
        };
        diagnostic.related = related;
        self.add_implementation_success(call, rejected[0], &mut diagnostic);
        self.add_diagnostic(diagnostic);
    }

    fn add_implementation_success(&mut self, call: &mut Call, failed: SignatureId, diagnostic: &mut Diagnostic) {
        let declaration = self.signatures[failed as usize].declaration;
        if declaration.is_none() {
            return;
        }
        let symbol = self.get_symbol_of_declaration(declaration);
        if symbol == 0 {
            return;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.len() <= 1 {
            return;
        }
        let implementation = declarations.iter().copied().find(|&d| {
            rustaco_ts_syntax::utilities::is_function_like_declaration_kind(self.kind(d))
                && self.child(d, F::Body).is_some()
        });
        let Some(implementation) = implementation else { return };
        let candidate = self.get_signature_from_declaration(implementation);
        let single = self.signatures[candidate as usize].type_parameters.is_none();
        let mut rejected = Rejected::default();
        if self
            .choose_overload(call, &mut vec![candidate], Relation::Assignable, single, &mut rejected)
            .is_some()
        {
            let related = self.diagnostic_for_node(
                implementation,
                d::The_call_would_have_succeeded_against_this_implementation_but_implementation_signatures_of_overloads_are_not_externally_visible,
                &[],
            );
            diagnostic.related.push(related);
        }
    }

    fn choose_overload(
        &mut self,
        call: &mut Call,
        candidates: &mut [SignatureId],
        relation: Relation,
        single_non_generic: bool,
        rejected: &mut Rejected,
    ) -> Option<SignatureId> {
        *rejected = Rejected::default();
        if single_non_generic {
            let candidate = candidates[0];
            if !call.type_arguments.is_empty() || !self.has_correct_arity(call, candidate) {
                return None;
            }
            if self.signature_applicability_error(call, candidate, relation, 0, false, None).is_some() {
                rejected.argument_errors = vec![candidate];
                return None;
            }
            return Some(candidate);
        }
        for i in 0..candidates.len() {
            let candidate = candidates[i];
            let count = call.type_arguments.len();
            if !self.has_correct_type_argument_arity(candidate, count) || !self.has_correct_arity(call, candidate) {
                continue;
            }
            let checked;
            let mut context = 0;
            let type_parameters = self.signatures[candidate as usize].type_parameters.clone();
            if let Some(type_parameters) = type_parameters {
                let arguments = if !call.type_arguments.is_empty() {
                    let nodes = call.type_arguments.clone();
                    match self.check_type_arguments(candidate, &nodes, false, None) {
                        Some(arguments) => arguments,
                        None => {
                            rejected.type_argument_error = Some(candidate);
                            continue;
                        }
                    }
                } else {
                    context = self.create_inference_context(&type_parameters, candidate, 0, Relation::Assignable);
                    let mode = call.arg_check_mode | check_mode::SKIP_GENERIC_FUNCTIONS;
                    let arguments = self.infer_type_arguments(call, candidate, mode, context);
                    if self.inference_contexts[context as usize].flags & iflags::SKIPPED_GENERIC_FUNCTION != 0 {
                        call.arg_check_mode |= check_mode::SKIP_GENERIC_FUNCTIONS;
                    }
                    arguments
                };
                let declaration = self.signatures[candidate as usize].declaration;
                let js = declaration.is_some() && self.is_in_js_file(declaration);
                let instantiated = self.get_signature_instantiation(candidate, arguments, js);
                if self.get_non_array_rest_type(candidate).is_some() && !self.has_correct_arity(call, instantiated) {
                    rejected.arity_error = Some(instantiated);
                    continue;
                }
                checked = instantiated;
            } else {
                checked = candidate;
            }
            if self
                .signature_applicability_error(call, checked, relation, call.arg_check_mode, false, None)
                .is_some()
            {
                rejected.argument_errors.push(checked);
                continue;
            }
            let mut checked = checked;
            if call.arg_check_mode != 0 {
                call.arg_check_mode = 0;
                if context != 0 {
                    let arguments = self.infer_type_arguments(call, candidate, 0, context);
                    let declaration = self.signatures[candidate as usize].declaration;
                    let js = declaration.is_some() && self.is_in_js_file(declaration);
                    checked = self.get_signature_instantiation(candidate, arguments, js);
                    if self.get_non_array_rest_type(candidate).is_some() && !self.has_correct_arity(call, checked) {
                        rejected.arity_error = Some(checked);
                        continue;
                    }
                }
                if self.signature_applicability_error(call, checked, relation, 0, false, None).is_some() {
                    rejected.argument_errors.push(checked);
                    continue;
                }
            }
            candidates[i] = checked;
            return Some(checked);
        }
        None
    }

    fn candidate_for_overload_failure(&mut self, call: &mut Call, candidates: &mut Vec<SignatureId>) -> SignatureId {
        self.check_node_deferred(call.node);
        if candidates.len() == 1 || candidates.iter().any(|&s| self.signatures[s as usize].type_parameters.is_some()) {
            self.pick_longest_candidate_signature(call, candidates)
        } else {
            self.union_of_signatures_for_overload_failure(candidates)
        }
    }

    fn union_of_signatures_for_overload_failure(&mut self, candidates: &[SignatureId]) -> SignatureId {
        let this_parameters: Vec<SymbolId> = candidates
            .iter()
            .map(|&s| self.signatures[s as usize].this_parameter)
            .filter(|&p| p != 0)
            .collect();
        let mut this_parameter = 0;
        if !this_parameters.is_empty() {
            let types: Vec<TypeId> = this_parameters.iter().map(|&p| self.get_type_of_parameter(p)).collect();
            let union = self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0);
            this_parameter = self.create_symbol_with_type(this_parameters[0], union);
        }
        let non_rest = |c: &Self, s: SignatureId| {
            let count = c.signatures[s as usize].parameters.len();
            if c.signatures[s as usize].flags & sg::HAS_REST_PARAMETER != 0 {
                count - 1
            } else {
                count
            }
        };
        let mut min = u32::MAX;
        let mut max = 0;
        for &s in candidates {
            let count = non_rest(self, s);
            min = min.min(count as u32);
            max = max.max(count);
        }
        let mut parameters = Vec::new();
        for i in 0..max {
            let mut symbols = Vec::new();
            for &s in candidates {
                let signature = &self.signatures[s as usize];
                let rest = signature.flags & sg::HAS_REST_PARAMETER != 0;
                if rest && i + 1 >= signature.parameters.len() {
                    symbols.extend(signature.parameters.last().copied());
                } else if let Some(&p) = signature.parameters.get(i) {
                    symbols.push(p);
                }
            }
            let mut types = Vec::new();
            for &s in candidates {
                types.extend(self.try_get_type_at_position(s, i));
            }
            let union = self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0);
            parameters.push(self.create_symbol_with_type(symbols[0], union));
        }
        let rest_symbols: Vec<SymbolId> = candidates
            .iter()
            .filter(|&&s| self.signatures[s as usize].flags & sg::HAS_REST_PARAMETER != 0)
            .filter_map(|&s| self.signatures[s as usize].parameters.last().copied())
            .collect();
        let mut flags = sg::IS_SIGNATURE_CANDIDATE_FOR_OVERLOAD_FAILURE;
        if !rest_symbols.is_empty() {
            let mut types = Vec::new();
            for &s in candidates {
                types.extend(self.try_get_rest_type_of_signature(s));
            }
            let union = self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0);
            let array = self.create_array_type(union, false);
            parameters.push(self.create_symbol_with_type(rest_symbols[0], array));
            flags |= sg::HAS_REST_PARAMETER;
        }
        if candidates.iter().any(|&s| self.signatures[s as usize].flags & sg::HAS_LITERAL_TYPES != 0) {
            flags |= sg::HAS_LITERAL_TYPES;
        }
        let returns: Vec<TypeId> = candidates.iter().map(|&s| self.get_return_type_of_signature(s)).collect();
        let returned = self.get_intersection_type(&returns);
        let declaration = self.signatures[candidates[0] as usize].declaration;
        self.create_signature(Signature {
            flags,
            declaration,
            parameters: parameters.into(),
            this_parameter,
            resolved_return_type: Some(returned),
            min_argument_count: min,
            ..Default::default()
        })
    }

    fn try_get_rest_type_of_signature(&mut self, s: SignatureId) -> Option<TypeId> {
        if self.signatures[s as usize].flags & sg::HAS_REST_PARAMETER == 0 {
            return None;
        }
        let last = *self.signatures[s as usize].parameters.last()?;
        let rest = self.get_type_of_symbol(last);
        let number = self.intrinsics.number;
        self.get_index_type_of_type(rest, number)
    }

    fn pick_longest_candidate_signature(&mut self, call: &mut Call, candidates: &mut [SignatureId]) -> SignatureId {
        let count = call.args.len();
        let mut best = 0;
        let mut max_params: isize = -1;
        for (i, &candidate) in candidates.iter().enumerate() {
            let parameters = self.get_parameter_count(candidate);
            if self.has_effective_rest_parameter(candidate) || parameters >= count {
                best = i;
                break;
            }
            if parameters as isize > max_params {
                max_params = parameters as isize;
                best = i;
            }
        }
        let candidate = candidates[best];
        let Some(type_parameters) = self.signatures[candidate as usize].type_parameters.clone() else {
            return candidate;
        };
        let nodes = if matches!(self.kind(call.node), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            self.elements(call.node, F::TypeArguments)
        } else {
            Vec::new()
        };
        let arguments = if self.has_list(call.node, F::TypeArguments) {
            let mut arguments: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
            arguments.truncate(type_parameters.len());
            while arguments.len() < type_parameters.len() {
                let p = type_parameters[arguments.len()];
                let mut t = self.get_default_from_type_parameter(p);
                if t == 0 {
                    t = self.get_constraint_of_type_parameter(p).unwrap_or(0);
                }
                if t == 0 {
                    t = self.intrinsics.unknown;
                }
                arguments.push(t);
            }
            arguments
        } else {
            let context = self.create_inference_context(&type_parameters, candidate, 0, Relation::Assignable);
            let mode = call.arg_check_mode | check_mode::SKIP_CONTEXT_SENSITIVE | check_mode::SKIP_GENERIC_FUNCTIONS;
            self.infer_type_arguments(call, candidate, mode, context)
        };
        let mapper = self.create_type_mapper(type_parameters, Some(arguments.into()));
        let instantiated = self.instantiate_signature(candidate, mapper, true);
        candidates[best] = instantiated;
        instantiated
    }
}
