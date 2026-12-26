//! The members of anonymous types (type literals, functions, classes, modules and enums), the
//! resolution of qualified names, and whether an expression takes its types from its context.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::Checker;
use crate::generated::flags::modifier_flags as mf;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

/// `SignatureFlags.Abstract`.
const ABSTRACT_SIGNATURE: u32 = 4;
/// The binder marks functions that use `this` with this node flag.
const CONTAINS_THIS: u32 = 256;

impl<'p> Checker<'p> {
    pub(crate) fn resolve_anonymous_type_members(&mut self, t: TypeId) {
        let target = self.object(t).target;
        if target != 0 {
            let empty = self.empty_symbols;
            self.set_structured_type_members(t, empty, empty_list(), empty_list(), empty_list());
            let mapper = self.object(t).mapper;
            let properties = self.get_properties_of_object_type(target);
            let members = self.create_instantiated_members(&properties, mapper);
            let calls = self.get_signatures_of_type(target, false);
            let calls = self.instantiate_signatures(&calls, mapper);
            let constructs = self.get_signatures_of_type(target, true);
            let constructs = self.instantiate_signatures(&constructs, mapper);
            let infos = self.get_index_infos_of_type(target);
            let infos = self.instantiate_index_infos(&infos, mapper);
            self.set_structured_type_members(t, members, calls.into(), constructs.into(), infos.into());
            return;
        }
        let symbol = self.ty(t).symbol;
        let symbol = self.get_merged_symbol(symbol);
        let flags = self.symbol(symbol).flags;
        if flags & sf::TYPE_LITERAL != 0 {
            let empty = self.empty_symbols;
            self.set_structured_type_members(t, empty, empty_list(), empty_list(), empty_list());
            let members = self.get_members_of_symbol(symbol);
            let call = self.table_get(members, self.names.call);
            let calls = self.get_signatures_of_symbol(call);
            let new = self.table_get(members, self.names.new);
            let constructs = self.get_signatures_of_symbol(new);
            let infos = self.get_index_infos_of_symbol(symbol);
            self.set_structured_type_members(t, members, calls, constructs, infos);
            return;
        }
        let mut members = self.get_exports_of_symbol(symbol);
        let mut index_infos: Vec<IndexInfoId> = Vec::new();
        if symbol == self.global_this_symbol {
            let table = self.create_symbol_table();
            for (name, p) in self.table_entries(members) {
                let property = self.symbol(p);
                let ambient_module = property.flags & sf::VALUE_MODULE != 0
                    && !property.declarations.is_empty()
                    && property.declarations.clone().iter().all(|&d| self.is_ambient_module(d));
                if self.symbol(p).flags & sf::BLOCK_SCOPED == 0 && !ambient_module {
                    self.table_set(table, name, p);
                }
            }
            members = table;
        }
        let mut base_constructor_index_info = None;
        self.set_structured_type_members(t, members, empty_list(), empty_list(), empty_list());
        if flags & sf::CLASS != 0 {
            let class_type = self.get_declared_type_of_class_or_interface(symbol);
            let base_constructor = self.get_base_constructor_type_of_class(class_type);
            if self.flags(base_constructor) & (tf::OBJECT | tf::INTERSECTION | tf::TYPE_VARIABLE) != 0 {
                let named = self.get_named_or_index_signature_members(members);
                members = self.table_of_symbols(&named);
                let properties = self.get_properties_of_type(base_constructor);
                self.add_inherited_members(members, &properties);
            } else if base_constructor == self.intrinsics.any {
                base_constructor_index_info = Some(self.any_base_type_index_info);
            }
        }
        let index_name = self.names.index;
        let index_symbol = self.table_get(members, index_name);
        if index_symbol != 0 {
            let siblings: Vec<SymbolId> = self.table_entries(members).into_iter().map(|(_, s)| s).collect();
            index_infos = self.get_index_infos_of_index_symbol(index_symbol, &siblings);
        } else {
            if let Some(info) = base_constructor_index_info {
                index_infos.push(info);
            }
            if flags & sf::ENUM != 0 {
                let declared = self.get_declared_type_of_symbol(symbol);
                let numeric = self.flags(declared) & tf::ENUM != 0 || {
                    let properties = self.resolved_of(t).expect("members").properties.clone();
                    properties.iter().any(|&p| {
                        let pt = self.get_type_of_symbol(p);
                        self.flags(pt) & tf::NUMBER_LIKE != 0
                    })
                };
                if numeric {
                    index_infos.push(self.enum_number_index_info);
                }
            }
        }
        self.set_structured_type_members(t, members, empty_list(), empty_list(), index_infos.clone().into());
        let mut calls: List<SignatureId> = empty_list();
        if flags & (sf::FUNCTION | sf::METHOD) != 0 {
            calls = self.get_signatures_of_symbol(symbol);
            self.set_structured_type_members(t, members, calls.clone(), empty_list(), index_infos.clone().into());
        }
        if flags & sf::CLASS != 0 {
            let class_type = self.get_declared_type_of_class_or_interface(symbol);
            let own_members = self.symbol(symbol).members;
            let mut constructs: Vec<SignatureId> = if own_members != 0 {
                let constructor = self.table_get(own_members, self.names.constructor);
                self.get_signatures_of_symbol(constructor).to_vec()
            } else {
                Vec::new()
            };
            if flags & sf::FUNCTION != 0 {
                for &signature in calls.iter() {
                    let declaration = self.signatures[signature as usize].declaration;
                    if declaration.is_some() && self.is_js_constructor(declaration) {
                        self.unported("construct signatures of JavaScript constructors");
                    }
                }
            }
            if constructs.is_empty() {
                constructs = self.get_default_construct_signatures(class_type);
            }
            self.set_structured_type_members(t, members, calls, constructs.into(), index_infos.into());
        }
    }

