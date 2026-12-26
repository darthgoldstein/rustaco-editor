//! The checks of classes and interfaces.

use rustaco_ts_syntax::ast::{flags as node_flags, Atom};
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;
use std::collections::HashMap;

use super::data::*;
use super::declared::utf16;
use super::data::empty_list;
use super::Checker;
use crate::diagnostics::MessageChain;
use crate::generated::flags::{check_flags as cf, modifier_flags as mf, symbol_flags as sf, type_flags as tf};

/// What a class member declaration adds to the names of its class.
mod meaning {
    pub const GET: u32 = 1;
    pub const SET: u32 = 2;
    pub const PROPERTY: u32 = GET | SET;
    pub const METHOD: u32 = 8;
    pub const PRIVATE_STATIC: u32 = 16;
}

impl<'p> Checker<'p> {
    pub(crate) fn check_class_expression(&mut self, node: Node) -> TypeId {
        self.check_class_like_declaration(node);
        self.check_node_deferred(node);
        if self.name(node).is_none() && self.program.options.emit_script_target() < 9 {
            self.check_external_emit_helpers(node);
        }
        let symbol = self.get_symbol_of_declaration(node);
        self.get_type_of_symbol(symbol)
    }

    pub(crate) fn check_class_expression_deferred(&mut self, node: Node) {
        for member in self.elements(node, F::Members) {
            self.check_source_element(member);
        }
        self.register_for_unused_identifiers_check(node);
    }

    pub(crate) fn check_class_declaration(&mut self, node: Node) {
        if self.program.options.experimental_decorators {
            let first = self.elements(node, F::Modifiers).into_iter().find(|&m| self.kind(m) == k::DECORATOR);
            if let Some(decorator) = first {
                let conflict = self
                    .elements(node, F::Members)
                    .into_iter()
                    .any(|p| self.has_static_modifier(p) && self.is_private_identifier_class_element_declaration(p));
                if conflict {
                    self.grammar_error_on_node(decorator, d::Class_decorators_can_t_be_used_with_static_private_identifier_Consider_removing_the_experimental_decorator, &[]);
                }
            }
        }
        if self.name(node).is_none() && !self.has_modifier(node, mf::DEFAULT) {
            self.grammar_error_on_first_token(node, d::A_class_declaration_without_the_default_modifier_must_have_a_name);
        }
        self.check_class_like_declaration(node);
        for member in self.elements(node, F::Members) {
            self.check_source_element(member);
        }
        self.register_for_unused_identifiers_check(node);
    }

    fn has_static_modifier(&self, node: Node) -> bool {
        self.has_modifier(node, mf::STATIC) || self.kind(node) == k::CLASS_STATIC_BLOCK_DECLARATION
    }

    fn heritage_types(&self, node: Node, token: u16) -> Option<Vec<Node>> {
        self.elements(node, F::HeritageClauses)
            .into_iter()
            .find(|&c| u32::from(self.tree(c).node(c.id).aux as u16) == u32::from(token))
            .map(|c| self.elements(c, F::Types))
    }

