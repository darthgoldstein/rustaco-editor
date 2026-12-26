//! Name resolution: `createNameResolver` of `utilities.ts`, and `resolveEntityName`.

use rustaco_ts_syntax::ast::{bits, flags, Atom};
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf};

const AMBIENT_FLAGS: u32 = flags::AMBIENT;

/// How a failed or suspicious lookup is reported.
#[derive(Clone, Copy)]
pub(crate) struct Lookup {
    pub meaning: u32,
    pub message: Option<Message>,
    pub is_use: bool,
    pub exclude_globals: bool,
}

impl<'p> Checker<'p> {
    /// `resolveName`.
    pub(crate) fn resolve_name(
        &mut self,
        location: Node,
        name: Atom,
        meaning: u32,
        message: Option<Message>,
        is_use: bool,
        exclude_globals: bool,
    ) -> SymbolId {
        let original_location = location;
        let mut location = location;
        let mut result: SymbolId = 0;
        let mut last_location = Node::NONE;
        let mut last_self_reference = Node::NONE;
        let mut property_with_invalid_initializer = Node::NONE;
        let mut associated_declaration = Node::NONE;
        let mut within_deferred_context = false;
        let name_is = |c: &Checker, node: Node| c.text(node) == name;
        'outer: while location.is_some() {
            if name == self.names.const_ && self.is_const_assertion(location) {
                return 0;
            }
            if matches!(self.kind(location), k::MODULE_DECLARATION | k::ENUM_DECLARATION)
                && last_location.is_some()
                && self.name(location) == last_location
            {
                last_location = location;
                location = self.parent(location);
            }
            if u::can_have_locals(self.kind(location)) && self.node_locals(location) != 0 && !self.is_global_source_file(location) {
                result = self.lookup_name(self.node_locals(location), name, meaning);
                if result != 0 {
                    let mut use_result = true;
                    let flags = self.symbol(result).flags;
                    if self.is_function_like(location) && last_location.is_some() && last_location != self.body(location) {
                        let ll_synthetic = self.node_flags(last_location) & 16 != 0;
                        if meaning & flags & sf::TYPE != 0 && self.kind(last_location) != k::JS_DOC {
                            use_result = if flags & sf::TYPE_PARAMETER != 0 {
                                ll_synthetic
                                    || last_location == self.type_node(location)
                                    || matches!(
                                        self.kind(last_location),
                                        k::PARAMETER | k::JS_DOC_PARAMETER_TAG | k::JS_DOC_RETURN_TAG | k::TYPE_PARAMETER
                                    )
                            } else {
                                false
                            };
                        }
                        if meaning & flags & sf::VARIABLE != 0 {
                            if self.use_outer_variable_scope_in_parameter(result, location, last_location) {
                                use_result = false;
                            } else if flags & sf::FUNCTION_SCOPED_VARIABLE != 0 {
                                use_result = self.kind(last_location) == k::PARAMETER
                                    || ll_synthetic
                                    || last_location == self.type_node(location)
                                        && {
                                            let vd = self.symbol(result).value_declaration;
                                            self.find_ancestor(vd, |c, n| c.kind(n) == k::PARAMETER).is_some()
                                        };
                            }
                        }
                    } else if self.kind(location) == k::CONDITIONAL_TYPE {
                        use_result = last_location == self.child(location, F::TrueType);
                    }
                    if use_result {
                        break 'outer;
                    }
                    result = 0;
                }
            }
            within_deferred_context = within_deferred_context || self.is_deferred_context(location, last_location);
            let kind = self.kind(location);
            'switch: {
                match kind {
                    k::SOURCE_FILE | k::MODULE_DECLARATION => {
                        if kind == k::SOURCE_FILE && !self.is_external_or_common_js_module(location.file) {
                            break 'switch;
                        }
                        let symbol = self.get_symbol_of_declaration(location);
                        let module_exports = if symbol != 0 && self.symbol(symbol).exports != 0 {
                            self.symbol(symbol).exports
                        } else {
                            self.empty_symbols
                        };
                        if kind == k::SOURCE_FILE
                            || kind == k::MODULE_DECLARATION
                                && self.node_flags(location) & AMBIENT_FLAGS != 0
                                && !self.is_global_scope_augmentation(location)
                        {
                            result = self.table_get(module_exports, self.names.default);
                            if result != 0 {
                                let local = self.get_local_symbol_for_export_default(result);
                                if local != 0 && self.symbol(result).flags & meaning != 0 && self.symbol(local).name == name {
                                    break 'outer;
                                }
                                result = 0;
                            }
                            let module_export = self.table_get(module_exports, name);
                            if module_export != 0
                                && self.symbol(module_export).flags == sf::ALIAS
                                && self.symbol(module_export).declarations.iter().any(|&n| {
                                    matches!(self.kind(n), k::EXPORT_SPECIFIER | k::NAMESPACE_EXPORT)
                                })
                            {
                                break 'switch;
                            }
                        }
                        if name != self.names.default {
                            result = self.lookup_name(module_exports, name, meaning & sf::MODULE_MEMBER);
                            if result != 0 {
                                if kind == k::SOURCE_FILE
                                    && self.is_common_js_module(location.file)
                                    && !self.symbol(result).declarations.iter().any(|&n| u::is_js_doc_type_alias(self.tree(n), n.id))
                                {
                                    result = 0;
                                } else {
                                    break 'outer;
                                }
                            }
                        }
                    }
                    k::ENUM_DECLARATION => {
                        let symbol = self.get_symbol_of_declaration(location);
                        let exports = if symbol != 0 { self.symbol(symbol).exports } else { 0 };
                        let table = if exports != 0 { exports } else { self.empty_symbols };
                        result = self.lookup_name(table, name, meaning & sf::ENUM_MEMBER);
                        if result != 0 {
                            if message.is_some()
                                && self.program.options.isolated_modules()
                                && self.node_flags(location) & AMBIENT_FLAGS == 0
                                && location.file != self.symbol(result).value_declaration.file
                            {
                                let flag_name = if self.program.options.verbatim_module_syntax {
                                    "verbatimModuleSyntax"
                                } else {
                                    "isolatedModules"
                                };
                                let flag_name: Vec<u16> = flag_name.encode_utf16().collect();
                                let text = self.atoms.get(name).to_vec();
                                let mut qualified = self.atoms.get(self.symbol(symbol).name).to_vec();
                                qualified.push(u16::from(b'.'));
                                qualified.extend_from_slice(&text);
                                self.error(
                                    original_location,
                                    d::Cannot_access_0_from_another_file_without_qualification_when_1_is_enabled_Use_2_instead,
                                    &[&text, &flag_name, &qualified],
                                );
                            }
                            break 'outer;
                        }
                    }
                    k::PROPERTY_DECLARATION => {
                        if !u::is_static(self.tree(location), location.id) {
                            let ctor = self.find_constructor_declaration(self.parent(location));
                            if ctor.is_some() && self.node_locals(ctor) != 0 {
                                if self.lookup_name(self.node_locals(ctor), name, meaning & sf::VALUE) != 0 {
                                    property_with_invalid_initializer = location;
                                }
                            }
                        }
                    }
                    k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION => {
                        let symbol = self.get_symbol_of_declaration(location);
                        let members = self.symbol(symbol).members;
                        let members = if members != 0 { members } else { self.empty_symbols };
                        result = self.lookup_name(members, name, meaning & sf::TYPE);
                        if result != 0 {
                            if !self.is_type_parameter_symbol_declared_in_container(result, location) {
                                result = 0;
                                break 'switch;
                            }
                            if last_location.is_some() && u::is_static(self.tree(last_location), last_location.id) {
                                if message.is_some() {
                                    self.error(original_location, d::Static_members_cannot_reference_class_type_parameters, &[]);
                                }
                                return 0;
                            }
                            break 'outer;
                        }
                        if kind == k::CLASS_EXPRESSION && meaning & sf::CLASS != 0 {
                            let class_name = self.name(location);
                            if class_name.is_some() && name_is(self, class_name) {
                                result = self.node_symbol(location);
                                break 'outer;
                            }
                        }
                    }
                    k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                        let clause = self.parent(location);
                        if last_location == self.expression(location) && self.tree(clause).node(clause.id).aux == u32::from(k::EXTENDS_KEYWORD) {
                            let container = self.parent(clause);
                            if self.is_class_like(container) {
                                let symbol = self.get_symbol_of_declaration(container);
                                let members = self.symbol(symbol).members;
                                result = self.lookup_name(members, name, meaning & sf::TYPE);
                                if result != 0 {
                                    if message.is_some() {
                                        self.error(original_location, d::Base_class_expressions_cannot_reference_class_type_parameters, &[]);
                                    }
                                    return 0;
                                }
                            }
                        }
                    }
                    k::COMPUTED_PROPERTY_NAME => {
                        let grandparent = self.parent(self.parent(location));
                        if self.is_class_like(grandparent) || self.kind(grandparent) == k::INTERFACE_DECLARATION {
                            let symbol = self.get_symbol_of_declaration(grandparent);
                            let members = self.symbol(symbol).members;
                            result = self.lookup_name(members, name, meaning & sf::TYPE);
                            if result != 0 {
                                if message.is_some() {
                                    self.error(
                                        original_location,
                                        d::A_computed_property_name_cannot_reference_a_type_parameter_from_its_containing_type,
                                        &[],
                                    );
                                }
                                return 0;
                            }
                        }
                    }
                    k::ARROW_FUNCTION if self.program.options.emit_script_target() >= 2 => {}
                    k::ARROW_FUNCTION
                    | k::METHOD_DECLARATION
                    | k::CONSTRUCTOR
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
                    | k::FUNCTION_DECLARATION => {
                        if meaning & sf::VARIABLE != 0 && name == self.names.arguments {
                            result = self.arguments_symbol;
                            break 'outer;
                        }
                    }
                    k::FUNCTION_EXPRESSION => {
                        if meaning & sf::VARIABLE != 0 && name == self.names.arguments {
                            result = self.arguments_symbol;
                            break 'outer;
                        }
                        if meaning & sf::FUNCTION != 0 {
                            let function_name = self.name(location);
                            if function_name.is_some() && name_is(self, function_name) {
                                result = self.node_symbol(location);
                                break 'outer;
                            }
                        }
                    }
                    k::DECORATOR => {
                        let parent = self.parent(location);
                        if parent.is_some() && self.kind(parent) == k::PARAMETER {
                            location = parent;
                        }
                        let parent = self.parent(location);
                        if parent.is_some() && (u::is_class_element_kind(self.kind(parent)) || self.kind(parent) == k::CLASS_DECLARATION) {
                            location = parent;
                        }
                    }
                    k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG | k::JS_DOC_IMPORT_TAG => {
                        let root = self.get_js_doc_root(location);
                        if root.is_some() {
                            location = self.parent(root);
                        }
                    }
                    k::PARAMETER => {
                        if last_location.is_some()
                            && (last_location == self.initializer(location)
                                || last_location == self.name(location) && u::is_binding_pattern(self.tree(last_location), last_location.id))
                            && associated_declaration.is_none()
                        {
                            associated_declaration = location;
                        }
                    }
                    k::BINDING_ELEMENT => {
                        if last_location.is_some()
                            && (last_location == self.initializer(location)
                                || last_location == self.name(location) && u::is_binding_pattern(self.tree(last_location), last_location.id))
                            && u::is_part_of_parameter_declaration(self.tree(location), location.id)
                            && associated_declaration.is_none()
                        {
                            associated_declaration = location;
                        }
                    }
                    k::INFER_TYPE => {
                        if meaning & sf::TYPE_PARAMETER != 0 {
                            let type_parameter = self.child(location, F::TypeParameter);
                            let parameter_name = self.name(type_parameter);
                            if parameter_name.is_some() && name_is(self, parameter_name) {
                                result = self.node_symbol(type_parameter);
                                break 'outer;
                            }
                        }
                    }
                    k::EXPORT_SPECIFIER => {
                        if last_location.is_some()
                            && last_location == self.child(location, F::PropertyName)
                            && self.child(self.parent(self.parent(location)), F::ModuleSpecifier).is_some()
                        {
                            location = self.parent(self.parent(self.parent(location)));
                        }
                    }
                    _ => {}
                }
            }
            if self.is_self_reference_location(location, last_location) {
                last_self_reference = location;
            }
            last_location = location;
            location = match self.kind(location) {
                k::JS_DOC_TEMPLATE_TAG => {
                    let container = self.at(location, u::effective_container_for_js_doc_template_tag(self.tree(location), location.id));
                    if container.is_some() {
                        container
                    } else {
                        self.parent(location)
                    }
                }
                k::JS_DOC_PARAMETER_TAG | k::JS_DOC_RETURN_TAG => {
                    let host = self.at(location, u::host_signature_from_js_doc(self.tree(location), location.id));
                    if host.is_some() {
                        host
                    } else {
                        self.parent(location)
                    }
                }
                _ => self.parent(location),
            };
        }
        if is_use && result != 0 && (last_self_reference.is_none() || result != self.node_symbol(last_self_reference)) {
            self.links_mut(result).referenced |= meaning;
        }
        if result == 0 {
            if last_location.is_some()
                && self.kind(last_location) == k::SOURCE_FILE
                && self.is_common_js_module(last_location.file)
                && name == self.names.exports
                && meaning & self.symbol(self.node_symbol(last_location)).flags != 0
            {
                return self.node_symbol(last_location);
            }
            if !exclude_globals {
                result = self.lookup_name(self.globals, name, meaning);
            }
        }
        if result == 0 && original_location.is_some() && self.is_in_js_file(original_location) {
            let parent = self.parent(original_location);
            if parent.is_some() && self.is_require_call(parent, false) {
                return self.require_symbol;
            }
        }
        if let Some(message) = message {
            if !self.suggesting
                && property_with_invalid_initializer.is_some()
                && self.check_and_report_error_for_invalid_initializer(original_location, name, property_with_invalid_initializer, result)
            {
                return 0;
            }
            if result == 0 {
                self.on_failed_to_resolve_symbol(original_location, name, meaning, message);
            } else {
                self.on_successfully_resolved_symbol(
                    original_location,
                    result,
                    meaning,
                    last_location,
                    associated_declaration,
                    within_deferred_context,
                );
            }
        }
        result
    }

    pub(crate) fn is_global_source_file(&self, n: Node) -> bool {
        self.kind(n) == k::SOURCE_FILE && !self.is_external_or_common_js_module(n.file)
    }

    pub(crate) fn is_const_assertion(&self, n: Node) -> bool {
        match self.kind(n) {
            k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION => self.is_const_type_reference(self.type_node(n)),
            _ => u::is_js_doc_type_assertion(self.tree(n), n.id) && {
                let tag = u::js_doc_type_tag(self.tree(n), n.id);
                tag != 0 && {
                    let tag = self.at(n, tag);
                    let expression = self.child(tag, F::TypeExpression);
                    self.is_const_type_reference(self.type_node(expression))
                }
            },
        }
    }

    pub(crate) fn is_const_type_reference(&self, n: Node) -> bool {
        self.kind(n) == k::TYPE_REFERENCE && {
            let name = self.child(n, F::TypeName);
            self.kind(name) == k::IDENTIFIER && self.text(name) == self.names.const_ && !self.has_list(n, F::TypeArguments)
        }
    }

    pub(crate) fn get_local_symbol_for_export_default(&mut self, symbol: SymbolId) -> SymbolId {
        let declarations = self.symbol(symbol).declarations.clone();
        let Some(&first) = declarations.first() else { return 0 };
        if !self.has_modifier(first, mf::DEFAULT) {
            return 0;
        }
        declarations.iter().map(|&n| self.node_local_symbol(n)).find(|&s| s != 0).unwrap_or(0)
    }

    pub(crate) fn find_constructor_declaration(&self, class: Node) -> Node {
        for member in self.members_of(class) {
            if self.kind(member) == k::CONSTRUCTOR && self.body(member).is_some() {
                return member;
            }
        }
        Node::NONE
    }

    pub(crate) fn is_type_parameter_symbol_declared_in_container(&mut self, symbol: SymbolId, container: Node) -> bool {
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::TYPE_PARAMETER {
                let parent = self.parent(declaration);
                let parent = if self.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
                    self.at(parent, u::js_doc_host(self.tree(parent), parent.id))
                } else {
                    self.parent(declaration)
                };
                if parent == container {
                    let tag = self.parent(declaration);
                    return !(self.kind(tag) == k::JS_DOC_TEMPLATE_TAG && {
                        let doc = self.parent(tag);
                        self.elements(doc, F::Tags).iter().any(|&t| u::is_js_doc_type_alias(self.tree(t), t.id))
                    });
                }
            }
        }
        false
    }

    fn get_js_doc_root(&self, node: Node) -> Node {
        self.find_ancestor(node, |c, n| c.kind(n) == k::JS_DOC)
    }

    fn use_outer_variable_scope_in_parameter(&mut self, result: SymbolId, location: Node, last_location: Node) -> bool {
        let body = self.body(location);
        let value_declaration = self.symbol(result).value_declaration;
        if self.kind(last_location) == k::PARAMETER
            && body.is_some()
            && value_declaration.is_some()
            && value_declaration.file == body.file
            && self.pos(value_declaration) >= self.pos(body)
            && self.end(value_declaration) <= self.end(body)
            && self.program.options.emit_script_target() >= 2
        {
            let requires = self
                .parameters_of(location)
                .iter()
                .any(|&p| self.requires_scope_change(self.name(p)) || {
                    let initializer = self.initializer(p);
                    initializer.is_some() && self.requires_scope_change(initializer)
                });
            return !requires;
        }
        false
    }

    fn requires_scope_change(&self, node: Node) -> bool {
        let target = self.program.options.emit_script_target();
        match self.kind(node) {
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::CONSTRUCTOR => false,
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_ASSIGNMENT => {
                self.requires_scope_change(self.name(node))
            }
            k::PROPERTY_DECLARATION => {
                if u::is_static(self.tree(node), node.id) {
                    !self.program.options.emit_standard_class_fields()
                } else {
                    self.requires_scope_change(self.name(node))
                }
            }
            _ => {
                if u::is_nullish_coalesce(self.tree(node), node.id) || u::is_optional_chain(self.tree(node), node.id) {
                    return target < 7;
                }
                if self.kind(node) == k::BINDING_ELEMENT
                    && self.child(node, F::DotDotDotToken).is_some()
                    && self.kind(self.parent(node)) == k::OBJECT_BINDING_PATTERN
                {
                    return target < 4;
                }
                if self.is_type_node_kind(node) {
                    return false;
                }
                let mut found = false;
                let tree = self.tree(node);
                let mut children = Vec::new();
                tree.for_each_child(node.id, &mut |c| {
                    children.push(c);
                    false
                });
                for c in children {
                    if self.requires_scope_change(self.at(node, c)) {
                        found = true;
                        break;
                    }
                }
                found
            }
        }
    }

    fn is_deferred_context(&self, location: Node, last_location: Node) -> bool {
        let kind = self.kind(location);
        if kind != k::ARROW_FUNCTION && kind != k::FUNCTION_EXPRESSION {
            return kind == k::TYPE_QUERY
                || (u::is_function_like_declaration_kind(kind)
                    || kind == k::PROPERTY_DECLARATION && !u::is_static(self.tree(location), location.id))
                    && (last_location.is_none() || last_location != self.name(location));
        }
        if last_location.is_some() && last_location == self.name(location) {
            return false;
        }
        if self.child(location, F::AsteriskToken).is_some() || self.has_modifier(location, mf::ASYNC) {
            return true;
        }
        u::immediately_invoked_function_expression(self.tree(location), location.id) == 0
    }

    fn is_self_reference_location(&self, node: Node, last_location: Node) -> bool {
        match self.kind(node) {
            k::PARAMETER => last_location.is_some() && last_location == self.name(node),
            k::FUNCTION_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::ENUM_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::MODULE_DECLARATION => true,
            _ => false,
        }
    }

    /// `isRequireCall`.
    pub(crate) fn is_require_call(&self, n: Node, require_string_literal: bool) -> bool {
        if self.kind(n) != k::CALL_EXPRESSION {
            return false;
        }
        let expression = self.expression(n);
        if self.kind(expression) != k::IDENTIFIER || self.atoms.get(self.text(expression)) != "require".encode_utf16().collect::<Vec<_>>() {
            return false;
        }
        let arguments = self.elements(n, F::Arguments);
        arguments.len() == 1 && (!require_string_literal || u::is_string_literal_like(self.tree(n), arguments[0].id))
    }

    fn check_and_report_error_for_invalid_initializer(&mut self, _location: Node, _name: Atom, _property: Node, _result: SymbolId) -> bool {
        self.unported("checkAndReportErrorForInvalidInitializer")
    }

    fn on_successfully_resolved_symbol(
        &mut self,
        location: Node,
        result: SymbolId,
        meaning: u32,
        _last_location: Node,
        associated_declaration: Node,
        within_deferred_context: bool,
    ) {
        if location.is_none() {
            return;
        }
        if meaning & sf::BLOCK_SCOPED_VARIABLE != 0
            || (meaning & (sf::CLASS | sf::ENUM) != 0 && meaning & sf::VALUE == sf::VALUE)
        {
            let export_or_local = self.get_export_symbol_of_value_symbol_if_exported(result);
            if self.symbol(export_or_local).flags & (sf::BLOCK_SCOPED_VARIABLE | sf::CLASS | sf::ENUM) != 0 {
                self.check_resolved_block_scoped_variable(export_or_local, location);
            }
        }
        if meaning & sf::VALUE == sf::VALUE && self.node_flags(location) & flags::JSDOC == 0 {
            let merged = self.get_merged_symbol(result);
            let declarations = self.symbol(merged).declarations.clone();
            if !declarations.is_empty()
                && declarations.iter().all(|&n| {
                    self.kind(n) == k::NAMESPACE_EXPORT_DECLARATION
                        || self.kind(n) == k::SOURCE_FILE && self.node_symbol(n) != 0 && self.symbol(self.node_symbol(n)).global_exports != 0
                })
                && !self.program.options.allow_umd_global_access
            {
                let name = self.atoms.get(self.symbol(result).name).to_vec();
                self.error(location, d::_0_refers_to_a_UMD_global_but_the_current_file_is_a_module_Consider_adding_an_import_instead, &[&name]);
            }
        }
        if associated_declaration.is_some() && !within_deferred_context && meaning & sf::VALUE == sf::VALUE {
            let late = self.get_late_bound_symbol(result);
            let candidate = self.get_merged_symbol(late);
            let root = u::root_declaration(self.tree(associated_declaration), associated_declaration.id);
            let root = self.at(associated_declaration, root);
            let name = self.name(associated_declaration);
            if candidate == self.get_symbol_of_declaration(associated_declaration) {
                let text = self.atoms.get(self.text(name)).to_vec();
                self.error(location, d::Parameter_0_cannot_reference_itself, &[&text]);
            } else {
                let vd = self.symbol(candidate).value_declaration;
                if vd.is_some() && vd.file == associated_declaration.file && self.pos(vd) > self.pos(associated_declaration) {
                    let locals = self.node_locals(self.parent(root));
                    if locals != 0 && self.get_symbol(locals, self.symbol(candidate).name, meaning) == candidate {
                        let parameter = self.atoms.get(self.text(name)).to_vec();
                        let target = self.atoms.get(self.symbol(candidate).name).to_vec();
                        self.error(location, d::Parameter_0_cannot_reference_identifier_1_declared_after_it, &[&parameter, &target]);
                    }
                }
            }
        }
        if meaning & sf::VALUE != 0
            && self.symbol(result).flags & sf::ALIAS != 0
            && self.symbol(result).flags & sf::VALUE == 0
            && !self.is_valid_type_only_alias_use_site(location)
        {
            let type_only = self.get_type_only_alias_declaration(result, sf::VALUE);
            if type_only.is_some() {
                let kind = self.kind(type_only);
                let message = if matches!(kind, k::EXPORT_SPECIFIER | k::EXPORT_DECLARATION | k::NAMESPACE_EXPORT) {
                    d::_0_cannot_be_used_as_a_value_because_it_was_exported_using_export_type
                } else {
                    d::_0_cannot_be_used_as_a_value_because_it_was_imported_using_import_type
                };
                let name = self.atoms.get(self.symbol(result).name).to_vec();
                let index = self.error(location, message, &[&name]);
                self.add_type_only_declaration_related_info(index, type_only, &name);
            }
        }
        if self.program.options.isolated_modules {
            self.unported("isolatedModules export checks");
        }
        let _ = bits::TYPE_ONLY;
    }

    fn add_type_only_declaration_related_info(&mut self, index: usize, declaration: Node, name: &[u16]) {
        let exported = matches!(self.kind(declaration), k::EXPORT_SPECIFIER | k::EXPORT_DECLARATION | k::NAMESPACE_EXPORT);
        let message = if exported { d::_0_was_exported_here } else { d::_0_was_imported_here };
        let related = self.diagnostic_for_node(declaration, message, &[name]);
        self.diagnostics[index].related.push(related);
    }

    fn is_valid_type_only_alias_use_site(&mut self, location: Node) -> bool {
        let flags = self.node_flags(location);
        flags & (node_flags::AMBIENT | node_flags::JSDOC) != 0
            || self.is_part_of_type_query(location)
            || self.is_identifier_in_non_emitting_heritage_clause(location)
            || self.is_part_of_possibly_valid_computed_property_name(location)
            || !(u::is_expression_node(self.tree(location), location.id) || self.is_shorthand_property_name_use_site(location))
    }

    fn is_identifier_in_non_emitting_heritage_clause(&self, node: Node) -> bool {
        if self.kind(node) != k::IDENTIFIER {
            return false;
        }
        let mut current = self.parent(node);
        while current.is_some() {
            match self.kind(current) {
                k::HERITAGE_CLAUSE => {
                    return self.tree(current).node(current.id).aux as u16 == k::IMPLEMENTS_KEYWORD
                        || self.kind(self.parent(current)) == k::INTERFACE_DECLARATION;
                }
                k::PROPERTY_ACCESS_EXPRESSION | k::EXPRESSION_WITH_TYPE_ARGUMENTS => current = self.parent(current),
                _ => return false,
            }
        }
        false
    }

    fn is_part_of_possibly_valid_computed_property_name(&self, mut node: Node) -> bool {
        while matches!(self.kind(node), k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION) {
            node = self.parent(node);
        }
        if self.kind(node) != k::COMPUTED_PROPERTY_NAME {
            return false;
        }
        let member = self.parent(node);
        self.has_modifier(member, crate::generated::flags::modifier_flags::ABSTRACT)
            || matches!(self.kind(self.parent(member)), k::INTERFACE_DECLARATION | k::TYPE_LITERAL)
    }

    fn is_shorthand_property_name_use_site(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(node) == k::IDENTIFIER && self.kind(parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT && self.name(parent) == node
    }
}
