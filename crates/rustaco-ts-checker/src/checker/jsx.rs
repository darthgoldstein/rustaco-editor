//! JSX: the namespace that types it, intrinsic elements, the attributes type of an element, its
//! signatures, and the checks of elements, fragments, attributes and children.

use rustaco_ts_syntax::ast::{bits, Atom};
use rustaco_ts_syntax::chars;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utf16;

use super::calls::Arg;
use super::contextual::Discriminator;
use super::data::*;
use super::relations::{ErrorOutput, Relation};
use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{
    check_mode, object_flags as of, symbol_flags as sf, type_flags as tf,
};
use crate::options::{JSX_REACT, JSX_REACT_JSX, JSX_REACT_JSXDEV, JSX_REACT_NATIVE, JSX_PRESERVE};

/// What the name of an intrinsic element resolved to (`JsxFlags`).
const INTRINSIC_NAMED_ELEMENT: u8 = 1;
const INTRINSIC_INDEXED_ELEMENT: u8 = 2;

/// `JsxReferenceKind`.
const REFERENCE_COMPONENT: u32 = 0;
const REFERENCE_FUNCTION: u32 = 1;
const REFERENCE_MIXED: u32 = 2;

/// An entity name written in an option or a pragma, as its parts.
type Entity = Vec<Vec<u16>>;

fn parse_entity(text: &[u16]) -> Option<Entity> {
    let text = String::from_utf16_lossy(text);
    let parts: Vec<Vec<u16>> = text.split('.').map(|p| p.trim().encode_utf16().collect()).collect();
    parts.iter().all(|p: &Vec<u16>| chars::is_identifier_text(p, 99)).then_some(parts)
}

impl<'p> Checker<'p> {
    // The namespace and the factory.

    fn jsx_pragma(&self, location: Node, name: &str) -> Option<Vec<u16>> {
        let tree = self.tree(location);
        tree.jsx_pragmas.iter().find(|p| p.0 == name).and_then(|p| p.1.clone())
    }

    fn is_jsx_opening_fragment(&self, node: Node) -> bool {
        self.kind(node) == k::JSX_OPENING_FRAGMENT
    }

    pub(crate) fn is_jsx_opening_like(&self, node: Node) -> bool {
        matches!(self.kind(node), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT)
    }

    /// `_jsxFactoryEntity`: the factory that the options name.
    fn global_jsx_factory(&self) -> Entity {
        let options = &self.program.options;
        if let Some(factory) = &options.jsx_factory {
            if let Some(entity) = parse_entity(&utf16(factory)) {
                return entity;
            }
        }
        let namespace = match (&options.jsx_factory, &options.react_namespace) {
            (None, Some(namespace)) => utf16(namespace),
            _ => utf16("React"),
        };
        vec![namespace, utf16("createElement")]
    }

    fn jsx_fragment_factory(&self, location: Node) -> Option<Entity> {
        if let Some(factory) = self.jsx_pragma(location, "jsxfrag") {
            return parse_entity(&factory);
        }
        self.program.options.jsx_fragment_factory.as_ref().and_then(|f| parse_entity(&utf16(f)))
    }

    /// `getJsxFactoryEntity`.
    fn jsx_factory_entity(&self, location: Node) -> Entity {
        if !self.is_jsx_opening_fragment(location) {
            if let Some(entity) = self.jsx_pragma(location, "jsx").and_then(|p| parse_entity(&p)) {
                return entity;
            }
        }
        self.global_jsx_factory()
    }

    /// `getJsxNamespace`: the name the factory is reached through.
    fn jsx_namespace_name(&self, location: Node) -> Vec<u16> {
        if self.is_jsx_opening_fragment(location) {
            if let Some(entity) = self.jsx_fragment_factory(location) {
                return entity[0].clone();
            }
        } else if let Some(entity) = self.jsx_pragma(location, "jsx").and_then(|p| parse_entity(&p)) {
            return entity[0].clone();
        }
        let options = &self.program.options;
        if let Some(factory) = &options.jsx_factory {
            if let Some(entity) = parse_entity(&utf16(factory)) {
                return entity[0].clone();
            }
        } else if let Some(namespace) = &options.react_namespace {
            return utf16(namespace);
        }
        utf16("React")
    }

    /// The module of the automatic runtime that a file's JSX is made with.
    fn jsx_runtime_import(&self, location: Node) -> Option<Vec<u16>> {
        let options = &self.program.options;
        let source = self.jsx_pragma(location, "jsximportsource");
        let runtime = self.jsx_pragma(location, "jsxruntime");
        if runtime.as_deref() == Some(&utf16("classic")) {
            return None;
        }
        let automatic = matches!(options.jsx, Some(JSX_REACT_JSX) | Some(JSX_REACT_JSXDEV))
            || options.jsx_import_source.is_some()
            || source.is_some()
            || runtime.as_deref() == Some(&utf16("automatic"));
        if !automatic {
            return None;
        }
        let mut base = source
            .or_else(|| options.jsx_import_source.as_ref().map(|s| utf16(s)))
            .unwrap_or_else(|| utf16("react"));
        base.extend(utf16(if options.jsx == Some(JSX_REACT_JSXDEV) { "/jsx-dev-runtime" } else { "/jsx-runtime" }));
        Some(base)
    }

    fn jsx_implicit_import_container(&mut self, location: Node) -> SymbolId {
        if let Some(&container) = self.jsx_implicit_imports.get(&location.file) {
            return container;
        }
        let Some(reference) = self.jsx_runtime_import(location) else {
            return 0;
        };
        let classic = self.program.options.emit_module_resolution_kind() == crate::options::RESOLUTION_CLASSIC;
        let message = if classic {
            d::Cannot_find_module_0_Did_you_mean_to_set_the_moduleResolution_option_to_nodenext_or_to_add_aliases_to_the_paths_option
        } else {
            d::This_JSX_tag_requires_the_module_path_0_to_exist_but_none_could_be_found_Make_sure_you_have_types_for_the_appropriate_package_installed
        };
        let module = self.resolve_external_module(location, &reference, message, location);
        let container = if module != 0 && module != self.unknown_symbol {
            let resolved = self.resolve_symbol(module);
            self.get_merged_symbol(resolved)
        } else {
            0
        };
        self.jsx_implicit_imports.insert(location.file, container);
        container
    }

    /// `getJsxNamespaceAt`; 0 when there is no `JSX` namespace.
    pub(crate) fn jsx_namespace_at(&mut self, location: Node) -> SymbolId {
        let mut resolved = self.jsx_implicit_import_container(location);
        if resolved == 0 || resolved == self.unknown_symbol {
            let name = self.jsx_namespace_name(location);
            let name = self.atoms.intern(&name);
            resolved = self.resolve_name(location, name, sf::NAMESPACE, None, false, false);
        }
        let jsx = self.atom("JSX");
        if resolved != 0 {
            let namespace = self.resolve_symbol(resolved);
            let exports = self.get_exports_of_symbol(namespace);
            let found = self.get_symbol(exports, jsx, sf::NAMESPACE);
            let candidate = self.resolve_symbol(found);
            if candidate != 0 && candidate != self.unknown_symbol {
                return candidate;
            }
        }
        let found = self.get_global_symbol("JSX", sf::NAMESPACE, false);
        let found = self.resolve_symbol(found);
        if found == self.unknown_symbol {
            0
        } else {
            found
        }
    }