    fn create_instantiated_members(&mut self, symbols: &[SymbolId], mapper: MapperId) -> TableId {
        let table = self.create_symbol_table();
        for &symbol in symbols {
            let name = self.symbol(symbol).name;
            let instantiated = self.instantiate_symbol(symbol, mapper);
            self.table_set(table, name, instantiated);
        }
        table
    }

    fn get_named_or_index_signature_members(&mut self, members: TableId) -> Vec<SymbolId> {
        let mut result = self.get_named_members(members).to_vec();
        let index = self.table_get(members, self.names.index);
        if index != 0 {
            result.push(index);
        }
        result
    }

    fn get_default_construct_signatures(&mut self, class_type: TypeId) -> Vec<SignatureId> {
        let base_constructor = self.get_base_constructor_type_of_class(class_type);
        let base_signatures = self.get_signatures_of_type(base_constructor, true);
        let symbol = self.ty(class_type).symbol;
        let declaration = self.get_class_like_declaration_of_symbol(symbol);
        let is_abstract = declaration.is_some() && self.has_modifier(declaration, mf::ABSTRACT);
        let local = self.object(class_type).local_type_parameters.clone();
        if base_signatures.is_empty() {
            let signature = Signature {
                type_parameters: local,
                resolved_return_type: Some(class_type),
                flags: if is_abstract { ABSTRACT_SIGNATURE } else { 0 },
                ..Default::default()
            };
            return vec![self.create_signature(signature)];
        }
        let base_type_node = self.get_base_type_node_of_class(class_type);
        let is_js = self.is_in_js_file(base_type_node);
        let nodes = self.elements(base_type_node, F::TypeArguments);
        let type_arguments: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
        let count = type_arguments.len();
        let mut result = Vec::new();
        for &base_signature in base_signatures.iter() {
            let parameters = self.signatures[base_signature as usize].type_parameters.clone();
            let parameters: Vec<TypeId> = parameters.map(|p| p.to_vec()).unwrap_or_default();
            let min = self.get_min_type_argument_count(&parameters);
            if is_js || count >= min && count <= parameters.len() {
                let signature = if !parameters.is_empty() {
                    let filled = self.fill_missing_type_arguments(Some(type_arguments.clone()), &parameters, min, is_js);
                    let mapper = self.create_type_mapper(parameters.clone().into(), Some(filled.into()));
                    let instantiated = self.instantiate_signature(base_signature, mapper, true);
                    self.clone_signature(instantiated)
                } else {
                    self.clone_signature(base_signature)
                };
                let s = &mut self.signatures[signature as usize];
                s.type_parameters = local.clone();
                s.resolved_return_type = Some(class_type);
                s.flags = if is_abstract { s.flags | ABSTRACT_SIGNATURE } else { s.flags & !ABSTRACT_SIGNATURE };
                result.push(signature);
            }
        }
        result
    }

