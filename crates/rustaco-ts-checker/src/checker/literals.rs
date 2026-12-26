//! Object and array literals, and spreads.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::token_to_string;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use rustaco_ts_syntax::ast::Atom;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::check_flags as cf;
use crate::generated::flags::check_mode;
use crate::generated::flags::element_flags as ef;
use crate::generated::flags::modifier_flags as mf;
use crate::generated::flags::object_flags as of;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

/// What the properties of an object literal gathered since the last spread.
#[derive(Default)]
struct Gathered {
    table: TableId,
    properties: Vec<SymbolId>,
    computed_string: bool,
    computed_number: bool,
    computed_symbol: bool,
}

impl<'p> Checker<'p> {
    pub(crate) fn check_property_assignment(&mut self, node: Node, mode: u32) -> TypeId {
        let name = self.name(node);
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name);
        }
        let initializer = self.initializer(node);
        self.check_expression_for_mutable_location(initializer, mode, false)
    }

    pub(crate) fn check_object_literal_method(&mut self, node: Node, mode: u32) -> TypeId {
        self.check_grammar_method(node);
        let name = self.name(node);
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name);
        }
        let uninstantiated = self.check_function_expression_or_object_literal_method(node, mode);
        self.instantiate_type_with_single_generic_call_signature(node, uninstantiated, mode)
    }

    pub(crate) fn check_object_literal(&mut self, node: Node, mode: u32) -> TypeId {
        let in_destructuring = self.assignment_target_kind(node) != 0;
        self.check_grammar_object_literal_expression(node, in_destructuring);
        let all_properties = if self.strict_null_checks() { Some(self.create_symbol_table()) } else { None };
        let mut gathered = Gathered { table: self.create_symbol_table(), ..Default::default() };
        let empty_object = self.intrinsics.empty_object;
        let mut spread = empty_object;
        self.push_cached_contextual_type(node);
        let contextual = self.get_apparent_type_of_contextual_type(node, 0);
        let contextual_has_pattern = contextual.is_some_and(|t| {
            self.binding_pattern_types.get(&t).is_some_and(|&p| matches!(self.kind(p), k::OBJECT_BINDING_PATTERN | k::OBJECT_LITERAL_EXPRESSION))
        });
        let in_const_context = self.is_const_context(node);
        let check_flags = if in_const_context { cf::READONLY } else { 0 };
        if self.is_in_js_file(node) && !self.program.files[node.file as usize].file_name.ends_with(".json") {
            self.unported("object literals in JavaScript");
        }
        let mut object_flags = of::FRESH_LITERAL;
        let mut pattern_with_computed = false;
        let properties = self.elements(node, F::Properties);
        for &element in &properties {
            let name = self.name(element);
            if name.is_some() && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                self.check_computed_property_name(name);
            }
        }
        let mut offset = 0;
        for &declaration in &properties {
            let kind = self.kind(declaration);
            let is_method = kind == k::METHOD_DECLARATION;
            let name_node = self.name(declaration);
            let computed_type = if name_node.is_some() && self.kind(name_node) == k::COMPUTED_PROPERTY_NAME {
                Some(self.check_computed_property_name(name_node))
            } else {
                None
            };
            let member;
            if kind == k::PROPERTY_ASSIGNMENT || kind == k::SHORTHAND_PROPERTY_ASSIGNMENT || is_method {
                let source = self.get_symbol_of_declaration(declaration);
                let t = match kind {
                    k::PROPERTY_ASSIGNMENT => self.check_property_assignment(declaration, mode),
                    k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                        let initializer = self.child(declaration, F::ObjectAssignmentInitializer);
                        let expression = if !in_destructuring && initializer.is_some() { initializer } else { name_node };
                        self.check_expression_for_mutable_location(expression, mode, false)
                    }
                    _ => self.check_object_literal_method(declaration, mode),
                };
                object_flags |= self.object_flags(t) & of::PROPAGATING_FLAGS;
                let name_type = computed_type.filter(|&n| self.is_type_usable_as_property_name(n));
                let source_flags = self.symbol(source).flags;
                let prop = match name_type {
                    Some(name_type) => {
                        let name = self.get_property_name_from_type(name_type);
                        let prop = self.create_symbol_with(sf::PROPERTY | source_flags, name, check_flags | cf::LATE);
                        self.links_mut(prop).name_type = Some(name_type);
                        prop
                    }
                    None => {
                        let name = self.symbol(source).name;
                        self.create_symbol_with(sf::PROPERTY | source_flags, name, check_flags)
                    }
                };
                if in_destructuring && self.has_default_value(declaration) {
                    self.sym(prop).flags |= sf::OPTIONAL;
                } else if contextual_has_pattern {
                    let contextual = contextual.expect("a contextual type");
                    if self.object_flags(contextual) & of::OBJECT_LITERAL_PATTERN_WITH_COMPUTED_PROPERTIES == 0 {
                        let name = self.symbol(source).name;
                        let implied = self.get_property_of_type(contextual, name);
                        if implied != 0 {
                            let optional = self.symbol(implied).flags & sf::OPTIONAL;
                            self.sym(prop).flags |= optional;
                        } else {
                            let string = self.intrinsics.string;
                            if self.get_index_info_of_type(contextual, string).is_none() {
                                let a = self.symbol_to_string(source);
                                let b = self.type_to_string(contextual);
                                self.error(name_node, d::Object_literal_may_only_specify_known_properties_and_0_does_not_exist_in_type_1, &[&a, &b]);
                            }
                        }
                    }
                }
                let declarations = self.symbol(source).declarations.clone();
                let parent = self.symbol(source).parent;
                let value_declaration = self.symbol(source).value_declaration;
                let symbol = self.sym(prop);
                symbol.declarations = declarations;
                symbol.parent = parent;
                if value_declaration.is_some() {
                    symbol.value_declaration = value_declaration;
                }
                let links = self.links_mut(prop);
                links.type_ = Some(t);
                links.target = source;
                if let Some(table) = all_properties {
                    let name = self.symbol(prop).name;
                    self.table_set(table, name, prop);
                }
                member = prop;
                if contextual.is_some()
                    && mode & check_mode::INFERENTIAL != 0
                    && mode & check_mode::SKIP_CONTEXT_SENSITIVE == 0
                    && kind != k::SHORTHAND_PROPERTY_ASSIGNMENT
                    && self.is_context_sensitive(declaration)
                {
                    let context = self.get_inference_context(node);
                    let site = if kind == k::PROPERTY_ASSIGNMENT { self.initializer(declaration) } else { declaration };
                    self.add_intra_expression_inference_site(context, site, t);
                }
            } else if kind == k::SPREAD_ASSIGNMENT {
                if self.program.options.emit_script_target() < 2 {
                    self.check_external_emit_helpers(declaration);
                }
                if !gathered.properties.is_empty() {
                    let literal = self.create_object_literal_type(node, &gathered, offset, object_flags, pattern_with_computed, in_destructuring);
                    let symbol = self.node_symbol(node);
                    spread = self.get_spread_type(spread, literal, symbol, object_flags, in_const_context);
                    gathered = Gathered { table: self.create_symbol_table(), ..Default::default() };
                }
                let expression = self.expression(declaration);
                let checked = self.check_expression(expression, mode & check_mode::INFERENTIAL);
                let t = self.get_reduced_type(checked);
                if self.is_valid_spread_type(t) {
                    let merged = self.try_merge_union_of_object_type_and_empty_object(t, in_const_context);
                    if let Some(table) = all_properties {
                        self.check_spread_prop_overrides(merged, table, declaration);
                    }
                    offset = gathered.properties.len();
                    if self.is_error_type(spread) {
                        continue;
                    }
                    let symbol = self.node_symbol(node);
                    spread = self.get_spread_type(spread, merged, symbol, object_flags, in_const_context);
                } else {
                    self.error(declaration, d::Spread_types_may_only_be_created_from_object_types, &[]);
                    spread = self.intrinsics.error;
                }
                continue;
            } else {
                member = self.get_symbol_of_declaration(declaration);
                self.check_node_deferred(declaration);
            }
            match computed_type {
                Some(t) if self.flags(t) & tf::STRING_OR_NUMBER_LITERAL_OR_UNIQUE == 0 => {
                    let string_number_symbol = self.intrinsics.string_number_symbol;
                    if self.is_type_assignable_to(t, string_number_symbol) {
                        let number = self.intrinsics.number;
                        let es_symbol = self.intrinsics.es_symbol;
                        if self.is_type_assignable_to(t, number) {
                            gathered.computed_number = true;
                        } else if self.is_type_assignable_to(t, es_symbol) {
                            gathered.computed_symbol = true;
                        } else {
                            gathered.computed_string = true;
                        }
                        if in_destructuring {
                            pattern_with_computed = true;
                        }
                    }
                }
                _ => {
                    let name = self.symbol(member).name;
                    self.table_set(gathered.table, name, member);
                }
            }
            gathered.properties.push(member);
        }
        self.pop_contextual_type();
        if self.is_error_type(spread) {
            return self.intrinsics.error;
        }
        if spread != empty_object {
            if !gathered.properties.is_empty() {
                let literal = self.create_object_literal_type(node, &gathered, offset, object_flags, pattern_with_computed, in_destructuring);
                let symbol = self.node_symbol(node);
                spread = self.get_spread_type(spread, literal, symbol, object_flags, in_const_context);
                gathered = Gathered { table: self.create_symbol_table(), ..Default::default() };
            }
            return self.map_type(spread, |c, t| {
                if t == empty_object {
                    c.create_object_literal_type(node, &gathered, offset, object_flags, pattern_with_computed, in_destructuring)
                } else {
                    t
                }
            });
        }
        self.create_object_literal_type(node, &gathered, offset, object_flags, pattern_with_computed, in_destructuring)
    }

    fn create_object_literal_type(
        &mut self,
        node: Node,
        gathered: &Gathered,
        offset: usize,
        object_flags: u32,
        pattern_with_computed: bool,
        in_destructuring: bool,
    ) -> TypeId {
        let mut index_infos = Vec::new();
        let readonly = self.is_const_context(node);
        for (present, key) in [
            (gathered.computed_string, self.intrinsics.string),
            (gathered.computed_number, self.intrinsics.number),
            (gathered.computed_symbol, self.intrinsics.es_symbol),
        ] {
            if present {
                index_infos.push(self.get_object_literal_index_info(readonly, offset, &gathered.properties, key));
            }
        }
        let symbol = self.node_symbol(node);
        let t = self.create_anonymous_type(symbol, gathered.table, empty_list(), empty_list(), index_infos.into());
        let mut flags = object_flags | of::OBJECT_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        if pattern_with_computed {
            flags |= of::OBJECT_LITERAL_PATTERN_WITH_COMPUTED_PROPERTIES;
        }
        self.ty_mut(t).object_flags |= flags;
        if in_destructuring {
            self.binding_pattern_types.insert(t, node);
        }
        t
    }

    pub(crate) fn get_object_literal_index_info(&mut self, readonly: bool, offset: usize, properties: &[SymbolId], key: TypeId) -> IndexInfoId {
        let mut types = Vec::new();
        for &property in properties.iter().skip(offset) {
            let symbolic = self.is_symbol_with_symbol_name(property);
            let wanted = key == self.intrinsics.string && !symbolic
                || key == self.intrinsics.number && self.is_symbol_with_numeric_name(property)
                || key == self.intrinsics.es_symbol && symbolic;
            if wanted {
                types.push(self.get_type_of_symbol(property));
            }
        }
        let union = if types.is_empty() {
            self.intrinsics.undefined
        } else {
            self.get_union_type_ex(&types, crate::generated::flags::union_reduction::SUBTYPE, 0, None, 0)
        };
        self.create_index_info(key, union, readonly, Node::NONE, 0)
    }

    fn is_symbol_with_numeric_name(&mut self, symbol: SymbolId) -> bool {
        let name = self.symbol(symbol).name;
        if super::properties::is_numeric_literal_name(self.atoms.get(name)) {
            return true;
        }
        let Some(&declaration) = self.symbol(symbol).declarations.first() else { return false };
        let node = self.name(declaration);
        if node.is_none() {
            return false;
        }
        match self.kind(node) {
            k::COMPUTED_PROPERTY_NAME => {
                let t = self.check_computed_property_name(node);
                self.is_type_assignable_to_kind(t, tf::NUMBER_LIKE)
            }
            k::IDENTIFIER | k::NUMERIC_LITERAL | k::STRING_LITERAL => {
                super::properties::is_numeric_literal_name(self.text_u16(node))
            }
            _ => false,
        }
    }

    fn is_symbol_with_symbol_name(&mut self, symbol: SymbolId) -> bool {
        let name = self.symbol(symbol).name;
        if self.atom_text(name).starts_with("__@") {
            return true;
        }
        let Some(&declaration) = self.symbol(symbol).declarations.first() else { return false };
        let node = self.name(declaration);
        if node.is_none() || self.kind(node) != k::COMPUTED_PROPERTY_NAME {
            return false;
        }
        let t = self.check_computed_property_name(node);
        self.is_type_assignable_to_kind(t, tf::ES_SYMBOL)
    }

    pub(crate) fn has_default_value(&self, node: Node) -> bool {
        match self.kind(node) {
            k::BINDING_ELEMENT => self.initializer(node).is_some(),
            k::PROPERTY_ASSIGNMENT => self.has_default_value(self.initializer(node)),
            k::SHORTHAND_PROPERTY_ASSIGNMENT => self.child(node, F::ObjectAssignmentInitializer).is_some(),
            k::BINARY_EXPRESSION => self.operator(node) == k::EQUALS_TOKEN,
            _ => false,
        }
    }

    fn check_grammar_object_literal_expression(&mut self, node: Node, in_destructuring: bool) -> bool {
        const PROPERTY: u32 = 4;
        const METHOD: u32 = 8;
        const GET: u32 = 1;
        const SET: u32 = 2;
        let mut seen: Vec<(Atom, u32)> = Vec::new();
        for prop in self.elements(node, F::Properties) {
            if self.kind(prop) == k::SPREAD_ASSIGNMENT {
                if in_destructuring {
                    let expression = self.expression(prop);
                    let inner = self.skip_parentheses(expression);
                    if matches!(self.kind(inner), k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION) {
                        return self.grammar_error_on_node(expression, d::A_rest_element_cannot_contain_a_binding_pattern, &[]);
                    }
                }
                continue;
            }
            let name = self.name(prop);
            if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                self.check_grammar_computed_property_name(name);
            }
            let kind = self.kind(prop);
            if kind == k::SHORTHAND_PROPERTY_ASSIGNMENT && !in_destructuring && self.child(prop, F::ObjectAssignmentInitializer).is_some() {
                let equals = self.child(prop, F::EqualsToken);
                self.grammar_error_on_node(equals, d::Did_you_mean_to_use_a_Colon_An_can_only_follow_a_property_name_when_the_containing_object_literal_is_part_of_a_destructuring_pattern, &[]);
            }
            if self.kind(name) == k::PRIVATE_IDENTIFIER {
                self.grammar_error_on_node(name, d::Private_identifiers_are_not_allowed_outside_class_bodies, &[]);
            }
            for modifier in self.elements(prop, F::Modifiers) {
                let modifier_kind = self.kind(modifier);
                if modifier_kind != k::DECORATOR && (modifier_kind != k::ASYNC_KEYWORD || kind != k::METHOD_DECLARATION) {
                    let text = utf16(token_to_string(modifier_kind));
                    self.grammar_error_on_node(modifier, d::_0_modifier_cannot_be_used_here, &[&text]);
                }
            }
            let current = match kind {
                k::SHORTHAND_PROPERTY_ASSIGNMENT | k::PROPERTY_ASSIGNMENT => {
                    let exclamation = self.child(prop, F::ExclamationToken);
                    self.check_grammar_for_invalid_question_mark(exclamation, d::A_definite_assignment_assertion_is_not_permitted_in_this_context);
                    let question = self.child(prop, F::QuestionToken);
                    self.check_grammar_for_invalid_question_mark(question, d::An_object_member_cannot_be_declared_optional);
                    if self.kind(name) == k::NUMERIC_LITERAL {
                        self.check_grammar_numeric_literal(name);
                    }
                    if self.kind(name) == k::BIG_INT_LITERAL {
                        self.error(name, d::A_bigint_literal_cannot_be_used_as_a_property_name, &[]);
                    }
                    PROPERTY
                }
                k::METHOD_DECLARATION => METHOD,
                k::GET_ACCESSOR => GET,
                _ => SET,
            };
            if in_destructuring {
                continue;
            }
            let effective = match self.get_property_name_for_property_name_node(name) {
                Some(effective) => effective,
                None => {
                    if self.kind(name) != k::COMPUTED_PROPERTY_NAME {
                        continue;
                    }
                    let expression = self.expression(name);
                    let t = self.get_type_of_expression(expression);
                    if !self.is_type_usable_as_property_name(t) {
                        continue;
                    }
                    self.get_property_name_from_type(t)
                }
            };
            match seen.iter().position(|&(n, _)| n == effective) {
                None => seen.push((effective, current)),
                Some(at) => {
                    let existing = seen[at].1;
                    let text = {
                        let tree = self.tree(name);
                        u::source_text_of_node(tree, self.source(name), name.id).to_vec()
                    };
                    if current & METHOD != 0 && existing & METHOD != 0 {
                        self.grammar_error_on_node(name, d::Duplicate_identifier_0, &[&text]);
                    } else if current & PROPERTY != 0 && existing & PROPERTY != 0 {
                        self.grammar_error_on_node(name, d::An_object_literal_cannot_have_multiple_properties_with_the_same_name, &[&text]);
                    } else if current & (GET | SET) != 0 && existing & (GET | SET) != 0 {
                        if existing != (GET | SET) && current != existing {
                            seen[at].1 = current | existing;
                        } else {
                            return self.grammar_error_on_node(name, d::An_object_literal_cannot_have_multiple_get_Slashset_accessors_with_the_same_name, &[]);
                        }
                    } else {
                        return self.grammar_error_on_node(name, d::An_object_literal_cannot_have_property_and_accessor_with_the_same_name, &[]);
                    }
                }
            }
        }
        false
    }

    // Array literals.

    pub(crate) fn check_array_literal(&mut self, node: Node, mode: u32, force_tuple: bool) -> TypeId {
        let elements = self.elements(node, F::Elements);
        let mut types = Vec::new();
        let mut flags: Vec<u32> = Vec::new();
        self.push_cached_contextual_type(node);
        let in_destructuring = self.assignment_target_kind(node) != 0;
        let in_const_context = self.is_const_context(node);
        let contextual = self.get_apparent_type_of_contextual_type(node, 0);
        let in_tuple_context = self.is_spread_into_call_or_new(node)
            || contextual.is_some_and(|t| {
                self.some_type(t, |c, t| {
                    if c.is_tuple_like_type(t) {
                        return true;
                    }
                    if c.is_generic_mapped_type(t) {
                        c.unported("array literals in mapped type contexts");
                    }
                    false
                })
            });
        let mut has_omitted = false;
        let exact_optional = self.program.options.exact_optional_property_types;
        for &e in &elements {
            if self.kind(e) == k::SPREAD_ELEMENT {
                if self.program.options.emit_script_target() < 2 {
                    self.check_external_emit_helpers(e);
                }
                let expression = self.expression(e);
                let spread = self.check_expression_force_tuple(expression, mode, force_tuple);
                if self.is_array_like_type(spread) {
                    types.push(spread);
                    flags.push(ef::VARIADIC);
                } else if in_destructuring {
                    let number = self.intrinsics.number;
                    let undefined = self.intrinsics.undefined;
                    let element = match self.get_index_type_of_type(spread, number) {
                        Some(t) => Some(t),
                        None => self.get_iterated_type_or_element_type(65, spread, undefined, Node::NONE, false),
                    };
                    types.push(element.unwrap_or(self.intrinsics.unknown));
                    flags.push(ef::REST);
                } else {
                    let undefined = self.intrinsics.undefined;
                    types.push(self.check_iterated_type_or_element_type(33, spread, undefined, expression));
                    flags.push(ef::REST);
                }
            } else if exact_optional && self.kind(e) == k::OMITTED_EXPRESSION {
                has_omitted = true;
                types.push(self.intrinsics.missing);
                flags.push(ef::OPTIONAL);
            } else {
                let t = self.check_expression_for_mutable_location(e, mode, force_tuple);
                types.push(self.add_optionality(t, true, has_omitted));
                flags.push(if has_omitted { ef::OPTIONAL } else { ef::REQUIRED });
                if in_tuple_context
                    && mode & check_mode::INFERENTIAL != 0
                    && mode & check_mode::SKIP_CONTEXT_SENSITIVE == 0
                    && self.is_context_sensitive(e)
                {
                    let context = self.get_inference_context(node);
                    self.add_intra_expression_inference_site(context, e, t);
                }
            }
        }
        self.pop_contextual_type();
        if in_destructuring {
            return self.create_tuple_type(types.clone(), Some(flags.clone()), false, Vec::new());
        }
        if force_tuple || in_const_context || in_tuple_context {
            let readonly = in_const_context && !contextual.is_some_and(|t| self.some_type(t, |c, t| c.is_mutable_array_like_type(t)));
            let tuple = self.create_tuple_type(types.clone(), Some(flags.clone()), readonly, Vec::new());
            return self.create_array_literal_type(tuple);
        }
        let element = if types.is_empty() {
            if self.strict_null_checks() {
                self.intrinsics.implicit_never
            } else {
                self.intrinsics.undefined_widening
            }
        } else {
            let mut mapped = Vec::new();
            for (i, &t) in types.iter().enumerate() {
                if flags[i] & ef::VARIADIC != 0 {
                    let number = self.intrinsics.number;
                    let indexed = self.get_indexed_access_type_or_undefined(t, number, 0);
                    mapped.push(indexed.unwrap_or(self.intrinsics.any));
                } else {
                    mapped.push(t);
                }
            }
            self.get_union_type_ex(&mapped, crate::generated::flags::union_reduction::SUBTYPE, 0, None, 0)
        };
        let array = self.create_array_type(element, in_const_context);
        self.create_array_literal_type(array)
    }

    fn is_spread_into_call_or_new(&self, node: Node) -> bool {
        let mut parent = self.parent(node);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            parent = self.parent(parent);
        }
        self.kind(parent) == k::SPREAD_ELEMENT && matches!(self.kind(self.parent(parent)), k::CALL_EXPRESSION | k::NEW_EXPRESSION)
    }

    pub(crate) fn create_array_literal_type(&mut self, t: TypeId) -> TypeId {
        if self.object_flags(t) & of::REFERENCE == 0 {
            return t;
        }
        if let Some(&literal) = self.array_literal_types.get(&t) {
            return literal;
        }
        let literal = self.clone_type_reference(t);
        self.ty_mut(literal).object_flags |= of::ARRAY_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        self.array_literal_types.insert(t, literal);
        literal
    }

    pub(crate) fn clone_type_reference(&mut self, source: TypeId) -> TypeId {
        let symbol = self.ty(source).symbol;
        let object_flags = self.ty(source).object_flags;
        let flags = self.flags(source);
        let target = self.object(source).target;
        let arguments = self.object(source).resolved_type_arguments.clone();
        let node = self.object(source).node;
        let mapper = self.object(source).mapper;
        let t = self.create_object_type(object_flags, symbol);
        self.ty_mut(t).flags = flags;
        self.ty_mut(t).object_flags = object_flags;
        let o = self.object_mut(t);
        o.target = target;
        o.resolved_type_arguments = arguments;
        o.node = node;
        o.mapper = mapper;
        t
    }

    /// `getRegularTypeOfObjectLiteral`: the type without its freshness.
    pub(crate) fn get_regular_type_of_object_literal(&mut self, t: TypeId) -> TypeId {
        if !(self.is_object_literal_type(t) && self.object_flags(t) & of::FRESH_LITERAL != 0) {
            return t;
        }
        if let Some(&regular) = self.regular_object_literal_types.get(&t) {
            return regular;
        }
        let resolved = self.resolve_structured_type_members(t);
        let members = self.transform_type_of_members(t, |c, t| c.get_regular_type_of_object_literal(t));
        let symbol = self.ty(t).symbol;
        let regular = self.create_anonymous_type(
            symbol,
            members,
            resolved.call_signatures.clone(),
            resolved.construct_signatures.clone(),
            resolved.index_infos.clone(),
        );
        let flags = self.flags(t);
        let object_flags = self.object_flags(t) & !of::FRESH_LITERAL;
        self.ty_mut(regular).flags = flags;
        self.ty_mut(regular).object_flags |= object_flags;
        self.regular_object_literal_types.insert(t, regular);
        regular
    }

    // Spreads.

    pub(crate) fn is_valid_spread_type(&mut self, t: TypeId) -> bool {
        let mapped = self.map_type(t, |c, t| c.get_base_constraint_or_type(t));
        let filtered = self.filter_type(mapped, |c, t| c.has_type_facts(t, crate::generated::flags::type_facts::TRUTHY));
        let flags = self.flags(filtered);
        flags & (tf::ANY | tf::NON_PRIMITIVE | tf::OBJECT | tf::INSTANTIABLE_NON_PRIMITIVE) != 0
            || flags & tf::UNION_OR_INTERSECTION != 0 && self.types_of(filtered).into_iter().all(|c| self.is_valid_spread_type(c))
    }

    fn is_empty_object_type_or_spreads_into_empty_object(&mut self, t: TypeId) -> bool {
        self.is_empty_object_type(t)
            || self.flags(t)
                & (tf::UNDEFINED | tf::NULL | tf::BOOLEAN_LIKE | tf::NUMBER_LIKE | tf::BIG_INT_LIKE | tf::STRING_LIKE | tf::ENUM_LIKE | tf::NON_PRIMITIVE | tf::INDEX)
                != 0
    }

    fn try_merge_union_of_object_type_and_empty_object(&mut self, t: TypeId, readonly: bool) -> TypeId {
        if self.flags(t) & tf::UNION == 0 {
            return t;
        }
        let types = self.types_of(t);
        if types.iter().all(|&c| self.is_empty_object_type_or_spreads_into_empty_object(c)) {
            return types.iter().copied().find(|&c| self.is_empty_object_type(c)).unwrap_or(self.intrinsics.empty_object);
        }
        let Some(first) = types.iter().copied().find(|&c| !self.is_empty_object_type_or_spreads_into_empty_object(c)) else { return t };
        if types.iter().copied().any(|c| c != first && !self.is_empty_object_type_or_spreads_into_empty_object(c)) {
            return t;
        }
        let members = self.create_symbol_table();
        for &prop in self.get_properties_of_type(first).iter() {
            if self.get_declaration_modifier_flags_from_symbol(prop, false) & (mf::PRIVATE | mf::PROTECTED) != 0 {
                continue;
            }
            if self.is_spreadable_property(prop) {
                let flags = self.symbol(prop).flags;
                let setter_only = flags & sf::SET_ACCESSOR != 0 && flags & sf::GET_ACCESSOR == 0;
                let name = self.symbol(prop).name;
                let check_flags = self.late_check_flag(prop) | if readonly { cf::READONLY } else { 0 };
                let result = self.create_symbol_with(sf::PROPERTY | sf::OPTIONAL, name, check_flags);
                let type_ = if setter_only {
                    self.intrinsics.undefined
                } else {
                    let type_ = self.get_type_of_symbol(prop);
                    self.add_optionality(type_, true, true)
                };
                let declarations = self.symbol(prop).declarations.clone();
                let name_type = self.links(prop).name_type;
                self.sym(result).declarations = declarations;
                let links = self.links_mut(result);
                links.type_ = Some(type_);
                links.name_type = name_type;
                links.synthetic_origin = prop;
                self.table_set(members, name, result);
            }
        }
        let symbol = self.ty(first).symbol;
        let infos = self.get_index_infos_of_type(first);
        let spread = self.create_anonymous_type(symbol, members, empty_list(), empty_list(), infos);
        self.ty_mut(spread).object_flags |= of::OBJECT_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        spread
    }

    fn late_check_flag(&self, symbol: SymbolId) -> u32 {
        self.get_check_flags(symbol) & cf::LATE
    }

    pub(crate) fn check_spread_prop_overrides(&mut self, t: TypeId, props: TableId, spread: Node) {
        for &right in self.get_properties_of_type(t).iter() {
            if self.symbol(right).flags & sf::OPTIONAL == 0 {
                let name = self.symbol(right).name;
                let left = self.table_get(props, name);
                if left != 0 {
                    let text = self.atoms.get(name).to_vec();
                    let declaration = self.symbol(left).value_declaration;
                    let related = self.diagnostic_for_node(spread, d::This_spread_always_overwrites_this_property, &[]);
                    let index = self.error(declaration, d::_0_is_specified_more_than_once_so_this_usage_will_be_overwritten, &[&text]);
                    self.diagnostics[index].related.push(related);
                }
            }
        }
    }

    pub(crate) fn is_spreadable_property(&mut self, prop: SymbolId) -> bool {
        let declarations = self.symbol(prop).declarations.clone();
        if declarations.iter().any(|&d| self.is_private_identifier_class_element_declaration(d)) {
            return false;
        }
        self.symbol(prop).flags & (sf::METHOD | sf::GET_ACCESSOR | sf::SET_ACCESSOR) == 0
            || !declarations.iter().any(|&d| self.is_class_like(self.parent(d)))
    }

    pub(crate) fn get_spread_symbol(&mut self, prop: SymbolId, readonly: bool) -> SymbolId {
        let flags = self.symbol(prop).flags;
        let setter_only = flags & sf::SET_ACCESSOR != 0 && flags & sf::GET_ACCESSOR == 0;
        if !setter_only && readonly == self.is_readonly_symbol(prop) {
            return prop;
        }
        let name = self.symbol(prop).name;
        let check_flags = self.late_check_flag(prop) | if readonly { cf::READONLY } else { 0 };
        let result = self.create_symbol_with(sf::PROPERTY | flags & sf::OPTIONAL, name, check_flags);
        let type_ = if setter_only { self.intrinsics.undefined } else { self.get_type_of_symbol(prop) };
        let declarations = self.symbol(prop).declarations.clone();
        let name_type = self.links(prop).name_type;
        self.sym(result).declarations = declarations;
        let links = self.links_mut(result);
        links.type_ = Some(type_);
        links.name_type = name_type;
        links.synthetic_origin = prop;
        result
    }

    pub(crate) fn get_union_index_infos(&mut self, types: &[TypeId]) -> Vec<IndexInfoId> {
        let mut result = Vec::new();
        for &info in self.get_index_infos_of_type(types[0]).iter() {
            let key = self.index_infos[info as usize].key_type;
            if types.iter().all(|&t| self.get_index_info_of_type(t, key).is_some()) {
                let values: Vec<TypeId> = types.iter().filter_map(|&t| self.get_index_type_of_type(t, key)).collect();
                let union = self.get_union_type(&values);
                let readonly = types.iter().any(|&t| {
                    let info = self.get_index_info_of_type(t, key).expect("an index info");
                    self.index_infos[info as usize].is_readonly
                });
                result.push(self.create_index_info(key, union, readonly, Node::NONE, 0));
            }
        }
        result
    }

    pub(crate) fn get_spread_type(&mut self, left: TypeId, right: TypeId, symbol: SymbolId, object_flags: u32, readonly: bool) -> TypeId {
        let (lf, rf) = (self.flags(left), self.flags(right));
        if lf & tf::ANY != 0 || rf & tf::ANY != 0 {
            return self.intrinsics.any;
        }
        if lf & tf::UNKNOWN != 0 || rf & tf::UNKNOWN != 0 {
            return self.intrinsics.unknown;
        }
        if lf & tf::NEVER != 0 {
            return right;
        }
        if rf & tf::NEVER != 0 {
            return left;
        }
        let left = self.try_merge_union_of_object_type_and_empty_object(left, readonly);
        if self.flags(left) & tf::UNION != 0 {
            return if self.check_cross_product_union(&[left, right]) {
                self.map_type(left, |c, t| c.get_spread_type(t, right, symbol, object_flags, readonly))
            } else {
                self.intrinsics.error
            };
        }
        let right = self.try_merge_union_of_object_type_and_empty_object(right, readonly);
        if self.flags(right) & tf::UNION != 0 {
            return if self.check_cross_product_union(&[left, right]) {
                self.map_type(right, |c, t| c.get_spread_type(left, t, symbol, object_flags, readonly))
            } else {
                self.intrinsics.error
            };
        }
        if self.flags(right) & (tf::BOOLEAN_LIKE | tf::NUMBER_LIKE | tf::BIG_INT_LIKE | tf::STRING_LIKE | tf::ENUM_LIKE | tf::NON_PRIMITIVE | tf::INDEX) != 0 {
            return left;
        }
        if self.is_generic_object_type(left) || self.is_generic_object_type(right) {
            if self.is_empty_object_type(left) {
                return right;
            }
            if self.flags(left) & tf::INTERSECTION != 0 {
                self.unported("spreading onto an intersection with type variables");
            }
            return self.get_intersection_type(&[left, right]);
        }
        let members = self.create_symbol_table();
        let mut skipped: Vec<Atom> = Vec::new();
        let empty_object = self.intrinsics.empty_object;
        let index_infos = if left == empty_object {
            self.get_index_infos_of_type(right).to_vec()
        } else {
            self.get_union_index_infos(&[left, right])
        };
        for &prop in self.get_properties_of_type(right).iter() {
            let name = self.symbol(prop).name;
            if self.get_declaration_modifier_flags_from_symbol(prop, false) & (mf::PRIVATE | mf::PROTECTED) != 0 {
                skipped.push(name);
            } else if self.is_spreadable_property(prop) {
                let value = self.get_spread_symbol(prop, readonly);
                self.table_set(members, name, value);
            }
        }
        for &left_prop in self.get_properties_of_type(left).iter() {
            let name = self.symbol(left_prop).name;
            if skipped.contains(&name) || !self.is_spreadable_property(left_prop) {
                continue;
            }
            let right_prop = self.table_get(members, name);
            if right_prop != 0 {
                let right_type = self.get_type_of_symbol(right_prop);
                if self.symbol(right_prop).flags & sf::OPTIONAL != 0 {
                    let mut declarations = self.symbol(left_prop).declarations.clone();
                    declarations.extend(self.symbol(right_prop).declarations.clone());
                    let flags = sf::PROPERTY | self.symbol(left_prop).flags & sf::OPTIONAL;
                    let result = self.create_symbol(flags, name);
                    let left_type = self.get_type_of_symbol(left_prop);
                    let left_without = self.remove_missing_or_undefined(left_type);
                    let right_without = self.remove_missing_or_undefined(right_type);
                    let type_ = if left_without == right_without {
                        left_type
                    } else {
                        self.get_union_type_ex(&[left_type, right_without], crate::generated::flags::union_reduction::SUBTYPE, 0, None, 0)
                    };
                    let name_type = self.links(left_prop).name_type;
                    self.sym(result).declarations = declarations;
                    let links = self.links_mut(result);
                    links.type_ = Some(type_);
                    links.left_spread = left_prop;
                    links.right_spread = right_prop;
                    links.name_type = name_type;
                    self.table_set(members, name, result);
                }
            } else {
                let value = self.get_spread_symbol(left_prop, readonly);
                self.table_set(members, name, value);
            }
        }
        let infos: Vec<IndexInfoId> = index_infos.into_iter().map(|i| self.index_info_with_readonly(i, readonly)).collect();
        let spread = self.create_anonymous_type(symbol, members, empty_list(), empty_list(), infos.into());
        self.ty_mut(spread).object_flags |= of::OBJECT_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL | of::CONTAINS_SPREAD | object_flags;
        spread
    }

    fn remove_missing_or_undefined(&mut self, t: TypeId) -> TypeId {
        let missing = self.intrinsics.missing;
        if self.program.options.exact_optional_property_types {
            self.filter_type(t, |_, t| t != missing)
        } else {
            self.filter_type(t, |c, t| c.flags(t) & tf::UNDEFINED == 0)
        }
    }

    fn index_info_with_readonly(&mut self, info: IndexInfoId, readonly: bool) -> IndexInfoId {
        let IndexInfo { key_type, type_, is_readonly, declaration, components } = self.index_infos[info as usize];
        if is_readonly != readonly {
            self.create_index_info(key_type, type_, readonly, declaration, components)
        } else {
            info
        }
    }
}