    fn jsx_namespace_member(&mut self, namespace: SymbolId, name: &str) -> SymbolId {
        if namespace == 0 {
            return 0;
        }
        let exports = self.get_exports_of_symbol(namespace);
        let name = self.atom(name);
        self.get_symbol(exports, name, sf::TYPE)
    }

    /// `getJsxType`: the error type when the namespace lacks it.
    pub(crate) fn jsx_type(&mut self, name: &str, location: Node) -> TypeId {
        let namespace = self.jsx_namespace_at(location);
        let symbol = self.jsx_namespace_member(namespace, name);
        if symbol != 0 {
            self.get_declared_type_of_symbol(symbol)
        } else {
            self.intrinsics.error
        }
    }

    /// The one property of a `JSX` interface that names a property: the empty name when it has
    /// none.
    fn jsx_name_from_container(&mut self, container: &str, namespace: SymbolId) -> Option<Atom> {
        let symbol = self.jsx_namespace_member(namespace, container);
        if symbol == 0 {
            return None;
        }
        let t = self.get_declared_type_of_symbol(symbol);
        let properties = self.get_properties_of_type(t);
        match properties.len() {
            0 => Some(self.names.empty),
            1 => Some(self.symbol(properties[0]).name),
            _ => {
                if let Some(&declaration) = self.symbol(symbol).declarations.first() {
                    let text = utf16(container);
                    self.error(declaration, d::The_global_type_JSX_0_may_not_have_more_than_one_property, &[&text]);
                }
                None
            }
        }
    }

    pub(crate) fn jsx_children_property_name(&mut self, location: Node) -> Option<Atom> {
        if matches!(self.program.options.jsx, Some(JSX_REACT_JSX) | Some(JSX_REACT_JSXDEV)) {
            return Some(self.atom("children"));
        }
        let namespace = self.jsx_namespace_at(location);
        self.jsx_name_from_container("ElementChildrenAttribute", namespace)
    }

    // Tag names.

    fn is_intrinsic_jsx_name(&self, name: &[u16]) -> bool {
        name.first().is_some_and(|&c| (u16::from(b'a')..=u16::from(b'z')).contains(&c)) || name.contains(&u16::from(b'-'))
    }

    pub(crate) fn is_jsx_intrinsic_tag(&self, tag: Node) -> bool {
        match self.kind(tag) {
            k::IDENTIFIER => self.is_intrinsic_jsx_name(self.text_u16(tag)),
            k::JSX_NAMESPACED_NAME => true,
            _ => false,
        }
    }

    /// The text of an attribute or tag name, a namespaced one as `namespace:name`.
    pub(crate) fn jsx_name_text(&self, name: Node) -> Vec<u16> {
        match self.kind(name) {
            k::JSX_NAMESPACED_NAME => {
                let mut text = self.text_u16(self.child(name, F::Namespace)).to_vec();
                text.push(u16::from(b':'));
                text.extend_from_slice(self.text_u16(self.name(name)));
                text
            }
            k::IDENTIFIER => self.text_u16(name).to_vec(),
            _ => self.text_of_node(name),
        }
    }

    // Intrinsic elements.

    fn intrinsic_tag_symbol(&mut self, node: Node) -> SymbolId {
        if let Some(symbol) = self.node_links(node).resolved_symbol {
            return symbol;
        }
        let elements = self.jsx_type("IntrinsicElements", node);
        let symbol = if !self.is_error_type(elements) {
            let tag = self.child(node, F::TagName);
            let text = self.jsx_name_text(tag);
            let name = self.atoms.intern(&text);
            let property = self.get_property_of_type(elements, name);
            if property != 0 {
                self.node_links_mut(node).jsx_flags |= INTRINSIC_NAMED_ELEMENT;
                property
            } else {
                let key = self.get_string_literal_type(name);
                let type_symbol = self.ty(elements).symbol;
                let index = if self.get_applicable_index_info(elements, key).is_some() && type_symbol != 0 {
                    self.get_index_symbol(type_symbol)
                } else {
                    0
                };
                if index != 0 {
                    self.node_links_mut(node).jsx_flags |= INTRINSIC_INDEXED_ELEMENT;
                    index
                } else if self.get_type_of_property_or_index_signature_of_type(elements, name).is_some() {
                    self.node_links_mut(node).jsx_flags |= INTRINSIC_INDEXED_ELEMENT;
                    type_symbol
                } else {
                    let container = utf16("JSX.IntrinsicElements");
                    self.error(node, d::Property_0_does_not_exist_on_type_1, &[&text, &container]);
                    self.unknown_symbol
                }
            }
        } else {
            if self.program.options.no_implicit_any() {
                let text = utf16("IntrinsicElements");
                self.error(node, d::JSX_element_implicitly_has_type_any_because_no_interface_JSX_0_exists, &[&text]);
            }
            self.unknown_symbol
        };
        self.node_links_mut(node).resolved_symbol = Some(symbol);
        symbol
    }

    pub(crate) fn intrinsic_attributes_type(&mut self, node: Node) -> TypeId {
        if let Some(t) = self.node_links(node).jsx_attributes_type {
            return t;
        }
        let symbol = self.intrinsic_tag_symbol(node);
        let flags = self.node_links(node).jsx_flags;
        let t = if flags & INTRINSIC_NAMED_ELEMENT != 0 {
            self.get_type_of_symbol(symbol)
        } else if flags & INTRINSIC_INDEXED_ELEMENT != 0 {
            let tag = self.child(node, F::TagName);
            let text = self.jsx_name_text(tag);
            let name = self.atoms.intern(&text);
            let elements = self.jsx_type("IntrinsicElements", node);
            match self.get_applicable_index_info_for_name(elements, name) {
                Some(info) => self.index_infos[info as usize].type_,
                None => self.intrinsics.error,
            }
        } else {
            self.intrinsics.error
        };
        self.node_links_mut(node).jsx_attributes_type = Some(t);
        t
    }

    fn intrinsic_attributes_type_of_name(&mut self, name: Atom, location: Node) -> Option<TypeId> {
        let elements = self.jsx_type("IntrinsicElements", location);
        if self.is_error_type(elements) {
            return Some(self.intrinsics.any);
        }
        let property = self.get_property_of_type(elements, name);
        if property != 0 {
            return Some(self.get_type_of_symbol(property));
        }
        let string = self.intrinsics.string;
        self.get_index_type_of_type(elements, string)
    }

    fn string_literal_name(&self, t: TypeId) -> Atom {
        match self.literal_value(t) {
            Some(&LiteralValue::String(name)) => name,
            _ => self.names.empty,
        }
    }

    // The types an element may be.

    fn jsx_element_type_at(&mut self, location: Node) -> TypeId {
        self.jsx_type("Element", location)
    }

    fn jsx_stateless_element_type_at(&mut self, location: Node) -> TypeId {
        let element = self.jsx_element_type_at(location);
        let null = self.intrinsics.null;
        self.get_union_type(&[element, null])
    }