    pub(crate) fn get_index_infos_of_symbol(&mut self, symbol: SymbolId) -> List<IndexInfoId> {
        let index = self.get_index_symbol(symbol);
        if index == 0 {
            return empty_list();
        }
        let members = self.get_members_of_symbol(symbol);
        let siblings: Vec<SymbolId> = self.table_entries(members).into_iter().map(|(_, s)| s).collect();
        self.get_index_infos_of_index_symbol(index, &siblings).into()
    }

    fn get_index_infos_of_index_symbol(&mut self, index_symbol: SymbolId, siblings: &[SymbolId]) -> Vec<IndexInfoId> {
        let mut infos: Vec<IndexInfoId> = Vec::new();
        // Computed properties of string, number or symbol type, and whether all are read only.
        let mut computed: [Option<bool>; 3] = [None; 3];
        let mut computed_symbols = Vec::new();
        for declaration in self.symbol(index_symbol).declarations.clone() {
            if self.kind(declaration) == k::INDEX_SIGNATURE {
                let parameters = self.parameters_of(declaration);
                if parameters.len() != 1 {
                    continue;
                }
                let type_node = self.type_node(parameters[0]);
                if type_node.is_none() {
                    continue;
                }
                let key = self.get_type_from_type_node(type_node);
                for key_type in self.types_of_type(key) {
                    if self.is_valid_index_key_type(key_type) && !infos.iter().any(|&i| self.index_infos[i as usize].key_type == key_type) {
                        let value_node = self.type_node(declaration);
                        let value = if value_node.is_some() { self.get_type_from_type_node(value_node) } else { self.intrinsics.any };
                        let readonly = self.has_modifier(declaration, mf::READONLY);
                        infos.push(self.create_index_info(key_type, value, readonly, declaration, 0));
                    }
                }
            } else if self.has_late_bindable_index_signature(declaration) {
                let name = self.name(declaration);
                let key = self.late_bindable_name_type(name);
                if infos.iter().any(|&i| self.index_infos[i as usize].key_type == key) {
                    continue;
                }
                let any_key = self.intrinsics.string_number_symbol;
                if !self.is_type_assignable_to(key, any_key) {
                    continue;
                }
                let number = self.intrinsics.number;
                let symbolic = self.intrinsics.es_symbol;
                let kind = if self.is_type_assignable_to(key, number) {
                    1
                } else if self.is_type_assignable_to(key, symbolic) {
                    2
                } else {
                    0
                };
                let readonly = self.has_modifier(declaration, mf::READONLY);
                computed[kind] = Some(computed[kind].unwrap_or(true) && readonly);
                computed_symbols.push(self.node_symbol(declaration));
            }
        }
        computed_symbols.extend(siblings.iter().copied().filter(|&s| s != index_symbol));
        let keys = [self.intrinsics.string, self.intrinsics.number, self.intrinsics.es_symbol];
        for (kind, key) in keys.into_iter().enumerate() {
            if let Some(readonly) = computed[kind] {
                if !infos.iter().any(|&i| self.index_infos[i as usize].key_type == key) {
                    infos.push(self.get_object_literal_index_info(readonly, 0, &computed_symbols, key));
                }
            }
        }
        infos
    }