impl<'p> Checker<'p> {
    /// The members of an object type with `f` applied to their types.
    pub(crate) fn transform_type_of_members(&mut self, t: TypeId, mut f: impl FnMut(&mut Self, TypeId) -> TypeId) -> TableId {
        let members = self.create_symbol_table();
        for &property in self.get_properties_of_object_type(t).iter() {
            let original = self.get_type_of_symbol(property);
            let updated = f(self, original);
            let name = self.symbol(property).name;
            let value = if updated == original { property } else { self.create_symbol_with_type(property, updated) };
            self.table_set(members, name, value);
        }
        members
    }

    pub(crate) fn get_widened_unique_es_symbol_type(&mut self, t: TypeId) -> TypeId {
        let flags = self.flags(t);
        if flags & tf::UNIQUE_ES_SYMBOL != 0 {
            self.intrinsics.es_symbol
        } else if flags & tf::UNION != 0 {
            self.map_type(t, |c, t| c.get_widened_unique_es_symbol_type(t))
        } else {
            t
        }
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn remove_missing_type(&mut self, t: TypeId, is_optional: bool) -> TypeId {
        if self.strict_null_checks() && is_optional {
            let missing = self.intrinsics.missing;
            self.filter_type(t, |_, t| t != missing)
        } else {
            t
        }
    }
}
