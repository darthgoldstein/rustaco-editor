//! The type of a symbol: variables and properties, functions and classes, accessors, aliases.

use rustaco_ts_syntax::ast::bits;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use rustaco_ts_binder::FlowId;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf,
};

/// `TypeSystemPropertyName`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resolving {
    Type,
    ResolvedBaseConstructorType,
    DeclaredType,
    ResolvedReturnType,
    ImmediateBaseConstraint,
    ResolvedTypeArguments,
    ResolvedBaseTypes,
    WriteType,
    ParameterInitializerContainsUndefined,
}

/// What a type resolution is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Symbol(SymbolId),
    Type(TypeId),
    Signature(SignatureId),
    Node(Node),
}

impl<'p> Checker<'p> {
    pub(crate) fn push_type_resolution(&mut self, target: Target, property: Resolving) -> bool {
        let start = self.find_resolution_cycle_start_index(target, property);
        if let Some(start) = start {
            for i in start..self.resolution_results.len() {
                self.resolution_results[i] = false;
            }
            return false;
        }
        self.resolution_targets.push((target, property));
        self.resolution_results.push(true);
        true
    }

    pub(crate) fn find_resolution_cycle_start_index(&mut self, target: Target, property: Resolving) -> Option<usize> {
        for i in (self.resolution_start..self.resolution_targets.len()).rev() {
            let (t, p) = self.resolution_targets[i];
            if self.resolution_target_has_property(t, p) {
                return None;
            }
            if t == target && p == property {
                return Some(i);
            }
        }
        None
    }

    fn resolution_target_has_property(&mut self, target: Target, property: Resolving) -> bool {
        match (property, target) {
            (Resolving::Type, Target::Symbol(s)) => self.links(s).type_.is_some(),
            (Resolving::DeclaredType, Target::Symbol(s)) => self.links(s).declared_type.is_some(),
            (Resolving::WriteType, Target::Symbol(s)) => self.links(s).write_type.is_some(),
            (Resolving::ResolvedBaseConstructorType, Target::Type(t)) => self.object(t).resolved_base_constructor_type != 0,
            (Resolving::ResolvedReturnType, Target::Signature(s)) => self.signatures[s as usize].resolved_return_type.is_some(),
            (Resolving::ImmediateBaseConstraint, Target::Type(t)) => self.ty(t).immediate_base_constraint != 0,
            (Resolving::ResolvedTypeArguments, Target::Type(t)) => self.object(t).resolved_type_arguments.is_some(),
            (Resolving::ResolvedBaseTypes, Target::Type(t)) => self.object(t).base_types_resolved,
            (Resolving::ParameterInitializerContainsUndefined, Target::Node(n)) => {
                self.node_links(n).parameter_initializer_contains_undefined.is_some()
            }
            _ => unreachable!("resolution target and property disagree"),
        }
    }

    pub(crate) fn pop_type_resolution(&mut self) -> bool {
        self.resolution_targets.pop();
        self.resolution_results.pop().expect("a resolution in progress")
    }

    pub(crate) fn get_check_flags(&self, s: SymbolId) -> u32 {
        let symbol = self.symbol(s);
        if symbol.flags & sf::TRANSIENT != 0 {
            symbol.check_flags
        } else {
            0
        }
    }

    pub(crate) fn get_type_of_symbol(&mut self, symbol: SymbolId) -> TypeId {
        let check = self.get_check_flags(symbol);
        if check & cf::DEFERRED_TYPE != 0 {
            return self.get_type_of_symbol_with_deferred_type(symbol);
        }
        if check & cf::INSTANTIATED != 0 {
            return self.get_type_of_instantiated_symbol(symbol);
        }
        if check & cf::MAPPED != 0 {
            return self.get_type_of_mapped_symbol(symbol);
        }
        if check & cf::REVERSE_MAPPED != 0 {
            return self.get_type_of_reverse_mapped_symbol(symbol);
        }
        let flags = self.symbol(symbol).flags;
        if flags & (sf::VARIABLE | sf::PROPERTY) != 0 {
            return self.get_type_of_variable_or_parameter_or_property(symbol);
        }
        if flags & (sf::FUNCTION | sf::METHOD | sf::CLASS | sf::ENUM | sf::VALUE_MODULE) != 0 {
            return self.get_type_of_func_class_enum_module(symbol);
        }
        if flags & sf::ENUM_MEMBER != 0 {
            return self.get_type_of_enum_member(symbol);
        }
        if flags & sf::ACCESSOR != 0 {
            return self.get_type_of_accessors(symbol);
        }
        if flags & sf::ALIAS != 0 {
            return self.get_type_of_alias(symbol);
        }
        self.intrinsics.error
    }

    fn get_type_of_variable_or_parameter_or_property(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let t = self.get_type_of_variable_or_parameter_or_property_worker(symbol);
        if self.links(symbol).type_.is_none() && !self.is_parameter_of_context_sensitive_signature(symbol) {
            self.links_mut(symbol).type_ = Some(t);
        }
        t
    }