    // Qualified names.

    pub(crate) fn resolve_entity_name(&mut self, name: Node, meaning: u32, ignore_errors: bool, dont_resolve_alias: bool, location: Node) -> SymbolId {
        if self.node_is_missing(name) {
            return 0;
        }
        let in_js = self.is_in_js_file(name);
        let namespace_meaning = sf::NAMESPACE | if in_js { meaning & sf::VALUE } else { 0 };
        let kind = self.kind(name);
        let symbol = if kind == k::IDENTIFIER {
            let message = if meaning == namespace_meaning {
                d::Cannot_find_namespace_0
            } else {
                let first = self.get_first_identifier(name);
                self.get_cannot_find_name_diagnostic_for_name(first)
            };
            if in_js {
                self.unported("entity names in JavaScript");
            }
            let at = if location.is_some() { location } else { name };
            let text = self.text(name);
            let found = self.resolve_name(at, text, meaning, if ignore_errors { None } else { Some(message) }, true, false);
            let symbol = self.get_merged_symbol(found);
            if symbol == 0 {
                return 0;
            }
            symbol
        } else if kind == k::QUALIFIED_NAME || kind == k::PROPERTY_ACCESS_EXPRESSION {
            let left = if kind == k::QUALIFIED_NAME { self.child(name, F::Left) } else { self.expression(name) };
            let right = if kind == k::QUALIFIED_NAME { self.child(name, F::Right) } else { self.name(name) };
            let mut namespace = self.resolve_entity_name(left, namespace_meaning, ignore_errors, false, location);
            if namespace == 0 || self.node_is_missing(right) {
                return 0;
            } else if namespace == self.unknown_symbol {
                return namespace;
            }
            let right_name = self.text(right);
            let exports = self.get_exports_of_symbol(namespace);
            let found = self.get_symbol(exports, right_name, meaning);
            let mut symbol = self.get_merged_symbol(found);
            if symbol == 0 && self.symbol(namespace).flags & sf::ALIAS != 0 {
                let target = self.resolve_alias(namespace);
                let exports = self.get_exports_of_symbol(target);
                let found = self.get_symbol(exports, right_name, meaning);
                symbol = self.get_merged_symbol(found);
            }
            if symbol == 0 {
                if !ignore_errors {
                    self.report_missing_member_of_namespace(name, &mut namespace, right, meaning);
                }
                return 0;
            }
            symbol
        } else {
            self.unported("resolveEntityName of this kind");
        };
        let flags = self.symbol(symbol).flags;
        let parent = self.parent(name);
        if flags & sf::ALIAS != 0 || parent.is_some() && self.kind(parent) == k::EXPORT_ASSIGNMENT {
            let declaration = self.get_alias_declaration_from_name(name);
            self.mark_symbol_of_alias_declaration_if_type_only(declaration, symbol, 0, true);
        }
        if flags & meaning != 0 || dont_resolve_alias {
            symbol
        } else {
            self.resolve_alias(symbol)
        }
    }

    fn get_alias_declaration_from_name(&self, mut node: Node) -> Node {
        loop {
            let parent = self.parent(node);
            if parent.is_none() {
                return Node::NONE;
            }
            match self.kind(parent) {
                k::IMPORT_CLAUSE
                | k::IMPORT_SPECIFIER
                | k::NAMESPACE_IMPORT
                | k::EXPORT_SPECIFIER
                | k::EXPORT_ASSIGNMENT
                | k::IMPORT_EQUALS_DECLARATION
                | k::NAMESPACE_EXPORT => return parent,
                k::QUALIFIED_NAME => node = parent,
                _ => return Node::NONE,
            }
        }
    }