    fn check_class_like_declaration(&mut self, node: Node) {
        self.check_grammar_class_like_declaration(node);
        self.check_decorators(node);
        let name = self.name(node);
        self.check_collisions_for_declaration_name(node, name);
        let type_parameters = self.elements(node, F::TypeParameters);
        self.check_type_parameters(&type_parameters);
        self.check_exports_on_merged_declarations(node);
        let symbol = self.get_symbol_of_declaration(node);
        let t = self.get_declared_type_of_symbol(symbol);
        let type_with_this = self.get_type_with_this_argument(t, 0, false);
        let static_type = self.get_type_of_symbol(symbol);
        self.check_type_parameter_lists_identical(symbol);
        self.check_function_or_constructor_symbol(symbol);
        self.check_class_for_duplicate_declarations(node);
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        if !ambient {
            self.check_class_for_static_property_name_conflicts(node);
        }
        let base_type_node = self.get_effective_base_type_node(node);
        if base_type_node.is_some() {
            for argument in self.elements(base_type_node, F::TypeArguments) {
                self.check_source_element(argument);
            }
            if self.program.options.emit_script_target() < 2 {
                let parent = self.parent(base_type_node);
                self.check_external_emit_helpers(parent);
            }
            let base_types = self.get_base_types(t);
            if let Some(&base_type) = base_types.first() {
                let base_constructor_type = self.get_base_constructor_type_of_class(t);
                let static_base_type = self.get_apparent_type(base_constructor_type);
                self.check_base_type_accessibility(static_base_type, base_type_node);
                let expression = self.expression(base_type_node);
                self.check_source_element(expression);
                let arguments = self.elements(base_type_node, F::TypeArguments);
                if !arguments.is_empty() {
                    for &argument in &arguments {
                        self.check_source_element(argument);
                    }
                    for constructor in self.get_constructors_for_type_arguments(static_base_type, arguments.len()) {
                        let parameters: Vec<TypeId> =
                            self.signatures[constructor as usize].type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
                        if !self.check_type_argument_constraints(base_type_node, &parameters) {
                            break;
                        }
                    }
                }
                let this_type = self.object(t).this_type;
                let base_with_this = self.get_type_with_this_argument(base_type, this_type, false);
                if !self.check_type_assignable_to(type_with_this, base_with_this, Node::NONE, None) {
                    self.issue_member_specific_error(node, type_with_this, base_with_this, d::Class_0_incorrectly_extends_base_class_1);
                } else {
                    let target = self.get_type_without_signatures(static_base_type);
                    let error_node = if name.is_some() { name } else { node };
                    self.check_type_assignable_to(static_type, target, error_node, Some(d::Class_static_side_0_incorrectly_extends_base_class_static_side_1));
                }
                if self.flags(base_constructor_type) & tf::TYPE_VARIABLE != 0 {
                    let error_node = if name.is_some() { name } else { node };
                    if !self.is_mixin_constructor_type(static_type) {
                        self.error(error_node, d::A_mixin_class_must_have_a_constructor_with_a_single_rest_parameter_of_type_any, &[]);
                    } else {
                        let signatures = self.get_signatures_of_type(base_constructor_type, true);
                        let has_abstract = signatures.iter().any(|&s| self.signatures[s as usize].flags & 4 != 0);
                        if has_abstract && !self.has_modifier(node, mf::ABSTRACT) {
                            self.error(error_node, d::A_mixin_class_that_extends_from_a_type_variable_containing_an_abstract_construct_signature_must_also_be_declared_abstract, &[]);
                        }
                    }
                }
                let static_symbol = self.ty(static_base_type).symbol;
                if !(static_symbol != 0 && self.symbol(static_symbol).flags & sf::CLASS != 0)
                    && self.flags(base_constructor_type) & tf::TYPE_VARIABLE == 0
                {
                    let arguments = self.elements(base_type_node, F::TypeArguments);
                    let constructors = self.get_instantiated_constructors_for_type_arguments(static_base_type, &arguments, base_type_node);
                    let mut differs = false;
                    for signature in constructors {
                        let returned = self.get_return_type_of_signature(signature);
                        if !self.is_type_identical_to(returned, base_type) {
                            differs = true;
                            break;
                        }
                    }
                    if differs {
                        self.error(expression, d::Base_constructors_must_all_have_the_same_return_type, &[]);
                    }
                }
                self.check_kinds_of_property_member_overrides(t, base_type);
            }
        }
        self.check_members_for_override_modifier(node, t, type_with_this, static_type);
        let implemented = self.heritage_types(node, k::IMPLEMENTS_KEYWORD);
        if let Some(implemented) = implemented {
            for reference in implemented {
                let expression = self.expression(reference);
                if !u::is_entity_name_expression(self.tree(expression), expression.id) || self.node_flags(expression) & node_flags::OPTIONAL_CHAIN != 0 {
                    self.error(expression, d::A_class_can_only_implement_an_identifier_Slashqualified_name_with_optional_type_arguments, &[]);
                }
                self.check_type_reference_node(reference);
                let implemented_type = self.get_type_from_type_node(reference);
                let implemented_type = self.get_reduced_type(implemented_type);
                if !self.is_error_type(implemented_type) {
                    if self.is_valid_base_type(implemented_type) {
                        let target_symbol = self.ty(implemented_type).symbol;
                        let message = if target_symbol != 0 && self.symbol(target_symbol).flags & sf::CLASS != 0 {
                            d::Class_0_incorrectly_implements_class_1_Did_you_mean_to_extend_1_and_inherit_its_members_as_a_subclass
                        } else {
                            d::Class_0_incorrectly_implements_interface_1
                        };
                        let this_type = self.object(t).this_type;
                        let base_with_this = self.get_type_with_this_argument(implemented_type, this_type, false);
                        if !self.check_type_assignable_to(type_with_this, base_with_this, Node::NONE, None) {
                            self.issue_member_specific_error(node, type_with_this, base_with_this, message);
                        }
                    } else {
                        self.error(reference, d::A_class_can_only_implement_an_object_type_or_intersection_of_object_types_with_statically_known_members, &[]);
                    }
                }
            }
        }
        self.check_index_constraints(t, symbol, false);
        self.check_index_constraints(static_type, symbol, true);
        self.check_type_for_duplicate_index_signatures(node);
        self.check_property_initialization(node);
    }

    // Grammar.

    fn check_grammar_class_like_declaration(&mut self, node: Node) -> bool {
        self.check_grammar_class_declaration_heritage_clauses(node) || self.check_grammar_type_parameter_list(node)
    }

    fn check_grammar_heritage_clause(&mut self, node: Node) -> bool {
        if self.check_grammar_for_disallowed_trailing_comma(node, F::Types, d::Trailing_comma_not_allowed) {
            return true;
        }
        let types = self.elements(node, F::Types);
        if types.is_empty() {
            if let Some((pos, _, _)) = self.list_info(node, F::Types) {
                let token = self.tree(node).node(node.id).aux as u16;
                let text = utf16(if token == k::EXTENDS_KEYWORD { "extends" } else { "implements" });
                return self.grammar_error_at_with(node, pos, 0, d::_0_list_cannot_be_empty, &[&text]);
            }
        }
        for t in types {
            if self.kind(t) == k::EXPRESSION_WITH_TYPE_ARGUMENTS
                && self.kind(self.expression(t)) == k::IMPORT_KEYWORD
                && self.has_list(t, F::TypeArguments)
            {
                return self.grammar_error_on_node(t, d::This_use_of_import_is_invalid_import_calls_can_be_written_but_they_must_have_parentheses_and_cannot_have_type_arguments, &[]);
            }
            if self.check_grammar_type_arguments(t) {
                return true;
            }
        }
        false
    }

    fn check_grammar_class_declaration_heritage_clauses(&mut self, node: Node) -> bool {
        let mut seen_extends = false;
        let mut seen_implements = false;
        if !self.check_grammar_modifiers(node) {
            for clause in self.elements(node, F::HeritageClauses) {
                if self.tree(clause).node(clause.id).aux as u16 == k::EXTENDS_KEYWORD {
                    if seen_extends {
                        return self.grammar_error_on_first_token(clause, d::extends_clause_already_seen);
                    }
                    if seen_implements {
                        return self.grammar_error_on_first_token(clause, d::extends_clause_must_precede_implements_clause);
                    }
                    let types = self.elements(clause, F::Types);
                    if types.len() > 1 {
                        return self.grammar_error_on_first_token(types[1], d::Classes_can_only_extend_a_single_class);
                    }
                    seen_extends = true;
                } else {
                    if seen_implements {
                        return self.grammar_error_on_first_token(clause, d::implements_clause_already_seen);
                    }
                    seen_implements = true;
                }
                self.check_grammar_heritage_clause(clause);
            }
        }
        false
    }

