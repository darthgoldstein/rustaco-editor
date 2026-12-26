//! What a place in a file refers to and what its type is: `getSymbolAtLocation` and
//! `getTypeOfNode`, which the language service asks about the node under the cursor.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

const VALUE_TYPE_NAMESPACE: u32 = sf::VALUE | sf::TYPE | sf::NAMESPACE;

impl<'p> Checker<'p> {
    /// The declaration's name is the node: `isDeclarationName`.
    pub(crate) fn is_declaration_name_node(&self, name: Node) -> bool {
        let parent = self.parent(name);
        parent.is_some()
            && self.kind(name) != k::SOURCE_FILE
            && !u::is_binding_pattern(self.tree(name), name.id)
            && u::is_declaration(self.tree(parent), parent.id)
            && self.name(parent) == name
    }

    fn is_declaration_name_or_import_property_name(&self, name: Node) -> bool {
        match self.kind(self.parent(name)) {
            k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL),
            _ => self.is_declaration_name_node(name),
        }
    }

    fn is_literal_computed_property_declaration_name(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
        ) && self.kind(self.parent(node)) == k::COMPUTED_PROPERTY_NAME
            && {
                let declaration = self.parent(self.parent(node));
                u::is_declaration(self.tree(declaration), declaration.id)
            }
    }

    fn left_side_of_import_equals_or_export_assignment(&self, mut node: Node) -> Node {
        while self.kind(self.parent(node)) == k::QUALIFIED_NAME {
            node = self.parent(node);
        }
        let parent = self.parent(node);
        match self.kind(parent) {
            k::IMPORT_EQUALS_DECLARATION if self.child(parent, F::ModuleReference) == node => parent,
            k::EXPORT_ASSIGNMENT if self.expression(parent) == node => parent,
            _ => Node::NONE,
        }
    }

    fn is_right_side_of_qualified_name_or_property_access(&self, node: Node) -> bool {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::QUALIFIED_NAME => self.child(parent, F::Right) == node,
            k::PROPERTY_ACCESS_EXPRESSION => self.name(parent) == node,
            k::JS_DOC_MEMBER_NAME => self.child(parent, F::Right) == node,
            _ => false,
        }
    }

    /// The `import("m").a.b` whose qualifier the name is part of.
    fn import_type_of_qualifier(&self, mut node: Node) -> Node {
        let mut parent = self.parent(node);
        while self.kind(parent) == k::QUALIFIED_NAME {
            node = parent;
            parent = self.parent(parent);
        }
        if self.kind(parent) == k::IMPORT_TYPE && self.child(parent, F::Qualifier) == node {
            parent
        } else {
            Node::NONE
        }
    }

    fn is_in_name_of_expression_with_type_arguments(&self, mut node: Node) -> bool {
        while self.kind(self.parent(node)) == k::PROPERTY_ACCESS_EXPRESSION {
            node = self.parent(node);
        }
        self.kind(self.parent(node)) == k::EXPRESSION_WITH_TYPE_ARGUMENTS
    }

    fn is_in_class_extends_clause(&self, node: Node) -> bool {
        let clause = self.parent(node);
        self.kind(clause) == k::HERITAGE_CLAUSE
            && self.tree(clause).node(clause.id).aux as u16 == k::EXTENDS_KEYWORD
            && self.is_class_like(self.parent(clause))
    }

    fn symbol_of_name_or_property_access(&mut self, mut name: Node) -> SymbolId {
        if self.is_declaration_name_node(name) {
            let parent = self.parent(name);
            return self.get_symbol_of_declaration(parent);
        }
        let parent = self.parent(name);
        if self.is_in_js_file(name) {
            self.unported("symbol of a name in a JavaScript file");
        }
        if self.kind(parent) == k::EXPORT_ASSIGNMENT && u::is_entity_name_expression(self.tree(name), name.id) {
            let found = self.resolve_entity_name(name, VALUE_TYPE_NAMESPACE | sf::ALIAS, true, false, Node::NONE);
            if found != 0 && found != self.unknown_symbol {
                return found;
            }
        } else if matches!(self.kind(name), k::IDENTIFIER | k::QUALIFIED_NAME)
            && self.left_side_of_import_equals_or_export_assignment(name).is_some()
        {
            return self.get_symbol_of_part_of_right_hand_side_of_import_equals(name, true);
        }
        let is_entity_name = matches!(self.kind(name), k::IDENTIFIER | k::QUALIFIED_NAME);
        if is_entity_name {
            let import_type = self.import_type_of_qualifier(name);
            if import_type.is_some() {
                self.get_type_from_type_node(import_type);
                let symbol = self.node_links(name).resolved_symbol.unwrap_or(0);
                return if symbol == self.unknown_symbol { 0 } else { symbol };
            }
        }
        while self.is_right_side_of_qualified_name_or_property_access(name) {
            name = self.parent(name);
        }
        let parent = self.parent(name);
        if self.is_in_name_of_expression_with_type_arguments(name) {
            let meaning = if self.kind(parent) == k::EXPRESSION_WITH_TYPE_ARGUMENTS {
                let mut meaning = if u::is_part_of_type_node(self.tree(name), name.id) { sf::TYPE } else { sf::VALUE };
                if self.is_in_class_extends_clause(parent) {
                    meaning |= sf::VALUE;
                }
                meaning
            } else {
                sf::NAMESPACE
            } | sf::ALIAS;
            if u::is_entity_name_expression(self.tree(name), name.id) {
                let found = self.resolve_entity_name(name, meaning, true, false, Node::NONE);
                if found != 0 {
                    return found;
                }
            }
        }
        if matches!(self.kind(parent), k::JS_DOC_PARAMETER_TAG | k::JS_DOC_TEMPLATE_TAG) {
            self.unported("symbol of a name in a JSDoc tag");
        }
        if u::is_expression_node(self.tree(name), name.id) {
            if self.node_is_missing(name) {
                return 0;
            }
            if self.node_flags(name) & node_flags::JSDOC != 0 {
                self.unported("symbol of a name in a JSDoc expression");
            }
            match self.kind(name) {
                k::IDENTIFIER => {
                    if self.is_jsx_tag_name(name) && self.is_jsx_intrinsic_tag(name) {
                        let symbol = self.intrinsic_tag_symbol(parent);
                        return if symbol == self.unknown_symbol { 0 } else { symbol };
                    }
                    return self.resolve_entity_name(name, sf::VALUE, true, true, Node::NONE);
                }
                k::PRIVATE_IDENTIFIER => return self.symbol_for_private_identifier(name),
                k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME => {
                    if let Some(symbol) = self.node_links(name).resolved_symbol {
                        return symbol;
                    }
                    if self.kind(name) == k::PROPERTY_ACCESS_EXPRESSION {
                        self.check_property_access_expression(name, 0, false);
                        if self.node_links(name).resolved_symbol.is_none() {
                            let expression = self.expression(name);
                            let object = self.check_expression_cached(expression, 0);
                            let member = self.name(name);
                            let key = self.get_literal_type_from_property_name(member);
                            let symbol = self.applicable_index_symbol(object, key);
                            if symbol != 0 {
                                self.node_links_mut(name).resolved_symbol = Some(symbol);
                            }
                        }
                    } else {
                        self.check_qualified_name(name, 0);
                    }
                    return self.node_links(name).resolved_symbol.unwrap_or(0);
                }
                _ => {}
            }
        } else if matches!(self.kind(name), k::IDENTIFIER | k::QUALIFIED_NAME) && self.is_type_reference_identifier(name) {
            let meaning = if self.kind(parent) == k::TYPE_REFERENCE { sf::TYPE } else { sf::NAMESPACE };
            let symbol = self.resolve_entity_name(name, meaning, true, true, Node::NONE);
            return if symbol != 0 && symbol != self.unknown_symbol {
                symbol
            } else {
                self.get_unresolved_symbol_for_entity_name(name)
            };
        }
        if self.kind(parent) == k::TYPE_PREDICATE {
            return self.resolve_entity_name(name, sf::FUNCTION_SCOPED_VARIABLE, true, false, Node::NONE);
        }
        0
    }

    fn is_jsx_tag_name(&self, node: Node) -> bool {
        let parent = self.parent(node);
        matches!(
            self.kind(parent),
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_CLOSING_ELEMENT
        ) && self.child(parent, F::TagName) == node
    }

    fn symbol_for_private_identifier(&mut self, name: Node) -> SymbolId {
        if u::containing_class(self.tree(name), name.id) == 0 {
            return 0;
        }
        self.check_private_identifier_expression(name);
        self.node_links(name).resolved_symbol.unwrap_or(0)
    }

    /// `getApplicableIndexSymbol`: the symbol standing for the index signatures a name matches.
    pub(crate) fn applicable_index_symbol(&mut self, t: TypeId, key: TypeId) -> SymbolId {
        let infos = self.get_applicable_index_infos(t, key);
        if infos.is_empty() {
            return 0;
        }
        let members = self.resolve_structured_type_members(t).members;
        if self.table_get(members, self.names.index) == 0 {
            return 0;
        }
        // TypeScript compares the filtered list with the whole one by identity, which never holds,
        // so the symbol is always a copy naming the signatures that apply.
        let declarations: Vec<Node> = infos
            .iter()
            .map(|&i| self.index_infos[i as usize].declaration)
            .filter(|d| d.is_some())
            .collect();
        let alias = self.ty(t).alias.as_ref().map(|a| a.symbol);
        let mut parent = alias.unwrap_or(self.ty(t).symbol);
        if let Some(&first) = declarations.first() {
            if parent == 0 {
                let container = self.parent(first);
                parent = self.get_symbol_at_location(container);
            }
        }
        let key = (parent, declarations.clone());
        if let Some(&copy) = self.index_symbol_copies.get(&key) {
            return copy;
        }
        let name = self.names.index;
        let copy = self.create_symbol(sf::SIGNATURE, name);
        let symbol = self.sym(copy);
        symbol.declarations = declarations;
        symbol.parent = parent;
        self.index_symbol_copies.insert(key, copy);
        copy
    }

    pub(crate) fn get_symbol_at_location(&mut self, node: Node) -> SymbolId {
        if self.kind(node) == k::SOURCE_FILE {
            if !self.is_external_module(node.file) {
                return 0;
            }
            let symbol = self.node_symbol(node);
            return self.get_merged_symbol(symbol);
        }
        let parent = self.parent(node);
        let grand_parent = self.parent(parent);
        if self.node_flags(node) & node_flags::IN_WITH_STATEMENT != 0 {
            return 0;
        }
        if self.is_declaration_name_or_import_property_name(node) {
            let symbol = self.get_symbol_of_declaration(parent);
            return if matches!(self.kind(parent), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER)
                && self.child(parent, F::PropertyName) == node
            {
                self.get_immediate_aliased_symbol(symbol)
            } else {
                symbol
            };
        } else if self.is_literal_computed_property_declaration_name(node) {
            return self.get_symbol_of_declaration(grand_parent);
        }
        if self.kind(node) == k::IDENTIFIER {
            if self.left_side_of_import_equals_or_export_assignment(node).is_some() {
                return self.symbol_of_name_or_property_access(node);
            } else if self.kind(parent) == k::BINDING_ELEMENT
                && self.kind(grand_parent) == k::OBJECT_BINDING_PATTERN
                && self.child(parent, F::PropertyName) == node
            {
                let pattern_type = self.get_type_of_node(grand_parent);
                let name = self.text(node);
                let name = self.map_atom(node.file, name);
                let property = self.get_property_of_type(pattern_type, name);
                if property != 0 {
                    return property;
                }
            } else if self.kind(parent) == k::META_PROPERTY && self.name(parent) == node {
                let keyword = self.tree(parent).node(parent.id).aux as u16;
                let text = self.text_u16(node);
                if keyword == k::NEW_KEYWORD && String::from_utf16_lossy(text) == "target" {
                    let t = self.check_meta_property(parent);
                    return self.ty(t).symbol;
                }
                if keyword == k::IMPORT_KEYWORD && String::from_utf16_lossy(text) == "meta" {
                    self.unported("symbol of import.meta");
                }
                return 0;
            }
        }
        match self.kind(node) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME
                if !self.is_this_in_type_query(node) =>
            {
                self.symbol_of_name_or_property_access(node)
            }
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME | k::THIS_KEYWORD => {
                let container = self.at(node, u::this_container(self.tree(node), node.id, false, false));
                if self.is_function_like(container) {
                    let signature = self.get_signature_from_declaration(container);
                    let this = self.signatures[signature as usize].this_parameter;
                    if this != 0 {
                        return this;
                    }
                }
                if u::is_in_expression_context(self.tree(node), node.id) {
                    let t = self.check_expression(node, 0);
                    return self.ty(t).symbol;
                }
                let t = self.get_type_from_this_type_node(node);
                self.ty(t).symbol
            }
            k::THIS_TYPE => {
                let t = self.get_type_from_this_type_node(node);
                self.ty(t).symbol
            }
            k::SUPER_KEYWORD => {
                let t = self.check_expression(node, 0);
                self.ty(t).symbol
            }
            k::CONSTRUCTOR_KEYWORD => {
                if self.kind(parent) == k::CONSTRUCTOR {
                    let class = self.parent(parent);
                    self.node_symbol(class)
                } else {
                    0
                }
            }
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL => {
                if self.kind(node) != k::NUMERIC_LITERAL && self.is_module_specifier(node) {
                    return self.resolve_external_module_name(node, node, false);
                }
                let object = if self.kind(parent) == k::ELEMENT_ACCESS_EXPRESSION {
                    if self.child(parent, F::ArgumentExpression) == node {
                        let expression = self.expression(parent);
                        self.get_type_of_expression(expression)
                    } else {
                        0
                    }
                } else if self.kind(parent) == k::LITERAL_TYPE && self.kind(grand_parent) == k::INDEXED_ACCESS_TYPE {
                    let object = self.child(grand_parent, F::ObjectType);
                    self.get_type_from_type_node(object)
                } else {
                    0
                };
                if object == 0 {
                    return 0;
                }
                let text = self.text_u16(node).to_vec();
                let name = self.atoms.intern(&text);
                self.get_property_of_type(object, name)
            }
            k::DEFAULT_KEYWORD | k::FUNCTION_KEYWORD | k::EQUALS_GREATER_THAN_TOKEN | k::CLASS_KEYWORD => {
                self.node_symbol(parent)
            }
            k::IMPORT_TYPE => {
                let argument = self.child(node, F::Argument);
                if self.kind(argument) == k::LITERAL_TYPE {
                    let literal = self.child(argument, F::Literal);
                    if self.kind(literal) == k::STRING_LITERAL {
                        return self.get_symbol_at_location(literal);
                    }
                }
                0
            }
            k::EXPORT_KEYWORD => {
                if self.kind(parent) == k::EXPORT_ASSIGNMENT {
                    self.node_symbol(parent)
                } else {
                    0
                }
            }
            k::IMPORT_KEYWORD | k::NEW_KEYWORD => {
                if self.kind(parent) != k::META_PROPERTY {
                    return 0;
                }
                let name = self.name(parent);
                if self.kind(node) == k::IMPORT_KEYWORD && String::from_utf16_lossy(self.text_u16(name)) == "defer" {
                    return 0;
                }
                let t = self.check_meta_property(parent);
                self.ty(t).symbol
            }
            k::INSTANCE_OF_KEYWORD => {
                if self.kind(parent) != k::BINARY_EXPRESSION {
                    return 0;
                }
                let right = self.child(parent, F::Right);
                let t = self.get_type_of_expression(right);
                let method = self.get_symbol_has_instance_method_of_object_type(t);
                let method = method.map_or(0, |m| self.ty(m).symbol);
                if method != 0 {
                    method
                } else {
                    self.ty(t).symbol
                }
            }
            k::META_PROPERTY => {
                let t = self.check_expression(node, 0);
                self.ty(t).symbol
            }
            k::JSX_NAMESPACED_NAME => {
                if self.is_jsx_tag_name(node) && self.is_jsx_intrinsic_tag(node) {
                    let symbol = self.intrinsic_tag_symbol(parent);
                    return if symbol == self.unknown_symbol { 0 } else { symbol };
                }
                0
            }
            _ => 0,
        }
    }

    /// Whether the string names a module, so that it refers to it.
    fn is_module_specifier(&self, node: Node) -> bool {
        let parent = self.parent(node);
        let grand_parent = self.parent(parent);
        match self.kind(parent) {
            k::EXTERNAL_MODULE_REFERENCE => true,
            k::IMPORT_DECLARATION | k::EXPORT_DECLARATION => self.child(parent, F::ModuleSpecifier) == node,
            k::CALL_EXPRESSION => self.is_import_call(parent),
            k::LITERAL_TYPE => {
                self.kind(grand_parent) == k::IMPORT_TYPE && self.child(grand_parent, F::Argument) == parent
            }
            _ => false,
        }
    }

    fn class_extended_or_implemented_by(&self, node: Node) -> Option<(Node, bool)> {
        if self.kind(node) != k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            return None;
        }
        let clause = self.parent(node);
        if self.kind(clause) != k::HERITAGE_CLAUSE || !self.is_class_like(self.parent(clause)) {
            return None;
        }
        Some((self.parent(clause), self.tree(clause).node(clause.id).aux as u16 == k::IMPLEMENTS_KEYWORD))
    }

    pub(crate) fn get_type_of_node(&mut self, node: Node) -> TypeId {
        let error = self.intrinsics.error;
        if self.kind(node) == k::SOURCE_FILE && !self.is_external_module(node.file) {
            return error;
        }
        if self.node_flags(node) & node_flags::IN_WITH_STATEMENT != 0 {
            return error;
        }
        let class = self.class_extended_or_implemented_by(node);
        let class_type = match class {
            Some((declaration, _)) => {
                let symbol = self.get_symbol_of_declaration(declaration);
                self.get_declared_type_of_class_or_interface(symbol)
            }
            None => 0,
        };
        if u::is_part_of_type_node(self.tree(node), node.id) {
            let t = self.get_type_from_type_node(node);
            return if class_type != 0 {
                let this = self.object(class_type).this_type;
                self.get_type_with_this_argument(t, this, false)
            } else {
                t
            };
        }
        if u::is_expression_node(self.tree(node), node.id) {
            let expression = if self.is_right_side_of_qualified_name_or_property_access(node) { self.parent(node) } else { node };
            let t = self.get_type_of_expression(expression);
            return self.get_regular_type_of_literal_type(t);
        }
        if class_type != 0 && class.is_some_and(|(_, implements)| !implements) {
            let base = self.get_base_types(class_type).first().copied();
            return match base {
                Some(base) => {
                    let this = self.object(class_type).this_type;
                    self.get_type_with_this_argument(base, this, false)
                }
                None => error,
            };
        }
        if self.is_type_declaration(node) {
            let symbol = self.get_symbol_of_declaration(node);
            return self.get_declared_type_of_symbol(symbol);
        }
        let parent = self.parent(node);
        if self.kind(node) == k::IDENTIFIER && parent.is_some() && self.is_type_declaration(parent) && self.name_of_declaration(parent) == node {
            let symbol = self.get_symbol_at_location(node);
            return if symbol != 0 { self.get_declared_type_of_symbol(symbol) } else { error };
        }
        if self.kind(node) == k::BINDING_ELEMENT {
            let t = self.get_type_for_variable_like_declaration(node, true, 0);
            return t.unwrap_or(error);
        }
        if u::is_declaration(self.tree(node), node.id) {
            let symbol = self.get_symbol_of_declaration(node);
            return if symbol != 0 { self.get_type_of_symbol(symbol) } else { error };
        }
        if self.is_declaration_name_or_import_property_name(node) {
            let symbol = self.get_symbol_at_location(node);
            return if symbol != 0 { self.get_type_of_symbol(symbol) } else { error };
        }
        if u::is_binding_pattern(self.tree(node), node.id) {
            let t = self.get_type_for_variable_like_declaration(parent, true, 0);
            return t.unwrap_or(error);
        }
        if self.left_side_of_import_equals_or_export_assignment(node).is_some() {
            let symbol = self.get_symbol_at_location(node);
            if symbol != 0 {
                let declared = self.get_declared_type_of_symbol(symbol);
                return if !self.is_error_type(declared) { declared } else { self.get_type_of_symbol(symbol) };
            }
        }
        if self.kind(parent) == k::META_PROPERTY && self.tree(parent).node(parent.id).aux as u16 == self.kind(node) {
            return self.check_meta_property(parent);
        }
        if self.kind(node) == k::IMPORT_ATTRIBUTES {
            self.unported("type of import attributes");
        }
        error
    }

    /// `getTypeOfSymbolAtLocation`.
    pub(crate) fn get_type_of_symbol_at_location(&mut self, symbol: SymbolId, mut location: Node) -> TypeId {
        let symbol = self.get_export_symbol_of_value_symbol_if_exported(symbol);
        if matches!(self.kind(location), k::IDENTIFIER | k::PRIVATE_IDENTIFIER) {
            if self.is_right_side_of_qualified_name_or_property_access(location) {
                location = self.parent(location);
            }
            if u::is_expression_node(self.tree(location), location.id)
                && (self.assignment_target(location).is_none() || self.access_kind(location) != 0)
            {
                let t = if self.access_kind(location) != 0 && self.kind(location) == k::PROPERTY_ACCESS_EXPRESSION {
                    self.check_property_access_expression(location, 0, true)
                } else {
                    self.get_type_of_expression(location)
                };
                let t = self.remove_optional_type_marker(t);
                let found = self.node_links(location).resolved_symbol.unwrap_or(0);
                if found != 0 && self.get_export_symbol_of_value_symbol_if_exported(found) == symbol {
                    return t;
                }
            }
        }
        if self.is_declaration_name_node(location) {
            let parent = self.parent(location);
            if self.kind(parent) == k::SET_ACCESSOR && self.get_effective_set_accessor_type_annotation_node(parent).is_some() {
                let accessor = self.node_symbol(parent);
                return self.get_write_type_of_accessors(accessor);
            }
        }
        let access = self.parent(location);
        let right_of_access = match self.kind(access) {
            k::PROPERTY_ACCESS_EXPRESSION => self.name(access) == location,
            k::ELEMENT_ACCESS_EXPRESSION => self.child(access, F::ArgumentExpression) == location,
            _ => false,
        };
        if right_of_access && self.access_kind(access) != 0 {
            self.get_write_type_of_symbol(symbol)
        } else {
            self.get_non_missing_type_of_symbol(symbol)
        }
    }

    /// `pos:symbol:flags:type:type-at-symbol` for every name-like node of a checked file, for the
    /// conformance suite.
    pub fn describe_locations(&mut self, file: usize) -> Vec<String> {
        self.semantic_diagnostics(file);
        let mut out = Vec::new();
        let root = self.source_file_node(file as u32);
        self.describe_location_tree(root, &mut out);
        out
    }

    fn describe_location_tree(&mut self, node: Node, out: &mut Vec<String>) {
        if matches!(
            self.kind(node),
            k::IDENTIFIER
                | k::PRIVATE_IDENTIFIER
                | k::THIS_KEYWORD
                | k::SUPER_KEYWORD
                | k::STRING_LITERAL
                | k::NUMERIC_LITERAL
                | k::PROPERTY_ACCESS_EXPRESSION
                | k::CONSTRUCTOR
                | k::THIS_TYPE
        ) {
            let symbol = self.get_symbol_at_location(node);
            let t = self.get_type_of_node(node);
            let mut line = format!("{}:", self.pos(node));
            if symbol != 0 {
                let name = self.symbol_to_string(symbol);
                line.push_str(&format!("{}:{}:", String::from_utf16_lossy(&name), self.symbol(symbol).flags));
            }
            line.push_str(&String::from_utf16_lossy(&self.type_to_string(t)));
            if symbol != 0 && self.symbol(symbol).flags & sf::VALUE != 0 {
                let at = self.get_type_of_symbol_at_location(symbol, node);
                line.push(':');
                line.push_str(&String::from_utf16_lossy(&self.type_to_string(at)));
            }
            out.push(line);
        }
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |id| {
            children.push(Node { file: node.file, id });
            false
        });
        for child in children {
            self.describe_location_tree(child, out);
        }
    }
}
