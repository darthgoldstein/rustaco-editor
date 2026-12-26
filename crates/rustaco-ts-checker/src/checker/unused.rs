//! `checkUnusedIdentifiers`: declarations that nothing reads.

use indexmap::IndexMap;
use rustaco_ts_syntax::ast::flags as node_flags;
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::diagnostics::Diagnostic;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf};

/// `UnusedKind`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnusedKind {
    Local,
    Parameter,
}

/// A diagnostic about an unused declaration, and the node that tells whether it counts.
pub(crate) struct Unused {
    pub containing: Node,
    pub kind: UnusedKind,
    pub diagnostic: Diagnostic,
}

impl<'p> Checker<'p> {
    /// The unused declarations of a checked file, in the order TypeScript reports them.
    pub(crate) fn unused_identifiers(&mut self, file: u32) -> Vec<Unused> {
        let mut out = Vec::new();
        let nodes = self.potentially_unused.get(&file).cloned().unwrap_or_default();
        for node in nodes {
            match self.kind(node) {
                k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                    self.check_unused_class_members(node, &mut out);
                    self.check_unused_type_parameters(node, &mut out);
                }
                k::SOURCE_FILE | k::MODULE_DECLARATION | k::BLOCK | k::CASE_BLOCK | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                    self.check_unused_locals_and_parameters(node, &mut out);
                }
                k::CONSTRUCTOR | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::ARROW_FUNCTION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                    if self.child(node, F::Body).is_some() {
                        self.check_unused_locals_and_parameters(node, &mut out);
                    }
                    self.check_unused_type_parameters(node, &mut out);
                }
                k::METHOD_SIGNATURE | k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::TYPE_ALIAS_DECLARATION | k::INTERFACE_DECLARATION => {
                    self.check_unused_type_parameters(node, &mut out);
                }
                k::INFER_TYPE => self.check_unused_infer_type_parameter(node, &mut out),
                _ => self.unported("unused identifiers of this node"),
            }
        }
        out
    }

    /// Adds the unused declarations that the options make errors.
    pub(crate) fn check_unused_identifiers(&mut self, file: u32) {
        for unused in self.unused_identifiers(file) {
            if !self.contains_parse_error(unused.containing) && self.unused_is_error(&unused) {
                self.add_diagnostic(unused.diagnostic);
            }
        }
    }

    pub(crate) fn unused_is_error(&self, unused: &Unused) -> bool {
        self.node_flags(unused.containing) & node_flags::AMBIENT == 0
            && match unused.kind {
                UnusedKind::Local => self.program.options.no_unused_locals,
                UnusedKind::Parameter => self.program.options.no_unused_parameters,
            }
    }

    pub(crate) fn contains_parse_error(&self, node: Node) -> bool {
        fn walk(tree: &rustaco_ts_syntax::ast::Tree, id: u32) -> bool {
            tree.flags(id) & node_flags::THIS_NODE_HAS_ERROR != 0 || tree.for_each_child(id, &mut |child| walk(tree, child))
        }
        walk(self.tree(node), node.id)
    }

    fn unused_diagnostic(&mut self, out: &mut Vec<Unused>, containing: Node, kind: UnusedKind, at: Node, message: Message, args: &[&[u16]]) {
        let diagnostic = self.diagnostic_for_node(at, message, args);
        out.push(Unused { containing, kind, diagnostic });
    }

    fn referenced_meanings(&self, symbol: SymbolId) -> u32 {
        let links = &self.symbol(symbol).links;
        if links.is_referenced {
            !0
        } else {
            links.referenced
        }
    }

    fn check_unused_class_members(&mut self, node: Node, out: &mut Vec<Unused>) {
        for member in self.elements(node, F::Members) {
            match self.kind(member) {
                k::METHOD_DECLARATION | k::PROPERTY_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                    let symbol = self.get_symbol_of_declaration(member);
                    if self.kind(member) == k::SET_ACCESSOR && self.symbol(symbol).flags & sf::GET_ACCESSOR != 0 {
                        continue;
                    }
                    let name = self.name(member);
                    if self.referenced_meanings(symbol) == 0
                        && (self.modifier_flags(member) & mf::PRIVATE != 0 || name.is_some() && self.kind(name) == k::PRIVATE_IDENTIFIER)
                        && self.node_flags(member) & node_flags::AMBIENT == 0
                    {
                        let text = self.symbol_to_string(symbol);
                        self.unused_diagnostic(out, member, UnusedKind::Local, name, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                    }
                }
                k::CONSTRUCTOR => {
                    for parameter in self.parameters_of(member) {
                        let symbol = self.node_symbol(parameter);
                        if self.referenced_meanings(symbol) == 0 && self.has_modifier(parameter, mf::PRIVATE) {
                            let name = self.name(parameter);
                            let text = self.symbol_name(symbol);
                            self.unused_diagnostic(out, parameter, UnusedKind::Local, name, d::Property_0_is_declared_but_its_value_is_never_read, &[&text]);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn is_type_parameter_unused(&mut self, parameter: Node) -> bool {
        let symbol = self.node_symbol(parameter);
        let merged = self.get_merged_symbol(symbol);
        let name = self.name(parameter);
        self.referenced_meanings(merged) & sf::TYPE_PARAMETER == 0 && !self.starts_with_underscore(name)
    }

    fn starts_with_underscore(&self, name: Node) -> bool {
        name.is_some() && self.kind(name) == k::IDENTIFIER && self.text_u16(name).first() == Some(&95)
    }

    fn check_unused_infer_type_parameter(&mut self, node: Node, out: &mut Vec<Unused>) {
        let parameter = self.child(node, F::TypeParameter);
        if self.is_type_parameter_unused(parameter) {
            let name = self.name(parameter);
            let text = self.text_u16(name).to_vec();
            self.unused_diagnostic(out, node, UnusedKind::Parameter, node, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
        }
    }

    fn check_unused_type_parameters(&mut self, node: Node, out: &mut Vec<Unused>) {
        let symbol = self.get_symbol_of_declaration(node);
        if self.symbol(symbol).declarations.last() != Some(&node) {
            return;
        }
        let parameters = self.elements(node, F::TypeParameters);
        let mut reported_parents = Vec::new();
        for &parameter in &parameters {
            if !self.is_type_parameter_unused(parameter) {
                continue;
            }
            let name = self.name(parameter);
            let text = self.text_u16(name).to_vec();
            let parent = self.parent(parameter);
            let all_unused = self.kind(parent) != k::INFER_TYPE && parameters.iter().all(|&p| self.is_type_parameter_unused(p));
            if !all_unused {
                self.unused_diagnostic(out, parameter, UnusedKind::Parameter, parameter, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
            } else if !reported_parents.contains(&parent) {
                reported_parents.push(parent);
                // The list with its angle brackets.
                let Some((pos, end)) = self.tree(parent).list(parent.id, F::TypeParameters).map(|l| (l.pos, l.end)) else {
                    continue;
                };
                let source = self.source(parent);
                let start = (pos - 1).max(0) as u32;
                let end = (rustaco_ts_syntax::chars::skip_trivia(source, end as usize) + 1).min(source.len()) as u32;
                let (message, args): (Message, Vec<&[u16]>) = if parameters.len() == 1 {
                    (d::_0_is_declared_but_its_value_is_never_read, vec![&text])
                } else {
                    (d::All_type_parameters_are_unused, vec![])
                };
                let chain = crate::diagnostics::MessageChain::new(message, &args);
                let diagnostic = Diagnostic::new(Some(parent.file as usize), start, end - start, chain);
                out.push(Unused { containing: parameter, kind: UnusedKind::Parameter, diagnostic });
            }
        }
    }

    fn is_valid_unused_local_declaration(&mut self, declaration: Node) -> bool {
        let name = self.name(declaration);
        if self.kind(declaration) == k::BINDING_ELEMENT {
            if self.kind(self.parent(declaration)) == k::OBJECT_BINDING_PATTERN {
                return self.child(declaration, F::PropertyName).is_some() && self.starts_with_underscore(name);
            }
            return self.starts_with_underscore(name);
        }
        self.is_ambient_module(declaration)
            || (self.kind(declaration) == k::VARIABLE_DECLARATION
                && matches!(self.kind(self.parent(self.parent(declaration))), k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT)
                || self.is_imported_declaration(declaration))
                && self.starts_with_underscore(name)
    }

    fn is_imported_declaration(&self, node: Node) -> bool {
        matches!(self.kind(node), k::IMPORT_CLAUSE | k::IMPORT_SPECIFIER | k::NAMESPACE_IMPORT)
    }

    fn binding_name_text(&mut self, mut name: Node) -> Vec<u16> {
        while matches!(self.kind(name), k::ARRAY_BINDING_PATTERN | k::OBJECT_BINDING_PATTERN) {
            let Some(&first) = self.elements(name, F::Elements).first() else {
                break;
            };
            name = self.name(first);
        }
        self.text_u16(name).to_vec()
    }

    fn root_parameter(&self, node: Node) -> Node {
        let root = self.at(node, rustaco_ts_syntax::utilities::root_declaration(self.tree(node), node.id));
        if self.kind(root) == k::PARAMETER {
            root
        } else {
            Node::NONE
        }
    }

    fn check_unused_locals_and_parameters(&mut self, node: Node, out: &mut Vec<Unused>) {
        let mut imports: IndexMap<Node, Vec<Node>> = IndexMap::new();
        let mut destructures: IndexMap<Node, Vec<Node>> = IndexMap::new();
        let mut variables: IndexMap<Node, Vec<Node>> = IndexMap::new();
        let locals = self.node_locals(node);
        for (_, local) in self.table_entries(locals) {
            let flags = self.symbol(local).flags;
            let referenced = self.referenced_meanings(local);
            let skip = if flags & sf::TYPE_PARAMETER != 0 {
                !(flags & sf::VARIABLE != 0 && referenced & sf::VARIABLE == 0)
            } else {
                referenced != 0 || self.symbol(local).export_symbol != 0
            };
            if skip {
                continue;
            }
            for declaration in self.symbol(local).declarations.clone() {
                if self.is_valid_unused_local_declaration(declaration) {
                    continue;
                }
                let parent = self.parent(declaration);
                if self.is_imported_declaration(declaration) {
                    let clause = match self.kind(declaration) {
                        k::IMPORT_CLAUSE => declaration,
                        k::NAMESPACE_IMPORT => parent,
                        _ => self.parent(parent),
                    };
                    imports.entry(clause).or_default().push(declaration);
                } else if self.kind(declaration) == k::BINDING_ELEMENT && self.kind(parent) == k::OBJECT_BINDING_PATTERN {
                    let last = self.elements(parent, F::Elements).last().copied().unwrap_or(Node::NONE);
                    if declaration == last || self.child(last, F::DotDotDotToken).is_none() {
                        destructures.entry(parent).or_default().push(declaration);
                    }
                } else if self.kind(declaration) == k::VARIABLE_DECLARATION {
                    let block_scope = self.combined_node_flags(declaration) & 7;
                    let name = self.name_of_declaration(declaration);
                    if (block_scope != 4 && block_scope != 6) || name.is_none() || !self.starts_with_underscore(name) {
                        variables.entry(parent).or_default().push(declaration);
                    }
                } else {
                    let value = self.symbol(local).value_declaration;
                    let parameter = if value.is_some() { self.root_parameter(value) } else { Node::NONE };
                    let name = if value.is_some() { self.name_of_declaration(value) } else { Node::NONE };
                    let text = self.symbol_name(local);
                    if parameter.is_some() && name.is_some() {
                        let owner = self.parent(parameter);
                        let is_property = rustaco_ts_syntax::utilities::is_parameter_property_declaration(self.tree(parameter), parameter.id, owner.id);
                        if !is_property && !self.is_this_parameter(parameter) && !self.starts_with_underscore(name) {
                            if self.kind(declaration) == k::BINDING_ELEMENT && self.kind(parent) == k::ARRAY_BINDING_PATTERN {
                                destructures.entry(parent).or_default().push(declaration);
                            } else {
                                self.unused_diagnostic(out, parameter, UnusedKind::Parameter, name, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                            }
                        }
                    } else {
                        let at = self.name_of_declaration(declaration);
                        let at = if at.is_some() { at } else { declaration };
                        let message = if self.is_type_declaration(declaration) {
                            d::_0_is_declared_but_never_used
                        } else {
                            d::_0_is_declared_but_its_value_is_never_read
                        };
                        self.unused_diagnostic(out, declaration, UnusedKind::Local, at, message, &[&text]);
                    }
                }
            }
        }
        for (clause, unused) in imports {
            let declaration = self.parent(clause);
            let name = self.name(clause);
            let bindings = self.child(clause, F::NamedBindings);
            let count = usize::from(name.is_some())
                + match self.kind(bindings) {
                    k::UNKNOWN => 0,
                    k::NAMESPACE_IMPORT => 1,
                    _ => self.elements(bindings, F::Elements).len(),
                };
            if count == unused.len() {
                if unused.len() == 1 {
                    let name = self.name(unused[0]);
                    let text = self.text_u16(name).to_vec();
                    self.unused_diagnostic(out, declaration, UnusedKind::Local, declaration, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                } else {
                    self.unused_diagnostic(out, declaration, UnusedKind::Local, declaration, d::All_imports_in_import_declaration_are_unused, &[]);
                }
            } else {
                for unused in unused {
                    let name = self.name(unused);
                    let text = self.text_u16(name).to_vec();
                    let at = if name.is_some() { name } else { unused };
                    let message = if self.is_type_declaration(unused) {
                        d::_0_is_declared_but_never_used
                    } else {
                        d::_0_is_declared_but_its_value_is_never_read
                    };
                    self.unused_diagnostic(out, unused, UnusedKind::Local, at, message, &[&text]);
                }
            }
        }
        for (pattern, elements) in destructures {
            let owner = self.parent(pattern);
            let kind = if self.root_parameter(owner).is_some() { UnusedKind::Parameter } else { UnusedKind::Local };
            if self.elements(pattern, F::Elements).len() == elements.len() {
                if elements.len() == 1
                    && self.kind(owner) == k::VARIABLE_DECLARATION
                    && self.kind(self.parent(owner)) == k::VARIABLE_DECLARATION_LIST
                {
                    let list = self.parent(owner);
                    variables.entry(list).or_default().push(owner);
                } else if elements.len() == 1 {
                    let name = self.name(elements[0]);
                    let text = self.binding_name_text(name);
                    self.unused_diagnostic(out, pattern, kind, pattern, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                } else {
                    self.unused_diagnostic(out, pattern, kind, pattern, d::All_destructured_elements_are_unused, &[]);
                }
            } else {
                for element in elements {
                    let name = self.name(element);
                    let text = self.binding_name_text(name);
                    self.unused_diagnostic(out, element, kind, element, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                }
            }
        }
        for (list, declarations) in variables {
            if self.elements(list, F::Declarations).len() == declarations.len() {
                if declarations.len() == 1 {
                    let name = self.name(declarations[0]);
                    let text = self.binding_name_text(name);
                    self.unused_diagnostic(out, list, UnusedKind::Local, name, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                } else {
                    let statement = self.parent(list);
                    let at = if self.kind(statement) == k::VARIABLE_STATEMENT { statement } else { list };
                    self.unused_diagnostic(out, list, UnusedKind::Local, at, d::All_variables_are_unused, &[]);
                }
            } else {
                for declaration in declarations {
                    let name = self.name(declaration);
                    let text = self.binding_name_text(name);
                    self.unused_diagnostic(out, declaration, UnusedKind::Local, declaration, d::_0_is_declared_but_its_value_is_never_read, &[&text]);
                }
            }
        }
    }

    /// `checkPotentialUncheckedRenamedBindingElementsInTypes`.
    pub(crate) fn check_renamed_binding_elements_in_types(&mut self) {
        for node in self.renamed_binding_elements_in_types.clone() {
            let symbol = self.get_symbol_of_declaration(node);
            if symbol != 0 && self.referenced_meanings(symbol) != 0 {
                continue;
            }
            let mut wrapping = self.parent(self.parent(node));
            while self.kind(wrapping) == k::BINDING_ELEMENT {
                wrapping = self.parent(self.parent(wrapping));
            }
            let name = self.name(node);
            let property = self.child(node, F::PropertyName);
            let name_text = self.declaration_name_to_string(name);
            let property_text = self.declaration_name_to_string(property);
            let mut diagnostic = self.diagnostic_for_node(name, d::_0_is_an_unused_renaming_of_1_Did_you_intend_to_use_it_as_a_type_annotation, &[&name_text, &property_text]);
            if self.type_node(wrapping).is_none() {
                let chain = crate::diagnostics::MessageChain::new(d::We_can_only_write_a_type_for_0_by_adding_a_type_for_the_entire_parameter_here, &[&property_text]);
                let end = self.end(wrapping);
                diagnostic.related.push(Diagnostic::new(Some(wrapping.file as usize), end, 0, chain));
            }
            self.add_diagnostic(diagnostic);
        }
        self.renamed_binding_elements_in_types.clear();
    }
}
