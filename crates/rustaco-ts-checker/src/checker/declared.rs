//! Declared types of symbols, type parameters, base types and the members of structured types.

use std::rc::Rc;

use rustaco_ts_syntax::ast::{flags, Atom};
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::symbol_types::{Resolving, Target};
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, index_flags, modifier_flags as mf, object_flags as of, signature_flags as sg, symbol_flags as sf,
    type_flags as tf, type_format_flags as tff,
};

impl<'p> Checker<'p> {
    pub(crate) fn get_declared_type_of_symbol(&mut self, symbol: SymbolId) -> TypeId {
        let t = self.try_get_declared_type_of_symbol(symbol);
        if t != 0 {
            t
        } else {
            self.intrinsics.error
        }
    }

    pub(crate) fn try_get_declared_type_of_symbol(&mut self, symbol: SymbolId) -> TypeId {
        let flags = self.symbol(symbol).flags;
        if flags & (sf::CLASS | sf::INTERFACE) != 0 {
            self.get_declared_type_of_class_or_interface(symbol)
        } else if flags & sf::TYPE_ALIAS != 0 {
            self.get_declared_type_of_type_alias(symbol)
        } else if flags & sf::TYPE_PARAMETER != 0 {
            self.get_declared_type_of_type_parameter(symbol)
        } else if flags & sf::ENUM != 0 {
            self.get_declared_type_of_enum(symbol)
        } else if flags & sf::ENUM_MEMBER != 0 {
            self.get_declared_type_of_enum_member(symbol)
        } else if flags & sf::ALIAS != 0 {
            self.get_declared_type_of_alias(symbol)
        } else {
            0
        }
    }