    fn check_grammar_interface_declaration(&mut self, node: Node) -> bool {
        let mut seen_extends = false;
        for clause in self.elements(node, F::HeritageClauses) {
            if self.tree(clause).node(clause.id).aux as u16 == k::EXTENDS_KEYWORD {
                if seen_extends {
                    return self.grammar_error_on_first_token(clause, d::extends_clause_already_seen);
                }
                seen_extends = true;
            } else {
                return self.grammar_error_on_first_token(clause, d::Interface_declaration_cannot_have_implements_clause);
            }
            self.check_grammar_heritage_clause(clause);
        }
        false
    }

    // Names.

    fn check_class_for_duplicate_declarations(&mut self, node: Node) {
        let mut instance: HashMap<Atom, u32> = HashMap::new();
        let mut statics: HashMap<Atom, u32> = HashMap::new();
        let mut privates: HashMap<Atom, u32> = HashMap::new();
        for member in self.elements(node, F::Members) {
            if self.kind(member) == k::CONSTRUCTOR {
                for parameter in self.elements(member, F::Parameters) {
                    let name = self.name(parameter);
                    if u::is_parameter_property_declaration(self.tree(parameter), parameter.id, member.id) && !u::is_binding_pattern(self.tree(name), name.id) {
                        let text = self.text(name);
                        self.add_class_member_name(&mut instance, name, text, meaning::PROPERTY);
                    }
                }
                continue;
            }
            let is_static = self.has_static_modifier(member);
            let name = self.name(member);
            if name.is_none() {
                continue;
            }
            let private = self.kind(name) == k::PRIVATE_IDENTIFIER;
            let private_static = if private && is_static { meaning::PRIVATE_STATIC } else { 0 };
            let names = if private {
                &mut privates
            } else if is_static {
                &mut statics
            } else {
                &mut instance
            };
            let Some(member_name) = self.get_property_name_for_property_name_node(name) else {
                continue;
            };
            let meaning = match self.kind(member) {
                k::GET_ACCESSOR => meaning::GET,
                k::SET_ACCESSOR => meaning::SET,
                k::PROPERTY_DECLARATION => meaning::PROPERTY,
                k::METHOD_DECLARATION => meaning::METHOD,
                _ => continue,
            };
            self.add_class_member_name(names, name, member_name, meaning | private_static);
        }
    }

    fn add_class_member_name(&mut self, names: &mut HashMap<Atom, u32>, location: Node, name: Atom, meaning: u32) {
        let Some(&previous) = names.get(&name) else {
            names.insert(name, meaning);
            return;
        };
        let text = self.text_of_node(location);
        if previous & meaning::PRIVATE_STATIC != meaning & meaning::PRIVATE_STATIC {
            self.error(location, d::Duplicate_identifier_0_Static_and_instance_elements_cannot_share_the_same_private_name, &[&text]);
            return;
        }
        let previous_method = previous & meaning::METHOD != 0;
        let method = meaning & meaning::METHOD != 0;
        if previous_method || method {
            if previous_method != method {
                self.error(location, d::Duplicate_identifier_0, &[&text]);
            }
        } else if previous & meaning & !meaning::PRIVATE_STATIC != 0 {
            self.error(location, d::Duplicate_identifier_0, &[&text]);
        } else {
            names.insert(name, previous | meaning);
        }
    }

    pub(crate) fn text_of_node(&self, node: Node) -> Vec<u16> {
        let tree = self.tree(node);
        u::source_text_of_node(tree, self.source(node), node.id).to_vec()
    }

    fn check_class_for_static_property_name_conflicts(&mut self, node: Node) {
        for member in self.elements(node, F::Members) {
            let name = self.name(member);
            if !self.has_static_modifier(member) || name.is_none() {
                continue;
            }
            let Some(member_name) = self.get_property_name_for_property_name_node(name) else {
                continue;
            };
            let text = String::from_utf16_lossy(self.atoms.get(member_name));
            let conflicts = match text.as_str() {
                "name" | "length" | "caller" | "arguments" => !self.program.options.use_define_for_class_fields(),
                "prototype" => true,
                _ => false,
            };
            if conflicts {
                let symbol = self.get_symbol_of_declaration(node);
                let class_name = self.symbol_to_string(symbol);
                let member_text = self.atoms.get(member_name).to_vec();
                self.error(name, d::Static_property_0_conflicts_with_built_in_property_Function_0_of_constructor_function_1, &[&member_text, &class_name]);
            }
        }
    }

    fn check_type_parameter_lists_identical(&mut self, symbol: SymbolId) {
        if self.symbol(symbol).declarations.len() == 1 || self.links(symbol).type_parameters_checked {
            return;
        }
        self.links_mut(symbol).type_parameters_checked = true;
        let declarations: Vec<Node> = self
            .symbol(symbol)
            .declarations
            .clone()
            .into_iter()
            .filter(|&d| matches!(self.kind(d), k::CLASS_DECLARATION | k::INTERFACE_DECLARATION))
            .collect();
        if declarations.len() <= 1 {
            return;
        }
        let t = self.get_declared_type_of_symbol(symbol);
        let parameters: Vec<TypeId> = self.object(t).local_type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
        if !self.are_type_parameters_identical(&declarations, &parameters) {
            let name = self.symbol_to_string(symbol);
            for declaration in declarations {
                let declaration_name = self.name(declaration);
                self.error(declaration_name, d::All_declarations_of_0_must_have_identical_type_parameters, &[&name]);
            }
        }
    }

