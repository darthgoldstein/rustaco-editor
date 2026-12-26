//! Iteration types of iterables, iterators and generators.

use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::declared::utf16;
use super::relations::{ErrorOutput, Relation};
use super::Checker;
use crate::diagnostics::Diagnostic;
use crate::generated::flags::{object_flags as of, symbol_flags as sf, type_facts as facts, type_flags as tf, union_reduction};

/// `IterationUse`.
pub(crate) mod iteration_use {
    pub const ALLOWS_SYNC_ITERABLES: u32 = 1;
    pub const ALLOWS_ASYNC_ITERABLES: u32 = 2;
    pub const ALLOWS_STRING_INPUT: u32 = 4;
    pub const FOR_OF: u32 = 8;
    pub const YIELD_STAR: u32 = 16;
    pub const SPREAD: u32 = 32;
    pub const DESTRUCTURING: u32 = 64;
    pub const POSSIBLY_OUT_OF_BOUNDS: u32 = 128;
}

use iteration_use as iu;

/// `IterationTypeKind`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum IterationKind {
    Yield,
    Return,
    Next,
}

#[derive(Clone, Copy)]
pub(crate) struct IterationTypes {
    pub yield_type: TypeId,
    pub return_type: TypeId,
    pub next_type: TypeId,
    /// `anyIterationTypes`, which absorbs the others it is combined with.
    any: bool,
}