    fn report_missing_member_of_namespace(&mut self, name: Node, namespace: &mut SymbolId, right: Node, meaning: u32) {
        let namespace = *namespace;
        let namespace_name = self.get_fully_qualified_name(namespace);
        let declaration_name = self.declaration_name_to_string(right);
        let exports = self.get_exports_of_symbol(namespace);
        let candidates: Vec<SymbolId> = self.table_entries(exports).into_iter().map(|(_, s)| s).collect();
        if self.symbol(namespace).flags & sf::MODULE != 0 {
            let text = self.text_u16(right).to_vec();
            let suggestion = self.get_spelling_suggestion_for_name(&text, &candidates, sf::MODULE_MEMBER);
            if suggestion != 0 {
                let suggested = self.symbol_to_string(suggestion);
                self.error(right, d::_0_has_no_exported_member_named_1_Did_you_mean_2, &[&namespace_name, &declaration_name, &suggested]);
                return;
            }
        }
        if meaning & sf::TYPE != 0 && self.kind(name) == k::QUALIFIED_NAME {
            let mut containing = name;
            while self.kind(self.parent(containing)) == k::QUALIFIED_NAME {
                containing = self.parent(containing);
            }
            if self.kind(self.parent(containing)) != k::TYPE_QUERY {
                let mut left = containing;
                while self.kind(left) == k::QUALIFIED_NAME {
                    left = self.child(left, F::Left);
                }
                let text = self.text(left);
                if self.resolve_name(containing, text, sf::VALUE, None, false, false) != 0 {
                    self.unported("suggest typeof for a qualified name");
                }
            }
        }
        if meaning & sf::NAMESPACE != 0 && self.kind(self.parent(name)) == k::QUALIFIED_NAME {
            let text = self.text(right);
            let found = self.get_symbol(exports, text, sf::TYPE);
            let type_symbol = self.get_merged_symbol(found);
            if type_symbol != 0 {
                let parent_right = self.child(self.parent(name), F::Right);
                let a = self.symbol_to_string(type_symbol);
                let b = self.text_u16(parent_right).to_vec();
                self.error(
                    parent_right,
                    d::Cannot_access_0_1_because_0_is_a_type_but_not_a_namespace_Did_you_mean_to_retrieve_the_type_of_the_property_1_in_0_with_0_1,
                    &[&a, &b],
                );
                return;
            }
        }
        self.error(right, d::Namespace_0_has_no_exported_member_1, &[&namespace_name, &declaration_name]);
    }

    pub(crate) fn get_fully_qualified_name(&mut self, symbol: SymbolId) -> Vec<u16> {
        let parent = self.symbol(symbol).parent;
        if parent != 0 {
            let mut name = self.get_fully_qualified_name(parent);
            name.push('.' as u16);
            name.extend(self.symbol_to_string(symbol));
            name
        } else {
            self.symbol_to_string(symbol)
        }
    }

    // Context sensitivity.

