//! Whether a private, protected or abstract member may be read where it is read.

use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{check_flags as cf, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn check_property_accessibility(&mut self, node: Node, is_super: bool, writing: bool, t: TypeId, property: SymbolId) -> bool {
        let error_node = match self.kind(node) {
            k::QUALIFIED_NAME => self.child(node, F::Right),
            k::IMPORT_TYPE => node,
            k::BINDING_ELEMENT if self.child(node, F::PropertyName).is_some() => self.child(node, F::PropertyName),
            _ => self.name(node),
        };
        self.check_property_accessibility_at_location(node, is_super, writing, t, property, error_node)
    }

    pub(crate) fn check_property_accessibility_at_location(
        &mut self,
        location: Node,
        is_super: bool,
        writing: bool,
        mut containing: TypeId,
        property: SymbolId,
        error_node: Node,
    ) -> bool {
        let flags = self.get_declaration_modifier_flags_from_symbol(property, writing);
        let report = error_node.is_some();
        if is_super {
            if self.program.options.emit_script_target() < 2 && self.symbol_has_non_method_declaration(property) {
                if report {
                    self.error(error_node, d::Only_public_and_protected_methods_of_the_base_class_are_accessible_via_the_super_keyword, &[]);
                }
                return false;
            }
            if flags & mf::ABSTRACT != 0 {
                if report {
                    let name = self.symbol_to_string(property);
                    let class = self.get_declaring_class(property).unwrap_or(0);
                    let class = self.type_to_string(class);
                    self.error(error_node, d::Abstract_method_0_in_class_1_cannot_be_accessed_via_super_expression, &[&name, &class]);
                }
                return false;
            }
            if flags & mf::STATIC == 0 {
                let declarations = self.symbol(property).declarations.clone();
                if declarations.into_iter().any(|d| self.is_class_instance_property(d)) {
                    if report {
                        let name = self.symbol_to_string(property);
                        self.error(error_node, d::Class_field_0_defined_by_the_parent_class_is_not_accessible_in_the_child_class_via_super, &[&name]);
                    }
                    return false;
                }
            }
        }
        if flags & mf::ABSTRACT != 0 && self.symbol_has_non_method_declaration(property) && self.is_this_access_of_property(location) {
            let parent = self.get_parent_of_symbol(property);
            let class = self.get_class_like_declaration_of_symbol(parent);
            if class.is_some() && self.is_node_used_during_class_initialization(location) {
                if report {
                    let name = self.symbol_to_string(property);
                    let class_name = self.name(class);
                    let class_text = self.text_u16(class_name).to_vec();
                    self.error(error_node, d::Abstract_property_0_in_class_1_cannot_be_accessed_in_the_constructor, &[&name, &class_text]);
                }
                return false;
            }
        }
        if flags & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER == 0 {
            return true;
        }
        if flags & mf::PRIVATE != 0 {
            let parent = self.get_parent_of_symbol(property);
            let class = self.get_class_like_declaration_of_symbol(parent);
            if !self.is_node_within_class(location, class) {
                if report {
                    let name = self.symbol_to_string(property);
                    let declaring = self.get_declaring_class(property).unwrap_or(0);
                    let declaring = self.type_to_string(declaring);
                    self.error(error_node, d::Property_0_is_private_and_only_accessible_within_class_1, &[&name, &declaring]);
                }
                return false;
            }
            return true;
        }
        if is_super {
            return true;
        }
        let mut enclosing = 0;
        let mut class = self.containing_class(location);
        while class.is_some() {
            let symbol = self.get_symbol_of_declaration(class);
            let class_type = self.get_declared_type_of_symbol(symbol);
            enclosing = self.is_class_derived_from_declaring_classes(class_type, property, writing);
            if enclosing != 0 {
                break;
            }
            class = self.containing_class(class);
        }
        if enclosing == 0 {
            enclosing = self.get_enclosing_class_from_this_parameter(location);
            if enclosing != 0 {
                enclosing = self.is_class_derived_from_declaring_classes(enclosing, property, writing);
            }
            if flags & mf::STATIC != 0 || enclosing == 0 {
                if report {
                    let name = self.symbol_to_string(property);
                    let declaring = self.get_declaring_class(property).unwrap_or(containing);
                    let declaring = self.type_to_string(declaring);
                    self.error(error_node, d::Property_0_is_protected_and_only_accessible_within_class_1_and_its_subclasses, &[&name, &declaring]);
                }
                return false;
            }
        }
        if flags & mf::STATIC != 0 {
            return true;
        }
        if self.flags(containing) & tf::TYPE_PARAMETER != 0 {
            let is_this = self.type_parameter(containing).is_this_type;
            containing = if is_this {
                self.get_constraint_of_type_parameter(containing).unwrap_or(0)
            } else {
                self.get_base_constraint_of_type(containing)
            };
        }
        if containing == 0 || !self.has_base_type(containing, enclosing) {
            if report {
                let name = self.symbol_to_string(property);
                let enclosing = self.type_to_string(enclosing);
                let containing = if containing != 0 { self.type_to_string(containing) } else { Vec::new() };
                self.error(error_node, d::Property_0_is_protected_and_only_accessible_through_an_instance_of_class_1_This_is_an_instance_of_class_2, &[&name, &enclosing, &containing]);
            }
            return false;
        }
        true
    }

    /// The first of the properties behind a synthetic one for which `test` holds.
    fn any_underlying_property(&mut self, property: SymbolId, test: &mut dyn FnMut(&mut Self, SymbolId) -> bool) -> bool {
        if self.get_check_flags(property) & cf::SYNTHETIC != 0 {
            let containing = self.links(property).containing_type.expect("a synthetic property has a containing type");
            let name = self.symbol(property).name;
            for t in self.types_of(containing) {
                let inner = self.get_property_of_type(t, name);
                if inner != 0 && self.any_underlying_property(inner, test) {
                    return true;
                }
            }
            return false;
        }
        test(self, property)
    }

    fn symbol_has_non_method_declaration(&mut self, property: SymbolId) -> bool {
        self.any_underlying_property(property, &mut |c, p| c.symbol(p).flags & sf::METHOD == 0)
    }

    /// The class, or 0 where it does not derive from every class that declares a protected member.
    fn is_class_derived_from_declaring_classes(&mut self, class: TypeId, property: SymbolId, writing: bool) -> TypeId {
        let fails = self.any_underlying_property(property, &mut |c, p| {
            if c.get_declaration_modifier_flags_from_symbol(p, writing) & mf::PROTECTED == 0 {
                return false;
            }
            let declaring = c.get_declaring_class(p).unwrap_or(0);
            !c.has_base_type(class, declaring)
        });
        if fails {
            0
        } else {
            class
        }
    }

    fn is_class_instance_property(&mut self, declaration: Node) -> bool {
        if self.is_in_js_file(declaration) {
            self.unported("class instance properties in JavaScript");
        }
        let parent = self.parent(declaration);
        parent.is_some()
            && self.is_class_like(parent)
            && self.kind(declaration) == k::PROPERTY_DECLARATION
            && !self.has_modifier(declaration, mf::ACCESSOR)
    }

    /// `this.x`, or a binding of `this`'s property in a destructuring.
    fn is_this_access_of_property(&mut self, location: Node) -> bool {
        let kind = self.kind(location);
        if matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && self.kind(self.expression(location)) == k::THIS_KEYWORD
        {
            return true;
        }
        let parent = self.parent(location);
        if matches!(kind, k::SHORTHAND_PROPERTY_ASSIGNMENT | k::PROPERTY_ASSIGNMENT) {
            let outer = self.parent(parent);
            if self.kind(outer) == k::BINARY_EXPRESSION && self.operator(outer) == k::EQUALS_TOKEN {
                let right = self.child(outer, F::Right);
                if self.kind(right) == k::THIS_KEYWORD {
                    return true;
                }
            }
        }
        if parent.is_some() && self.kind(parent) == k::OBJECT_BINDING_PATTERN {
            let declaration = self.parent(parent);
            if self.kind(declaration) == k::VARIABLE_DECLARATION {
                let initializer = self.initializer(declaration);
                return initializer.is_some() && self.kind(initializer) == k::THIS_KEYWORD;
            }
        }
        false
    }

    fn is_node_used_during_class_initialization(&self, node: Node) -> bool {
        let mut current = node;
        while current.is_some() {
            let kind = self.kind(current);
            if kind == k::CONSTRUCTOR && !self.node_is_missing(self.body(current)) || kind == k::PROPERTY_DECLARATION {
                return true;
            }
            if self.is_class_like(current)
                || matches!(
                    kind,
                    k::FUNCTION_DECLARATION
                        | k::METHOD_DECLARATION
                        | k::GET_ACCESSOR
                        | k::SET_ACCESSOR
                        | k::FUNCTION_EXPRESSION
                        | k::ARROW_FUNCTION
                )
            {
                return false;
            }
            current = self.parent(current);
        }
        false
    }

    pub(crate) fn containing_class(&self, node: Node) -> Node {
        let id = u::containing_class(self.tree(node), node.id);
        self.at(node, id)
    }

    pub(crate) fn is_node_within_class(&self, node: Node, class: Node) -> bool {
        let mut current = self.containing_class(node);
        while current.is_some() {
            if current == class {
                return true;
            }
            current = self.containing_class(current);
        }
        false
    }

    fn get_enclosing_class_from_this_parameter(&mut self, node: Node) -> TypeId {
        let container = u::this_container(self.tree(node), node.id, false, false);
        let container = self.at(node, container);
        let mut this_type = 0;
        if container.is_some() && self.is_function_like(container) {
            let parameter = self.elements(container, F::Parameters).into_iter().next().filter(|&p| {
                let name = self.name(p);
                matches!(self.kind(name), k::IDENTIFIER | k::THIS_KEYWORD) && self.text_u16(name) == super::declared::utf16("this").as_slice()
            });
            if let Some(parameter) = parameter {
                let type_node = self.type_node(parameter);
                if type_node.is_some() {
                    this_type = self.get_type_from_type_node(type_node);
                }
            }
        }
        if this_type != 0 {
            if self.flags(this_type) & tf::TYPE_PARAMETER != 0 {
                this_type = self.get_constraint_of_type_parameter(this_type).unwrap_or(0);
            }
        } else if container.is_some() && self.is_function_like(container) {
            this_type = self.get_contextual_this_parameter_type(container).unwrap_or(0);
        }
        if this_type != 0 && self.object_flags(this_type) & (of::CLASS_OR_INTERFACE | of::REFERENCE) != 0 {
            return self.get_type_with_this_argument(this_type, 0, false);
        }
        0
    }

    pub(crate) fn is_js_literal_type(&mut self, t: TypeId) -> bool {
        if self.program.options.no_implicit_any() {
            return false;
        }
        if self.object_flags(t) & of::JS_LITERAL != 0 {
            return true;
        }
        if self.flags(t) & tf::UNION != 0 {
            for part in self.types_of(t) {
                if !self.is_js_literal_type(part) {
                    return false;
                }
            }
            return true;
        }
        if self.flags(t) & tf::INTERSECTION != 0 {
            for part in self.types_of(t) {
                if self.is_js_literal_type(part) {
                    return true;
                }
            }
            return false;
        }
        if self.flags(t) & tf::INSTANTIABLE != 0 {
            let constraint = self.get_resolved_base_constraint(t);
            return constraint != t && self.is_js_literal_type(constraint);
        }
        false
    }

    pub(crate) fn get_base_type_variable_of_class(&mut self, symbol: SymbolId) -> TypeId {
        let class = self.get_declared_type_of_symbol(symbol);
        let base = self.get_base_constructor_type_of_class(class);
        if self.flags(base) & tf::TYPE_VARIABLE != 0 {
            base
        } else if self.flags(base) & tf::INTERSECTION != 0 {
            self.types_of(base).into_iter().find(|&t| self.flags(t) & tf::TYPE_VARIABLE != 0).unwrap_or(0)
        } else {
            0
        }
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn get_type_of_property_in_base_class(&mut self, property: SymbolId) -> Option<TypeId> {
        let class = self.get_declaring_class(property)?;
        let base = *self.get_base_types(class).first()?;
        let name = self.symbol(property).name;
        self.get_type_of_property_of_type(base, name)
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn is_this_property_access_in_constructor(&mut self, node: Node, property: SymbolId) -> bool {
        let declaration = self.symbol(property).value_declaration;
        if declaration.is_some() && self.kind(declaration) == k::BINARY_EXPRESSION {
            self.unported("constructor declared properties");
        }
        let this_access = matches!(self.kind(node), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && self.kind(self.expression(node)) == k::THIS_KEYWORD;
        if !this_access || !self.is_auto_typed_property(property) {
            return false;
        }
        let container = u::this_container(self.tree(node), node.id, true, false);
        self.at(node, container) == self.get_declaring_constructor(property)
    }

    pub(crate) fn is_auto_typed_property(&mut self, property: SymbolId) -> bool {
        let declaration = self.symbol(property).value_declaration;
        declaration.is_some()
            && self.kind(declaration) == k::PROPERTY_DECLARATION
            && self.get_effective_type_annotation_node(declaration).is_none()
            && self.initializer(declaration).is_none()
            && (self.program.options.no_implicit_any() || self.is_in_js_file(declaration))
    }

    fn get_declaring_constructor(&mut self, property: SymbolId) -> Node {
        for declaration in self.symbol(property).declarations.clone() {
            let container = u::this_container(self.tree(declaration), declaration.id, false, false);
            let container = self.at(declaration, container);
            if container.is_some() && self.kind(container) == k::CONSTRUCTOR {
                return container;
            }
        }
        Node::NONE
    }
}