impl IterationTypes {
    pub(crate) fn get(&self, kind: IterationKind) -> TypeId {
        match kind {
            IterationKind::Yield => self.yield_type,
            IterationKind::Return => self.return_type,
            IterationKind::Next => self.next_type,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum IterationCache {
    Iterable(bool),
    Iterator(bool),
    IteratorResult,
}

impl<'p> Checker<'p> {
    fn any_iteration_types(&self) -> IterationTypes {
        let any = self.intrinsics.any;
        IterationTypes { yield_type: any, return_type: any, next_type: any, any: true }
    }

    /// `createIterationTypes`; 0 takes the default.
    fn iteration_types(&self, yield_type: TypeId, return_type: TypeId, next_type: TypeId) -> IterationTypes {
        let never = self.intrinsics.never;
        IterationTypes {
            yield_type: if yield_type != 0 { yield_type } else { never },
            return_type: if return_type != 0 { return_type } else { never },
            next_type: if next_type != 0 { next_type } else { self.intrinsics.unknown },
            any: false,
        }
    }

    fn combine_iteration_types(&mut self, all: &[Option<IterationTypes>]) -> Option<IterationTypes> {
        let mut yields = Vec::new();
        let mut returns = Vec::new();
        let mut nexts = Vec::new();
        for types in all.iter().flatten() {
            if types.any {
                return Some(self.any_iteration_types());
            }
            yields.push(types.yield_type);
            returns.push(types.return_type);
            nexts.push(types.next_type);
        }
        if yields.is_empty() {
            return None;
        }
        let yield_type = self.get_union_type(&yields);
        let return_type = self.get_union_type(&returns);
        let next_type = self.get_intersection_type(&nexts);
        Some(self.iteration_types(yield_type, return_type, next_type))
    }

    /// A global type that may be missing from the library; 0 then.
    fn optional_global(&mut self, name: &str, arity: usize) -> TypeId {
        self.get_global_type_or_zero(name, arity)
    }

    fn required_global(&mut self, name: &str, arity: usize) -> TypeId {
        let t = self.get_global_type_or_zero(name, arity);
        if t != 0 {
            return t;
        }
        let t = self.get_global_type(name, arity, true);
        if t == self.intrinsics.empty_generic || t == self.intrinsics.empty_object {
            0
        } else {
            t
        }
    }

    fn is_reference_to(&self, t: TypeId, target: TypeId) -> bool {
        target != 0 && self.object_flags(t) & of::REFERENCE != 0 && self.object(t).target == target
    }

    fn builtin_iterator_return_type(&self) -> TypeId {
        if self.program.options.strict_builtin_iterator_return() {
            self.intrinsics.undefined
        } else {
            self.intrinsics.any
        }
    }

    fn is_reference_to_builtin_iterator(&mut self, t: TypeId, is_async: bool) -> bool {
        let names: &[&str] = if is_async {
            &["ReadableStreamAsyncIterator"]
        } else {
            &["ArrayIterator", "MapIterator", "SetIterator", "StringIterator"]
        };
        for name in names {
            let target = self.optional_global(name, 1);
            if self.is_reference_to(t, target) {
                return true;
            }
        }
        false
    }

    fn resolve_iteration_type(&mut self, t: TypeId, is_async: bool, error_node: Node) -> TypeId {
        if is_async {
            self.awaited_type_with_message(
                t,
                error_node,
                d::Type_of_await_operand_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member,
            )
        } else {
            t
        }
    }

    /// `getAwaitedType` with its error; 0 where the type cannot be awaited.
    fn awaited_type_with_message(&mut self, t: TypeId, error_node: Node, message: Message) -> TypeId {
        if error_node.is_some() {
            self.check_awaited_type(t, true, error_node, message)
        } else {
            self.get_awaited_type(t)
        }
    }

    pub(crate) fn known_symbol_property_name(&mut self, name: &str) -> rustaco_ts_syntax::ast::Atom {
        let constructor = self.get_global_symbol("Symbol", sf::VALUE, false);
        if constructor != 0 {
            let constructor_type = self.get_type_of_symbol(constructor);
            let atom = self.atom(name);
            if let Some(unique) = self.get_type_of_property_of_type(constructor_type, atom) {
                if self.is_type_usable_as_property_name(unique) {
                    return self.get_property_name_from_type(unique);
                }
            }
        }
        self.atom(&format!("__@{name}"))
    }

    pub(crate) fn check_right_hand_side_of_for_of(&mut self, statement: Node) -> TypeId {
        let awaited = self.child(statement, F::AwaitModifier).is_some();
        let use_ = if awaited {
            iu::ALLOWS_SYNC_ITERABLES | iu::ALLOWS_ASYNC_ITERABLES | iu::ALLOWS_STRING_INPUT | iu::FOR_OF
        } else {
            iu::ALLOWS_SYNC_ITERABLES | iu::ALLOWS_STRING_INPUT | iu::FOR_OF
        };
        let expression = self.expression(statement);
        let input = self.check_non_null_expression(expression);
        let undefined = self.intrinsics.undefined;
        self.check_iterated_type_or_element_type(use_, input, undefined, expression)
    }

    /// The type of the elements a spread of `node` adds.
    pub(crate) fn check_spread_expression(&mut self, node: Node, mode: u32) -> TypeId {
        if self.program.options.emit_script_target() < 2 {
            self.check_external_emit_helpers(node);
        }
        let expression = self.expression(node);
        let spread = self.check_expression(expression, mode);
        let undefined = self.intrinsics.undefined;
        self.check_iterated_type_or_element_type(iu::ALLOWS_SYNC_ITERABLES | iu::SPREAD, spread, undefined, expression)
    }

    pub(crate) fn check_iterated_type_or_element_type(
        &mut self,
        use_: u32,
        input: TypeId,
        sent: TypeId,
        error_node: Node,
    ) -> TypeId {
        if self.flags(input) & tf::ANY != 0 {
            return input;
        }
        self.get_iterated_type_or_element_type(use_, input, sent, error_node, true).unwrap_or(self.intrinsics.any)
    }

    pub(crate) fn include_undefined_in_index_signature(&mut self, t: TypeId) -> TypeId {
        if self.program.options.no_unchecked_indexed_access {
            let missing = self.intrinsics.missing;
            self.get_union_type(&[t, missing])
        } else {
            t
        }
    }

    pub(crate) fn get_iterated_type_or_element_type(
        &mut self,
        use_: u32,
        input: TypeId,
        sent: TypeId,
        error_node: Node,
        check_assignability: bool,
    ) -> Option<TypeId> {
        let allow_async = use_ & iu::ALLOWS_ASYNC_ITERABLES != 0;
        if input == self.intrinsics.never {
            if error_node.is_some() {
                self.report_type_not_iterable(error_node, input, allow_async);
            }
            return None;
        }
        let uplevel = self.program.options.emit_script_target() >= 2;
        let downlevel = !uplevel && self.program.options.downlevel_iteration;
        let out_of_bounds = self.program.options.no_unchecked_indexed_access && use_ & iu::POSSIBLY_OUT_OF_BOUNDS != 0;
        if uplevel || downlevel || allow_async {
            let types = self.get_iteration_types_of_iterable(input, use_, if uplevel { error_node } else { Node::NONE });
            if check_assignability {
                if let Some(types) = types {
                    let diagnostic = if use_ & iu::FOR_OF != 0 {
                        Some(d::Cannot_iterate_value_because_the_next_method_of_its_iterator_expects_type_1_but_for_of_will_always_send_0)
                    } else if use_ & iu::SPREAD != 0 {
                        Some(d::Cannot_iterate_value_because_the_next_method_of_its_iterator_expects_type_1_but_array_spread_will_always_send_0)
                    } else if use_ & iu::DESTRUCTURING != 0 {
                        Some(d::Cannot_iterate_value_because_the_next_method_of_its_iterator_expects_type_1_but_array_destructuring_will_always_send_0)
                    } else if use_ & iu::YIELD_STAR != 0 {
                        Some(d::Cannot_delegate_iteration_to_value_because_the_next_method_of_its_iterator_expects_type_1_but_the_containing_generator_will_always_send_0)
                    } else {
                        None
                    };
                    if let Some(message) = diagnostic {
                        self.check_type_assignable_to(sent, types.next_type, error_node, Some(message));
                    }
                }
            }
            if types.is_some() || uplevel {
                let yield_type = types.map(|t| t.yield_type);
                return match yield_type {
                    Some(t) if out_of_bounds => Some(self.include_undefined_in_index_signature(t)),
                    other => other,
                };
            }
        }
        let mut array = input;
        let mut has_string = false;
        let string_like = tf::STRING_LIKE;
        if use_ & iu::ALLOWS_STRING_INPUT != 0 {
            if self.flags(array) & tf::UNION != 0 {
                let types = self.types_of(input);
                let filtered: Vec<TypeId> = types.iter().copied().filter(|&t| self.flags(t) & string_like == 0).collect();
                if filtered.len() != types.len() {
                    array = self.get_union_type_ex(&filtered, union_reduction::SUBTYPE, 0, None, 0);
                }
            } else if self.flags(array) & string_like != 0 {
                array = self.intrinsics.never;
            }
            has_string = array != input;
            if has_string && self.flags(array) & tf::NEVER != 0 {
                let string = self.intrinsics.string;
                return Some(if out_of_bounds { self.include_undefined_in_index_signature(string) } else { string });
            }
        }
        if !self.is_array_like_type(array) {
            if error_node.is_some() {
                let allows_strings = use_ & iu::ALLOWS_STRING_INPUT != 0 && !has_string;
                let (message, maybe_await) = self.iteration_diagnostic_details(use_, input, allows_strings, downlevel);
                let awaitable = maybe_await && self.get_awaited_type_of_promise(array).is_some();
                let text = self.type_to_string(array);
                self.error_and_maybe_suggest_await(error_node, awaitable, message, &[&text]);
            }
            return if has_string {
                let string = self.intrinsics.string;
                Some(if out_of_bounds { self.include_undefined_in_index_signature(string) } else { string })
            } else {
                None
            };
        }
        let number = self.intrinsics.number;
        let element = self.get_index_type_of_type(array, number);
        if has_string {
            if let Some(element) = element {
                if self.flags(element) & string_like != 0 && !self.program.options.no_unchecked_indexed_access {
                    return Some(self.intrinsics.string);
                }
                let mut types = vec![element, self.intrinsics.string];
                if out_of_bounds {
                    types.push(self.intrinsics.undefined);
                }
                return Some(self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0));
            }
        }
        if use_ & iu::POSSIBLY_OUT_OF_BOUNDS != 0 {
            element.map(|t| self.include_undefined_in_index_signature(t))
        } else {
            element
        }
    }

    fn iteration_diagnostic_details(
        &mut self,
        use_: u32,
        input: TypeId,
        allows_strings: bool,
        downlevel: bool,
    ) -> (Message, bool) {
        if downlevel {
            return if allows_strings {
                (d::Type_0_is_not_an_array_type_or_a_string_type_or_does_not_have_a_Symbol_iterator_method_that_returns_an_iterator, true)
            } else {
                (d::Type_0_is_not_an_array_type_or_does_not_have_a_Symbol_iterator_method_that_returns_an_iterator, true)
            };
        }
        if self.get_iteration_type_of_iterable(use_, IterationKind::Yield, input, Node::NONE).is_some() {
            return (d::Type_0_can_only_be_iterated_through_when_using_the_downlevelIteration_flag_or_with_a_target_of_es2015_or_higher, false);
        }
        let symbol = self.ty(input).symbol;
        if symbol != 0 {
            let name = String::from_utf16_lossy(self.atoms.get(self.symbol(symbol).name));
            if matches!(
                name.as_str(),
                "Float32Array"
                    | "Float64Array"
                    | "Int16Array"
                    | "Int32Array"
                    | "Int8Array"
                    | "NodeList"
                    | "Uint16Array"
                    | "Uint32Array"
                    | "Uint8Array"
                    | "Uint8ClampedArray"
            ) {
                return (d::Type_0_can_only_be_iterated_through_when_using_the_downlevelIteration_flag_or_with_a_target_of_es2015_or_higher, true);
            }
        }
        if allows_strings {
            (d::Type_0_is_not_an_array_type_or_a_string_type, true)
        } else {
            (d::Type_0_is_not_an_array_type, true)
        }
    }

    pub(crate) fn error_and_maybe_suggest_await(
        &mut self,
        node: Node,
        maybe_missing_await: bool,
        message: Message,
        args: &[&[u16]],
    ) {
        let diagnostic = self.iteration_diagnostic(node, maybe_missing_await, message, args);
        self.add_diagnostic(diagnostic);
    }

    fn iteration_diagnostic(&mut self, node: Node, maybe_missing_await: bool, message: Message, args: &[&[u16]]) -> Diagnostic {
        let mut diagnostic = self.diagnostic_for_node(node, message, args);
        if maybe_missing_await {
            let related = self.diagnostic_for_node(node, d::Did_you_forget_to_use_await, &[]);
            diagnostic.related.push(related);
        }
        diagnostic
    }

    pub(crate) fn get_iteration_type_of_iterable(
        &mut self,
        use_: u32,
        kind: IterationKind,
        input: TypeId,
        error_node: Node,
    ) -> Option<TypeId> {
        if self.flags(input) & tf::ANY != 0 {
            return None;
        }
        self.get_iteration_types_of_iterable(input, use_, error_node).map(|t| t.get(kind))
    }

    fn type_not_iterable(&mut self, error_node: Node, t: TypeId, allow_async: bool) -> Diagnostic {
        let message = if allow_async {
            d::Type_0_must_have_a_Symbol_asyncIterator_method_that_returns_an_async_iterator
        } else {
            d::Type_0_must_have_a_Symbol_iterator_method_that_returns_an_iterator
        };
        let mut suggest_await = self.get_awaited_type_of_promise(t).is_some();
        if !suggest_await && !allow_async {
            let parent = self.parent(error_node);
            if self.kind(parent) == k::FOR_OF_STATEMENT && self.expression(parent) == error_node {
                let iterable = self.optional_global("AsyncIterable", 3);
                if iterable != 0 {
                    let any = self.intrinsics.any;
                    let target = self.create_type_from_generic_global_type(iterable, vec![any, any, any]);
                    suggest_await = self.is_type_assignable_to(t, target);
                }
            }
        }
        let text = self.type_to_string(t);
        self.iteration_diagnostic(error_node, suggest_await, message, &[&text])
    }

    fn report_type_not_iterable(&mut self, error_node: Node, t: TypeId, allow_async: bool) {
        let diagnostic = self.type_not_iterable(error_node, t, allow_async);
        self.add_diagnostic(diagnostic);
    }

    pub(crate) fn get_iteration_types_of_iterable(&mut self, t: TypeId, use_: u32, error_node: Node) -> Option<IterationTypes> {
        if t == self.intrinsics.silent_never {
            let never = self.intrinsics.silent_never;
            return Some(IterationTypes { yield_type: never, return_type: never, next_type: never, any: false });
        }
        if self.flags(t) & tf::ANY != 0 {
            return Some(self.any_iteration_types());
        }
        let allow_async = use_ & iu::ALLOWS_ASYNC_ITERABLES != 0;
        if self.flags(t) & tf::UNION == 0 {
            let mut errors = Vec::new();
            let types = self.iteration_types_of_iterable_worker(t, use_, error_node, &mut errors);
            if types.is_none() {
                if error_node.is_some() {
                    let mut diagnostic = self.type_not_iterable(error_node, t, allow_async);
                    diagnostic.related.extend(errors);
                    self.add_diagnostic(diagnostic);
                }
                return None;
            }
            for diagnostic in errors {
                self.add_diagnostic(diagnostic);
            }
            return types;
        }
        let key = (t, IterationCache::Iterable(allow_async));
        if let Some(&cached) = self.iteration_types_cache.get(&key) {
            return cached;
        }
        let mut all = Vec::new();
        for constituent in self.types_of(t) {
            let mut errors = Vec::new();
            let types = self.iteration_types_of_iterable_worker(constituent, use_, error_node, &mut errors);
            if types.is_none() {
                if error_node.is_some() {
                    let mut diagnostic = self.type_not_iterable(error_node, t, allow_async);
                    diagnostic.related.extend(errors);
                    self.add_diagnostic(diagnostic);
                }
                self.iteration_types_cache.insert(key, None);
                return None;
            }
            for diagnostic in errors {
                self.add_diagnostic(diagnostic);
            }
            all.push(types);
        }
        let combined = if all.is_empty() { None } else { self.combine_iteration_types(&all) };
        self.iteration_types_cache.insert(key, combined);
        combined
    }

    fn async_from_sync_iteration_types(&mut self, types: Option<IterationTypes>, error_node: Node) -> Option<IterationTypes> {
        let types = types?;
        if types.any {
            return Some(types);
        }
        if error_node.is_some() {
            self.get_global_type_alias_symbol("Awaited", 1);
        }
        let message = d::Type_of_await_operand_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member;
        let yielded = self.awaited_type_with_message(types.yield_type, error_node, message);
        let returned = self.awaited_type_with_message(types.return_type, error_node, message);
        let any = self.intrinsics.any;
        Some(self.iteration_types(
            if yielded != 0 { yielded } else { any },
            if returned != 0 { returned } else { any },
            types.next_type,
        ))
    }

    fn iteration_types_of_iterable_worker(
        &mut self,
        t: TypeId,
        use_: u32,
        error_node: Node,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<IterationTypes> {
        if self.flags(t) & tf::ANY != 0 {
            return Some(self.any_iteration_types());
        }
        let no_cache = error_node.is_some();
        if use_ & iu::ALLOWS_ASYNC_ITERABLES != 0 {
            if let Some(&cached) = self.iteration_types_cache.get(&(t, IterationCache::Iterable(true))) {
                if cached.is_some() || error_node.is_none() {
                    return cached;
                }
            }
            if let Some(types) = self.iteration_types_of_iterable_fast(t, true) {
                return Some(types);
            }
        }
        if use_ & iu::ALLOWS_SYNC_ITERABLES != 0 {
            let cached = self.iteration_types_cache.get(&(t, IterationCache::Iterable(false))).copied();
            if let Some(cached) = cached {
                if cached.is_some() || error_node.is_none() {
                    return if use_ & iu::ALLOWS_ASYNC_ITERABLES != 0 && cached.is_some() {
                        let converted = self.async_from_sync_iteration_types(cached, error_node);
                        if !no_cache {
                            self.iteration_types_cache.insert((t, IterationCache::Iterable(true)), converted);
                        }
                        converted
                    } else {
                        cached
                    };
                }
            }
            if let Some(types) = self.iteration_types_of_iterable_fast(t, false) {
                return if use_ & iu::ALLOWS_ASYNC_ITERABLES != 0 {
                    let converted = self.async_from_sync_iteration_types(Some(types), error_node);
                    if !no_cache {
                        self.iteration_types_cache.insert((t, IterationCache::Iterable(true)), converted);
                    }
                    converted
                } else {
                    Some(types)
                };
            }
        }
        if use_ & iu::ALLOWS_ASYNC_ITERABLES != 0 {
            let types = self.iteration_types_of_iterable_slow(t, true, error_node, errors, no_cache);
            if types.is_some() {
                return types;
            }
        }
        if use_ & iu::ALLOWS_SYNC_ITERABLES != 0 {
            let types = self.iteration_types_of_iterable_slow(t, false, error_node, errors, no_cache);
            if types.is_some() {
                return if use_ & iu::ALLOWS_ASYNC_ITERABLES != 0 {
                    let converted = self.async_from_sync_iteration_types(types, error_node);
                    if !no_cache {
                        self.iteration_types_cache.insert((t, IterationCache::Iterable(true)), converted);
                    }
                    converted
                } else {
                    types
                };
            }
        }
        None
    }

    fn iteration_types_of_iterable_fast(&mut self, t: TypeId, is_async: bool) -> Option<IterationTypes> {
        let names: [&str; 4] = if is_async {
            ["AsyncIterable", "AsyncIteratorObject", "AsyncIterableIterator", "AsyncGenerator"]
        } else {
            ["Iterable", "IteratorObject", "IterableIterator", "Generator"]
        };
        let mut matched = false;
        for name in names {
            let target = self.optional_global(name, 3);
            if self.is_reference_to(t, target) {
                matched = true;
                break;
            }
        }
        let (yield_type, return_type, next_type) = if matched {
            let arguments = self.get_type_arguments(t);
            (arguments[0], arguments[1], arguments[2])
        } else if self.is_reference_to_builtin_iterator(t, is_async) {
            let arguments = self.get_type_arguments(t);
            (arguments[0], self.builtin_iterator_return_type(), self.intrinsics.unknown)
        } else {
            return None;
        };
        let resolved_yield = self.resolve_iteration_type(yield_type, is_async, Node::NONE);
        let resolved_return = self.resolve_iteration_type(return_type, is_async, Node::NONE);
        let types = self.iteration_types(
            if resolved_yield != 0 { resolved_yield } else { yield_type },
            if resolved_return != 0 { resolved_return } else { return_type },
            next_type,
        );
        self.iteration_types_cache.insert((t, IterationCache::Iterable(is_async)), Some(types));
        Some(types)
    }

    fn iteration_types_of_iterable_slow(
        &mut self,
        t: TypeId,
        is_async: bool,
        error_node: Node,
        errors: &mut Vec<Diagnostic>,
        no_cache: bool,
    ) -> Option<IterationTypes> {
        let key = (t, IterationCache::Iterable(is_async));
        let name = self.known_symbol_property_name(if is_async { "asyncIterator" } else { "iterator" });
        let method = self.get_property_of_type(t, name);
        let method_type = (method != 0 && self.symbol(method).flags & sf::OPTIONAL == 0).then(|| self.get_type_of_symbol(method));
        if method_type.is_some_and(|m| self.flags(m) & tf::ANY != 0) {
            let any = Some(self.any_iteration_types());
            if !no_cache {
                self.iteration_types_cache.insert(key, any);
            }
            return any;
        }
        let all: Vec<SignatureId> = match method_type {
            Some(m) => self.get_signatures_of_type(m, false).to_vec(),
            None => Vec::new(),
        };
        let mut valid = Vec::new();
        for &signature in &all {
            if self.get_min_argument_count(signature, 0) == 0 {
                valid.push(signature);
            }
        }
        if valid.is_empty() {
            if error_node.is_some() && !all.is_empty() {
                let global = self.required_global(if is_async { "AsyncIterable" } else { "Iterable" }, 3);
                if global != 0 {
                    let mut output = ErrorOutput { errors: Vec::new(), skip_logging: true };
                    self.check_type_related_to(t, global, Relation::Assignable, error_node, None, None, Some(&mut output));
                    errors.extend(output.errors);
                }
            }
            if !no_cache {
                self.iteration_types_cache.insert(key, None);
            }
            return None;
        }
        let returns: Vec<TypeId> = valid.iter().map(|&s| self.get_return_type_of_signature(s)).collect();
        let iterator = self.get_intersection_type(&returns);
        let types = self.iteration_types_of_iterator_worker(iterator, is_async, error_node, errors, no_cache);
        if !no_cache {
            self.iteration_types_cache.insert(key, types);
        }
        types
    }

    pub(crate) fn get_iteration_types_of_iterator(&mut self, t: TypeId, is_async: bool) -> Option<IterationTypes> {
        let mut errors = Vec::new();
        self.iteration_types_of_iterator_worker(t, is_async, Node::NONE, &mut errors, false)
    }

    fn iteration_types_of_iterator_worker(
        &mut self,
        t: TypeId,
        is_async: bool,
        error_node: Node,
        errors: &mut Vec<Diagnostic>,
        no_cache: bool,
    ) -> Option<IterationTypes> {
        if self.flags(t) & tf::ANY != 0 {
            return Some(self.any_iteration_types());
        }
        let key = (t, IterationCache::Iterator(is_async));
        if let Some(&cached) = self.iteration_types_cache.get(&key) {
            if cached.is_some() || error_node.is_none() {
                return cached;
            }
        }
        if let Some(types) = self.iteration_types_of_iterator_fast(t, is_async) {
            return Some(types);
        }
        let next = self.iteration_types_of_method(t, is_async, "next", error_node, errors);
        let returned = self.iteration_types_of_method(t, is_async, "return", error_node, errors);
        let thrown = self.iteration_types_of_method(t, is_async, "throw", error_node, errors);
        let combined = self.combine_iteration_types(&[next, returned, thrown]);
        if !no_cache {
            self.iteration_types_cache.insert(key, combined);
        }
        combined
    }

    fn iteration_types_of_iterator_fast(&mut self, t: TypeId, is_async: bool) -> Option<IterationTypes> {
        let names: [&str; 4] = if is_async {
            ["AsyncIterableIterator", "AsyncIterator", "AsyncIteratorObject", "AsyncGenerator"]
        } else {
            ["IterableIterator", "Iterator", "IteratorObject", "Generator"]
        };
        let mut matched = false;
        for name in names {
            let target = self.optional_global(name, 3);
            if self.is_reference_to(t, target) {
                matched = true;
                break;
            }
        }
        let types = if matched {
            let arguments = self.get_type_arguments(t);
            self.iteration_types(arguments[0], arguments[1], arguments[2])
        } else if self.is_reference_to_builtin_iterator(t, is_async) {
            let yield_type = self.get_type_arguments(t)[0];
            let returned = self.builtin_iterator_return_type();
            self.iteration_types(yield_type, returned, self.intrinsics.unknown)
        } else {
            return None;
        };
        self.iteration_types_cache.insert((t, IterationCache::Iterator(is_async)), Some(types));
        Some(types)
    }

    fn is_iterator_result(&mut self, t: TypeId, returned: bool) -> bool {
        let done = self.atom("done");
        let done_type = self.get_type_of_property_of_type(t, done).unwrap_or(self.intrinsics.false_);
        let expected = if returned { self.intrinsics.true_ } else { self.intrinsics.false_ };
        self.is_type_assignable_to(expected, done_type)
    }

    fn iteration_types_of_iterator_result(&mut self, t: TypeId) -> Option<IterationTypes> {
        if self.flags(t) & tf::ANY != 0 {
            return Some(self.any_iteration_types());
        }
        let key = (t, IterationCache::IteratorResult);
        if let Some(&cached) = self.iteration_types_cache.get(&key) {
            return cached;
        }
        let yield_result = self.optional_global("IteratorYieldResult", 1);
        let return_result = self.optional_global("IteratorReturnResult", 1);
        let result = if self.is_reference_to(t, yield_result) {
            let yield_type = self.get_type_arguments(t)[0];
            Some(self.iteration_types(yield_type, 0, 0))
        } else if self.is_reference_to(t, return_result) {
            let return_type = self.get_type_arguments(t)[0];
            Some(self.iteration_types(0, return_type, 0))
        } else {
            let value = self.atom("value");
            let yielding = self.filter_type(t, |c, t| c.is_iterator_result(t, false));
            let yield_type = if yielding != self.intrinsics.never {
                self.get_type_of_property_of_type(yielding, value)
            } else {
                None
            };
            let returning = self.filter_type(t, |c, t| c.is_iterator_result(t, true));
            let return_type = if returning != self.intrinsics.never {
                self.get_type_of_property_of_type(returning, value)
            } else {
                None
            };
            if yield_type.is_none() && return_type.is_none() {
                None
            } else {
                let void = self.intrinsics.void;
                Some(self.iteration_types(yield_type.unwrap_or(0), return_type.unwrap_or(void), 0))
            }
        };
        self.iteration_types_cache.insert(key, result);
        result
    }

    fn iteration_method_error(&mut self, error_node: Node, message: Message, name: &str, errors: &mut Vec<Diagnostic>) {
        let text = utf16(name);
        let diagnostic = self.diagnostic_for_node(error_node, message, &[&text]);
        errors.push(diagnostic);
    }

    fn iteration_types_of_method(
        &mut self,
        t: TypeId,
        is_async: bool,
        method_name: &str,
        error_node: Node,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<IterationTypes> {
        let is_next = method_name == "next";
        let is_return = method_name == "return";
        let is_throw = method_name == "throw";
        let atom = self.atom(method_name);
        let method = self.get_property_of_type(t, atom);
        if method == 0 && !is_next {
            return None;
        }
        let method_type = if method != 0 && !(is_next && self.symbol(method).flags & sf::OPTIONAL != 0) {
            let declared = self.get_type_of_symbol(method);
            Some(if is_next { declared } else { self.get_type_with_facts(declared, facts::NE_UNDEFINED_OR_NULL) })
        } else {
            None
        };
        if method_type.is_some_and(|m| self.flags(m) & tf::ANY != 0) {
            return Some(self.any_iteration_types());
        }
        let signatures: Vec<SignatureId> = match method_type {
            Some(m) => self.get_signatures_of_type(m, false).to_vec(),
            None => Vec::new(),
        };
        if signatures.is_empty() {
            if error_node.is_some() {
                let message = if is_next {
                    if is_async { d::An_async_iterator_must_have_a_next_method } else { d::An_iterator_must_have_a_next_method }
                } else if is_async {
                    d::The_0_property_of_an_async_iterator_must_be_a_method
                } else {
                    d::The_0_property_of_an_iterator_must_be_a_method
                };
                self.iteration_method_error(error_node, message, method_name, errors);
            }
            return None;
        }
        let method_symbol = method_type.map_or(0, |m| self.ty(m).symbol);
        if method_symbol != 0 && signatures.len() == 1 {
            let generator = self.optional_global(if is_async { "AsyncGenerator" } else { "Generator" }, 3);
            let iterator = self.optional_global(if is_async { "AsyncIterator" } else { "Iterator" }, 3);
            let member_of = |c: &mut Self, global: TypeId| -> bool {
                if global == 0 {
                    return false;
                }
                let symbol = c.ty(global).symbol;
                if symbol == 0 {
                    return false;
                }
                let members = c.symbol(symbol).members;
                c.table_get(members, atom) == method_symbol
            };
            let is_generator = member_of(self, generator);
            let is_iterator = !is_generator && member_of(self, iterator);
            if is_generator || is_iterator {
                let global = if is_generator { generator } else { iterator };
                let mapper = self.object(method_type.expect("a method type")).mapper;
                let parameters = self.object(global).type_parameters.clone().unwrap_or_else(empty_list);
                let yield_type = self.get_mapped_type(parameters[0], mapper);
                let return_type = self.get_mapped_type(parameters[1], mapper);
                let next_type = if is_next { self.get_mapped_type(parameters[2], mapper) } else { 0 };
                return Some(self.iteration_types(yield_type, return_type, next_type));
            }
        }
        let mut parameter_types = Vec::new();
        let mut return_types = Vec::new();
        for &signature in &signatures {
            if !is_throw && !self.signatures[signature as usize].parameters.is_empty() {
                parameter_types.push(self.get_type_at_position(signature, 0));
            }
            return_types.push(self.get_return_type_of_signature(signature));
        }
        let mut returns = Vec::new();
        let mut next_type = 0;
        if !is_throw {
            let parameter = if parameter_types.is_empty() {
                self.intrinsics.unknown
            } else {
                self.get_union_type(&parameter_types)
            };
            if is_next {
                next_type = parameter;
            } else if is_return {
                let resolved = self.resolve_iteration_type(parameter, is_async, error_node);
                returns.push(if resolved != 0 { resolved } else { self.intrinsics.any });
            }
        }
        let method_return = if return_types.is_empty() {
            self.intrinsics.never
        } else {
            self.get_intersection_type(&return_types)
        };
        let resolved = self.resolve_iteration_type(method_return, is_async, error_node);
        let resolved = if resolved != 0 { resolved } else { self.intrinsics.any };
        let yield_type = match self.iteration_types_of_iterator_result(resolved) {
            None => {
                if error_node.is_some() {
                    let message = if is_async {
                        d::The_type_returned_by_the_0_method_of_an_async_iterator_must_be_a_promise_for_a_type_with_a_value_property
                    } else {
                        d::The_type_returned_by_the_0_method_of_an_iterator_must_have_a_value_property
                    };
                    self.iteration_method_error(error_node, message, method_name, errors);
                }
                returns.push(self.intrinsics.any);
                self.intrinsics.any
            }
            Some(types) => {
                returns.push(types.return_type);
                types.yield_type
            }
        };
        let returned = self.get_union_type(&returns);
        Some(self.iteration_types(yield_type, returned, next_type))
    }

    // ---- generators ---------------------------------------------------------------------------

    pub(crate) fn get_iteration_types_of_generator_function_return_type(
        &mut self,
        t: TypeId,
        is_async: bool,
    ) -> Option<IterationTypes> {
        if self.flags(t) & tf::ANY != 0 {
            return Some(self.any_iteration_types());
        }
        let use_ = if is_async { iu::ALLOWS_ASYNC_ITERABLES } else { iu::ALLOWS_SYNC_ITERABLES };
        match self.get_iteration_types_of_iterable(t, use_, Node::NONE) {
            Some(types) => Some(types),
            None => self.get_iteration_types_of_iterator(t, is_async),
        }
    }

    pub(crate) fn get_iteration_type_of_generator_function_return_type(
        &mut self,
        kind: IterationKind,
        return_type: TypeId,
        is_async: bool,
    ) -> Option<TypeId> {
        if self.flags(return_type) & tf::ANY != 0 {
            return None;
        }
        self.get_iteration_types_of_generator_function_return_type(return_type, is_async).map(|t| t.get(kind))
    }

    pub(crate) fn create_generator_type(&mut self, yield_type: TypeId, return_type: TypeId, next_type: TypeId, is_async: bool) -> TypeId {
        let generator = self.optional_global(if is_async { "AsyncGenerator" } else { "Generator" }, 3);
        let yielded = self.resolve_iteration_type(yield_type, is_async, Node::NONE);
        let yield_type = if yielded != 0 { yielded } else { self.intrinsics.unknown };
        let returned = self.resolve_iteration_type(return_type, is_async, Node::NONE);
        let return_type = if returned != 0 { returned } else { self.intrinsics.unknown };
        if generator == 0 {
            let name = if is_async { "AsyncIterableIterator" } else { "IterableIterator" };
            let iterable = self.optional_global(name, 3);
            if iterable != 0 {
                return self.create_type_from_generic_global_type(iterable, vec![yield_type, return_type, next_type]);
            }
            self.required_global(name, 3);
            return self.intrinsics.empty_object;
        }
        self.create_type_from_generic_global_type(generator, vec![yield_type, return_type, next_type])
    }

    pub(crate) fn check_generator_instantiation_assignability_to_return_type(
        &mut self,
        return_type: TypeId,
        function_flags: u32,
        error_node: Node,
    ) -> bool {
        let is_async = function_flags & 2 != 0;
        let yield_type = self
            .get_iteration_type_of_generator_function_return_type(IterationKind::Yield, return_type, is_async)
            .unwrap_or(self.intrinsics.any);
        let returned = self
            .get_iteration_type_of_generator_function_return_type(IterationKind::Return, return_type, is_async)
            .unwrap_or(yield_type);
        let next = self
            .get_iteration_type_of_generator_function_return_type(IterationKind::Next, return_type, is_async)
            .unwrap_or(self.intrinsics.unknown);
        let generator = self.create_generator_type(yield_type, returned, next, is_async);
        if error_node.is_some() {
            self.check_type_assignable_to(generator, return_type, error_node, None)
        } else {
            self.is_type_assignable_to(generator, return_type)
        }
    }

    pub(crate) fn get_contextual_iteration_type(&mut self, kind: IterationKind, function: Node) -> Option<TypeId> {
        let is_async = self.function_flags(function) & 2 != 0;
        let contextual = self.get_contextual_return_type(function, 0)?;
        self.get_iteration_type_of_generator_function_return_type(kind, contextual, is_async)
    }

    pub(crate) fn check_yield_expression(&mut self, node: Node) -> TypeId {
        // The grammar checks.
        if self.node_flags(node) & rustaco_ts_syntax::ast::flags::YIELD_CONTEXT == 0 {
            self.grammar_error_on_first_token(node, d::A_yield_expression_is_only_allowed_in_a_generator_body);
        }
        if self.is_in_parameter_initializer_before_containing_function(node) {
            self.error(node, d::yield_expressions_cannot_be_used_in_a_parameter_initializer, &[]);
        }
        let function = rustaco_ts_syntax::utilities::containing_function(self.tree(node), node.id);
        let function = self.at(node, function);
        if function.is_none() {
            return self.intrinsics.any;
        }
        let flags = self.function_flags(function);
        if flags & 1 == 0 {
            return self.intrinsics.any;
        }
        let is_async = flags & 2 != 0;
        let delegating = self.child(node, F::AsteriskToken).is_some();
        let target = self.program.options.emit_script_target();
        if delegating {
            if is_async && target < 5 {
                self.check_external_emit_helpers(node);
            }
            if !is_async && target < 2 && self.program.options.downlevel_iteration {
                self.check_external_emit_helpers(node);
            }
        }
        let mut return_type = self.get_return_type_from_annotation(function);
        if let Some(t) = return_type {
            if self.flags(t) & tf::UNION != 0 {
                return_type = Some(self.filter_type(t, |c, part| {
                    c.check_generator_instantiation_assignability_to_return_type(part, flags, Node::NONE)
                }));
            }
        }
        let types = return_type.and_then(|t| self.get_iteration_types_of_generator_function_return_type(t, is_async));
        let signature_yield = types.map_or(self.intrinsics.any, |t| t.yield_type);
        let signature_next = types.map_or(self.intrinsics.any, |t| t.next_type);
        let operand = self.expression(node);
        let operand_type = if operand.is_some() {
            self.check_expression(operand, 0)
        } else {
            self.intrinsics.undefined_widening
        };
        let yielded = self.get_yielded_type_of_yield_expression(node, operand_type, signature_next, is_async);
        if return_type.is_some() && yielded != 0 {
            let at = if operand.is_some() { operand } else { node };
            self.check_type_assignable_to_and_optionally_elaborate(yielded, signature_yield, at, operand, None);
        }
        if delegating {
            let use_ = if is_async { 19 } else { 17 };
            return self
                .get_iteration_type_of_iterable(use_, IterationKind::Return, operand_type, operand)
                .unwrap_or(self.intrinsics.any);
        } else if let Some(return_type) = return_type {
            return self
                .get_iteration_type_of_generator_function_return_type(IterationKind::Next, return_type, is_async)
                .unwrap_or(self.intrinsics.any);
        }
        match self.get_contextual_iteration_type(IterationKind::Next, function) {
            Some(t) => t,
            None => {
                if self.program.options.no_implicit_any() && !self.expression_result_is_unused(node) {
                    let contextual = self.get_contextual_type(node, 0);
                    if contextual.is_none_or(|t| self.flags(t) & tf::ANY != 0) {
                        self.error(
                            node,
                            d::yield_expression_implicitly_results_in_an_any_type_because_its_containing_generator_lacks_a_return_type_annotation,
                            &[],
                        );
                    }
                }
                self.intrinsics.any
            }
        }
    }

    pub(crate) fn expression_result_is_unused(&self, mut node: Node) -> bool {
        loop {
            let parent = self.parent(node);
            match self.kind(parent) {
                k::PARENTHESIZED_EXPRESSION => node = parent,
                k::EXPRESSION_STATEMENT | k::VOID_EXPRESSION => return true,
                k::FOR_STATEMENT => {
                    return self.initializer(parent) == node || self.child(parent, F::Incrementor) == node
                }
                k::BINARY_EXPRESSION if self.operator(parent) == k::COMMA_TOKEN => {
                    if node == self.child(parent, F::Left) {
                        return true;
                    }
                    node = parent;
                }
                _ => return false,
            }
        }
    }

    pub(crate) fn get_contextual_type_for_yield_operand(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let function = rustaco_ts_syntax::utilities::containing_function(self.tree(node), node.id);
        let function = self.at(node, function);
        if function.is_none() {
            return None;
        }
        let function_flags = self.function_flags(function);
        let mut contextual = self.get_contextual_return_type(function, flags)?;
        let is_async = function_flags & 2 != 0;
        let delegating = self.child(node, F::AsteriskToken).is_some();
        if !delegating && self.flags(contextual) & tf::UNION != 0 {
            contextual = self.filter_type(contextual, |c, t| {
                c.get_iteration_type_of_generator_function_return_type(IterationKind::Return, t, is_async).is_some()
            });
        }
        if delegating {
            let types = self.get_iteration_types_of_generator_function_return_type(contextual, is_async);
            let silent = self.intrinsics.silent_never;
            let yield_type = types.map_or(silent, |t| t.yield_type);
            let return_type = self.get_contextual_type(node, flags).unwrap_or(silent);
            let next_type = types.map_or(self.intrinsics.unknown, |t| t.next_type);
            let generator = self.create_generator_type(yield_type, return_type, next_type, false);
            if is_async {
                let async_generator = self.create_generator_type(yield_type, return_type, next_type, true);
                return Some(self.get_union_type(&[generator, async_generator]));
            }
            return Some(generator);
        }
        self.get_iteration_type_of_generator_function_return_type(IterationKind::Yield, contextual, is_async)
    }

    pub(crate) fn get_yielded_type_of_yield_expression(
        &mut self,
        node: Node,
        expression_type: TypeId,
        sent: TypeId,
        is_async: bool,
    ) -> TypeId {
        if expression_type == self.intrinsics.silent_never {
            return expression_type;
        }
        let expression = self.expression(node);
        let error_node = if expression.is_some() { expression } else { node };
        let delegating = self.child(node, F::AsteriskToken).is_some();
        let yielded = if delegating {
            let use_ = if is_async {
                iu::ALLOWS_SYNC_ITERABLES | iu::ALLOWS_ASYNC_ITERABLES | iu::YIELD_STAR
            } else {
                iu::ALLOWS_SYNC_ITERABLES | iu::YIELD_STAR
            };
            self.check_iterated_type_or_element_type(use_, expression_type, sent, error_node)
        } else {
            expression_type
        };
        if !is_async {
            return yielded;
        }
        let message = if delegating {
            d::Type_of_iterated_elements_of_a_yield_Asterisk_operand_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member
        } else {
            d::Type_of_yield_operand_in_an_async_generator_must_either_be_a_valid_promise_or_must_not_contain_a_callable_then_member
        };
        self.awaited_type_with_message(yielded, error_node, message)
    }
}
