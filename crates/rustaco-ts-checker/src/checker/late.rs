//! Late binding: members whose names are computed from `unique symbol` or literal types.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::schema::F;
use rustaco_ts_syntax::utilities as u;

use super::data::*;
use super::symbols::excluded_symbol_flags;
use super::Checker;
use crate::generated::flags::check_flags as cf;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

impl<'p> Checker<'p> {
    pub(crate) fn get_late_bound_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if symbol == 0 || self.symbol(symbol).flags & sf::CLASS_MEMBER == 0 || self.symbol(symbol).name != self.names.computed {
            return symbol;
        }
        let late = self.links(symbol).late_symbol;
        if late != 0 {
            return late;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.iter().any(|&d| self.has_late_bindable_name(d)) {
            let parent = self.get_merged_symbol(self.symbol(symbol).parent);
            if declarations.iter().any(|&d| u::is_static(self.tree(d), d.id)) {
                self.get_exports_of_symbol(parent);
            } else {
                self.get_members_of_symbol(parent);
            }
        }
        if self.links(symbol).late_symbol == 0 {
            self.links_mut(symbol).late_symbol = symbol;
        }
        self.links(symbol).late_symbol
    }

    fn is_late_bindable_ast(&self, node: Node) -> Option<Node> {
        let expression = match self.kind(node) {
            k::COMPUTED_PROPERTY_NAME => self.expression(node),
            k::ELEMENT_ACCESS_EXPRESSION => self.child(node, F::ArgumentExpression),
            _ => return None,
        };
        u::is_entity_name_expression(self.tree(expression), expression.id).then_some(expression)
    }