    fn jsx_element_class_type_at(&mut self, location: Node) -> Option<TypeId> {
        let t = self.jsx_type("ElementClass", location);
        (!self.is_error_type(t)).then_some(t)
    }

    /// `instantiateAliasOrInterfaceWithDefaults`.
    fn instantiate_with_defaults(&mut self, symbol: SymbolId, type_arguments: &[TypeId], location: Node) -> Option<TypeId> {
        let declared = self.get_declared_type_of_symbol(symbol);
        let in_js = self.is_in_js_file(location);
        if self.symbol(symbol).flags & sf::TYPE_ALIAS != 0 {
            let parameters = self.links(symbol).type_parameters.clone().unwrap_or_else(empty_list);
            if parameters.len() >= type_arguments.len() {
                let arguments =
                    self.fill_missing_type_arguments(Some(type_arguments.to_vec()), &parameters, type_arguments.len(), in_js);
                return Some(if arguments.is_empty() {
                    declared
                } else {
                    self.get_type_alias_instantiation(symbol, Some(arguments), 0, None)
                });
            }
        }
        if self.flags(declared) & tf::OBJECT != 0 && self.object_flags(declared) & of::CLASS_OR_INTERFACE != 0 {
            let parameters = self.object(declared).type_parameters.clone().unwrap_or_else(empty_list);
            if parameters.len() >= type_arguments.len() {
                let arguments =
                    self.fill_missing_type_arguments(Some(type_arguments.to_vec()), &parameters, type_arguments.len(), in_js);
                return Some(if arguments.is_empty() { declared } else { self.create_type_reference(declared, Some(arguments.into())) });
            }
        } else if type_arguments.is_empty() {
            return Some(declared);
        }
        None
    }

    fn jsx_managed_attributes(&mut self, context: Node, namespace: SymbolId, attributes: TypeId) -> TypeId {
        let managed = self.jsx_namespace_member(namespace, "LibraryManagedAttributes");
        if managed != 0 {
            let constructor = self.static_type_of_jsx_constructor(context);
            if let Some(t) = self.instantiate_with_defaults(managed, &[constructor, attributes], context) {
                return t;
            }
        }
        attributes
    }

    /// `createSignatureForJSXIntrinsic`: `(props: result) => JSX.Element`.
    fn jsx_intrinsic_signature(&mut self, node: Node, result: TypeId) -> SignatureId {
        let namespace = self.jsx_namespace_at(node);
        let element = self.jsx_namespace_member(namespace, "Element");
        let returned = if element != 0 { self.get_declared_type_of_symbol(element) } else { self.intrinsics.error };
        let props = self.atom("props");
        let parameter = self.create_symbol(sf::FUNCTION_SCOPED_VARIABLE, props);
        self.links_mut(parameter).type_ = Some(result);
        self.create_signature(Signature {
            parameters: vec![parameter].into(),
            resolved_return_type: Some(returned),
            min_argument_count: 1,
            ..Signature::default()
        })
    }

    fn static_type_of_jsx_constructor(&mut self, context: Node) -> TypeId {
        if self.is_jsx_opening_fragment(context) {
            return self.jsx_fragment_type(context);
        }
        let tag = self.child(context, F::TagName);
        if self.is_jsx_intrinsic_tag(tag) {
            let result = self.intrinsic_attributes_type(context);
            let signature = self.jsx_intrinsic_signature(context, result);
            return self.get_or_create_type_from_signature(signature);
        }
        let tag_type = self.check_expression_cached(tag, 0);
        if self.flags(tag_type) & tf::STRING_LITERAL != 0 {
            let name = self.string_literal_name(tag_type);
            let Some(result) = self.intrinsic_attributes_type_of_name(name, context) else {
                return self.intrinsics.error;
            };
            let signature = self.jsx_intrinsic_signature(context, result);
            return self.get_or_create_type_from_signature(signature);
        }
        tag_type
    }

    fn jsx_fragment_type(&mut self, node: Node) -> TypeId {
        if let Some(&t) = self.jsx_fragment_types.get(&node.file) {
            return t;
        }
        let t = self.resolve_jsx_fragment_type(node);
        self.jsx_fragment_types.insert(node.file, t);
        t
    }

    fn resolve_jsx_fragment_type(&mut self, node: Node) -> TypeId {
        let name = self.jsx_namespace_name(node);
        let resolve = (self.program.options.jsx == Some(JSX_REACT) || self.program.options.jsx_fragment_factory.is_some())
            && name != utf16("null");
        if !resolve {
            return self.intrinsics.any;
        }
        let module_error = !matches!(self.program.options.jsx, Some(JSX_PRESERVE) | Some(JSX_REACT_NATIVE));
        let meaning = if module_error { sf::VALUE } else { sf::VALUE & !sf::ENUM };
        let mut factory = self.jsx_implicit_import_container(node);
        if factory == 0 {
            let name = self.atoms.intern(&name);
            let message = d::Using_JSX_fragments_requires_fragment_factory_0_to_be_in_scope_but_it_could_not_be_found;
            factory = self.resolve_name(node, name, meaning, Some(message), true, false);
        }
        if factory == 0 {
            return self.intrinsics.error;
        }
        let fragment = self.atom("Fragment");
        if self.symbol(factory).name == fragment {
            return self.get_type_of_symbol(factory);
        }
        let resolved = if self.symbol(factory).flags & sf::ALIAS == 0 { factory } else { self.resolve_alias(factory) };
        let exports = self.get_exports_of_symbol(resolved);
        let symbol = self.get_symbol(exports, fragment, sf::BLOCK_SCOPED_VARIABLE);
        if symbol != 0 {
            self.get_type_of_symbol(symbol)
        } else {
            self.intrinsics.error
        }
    }

    // Props.

    fn jsx_first_parameter_type(&mut self, signature: SignatureId) -> TypeId {
        if self.signatures[signature as usize].parameters.is_empty() {
            self.intrinsics.unknown
        } else {
            self.get_type_at_position(signature, 0)
        }
    }

    fn intersect_with_jsx_type(&mut self, name: &str, location: Node, t: TypeId) -> TypeId {
        let intrinsic = self.jsx_type(name, location);
        if self.is_error_type(intrinsic) {
            t
        } else {
            self.get_intersection_type(&[intrinsic, t])
        }
    }

    fn jsx_props_from_call_signature(&mut self, signature: SignatureId, context: Node) -> TypeId {
        let props = self.jsx_first_parameter_type(signature);
        let namespace = self.jsx_namespace_at(context);
        let props = self.jsx_managed_attributes(context, namespace, props);
        self.intersect_with_jsx_type("IntrinsicAttributes", context, props)
    }

    fn jsx_props_from_member(&mut self, signature: SignatureId, name: Atom) -> Option<TypeId> {
        if let Some(composites) = self.signatures[signature as usize].composite_signatures.clone() {
            let mut results = Vec::new();
            for &composite in composites.iter() {
                let instance = self.get_return_type_of_signature(composite);
                if self.flags(instance) & tf::ANY != 0 {
                    return Some(instance);
                }
                results.push(self.get_type_of_property_of_type(instance, name)?);
            }
            return Some(self.get_intersection_type(&results));
        }
        let instance = self.get_return_type_of_signature(signature);
        if self.flags(instance) & tf::ANY != 0 {
            Some(instance)
        } else {
            self.get_type_of_property_of_type(instance, name)
        }
    }

