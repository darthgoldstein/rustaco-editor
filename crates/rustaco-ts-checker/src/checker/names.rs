//! What a name that resolves to nothing is reported as, and the names it may have meant.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::spelling::SpellingSearch;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::diagnostics::MessageChain;
use crate::generated::features::SCRIPT_TARGET_FEATURES;
use crate::generated::flags::symbol_flags as sf;

const MAXIMUM_SUGGESTION_COUNT: u32 = 10;

fn is_primitive_type_name(name: &str) -> bool {
    matches!(name, "any" | "string" | "number" | "boolean" | "never" | "unknown")
}

impl<'p> Checker<'p> {
    /// `resolveName` as the suggestion for a name that was not found.
    fn resolve_name_for_symbol_suggestion(&mut self, location: Node, name: Atom, meaning: u32) -> SymbolId {
        let save = self.suggesting;
        self.suggesting = true;
        let result = self.resolve_name(location, name, meaning, None, false, false);
        self.suggesting = save;
        result
    }

    /// The `lookup` of the two name resolvers.
    pub(crate) fn lookup_name(&mut self, table: TableId, name: Atom, meaning: u32) -> SymbolId {
        let symbol = self.get_symbol(table, name, meaning);
        if !self.suggesting || symbol != 0 {
            return symbol;
        }
        let mut candidates: Vec<SymbolId> = Vec::new();
        if table == self.globals {
            for primitive in ["string", "number", "boolean", "object", "bigint", "symbol"] {
                let capitalized = self.atom(&format!("{}{}", primitive[..1].to_uppercase(), &primitive[1..]));
                if self.table_get(table, capitalized) != 0 {
                    let atom = self.atom(primitive);
                    candidates.push(self.create_symbol(sf::TYPE_ALIAS, atom));
                }
            }
        }
        candidates.extend(self.table_entries(table).iter().map(|&(_, s)| s));
        let text = self.atoms.get(name).to_vec();
        self.get_spelling_suggestion_for_name(&text, &candidates, meaning)
    }

    pub(crate) fn get_spelling_suggestion_for_name(&mut self, name: &[u16], symbols: &[SymbolId], meaning: u32) -> SymbolId {
        let mut search = SpellingSearch::new(name);
        let mut best = 0;
        for &candidate in symbols {
            let symbol_name = self.symbol(candidate).name;
            let text = self.atoms.get(symbol_name).to_vec();
            if text.first() == Some(&u16::from(b'"')) {
                continue;
            }
            let flags = self.symbol(candidate).flags;
            let mut usable = flags & meaning != 0;
            // An alias being resolved is passed over.
            if !usable && flags & sf::ALIAS != 0 && self.links(candidate).alias_target != self.resolving_symbol {
                let alias = self.resolve_alias(candidate);
                usable = alias != 0 && self.symbol(alias).flags & meaning != 0;
            }
            if usable && search.is_closer(&text) {
                best = candidate;
            }
        }
        best
    }