    fn get_type_of_variable_or_parameter_or_property_worker(&mut self, symbol: SymbolId) -> TypeId {
        let flags = self.symbol(symbol).flags;
        if flags & sf::PROTOTYPE != 0 {
            return self.get_type_of_prototype_property(symbol);
        }
        if symbol == self.require_symbol {
            return self.intrinsics.any;
        }
        if flags & sf::MODULE_EXPORTS != 0 && self.symbol(symbol).value_declaration.is_some() {
            self.unported("module exports symbol");
        }
        let declaration = self.symbol(symbol).value_declaration;
        let kind = self.kind(declaration);
        if matches!(kind, k::GET_ACCESSOR | k::SET_ACCESSOR)
            || kind == k::PROPERTY_DECLARATION && self.has_modifier(declaration, mf::ACCESSOR)
        {
            return self.get_type_of_accessors(symbol);
        }
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::Type) {
            if flags & sf::VALUE_MODULE != 0 && flags & sf::ASSIGNMENT == 0 {
                return self.get_type_of_func_class_enum_module(symbol);
            }
            return self.report_circularity_error(symbol);
        }
        let t = match kind {
            k::EXPORT_ASSIGNMENT => {
                let annotation = self.try_get_type_from_effective_type_node(declaration);
                let t = match annotation {
                    Some(t) => t,
                    None => {
                        let expression = self.expression(declaration);
                        self.check_expression_cached(expression, 0)
                    }
                };
                self.widen_type_for_variable_like_declaration(Some(t), declaration, false)
            }
            k::BINARY_EXPRESSION => self.get_widened_type_for_assignment_declaration(symbol, 0),
            k::CALL_EXPRESSION if self.is_in_js_file(declaration) => self.get_widened_type_for_assignment_declaration(symbol, 0),
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION
                if self.is_in_js_file(declaration) && self.kind(self.parent(declaration)) == k::BINARY_EXPRESSION =>
            {
                self.get_widened_type_for_assignment_declaration(symbol, 0)
            }
            k::PROPERTY_ACCESS_EXPRESSION
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::IDENTIFIER
            | k::STRING_LITERAL
            | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::NUMERIC_LITERAL
            | k::CLASS_DECLARATION
            | k::FUNCTION_DECLARATION
            | k::METHOD_SIGNATURE
            | k::SOURCE_FILE => self.type_of_name_like_declaration(symbol, declaration),
            k::METHOD_DECLARATION if !u::is_object_literal_method(self.tree(declaration), declaration.id) => {
                self.type_of_name_like_declaration(symbol, declaration)
            }
            k::PROPERTY_ASSIGNMENT => match self.try_get_type_from_effective_type_node(declaration) {
                Some(t) => t,
                None => self.check_property_assignment(declaration, 0),
            },
            k::JSX_ATTRIBUTE => match self.try_get_type_from_effective_type_node(declaration) {
                Some(t) => t,
                None => self.check_jsx_attribute(declaration, 0),
            },
            k::SHORTHAND_PROPERTY_ASSIGNMENT => match self.try_get_type_from_effective_type_node(declaration) {
                Some(t) => t,
                None => {
                    let name = self.name(declaration);
                    self.check_expression_for_mutable_location(name, 0, false)
                }
            },
            k::METHOD_DECLARATION => match self.try_get_type_from_effective_type_node(declaration) {
                Some(t) => t,
                None => self.check_object_literal_method(declaration, 0),
            },
            k::PARAMETER
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::VARIABLE_DECLARATION
            | k::BINDING_ELEMENT
            | k::JS_DOC_PROPERTY_TAG
            | k::JS_DOC_PARAMETER_TAG => self.get_widened_type_for_variable_like_declaration(declaration, true),
            k::ENUM_DECLARATION => self.get_type_of_func_class_enum_module(symbol),
            k::ENUM_MEMBER => self.get_type_of_enum_member(symbol),
            _ => panic!("unhandled declaration kind {kind}"),
        };
        if !self.pop_type_resolution() {
            if flags & sf::VALUE_MODULE != 0 && flags & sf::ASSIGNMENT == 0 {
                return self.get_type_of_func_class_enum_module(symbol);
            }
            return self.report_circularity_error(symbol);
        }
        t
    }

    fn type_of_name_like_declaration(&mut self, symbol: SymbolId, declaration: Node) -> TypeId {
        if self.symbol(symbol).flags & (sf::FUNCTION | sf::METHOD | sf::CLASS | sf::ENUM | sf::VALUE_MODULE) != 0 {
            return self.get_type_of_func_class_enum_module(symbol);
        }
        if self.kind(self.parent(declaration)) == k::BINARY_EXPRESSION {
            self.get_widened_type_for_assignment_declaration(symbol, 0)
        } else {
            self.try_get_type_from_effective_type_node(declaration).unwrap_or(self.intrinsics.any)
        }
    }

    pub(crate) fn report_circularity_error(&mut self, symbol: SymbolId) -> TypeId {
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_some() {
            if self.get_effective_type_annotation_node(declaration).is_some() {
                let name = self.symbol_to_string(symbol);
                self.error(declaration, d::_0_is_referenced_directly_or_indirectly_in_its_own_type_annotation, &[&name]);
                return self.intrinsics.error;
            }
            if self.program.options.no_implicit_any()
                && (self.kind(declaration) != k::PARAMETER || self.initializer(declaration).is_some())
            {
                let name = self.symbol_to_string(symbol);
                self.error(
                    declaration,
                    d::_0_implicitly_has_type_any_because_it_does_not_have_a_type_annotation_and_is_referenced_directly_or_indirectly_in_its_own_initializer,
                    &[&name],
                );
            }
        } else if self.symbol(symbol).flags & sf::ALIAS != 0 {
            let node = self.get_declaration_of_alias_symbol(symbol);
            if node.is_some() {
                let name = self.symbol_to_string(symbol);
                self.error(node, d::Circular_definition_of_import_alias_0, &[&name]);
            }
        }
        self.intrinsics.any
    }

    pub(crate) fn get_effective_type_annotation_node(&self, node: Node) -> Node {
        let annotation = self.type_node(node);
        if annotation.is_some() {
            return annotation;
        }
        if self.is_in_js_file(node) {
            let tag = u::js_doc_type_tag(self.tree(node), node.id);
            if tag != 0 {
                let expression = self.child(self.at(node, tag), F::TypeExpression);
                return self.type_node(expression);
            }
        }
        Node::NONE
    }

    pub(crate) fn try_get_type_from_effective_type_node(&mut self, node: Node) -> Option<TypeId> {
        let type_node = self.get_effective_type_annotation_node(node);
        if type_node.is_some() {
            Some(self.get_type_from_type_node(type_node))
        } else {
            None
        }
    }

    pub(crate) fn get_widened_type_for_variable_like_declaration(&mut self, declaration: Node, report_errors: bool) -> TypeId {
        let t = self.get_type_for_variable_like_declaration(declaration, true, 0);
        self.widen_type_for_variable_like_declaration(t, declaration, report_errors)
    }

    pub(crate) fn widen_type_for_variable_like_declaration(
        &mut self,
        t: Option<TypeId>,
        declaration: Node,
        report_errors: bool,
    ) -> TypeId {
        if let Some(mut t) = t {
            if self.flags(t) & tf::ES_SYMBOL != 0 && self.is_global_symbol_constructor(self.parent(declaration)) {
                t = self.get_es_symbol_like_type_for_node(declaration);
            }
            if report_errors {
                self.report_errors_from_widening(declaration, t);
            }
            if self.flags(t) & tf::UNIQUE_ES_SYMBOL != 0
                && (self.kind(declaration) == k::BINDING_ELEMENT || self.try_get_type_from_effective_type_node(declaration).is_none())
                && self.ty(t).symbol != self.get_symbol_of_declaration(declaration)
            {
                t = self.intrinsics.es_symbol;
            }
            return self.get_widened_type(t);
        }
        let t = if self.kind(declaration) == k::PARAMETER && self.child(declaration, F::DotDotDotToken).is_some() {
            self.any_array_type
        } else {
            self.intrinsics.any
        };
        if report_errors && !self.declaration_belongs_to_private_ambient_member(declaration) {
            self.report_implicit_any(declaration, t, None);
        }
        t
    }

    pub(crate) fn declaration_belongs_to_private_ambient_member(&self, declaration: Node) -> bool {
        let root = self.at(declaration, u::root_declaration(self.tree(declaration), declaration.id));
        let member = if self.kind(root) == k::PARAMETER { self.parent(root) } else { root };
        self.is_private_within_ambient(member)
    }

    pub(crate) fn is_private_within_ambient(&self, node: Node) -> bool {
        (self.has_modifier(node, mf::PRIVATE) || self.is_private_identifier_class_element_declaration(node))
            && self.node_flags(node) & rustaco_ts_syntax::ast::flags::AMBIENT != 0
    }

    pub(crate) fn is_private_identifier_class_element_declaration(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR
        ) && self.kind(self.name(node)) == k::PRIVATE_IDENTIFIER
    }

    fn is_parameter_of_context_sensitive_signature(&mut self, symbol: SymbolId) -> bool {
        let mut declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() {
            return false;
        }
        if self.kind(declaration) == k::BINDING_ELEMENT {
            declaration = self.walk_up_binding_elements_and_patterns(declaration);
        }
        if self.kind(declaration) == k::PARAMETER {
            return self.is_context_sensitive_function_or_object_literal_method(self.parent(declaration));
        }
        false
    }

    pub(crate) fn walk_up_binding_elements_and_patterns(&self, node: Node) -> Node {
        let mut node = self.parent(node);
        while self.kind(self.parent(node)) == k::BINDING_ELEMENT {
            node = self.parent(self.parent(node));
        }
        self.parent(node)
    }

    fn get_type_of_prototype_property(&mut self, prototype: SymbolId) -> TypeId {
        let parent = self.get_parent_of_symbol(prototype);
        let class_type = self.get_declared_type_of_symbol(parent);
        match self.object(class_type).type_parameters.clone() {
            Some(parameters) => {
                let any = self.intrinsics.any;
                let args: List<TypeId> = parameters.iter().map(|_| any).collect::<Vec<_>>().into();
                self.create_type_reference(class_type, Some(args))
            }
            None => class_type,
        }
    }

    pub(crate) fn get_type_of_accessors(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::Type) {
            return self.intrinsics.error;
        }
        let getter = self.get_declaration_of_kind(symbol, k::GET_ACCESSOR);
        let setter = self.get_declaration_of_kind(symbol, k::SET_ACCESSOR);
        let mut accessor = self.get_declaration_of_kind(symbol, k::PROPERTY_DECLARATION);
        if accessor.is_some() && !self.has_modifier(accessor, mf::ACCESSOR) {
            accessor = Node::NONE;
        }
        let mut t = None;
        if getter.is_some() && self.is_in_js_file(getter) {
            t = self.get_type_for_declaration_from_js_doc_comment(getter);
        }
        if t.is_none() {
            t = self.get_annotated_accessor_type(getter);
        }
        if t.is_none() {
            t = self.get_annotated_accessor_type(setter);
        }
        if t.is_none() {
            t = self.get_annotated_accessor_type(accessor);
        }
        if t.is_none() && getter.is_some() && self.body(getter).is_some() {
            t = Some(self.get_return_type_from_body(getter, 0));
        }
        if t.is_none() && accessor.is_some() {
            t = Some(self.get_widened_type_for_variable_like_declaration(accessor, true));
        }
        let t = match t {
            Some(t) => t,
            None => {
                let no_implicit_any = self.program.options.no_implicit_any();
                let name = self.symbol_to_string(symbol);
                if setter.is_some() && !self.is_private_within_ambient(setter) {
                    self.error_or_suggestion(
                        no_implicit_any,
                        setter,
                        d::Property_0_implicitly_has_type_any_because_its_set_accessor_lacks_a_parameter_type_annotation,
                        &[&name],
                    );
                } else if getter.is_some() && !self.is_private_within_ambient(getter) {
                    self.error_or_suggestion(
                        no_implicit_any,
                        getter,
                        d::Property_0_implicitly_has_type_any_because_its_get_accessor_lacks_a_return_type_annotation,
                        &[&name],
                    );
                } else if accessor.is_some() && !self.is_private_within_ambient(accessor) {
                    let any: Vec<u16> = "any".encode_utf16().collect();
                    self.error_or_suggestion(no_implicit_any, accessor, d::Member_0_implicitly_has_an_1_type, &[&name, &any]);
                }
                self.intrinsics.any
            }
        };
        let t = if !self.pop_type_resolution() {
            let name = self.symbol_to_string(symbol);
            if self.get_annotated_accessor_type_node(getter).is_some() {
                self.error(getter, d::_0_is_referenced_directly_or_indirectly_in_its_own_type_annotation, &[&name]);
            } else if self.get_annotated_accessor_type_node(setter).is_some() {
                self.error(setter, d::_0_is_referenced_directly_or_indirectly_in_its_own_type_annotation, &[&name]);
            } else if self.get_annotated_accessor_type_node(accessor).is_some() {
                self.error(setter, d::_0_is_referenced_directly_or_indirectly_in_its_own_type_annotation, &[&name]);
            } else if getter.is_some() && self.program.options.no_implicit_any() {
                self.error(
                    getter,
                    d::_0_implicitly_has_return_type_any_because_it_does_not_have_a_return_type_annotation_and_is_referenced_directly_or_indirectly_in_one_of_its_return_expressions,
                    &[&name],
                );
            }
            self.intrinsics.any
        } else {
            t
        };
        *self.links_mut(symbol).type_.get_or_insert(t)
    }

    pub(crate) fn get_annotated_accessor_type_node(&mut self, accessor: Node) -> Node {
        if accessor.is_none() {
            return Node::NONE;
        }
        match self.kind(accessor) {
            k::GET_ACCESSOR => self.get_effective_return_type_node(accessor),
            k::SET_ACCESSOR => self.get_effective_set_accessor_type_annotation_node(accessor),
            k::PROPERTY_DECLARATION => self.get_effective_type_annotation_node(accessor),
            _ => Node::NONE,
        }
    }

    pub(crate) fn get_annotated_accessor_type(&mut self, accessor: Node) -> Option<TypeId> {
        let node = self.get_annotated_accessor_type_node(accessor);
        if node.is_some() {
            Some(self.get_type_from_type_node(node))
        } else {
            None
        }
    }

    pub(crate) fn get_declaration_of_kind(&self, symbol: SymbolId, kind: u16) -> Node {
        self.symbol(symbol).declarations.iter().copied().find(|&n| self.kind(n) == kind).unwrap_or(Node::NONE)
    }

    pub(crate) fn get_type_of_func_class_enum_module(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let value = self.symbol(symbol).value_declaration;
        let expando = if value.is_some() { self.get_symbol_of_expando(value) } else { 0 };
        let merged = if expando != 0 { self.merge_js_symbols(symbol, expando) } else { symbol };
        let t = self.get_type_of_func_class_enum_module_worker(merged);
        self.links_mut(merged).type_ = Some(t);
        self.links_mut(symbol).type_ = Some(t);
        t
    }

    /// The symbol of a function with the properties assigned to the variable it initializes.
    fn merge_js_symbols(&mut self, target: SymbolId, source: SymbolId) -> SymbolId {
        let inferred = if self.symbol(target).flags & sf::TRANSIENT != 0 { target } else { self.clone_symbol(target) };
        if self.symbol(inferred).exports == 0 {
            let table = self.create_symbol_table();
            self.sym(inferred).exports = table;
        }
        if self.symbol(inferred).members == 0 {
            let table = self.create_symbol_table();
            self.sym(inferred).members = table;
        }
        let class = self.symbol(source).flags & sf::CLASS;
        self.sym(inferred).flags |= class;
        let (exports, members) = (self.symbol(source).exports, self.symbol(source).members);
        if exports != 0 && self.table_len(exports) > 0 {
            let into = self.symbol(inferred).exports;
            self.merge_symbol_table(into, exports, false, 0);
        }
        if members != 0 && self.table_len(members) > 0 {
            let into = self.symbol(inferred).members;
            self.merge_symbol_table(into, members, false, 0);
        }
        inferred
    }

    fn get_type_of_func_class_enum_module_worker(&mut self, symbol: SymbolId) -> TypeId {
        let declaration = self.symbol(symbol).value_declaration;
        let flags = self.symbol(symbol).flags;
        if flags & sf::MODULE != 0 && self.is_shorthand_ambient_module_symbol(symbol) {
            return self.intrinsics.any;
        } else if declaration.is_some()
            && (self.kind(declaration) == k::BINARY_EXPRESSION
                || u::is_access_expression(self.tree(declaration), declaration.id)
                    && self.kind(self.parent(declaration)) == k::BINARY_EXPRESSION)
        {
            return self.get_widened_type_for_assignment_declaration(symbol, 0);
        } else if flags & sf::VALUE_MODULE != 0
            && declaration.is_some()
            && self.kind(declaration) == k::SOURCE_FILE
            && self.is_common_js_module(declaration.file)
        {
            self.unported("type of a CommonJS module");
        }
        let t = self.create_object_type(of::ANONYMOUS, symbol);
        if flags & sf::CLASS != 0 {
            let base_variable = self.get_base_type_variable_of_class(symbol);
            if base_variable != 0 {
                self.get_intersection_type(&[t, base_variable])
            } else {
                t
            }
        } else if self.program.options.strict_null_checks() && flags & sf::OPTIONAL != 0 {
            self.get_optional_type(t, true)
        } else {
            t
        }
    }

    fn is_shorthand_ambient_module_symbol(&self, symbol: SymbolId) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        declaration.is_some() && self.kind(declaration) == k::MODULE_DECLARATION && self.body(declaration).is_none()
    }

    pub(crate) fn get_type_of_enum_member(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let t = self.get_declared_type_of_enum_member(symbol);
        self.links_mut(symbol).type_ = Some(t);
        t
    }

    pub(crate) fn get_type_of_alias(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::Type) {
            return self.intrinsics.error;
        }
        let target = self.resolve_alias(symbol);
        let alias = self.get_declaration_of_alias_symbol(symbol);
        let export = if alias.is_some() { self.get_target_of_alias_declaration(alias, true) } else { 0 };
        let mut declared = None;
        if export != 0 {
            for declaration in self.symbol(export).declarations.clone() {
                if self.kind(declaration) == k::EXPORT_ASSIGNMENT {
                    declared = self.try_get_type_from_effective_type_node(declaration);
                    if declared.is_some() {
                        break;
                    }
                }
            }
        }
        if self.links(symbol).type_.is_none() {
            let t = match declared {
                Some(t) => t,
                None if self.get_symbol_flags(target) & sf::VALUE != 0 => self.get_type_of_symbol(target),
                None => self.intrinsics.error,
            };
            if self.links(symbol).type_.is_none() {
                self.links_mut(symbol).type_ = Some(t);
            }
        }
        if !self.pop_type_resolution() {
            self.report_circularity_error(if export != 0 { export } else { symbol });
            if self.links(symbol).type_.is_none() {
                let error = self.intrinsics.error;
                self.links_mut(symbol).type_ = Some(error);
            }
        }
        self.links(symbol).type_.expect("the type of the alias")
    }

    fn get_type_of_instantiated_symbol(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let (target, mapper) = (self.links(symbol).target, self.links(symbol).mapper);
        let t = self.get_type_of_symbol(target);
        let t = self.instantiate_type(t, mapper);
        self.links_mut(symbol).type_ = Some(t);
        t
    }

    fn get_type_of_symbol_with_deferred_type(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let parent = self.links(symbol).deferral_parent.expect("deferral parent");
        let constituents = self.links(symbol).deferral_constituents.clone().expect("deferral constituents");
        let t = if self.flags(parent) & tf::UNION != 0 {
            self.get_union_type(&constituents)
        } else {
            self.get_intersection_type(&constituents)
        };
        self.links_mut(symbol).type_ = Some(t);
        t
    }


    fn get_type_of_reverse_mapped_symbol(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).type_ {
            return t;
        }
        let links = self.links(symbol);
        let (property, mapped, constraint) = (links.property_type, links.mapped_type, links.constraint_type);
        let t = match (property, constraint) {
            (Some(property), Some(constraint)) => {
                self.infer_reverse_mapped_type(property, mapped, constraint).unwrap_or(self.intrinsics.unknown)
            }
            _ => self.intrinsics.unknown,
        };
        self.links_mut(symbol).type_ = Some(t);
        t
    }

    pub(crate) fn get_non_missing_type_of_symbol(&mut self, symbol: SymbolId) -> TypeId {
        let t = self.get_type_of_symbol(symbol);
        let optional = self.symbol(symbol).flags & sf::OPTIONAL != 0;
        self.remove_missing_type(t, optional)
    }

    pub(crate) fn is_readonly_bits(&self, n: Node) -> bool {
        self.tree(n).node(n.id).bits & bits::TYPE_ONLY != 0
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn get_type_for_variable_like_declaration(
        &mut self,
        declaration: Node,
        include_optionality: bool,
        check_mode: u32,
    ) -> Option<TypeId> {
        let kind = self.kind(declaration);
        if kind == k::VARIABLE_DECLARATION {
            let statement = self.parent(self.parent(declaration));
            if self.kind(statement) == k::FOR_IN_STATEMENT {
                let expression = self.expression(statement);
                let expression_type = self.check_expression(expression, check_mode);
                let non_null = self.get_non_nullable_type_if_needed(expression_type);
                let index_type = self.get_index_type(non_null);
                return Some(if self.flags(index_type) & (tf::TYPE_PARAMETER | tf::INDEX) != 0 {
                    self.get_extract_string_type(index_type)
                } else {
                    self.intrinsics.string
                });
            }
            if self.kind(statement) == k::FOR_OF_STATEMENT {
                let t = self.check_right_hand_side_of_for_of(statement);
                return Some(if t == 0 { self.intrinsics.any } else { t });
            }
        }
        if matches!(self.kind(self.parent(declaration)), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            return self.get_type_for_binding_element(declaration);
        }
        let is_property = kind == k::PROPERTY_DECLARATION && !self.has_modifier(declaration, mf::ACCESSOR)
            || kind == k::PROPERTY_SIGNATURE
            || kind == k::JS_DOC_PROPERTY_TAG;
        let is_optional = include_optionality && self.is_optional_declaration(declaration);
        let declared = self.try_get_type_from_effective_type_node(declaration);
        if self.is_catch_clause_variable(declaration) {
            return Some(match declared {
                Some(t) if self.flags(t) & tf::ANY != 0 || t == self.intrinsics.unknown => t,
                Some(_) => self.intrinsics.error,
                None if self.program.options.use_unknown_in_catch_variables() => self.intrinsics.unknown,
                None => self.intrinsics.any,
            });
        }
        if let Some(declared) = declared {
            return Some(self.add_optionality(declared, is_property, is_optional));
        }
        let name = self.name(declaration);
        let is_pattern = name.is_some() && matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN);
        if (self.program.options.no_implicit_any() || self.is_in_js_file(declaration))
            && kind == k::VARIABLE_DECLARATION
            && !is_pattern
            && u::combined_modifier_flags(self.tree(declaration), declaration.id) & mf::EXPORT == 0
            && self.node_flags(declaration) & rustaco_ts_syntax::ast::flags::AMBIENT == 0
        {
            let initializer = self.initializer(declaration);
            if self.combined_node_flags(declaration) & 6 == 0 && (initializer.is_none() || self.is_null_or_undefined(initializer)) {
                return Some(self.intrinsics.auto);
            }
            if initializer.is_some() && self.is_empty_array_literal(initializer) {
                return Some(self.auto_array_type);
            }
        }
        if kind == k::PARAMETER {
            if self.node_symbol(declaration) == 0 {
                return None;
            }
            let function = self.parent(declaration);
            if self.kind(function) == k::SET_ACCESSOR && self.has_bindable_name(function) {
                let symbol = self.get_symbol_of_declaration(function);
                let getter = self.get_declaration_of_kind(symbol, k::GET_ACCESSOR);
                if getter.is_some() {
                    let signature = self.get_signature_from_declaration(getter);
                    let this_symbol = self.get_annotated_accessor_this_parameter(function);
                    if this_symbol != 0 && declaration == self.symbol(this_symbol).value_declaration {
                        let this = self.signatures[signature as usize].this_parameter;
                        return Some(self.get_type_of_symbol(this));
                    }
                    return Some(self.get_return_type_of_signature(signature));
                }
            }
            if self.is_in_js_file(declaration) {
                self.unported("JSDoc parameter types");
            }
            let symbol = self.node_symbol(declaration);
            let symbol_name = self.symbol(symbol).name;
            let contextual = if self.atom_text(symbol_name) == "this" {
                self.get_contextual_this_parameter_type(function)
            } else {
                self.get_contextually_typed_parameter_type(declaration)
            };
            if let Some(t) = contextual {
                return Some(self.add_optionality(t, false, is_optional));
            }
        }
        if self.has_only_expression_initializer(declaration) && self.initializer(declaration).is_some() {
            if self.is_in_js_file(declaration) && kind != k::PARAMETER {
                self.unported("JavaScript container types");
            }
            let initializer_type = self.check_declaration_initializer(declaration, check_mode, None);
            let t = self.widen_type_inferred_from_initializer(declaration, initializer_type);
            return Some(self.add_optionality(t, is_property, is_optional));
        }
        if kind == k::PROPERTY_DECLARATION && (self.program.options.no_implicit_any() || self.is_in_js_file(declaration)) {
            let symbol = self.node_symbol(declaration);
            let class = self.parent(declaration);
            let t = if !self.has_modifier(declaration, mf::STATIC) {
                let constructor = self.find_constructor_declaration(class);
                if constructor.is_some() {
                    self.get_flow_type_in_constructor(symbol, constructor)
                } else if self.modifier_flags(declaration) & mf::AMBIENT != 0 {
                    self.get_type_of_property_in_base_class(symbol)
                } else {
                    None
                }
            } else {
                let has_static_block =
                    self.members_of(class).iter().any(|&m| self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION);
                if has_static_block {
                    self.get_flow_type_in_static_blocks(symbol, class)
                } else if self.modifier_flags(declaration) & mf::AMBIENT != 0 {
                    self.get_type_of_property_in_base_class(symbol)
                } else {
                    None
                }
            };
            return t.map(|t| self.add_optionality(t, true, is_optional));
        }
        if kind == k::JSX_ATTRIBUTE {
            return Some(self.intrinsics.true_);
        }
        if is_pattern {
            return Some(self.get_type_from_binding_pattern(name, false, true));
        }
        None
    }

    pub(crate) fn add_optionality(&mut self, t: TypeId, is_property: bool, is_optional: bool) -> TypeId {
        if self.strict_null_checks() && is_optional {
            self.get_optional_type(t, is_property)
        } else {
            t
        }
    }

    pub(crate) fn is_optional_declaration(&mut self, declaration: Node) -> bool {
        match self.kind(declaration) {
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => self.child(declaration, F::QuestionToken).is_some(),
            k::PARAMETER => {
                self.child(declaration, F::QuestionToken).is_some()
                    || self.is_in_js_file(declaration) && self.is_js_doc_optional_parameter(declaration)
            }
            k::JS_DOC_PROPERTY_TAG | k::JS_DOC_PARAMETER_TAG => self.is_js_doc_optional_property_like_tag(declaration),
            _ => false,
        }
    }

    pub(crate) fn is_catch_clause_variable(&self, declaration: Node) -> bool {
        let root = self.at(declaration, u::root_declaration(self.tree(declaration), declaration.id));
        self.kind(root) == k::VARIABLE_DECLARATION && self.kind(self.parent(root)) == k::CATCH_CLAUSE
    }

    fn is_null_or_undefined(&mut self, node: Node) -> bool {
        let expression = self.skip_parentheses(node);
        self.kind(expression) == k::NULL_KEYWORD
            || self.kind(expression) == k::IDENTIFIER && self.get_resolved_symbol(expression) == self.undefined_symbol
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn get_write_type_of_symbol(&mut self, symbol: SymbolId) -> TypeId {
        let check = self.get_check_flags(symbol);
        let flags = self.symbol(symbol).flags;
        if check & cf::SYNTHETIC_PROPERTY != 0 {
            if check & cf::DEFERRED_TYPE != 0 {
                self.unported("write types of deferred synthetic properties");
            }
            return match self.links(symbol).write_type {
                Some(t) => t,
                None => self.get_type_of_symbol(symbol),
            };
        }
        if flags & sf::PROPERTY != 0 {
            let t = self.get_type_of_symbol(symbol);
            return self.remove_missing_type(t, flags & sf::OPTIONAL != 0);
        }
        if flags & sf::ACCESSOR != 0 {
            if check & cf::INSTANTIATED != 0 {
                if let Some(t) = self.links(symbol).write_type {
                    return t;
                }
                let (target, mapper) = (self.links(symbol).target, self.links(symbol).mapper);
                let target_type = self.get_write_type_of_symbol(target);
                let t = self.instantiate_type(target_type, mapper);
                self.links_mut(symbol).write_type = Some(t);
                return t;
            }
            return self.get_write_type_of_accessors(symbol);
        }
        self.get_type_of_symbol(symbol)
    }

    pub(crate) fn get_write_type_of_accessors(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).write_type {
            return t;
        }
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::WriteType) {
            return self.intrinsics.error;
        }
        let mut setter = self.get_declaration_of_kind(symbol, k::SET_ACCESSOR);
        if setter.is_none() {
            let property = self.get_declaration_of_kind(symbol, k::PROPERTY_DECLARATION);
            if property.is_some() && self.has_modifier(property, crate::generated::flags::modifier_flags::ACCESSOR) {
                setter = property;
            }
        }
        let mut write = if setter.is_some() { self.get_annotated_accessor_type(setter) } else { None };
        if !self.pop_type_resolution() {
            if setter.is_some() && self.get_annotated_accessor_type_node(setter).is_some() {
                let name = self.symbol_to_string(symbol);
                self.error(setter, rustaco_ts_syntax::diagnostics::_0_is_referenced_directly_or_indirectly_in_its_own_type_annotation, &[&name]);
            }
            write = Some(self.intrinsics.any);
        }
        let result = match self.links(symbol).write_type {
            Some(t) => t,
            None => match write {
                Some(t) => t,
                None => self.get_type_of_accessors(symbol),
            },
        };
        self.links_mut(symbol).write_type = Some(result);
        result
    }

    pub(crate) fn get_flow_type_of_property(&mut self, reference: Node, property: SymbolId) -> TypeId {
        let flow = self.flow_node_of(reference);
        self.get_flow_type_of_property_at(reference, property, reference.file, flow)
    }

    fn get_flow_type_of_property_at(&mut self, reference: Node, property: SymbolId, file: u32, flow: FlowId) -> TypeId {
        let mut initial = None;
        let declaration = if property != 0 { self.symbol(property).value_declaration } else { Node::NONE };
        if declaration.is_some() && (!self.is_auto_typed_property(property) || self.modifier_flags(declaration) & mf::AMBIENT != 0) {
            initial = self.get_type_of_property_in_base_class(property);
        }
        let initial = initial.unwrap_or(self.intrinsics.undefined);
        let auto = self.intrinsics.auto;
        self.get_flow_type_of_reference_at(reference, auto, initial, Node::NONE, file, flow)
    }

    /// What the assignments to `this.name` before the end of `container` leave in the property.
    fn assigned_property_type_at_end(&mut self, property: SymbolId, container: Node) -> Option<TypeId> {
        let declaration = self.symbol(property).value_declaration;
        let key = (declaration.id, container.id);
        let Some(&reference) = self.program.files[declaration.file as usize].synthetic_references.get(&key) else {
            self.unported("flow type of this property declaration");
        };
        let reference = self.at(declaration, reference);
        let flow = self.bound(container).node(container.id).return_flow_node;
        let flow_type = self.get_flow_type_of_property_at(reference, property, container.file, flow);
        if self.program.options.no_implicit_any() && (flow_type == self.intrinsics.auto || flow_type == self.auto_array_type) {
            let name = self.symbol_to_string(property);
            let text = self.type_to_string(flow_type);
            self.error(declaration, d::Member_0_implicitly_has_an_1_type, &[&name, &text]);
        }
        Some(flow_type)
    }

    pub(crate) fn get_flow_type_in_constructor(&mut self, property: SymbolId, constructor: Node) -> Option<TypeId> {
        let flow_type = self.assigned_property_type_at_end(property, constructor)?;
        if self.every_type(flow_type, |c, t| c.flags(t) & tf::NULLABLE != 0) {
            return None;
        }
        Some(self.convert_auto_to_any(flow_type))
    }

    pub(crate) fn get_flow_type_in_static_blocks(&mut self, property: SymbolId, class: Node) -> Option<TypeId> {
        for member in self.members_of(class) {
            if self.kind(member) != k::CLASS_STATIC_BLOCK_DECLARATION {
                continue;
            }
            let Some(flow_type) = self.assigned_property_type_at_end(property, member) else {
                continue;
            };
            if !self.every_type(flow_type, |c, t| c.flags(t) & tf::NULLABLE != 0) {
                return Some(self.convert_auto_to_any(flow_type));
            }
        }
        None
    }
}