    fn jsx_props_from_class(&mut self, signature: SignatureId, context: Node) -> TypeId {
        let namespace = self.jsx_namespace_at(context);
        let lookup = self.jsx_name_from_container("ElementAttributesProperty", namespace);
        let attributes = match lookup {
            None => Some(self.jsx_first_parameter_type(signature)),
            Some(name) if name == self.names.empty => Some(self.get_return_type_of_signature(signature)),
            Some(name) => self.jsx_props_from_member(signature, name),
        };
        let Some(attributes) = attributes else {
            let list = self.child(context, F::Attributes);
            if let Some(name) = lookup {
                if name != self.names.empty && !self.elements(list, F::Properties).is_empty() {
                    let text = self.atoms.get(name).to_vec();
                    self.error(context, d::JSX_element_class_does_not_support_attributes_because_it_does_not_have_a_0_property, &[&text]);
                }
            }
            return self.intrinsics.unknown;
        };
        let attributes = self.jsx_managed_attributes(context, namespace, attributes);
        if self.flags(attributes) & tf::ANY != 0 {
            return attributes;
        }
        let mut apparent = attributes;
        let class_attributes = self.jsx_type("IntrinsicClassAttributes", context);
        if !self.is_error_type(class_attributes) {
            let symbol = self.ty(class_attributes).symbol;
            let parameters = self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol);
            let host = self.get_return_type_of_signature(signature);
            let managed = match parameters {
                Some(parameters) => {
                    let min = self.get_min_type_argument_count(&parameters);
                    let in_js = self.is_in_js_file(context);
                    let arguments = self.fill_missing_type_arguments(Some(vec![host]), &parameters, min, in_js);
                    let mapper = self.create_type_mapper(parameters, Some(arguments.into()));
                    self.instantiate_type(class_attributes, mapper)
                }
                None => class_attributes,
            };
            apparent = self.get_intersection_type(&[managed, apparent]);
        }
        self.intersect_with_jsx_type("IntrinsicAttributes", context, apparent)
    }

    fn jsx_reference_kind(&mut self, node: Node) -> u32 {
        let tag = self.child(node, F::TagName);
        if self.is_jsx_intrinsic_tag(tag) {
            return REFERENCE_MIXED;
        }
        let t = self.check_expression(tag, 0);
        let apparent = self.get_apparent_type(t);
        if !self.get_signatures_of_type(apparent, true).is_empty() {
            REFERENCE_COMPONENT
        } else if !self.get_signatures_of_type(apparent, false).is_empty() {
            REFERENCE_FUNCTION
        } else {
            REFERENCE_MIXED
        }
    }

    /// `getEffectiveFirstArgumentForJsxSignature`: what the attributes are checked against.
    pub(crate) fn jsx_props_type(&mut self, signature: SignatureId, node: Node) -> TypeId {
        if self.is_jsx_opening_fragment(node) || self.jsx_reference_kind(node) != REFERENCE_COMPONENT {
            self.jsx_props_from_call_signature(signature, node)
        } else {
            self.jsx_props_from_class(signature, node)
        }
    }

    // Signatures.

    fn uninstantiated_jsx_signatures(&mut self, element_type: TypeId, caller: Node) -> Vec<SignatureId> {
        if self.flags(element_type) & tf::STRING != 0 {
            return vec![self.any_signature];
        }
        if self.flags(element_type) & tf::STRING_LITERAL != 0 {
            let name = self.string_literal_name(element_type);
            let Some(intrinsic) = self.intrinsic_attributes_type_of_name(name, caller) else {
                let text = self.atoms.get(name).to_vec();
                let container = utf16("JSX.IntrinsicElements");
                self.error(caller, d::Property_0_does_not_exist_on_type_1, &[&text, &container]);
                return Vec::new();
            };
            return vec![self.jsx_intrinsic_signature(caller, intrinsic)];
        }
        let apparent = self.get_apparent_type(element_type);
        let mut signatures = self.get_signatures_of_type(apparent, true).to_vec();
        if signatures.is_empty() {
            signatures = self.get_signatures_of_type(apparent, false).to_vec();
        }
        if signatures.is_empty() && self.flags(apparent) & tf::UNION != 0 {
            let lists: Vec<Vec<SignatureId>> =
                self.types_of(apparent).into_iter().map(|t| self.uninstantiated_jsx_signatures(t, caller)).collect();
            signatures = self.get_union_signatures(&lists);
        }
        signatures
    }

    pub(crate) fn resolve_jsx_opening_like(&mut self, node: Node, mode: u32) -> SignatureId {
        let fragment = self.is_jsx_opening_fragment(node);
        let element_type = if !fragment {
            let tag = self.child(node, F::TagName);
            if self.is_jsx_intrinsic_tag(tag) {
                let result = self.intrinsic_attributes_type(node);
                let signature = self.jsx_intrinsic_signature(node, result);
                let attributes = self.child(node, F::Attributes);
                let props = self.jsx_props_type(signature, node);
                let source = self.check_expression_with_contextual_type(attributes, props, check_mode::NORMAL);
                self.check_type_assignable_to_and_optionally_elaborate(source, result, tag, attributes, None);
                if let Some((pos, end, _)) = self.list_info(node, F::TypeArguments) {
                    let arguments = self.elements(node, F::TypeArguments);
                    if !arguments.is_empty() {
                        for &argument in &arguments {
                            self.check_source_element(argument);
                        }
                        let text = self.source(node);
                        let start = chars::skip_trivia(text, pos);
                        let count: Vec<u16> = arguments.len().to_string().encode_utf16().collect();
                        let zero = utf16("0");
                        let chain = MessageChain::new(d::Expected_0_type_arguments_but_got_1, &[&zero, &count]);
                        let diagnostic = Diagnostic::new(Some(node.file as usize), start as u32, (end - start) as u32, chain);
                        self.add_diagnostic(diagnostic);
                    }
                }
                return signature;
            }
            self.check_expression(tag, 0)
        } else {
            self.jsx_fragment_type(node)
        };
        let apparent = self.get_apparent_type(element_type);
        if self.is_error_type(apparent) {
            return self.resolve_error_call(node);
        }
        let signatures = self.uninstantiated_jsx_signatures(element_type, node);
        if self.is_untyped_function_call(element_type, apparent, signatures.len(), 0) {
            return self.untyped_call(node);
        }
        if signatures.is_empty() {
            let at = if fragment { node } else { self.child(node, F::TagName) };
            let text = self.text_of_node(at);
            self.error(at, d::JSX_element_type_0_does_not_have_any_construct_or_call_signatures, &[&text]);
            return self.resolve_error_call(node);
        }
        self.resolve_call(node, signatures, mode, 0, None)
    }

    pub(crate) fn jsx_call_arguments(&mut self, node: Node) -> Vec<Arg> {
        if self.is_jsx_opening_fragment(node) {
            let fresh = self.intrinsics.empty_fresh_jsx_object;
            return vec![Arg::Synthetic { at: node, type_: fresh, spread: false, name: Node::NONE }];
        }
        let attributes = self.child(node, F::Attributes);
        let parent = self.parent(node);
        let has_children = self.kind(node) == k::JSX_OPENING_ELEMENT && !self.elements(parent, F::Children).is_empty();
        if !self.elements(attributes, F::Properties).is_empty() || has_children {
            vec![Arg::Node(attributes)]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn infer_jsx_type_arguments(
        &mut self,
        node: Node,
        signature: SignatureId,
        mode: u32,
        context: u32,
    ) -> Vec<TypeId> {
        let parameter = self.jsx_props_type(signature, node);
        let attributes = self.child(node, F::Attributes);
        let t = self.check_expression_in_inference(attributes, parameter, context, mode);
        self.infer_types(context, t, parameter, 0, false);
        self.get_inferred_types(context)
    }

    /// The errors of a JSX element's attributes against a signature; `None` when they fit.
    pub(crate) fn jsx_applicability_error(
        &mut self,
        node: Node,
        signature: SignatureId,
        relation: Relation,
        mode: u32,
        report: bool,
        chain: Option<&MessageChain>,
    ) -> Option<Vec<Diagnostic>> {
        let mut output = ErrorOutput { errors: Vec::new(), skip_logging: true };
        let fragment = self.is_jsx_opening_fragment(node);
        let parameter = self.jsx_props_type(signature, node);
        let attributes_node = if fragment { Node::NONE } else { self.child(node, F::Attributes) };
        let attributes = if fragment {
            self.create_jsx_attributes_type(node, check_mode::NORMAL)
        } else {
            self.check_expression_with_contextual_type(attributes_node, parameter, mode)
        };
        let attributes = if mode & check_mode::SKIP_CONTEXT_SENSITIVE != 0 {
            self.get_regular_type_of_object_literal(attributes)
        } else {
            attributes
        };
        if !self.tag_accepts_factory_arguments(node, report, &mut output) {
            return Some(output.errors);
        }
        let error_node = if !report {
            Node::NONE
        } else if fragment {
            node
        } else {
            self.child(node, F::TagName)
        };
        let fits = self.check_type_related_to_and_optionally_elaborate(
            attributes,
            parameter,
            relation,
            error_node,
            attributes_node,
            None,
            chain,
            Some(&mut output),
        );
        (!fits).then_some(output.errors)
    }

    /// The symbol an entity name of an option or a pragma resolves to.
    fn resolve_factory_entity(&mut self, entity: &Entity, location: Node) -> SymbolId {
        let meaning = if entity.len() == 1 { sf::VALUE } else { sf::NAMESPACE };
        let name = self.atoms.intern(&entity[0]);
        let mut symbol = self.resolve_name(location, name, meaning, None, true, false);
        for (i, part) in entity.iter().enumerate().skip(1) {
            if symbol == 0 {
                return 0;
            }
            let meaning = if i + 1 == entity.len() { sf::VALUE } else { sf::NAMESPACE };
            let resolved = self.resolve_symbol(symbol);
            let exports = self.get_exports_of_symbol(resolved);
            let name = self.atoms.intern(part);
            symbol = self.get_symbol(exports, name, meaning);
        }
        if symbol == 0 {
            0
        } else {
            self.resolve_symbol(symbol)
        }
    }

    /// Whether the factory passes a function component as many arguments as it requires.
    fn tag_accepts_factory_arguments(&mut self, node: Node, report: bool, output: &mut ErrorOutput) -> bool {
        if self.jsx_implicit_import_container(node) != 0 || !self.is_jsx_opening_like(node) {
            return true;
        }
        let tag = self.child(node, F::TagName);
        if self.is_jsx_intrinsic_tag(tag) {
            return true;
        }
        let tag_type = self.check_expression(tag, 0);
        let tag_signatures = self.get_signatures_of_type(tag_type, false);
        if tag_signatures.is_empty() {
            return true;
        }
        let factory = self.jsx_factory_entity(node);
        let factory_symbol = self.resolve_factory_entity(&factory, node);
        if factory_symbol == 0 {
            return true;
        }
        let factory_type = self.get_type_of_symbol(factory_symbol);
        let calls = self.get_signatures_of_type(factory_type, false);
        let mut has_first_parameter_signatures = false;
        let mut maximum = 0;
        for &signature in calls.iter() {
            let first = self.get_type_at_position(signature, 0);
            for &parameter in self.get_signatures_of_type(first, false).iter() {
                has_first_parameter_signatures = true;
                if self.has_effective_rest_parameter(parameter) {
                    return true;
                }
                maximum = maximum.max(self.get_parameter_count(parameter));
            }
        }
        if !has_first_parameter_signatures {
            return true;
        }
        let minimum = tag_signatures.iter().map(|&s| self.get_min_argument_count(s, 0)).min().unwrap_or(0);
        if minimum <= maximum {
            return true;
        }
        if report {
            let name = self.text_of_node(tag);
            let required: Vec<u16> = minimum.to_string().encode_utf16().collect();
            let provided: Vec<u16> = maximum.to_string().encode_utf16().collect();
            let factory_name = factory.join(&u16::from(b'.'));
            let mut diagnostic = self.diagnostic_for_node(
                tag,
                d::Tag_0_expects_at_least_1_arguments_but_the_JSX_factory_2_provides_at_most_3,
                &[&name, &required, &factory_name, &provided],
            );
            let symbol = self.symbol_at_tag(tag);
            if symbol != 0 {
                let declaration = self.symbol(symbol).value_declaration;
                if declaration.is_some() {
                    let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&name]);
                    diagnostic.related.push(related);
                }
            }
            output.errors.push(diagnostic);
        }
        false
    }

    fn symbol_at_tag(&mut self, tag: Node) -> SymbolId {
        if let Some(symbol) = self.node_links(tag).resolved_symbol {
            return symbol;
        }
        if self.kind(tag) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.name(tag);
            return self.node_links(name).resolved_symbol.unwrap_or(0);
        }
        0
    }

    // Elements.

    pub(crate) fn check_jsx_self_closing_element(&mut self, node: Node) -> TypeId {
        self.check_node_deferred(node);
        self.jsx_element_type_at(node)
    }

    pub(crate) fn check_jsx_element(&mut self, node: Node) -> TypeId {
        self.check_node_deferred(node);
        self.jsx_element_type_at(node)
    }

    pub(crate) fn check_jsx_self_closing_element_deferred(&mut self, node: Node) {
        self.check_jsx_opening_like_or_fragment(node);
    }

    pub(crate) fn check_jsx_element_deferred(&mut self, node: Node) {
        let opening = self.child(node, F::OpeningElement);
        self.check_jsx_opening_like_or_fragment(opening);
        let closing = self.child(node, F::ClosingElement);
        let tag = self.child(closing, F::TagName);
        if self.is_jsx_intrinsic_tag(tag) {
            self.intrinsic_tag_symbol(closing);
        } else {
            self.check_expression(tag, 0);
        }
        self.check_jsx_children(node, check_mode::NORMAL);
    }

    pub(crate) fn check_jsx_fragment(&mut self, node: Node) -> TypeId {
        let opening = self.child(node, F::OpeningFragment);
        self.check_jsx_opening_like_or_fragment(opening);
        let options = &self.program.options;
        let transform = matches!(options.jsx, Some(JSX_REACT) | Some(JSX_REACT_JSX) | Some(JSX_REACT_JSXDEV));
        let factory = options.jsx_factory.is_some();
        let has_pragma = self.tree(node).jsx_pragmas.iter().any(|p| p.0 == "jsx");
        if transform
            && (factory || has_pragma)
            && self.program.options.jsx_fragment_factory.is_none()
            && !self.tree(node).jsx_pragmas.iter().any(|p| p.0 == "jsxfrag")
        {
            let message = if factory {
                d::The_jsxFragmentFactory_compiler_option_must_be_provided_to_use_JSX_fragments_with_the_jsxFactory_compiler_option
            } else {
                d::An_jsxFrag_pragma_is_required_when_using_an_jsx_pragma_with_JSX_fragments
            };
            self.error(node, message, &[]);
        }
        self.check_jsx_children(node, check_mode::NORMAL);
        let t = self.jsx_element_type_at(node);
        if self.is_error_type(t) {
            self.intrinsics.any
        } else {
            t
        }
    }

    fn check_jsx_preconditions(&mut self, node: Node) {
        if self.program.options.jsx.unwrap_or(0) == 0 {
            self.error(node, d::Cannot_use_JSX_unless_the_jsx_flag_is_provided, &[]);
        }
        // TypeScript also means to report a missing `JSX.Element`, but its lookup answers the error
        // type rather than nothing, so it never does.
    }

    fn mark_jsx_factory_referenced(&mut self, node: Node) {
        if self.jsx_implicit_import_container(node) != 0 {
            return;
        }
        let options = &self.program.options;
        let classic = options.jsx == Some(JSX_REACT);
        let module_error = !matches!(options.jsx, Some(JSX_PRESERVE) | Some(JSX_REACT_NATIVE));
        let message = classic.then_some(d::This_JSX_tag_requires_0_to_be_in_scope_but_it_could_not_be_found);
        let meaning = if module_error { sf::VALUE } else { sf::VALUE & !sf::ENUM };
        let namespace = self.jsx_namespace_name(node);
        let fragment = self.is_jsx_opening_fragment(node);
        let location = if fragment { node } else { self.child(node, F::TagName) };
        if !(fragment && namespace == utf16("null")) {
            let name = self.atoms.intern(&namespace);
            let symbol = self.resolve_name(location, name, meaning, message, true, false);
            if symbol != 0 {
                self.links_mut(symbol).is_referenced = true;
            }
        }
        if fragment {
            // A fragment needs the element factory too.
            let entity = self.jsx_pragma(node, "jsx").and_then(|p| parse_entity(&p)).unwrap_or_else(|| self.global_jsx_factory());
            let name = self.atoms.intern(&entity[0]);
            self.resolve_name(location, name, meaning, message, true, false);
        }
    }

    pub(crate) fn check_jsx_opening_like_or_fragment(&mut self, node: Node) {
        let opening = self.is_jsx_opening_like(node);
        if opening {
            self.check_grammar_jsx_element(node);
        }
        self.check_jsx_preconditions(node);
        self.mark_jsx_factory_referenced(node);
        let signature = self.get_resolved_signature(node);
        if !opening {
            return;
        }
        let tag = self.child(node, F::TagName);
        let namespace = self.jsx_namespace_at(node);
        let element_type = self.jsx_namespace_member(namespace, "ElementType");
        let constraint = if element_type != 0 {
            self.instantiate_with_defaults(element_type, &[], node).filter(|&t| !self.is_error_type(t))
        } else {
            None
        };
        let component = self.text_of_node(tag);
        let chain = MessageChain::new(d::_0_cannot_be_used_as_a_JSX_component, &[&component]);
        if let Some(constraint) = constraint {
            let tag_type = if self.is_jsx_intrinsic_tag(tag) {
                let text = self.jsx_name_text(tag);
                let name = self.atoms.intern(&text);
                self.get_string_literal_type(name)
            } else {
                self.check_expression(tag, 0)
            };
            let head = d::Its_type_0_is_not_a_valid_JSX_element_type;
            self.check_type_related_to(tag_type, constraint, Relation::Assignable, tag, Some(head), Some(&chain), None);
            return;
        }
        let kind = self.jsx_reference_kind(node);
        let instance = self.get_return_type_of_signature(signature);
        let (bound, head) = match kind {
            REFERENCE_FUNCTION => {
                (Some(self.jsx_stateless_element_type_at(node)), d::Its_return_type_0_is_not_a_valid_JSX_element)
            }
            REFERENCE_COMPONENT => {
                (self.jsx_element_class_type_at(node), d::Its_instance_type_0_is_not_a_valid_JSX_element)
            }
            _ => {
                let stateless = self.jsx_stateless_element_type_at(node);
                let bound = self.jsx_element_class_type_at(node).map(|class| self.get_union_type(&[stateless, class]));
                (bound, d::Its_element_type_0_is_not_a_valid_JSX_element)
            }
        };
        if let Some(bound) = bound {
            self.check_type_related_to(instance, bound, Relation::Assignable, tag, Some(head), Some(&chain), None);
        }
    }

    // Attributes and children.

    pub(crate) fn check_jsx_expression(&mut self, node: Node, mode: u32) -> TypeId {
        let expression = self.expression(node);
        if expression.is_none() {
            return self.intrinsics.error;
        }
        if self.kind(expression) == k::BINARY_EXPRESSION && self.operator(expression) == k::COMMA_TOKEN {
            self.grammar_error_on_node(expression, d::JSX_expressions_may_not_use_the_comma_operator_Did_you_mean_to_write_an_array, &[]);
        }
        let t = self.check_expression(expression, mode);
        if self.child(node, F::DotDotDotToken).is_some() && t != self.intrinsics.any && !self.is_array_type(t) {
            self.error(node, d::JSX_spread_child_must_be_an_array_type, &[]);
        }
        t
    }

    pub(crate) fn check_jsx_attribute(&mut self, node: Node, mode: u32) -> TypeId {
        let initializer = self.initializer(node);
        if initializer.is_some() {
            self.check_expression_for_mutable_location(initializer, mode, false)
        } else {
            self.intrinsics.true_
        }
    }

    pub(crate) fn check_jsx_attributes(&mut self, node: Node, mode: u32) -> TypeId {
        let parent = self.parent(node);
        self.create_jsx_attributes_type(parent, mode)
    }

    pub(crate) fn jsx_semantic_children(&self, element: Node) -> Vec<Node> {
        self.elements(element, F::Children)
            .into_iter()
            .filter(|&child| match self.kind(child) {
                k::JSX_EXPRESSION => self.expression(child).is_some(),
                k::JSX_TEXT => self.tree(child).node(child.id).bits & bits::ONLY_TRIVIA_WHITE_SPACES == 0,
                _ => true,
            })
            .collect()
    }

    pub(crate) fn check_jsx_children(&mut self, node: Node, mode: u32) -> Vec<TypeId> {
        let mut types = Vec::new();
        for child in self.elements(node, F::Children) {
            if self.kind(child) == k::JSX_TEXT {
                if self.tree(child).node(child.id).bits & bits::ONLY_TRIVIA_WHITE_SPACES == 0 {
                    types.push(self.intrinsics.string);
                }
            } else if self.kind(child) == k::JSX_EXPRESSION && self.expression(child).is_none() {
                continue;
            } else {
                types.push(self.check_expression_for_mutable_location(child, mode, false));
            }
        }
        types
    }

    fn jsx_attributes_object(&mut self, mut flags: u32, symbol: SymbolId, table: TableId) -> TypeId {
        flags |= of::FRESH_LITERAL;
        let t = self.create_anonymous_type(symbol, table, empty_list(), empty_list(), empty_list());
        self.ty_mut(t).object_flags |= flags | of::FRESH_LITERAL | of::OBJECT_LITERAL | of::CONTAINS_OBJECT_OR_ARRAY_LITERAL;
        t
    }

    /// `createJsxAttributesTypeFromAttributesProperty`.
    pub(crate) fn create_jsx_attributes_type(&mut self, opening: Node, mode: u32) -> TypeId {
        let all = if self.strict_null_checks() { Some(self.create_symbol_table()) } else { None };
        let mut table = self.create_symbol_table();
        let mut table_size = 0;
        let empty = self.intrinsics.empty_jsx_object;
        let mut spread = empty;
        let mut has_spread_any = false;
        let mut to_intersect: Option<TypeId> = None;
        let mut explicit_children = false;
        let mut flags = of::JSX_ATTRIBUTES;
        let children_name = self.jsx_children_property_name(opening);
        let fragment = self.is_jsx_opening_fragment(opening);
        let mut attributes_symbol = 0;
        let mut attribute_parent = opening;
        if !fragment {
            let attributes = self.child(opening, F::Attributes);
            attributes_symbol = self.node_symbol(attributes);
            attribute_parent = attributes;
            let contextual = self.get_contextual_type(attributes, 0);
            for attribute in self.elements(attributes, F::Properties) {
                if self.kind(attribute) == k::JSX_ATTRIBUTE {
                    let member = self.node_symbol(attribute);
                    let t = self.check_jsx_attribute(attribute, mode);
                    flags |= self.object_flags(t) & of::PROPAGATING_FLAGS;
                    let name = self.symbol(member).name;
                    let symbol = self.create_symbol(sf::PROPERTY | self.symbol(member).flags, name);
                    let declarations = self.symbol(member).declarations.clone();
                    let parent = self.symbol(member).parent;
                    let value_declaration = self.symbol(member).value_declaration;
                    let new = self.sym(symbol);
                    new.declarations = declarations;
                    new.parent = parent;
                    if value_declaration.is_some() {
                        new.value_declaration = value_declaration;
                    }
                    let links = self.links_mut(symbol);
                    links.type_ = Some(t);
                    links.target = member;
                    self.table_set(table, name, symbol);
                    table_size += 1;
                    if let Some(all) = all {
                        self.table_set(all, name, symbol);
                    }
                    if let Some(contextual) = contextual {
                        let property = self.get_property_of_type(contextual, name);
                        let written = self.name(attribute);
                        if property != 0
                            && !self.symbol(property).declarations.is_empty()
                            && self.is_deprecated_symbol(property)
                            && self.kind(written) == k::IDENTIFIER
                        {
                            let declarations = self.symbol(property).declarations.clone();
                            let text = self.text_u16(written).to_vec();
                            self.add_deprecated_suggestion(written, &declarations, &text);
                        }
                    }
                    let attribute_name = self.name(attribute);
                    let text = self.jsx_name_text(attribute_name);
                    if children_name.is_some_and(|c| self.atoms.get(c) == &text[..]) {
                        explicit_children = true;
                    }
                    if contextual.is_some()
                        && mode & check_mode::INFERENTIAL != 0
                        && mode & check_mode::SKIP_CONTEXT_SENSITIVE == 0
                        && self.is_context_sensitive(attribute)
                    {
                        let context = self.get_inference_context(attributes);
                        let initializer = self.initializer(attribute);
                        let node = self.expression(initializer);
                        self.add_intra_expression_inference_site(context, node, t);
                    }
                } else {
                    if table_size > 0 {
                        let object = self.jsx_attributes_object(flags, attributes_symbol, table);
                        flags |= of::FRESH_LITERAL;
                        spread = self.get_spread_type(spread, object, attributes_symbol, flags, false);
                        table = self.create_symbol_table();
                        table_size = 0;
                    }
                    let expression = self.expression(attribute);
                    let t = self.check_expression(expression, mode & check_mode::INFERENTIAL);
                    let t = self.get_reduced_type(t);
                    if self.flags(t) & tf::ANY != 0 {
                        has_spread_any = true;
                    }
                    if self.is_valid_spread_type(t) {
                        spread = self.get_spread_type(spread, t, attributes_symbol, flags, false);
                        if let Some(all) = all {
                            self.check_spread_prop_overrides(t, all, attribute);
                        }
                    } else {
                        self.error(expression, d::Spread_types_may_only_be_created_from_object_types, &[]);
                        to_intersect = Some(match to_intersect {
                            Some(previous) => self.get_intersection_type(&[previous, t]),
                            None => t,
                        });
                    }
                }
            }
            if !has_spread_any && table_size > 0 {
                let object = self.jsx_attributes_object(flags, attributes_symbol, table);
                flags |= of::FRESH_LITERAL;
                spread = self.get_spread_type(spread, object, attributes_symbol, flags, false);
            }
        }
        let parent = self.parent(opening);
        let owns_children = (self.kind(parent) == k::JSX_ELEMENT && self.child(parent, F::OpeningElement) == opening)
            || (self.kind(parent) == k::JSX_FRAGMENT && self.child(parent, F::OpeningFragment) == opening);
        if owns_children && !self.jsx_semantic_children(parent).is_empty() {
            let children = self.check_jsx_children(parent, mode);
            if let Some(children_name) = children_name.filter(|&c| !has_spread_any && c != self.names.empty) {
                if explicit_children {
                    let text = self.atoms.get(children_name).to_vec();
                    self.error(attribute_parent, d::_0_are_specified_twice_The_attribute_named_0_will_be_overwritten, &[&text]);
                }
                let contextual = if self.kind(opening) == k::JSX_OPENING_ELEMENT {
                    let attributes = self.child(opening, F::Attributes);
                    self.get_apparent_type_of_contextual_type(attributes, 0)
                } else {
                    None
                };
                let children_contextual =
                    contextual.and_then(|t| self.get_type_of_property_of_contextual_type(t, children_name, None));
                let symbol = self.create_symbol(sf::PROPERTY, children_name);
                let t = if children.len() == 1 {
                    children[0]
                } else if children_contextual.is_some_and(|c| self.some_type(c, |c, t| c.is_tuple_like_type(t))) {
                    self.create_tuple_type(children, None, false, Vec::new())
                } else {
                    let union = self.get_union_type(&children);
                    self.create_array_type(union, false)
                };
                self.links_mut(symbol).type_ = Some(t);
                // The made up declaration stands in the attributes, for the excess property check.
                self.sym(symbol).value_declaration = attribute_parent;
                let child_table = self.create_symbol_table();
                self.table_set(child_table, children_name, symbol);
                let object = self.create_anonymous_type(attributes_symbol, child_table, empty_list(), empty_list(), empty_list());
                spread = self.get_spread_type(spread, object, attributes_symbol, flags, false);
            }
        }
        if has_spread_any {
            return self.intrinsics.any;
        }
        match to_intersect {
            Some(t) if spread != empty => self.get_intersection_type(&[t, spread]),
            Some(t) => t,
            None if spread == empty => self.jsx_attributes_object(flags, attributes_symbol, table),
            None => spread,
        }
    }

    // Grammar.

    fn check_grammar_jsx_element(&mut self, node: Node) -> bool {
        let tag = self.child(node, F::TagName);
        self.check_grammar_jsx_name(tag);
        self.check_grammar_type_arguments(node);
        let mut seen: Vec<Vec<u16>> = Vec::new();
        let attributes = self.child(node, F::Attributes);
        for attribute in self.elements(attributes, F::Properties) {
            if self.kind(attribute) == k::JSX_SPREAD_ATTRIBUTE {
                continue;
            }
            let name = self.name(attribute);
            let initializer = self.initializer(attribute);
            let text = self.jsx_name_text(name);
            if seen.contains(&text) {
                return self.grammar_error_on_node(name, d::JSX_elements_cannot_have_multiple_attributes_with_the_same_name, &[]);
            }
            seen.push(text);
            if initializer.is_some() && self.kind(initializer) == k::JSX_EXPRESSION && self.expression(initializer).is_none() {
                return self.grammar_error_on_node(initializer, d::JSX_attributes_must_only_be_assigned_a_non_empty_expression, &[]);
            }
        }
        false
    }

    fn check_grammar_jsx_name(&mut self, node: Node) -> bool {
        if self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
            let expression = self.expression(node);
            if self.kind(expression) == k::JSX_NAMESPACED_NAME {
                return self.grammar_error_on_node(expression, d::JSX_property_access_expressions_cannot_include_JSX_namespace_names, &[]);
            }
        }
        let transform = matches!(self.program.options.jsx, Some(JSX_REACT) | Some(JSX_REACT_JSX) | Some(JSX_REACT_JSXDEV));
        if self.kind(node) == k::JSX_NAMESPACED_NAME && transform {
            let namespace = self.child(node, F::Namespace);
            if !self.is_intrinsic_jsx_name(self.text_u16(namespace)) {
                return self.grammar_error_on_node(node, d::React_components_cannot_include_JSX_namespace_names, &[]);
            }
        }
        false
    }
}