    /// `getCannotFindNameDiagnosticForName`
    pub(crate) fn get_cannot_find_name_diagnostic_for_name(&mut self, node: Node) -> Message {
        let types = self.program.options.types.is_some();
        match String::from_utf16_lossy(self.text_u16(node)).as_str() {
            "document" | "console" => d::Cannot_find_name_0_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_include_dom,
            "$" => {
                if types {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_jQuery_Try_npm_i_save_dev_types_Slashjquery_and_then_add_jquery_to_the_types_field_in_your_tsconfig
                } else {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_jQuery_Try_npm_i_save_dev_types_Slashjquery
                }
            }
            "describe" | "suite" | "it" | "test" => {
                if types {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_a_test_runner_Try_npm_i_save_dev_types_Slashjest_or_npm_i_save_dev_types_Slashmocha_and_then_add_jest_or_mocha_to_the_types_field_in_your_tsconfig
                } else {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_a_test_runner_Try_npm_i_save_dev_types_Slashjest_or_npm_i_save_dev_types_Slashmocha
                }
            }
            "process" | "require" | "Buffer" | "module" => {
                if types {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_node_Try_npm_i_save_dev_types_Slashnode_and_then_add_node_to_the_types_field_in_your_tsconfig
                } else {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_node_Try_npm_i_save_dev_types_Slashnode
                }
            }
            "Bun" => {
                if types {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_Bun_Try_npm_i_save_dev_types_Slashbun_and_then_add_bun_to_the_types_field_in_your_tsconfig
                } else {
                    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_Bun_Try_npm_i_save_dev_types_Slashbun
                }
            }
            "Map" | "Set" | "Promise" | "Symbol" | "WeakMap" | "WeakSet" | "Iterator" | "AsyncIterator" | "SharedArrayBuffer" | "Atomics"
            | "AsyncIterable" | "AsyncIterableIterator" | "AsyncGenerator" | "AsyncGeneratorFunction" | "BigInt" | "Reflect" | "BigInt64Array"
            | "BigUint64Array" => d::Cannot_find_name_0_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_1_or_later,
            text => {
                if text == "await" && self.kind(self.parent(node)) == k::CALL_EXPRESSION {
                    d::Cannot_find_name_0_Did_you_mean_to_write_this_in_an_async_function
                } else if self.kind(self.parent(node)) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
                    d::No_value_exists_in_scope_for_the_shorthand_property_0_Either_declare_one_or_provide_an_initializer
                } else {
                    d::Cannot_find_name_0
                }
            }
        }
    }

    /// `getResolvedSymbol`
    pub(crate) fn get_resolved_symbol(&mut self, node: Node) -> SymbolId {
        if let Some(cached) = self.node_links(node).resolved_symbol {
            return cached;
        }
        let mut symbol = 0;
        if !self.node_is_missing(node) {
            let message = self.get_cannot_find_name_diagnostic_for_name(node);
            let is_use = !self.is_write_only_access(node);
            let name = self.text(node);
            symbol = self.resolve_name(node, name, sf::VALUE | sf::EXPORT_VALUE, Some(message), is_use, false);
        }
        if symbol == 0 {
            symbol = self.unknown_symbol;
        }
        self.node_links_mut(node).resolved_symbol = Some(symbol);
        symbol
    }

    pub(crate) fn is_write_only_access(&self, node: Node) -> bool {
        self.access_kind(node) == 1
    }

    /// 0 reads, 1 writes, 2 does both.
    pub(crate) fn access_kind(&self, node: Node) -> u8 {
        let parent = self.parent(node);
        if parent.is_none() {
            return 0;
        }
        match self.kind(parent) {
            k::PARENTHESIZED_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION => self.access_kind(parent),
            k::POSTFIX_UNARY_EXPRESSION | k::PREFIX_UNARY_EXPRESSION => {
                if matches!(self.operator(parent), k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
                    2
                } else {
                    0
                }
            }
            k::BINARY_EXPRESSION => {
                let operator = self.operator(parent);
                if self.child(parent, F::Left) == node && (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator) {
                    if operator == k::EQUALS_TOKEN {
                        1
                    } else {
                        2
                    }
                } else {
                    0
                }
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                if self.name(parent) != node {
                    0
                } else {
                    self.access_kind(parent)
                }
            }
            k::PROPERTY_ASSIGNMENT => {
                let outer = self.access_kind(self.parent(parent));
                if node == self.name(parent) {
                    [1, 0, 2][usize::from(outer)]
                } else {
                    outer
                }
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                if node == self.child(parent, F::ObjectAssignmentInitializer) {
                    0
                } else {
                    self.access_kind(self.parent(parent))
                }
            }
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => u8::from(node == self.initializer(parent)),
            _ => 0,
        }
    }

    /// `diagnosticName` of the node the name was looked up from, or of the name alone.
    fn diagnostic_name(&self, location: Node, name: Atom) -> Vec<u16> {
        if self.kind(location) == k::IDENTIFIER && self.text(location) == name {
            self.declaration_name_to_string(location)
        } else {
            self.atoms.get(name).to_vec()
        }
    }

    pub(crate) fn on_failed_to_resolve_symbol(&mut self, location: Node, name: Atom, meaning: u32, message: Message) {
        if location.is_some()
            && (self.kind(self.parent(location)) == k::JS_DOC_LINK
                || self.check_and_report_error_for_missing_prefix(location, name)
                || self.check_and_report_error_for_extending_interface(location)
                || self.check_and_report_error_for_using_type_as_namespace(location, name, meaning)
                || self.check_and_report_error_for_exporting_primitive_type(location, name)
                || self.check_and_report_error_for_using_namespace_as_type_or_value(location, name, meaning)
                || self.check_and_report_error_for_using_type_as_value(location, name, meaning)
                || self.check_and_report_error_for_using_value_as_type(location, name, meaning))
        {
            return;
        }
        let diagnostic_name = self.diagnostic_name(location, name);
        let text = String::from_utf16_lossy(&diagnostic_name);
        let suggested_lib = SCRIPT_TARGET_FEATURES.iter().find(|(n, _)| *n == text).and_then(|(_, libs)| libs.first());
        if let Some(&(lib, _)) = suggested_lib {
            self.error(location, message, &[&diagnostic_name, &utf16(lib)]);
        }
        let mut suggestion = 0;
        if suggested_lib.is_none() && self.suggestion_count < MAXIMUM_SUGGESTION_COUNT {
            suggestion = self.resolve_name_for_symbol_suggestion(location, name, meaning);
            if suggestion != 0 {
                let declaration = self.symbol(suggestion).value_declaration;
                if declaration.is_some() && self.is_ambient_module(declaration) && self.is_global_scope_augmentation(declaration) {
                    suggestion = 0;
                }
            }
            if suggestion != 0 {
                let suggestion_name = self.symbol_to_string(suggestion);
                let unchecked_js = self.is_unchecked_js_suggestion(location, suggestion);
                let found = if meaning == sf::NAMESPACE {
                    d::Cannot_find_namespace_0_Did_you_mean_1
                } else if unchecked_js {
                    d::Could_not_find_name_0_Did_you_mean_1
                } else {
                    d::Cannot_find_name_0_Did_you_mean_1
                };
                let chain = MessageChain::new(found, &[&diagnostic_name, &suggestion_name]);
                let mut diagnostic = self.diagnostic_for_node_from_chain(location, chain);
                if unchecked_js {
                    diagnostic.message.category = 2;
                }
                let declaration = self.symbol(suggestion).value_declaration;
                if declaration.is_some() {
                    let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&suggestion_name]);
                    diagnostic.related.push(related);
                }
                self.add_diagnostic(diagnostic);
            }
        }
        if suggestion == 0 && suggested_lib.is_none() {
            self.error(location, message, &[&diagnostic_name]);
        }
        self.suggestion_count += 1;
    }

    fn is_unchecked_js_suggestion(&mut self, node: Node, _suggestion: SymbolId) -> bool {
        if self.is_in_js_file(node) {
            self.unported("isUncheckedJSSuggestion");
        }
        false
    }

    fn check_and_report_error_for_missing_prefix(&mut self, location: Node, name: Atom) -> bool {
        if self.kind(location) != k::IDENTIFIER
            || self.text(location) != name
            || self.is_type_reference_identifier(location)
            || self.is_in_type_query(location)
        {
            return false;
        }
        let container = u::this_container(self.tree(location), location.id, false, false);
        let container = self.at(location, container);
        let mut current = container;
        while current.is_some() {
            if self.is_class_like(self.parent(current)) {
                let class = self.parent(current);
                let class_symbol = self.get_symbol_of_declaration(class);
                if class_symbol == 0 {
                    break;
                }
                let constructor_type = self.get_type_of_symbol(class_symbol);
                if self.get_property_of_type(constructor_type, name) != 0 {
                    let a = self.diagnostic_name(location, name);
                    let b = self.symbol_to_string(class_symbol);
                    self.error(location, d::Cannot_find_name_0_Did_you_mean_the_static_member_1_0, &[&a, &b]);
                    return true;
                }
                if current == container && !u::is_static(self.tree(current), current.id) {
                    let declared = self.get_declared_type_of_symbol(class_symbol);
                    let this_type = self.object(declared).this_type;
                    if self.get_property_of_type(this_type, name) != 0 {
                        let a = self.diagnostic_name(location, name);
                        self.error(location, d::Cannot_find_name_0_Did_you_mean_the_instance_member_this_0, &[&a]);
                        return true;
                    }
                }
            }
            current = self.parent(current);
        }
        false
    }

    pub(crate) fn is_type_reference_identifier(&self, mut node: Node) -> bool {
        while self.kind(self.parent(node)) == k::QUALIFIED_NAME {
            node = self.parent(node);
        }
        self.kind(self.parent(node)) == k::TYPE_REFERENCE
    }

    pub(crate) fn is_in_type_query(&self, node: Node) -> bool {
        let mut current = node;
        while current.is_some() {
            match self.kind(current) {
                k::TYPE_QUERY => return true,
                k::IDENTIFIER | k::QUALIFIED_NAME => current = self.parent(current),
                _ => return false,
            }
        }
        false
    }

    pub(crate) fn check_and_report_error_for_extending_interface(&mut self, location: Node) -> bool {
        let mut node = location;
        let expression = loop {
            if node.is_none() {
                return false;
            }
            match self.kind(node) {
                k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION => node = self.parent(node),
                k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                    let expression = self.expression(node);
                    if u::is_entity_name_expression(self.tree(expression), expression.id) {
                        break expression;
                    }
                    return false;
                }
                _ => return false,
            }
        };
        if self.resolve_entity_name(expression, sf::INTERFACE, true, false, Node::NONE) != 0 {
            let text = u::source_text_of_node(self.tree(expression), self.source(expression), expression.id).to_vec();
            self.error(location, d::Cannot_extend_an_interface_0_Did_you_mean_implements, &[&text]);
            return true;
        }
        false
    }

    fn resolve_meaning(&mut self, location: Node, name: Atom, meaning: u32) -> SymbolId {
        let found = self.resolve_name(location, name, meaning, None, false, false);
        if found == 0 {
            0
        } else {
            self.resolve_symbol(found)
        }
    }

    fn check_and_report_error_for_using_type_as_namespace(&mut self, location: Node, name: Atom, meaning: u32) -> bool {
        let namespace_meaning = sf::NAMESPACE | if self.is_in_js_file(location) { sf::VALUE } else { 0 };
        if meaning != namespace_meaning {
            return false;
        }
        let symbol = self.resolve_meaning(location, name, sf::TYPE & !namespace_meaning);
        if symbol == 0 {
            return false;
        }
        let parent = self.parent(location);
        let text = self.atoms.get(name).to_vec();
        if self.kind(parent) == k::QUALIFIED_NAME {
            let right = self.child(parent, F::Right);
            let property = self.text(right);
            let declared = self.get_declared_type_of_symbol(symbol);
            if self.get_property_of_type(declared, property) != 0 {
                let property = self.atoms.get(property).to_vec();
                self.error(
                    parent,
                    d::Cannot_access_0_1_because_0_is_a_type_but_not_a_namespace_Did_you_mean_to_retrieve_the_type_of_the_property_1_in_0_with_0_1,
                    &[&text, &property],
                );
                return true;
            }
        }
        self.error(location, d::_0_only_refers_to_a_type_but_is_being_used_as_a_namespace_here, &[&text]);
        true
    }

    fn check_and_report_error_for_using_value_as_type(&mut self, location: Node, name: Atom, meaning: u32) -> bool {
        if meaning & (sf::TYPE & !sf::NAMESPACE) == 0 {
            return false;
        }
        let symbol = self.resolve_meaning(location, name, !sf::TYPE & sf::VALUE);
        if symbol != 0 && self.symbol(symbol).flags & sf::NAMESPACE == 0 {
            let text = self.atoms.get(name).to_vec();
            self.error(location, d::_0_refers_to_a_value_but_is_being_used_as_a_type_here_Did_you_mean_typeof_0, &[&text]);
            return true;
        }
        false
    }

    fn check_and_report_error_for_exporting_primitive_type(&mut self, location: Node, name: Atom) -> bool {
        if is_primitive_type_name(&self.atom_text(name)) && self.kind(self.parent(location)) == k::EXPORT_SPECIFIER {
            let text = self.atoms.get(name).to_vec();
            self.error(location, d::Cannot_export_0_Only_local_declarations_can_be_exported_from_a_module, &[&text]);
            return true;
        }
        false
    }

    fn check_and_report_error_for_using_type_as_value(&mut self, location: Node, name: Atom, meaning: u32) -> bool {
        if meaning & sf::VALUE == 0 {
            return false;
        }
        let text = self.atoms.get(name).to_vec();
        let spelled = self.atom_text(name);
        if is_primitive_type_name(&spelled) {
            let grandparent = self.parent(self.parent(location));
            if grandparent.is_some() && self.parent(grandparent).is_some() && self.kind(grandparent) == k::HERITAGE_CLAUSE {
                let heritage = self.tree(grandparent).node(grandparent.id).aux as u16;
                let container = self.parent(grandparent);
                let message = if self.kind(container) == k::INTERFACE_DECLARATION && heritage == k::EXTENDS_KEYWORD {
                    Some(d::An_interface_cannot_extend_a_primitive_type_like_0_It_can_only_extend_other_named_object_types)
                } else if self.is_class_like(container) && heritage == k::EXTENDS_KEYWORD {
                    Some(d::A_class_cannot_extend_a_primitive_type_like_0_Classes_can_only_extend_constructable_values)
                } else if self.is_class_like(container) && heritage == k::IMPLEMENTS_KEYWORD {
                    Some(d::A_class_cannot_implement_a_primitive_type_like_0_It_can_only_implement_other_named_object_types)
                } else {
                    None
                };
                if let Some(message) = message {
                    self.error(location, message, &[&text]);
                }
            } else {
                self.error(location, d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here, &[&text]);
            }
            return true;
        }
        let symbol = self.resolve_meaning(location, name, sf::TYPE & !sf::VALUE);
        if symbol == 0 || self.get_symbol_flags(symbol) & sf::VALUE != 0 {
            return false;
        }
        if matches!(spelled.as_str(), "Promise" | "Symbol" | "Map" | "WeakMap" | "Set" | "WeakSet") {
            self.error(
                location,
                d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_es2015_or_later,
                &[&text],
            );
        } else if self.maybe_mapped_type(location, symbol) {
            let key = utf16(if spelled == "K" { "P" } else { "K" });
            self.error(location, d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here_Did_you_mean_to_use_1_in_0, &[&text, &key]);
        } else {
            self.error(location, d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here, &[&text]);
        }
        true
    }

    fn maybe_mapped_type(&mut self, node: Node, symbol: SymbolId) -> bool {
        let mut container = self.parent(node);
        loop {
            if container.is_none() {
                return false;
            }
            match self.kind(container) {
                k::COMPUTED_PROPERTY_NAME | k::PROPERTY_SIGNATURE => container = self.parent(container),
                k::TYPE_LITERAL => break,
                _ => return false,
            }
        }
        if self.elements(container, F::Members).len() != 1 {
            return false;
        }
        let declared = self.get_declared_type_of_symbol(symbol);
        if self.flags(declared) & crate::generated::flags::type_flags::UNION == 0 {
            return false;
        }
        self.unported("maybeMappedType")
    }

    fn check_and_report_error_for_using_namespace_as_type_or_value(&mut self, location: Node, name: Atom, meaning: u32) -> bool {
        let text = self.atoms.get(name).to_vec();
        if meaning & (sf::VALUE & !sf::TYPE) != 0 {
            if self.resolve_meaning(location, name, sf::NAMESPACE_MODULE) != 0 {
                self.error(location, d::Cannot_use_namespace_0_as_a_value, &[&text]);
                return true;
            }
        } else if meaning & (sf::TYPE & !sf::VALUE) != 0 && self.resolve_meaning(location, name, sf::MODULE) != 0 {
            self.error(location, d::Cannot_use_namespace_0_as_a_type, &[&text]);
            return true;
        }
        false
    }
}