    fn are_type_parameters_identical(&mut self, declarations: &[Node], targets: &[TypeId]) -> bool {
        let maximum = targets.len();
        let minimum = self.get_min_type_argument_count(targets);
        for &declaration in declarations {
            let sources = self.elements(declaration, F::TypeParameters);
            if sources.len() < minimum || sources.len() > maximum {
                return false;
            }
            for (i, source) in sources.into_iter().enumerate() {
                let target = targets[i];
                let source_name = self.name(source);
                let target_symbol = self.ty(target).symbol;
                if self.text(source_name) != self.symbol(target_symbol).name {
                    return false;
                }
                let constraint = self.child(source, F::Constraint);
                let source_constraint = if constraint.is_some() { self.get_type_from_type_node(constraint) } else { 0 };
                let target_constraint = self.get_constraint_of_type_parameter(target);
                if let Some(target_constraint) = target_constraint {
                    if source_constraint != 0 && !self.is_type_identical_to(source_constraint, target_constraint) {
                        return false;
                    }
                }
                let default = self.child(source, F::Default);
                let source_default = if default.is_some() { self.get_type_from_type_node(default) } else { 0 };
                let target_default = self.get_default_from_type_parameter(target);
                if source_default != 0 && target_default != 0 && !self.is_type_identical_to(source_default, target_default) {
                    return false;
                }
            }
        }
        true
    }

    // Bases.

    fn get_constructors_for_type_arguments(&mut self, t: TypeId, count: usize) -> Vec<SignatureId> {
        let signatures = self.get_signatures_of_type(t, true);
        let mut result = Vec::new();
        for &signature in signatures.iter() {
            let parameters: Vec<TypeId> = self.signatures[signature as usize].type_parameters.as_ref().map(|p| p.to_vec()).unwrap_or_default();
            if count >= self.get_min_type_argument_count(&parameters) && count <= parameters.len() {
                result.push(signature);
            }
        }
        result
    }

    pub(crate) fn get_instantiated_constructors_for_type_arguments(&mut self, t: TypeId, nodes: &[Node], location: Node) -> Vec<SignatureId> {
        let signatures = self.get_constructors_for_type_arguments(t, nodes.len());
        let arguments: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
        let is_js = self.is_in_js_file(location);
        signatures
            .into_iter()
            .map(|s| {
                if self.signatures[s as usize].type_parameters.as_ref().is_some_and(|p| !p.is_empty()) {
                    self.get_signature_instantiation(s, arguments.clone(), is_js)
                } else {
                    s
                }
            })
            .collect()
    }

    fn check_base_type_accessibility(&mut self, t: TypeId, node: Node) {
        let signatures = self.get_signatures_of_type(t, true);
        let Some(&first) = signatures.first() else {
            return;
        };
        let declaration = self.signatures[first as usize].declaration;
        if declaration.is_none() || !self.has_modifier(declaration, mf::PRIVATE) {
            return;
        }
        let symbol = self.ty(t).symbol;
        let class = self.get_class_like_declaration_of_symbol(symbol);
        let mut current = self.parent(node);
        while current.is_some() {
            if current == class {
                return;
            }
            current = self.parent(current);
        }
        let name = self.get_fully_qualified_name(symbol);
        self.error(node, d::Cannot_extend_a_class_0_Class_constructor_is_marked_as_private, &[&name]);
    }

    fn get_type_without_signatures(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::OBJECT != 0 {
            let resolved = self.resolve_structured_type_members(t);
            if !resolved.construct_signatures.is_empty() || !resolved.call_signatures.is_empty() {
                let symbol = self.ty(t).symbol;
                let result = self.create_object_type(16, symbol);
                let members = resolved.members;
                self.set_structured_type_members(result, members, empty_list(), empty_list(), empty_list());
                return result;
            }
        } else if self.flags(t) & tf::INTERSECTION != 0 {
            let types: Vec<TypeId> = self.types_of(t).into_iter().map(|c| self.get_type_without_signatures(c)).collect();
            return self.get_intersection_type(&types);
        }
        t
    }

    pub(crate) fn is_mixin_constructor_type(&mut self, t: TypeId) -> bool {
        let signatures = self.get_signatures_of_type(t, true);
        if signatures.len() != 1 {
            return false;
        }
        let signature = signatures[0];
        let data = &self.signatures[signature as usize];
        if data.type_parameters.as_ref().is_some_and(|p| !p.is_empty()) || data.parameters.len() != 1 || data.flags & 1 == 0 {
            return false;
        }
        let parameter = data.parameters[0];
        let parameter_type = self.get_type_of_parameter(parameter);
        self.flags(parameter_type) & tf::ANY != 0 || self.get_element_type_of_array_type(parameter_type) == Some(self.intrinsics.any)
    }

    // Members against the base class.

    fn member_symbol(&mut self, member: Node) -> SymbolId {
        if self.name(member).is_none() {
            0
        } else {
            self.get_symbol_of_declaration(member)
        }
    }

    fn issue_member_specific_error(&mut self, node: Node, type_with_this: TypeId, base_with_this: TypeId, broad: Message) {
        let mut issued = false;
        for member in self.elements(node, F::Members) {
            if self.has_static_modifier(member) {
                continue;
            }
            let declared = self.member_symbol(member);
            if declared == 0 {
                continue;
            }
            let name = self.symbol(declared).name;
            let property = self.get_property_of_type(type_with_this, name);
            let base_property = self.get_property_of_type(base_with_this, name);
            if property == 0 || base_property == 0 {
                continue;
            }
            let source = self.get_type_of_symbol(property);
            let target = self.get_type_of_symbol(base_property);
            let member_name = self.name(member);
            let error_node = if member_name.is_some() { member_name } else { member };
            if !self.is_type_assignable_to(source, target) {
                let property_text = self.symbol_to_string(declared);
                let this_text = self.type_to_string(type_with_this);
                let base_text = self.type_to_string(base_with_this);
                let root = MessageChain::new(
                    d::Property_0_in_type_1_is_not_assignable_to_the_same_property_in_base_type_2,
                    &[&property_text, &this_text, &base_text],
                );
                if !self.check_type_assignable_to_with_chain(source, target, error_node, root) {
                    issued = true;
                }
            }
        }
        if !issued {
            let name = self.name(node);
            let error_node = if name.is_some() { name } else { node };
            self.check_type_assignable_to(type_with_this, base_with_this, error_node, Some(broad));
        }
    }