    pub(crate) fn get_declared_type_of_class_or_interface(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        let kind = if self.symbol(symbol).flags & sf::CLASS != 0 { of::CLASS } else { of::INTERFACE };
        let value = self.symbol(symbol).value_declaration;
        if value.is_some() && self.is_in_js_file(value) && self.get_assigned_class_symbol(value) != 0 {
            self.unported("JavaScript class merges");
        }
        let t = self.create_object_type(kind, symbol);
        self.links_mut(symbol).declared_type = Some(t);
        let outer = self.get_outer_type_parameters_of_class_or_interface(symbol);
        let local = self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol);
        if outer.is_some() || local.is_some() || kind == of::CLASS || !self.is_thisless_interface(symbol) {
            self.ty_mut(t).object_flags |= of::REFERENCE;
            let mut parameters: Vec<TypeId> = Vec::new();
            parameters.extend(outer.iter().flat_map(|l| l.iter().copied()));
            parameters.extend(local.iter().flat_map(|l| l.iter().copied()));
            let type_parameters: Option<List<TypeId>> =
                if outer.is_none() && local.is_none() { None } else { Some(parameters.into()) };
            let id = Self::type_list_id(type_parameters.as_deref().unwrap_or(&[]));
            let this_type = self.create_type_parameter(symbol);
            let p = self.type_parameter_mut(this_type);
            p.is_this_type = true;
            p.constraint = t;
            let o = self.object_mut(t);
            o.type_parameters = type_parameters.clone();
            o.outer_type_parameters = outer;
            o.local_type_parameters = local;
            o.instantiations = Some(std::iter::once((id, t)).collect());
            o.target = t;
            o.resolved_type_arguments = Some(type_parameters.unwrap_or_else(empty_list));
            o.this_type = this_type;
        }
        t
    }

    fn get_assigned_class_symbol(&mut self, _node: Node) -> SymbolId {
        0
    }

    pub(crate) fn get_declared_type_of_type_alias(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        if !self.push_type_resolution(Target::Symbol(symbol), Resolving::DeclaredType) {
            return self.intrinsics.error;
        }
        let declaration = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&n| {
                matches!(
                    self.kind(n),
                    k::TYPE_ALIAS_DECLARATION | k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG
                )
            })
            .expect("type alias symbol with no declaration");
        let is_js_doc = self.kind(declaration) != k::TYPE_ALIAS_DECLARATION;
        let type_node = if is_js_doc { self.child(declaration, F::TypeExpression) } else { self.type_node(declaration) };
        let mut t = if type_node.is_some() { self.get_type_from_type_node(type_node) } else { self.intrinsics.error };
        if self.pop_type_resolution() {
            if let Some(parameters) = self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol) {
                let id = Self::type_list_id(&parameters);
                let links = self.links_mut(symbol);
                links.type_parameters = Some(parameters);
                links.instantiations = Some(std::iter::once((id, t)).collect());
            }
            if t == self.intrinsics.intrinsic_marker && self.atoms.get(self.symbol(symbol).name) == utf16("BuiltinIteratorReturn") {
                t = if self.program.options.strict_builtin_iterator_return() { self.intrinsics.undefined } else { self.intrinsics.any };
            }
        } else {
            t = self.intrinsics.error;
            let name = self.symbol_to_string(symbol);
            let node = if self.kind(declaration) == k::JS_DOC_ENUM_TAG {
                let expression = self.child(declaration, F::TypeExpression);
                self.type_node(expression)
            } else {
                let named = self.name(declaration);
                if named.is_some() {
                    named
                } else {
                    declaration
                }
            };
            self.error(node, d::Type_alias_0_circularly_references_itself, &[&name]);
        }
        *self.links_mut(symbol).declared_type.get_or_insert(t)
    }

    pub(crate) fn get_base_type_of_enum_like_type(&mut self, t: TypeId) -> TypeId {
        let symbol = self.ty(t).symbol;
        if self.flags(t) & tf::ENUM_LIKE != 0 && symbol != 0 && self.symbol(symbol).flags & sf::ENUM_MEMBER != 0 {
            let parent = self.get_parent_of_symbol(symbol);
            self.get_declared_type_of_symbol(parent)
        } else {
            t
        }
    }

    pub(crate) fn get_declared_type_of_enum(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        let t = self.compute_declared_type_of_enum(symbol);
        self.links_mut(symbol).declared_type = Some(t);
        t
    }

    pub(crate) fn get_declared_type_of_enum_member(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        let parent = self.get_parent_of_symbol(symbol);
        let enum_type = self.get_declared_type_of_enum(parent);
        *self.links_mut(symbol).declared_type.get_or_insert(enum_type)
    }

    pub(crate) fn get_declared_type_of_type_parameter(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        let t = self.create_type_parameter(symbol);
        self.links_mut(symbol).declared_type = Some(t);
        t
    }

    fn get_declared_type_of_alias(&mut self, symbol: SymbolId) -> TypeId {
        if let Some(t) = self.links(symbol).declared_type {
            return t;
        }
        let target = self.resolve_alias(symbol);
        let t = self.get_declared_type_of_symbol(target);
        self.links_mut(symbol).declared_type = Some(t);
        t
    }

    fn is_thisless_interface(&mut self, symbol: SymbolId) -> bool {
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::INTERFACE_DECLARATION {
                if self.node_flags(declaration) & 256 != 0 {
                    // ContainsThis
                    return false;
                }
                for node in self.get_interface_base_type_nodes(declaration) {
                    let expression = self.expression(node);
                    if u::is_entity_name_expression(self.tree(expression), expression.id) {
                        let base = self.resolve_entity_name(expression, sf::TYPE, true, false, Node::NONE);
                        if base == 0 || self.symbol(base).flags & sf::INTERFACE == 0 {
                            return false;
                        }
                        let declared = self.get_declared_type_of_class_or_interface(base);
                        if self.object(declared).this_type != 0 {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    pub(crate) fn get_heritage_clause(&self, node: Node, token: u16) -> Node {
        self.elements(node, F::HeritageClauses)
            .into_iter()
            .find(|&clause| self.tree(clause).node(clause.id).aux == u32::from(token))
            .unwrap_or(Node::NONE)
    }

    pub(crate) fn get_interface_base_type_nodes(&self, node: Node) -> Vec<Node> {
        let clause = self.get_heritage_clause(node, k::EXTENDS_KEYWORD);
        if clause.is_some() {
            self.elements(clause, F::Types)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn append_type_parameters(&mut self, parameters: &mut Vec<TypeId>, declarations: &[Node]) {
        for &declaration in declarations {
            let symbol = self.get_symbol_of_declaration(declaration);
            let t = self.get_declared_type_of_type_parameter(symbol);
            if !parameters.contains(&t) {
                parameters.push(t);
            }
        }
    }

    /// `getEffectiveTypeParameterDeclarations`.
    pub(crate) fn get_effective_type_parameter_declarations(&mut self, node: Node) -> Vec<Node> {
        if matches!(self.kind(node), k::JS_DOC_SIGNATURE) {
            self.unported("type parameters of a JSDoc signature");
        }
        let declarations = self.elements(node, F::TypeParameters);
        if !declarations.is_empty() {
            return declarations;
        }
        if self.is_in_js_file(node) {
            let tags = u::js_doc_tags(self.tree(node), node.id);
            if tags.iter().any(|&t| self.tree(node).kind(t) == k::JS_DOC_TEMPLATE_TAG) {
                self.unported("@template type parameters");
            }
        }
        Vec::new()
    }

    pub(crate) fn get_outer_type_parameters(&mut self, node: Node, include_this_types: bool) -> Option<List<TypeId>> {
        let mut node = node;
        loop {
            node = self.parent(node);
            if node.is_some() && self.kind(node) == k::BINARY_EXPRESSION && self.is_in_js_file(node) {
                self.unported("outer type parameters of assignment declarations");
            }
            if node.is_none() {
                return None;
            }
            let kind = self.kind(node);
            match kind {
                k::CLASS_DECLARATION
                | k::CLASS_EXPRESSION
                | k::INTERFACE_DECLARATION
                | k::CALL_SIGNATURE
                | k::CONSTRUCT_SIGNATURE
                | k::METHOD_SIGNATURE
                | k::FUNCTION_TYPE
                | k::CONSTRUCTOR_TYPE
                | k::JS_DOC_FUNCTION_TYPE
                | k::FUNCTION_DECLARATION
                | k::METHOD_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::TYPE_ALIAS_DECLARATION
                | k::JS_DOC_TEMPLATE_TAG
                | k::JS_DOC_TYPEDEF_TAG
                | k::JS_DOC_ENUM_TAG
                | k::JS_DOC_CALLBACK_TAG
                | k::MAPPED_TYPE
                | k::CONDITIONAL_TYPE => {
                    let outer = self.get_outer_type_parameters(node, include_this_types);
                    let mut outer: Vec<TypeId> = outer.map(|l| l.to_vec()).unwrap_or_default();
                    if (kind == k::FUNCTION_EXPRESSION || kind == k::ARROW_FUNCTION || u::is_object_literal_method(self.tree(node), node.id))
                        && self.is_context_sensitive(node)
                    {
                        let symbol = self.get_symbol_of_declaration(node);
                        let t = self.get_type_of_symbol(symbol);
                        let signatures = self.get_signatures_of_type(t, false);
                        if let Some(&signature) = signatures.first() {
                            if let Some(parameters) = self.signatures[signature as usize].type_parameters.clone() {
                                outer.extend(parameters.iter().copied());
                                return Some(outer.into());
                            }
                        }
                    }
                    if kind == k::MAPPED_TYPE {
                        let type_parameter = self.child(node, F::TypeParameter);
                        let symbol = self.get_symbol_of_declaration(type_parameter);
                        let t = self.get_declared_type_of_type_parameter(symbol);
                        outer.push(t);
                        return Some(outer.into());
                    } else if kind == k::CONDITIONAL_TYPE {
                        let infer = self.get_infer_type_parameters(node);
                        if outer.is_empty() && infer.is_none() {
                            return None;
                        }
                        outer.extend(infer.iter().flat_map(|i| i.iter().copied()));
                        return Some(outer.into());
                    }
                    let declarations = self.get_effective_type_parameter_declarations(node);
                    self.append_type_parameters(&mut outer, &declarations);
                    let this_type = if include_this_types
                        && matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION)
                    {
                        let symbol = self.get_symbol_of_declaration(node);
                        let declared = self.get_declared_type_of_class_or_interface(symbol);
                        self.object(declared).this_type
                    } else {
                        0
                    };
                    if this_type != 0 {
                        outer.push(this_type);
                    }
                    return if outer.is_empty() { None } else { Some(outer.into()) };
                }
                k::JS_DOC_PARAMETER_TAG | k::JS_DOC => {
                    self.unported("outer type parameters in JSDoc");
                }
                _ => {}
            }
        }
    }

    fn get_outer_type_parameters_of_class_or_interface(&mut self, symbol: SymbolId) -> Option<List<TypeId>> {
        let flags = self.symbol(symbol).flags;
        let declaration = if flags & sf::CLASS != 0 || flags & sf::FUNCTION != 0 {
            self.symbol(symbol).value_declaration
        } else {
            self.symbol(symbol)
                .declarations
                .iter()
                .copied()
                .find(|&n| {
                    if self.kind(n) == k::INTERFACE_DECLARATION {
                        return true;
                    }
                    if self.kind(n) != k::VARIABLE_DECLARATION {
                        return false;
                    }
                    let initializer = self.initializer(n);
                    initializer.is_some() && matches!(self.kind(initializer), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
                })
                .unwrap_or(Node::NONE)
        };
        self.get_outer_type_parameters(declaration, false)
    }

    pub(crate) fn get_local_type_parameters_of_class_or_interface_or_type_alias(&mut self, symbol: SymbolId) -> Option<List<TypeId>> {
        let mut result = Vec::new();
        for node in self.symbol(symbol).declarations.clone() {
            if matches!(
                self.kind(node),
                k::INTERFACE_DECLARATION
                    | k::CLASS_DECLARATION
                    | k::CLASS_EXPRESSION
                    | k::TYPE_ALIAS_DECLARATION
                    | k::JS_DOC_TYPEDEF_TAG
                    | k::JS_DOC_CALLBACK_TAG
                    | k::JS_DOC_ENUM_TAG
            ) || self.is_js_constructor(node)
            {
                let declarations = self.get_effective_type_parameter_declarations(node);
                self.append_type_parameters(&mut result, &declarations);
            }
        }
        if result.is_empty() {
            None
        } else {
            Some(result.into())
        }
    }

    pub(crate) fn is_js_constructor(&mut self, node: Node) -> bool {
        if node.is_none() || !self.is_in_js_file(node) {
            return false;
        }
        if matches!(self.kind(node), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::VARIABLE_DECLARATION) {
            self.unported("JavaScript constructor functions");
        }
        false
    }

    // Base types.

    pub(crate) fn get_class_like_declaration_of_symbol(&self, symbol: SymbolId) -> Node {
        self.symbol(symbol)
            .declarations
            .iter()
            .copied()
            .find(|&n| self.is_class_like(n))
            .unwrap_or(Node::NONE)
    }

    pub(crate) fn get_effective_base_type_node(&mut self, node: Node) -> Node {
        let clause = self.get_heritage_clause(node, k::EXTENDS_KEYWORD);
        if clause.is_some() {
            if self.is_in_js_file(node) {
                self.unported("@augments");
            }
            return self.elements(clause, F::Types).first().copied().unwrap_or(Node::NONE);
        }
        Node::NONE
    }

    pub(crate) fn get_base_type_node_of_class(&mut self, t: TypeId) -> Node {
        let declaration = self.get_class_like_declaration_of_symbol(self.ty(t).symbol);
        if declaration.is_some() {
            self.get_effective_base_type_node(declaration)
        } else {
            Node::NONE
        }
    }

    pub(crate) fn get_base_constructor_type_of_class(&mut self, t: TypeId) -> TypeId {
        let resolved = self.object(t).resolved_base_constructor_type;
        if resolved != 0 {
            return resolved;
        }
        let base_type_node = self.get_base_type_node_of_class(t);
        if base_type_node.is_none() {
            let undefined = self.intrinsics.undefined;
            self.object_mut(t).resolved_base_constructor_type = undefined;
            return undefined;
        }
        if !self.push_type_resolution(Target::Type(t), Resolving::ResolvedBaseConstructorType) {
            return self.intrinsics.error;
        }
        let expression = self.expression(base_type_node);
        let base = self.check_expression(expression, 0);
        if self.flags(base) & (tf::OBJECT | tf::INTERSECTION) != 0 {
            self.resolve_structured_type_members(base);
        }
        if !self.pop_type_resolution() {
            let symbol = self.ty(t).symbol;
            let declaration = self.symbol(symbol).value_declaration;
            let name = self.symbol_to_string(symbol);
            self.error(declaration, d::_0_is_referenced_directly_or_indirectly_in_its_own_base_expression, &[&name]);
            return self.set_base_constructor_type(t, self.intrinsics.error);
        }
        if self.flags(base) & tf::ANY == 0 && base != self.intrinsics.null_widening && !self.is_constructor_type(base) {
            let text = self.type_to_string(base);
            let index = self.error(expression, d::Type_0_is_not_a_constructor_function_type, &[&text]);
            if self.flags(base) & tf::TYPE_PARAMETER != 0 {
                self.unported("constraint hint for a base type parameter");
            }
            let _ = index;
            return self.set_base_constructor_type(t, self.intrinsics.error);
        }
        self.set_base_constructor_type(t, base)
    }

    fn set_base_constructor_type(&mut self, t: TypeId, base: TypeId) -> TypeId {
        let o = self.object_mut(t);
        if o.resolved_base_constructor_type == 0 {
            o.resolved_base_constructor_type = base;
        }
        o.resolved_base_constructor_type
    }

    pub(crate) fn is_constructor_type(&mut self, t: TypeId) -> bool {
        if !self.get_signatures_of_type(t, true).is_empty() {
            return true;
        }
        if self.flags(t) & tf::TYPE_VARIABLE != 0 {
            let constraint = self.get_base_constraint_of_type(t);
            return constraint != 0 && self.is_mixin_constructor_type(constraint);
        }
        false
    }

    pub(crate) fn get_base_types(&mut self, t: TypeId) -> List<TypeId> {
        if !self.object(t).base_types_resolved {
            if self.push_type_resolution(Target::Type(t), Resolving::ResolvedBaseTypes) {
                let symbol = self.ty(t).symbol;
                if self.object_flags(t) & of::TUPLE != 0 {
                    let base = self.get_tuple_base_type(t);
                    self.object_mut(t).resolved_base_types = Some(vec![base].into());
                } else {
                    let flags = self.symbol(symbol).flags;
                    if flags & sf::CLASS != 0 {
                        self.resolve_base_types_of_class(t);
                    }
                    if flags & sf::INTERFACE != 0 {
                        self.resolve_base_types_of_interface(t);
                    }
                }
                if !self.pop_type_resolution() {
                    for declaration in self.symbol(symbol).declarations.clone() {
                        if matches!(self.kind(declaration), k::CLASS_DECLARATION | k::INTERFACE_DECLARATION) {
                            self.report_circular_base_type(declaration, t);
                        }
                    }
                }
            }
            self.object_mut(t).base_types_resolved = true;
        }
        self.object(t).resolved_base_types.clone().unwrap_or_else(empty_list)
    }

    fn report_circular_base_type(&mut self, node: Node, t: TypeId) {
        let text = self.type_to_string_ex(t, Node::NONE, tff::WRITE_ARRAY_AS_GENERIC_TYPE);
        self.error(node, d::Type_0_recursively_references_itself_as_a_base_type, &[&text]);
    }

    fn resolve_base_types_of_class(&mut self, t: TypeId) {
        self.object_mut(t).resolved_base_types = Some(empty_list());
        let constructor = self.get_base_constructor_type_of_class(t);
        let base_constructor_type = self.get_apparent_type(constructor);
        if self.flags(base_constructor_type) & (tf::OBJECT | tf::INTERSECTION | tf::ANY) == 0 {
            return;
        }
        let base_type_node = self.get_base_type_node_of_class(t);
        let symbol = self.ty(base_constructor_type).symbol;
        let original = if symbol != 0 { self.get_declared_type_of_symbol(symbol) } else { 0 };
        let base_type = if symbol != 0
            && self.symbol(symbol).flags & sf::CLASS != 0
            && self.are_all_outer_type_parameters_applied(original)
        {
            self.get_type_from_class_or_interface_reference(base_type_node, symbol)
        } else if self.flags(base_constructor_type) & tf::ANY != 0 {
            base_constructor_type
        } else {
            let type_arguments = self.elements(base_type_node, F::TypeArguments);
            let constructors =
                self.get_instantiated_constructors_for_type_arguments(base_constructor_type, &type_arguments, base_type_node);
            if constructors.is_empty() {
                let expression = self.expression(base_type_node);
                self.error(expression, d::No_base_constructor_has_the_specified_number_of_type_arguments, &[]);
                return;
            }
            self.get_return_type_of_signature(constructors[0])
        };
        if self.is_error_type(base_type) {
            return;
        }
        let reduced = self.get_reduced_type(base_type);
        if !self.is_valid_base_type(reduced) {
            let elaboration = self.elaborate_never_intersection(None, base_type);
            let text = self.type_to_string(reduced);
            let chain = crate::diagnostics::MessageChain::chain(
                elaboration,
                d::Base_constructor_return_type_0_is_not_an_object_type_or_intersection_of_object_types_with_statically_known_members,
                &[&text],
            );
            let expression = self.expression(base_type_node);
            let diagnostic = self.diagnostic_for_node_from_chain(expression, chain);
            self.add_diagnostic(diagnostic);
            return;
        }
        if t == reduced || self.has_base_type(reduced, t) {
            let declaration = self.symbol(self.ty(t).symbol).value_declaration;
            let text = self.type_to_string_ex(t, Node::NONE, tff::WRITE_ARRAY_AS_GENERIC_TYPE);
            self.error(declaration, d::Type_0_recursively_references_itself_as_a_base_type, &[&text]);
            return;
        }
        // Resolved members were computed against no base types: compute them again.
        if self.object(t).resolved.is_some() {
            self.object_mut(t).resolved = None;
        }
        self.object_mut(t).resolved_base_types = Some(vec![reduced].into());
    }

    fn are_all_outer_type_parameters_applied(&mut self, t: TypeId) -> bool {
        match self.object(t).outer_type_parameters.clone() {
            Some(outer) => {
                let last = outer.len() - 1;
                let arguments = self.get_type_arguments(t);
                self.ty(outer[last]).symbol != self.ty(arguments[last]).symbol
            }
            None => true,
        }
    }

    pub(crate) fn is_valid_base_type(&mut self, t: TypeId) -> bool {
        if self.flags(t) & tf::TYPE_PARAMETER != 0 {
            let constraint = self.get_base_constraint_of_type(t);
            if constraint != 0 {
                return self.is_valid_base_type(constraint);
            }
        }
        self.flags(t) & (tf::OBJECT | tf::NON_PRIMITIVE | tf::ANY) != 0 && !self.is_generic_mapped_type(t)
            || self.flags(t) & tf::INTERSECTION != 0 && self.types_of(t).into_iter().all(|t| self.is_valid_base_type(t))
    }

    fn resolve_base_types_of_interface(&mut self, t: TypeId) {
        if self.object(t).resolved_base_types.is_none() {
            self.object_mut(t).resolved_base_types = Some(empty_list());
        }
        let symbol = self.ty(t).symbol;
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::INTERFACE_DECLARATION {
                for node in self.get_interface_base_type_nodes(declaration) {
                    let from = self.get_type_from_type_node(node);
                    let base_type = self.get_reduced_type(from);
                    if !self.is_error_type(base_type) {
                        if self.is_valid_base_type(base_type) {
                            if t != base_type && !self.has_base_type(base_type, t) {
                                let mut bases = self.object(t).resolved_base_types.as_deref().unwrap_or(&[]).to_vec();
                                bases.push(base_type);
                                self.object_mut(t).resolved_base_types = Some(bases.into());
                            } else {
                                self.report_circular_base_type(declaration, t);
                            }
                        } else {
                            self.error(
                                node,
                                d::An_interface_can_only_extend_an_object_type_or_intersection_of_object_types_with_statically_known_members,
                                &[],
                            );
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn has_base_type(&mut self, t: TypeId, check_base: TypeId) -> bool {
        let object_flags_ = self.object_flags(t);
        if object_flags_ & (of::CLASS_OR_INTERFACE | of::REFERENCE) != 0 {
            let target = if object_flags_ & of::REFERENCE != 0 { self.object(t).target } else { t };
            return target == check_base
                || self.get_base_types(target).iter().copied().any(|b| self.has_base_type(b, check_base));
        }
        if self.flags(t) & tf::INTERSECTION != 0 {
            return self.types_of(t).into_iter().any(|b| self.has_base_type(b, check_base));
        }
        false
    }

    // Members.

    pub(crate) fn resolve_declared_members(&mut self, t: TypeId) {
        if self.object(t).declared.is_some() {
            return;
        }
        let symbol = self.ty(t).symbol;
        let members = self.get_members_of_symbol(symbol);
        let properties = self.get_named_members(members);
        // Set first: signatures may come back here.
        self.object_mut(t).declared = Some(Box::new(DeclaredMembers {
            properties,
            call_signatures: empty_list(),
            construct_signatures: empty_list(),
            index_infos: empty_list(),
        }));
        let call = self.table_get(members, self.names.call);
        let call_signatures = self.get_signatures_of_symbol(call);
        let new = self.table_get(members, self.names.new);
        let construct_signatures = self.get_signatures_of_symbol(new);
        let index_infos = self.get_index_infos_of_symbol(symbol);
        let declared = self.object_mut(t).declared.as_mut().expect("declared members");
        declared.call_signatures = call_signatures;
        declared.construct_signatures = construct_signatures;
        declared.index_infos = index_infos;
    }

    fn create_instantiated_symbol_table(&mut self, symbols: &[SymbolId], mapper: MapperId, mapping_this_only: bool) -> TableId {
        let table = self.create_symbol_table();
        for &symbol in symbols {
            let name = self.symbol(symbol).name;
            let value = if mapping_this_only && self.is_thisless(symbol) { symbol } else { self.instantiate_symbol(symbol, mapper) };
            self.table_set(table, name, value);
        }
        table
    }

    fn is_thisless(&mut self, symbol: SymbolId) -> bool {
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.len() == 1 {
            let declaration = declarations[0];
            return match self.kind(declaration) {
                k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => self.is_thisless_variable_like_declaration(declaration),
                k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                    let return_type = self.get_effective_return_type_node(declaration);
                    let type_parameters = self.get_effective_type_parameter_declarations(declaration);
                    (self.kind(declaration) == k::CONSTRUCTOR || return_type.is_some() && self.is_thisless_type(return_type))
                        && self.parameters_of(declaration).into_iter().all(|p| self.is_thisless_variable_like_declaration(p))
                        && type_parameters.into_iter().all(|p| self.is_thisless_type_parameter(p))
                }
                _ => false,
            };
        }
        false
    }

    fn is_thisless_type(&self, node: Node) -> bool {
        match self.kind(node) {
            k::ANY_KEYWORD
            | k::UNKNOWN_KEYWORD
            | k::STRING_KEYWORD
            | k::NUMBER_KEYWORD
            | k::BIG_INT_KEYWORD
            | k::BOOLEAN_KEYWORD
            | k::SYMBOL_KEYWORD
            | k::OBJECT_KEYWORD
            | k::VOID_KEYWORD
            | k::UNDEFINED_KEYWORD
            | k::NEVER_KEYWORD
            | k::LITERAL_TYPE => true,
            k::ARRAY_TYPE => self.is_thisless_type(self.child(node, F::ElementType)),
            k::TYPE_REFERENCE => self.elements(node, F::TypeArguments).into_iter().all(|a| self.is_thisless_type(a)),
            _ => false,
        }
    }

    fn is_thisless_type_parameter(&mut self, node: Node) -> bool {
        let constraint = self.child(node, F::Constraint);
        constraint.is_none() || self.is_thisless_type(constraint)
    }

    fn is_thisless_variable_like_declaration(&mut self, node: Node) -> bool {
        let type_node = self.get_effective_type_annotation_node(node);
        if type_node.is_some() {
            self.is_thisless_type(type_node)
        } else {
            self.initializer(node).is_none()
        }
    }

    pub(crate) fn add_inherited_members(&mut self, table: TableId, base_symbols: &[SymbolId]) {
        for &base in base_symbols {
            if self.is_static_private_identifier_property(base) {
                continue;
            }
            let name = self.symbol(base).name;
            let derived = self.table_get(table, name);
            let replace = derived == 0 || {
                let value = self.symbol(derived).value_declaration;
                value.is_some() && self.kind(value) == k::BINARY_EXPRESSION && {
                    self.unported("constructor-declared properties")
                }
            };
            if replace {
                self.table_set(table, name, base);
            }
        }
    }

    pub(crate) fn is_static_private_identifier_property(&self, symbol: SymbolId) -> bool {
        let value = self.symbol(symbol).value_declaration;
        value.is_some()
            && self.kind(self.name_of_declaration(value)) == k::PRIVATE_IDENTIFIER
            && u::is_static(self.tree(value), value.id)
    }

    pub(crate) fn get_type_with_this_argument(&mut self, t: TypeId, this_argument: TypeId, need_apparent_type: bool) -> TypeId {
        if self.object_flags(t) & of::REFERENCE != 0 {
            let target = self.object(t).target;
            let arguments = self.get_type_arguments(t);
            let parameters = self.object(target).type_parameters.clone();
            if parameters.as_deref().map_or(0, |p| p.len()) == arguments.len() {
                let mut args = arguments.to_vec();
                args.push(if this_argument != 0 { this_argument } else { self.object(target).this_type });
                return self.create_type_reference(target, Some(args.into()));
            }
            return t;
        } else if self.flags(t) & tf::INTERSECTION != 0 {
            let types = self.types_of(t);
            let mapped: Vec<TypeId> =
                types.iter().map(|&t| self.get_type_with_this_argument(t, this_argument, need_apparent_type)).collect();
            return if mapped != types { self.get_intersection_type(&mapped) } else { t };
        }
        if need_apparent_type {
            self.get_apparent_type(t)
        } else {
            t
        }
    }

    fn resolve_object_type_members(&mut self, t: TypeId, source: TypeId, type_parameters: &[TypeId], type_arguments: &[TypeId]) {
        let mut mapper = 0;
        let declared = self.object(source).declared.as_deref().cloned().expect("declared members");
        let source_symbol = self.ty(source).symbol;
        let identity = type_arguments.len() >= type_parameters.len()
            && type_parameters.iter().zip(type_arguments).all(|(a, b)| a == b);
        let (mut members, mut call_signatures, mut construct_signatures, mut index_infos) = if identity {
            let members = if source_symbol != 0 {
                self.get_members_of_symbol(source_symbol)
            } else {
                self.table_of_symbols(&declared.properties)
            };
            (members, declared.call_signatures.to_vec(), declared.construct_signatures.to_vec(), declared.index_infos.to_vec())
        } else {
            mapper = self.create_type_mapper(type_parameters.to_vec().into(), Some(type_arguments.to_vec().into()));
            let members = self.create_instantiated_symbol_table(&declared.properties, mapper, type_parameters.len() == 1);
            let calls = self.instantiate_signatures(&declared.call_signatures, mapper);
            let constructs = self.instantiate_signatures(&declared.construct_signatures, mapper);
            let infos = self.instantiate_index_infos(&declared.index_infos, mapper);
            (members, calls, constructs, infos)
        };
        let base_types = self.get_base_types(source);
        if !base_types.is_empty() {
            if source_symbol != 0 && members == self.get_members_of_symbol(source_symbol) {
                let table = self.table_of_symbols(&declared.properties);
                let index = self.get_index_symbol(source_symbol);
                if index != 0 {
                    let name = self.names.index;
                    self.table_set(table, name, index);
                }
                members = table;
            }
            self.set_structured_type_members(
                t,
                members,
                call_signatures.clone().into(),
                construct_signatures.clone().into(),
                index_infos.clone().into(),
            );
            let this_argument = type_arguments.last().copied().unwrap_or(0);
            for &base_type in base_types.iter() {
                let instantiated = if this_argument != 0 {
                    let base = self.instantiate_type(base_type, mapper);
                    self.get_type_with_this_argument(base, this_argument, false)
                } else {
                    base_type
                };
                let properties = self.get_properties_of_type(instantiated);
                self.add_inherited_members(members, &properties);
                call_signatures.extend(self.get_signatures_of_type(instantiated, false).iter().copied());
                construct_signatures.extend(self.get_signatures_of_type(instantiated, true).iter().copied());
                let inherited = if instantiated != self.intrinsics.any {
                    self.get_index_infos_of_type(instantiated).to_vec()
                } else {
                    vec![self.any_base_type_index_info]
                };
                let extra: Vec<IndexInfoId> = inherited
                    .into_iter()
                    .filter(|&info| {
                        let key = self.index_infos[info as usize].key_type;
                        !index_infos.iter().any(|&i| self.index_infos[i as usize].key_type == key)
                    })
                    .collect();
                index_infos.extend(extra);
            }
        }
        self.set_structured_type_members(t, members, call_signatures.into(), construct_signatures.into(), index_infos.into());
    }

    pub(crate) fn table_of_symbols(&mut self, symbols: &[SymbolId]) -> TableId {
        let table = self.create_symbol_table();
        for &symbol in symbols {
            let name = self.symbol(symbol).name;
            self.table_set(table, name, symbol);
        }
        table
    }

    fn resolve_class_or_interface_members(&mut self, t: TypeId) {
        self.resolve_declared_members(t);
        self.resolve_object_type_members(t, t, &[], &[]);
    }

    fn resolve_type_reference_members(&mut self, t: TypeId) {
        let target = self.object(t).target;
        self.resolve_declared_members(target);
        let mut parameters: Vec<TypeId> = self.object(target).type_parameters.as_deref().unwrap_or(&[]).to_vec();
        parameters.push(self.object(target).this_type);
        let mut arguments = self.get_type_arguments(t).to_vec();
        if arguments.len() != parameters.len() {
            arguments.push(t);
        }
        self.resolve_object_type_members(t, target, &parameters, &arguments);
    }

    /// `resolveStructuredTypeMembers`: the members of an object, union or intersection type.
    pub(crate) fn resolve_structured_type_members(&mut self, t: TypeId) -> Rc<Resolved> {
        if let Some(resolved) = self.resolved_of(t) {
            return resolved;
        }
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            let object_flags_ = self.ty(t).object_flags;
            if object_flags_ & of::REFERENCE != 0 {
                self.resolve_type_reference_members(t);
            } else if object_flags_ & of::CLASS_OR_INTERFACE != 0 {
                self.resolve_class_or_interface_members(t);
            } else if object_flags_ & of::REVERSE_MAPPED != 0 {
                self.unported("resolveReverseMappedTypeMembers");
            } else if object_flags_ & of::ANONYMOUS != 0 {
                self.resolve_anonymous_type_members(t);
            } else if object_flags_ & of::MAPPED != 0 {
                self.resolve_mapped_type_members(t);
            } else {
                self.unported("resolveStructuredTypeMembers of an unhandled object type");
            }
        } else if flags & tf::UNION != 0 {
            self.resolve_union_type_members(t);
        } else if flags & tf::INTERSECTION != 0 {
            self.resolve_intersection_type_members(t);
        } else {
            self.unported("resolveStructuredTypeMembers of an unhandled type");
        }
        self.resolved_of(t).expect("members were resolved")
    }

    pub(crate) fn resolved_of(&self, t: TypeId) -> Option<Rc<Resolved>> {
        match &self.ty(t).data {
            TypeData::Object(o) => o.resolved.clone(),
            TypeData::Union(u) => u.resolved.clone(),
            TypeData::Intersection(i) => i.resolved.clone(),
            _ => None,
        }
    }

    pub(crate) fn get_properties_of_object_type(&mut self, t: TypeId) -> List<SymbolId> {
        if self.flags(t) & tf::OBJECT != 0 {
            self.resolve_structured_type_members(t).properties.clone()
        } else {
            empty_list()
        }
    }

    pub(crate) fn get_property_of_object_type(&mut self, t: TypeId, name: Atom) -> SymbolId {
        if self.flags(t) & tf::OBJECT != 0 {
            let members = self.resolve_structured_type_members(t).members;
            let symbol = self.table_get(members, name);
            if symbol != 0 && self.symbol_is_value(symbol) {
                return symbol;
            }
        }
        0
    }

    pub(crate) fn get_properties_of_union_or_intersection_type(&mut self, t: TypeId) -> List<SymbolId> {
        let cached = match &self.ty(t).data {
            TypeData::Union(u) => u.resolved_properties.clone(),
            TypeData::Intersection(i) => i.resolved_properties.clone(),
            _ => None,
        };
        if let Some(properties) = cached {
            return properties;
        }
        let members = self.create_symbol_table();
        let is_union = self.flags(t) & tf::UNION != 0;
        for current in self.types_of(t) {
            for &prop in self.get_properties_of_type(current).iter() {
                let name = self.symbol(prop).name;
                if self.table_get(members, name) == 0 {
                    let combined = self.get_property_of_union_or_intersection_type(t, name, !is_union);
                    if combined != 0 {
                        self.table_set(members, name, combined);
                    }
                }
            }
            if is_union && self.get_index_infos_of_type(current).is_empty() {
                break;
            }
        }
        let properties = self.get_named_members(members);
        match &mut self.ty_mut(t).data {
            TypeData::Union(u) => u.resolved_properties = Some(properties.clone()),
            TypeData::Intersection(i) => i.resolved_properties = Some(properties.clone()),
            _ => unreachable!(),
        }
        properties
    }

    pub(crate) fn get_properties_of_type(&mut self, t: TypeId) -> List<SymbolId> {
        let t = self.get_reduced_apparent_type(t);
        if self.flags(t) & tf::UNION_OR_INTERSECTION != 0 {
            self.get_properties_of_union_or_intersection_type(t)
        } else {
            self.get_properties_of_object_type(t)
        }
    }

    pub(crate) fn get_property_of_type(&mut self, t: TypeId, name: Atom) -> SymbolId {
        self.get_property_of_type_ex(t, name, false, false)
    }

    pub(crate) fn get_property_of_type_ex(
        &mut self,
        t: TypeId,
        name: Atom,
        skip_object_function_augment: bool,
        include_type_only_members: bool,
    ) -> SymbolId {
        let t = self.get_reduced_apparent_type(t);
        let flags = self.flags(t);
        if flags & tf::OBJECT != 0 {
            let resolved = self.resolve_structured_type_members(t);
            let symbol = self.table_get(resolved.members, name);
            if symbol != 0 {
                let value = if include_type_only_members {
                    let flags = self.symbol(symbol).flags;
                    flags & sf::VALUE != 0 || flags & sf::ALIAS != 0
                } else {
                    self.symbol_is_value(symbol)
                };
                if value {
                    return symbol;
                }
            }
            if skip_object_function_augment {
                return 0;
            }
            let function_type = if t == self.intrinsics.any_function {
                self.global_function_type
            } else if !resolved.call_signatures.is_empty() {
                self.global_callable_function_type
            } else if !resolved.construct_signatures.is_empty() {
                self.global_newable_function_type
            } else {
                0
            };
            if function_type != 0 {
                let symbol = self.get_property_of_object_type(function_type, name);
                if symbol != 0 {
                    return symbol;
                }
            }
            return self.get_property_of_object_type(self.global_object_type, name);
        }
        if flags & tf::INTERSECTION != 0 {
            let prop = self.get_property_of_union_or_intersection_type(t, name, true);
            if prop != 0 {
                return prop;
            }
            if !skip_object_function_augment {
                return self.get_property_of_union_or_intersection_type(t, name, skip_object_function_augment);
            }
            return 0;
        }
        if flags & tf::UNION != 0 {
            return self.get_property_of_union_or_intersection_type(t, name, skip_object_function_augment);
        }
        0
    }

    // Signatures.

    pub(crate) fn create_signature(&mut self, signature: Signature) -> SignatureId {
        self.signatures.push(signature);
        (self.signatures.len() - 1) as SignatureId
    }

    pub(crate) fn clone_signature(&mut self, s: SignatureId) -> SignatureId {
        let source = &self.signatures[s as usize];
        let copy = Signature {
            flags: source.flags & sg::PROPAGATING_FLAGS,
            declaration: source.declaration,
            type_parameters: source.type_parameters.clone(),
            parameters: source.parameters.clone(),
            this_parameter: source.this_parameter,
            min_argument_count: source.min_argument_count,
            target: source.target,
            mapper: source.mapper,
            composite_signatures: source.composite_signatures.clone(),
            composite_is_union: source.composite_is_union,
            ..Default::default()
        };
        self.create_signature(copy)
    }

    pub(crate) fn get_signature_from_declaration(&mut self, declaration: Node) -> SignatureId {
        if let Some(s) = self.node_links(declaration).resolved_signature {
            return s;
        }
        let mut parameters: Vec<SymbolId> = Vec::new();
        let mut flags = 0;
        let mut min_argument_count = 0;
        let mut this_parameter = 0;
        let kind = self.kind(declaration);
        if self.is_in_js_file(declaration) {
            self.unported("signatures in JavaScript");
        }
        let iife = self.at(declaration, u::immediately_invoked_function_expression(self.tree(declaration), declaration.id));
        let iife_arguments = if iife.is_some() { self.elements(iife, F::Arguments).len() } else { 0 };
        let mut has_this = false;
        for (i, param) in self.parameters_of(declaration).into_iter().enumerate() {
            let mut symbol = self.node_symbol(param);
            let type_node = self.type_node(param);
            if symbol != 0
                && self.symbol(symbol).flags & sf::PROPERTY != 0
                && !u::is_binding_pattern(self.tree(param), self.name(param).id)
            {
                let name = self.symbol(symbol).name;
                symbol = self.resolve_name(param, name, sf::VALUE, None, false, false);
            }
            if i == 0 && self.symbol(symbol).name == self.names.this {
                has_this = true;
                this_parameter = self.node_symbol(param);
            } else {
                parameters.push(symbol);
            }
            if type_node.is_some() && self.kind(type_node) == k::LITERAL_TYPE {
                flags |= sg::HAS_LITERAL_TYPES;
            }
            let optional = self.child(param, F::QuestionToken).is_some()
                || self.initializer(param).is_some()
                || self.child(param, F::DotDotDotToken).is_some()
                || iife.is_some() && parameters.len() > iife_arguments && type_node.is_none();
            if !optional {
                min_argument_count = parameters.len() as u32;
            }
        }
        if matches!(kind, k::GET_ACCESSOR | k::SET_ACCESSOR)
            && self.has_bindable_name(declaration)
            && (!has_this || this_parameter == 0)
        {
            let other_kind = if kind == k::GET_ACCESSOR { k::SET_ACCESSOR } else { k::GET_ACCESSOR };
            let symbol = self.get_symbol_of_declaration(declaration);
            let other = self.get_declaration_of_kind(symbol, other_kind);
            if other.is_some() {
                this_parameter = self.get_annotated_accessor_this_parameter(other);
            }
        }
        let class_type = if kind == k::CONSTRUCTOR {
            let symbol = self.node_symbol(self.parent(declaration));
            let merged = self.get_merged_symbol(symbol);
            self.get_declared_type_of_class_or_interface(merged)
        } else {
            0
        };
        let type_parameters = if class_type != 0 {
            self.object(class_type).local_type_parameters.clone()
        } else {
            self.get_type_parameters_from_declaration(declaration)
        };
        let last = self.parameters_of(declaration).last().copied();
        if last.is_some_and(|p| self.child(p, F::DotDotDotToken).is_some()) {
            flags |= sg::HAS_REST_PARAMETER;
        }
        if kind == k::CONSTRUCTOR_TYPE && self.has_modifier(declaration, mf::ABSTRACT)
            || kind == k::CONSTRUCTOR && self.has_modifier(self.parent(declaration), mf::ABSTRACT)
        {
            flags |= sg::ABSTRACT;
        }
        let signature = self.create_signature(Signature {
            flags,
            declaration,
            type_parameters,
            parameters: parameters.into(),
            this_parameter,
            min_argument_count,
            ..Default::default()
        });
        self.node_links_mut(declaration).resolved_signature = Some(signature);
        signature
    }

    pub(crate) fn get_annotated_accessor_this_parameter(&mut self, accessor: Node) -> SymbolId {
        let parameters = self.parameters_of(accessor);
        if let Some(&first) = parameters.first() {
            let symbol = self.node_symbol(first);
            if symbol != 0 && self.symbol(symbol).name == self.names.this {
                return symbol;
            }
        }
        0
    }

    pub(crate) fn get_type_parameters_from_declaration(&mut self, declaration: Node) -> Option<List<TypeId>> {
        let mut result = Vec::new();
        for node in self.get_effective_type_parameter_declarations(declaration) {
            let symbol = self.node_symbol(node);
            let t = self.get_declared_type_of_type_parameter(symbol);
            if !result.contains(&t) {
                result.push(t);
            }
        }
        if result.is_empty() {
            None
        } else {
            Some(result.into())
        }
    }

    pub(crate) fn get_signatures_of_symbol(&mut self, symbol: SymbolId) -> List<SignatureId> {
        if symbol == 0 || self.symbol(symbol).declarations.is_empty() {
            return empty_list();
        }
        let declarations = self.symbol(symbol).declarations.clone();
        let mut result = Vec::new();
        for (i, &declaration) in declarations.iter().enumerate() {
            if !self.is_function_like(declaration) {
                continue;
            }
            if i > 0 && self.body(declaration).is_some() {
                let previous = declarations[i - 1];
                if self.parent(declaration) == self.parent(previous)
                    && self.kind(declaration) == self.kind(previous)
                    && self.pos(declaration) == self.end(previous)
                {
                    continue;
                }
            }
            if self.is_in_js_file(declaration) {
                self.unported("@overload signatures");
            }
            result.push(self.get_signature_from_declaration(declaration));
        }
        result.into()
    }

    pub(crate) fn get_signatures_of_type(&mut self, t: TypeId, construct: bool) -> List<SignatureId> {
        let t = self.get_reduced_apparent_type(t);
        self.get_signatures_of_structured_type(t, construct)
    }

    pub(crate) fn get_signatures_of_structured_type(&mut self, t: TypeId, construct: bool) -> List<SignatureId> {
        if self.flags(t) & tf::STRUCTURED_TYPE == 0 {
            return empty_list();
        }
        let resolved = self.resolve_structured_type_members(t);
        if construct {
            resolved.construct_signatures.clone()
        } else {
            resolved.call_signatures.clone()
        }
    }

    pub(crate) fn get_return_type_of_signature(&mut self, s: SignatureId) -> TypeId {
        if let Some(t) = self.signatures[s as usize].resolved_return_type {
            return t;
        }
        if !self.push_type_resolution(Target::Signature(s), Resolving::ResolvedReturnType) {
            return self.intrinsics.error;
        }
        let signature = self.signatures[s as usize].clone();
        let mut t = if signature.target != 0 {
            let inner = self.get_return_type_of_signature(signature.target);
            self.instantiate_type(inner, signature.mapper)
        } else if let Some(composite) = signature.composite_signatures.clone() {
            let types: Vec<TypeId> = composite.iter().map(|&c| self.get_return_type_of_signature(c)).collect();
            let combined = if signature.composite_is_union {
                self.get_union_type_ex(&types, crate::generated::flags::union_reduction::SUBTYPE, 0, None, 0)
            } else {
                self.get_intersection_type(&types)
            };
            self.instantiate_type(combined, signature.mapper)
        } else {
            match self.get_return_type_from_annotation(signature.declaration) {
                Some(t) => t,
                None => {
                    if self.node_is_missing(self.body(signature.declaration)) {
                        self.intrinsics.any
                    } else {
                        self.get_return_type_from_body(signature.declaration, 0)
                    }
                }
            }
        };
        if signature.flags & sg::IS_INNER_CALL_CHAIN != 0 {
            t = self.add_optional_type_marker(t);
        } else if signature.flags & sg::IS_OUTER_CALL_CHAIN != 0 {
            t = self.get_optional_type(t, false);
        }
        if !self.pop_type_resolution() {
            if signature.declaration.is_some() {
                let type_node = self.get_effective_return_type_node(signature.declaration);
                if type_node.is_some() {
                    self.error(type_node, d::Return_type_annotation_circularly_references_itself, &[]);
                } else if self.program.options.no_implicit_any() {
                    let name = self.name_of_declaration(signature.declaration);
                    if name.is_some() {
                        let text = self.declaration_name_to_string(name);
                        self.error(
                            name,
                            d::_0_implicitly_has_return_type_any_because_it_does_not_have_a_return_type_annotation_and_is_referenced_directly_or_indirectly_in_one_of_its_return_expressions,
                            &[&text],
                        );
                    } else {
                        self.error(
                            signature.declaration,
                            d::Function_implicitly_has_return_type_any_because_it_does_not_have_a_return_type_annotation_and_is_referenced_directly_or_indirectly_in_one_of_its_return_expressions,
                            &[],
                        );
                    }
                }
            }
            t = self.intrinsics.any;
        }
        let slot = &mut self.signatures[s as usize].resolved_return_type;
        *slot.get_or_insert(t)
    }

    pub(crate) fn node_is_missing(&self, n: Node) -> bool {
        n.is_none() || u::node_is_missing(self.tree(n), n.id)
    }

    pub(crate) fn declaration_name_to_string(&self, name: Node) -> Vec<u16> {
        if name.is_none() || self.pos(name) == self.end(name) && self.pos(name) != 0 {
            return utf16("(Missing)");
        }
        u::source_text_of_node(self.tree(name), self.source(name), name.id).to_vec()
    }

    pub(crate) fn get_effective_return_type_node(&mut self, node: Node) -> Node {
        let annotation = self.type_node(node);
        if annotation.is_some() {
            return annotation;
        }
        if self.is_in_js_file(node) {
            self.unported("JSDoc return types");
        }
        Node::NONE
    }

    pub(crate) fn get_effective_set_accessor_type_annotation_node(&mut self, node: Node) -> Node {
        let parameters = self.parameters_of(node);
        let offset = usize::from(parameters.len() == 2 && self.get_annotated_accessor_this_parameter(node) != 0);
        match parameters.get(offset) {
            Some(&p) => self.get_effective_type_annotation_node(p),
            None => Node::NONE,
        }
    }

    pub(crate) fn get_return_type_from_annotation(&mut self, declaration: Node) -> Option<TypeId> {
        let kind = self.kind(declaration);
        if kind == k::CONSTRUCTOR {
            let symbol = self.node_symbol(self.parent(declaration));
            let merged = self.get_merged_symbol(symbol);
            return Some(self.get_declared_type_of_class_or_interface(merged));
        }
        let type_node = self.get_effective_return_type_node(declaration);
        if type_node.is_some() {
            return Some(self.get_type_from_type_node(type_node));
        }
        if kind == k::GET_ACCESSOR && self.has_bindable_name(declaration) {
            if self.is_in_js_file(declaration) {
                if let Some(t) = self.get_type_for_declaration_from_js_doc_comment(declaration) {
                    return Some(t);
                }
            }
            let symbol = self.get_symbol_of_declaration(declaration);
            let setter = self.get_declaration_of_kind(symbol, k::SET_ACCESSOR);
            return self.get_annotated_accessor_type(setter);
        }
        None
    }

    pub(crate) fn has_bindable_name(&mut self, node: Node) -> bool {
        if !u::has_dynamic_name(self.tree(node), node.id) {
            return true;
        }
        let name = self.name_of_declaration(node);
        name.is_some() && self.is_late_bindable_name(name)
    }

    // Apparent and reduced types.

    pub(crate) fn get_apparent_type(&mut self, t: TypeId) -> TypeId {
        let base = if self.flags(t) & tf::INSTANTIABLE != 0 {
            let constraint = self.get_base_constraint_of_type(t);
            if constraint != 0 {
                constraint
            } else {
                self.intrinsics.unknown
            }
        } else {
            t
        };
        let object_flags_ = self.object_flags(base);
        let flags = self.flags(base);
        if object_flags_ & of::MAPPED != 0 {
            self.get_apparent_type_of_mapped_type(base)
        } else if object_flags_ & of::REFERENCE != 0 && base != t {
            self.get_type_with_this_argument(base, t, false)
        } else if flags & tf::INTERSECTION != 0 {
            self.get_apparent_type_of_intersection_type(base, t)
        } else if flags & tf::STRING_LIKE != 0 {
            self.global_string_type
        } else if flags & tf::NUMBER_LIKE != 0 {
            self.global_number_type
        } else if flags & tf::BIG_INT_LIKE != 0 {
            self.get_global_big_int_type()
        } else if flags & tf::BOOLEAN_LIKE != 0 {
            self.global_boolean_type
        } else if flags & tf::ES_SYMBOL_LIKE != 0 {
            self.get_global_es_symbol_type()
        } else if flags & tf::NON_PRIMITIVE != 0 {
            self.intrinsics.empty_object
        } else if flags & tf::INDEX != 0 {
            self.intrinsics.string_number_symbol
        } else if flags & tf::UNKNOWN != 0 && !self.program.options.strict_null_checks() {
            self.intrinsics.empty_object
        } else {
            base
        }
    }

    pub(crate) fn get_reduced_apparent_type(&mut self, t: TypeId) -> TypeId {
        let reduced = self.get_reduced_type(t);
        let apparent = self.get_apparent_type(reduced);
        self.get_reduced_type(apparent)
    }

    fn get_apparent_type_of_intersection_type(&mut self, t: TypeId, this_argument: TypeId) -> TypeId {
        if t == this_argument {
            let cached = match &self.ty(t).data {
                TypeData::Intersection(i) => i.resolved_apparent_type,
                _ => 0,
            };
            if cached != 0 {
                return cached;
            }
            let apparent = self.get_type_with_this_argument(t, this_argument, true);
            if let TypeData::Intersection(i) = &mut self.ty_mut(t).data {
                i.resolved_apparent_type = apparent;
            }
            return apparent;
        }
        self.get_type_with_this_argument(t, this_argument, true)
    }

    pub(crate) fn get_type_arguments(&mut self, t: TypeId) -> List<TypeId> {
        if let Some(arguments) = self.object(t).resolved_type_arguments.clone() {
            return arguments;
        }
        if !self.push_type_resolution(Target::Type(t), Resolving::ResolvedTypeArguments) {
            let target = self.object(t).target;
            let mut result: Vec<TypeId> = self.object(target).outer_type_parameters.as_deref().unwrap_or(&[]).to_vec();
            let error = self.intrinsics.error;
            result.extend(self.object(target).local_type_parameters.as_deref().unwrap_or(&[]).iter().map(|_| error));
            return result.into();
        }
        let target = self.object(t).target;
        let node = self.object(t).node;
        let mapper = self.object(t).mapper;
        let arguments: Vec<TypeId> = if node.is_none() {
            Vec::new()
        } else if self.kind(node) == k::TYPE_REFERENCE {
            let mut result: Vec<TypeId> = self.object(target).outer_type_parameters.as_deref().unwrap_or(&[]).to_vec();
            let local = self.object(target).local_type_parameters.clone().unwrap_or_else(empty_list);
            let written: Vec<TypeId> =
                self.elements(node, F::TypeArguments).into_iter().map(|n| self.get_type_from_type_node(n)).collect();
            let min = self.get_min_type_argument_count(&local);
            let js = self.is_in_js_file(node);
            result.extend(self.fill_missing_type_arguments(Some(written), &local, min, js));
            result
        } else if self.kind(node) == k::ARRAY_TYPE {
            let element = self.child(node, F::ElementType);
            vec![self.get_type_from_type_node(element)]
        } else {
            self.elements(node, F::Elements).into_iter().map(|n| self.get_type_from_type_node(n)).collect()
        };
        let resolved: Option<List<TypeId>> = if self.pop_type_resolution() {
            if self.object(t).resolved_type_arguments.is_none() {
                let instantiated =
                    if mapper != 0 { self.instantiate_types(&arguments, mapper) } else { arguments };
                Some(instantiated.into())
            } else {
                None
            }
        } else {
            let mut result: Vec<TypeId> = self.object(target).outer_type_parameters.as_deref().unwrap_or(&[]).to_vec();
            let error = self.intrinsics.error;
            result.extend(self.object(target).local_type_parameters.as_deref().unwrap_or(&[]).iter().map(|_| error));
            let at = if node.is_some() { node } else { self.current_node };
            let symbol = self.ty(target).symbol;
            if symbol != 0 {
                let name = self.symbol_to_string(symbol);
                self.error(at, d::Type_arguments_for_0_circularly_reference_themselves, &[&name]);
            } else {
                self.error(at, d::Tuple_type_arguments_circularly_reference_themselves, &[]);
            }
            Some(result.into())
        };
        if self.object(t).resolved_type_arguments.is_none() {
            self.object_mut(t).resolved_type_arguments = resolved;
        }
        self.object(t).resolved_type_arguments.clone().expect("type arguments")
    }

    pub(crate) fn get_type_parameter_variances_placeholder(&self) -> u32 {
        cf::NONE + index_flags::NONE + flags::LET
    }
}

pub(crate) fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