    /// Whether an expression's type depends on the type expected of it.
    pub(crate) fn is_context_sensitive(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::FUNCTION_DECLARATION => {
                self.is_context_sensitive_function_like_declaration(node)
            }
            k::OBJECT_LITERAL_EXPRESSION => self.elements(node, F::Properties).into_iter().any(|p| self.is_context_sensitive(p)),
            k::ARRAY_LITERAL_EXPRESSION => self.elements(node, F::Elements).into_iter().any(|p| self.is_context_sensitive(p)),
            k::CONDITIONAL_EXPRESSION => {
                let when_true = self.child(node, F::WhenTrue);
                let when_false = self.child(node, F::WhenFalse);
                self.is_context_sensitive(when_true) || self.is_context_sensitive(when_false)
            }
            k::BINARY_EXPRESSION => {
                matches!(self.operator(node), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN) && {
                    let left = self.child(node, F::Left);
                    let right = self.child(node, F::Right);
                    self.is_context_sensitive(left) || self.is_context_sensitive(right)
                }
            }
            k::PROPERTY_ASSIGNMENT => {
                let initializer = self.initializer(node);
                self.is_context_sensitive(initializer)
            }
            k::PARENTHESIZED_EXPRESSION => {
                let expression = self.expression(node);
                self.is_context_sensitive(expression)
            }
            k::JSX_ATTRIBUTES => {
                self.elements(node, F::Properties).into_iter().any(|p| self.is_context_sensitive(p)) || {
                    let opening = self.parent(node);
                    self.kind(opening) == k::JSX_OPENING_ELEMENT && {
                        let element = self.parent(opening);
                        self.elements(element, F::Children).into_iter().any(|c| self.is_context_sensitive(c))
                    }
                }
            }
            k::JSX_ATTRIBUTE => {
                let initializer = self.initializer(node);
                initializer.is_some() && self.is_context_sensitive(initializer)
            }
            k::JSX_EXPRESSION => {
                let expression = self.expression(node);
                expression.is_some() && self.is_context_sensitive(expression)
            }
            _ => false,
        }
    }

    fn is_context_sensitive_function_like_declaration(&mut self, node: Node) -> bool {
        self.has_context_sensitive_parameters(node) || self.has_context_sensitive_return_expression(node)
    }

    pub(crate) fn has_context_sensitive_parameters(&mut self, node: Node) -> bool {
        if self.has_list(node, F::TypeParameters) {
            return false;
        }
        let parameters = self.parameters_of(node);
        if parameters.iter().any(|&p| self.type_node(p).is_none()) {
            return true;
        }
        if self.kind(node) != k::ARROW_FUNCTION {
            if parameters.first().is_some_and(|&p| self.is_this_parameter(p)) {
                return false;
            }
            return self.node_flags(node) & CONTAINS_THIS != 0;
        }
        false
    }

    fn has_context_sensitive_return_expression(&mut self, node: Node) -> bool {
        let body = self.body(node);
        if self.has_list(node, F::TypeParameters) || self.get_effective_return_type_node(node).is_some() || body.is_none() {
            return false;
        }
        if self.kind(body) != k::BLOCK {
            return self.is_context_sensitive(body);
        }
        self.return_statements(body).into_iter().any(|statement| {
            let expression = self.expression(statement);
            expression.is_some() && self.is_context_sensitive(expression)
        })
    }

    /// The return statements of a function body, not of functions nested in it.
    pub(crate) fn return_statements(&self, body: Node) -> Vec<Node> {
        let mut result = Vec::new();
        let mut stack = vec![body];
        while let Some(node) = stack.pop() {
            let kind = self.kind(node);
            if kind == k::RETURN_STATEMENT {
                result.push(node);
            } else if matches!(
                kind,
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
                    | k::CATCH_CLAUSE
            ) {
                let mut children = Vec::new();
                self.tree(node).for_each_child(node.id, &mut |c| {
                    children.push(c);
                    false
                });
                stack.extend(children.into_iter().rev().map(|c| self.at(node, c)));
            }
        }
        result
    }

    pub(crate) fn is_context_sensitive_function_or_object_literal_method(&mut self, func: Node) -> bool {
        let kind = self.kind(func);
        (matches!(kind, k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
            || kind == k::METHOD_DECLARATION && self.kind(self.parent(func)) == k::OBJECT_LITERAL_EXPRESSION)
            && self.is_context_sensitive_function_like_declaration(func)
    }

    pub(crate) fn has_skip_direct_inference_flag(&mut self, node: Node) -> bool {
        self.node_links(node).skip_direct_inference
    }

    pub(crate) fn is_no_infer_type(&mut self, t: TypeId) -> bool {
        match self.ty(t).data {
            TypeData::Substitution { constraint, .. } => self.flags(constraint) & tf::UNKNOWN != 0,
            _ => false,
        }
    }
}