// Contextual types.
impl<'p> Checker<'p> {
    /// The contextual type of an expression in braces.
    pub(crate) fn contextual_type_for_jsx_expression(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::JSX_ATTRIBUTE | k::JSX_SPREAD_ATTRIBUTE => self.get_contextual_type(node, flags),
            k::JSX_ELEMENT => self.contextual_type_for_jsx_child(parent, node, flags),
            _ => None,
        }
    }

    fn contextual_type_for_jsx_child(&mut self, element: Node, child: Node, flags: u32) -> Option<TypeId> {
        let opening = self.child(element, F::OpeningElement);
        let attributes = self.child(opening, F::Attributes);
        let t = self.get_apparent_type_of_contextual_type(attributes, flags);
        let name = self.jsx_children_property_name(element);
        let (t, name) = (t?, name?);
        if self.flags(t) & tf::ANY != 0 || name == self.names.empty {
            return None;
        }
        let children = self.jsx_semantic_children(element);
        let field = self.get_type_of_property_of_contextual_type(t, name, None)?;
        if children.len() == 1 {
            return Some(field);
        }
        let index = children.iter().position(|&c| c == child).map_or(-1.0, |i| i as f64);
        let mapped = self.map_type_worker(
            field,
            &mut |c, t| {
                if c.is_array_like_type(t) {
                    let index = c.get_number_literal_type(index);
                    c.get_indexed_access_type(t, index)
                } else {
                    t
                }
            },
            true,
        );
        (mapped != 0).then_some(mapped)
    }

    pub(crate) fn contextual_type_for_jsx_attribute(&mut self, attribute: Node, flags: u32) -> Option<TypeId> {
        let attributes = self.parent(attribute);
        if self.kind(attribute) != k::JSX_ATTRIBUTE {
            return self.get_contextual_type(attributes, flags);
        }
        let t = self.get_apparent_type_of_contextual_type(attributes, flags)?;
        if self.flags(t) & tf::ANY != 0 {
            return None;
        }
        let name = self.name(attribute);
        let text = self.jsx_name_text(name);
        let name = self.atoms.intern(&text);
        self.get_type_of_property_of_contextual_type(t, name, None)
    }

    /// The contextual type of an element's attributes.
    pub(crate) fn contextual_jsx_attributes_type(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        const COMPLETIONS: u32 = 4;
        if self.kind(node) == k::JSX_OPENING_ELEMENT && flags != COMPLETIONS {
            let element = self.parent(node);
            if let Some(index) = self.find_contextual_node(element, flags == 0) {
                return self.contextual_types[index].1;
            }
        }
        let resolving = self.resolving_signature;
        let signature = if self.node_links(node).resolved_signature == Some(resolving) {
            resolving
        } else {
            self.get_resolved_signature(node)
        };
        Some(self.jsx_props_type(signature, node))
    }

    pub(crate) fn discriminate_contextual_type_by_jsx_attributes(&mut self, node: Node, contextual: TypeId) -> TypeId {
        if let Some(&t) = self.discriminated_contextual_types.get(&(node, contextual)) {
            return t;
        }
        let children_name = self.jsx_children_property_name(node);
        let mut discriminators: Vec<(Discriminator, Atom)> = Vec::new();
        for attribute in self.elements(node, F::Properties) {
            let member = self.node_symbol(attribute);
            if member == 0 || self.kind(attribute) != k::JSX_ATTRIBUTE {
                continue;
            }
            let name = self.symbol(member).name;
            let initializer = self.initializer(attribute);
            if !self.is_discriminant_property(contextual, name)
                || initializer.is_some() && !self.is_possibly_discriminant_value(initializer)
            {
                continue;
            }
            let value = if initializer.is_none() { Discriminator::True } else { Discriminator::Value(initializer) };
            discriminators.push((value, name));
        }
        let symbol = self.node_symbol(node);
        let members = if symbol != 0 { self.symbol(symbol).members } else { 0 };
        if members != 0 {
            for &property in self.get_properties_of_type(contextual).iter() {
                let name = self.symbol(property).name;
                if self.symbol(property).flags & sf::OPTIONAL == 0 {
                    continue;
                }
                let element = self.parent(self.parent(node));
                if Some(name) == children_name
                    && self.kind(element) == k::JSX_ELEMENT
                    && !self.jsx_semantic_children(element).is_empty()
                {
                    continue;
                }
                if self.table_get(members, name) == 0 && self.is_discriminant_property(contextual, name) {
                    discriminators.push((Discriminator::Missing, name));
                }
            }
        }
        let t = self.discriminate_by_values(contextual, discriminators);
        self.discriminated_contextual_types.insert((node, contextual), t);
        t
    }
}