    fn check_members_for_override_modifier(&mut self, node: Node, t: TypeId, type_with_this: TypeId, static_type: TypeId) {
        let base_type_node = self.get_effective_base_type_node(node);
        let base_with_this = if base_type_node.is_some() {
            let base_types = self.get_base_types(t);
            match base_types.first() {
                Some(&base) => {
                    let this_type = self.object(t).this_type;
                    self.get_type_with_this_argument(base, this_type, false)
                }
                None => 0,
            }
        } else {
            0
        };
        let base_static_type = self.get_base_constructor_type_of_class(t);
        let types = (t, type_with_this, static_type, base_with_this, base_static_type);
        for member in self.elements(node, F::Members) {
            if self.has_modifier(member, mf::AMBIENT) {
                continue;
            }
            if self.kind(member) == k::CONSTRUCTOR {
                for parameter in self.elements(member, F::Parameters) {
                    if u::is_parameter_property_declaration(self.tree(parameter), parameter.id, member.id) {
                        self.check_existing_member_for_override_modifier(node, types, parameter, true);
                    }
                }
            }
            self.check_existing_member_for_override_modifier(node, types, member, false);
        }
    }

    fn check_existing_member_for_override_modifier(
        &mut self,
        node: Node,
        types: (TypeId, TypeId, TypeId, TypeId, TypeId),
        member: Node,
        is_parameter_property: bool,
    ) {
        let declared = self.member_symbol(member);
        if declared == 0 {
            return;
        }
        let (t, type_with_this, static_type, base_with_this, base_static_type) = types;
        let has_override = self.has_modifier(member, mf::OVERRIDE);
        let has_abstract = self.has_modifier(member, mf::ABSTRACT);
        let is_static = self.has_static_modifier(member);
        let is_js = self.is_in_js_file(node);
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        let value = self.symbol(declared).value_declaration;
        if has_override && value.is_some() && self.has_dynamic_member_name(value) {
            if is_js {
                self.unported("JSDoc override tags");
            }
            self.error(member, d::This_member_cannot_have_an_override_modifier_because_its_name_is_dynamic, &[]);
            return;
        }
        let no_implicit_override = self.program.options.no_implicit_override;
        if base_with_this != 0 && (has_override || no_implicit_override) {
            let this_type = if is_static { static_type } else { type_with_this };
            let base_type = if is_static { base_static_type } else { base_with_this };
            let name = self.symbol(declared).name;
            let property = self.get_property_of_type(this_type, name);
            let base_property = self.get_property_of_type(base_type, name);
            let base_class_name = self.type_to_string(base_with_this);
            if property != 0 && base_property == 0 && has_override {
                if is_js {
                    self.unported("JSDoc override tags");
                }
                let text = self.symbol_name(declared);
                let candidates = self.get_properties_of_type(base_type).to_vec();
                let suggestion = self.get_spelling_suggestion_for_name(&text, &candidates, sf::CLASS_MEMBER);
                if suggestion != 0 {
                    let suggested = self.symbol_to_string(suggestion);
                    self.error(member, d::This_member_cannot_have_an_override_modifier_because_it_is_not_declared_in_the_base_class_0_Did_you_mean_1, &[&base_class_name, &suggested]);
                } else {
                    self.error(member, d::This_member_cannot_have_an_override_modifier_because_it_is_not_declared_in_the_base_class_0, &[&base_class_name]);
                }
            } else if property != 0 && base_property != 0 && !self.symbol(base_property).declarations.is_empty() && no_implicit_override && !ambient {
                let declarations = self.symbol(base_property).declarations.clone();
                let base_has_abstract = declarations.into_iter().any(|d| self.has_modifier(d, mf::ABSTRACT));
                if has_override {
                    return;
                }
                if !base_has_abstract {
                    if is_js {
                        self.unported("JSDoc override tags");
                    }
                    let message = if is_parameter_property {
                        d::This_parameter_property_must_have_an_override_modifier_because_it_overrides_a_member_in_base_class_0
                    } else {
                        d::This_member_must_have_an_override_modifier_because_it_overrides_a_member_in_the_base_class_0
                    };
                    self.error(member, message, &[&base_class_name]);
                } else if has_abstract {
                    self.error(member, d::This_member_must_have_an_override_modifier_because_it_overrides_an_abstract_method_that_is_declared_in_the_base_class_0, &[&base_class_name]);
                }
            }
        } else if has_override {
            if is_js {
                self.unported("JSDoc override tags");
            }
            let class_name = self.type_to_string(t);
            self.error(member, d::This_member_cannot_have_an_override_modifier_because_its_containing_class_0_does_not_extend_another_class, &[&class_name]);
        }
    }

    /// `isNonBindableDynamicName` of a member's name.
    fn has_dynamic_member_name(&mut self, member: Node) -> bool {
        let name = self.name(member);
        name.is_some()
            && self.kind(name) == k::COMPUTED_PROPERTY_NAME
            && self.get_property_name_for_property_name_node(name).is_none()
    }

