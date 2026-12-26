//! Uses of a name before the block-scoped declaration it names.

use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf};

impl<'p> Checker<'p> {
    pub(crate) fn check_resolved_block_scoped_variable(&mut self, result: SymbolId, location: Node) {
        let flags = self.symbol(result).flags;
        if flags & (sf::FUNCTION | sf::FUNCTION_SCOPED_VARIABLE | sf::ASSIGNMENT) != 0 && flags & sf::CLASS != 0 {
            return;
        }
        let declarations = self.symbol(result).declarations.clone();
        let declaration = declarations.iter().copied().find(|&d| {
            u::is_block_or_catch_scoped(self.tree(d), d.id) || self.is_class_like(d) || self.kind(d) == k::ENUM_DECLARATION
        });
        let Some(declaration) = declaration else {
            panic!("checkResolvedBlockScopedVariable could not find block-scoped declaration")
        };
        if self.node_flags(declaration) & node_flags::AMBIENT != 0 || self.is_block_scoped_name_declared_before_use(declaration, location) {
            return;
        }
        let name = self.name_of_declaration(declaration);
        let text = self.declaration_name_to_string(name);
        let message = if flags & sf::BLOCK_SCOPED_VARIABLE != 0 {
            Some(d::Block_scoped_variable_0_used_before_its_declaration)
        } else if flags & sf::CLASS != 0 {
            Some(d::Class_0_used_before_its_declaration)
        } else if flags & sf::REGULAR_ENUM != 0 || self.program.options.isolated_modules {
            Some(d::Enum_0_used_before_its_declaration)
        } else {
            None
        };
        if let Some(message) = message {
            let index = self.error(location, message, &[&text]);
            let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&text]);
            self.diagnostics[index].related.push(related);
        }
    }

    fn enclosing_block_scope_container(&self, node: Node) -> Node {
        let mut current = self.parent(node);
        while current.is_some() {
            let is_scope = match self.kind(current) {
                k::SOURCE_FILE
                | k::CASE_BLOCK
                | k::CATCH_CLAUSE
                | k::MODULE_DECLARATION
                | k::FOR_STATEMENT
                | k::FOR_IN_STATEMENT
                | k::FOR_OF_STATEMENT
                | k::CONSTRUCTOR
                | k::METHOD_DECLARATION
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::FUNCTION_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::PROPERTY_DECLARATION
                | k::CLASS_STATIC_BLOCK_DECLARATION => true,
                k::BLOCK => {
                    let parent = self.parent(current);
                    !(self.is_function_like(parent) || self.kind(parent) == k::CLASS_STATIC_BLOCK_DECLARATION)
                }
                _ => false,
            };
            if is_scope {
                break;
            }
            current = self.parent(current);
        }
        current
    }

    fn is_immediately_invoked(&self, node: Node) -> bool {
        u::immediately_invoked_function_expression(self.tree(node), node.id) != 0
    }

    fn function_is_async_or_generator(&self, node: Node) -> bool {
        matches!(self.kind(node), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION)
            && self.child(node, F::AsteriskToken).is_some()
            || matches!(
                self.kind(node),
                k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION | k::ARROW_FUNCTION
            ) && self.has_modifier(node, mf::ASYNC)
    }

    fn is_same_scope_descendent_of(&self, initial: Node, parent: Node, stop_at: Node) -> bool {
        let mut current = initial;
        while current.is_some() {
            if current == parent {
                return true;
            }
            if current == stop_at
                || self.is_function_like(current)
                    && (!self.is_immediately_invoked(current) || self.function_is_async_or_generator(current))
            {
                return false;
            }
            current = self.parent(current);
        }
        false
    }

    fn ancestor_of_kind(&self, node: Node, kind: u16) -> Node {
        let mut current = node;
        while current.is_some() && self.kind(current) != kind {
            current = self.parent(current);
        }
        current
    }

    pub(crate) fn is_block_scoped_name_declared_before_use(&mut self, declaration: Node, usage: Node) -> bool {
        let container = self.enclosing_block_scope_container(declaration);
        if declaration.file != usage.file {
            let module = self.program.options.emit_module_kind() != 0;
            let either_module = self.is_external_module(declaration.file) || self.is_external_module(usage.file);
            // `outFile` is never set in the editor, so files are not ordered.
            let _ = (module, either_module);
            return true;
        }
        if self.node_flags(usage) & node_flags::JSDOC != 0 || self.is_in_type_query(usage) || self.is_in_ambient_or_type_node(usage) {
            return true;
        }
        let legacy = self.program.options.experimental_decorators;
        let this_property = {
            let parent = self.parent(usage);
            u::is_access_expression(self.tree(parent), parent.id) && self.kind(self.expression(parent)) == k::THIS_KEYWORD
        };
        if self.pos(declaration) <= self.pos(usage)
            && !(self.kind(declaration) == k::PROPERTY_DECLARATION
                && this_property
                && self.initializer(declaration).is_none()
                && self.child(declaration, F::ExclamationToken).is_none())
        {
            if self.kind(declaration) == k::BINDING_ELEMENT {
                let element = self.ancestor_of_kind(usage, k::BINDING_ELEMENT);
                if element.is_some() {
                    return self.ancestor_of_kind(element, k::BINDING_ELEMENT) != self.ancestor_of_kind(declaration, k::BINDING_ELEMENT)
                        || self.pos(declaration) < self.pos(element);
                }
                let variable = self.ancestor_of_kind(declaration, k::VARIABLE_DECLARATION);
                return self.is_block_scoped_name_declared_before_use(variable, usage);
            } else if self.kind(declaration) == k::VARIABLE_DECLARATION {
                return !self.is_immediately_used_in_initializer(declaration, usage, container);
            } else if self.is_class_like(declaration) {
                let mut current = usage;
                while current.is_some() && current != declaration {
                    if self.kind(current) == k::COMPUTED_PROPERTY_NAME {
                        if self.parent(self.parent(current)) == declaration {
                            break;
                        }
                    } else if !legacy && self.kind(current) == k::DECORATOR {
                        let target = self.parent(current);
                        let member = matches!(
                            self.kind(target),
                            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION
                        ) && self.parent(target) == declaration;
                        if target == declaration
                            || member
                            || self.kind(target) == k::PARAMETER && self.parent(self.parent(target)) == declaration
                        {
                            break;
                        }
                    }
                    current = self.parent(current);
                }
                if current.is_none() || current == declaration {
                    return true;
                }
                if !legacy && self.kind(current) == k::DECORATOR {
                    let mut node = usage;
                    while node.is_some() && node != current {
                        if self.is_function_like(node) && !self.is_immediately_invoked(node) {
                            return true;
                        }
                        node = self.parent(node);
                    }
                }
                return false;
            } else if self.kind(declaration) == k::PROPERTY_DECLARATION {
                return !self.is_property_immediately_referenced_within_declaration(declaration, usage, false);
            } else if u::is_parameter_property_declaration(self.tree(declaration), declaration.id, self.parent(declaration).id) {
                return !(self.program.options.emit_standard_class_fields()
                    && self.containing_class_of(declaration) == self.containing_class_of(usage)
                    && self.is_used_in_function_or_instance_property(usage, declaration, container));
            }
            return true;
        }
        let parent = self.parent(usage);
        if self.kind(parent) == k::EXPORT_SPECIFIER
            || self.kind(parent) == k::EXPORT_ASSIGNMENT && self.is_export_equals(parent)
        {
            return true;
        }
        if self.kind(usage) == k::EXPORT_ASSIGNMENT && self.is_export_equals(usage) {
            return true;
        }
        if self.is_used_in_function_or_instance_property(usage, declaration, container) {
            if self.program.options.emit_standard_class_fields()
                && self.containing_class_of(declaration).is_some()
                && (self.kind(declaration) == k::PROPERTY_DECLARATION
                    || u::is_parameter_property_declaration(self.tree(declaration), declaration.id, self.parent(declaration).id))
            {
                return !self.is_property_immediately_referenced_within_declaration(declaration, usage, true);
            }
            return true;
        }
        false
    }

    fn containing_class_of(&self, node: Node) -> Node {
        let id = u::containing_class(self.tree(node), node.id);
        self.at(node, id)
    }

    pub(crate) fn is_export_equals(&self, node: Node) -> bool {
        self.tree(node).node(node.id).bits & rustaco_ts_syntax::ast::bits::EXPORT_EQUALS != 0
    }

    fn is_immediately_used_in_initializer(&mut self, declaration: Node, usage: Node, container: Node) -> bool {
        let statement = self.parent(self.parent(declaration));
        if matches!(self.kind(statement), k::VARIABLE_STATEMENT | k::FOR_STATEMENT | k::FOR_OF_STATEMENT)
            && self.is_same_scope_descendent_of(usage, declaration, container)
        {
            return true;
        }
        matches!(self.kind(statement), k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT) && {
            let expression = self.expression(statement);
            self.is_same_scope_descendent_of(usage, expression, container)
        }
    }

    fn is_used_in_function_or_instance_property(&mut self, usage: Node, declaration: Node, container: Node) -> bool {
        let mut current = usage;
        while current.is_some() {
            if current == container {
                return false;
            }
            if self.is_function_like(current) {
                if !self.is_immediately_invoked(current) {
                    return true;
                }
            } else if self.kind(current) == k::CLASS_STATIC_BLOCK_DECLARATION {
                if self.pos(declaration) < self.pos(usage) {
                    return true;
                }
            } else {
                let parent = self.parent(current);
                if parent.is_some() && self.kind(parent) == k::PROPERTY_DECLARATION && self.initializer(parent) == current {
                    if u::is_static(self.tree(parent), parent.id) {
                        if self.kind(declaration) == k::METHOD_DECLARATION {
                            return true;
                        }
                        if self.kind(declaration) == k::PROPERTY_DECLARATION
                            && self.containing_class_of(usage) == self.containing_class_of(declaration)
                            && matches!(self.kind(self.name(declaration)), k::IDENTIFIER | k::PRIVATE_IDENTIFIER)
                        {
                            let class = self.parent(declaration);
                            if self.members_of(class).iter().any(|&m| self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION) {
                                self.unported("properties initialized in static blocks");
                            }
                        }
                    } else {
                        let instance = self.kind(declaration) == k::PROPERTY_DECLARATION
                            && !u::is_static(self.tree(declaration), declaration.id);
                        if !instance || self.containing_class_of(usage) != self.containing_class_of(declaration) {
                            return true;
                        }
                    }
                }
                if parent.is_some() && self.kind(parent) == k::DECORATOR && self.expression(parent) == current {
                    let target = self.parent(parent);
                    if self.kind(target) == k::PARAMETER {
                        let class = self.parent(self.parent(target));
                        return self.is_used_in_function_or_instance_property(class, declaration, container);
                    }
                    if self.kind(target) == k::METHOD_DECLARATION {
                        let class = self.parent(target);
                        return self.is_used_in_function_or_instance_property(class, declaration, container);
                    }
                }
            }
            current = self.parent(current);
        }
        false
    }

    fn is_property_immediately_referenced_within_declaration(
        &mut self,
        declaration: Node,
        usage: Node,
        stop_at_any_property: bool,
    ) -> bool {
        if self.end(usage) > self.end(declaration) {
            return false;
        }
        let mut current = usage;
        while current.is_some() && current != declaration {
            match self.kind(current) {
                k::ARROW_FUNCTION => return false,
                k::PROPERTY_DECLARATION => {
                    let parent_property = u::is_parameter_property_declaration(self.tree(declaration), declaration.id, self.parent(declaration).id);
                    let same_class = self.kind(declaration) == k::PROPERTY_DECLARATION && self.parent(current) == self.parent(declaration)
                        || parent_property && self.parent(current) == self.parent(self.parent(declaration));
                    if !(stop_at_any_property && same_class) {
                        return false;
                    }
                    break;
                }
                k::BLOCK => {
                    if matches!(self.kind(self.parent(current)), k::GET_ACCESSOR | k::METHOD_DECLARATION | k::SET_ACCESSOR) {
                        return false;
                    }
                }
                _ => {}
            }
            current = self.parent(current);
        }
        true
    }
}