    pub(crate) fn late_bindable_name_type(&mut self, name: Node) -> TypeId {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.check_computed_property_name(name)
        } else {
            let argument = self.child(name, F::ArgumentExpression);
            self.check_expression_cached(argument, 0)
        }
    }

    pub(crate) fn is_late_bindable_name(&mut self, name: Node) -> bool {
        self.is_late_bindable_ast(name).is_some() && {
            let t = self.late_bindable_name_type(name);
            self.is_type_usable_as_property_name(t)
        }
    }

    fn has_late_bindable_name(&mut self, node: Node) -> bool {
        let name = self.name_of_declaration(node);
        name.is_some() && self.is_late_bindable_name(name)
    }

    pub(crate) fn has_late_bindable_index_signature(&mut self, node: Node) -> bool {
        let name = self.name_of_declaration(node);
        if name.is_none() || self.is_late_bindable_ast(name).is_none() {
            return false;
        }
        let t = self.late_bindable_name_type(name);
        let string_number_symbol = self.intrinsics.string_number_symbol;
        self.is_type_assignable_to(t, string_number_symbol)
    }

    fn add_declaration_to_late_bound_symbol(&mut self, symbol: SymbolId, member: Node, flags: u32) {
        self.sym(symbol).flags |= flags;
        let early = self.node_symbol(member);
        self.links_mut(early).late_symbol = symbol;
        if self.symbol(symbol).declarations.is_empty() || !self.symbol(early).is_replaceable_by_method {
            self.sym(symbol).declarations.push(member);
        }
        if flags & sf::VALUE != 0 {
            self.set_value_declaration(symbol, member);
        }
    }

    fn late_bind_member(&mut self, parent: SymbolId, early: TableId, late: TableId, declaration: Node) {
        if self.node_links(declaration).resolved_symbol.is_some() {
            return;
        }
        let symbol = self.node_symbol(declaration);
        self.node_links_mut(declaration).resolved_symbol = Some(symbol);
        let name_node = if self.kind(declaration) == k::BINARY_EXPRESSION { self.child(declaration, F::Left) } else { self.name(declaration) };
        let t = self.late_bindable_name_type(name_node);
        if !self.is_type_usable_as_property_name(t) {
            return;
        }
        let name = self.get_property_name_from_type(t);
        let flags = self.symbol(symbol).flags;
        let mut late_symbol = self.table_get(late, name);
        if late_symbol == 0 {
            late_symbol = self.create_symbol_with(0, name, cf::LATE);
            self.table_set(late, name, late_symbol);
        }
        let early_symbol = self.table_get(early, name);
        if self.symbol(parent).flags & sf::CLASS == 0 && self.symbol(late_symbol).flags & excluded_symbol_flags(flags) != 0 {
            let mut declarations = if early_symbol != 0 { self.symbol(early_symbol).declarations.clone() } else { Vec::new() };
            declarations.extend(self.symbol(late_symbol).declarations.clone());
            let mut text = if self.flags(t) & tf::UNIQUE_ES_SYMBOL == 0 { self.unescape_name(name) } else { Vec::new() };
            if text.is_empty() {
                text = self.declaration_name_to_string(name_node);
            }
            for d in declarations {
                let at = self.name_of_declaration(d);
                let at = if at.is_some() { at } else { d };
                self.error(at, d::Property_0_was_also_declared_here, &[&text]);
            }
            let at = if name_node.is_some() { name_node } else { declaration };
            self.error(at, d::Duplicate_property_0, &[&text]);
            late_symbol = self.create_symbol_with(0, name, cf::LATE);
        }
        self.links_mut(late_symbol).name_type = Some(t);
        self.add_declaration_to_late_bound_symbol(late_symbol, declaration, flags);
        if self.symbol(late_symbol).parent == 0 {
            self.sym(late_symbol).parent = parent;
        }
        self.node_links_mut(declaration).resolved_symbol = Some(late_symbol);
    }

    fn unescape_name(&self, name: Atom) -> Vec<u16> {
        let text = self.atoms.get(name);
        if text.len() >= 3 && text[..3] == [95, 95, 95] {
            text[1..].to_vec()
        } else {
            text.to_vec()
        }
    }

    fn late_bind_index_signature(&mut self, early: TableId, late: TableId, declaration: Node) {
        let name = self.names.index;
        let mut index = self.table_get(late, name);
        if index == 0 {
            let found = self.table_get(early, name);
            index = if found == 0 {
                self.create_symbol_with(0, name, cf::LATE)
            } else {
                let cloned = self.clone_symbol(found);
                self.sym(cloned).check_flags |= cf::LATE;
                cloned
            };
            self.table_set(late, name, index);
        }
        let symbol = self.node_symbol(declaration);
        if self.symbol(index).declarations.is_empty() || !self.symbol(symbol).is_replaceable_by_method {
            self.sym(index).declarations.push(declaration);
        }
    }

    pub(crate) fn get_resolved_members_or_exports_of_symbol(&mut self, symbol: SymbolId, exports: bool) -> TableId {
        let cached = if exports { self.links(symbol).resolved_exports } else { self.links(symbol).resolved_members };
        if cached != 0 {
            return cached;
        }
        let early = if !exports {
            self.symbol(symbol).members
        } else if self.symbol(symbol).flags & sf::MODULE != 0 {
            self.get_exports_of_module_worker(symbol)
        } else {
            self.symbol(symbol).exports
        };
        let early = if early != 0 { early } else { self.empty_symbols };
        self.set_resolved_table(symbol, exports, early);
        let late = self.create_symbol_table();
        for declaration in self.symbol(symbol).declarations.clone() {
            for member in self.members_of_declaration(declaration) {
                if u::is_static(self.tree(member), member.id) != exports {
                    continue;
                }
                if self.has_late_bindable_name(member) {
                    self.late_bind_member(symbol, early, late, member);
                } else if self.has_late_bindable_index_signature(member) {
                    self.late_bind_index_signature(early, late, member);
                }
            }
        }
        if !self.symbol(symbol).assignment_declaration_members.is_empty() {
            self.unported("late binding of assignment declarations");
        }
        let resolved = if self.table_len(late) == 0 {
            early
        } else if self.table_len(early) == 0 {
            late
        } else {
            let combined = self.create_symbol_table();
            self.merge_symbol_table(combined, early, false, 0);
            self.merge_symbol_table(combined, late, false, 0);
            combined
        };
        self.set_resolved_table(symbol, exports, resolved);
        resolved
    }

    fn set_resolved_table(&mut self, symbol: SymbolId, exports: bool, table: TableId) {
        if exports {
            self.links_mut(symbol).resolved_exports = table;
        } else {
            self.links_mut(symbol).resolved_members = table;
        }
    }

    fn members_of_declaration(&self, node: Node) -> Vec<Node> {
        match self.kind(node) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION | k::TYPE_LITERAL => self.elements(node, F::Members),
            k::OBJECT_LITERAL_EXPRESSION => self.elements(node, F::Properties),
            _ => Vec::new(),
        }
    }
}