    fn check_kinds_of_property_member_overrides(&mut self, t: TypeId, base_type: TypeId) {
        let base_properties = self.get_properties_of_type(base_type);
        // Per class declaration: the base type, the type and the members it misses.
        let mut missing: Vec<(Node, Vec<u16>, Vec<u16>, Vec<Vec<u16>>)> = Vec::new();
        'base: for &base_property in base_properties.iter() {
            let base = self.get_target_symbol(base_property);
            if self.symbol(base).flags & sf::PROTOTYPE != 0 {
                continue;
            }
            let name = self.symbol(base).name;
            let found = self.get_property_of_object_type(t, name);
            if found == 0 {
                continue;
            }
            let derived = self.get_target_symbol(found);
            let base_flags = self.get_declaration_modifier_flags_from_symbol(base, false);
            let type_symbol = self.ty(t).symbol;
            if derived == base {
                let class = self.get_class_like_declaration_of_symbol(type_symbol);
                if base_flags & mf::ABSTRACT != 0 && (class.is_none() || !self.has_modifier(class, mf::ABSTRACT)) {
                    for other in self.get_base_types(t).to_vec() {
                        if other == base_type {
                            continue;
                        }
                        let inherited = self.get_property_of_object_type(other, name);
                        if inherited != 0 && self.get_target_symbol(inherited) != base {
                            continue 'base;
                        }
                    }
                    let base_name = self.type_to_string(base_type);
                    let type_name = self.type_to_string(t);
                    let property_name = self.symbol_to_string(base_property);
                    match missing.iter_mut().find(|m| m.0 == class) {
                        Some(entry) => {
                            entry.1 = base_name;
                            entry.2 = type_name;
                            entry.3.push(property_name);
                        }
                        None => missing.push((class, base_name, type_name, vec![property_name])),
                    }
                }
                continue;
            }
            let derived_flags = self.get_declaration_modifier_flags_from_symbol(derived, false);
            if base_flags & mf::PRIVATE != 0 || derived_flags & mf::PRIVATE != 0 {
                continue;
            }
            let base_property_flags = self.symbol(base).flags & sf::PROPERTY_OR_ACCESSOR;
            let derived_property_flags = self.symbol(derived).flags & sf::PROPERTY_OR_ACCESSOR;
            let message;
            if base_property_flags != 0 && derived_property_flags != 0 {
                let check_flags = self.get_check_flags(base);
                let declarations = self.symbol(base).declarations.clone();
                let abstract_or_interface = if check_flags & cf::SYNTHETIC != 0 {
                    declarations.into_iter().any(|d| self.is_property_abstract_or_interface(d, base_flags))
                } else {
                    declarations.into_iter().all(|d| self.is_property_abstract_or_interface(d, base_flags))
                };
                let derived_value = self.symbol(derived).value_declaration;
                if abstract_or_interface
                    || check_flags & cf::MAPPED != 0
                    || derived_value.is_some() && self.kind(derived_value) == k::BINARY_EXPRESSION
                {
                    continue;
                }
                let overridden_instance_property = base_property_flags != sf::PROPERTY && derived_property_flags == sf::PROPERTY;
                let overridden_instance_accessor = base_property_flags == sf::PROPERTY && derived_property_flags != sf::PROPERTY;
                if overridden_instance_property || overridden_instance_accessor {
                    let message = if overridden_instance_property {
                        d::_0_is_defined_as_an_accessor_in_class_1_but_is_overridden_here_in_2_as_an_instance_property
                    } else {
                        d::_0_is_defined_as_a_property_in_class_1_but_is_overridden_here_in_2_as_an_accessor
                    };
                    let error_node = self.name_or_declaration(derived_value);
                    let property_name = self.symbol_to_string(base);
                    let base_name = self.type_to_string(base_type);
                    let type_name = self.type_to_string(t);
                    self.error(error_node, message, &[&property_name, &base_name, &type_name]);
                } else if self.program.options.use_define_for_class_fields() {
                    let declarations = self.symbol(derived).declarations.clone();
                    let uninitialized = declarations
                        .iter()
                        .copied()
                        .find(|&d| self.kind(d) == k::PROPERTY_DECLARATION && self.initializer(d).is_none());
                    if let Some(uninitialized) = uninitialized {
                        let ambient = declarations.iter().any(|&d| self.node_flags(d) & node_flags::AMBIENT != 0);
                        if self.symbol(derived).flags & sf::TRANSIENT == 0
                            && base_flags & mf::ABSTRACT == 0
                            && derived_flags & mf::ABSTRACT == 0
                            && !ambient
                        {
                            let class = self.get_class_like_declaration_of_symbol(type_symbol);
                            let constructor = self.find_constructor_declaration(class);
                            let property_name = self.name(uninitialized);
                            let definite = self.child(uninitialized, F::ExclamationToken).is_some();
                            if definite
                                || constructor.is_none()
                                || self.kind(property_name) != k::IDENTIFIER
                                || !self.strict_null_checks()
                                || !self.is_property_initialized_in_constructor(uninitialized, t, constructor)
                            {
                                let error_node = self.name_or_declaration(derived_value);
                                let name = self.symbol_to_string(base);
                                let base_name = self.type_to_string(base_type);
                                self.error(error_node, d::Property_0_will_overwrite_the_base_property_in_1_If_this_is_intentional_add_an_initializer_Otherwise_add_a_declare_modifier_or_remove_the_redundant_declaration, &[&name, &base_name]);
                            }
                        }
                    }
                }
                continue;
            } else if self.is_prototype_property(base) {
                if self.is_prototype_property(derived) || self.symbol(derived).flags & sf::PROPERTY != 0 {
                    continue;
                }
                message = d::Class_0_defines_instance_member_function_1_but_extended_class_2_defines_it_as_instance_member_accessor;
            } else if self.symbol(base).flags & sf::ACCESSOR != 0 {
                message = d::Class_0_defines_instance_member_accessor_1_but_extended_class_2_defines_it_as_instance_member_function;
            } else {
                message = d::Class_0_defines_instance_member_property_1_but_extended_class_2_defines_it_as_instance_member_function;
            }
            let derived_value = self.symbol(derived).value_declaration;
            let error_node = self.name_or_declaration(derived_value);
            let base_name = self.type_to_string(base_type);
            let property_name = self.symbol_to_string(base);
            let type_name = self.type_to_string(t);
            self.error(error_node, message, &[&base_name, &property_name, &type_name]);
        }
        for (class, base_name, type_name, properties) in missing {
            let expression = self.kind(class) == k::CLASS_EXPRESSION;
            let quoted = |names: &[Vec<u16>]| -> Vec<u16> {
                let mut text = Vec::new();
                for (i, name) in names.iter().enumerate() {
                    if i > 0 {
                        text.extend(utf16(", "));
                    }
                    text.push(39);
                    text.extend_from_slice(name);
                    text.push(39);
                }
                text
            };
            if properties.len() == 1 {
                if expression {
                    self.error(class, d::Non_abstract_class_expression_does_not_implement_inherited_abstract_member_0_from_class_1, &[&properties[0], &base_name]);
                } else {
                    self.error(class, d::Non_abstract_class_0_does_not_implement_inherited_abstract_member_1_from_class_2, &[&type_name, &properties[0], &base_name]);
                }
            } else if properties.len() > 5 {
                let listed = quoted(&properties[..4]);
                let remaining = utf16(&(properties.len() - 4).to_string());
                if expression {
                    self.error(class, d::Non_abstract_class_expression_is_missing_implementations_for_the_following_members_of_0_Colon_1_and_2_more, &[&base_name, &listed, &remaining]);
                } else {
                    self.error(class, d::Non_abstract_class_0_is_missing_implementations_for_the_following_members_of_1_Colon_2_and_3_more, &[&type_name, &base_name, &listed, &remaining]);
                }
            } else {
                let listed = quoted(&properties);
                if expression {
                    self.error(class, d::Non_abstract_class_expression_is_missing_implementations_for_the_following_members_of_0_Colon_1, &[&base_name, &listed]);
                } else {
                    self.error(class, d::Non_abstract_class_0_is_missing_implementations_for_the_following_members_of_1_Colon_2, &[&type_name, &base_name, &listed]);
                }
            }
        }
    }

    fn name_or_declaration(&self, declaration: Node) -> Node {
        let name = self.name_of_declaration(declaration);
        if name.is_some() {
            name
        } else {
            declaration
        }
    }

    fn is_property_abstract_or_interface(&mut self, declaration: Node, base_flags: u32) -> bool {
        base_flags & mf::ABSTRACT != 0 && (self.kind(declaration) != k::PROPERTY_DECLARATION || self.initializer(declaration).is_none())
            || self.kind(self.parent(declaration)) == k::INTERFACE_DECLARATION
    }

    // Initialization.

    fn check_property_initialization(&mut self, node: Node) {
        if !self.strict_null_checks() || !self.program.options.strict_property_initialization() || self.node_flags(node) & node_flags::AMBIENT != 0 {
            return;
        }
        let constructor = self.find_constructor_declaration(node);
        for member in self.elements(node, F::Members) {
            if self.has_modifier(member, mf::AMBIENT) || self.has_static_modifier(member) {
                continue;
            }
            if !(self.kind(member) == k::PROPERTY_DECLARATION
                && !self.has_modifier(member, mf::ABSTRACT)
                && self.child(member, F::ExclamationToken).is_none()
                && self.initializer(member).is_none())
            {
                continue;
            }
            let name = self.name(member);
            if !matches!(self.kind(name), k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::COMPUTED_PROPERTY_NAME) {
                continue;
            }
            let symbol = self.get_symbol_of_declaration(member);
            let t = self.get_type_of_symbol(symbol);
            if self.flags(t) & tf::ANY_OR_UNKNOWN != 0 || self.contains_undefined_type(t) {
                continue;
            }
            if constructor.is_none() || !self.is_property_initialized_in_constructor(member, t, constructor) {
                let text = self.declaration_name_to_string(name);
                self.error(name, d::Property_0_has_no_initializer_and_is_not_definitely_assigned_in_the_constructor, &[&text]);
            }
        }
    }

    /// Whether `this.name` of a property declaration is assigned at the end of `container`, a
    /// constructor or a static block.
    pub(crate) fn is_property_initialized_in(&mut self, property: Node, class_type: TypeId, container: Node) -> Option<bool> {
        let file = &self.program.files[property.file as usize];
        let reference = *file.synthetic_references.get(&(property.id, container.id))?;
        let reference = self.at(property, reference);
        let symbol = self.get_symbol_of_declaration(property);
        let declared = self.get_type_of_symbol(symbol);
        let _ = class_type;
        let flow = self.bound(container).node(container.id).return_flow_node;
        let initial = self.get_optional_type(declared, false);
        let flow_type = self.get_flow_type_of_reference_at(reference, declared, initial, Node::NONE, container.file, flow);
        Some(!self.contains_undefined_type(flow_type))
    }

    fn is_property_initialized_in_constructor(&mut self, property: Node, class_type: TypeId, constructor: Node) -> bool {
        match self.is_property_initialized_in(property, class_type, constructor) {
            Some(initialized) => initialized,
            None => self.unported("property initialization of this declaration"),
        }
    }

    // Interfaces.

    pub(crate) fn check_interface_declaration(&mut self, node: Node) {
        if !self.check_grammar_modifiers(node) {
            self.check_grammar_interface_declaration(node);
        }
        let parent = self.parent(node);
        if !self.allow_block_declarations(parent) {
            let text = utf16("interface");
            self.grammar_error_on_node(node, d::_0_declarations_can_only_be_declared_inside_a_block, &[&text]);
        }
        let type_parameters = self.elements(node, F::TypeParameters);
        self.check_type_parameters(&type_parameters);
        let name = self.name(node);
        self.check_type_name_is_reserved(name, d::Interface_name_cannot_be_0);
        self.check_exports_on_merged_declarations(node);
        let symbol = self.get_symbol_of_declaration(node);
        self.check_type_parameter_lists_identical(symbol);
        if node == self.get_declaration_of_kind(symbol, k::INTERFACE_DECLARATION) {
            let t = self.get_declared_type_of_symbol(symbol);
            let type_with_this = self.get_type_with_this_argument(t, 0, false);
            if self.check_inherited_properties_are_identical(t, name) {
                for base in self.get_base_types(t).to_vec() {
                    let this_type = self.object(t).this_type;
                    let base_with_this = self.get_type_with_this_argument(base, this_type, false);
                    self.check_type_assignable_to(type_with_this, base_with_this, name, Some(d::Interface_0_incorrectly_extends_interface_1));
                }
                self.check_index_constraints(t, symbol, false);
            }
        }
        self.check_object_type_for_duplicate_declarations(node);
        for heritage in self.get_interface_base_type_nodes(node) {
            let expression = self.expression(heritage);
            if !u::is_entity_name_expression(self.tree(expression), expression.id) || self.node_flags(expression) & node_flags::OPTIONAL_CHAIN != 0 {
                self.error(expression, d::An_interface_can_only_extend_an_identifier_Slashqualified_name_with_optional_type_arguments, &[]);
            }
            self.check_type_reference_node(heritage);
        }
        for member in self.elements(node, F::Members) {
            self.check_source_element(member);
        }
        self.check_type_for_duplicate_index_signatures(node);
        self.register_for_unused_identifiers_check(node);
    }

    fn check_inherited_properties_are_identical(&mut self, t: TypeId, type_node: Node) -> bool {
        let base_types = self.get_base_types(t);
        if base_types.len() < 2 {
            return true;
        }
        let mut seen: HashMap<Atom, (SymbolId, TypeId)> = HashMap::new();
        self.resolve_declared_members(t);
        let declared: Vec<SymbolId> = self.object(t).declared.as_ref().map(|d| d.properties.to_vec()).unwrap_or_default();
        for property in declared {
            seen.insert(self.symbol(property).name, (property, t));
        }
        let mut ok = true;
        for &base in base_types.iter() {
            let this_type = self.object(t).this_type;
            let with_this = self.get_type_with_this_argument(base, this_type, false);
            for &property in self.get_properties_of_type(with_this).iter() {
                let name = self.symbol(property).name;
                let Some(&(existing, containing)) = seen.get(&name) else {
                    seen.insert(name, (property, base));
                    continue;
                };
                if containing != t && !self.is_property_identical_to(existing, property) {
                    ok = false;
                    let first = self.type_to_string(containing);
                    let second = self.type_to_string(base);
                    let property_name = self.symbol_to_string(property);
                    let detail = MessageChain::new(
                        d::Named_property_0_of_types_1_and_2_are_not_identical,
                        &[&property_name, &first, &second],
                    );
                    let type_name = self.type_to_string(t);
                    let mut chain = MessageChain::new(
                        d::Interface_0_cannot_simultaneously_extend_types_1_and_2,
                        &[&type_name, &first, &second],
                    );
                    chain.next = vec![detail];
                    let diagnostic = self.diagnostic_for_node_from_chain(type_node, chain);
                    self.diagnostics.push(diagnostic);
                }
            }
        }
        ok
    }

    fn is_property_identical_to(&mut self, a: SymbolId, b: SymbolId) -> bool {
        if a == b {
            return true;
        }
        let x = self.get_declaration_modifier_flags_from_symbol(a, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        let y = self.get_declaration_modifier_flags_from_symbol(b, false) & mf::NON_PUBLIC_ACCESSIBILITY_MODIFIER;
        if x != y {
            return false;
        }
        if x != 0 {
            if self.get_target_symbol(a) != self.get_target_symbol(b) {
                return false;
            }
        } else if self.symbol(a).flags & sf::OPTIONAL != self.symbol(b).flags & sf::OPTIONAL {
            return false;
        }
        if self.is_readonly_symbol(a) != self.is_readonly_symbol(b) {
            return false;
        }
        let source = self.get_type_of_symbol(a);
        let target = self.get_type_of_symbol(b);
        self.compare_types_identical(source, target) != 0
    }

    // Uses before declarations.

    pub(crate) fn check_property_not_used_before_declaration(&mut self, property: SymbolId, node: Node, right: Node) {
        let declaration = self.symbol(property).value_declaration;
        if declaration.is_none() || self.tree(node).is_declaration_file {
            return;
        }
        let name = self.text_u16(right).to_vec();
        let kind = self.kind(declaration);
        let optional = kind == k::PROPERTY_DECLARATION
            && !self.has_modifier(declaration, mf::ACCESSOR)
            && self.child(declaration, F::QuestionToken).is_some();
        let access_of_access = matches!(self.kind(node), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && matches!(self.kind(self.expression(node)), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION);
        let index = if self.is_in_property_initializer_or_class_static_block(node)
            && !optional
            && !access_of_access
            && !self.is_block_scoped_name_declared_before_use(declaration, right)
            && !(kind == k::METHOD_DECLARATION && self.modifier_flags(declaration) & mf::STATIC != 0)
            && (self.program.options.use_define_for_class_fields() || !self.is_property_declared_in_ancestor_class(property))
        {
            self.error(right, d::Property_0_is_used_before_its_initialization, &[&name])
        } else if kind == k::CLASS_DECLARATION
            && self.kind(self.parent(node)) != k::TYPE_REFERENCE
            && self.node_flags(declaration) & node_flags::AMBIENT == 0
            && !self.is_block_scoped_name_declared_before_use(declaration, right)
        {
            self.error(right, d::Class_0_used_before_its_declaration, &[&name])
        } else {
            return;
        };
        let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&name]);
        self.diagnostics[index].related.push(related);
    }

    fn is_property_declared_in_ancestor_class(&mut self, property: SymbolId) -> bool {
        let parent = self.symbol(property).parent;
        if self.symbol(parent).flags & sf::CLASS == 0 {
            return false;
        }
        let name = self.symbol(property).name;
        let mut class_type = self.get_type_of_symbol(parent);
        loop {
            if self.ty(class_type).symbol == 0 {
                return false;
            }
            let bases = self.get_base_types(class_type);
            if bases.is_empty() {
                return false;
            }
            class_type = self.get_intersection_type(&bases);
            let inherited = self.get_property_of_type(class_type, name);
            if inherited != 0 && self.symbol(inherited).value_declaration.is_some() {
                return true;
            }
        }
    }
}
