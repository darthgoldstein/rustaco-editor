//! Symbols: the binder's, copied into one space; merging across files; aliases and exports.

use rustaco_ts_syntax::ast::Atom;
use rustaco_ts_syntax::diagnostics as d;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::utilities as u;
use rustaco_ts_syntax::schema::F;

use super::data::*;
use super::Checker;
use crate::diagnostics::Diagnostic;
use crate::generated::flags::symbol_flags as sf;

/// `getExcludedSymbolFlags`.
pub(crate) fn excluded_symbol_flags(flags: u32) -> u32 {
    let mut result = 0;
    for (flag, excludes) in [
        (sf::BLOCK_SCOPED_VARIABLE, sf::BLOCK_SCOPED_VARIABLE_EXCLUDES),
        (sf::FUNCTION_SCOPED_VARIABLE, sf::FUNCTION_SCOPED_VARIABLE_EXCLUDES),
        (sf::PROPERTY, sf::PROPERTY_EXCLUDES),
        (sf::ENUM_MEMBER, sf::ENUM_MEMBER_EXCLUDES),
        (sf::FUNCTION, sf::FUNCTION_EXCLUDES),
        (sf::CLASS, sf::CLASS_EXCLUDES),
        (sf::INTERFACE, sf::INTERFACE_EXCLUDES),
        (sf::REGULAR_ENUM, sf::REGULAR_ENUM_EXCLUDES),
        (sf::CONST_ENUM, sf::CONST_ENUM_EXCLUDES),
        (sf::VALUE_MODULE, sf::VALUE_MODULE_EXCLUDES),
        (sf::METHOD, sf::METHOD_EXCLUDES),
        (sf::GET_ACCESSOR, sf::GET_ACCESSOR_EXCLUDES),
        (sf::SET_ACCESSOR, sf::SET_ACCESSOR_EXCLUDES),
        (sf::NAMESPACE_MODULE, sf::NAMESPACE_MODULE_EXCLUDES),
        (sf::TYPE_PARAMETER, sf::TYPE_PARAMETER_EXCLUDES),
        (sf::TYPE_ALIAS, sf::TYPE_ALIAS_EXCLUDES),
        (sf::ALIAS, sf::ALIAS_EXCLUDES),
    ] {
        if flags & flag != 0 {
            result |= excludes;
        }
    }
    result
}

impl<'p> Checker<'p> {
    /// Copies every file's binder symbols and tables into the checker's arenas.
    pub(crate) fn load_symbols(&mut self) {
        let mut symbol_base = Vec::with_capacity(self.program.files.len());
        let mut table_base = Vec::with_capacity(self.program.files.len());
        let mut symbols = self.symbols.len() as u32;
        let mut tables = self.tables.len() as u32;
        for file in &self.program.files {
            symbol_base.push(symbols - 1);
            table_base.push(tables - 1);
            symbols += file.bound.symbols.len() as u32 - 1;
            tables += file.bound.tables.len() as u32 - 1;
        }
        self.symbol_base = symbol_base;
        self.table_base = table_base;
        for (index, file) in self.program.files.iter().enumerate() {
            let file_index = index as u32;
            let node = |id: u32| if id == 0 { Node::NONE } else { Node { file: file_index, id } };
            let sym = |id: u32| if id == 0 { 0 } else { self.symbol_base[index] + id };
            let table = |id: u32| if id == 0 { 0 } else { self.table_base[index] + id };
            let mut new_symbols = Vec::with_capacity(file.bound.symbols.len());
            for s in file.bound.symbols.iter().skip(1) {
                new_symbols.push(Symbol {
                    flags: s.flags,
                    check_flags: 0,
                    name: file.atom_map[s.name as usize],
                    declarations: s.declarations.iter().map(|&n| node(n)).collect(),
                    value_declaration: node(s.value_declaration),
                    members: table(s.members),
                    exports: table(s.exports),
                    global_exports: table(s.global_exports),
                    parent: sym(s.parent),
                    export_symbol: sym(s.export_symbol),
                    const_enum_only_module: s.const_enum_only_module,
                    is_replaceable_by_method: s.is_replaceable_by_method,
                    assignment_declaration_members: s.assignment_declaration_members.iter().map(|&n| node(n)).collect(),
                    merged_into: 0,
                    links: Box::default(),
                });
            }
            self.symbols.extend(new_symbols);
            for t in file.bound.tables.iter().skip(1) {
                let mut entries = indexmap::IndexMap::with_capacity(t.entries.len());
                for &(name, s) in &t.entries {
                    entries.insert(file.atom_map[name as usize], sym(s));
                }
                self.tables.push(SymbolTable { entries });
            }
        }
    }

    /// The checker's symbol of a binder symbol of a file.
    pub(crate) fn file_symbol(&self, file: u32, id: u32) -> SymbolId {
        if id == 0 {
            0
        } else {
            self.symbol_base[file as usize] + id
        }
    }

    pub(crate) fn file_table(&self, file: u32, id: u32) -> TableId {
        if id == 0 {
            0
        } else {
            self.table_base[file as usize] + id
        }
    }

    /// `node.symbol`, before merging.
    pub(crate) fn node_symbol(&self, n: Node) -> SymbolId {
        if n.is_none() {
            return 0;
        }
        self.file_symbol(n.file, self.bound(n).node(n.id).symbol)
    }

    /// `node.localSymbol`.
    pub(crate) fn node_local_symbol(&self, n: Node) -> SymbolId {
        if n.is_none() {
            return 0;
        }
        self.file_symbol(n.file, self.bound(n).node(n.id).local_symbol)
    }

    /// `node.locals`.
    pub(crate) fn node_locals(&self, n: Node) -> TableId {
        if n.is_none() {
            return 0;
        }
        self.file_table(n.file, self.bound(n).node(n.id).locals)
    }

    pub(crate) fn create_symbol(&mut self, flags: u32, name: Atom) -> SymbolId {
        self.symbols.push(Symbol { flags: flags | sf::TRANSIENT, name, ..Default::default() });
        (self.symbols.len() - 1) as SymbolId
    }

    /// `createSymbol` with `checkFlags`.
    pub(crate) fn create_symbol_with(&mut self, flags: u32, name: Atom, check_flags: u32) -> SymbolId {
        let s = self.create_symbol(flags, name);
        self.sym(s).check_flags = check_flags;
        s
    }

    pub(crate) fn create_symbol_table(&mut self) -> TableId {
        self.tables.push(SymbolTable::default());
        (self.tables.len() - 1) as TableId
    }

    pub(crate) fn clone_table(&mut self, table: TableId) -> TableId {
        let copy = self.tables[table as usize].clone();
        self.tables.push(copy);
        (self.tables.len() - 1) as TableId
    }

    pub(crate) fn table_get(&self, table: TableId, name: Atom) -> SymbolId {
        if table == 0 {
            return 0;
        }
        self.tables[table as usize].entries.get(&name).copied().unwrap_or(0)
    }

    pub(crate) fn table_set(&mut self, table: TableId, name: Atom, symbol: SymbolId) {
        self.tables[table as usize].entries.insert(name, symbol);
    }

    pub(crate) fn table_len(&self, table: TableId) -> usize {
        if table == 0 {
            0
        } else {
            self.tables[table as usize].entries.len()
        }
    }

    pub(crate) fn table_entries(&self, table: TableId) -> Vec<(Atom, SymbolId)> {
        if table == 0 {
            return Vec::new();
        }
        self.tables[table as usize].entries.iter().map(|(&a, &s)| (a, s)).collect()
    }

    pub(crate) fn get_merged_symbol(&self, s: SymbolId) -> SymbolId {
        if s != 0 && self.symbol(s).merged_into != 0 {
            self.symbol(s).merged_into
        } else {
            s
        }
    }

    pub(crate) fn record_merged_symbol(&mut self, target: SymbolId, source: SymbolId) {
        self.sym(source).merged_into = target;
    }

    pub(crate) fn clone_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        let source = self.symbol(symbol).clone();
        let result = self.create_symbol(source.flags, source.name);
        let members = if source.members != 0 { self.clone_table(source.members) } else { 0 };
        let exports = if source.exports != 0 { self.clone_table(source.exports) } else { 0 };
        let r = self.sym(result);
        r.declarations = source.declarations.clone();
        r.parent = source.parent;
        r.value_declaration = source.value_declaration;
        if source.const_enum_only_module == Some(true) {
            r.const_enum_only_module = Some(true);
        }
        r.members = members;
        r.exports = exports;
        self.record_merged_symbol(result, symbol);
        result
    }

    /// `setValueDeclaration`.
    pub(crate) fn set_value_declaration(&mut self, symbol: SymbolId, node: Node) {
        let current = self.symbol(symbol).value_declaration;
        let replace = current.is_none()
            || {
                let current_is_assignment = self.is_assignment_declaration(current);
                let node_is_assignment = self.is_assignment_declaration(node);
                !node_is_assignment && current_is_assignment && !self.is_in_js_file(current)
                    || self.kind(current) != self.kind(node) && self.is_effective_module_declaration(current)
            };
        if replace {
            self.sym(symbol).value_declaration = node;
        }
    }

    fn is_assignment_declaration(&self, n: Node) -> bool {
        matches!(
            self.kind(n),
            k::BINARY_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::IDENTIFIER | k::CALL_EXPRESSION
        )
    }

    fn is_effective_module_declaration(&self, n: Node) -> bool {
        matches!(self.kind(n), k::MODULE_DECLARATION | k::IDENTIFIER)
    }

    pub(crate) fn merge_symbol(&mut self, mut target: SymbolId, source: SymbolId, unidirectional: bool) -> SymbolId {
        let target_flags = self.symbol(target).flags;
        let source_flags = self.symbol(source).flags;
        if target_flags & excluded_symbol_flags(source_flags) == 0 || (source_flags | target_flags) & sf::ASSIGNMENT != 0 {
            if source == target {
                return target;
            }
            if target_flags & sf::TRANSIENT == 0 {
                let resolved = self.resolve_symbol(target);
                if resolved == self.unknown_symbol {
                    return source;
                }
                let resolved_flags = self.symbol(resolved).flags;
                if resolved_flags & excluded_symbol_flags(source_flags) == 0 || (source_flags | resolved_flags) & sf::ASSIGNMENT != 0 {
                    target = self.clone_symbol(resolved);
                } else {
                    self.report_merge_symbol_error(target, source);
                    return source;
                }
            }
            let s = self.symbol(source).clone();
            let t = self.symbol(target);
            if s.flags & sf::VALUE_MODULE != 0
                && t.flags & sf::VALUE_MODULE != 0
                && t.const_enum_only_module == Some(true)
                && s.const_enum_only_module != Some(true)
            {
                self.sym(target).const_enum_only_module = Some(false);
            }
            self.sym(target).flags |= s.flags;
            if s.value_declaration.is_some() {
                self.set_value_declaration(target, s.value_declaration);
            }
            self.sym(target).declarations.extend(s.declarations.iter().copied());
            if s.members != 0 {
                if self.symbol(target).members == 0 {
                    let members = self.create_symbol_table();
                    self.sym(target).members = members;
                }
                let members = self.symbol(target).members;
                self.merge_symbol_table(members, s.members, unidirectional, 0);
            }
            if s.exports != 0 {
                if self.symbol(target).exports == 0 {
                    let exports = self.create_symbol_table();
                    self.sym(target).exports = exports;
                }
                let exports = self.symbol(target).exports;
                self.merge_symbol_table(exports, s.exports, unidirectional, target);
            }
            if !unidirectional {
                self.record_merged_symbol(target, source);
            }
        } else if target_flags & sf::NAMESPACE_MODULE != 0 {
            if target != self.global_this_symbol {
                let declaration = self.symbol(source).declarations.first().copied().unwrap_or(Node::NONE);
                let node = self.name_of_declaration(declaration);
                let name = self.symbol_to_string(target);
                self.error(node, d::Cannot_augment_module_0_with_value_exports_because_it_resolves_to_a_non_module_entity, &[&name]);
            }
        } else {
            self.report_merge_symbol_error(target, source);
        }
        target
    }

    fn report_merge_symbol_error(&mut self, target: SymbolId, source: SymbolId) {
        let (t_flags, s_flags) = (self.symbol(target).flags, self.symbol(source).flags);
        let is_enum = (t_flags | s_flags) & sf::ENUM != 0;
        let is_block_scoped = (t_flags | s_flags) & sf::BLOCK_SCOPED_VARIABLE != 0;
        let message = if is_enum {
            d::Enum_declarations_can_only_merge_with_namespace_or_other_enum_declarations
        } else if is_block_scoped {
            d::Cannot_redeclare_block_scoped_variable_0
        } else {
            d::Duplicate_identifier_0
        };
        let source_file = self.symbol(source).declarations.first().map(|n| n.file);
        let target_file = self.symbol(target).declarations.first().map(|n| n.file);
        let source_plain_js = source_file.is_some_and(|f| self.is_plain_js_file(f));
        let target_plain_js = target_file.is_some_and(|f| self.is_plain_js_file(f));
        let name = self.symbol_to_string(source);
        // TypeScript reports duplicates across two files together when there are eight or more;
        // below that, per declaration, as here.
        if !source_plain_js {
            self.add_duplicate_declaration_errors_for_symbols(source, message, &name, target);
        }
        if !target_plain_js {
            self.add_duplicate_declaration_errors_for_symbols(target, message, &name, source);
        }
    }

    pub(crate) fn is_plain_js_file(&self, file: u32) -> bool {
        let tree = &self.program.files[file as usize].tree;
        (tree.script_kind == 1 || tree.script_kind == 2) && tree.check_js_directive.is_none() && self.program.options.check_js.is_none()
    }

    fn add_duplicate_declaration_errors_for_symbols(
        &mut self,
        target: SymbolId,
        message: rustaco_ts_syntax::diagnostic::Message,
        name: &[u16],
        source: SymbolId,
    ) {
        let related = self.symbol(source).declarations.clone();
        for node in self.symbol(target).declarations.clone() {
            self.add_duplicate_declaration_error(node, message, name, &related);
        }
    }

    pub(crate) fn add_duplicate_declaration_error(
        &mut self,
        node: Node,
        message: rustaco_ts_syntax::diagnostic::Message,
        name: &[u16],
        related_nodes: &[Node],
    ) {
        let named = self.name_of_declaration(node);
        let error_node = if named.is_some() { named } else { node };
        let index = self.lookup_or_issue_error(error_node, message, &[name]);
        for &related_node in related_nodes {
            let named = self.name_of_declaration(related_node);
            let adjusted = if named.is_some() { named } else { related_node };
            if adjusted == error_node {
                continue;
            }
            let leading = self.diagnostic_for_node(adjusted, d::_0_was_also_declared_here, &[name]);
            let follow_on = self.diagnostic_for_node(adjusted, d::and_here, &[]);
            let error = &mut self.diagnostics[index];
            let same = |a: &Diagnostic, b: &Diagnostic| {
                a.file == b.file && a.start == b.start && a.length == b.length && a.message.code == b.message.code && a.message.text == b.message.text
            };
            if error.related.len() >= 5 || error.related.iter().any(|r| same(r, &follow_on) || same(r, &leading)) {
                continue;
            }
            let next = if error.related.is_empty() { leading } else { follow_on };
            error.related.push(next);
        }
    }

    /// `lookupOrIssueError`: an equal diagnostic already reported, or a new one.
    pub(crate) fn lookup_or_issue_error(&mut self, node: Node, message: rustaco_ts_syntax::diagnostic::Message, args: &[&[u16]]) -> usize {
        let diagnostic = self.diagnostic_for_node(node, message, args);
        if let Some(index) = self.diagnostics.iter().position(|existing| {
            existing.file == diagnostic.file
                && existing.start == diagnostic.start
                && existing.length == diagnostic.length
                && existing.message == diagnostic.message
        }) {
            return index;
        }
        self.add_diagnostic(diagnostic)
    }

    pub(crate) fn merge_symbol_table(&mut self, target: TableId, source: TableId, unidirectional: bool, merged_parent: SymbolId) {
        for (name, source_symbol) in self.table_entries(source) {
            let target_symbol = self.table_get(target, name);
            let merged = if target_symbol != 0 {
                self.merge_symbol(target_symbol, source_symbol, unidirectional)
            } else {
                self.get_merged_symbol(source_symbol)
            };
            if merged_parent != 0 && target_symbol != 0 {
                self.sym(merged).parent = merged_parent;
            }
            self.table_set(target, name, merged);
        }
    }

    pub(crate) fn create_builtin_symbols(&mut self) {
        self.globals = self.create_symbol_table();
        self.empty_symbols = self.create_symbol_table();
        let names = (self.names.undefined, self.names.global_this, self.names.arguments, self.names.require);
        self.undefined_symbol = self.create_symbol(sf::PROPERTY, names.0);
        self.global_this_symbol = self.create_symbol(sf::MODULE, names.1);
        let global_this = self.global_this_symbol;
        self.sym(global_this).check_flags = crate::generated::flags::check_flags::READONLY;
        let globals = self.globals;
        self.sym(global_this).exports = globals;
        self.table_set(globals, names.1, global_this);
        self.arguments_symbol = self.create_symbol(sf::PROPERTY, names.2);
        self.require_symbol = self.create_symbol(sf::PROPERTY, names.3);
        let (unknown, resolving) = (self.names.unknown, self.names.resolving);
        self.unknown_symbol = self.create_symbol(sf::PROPERTY, unknown);
        self.resolving_symbol = self.create_symbol(0, resolving);
    }

    /// The merging part of `initializeTypeChecker`.
    pub(crate) fn initialize_globals(&mut self) {
        let mut augmentations: Vec<(u32, Vec<u32>)> = Vec::new();
        let program = self.program;
        for (index, file) in program.files.iter().enumerate() {
            let file_index = index as u32;
            let root = self.source_file_node(file_index);
            let locals = self.node_locals(root);
            if !self.is_external_or_common_js_module(file_index) {
                let global_this = self.table_get(locals, self.names.global_this);
                if global_this != 0 {
                    for declaration in self.symbol(global_this).declarations.clone() {
                        let name: Vec<u16> = "globalThis".encode_utf16().collect();
                        self.error(declaration, d::Declaration_name_conflicts_with_built_in_global_identifier_0, &[&name]);
                    }
                }
                let globals = self.globals;
                self.merge_symbol_table(globals, locals, false, 0);
            }
            let js_global = self.file_table(file_index, file.bound.js_global_augmentations);
            if js_global != 0 {
                let globals = self.globals;
                self.merge_symbol_table(globals, js_global, false, 0);
            }
            if !file.module_augmentations.is_empty() {
                augmentations.push((file_index, file.module_augmentations.clone()));
            }
            let symbol = self.node_symbol(root);
            if symbol != 0 && self.symbol(symbol).global_exports != 0 {
                for (name, source) in self.table_entries(self.symbol(symbol).global_exports) {
                    if self.table_get(self.globals, name) == 0 {
                        let globals = self.globals;
                        self.table_set(globals, name, source);
                    }
                }
            }
        }
        for (file, list) in &augmentations {
            for &augmentation in list {
                let name = Node { file: *file, id: augmentation };
                if !self.is_global_scope_augmentation(self.parent(name)) {
                    continue;
                }
                self.merge_module_augmentation(name);
            }
        }
        self.add_undefined_to_globals_or_error_on_redeclaration();
        self.initialize_global_types();
        for (file, list) in &augmentations {
            for &augmentation in list {
                let name = Node { file: *file, id: augmentation };
                if self.is_global_scope_augmentation(self.parent(name)) {
                    continue;
                }
                self.merge_module_augmentation(name);
            }
        }
    }

    fn add_undefined_to_globals_or_error_on_redeclaration(&mut self) {
        let name = self.names.undefined;
        let target = self.table_get(self.globals, name);
        if target != 0 {
            for declaration in self.symbol(target).declarations.clone() {
                if !self.is_type_declaration(declaration) {
                    let text = "undefined".encode_utf16().collect::<Vec<_>>();
                    self.error(declaration, d::Declaration_name_conflicts_with_built_in_global_identifier_0, &[&text]);
                }
            }
        } else {
            let globals = self.globals;
            let undefined = self.undefined_symbol;
            self.table_set(globals, name, undefined);
        }
    }

    pub(crate) fn is_type_declaration(&self, n: Node) -> bool {
        match self.kind(n) {
            k::TYPE_PARAMETER | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::ENUM_DECLARATION => true,
            k::IMPORT_CLAUSE => self.tree(n).node(n.id).bits & rustaco_ts_syntax::ast::bits::TYPE_ONLY != 0,
            k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => {
                let clause = self.parent(self.parent(n));
                self.tree(clause).node(clause.id).bits & rustaco_ts_syntax::ast::bits::TYPE_ONLY != 0
            }
            _ => false,
        }
    }

    fn merge_augmented_module(&mut self, module_name: Node, augmentation: Node) {
        let outer = self.parent(augmentation);
        let ambient = self.node_flags(outer) & rustaco_ts_syntax::ast::flags::AMBIENT != 0;
        let message = (!ambient).then_some(d::Invalid_module_name_in_augmentation_module_0_cannot_be_found);
        let text = self.text_u16(module_name).to_vec();
        let error_node = if message.is_some() { module_name } else { Node::NONE };
        let found = self.resolve_external_module(
            module_name,
            &text,
            message.unwrap_or(d::Cannot_find_module_0_or_its_corresponding_type_declarations),
            error_node,
        );
        if found == 0 {
            return;
        }
        let main = self.resolve_external_module_symbol(found, false);
        let symbol = self.node_symbol(augmentation);
        if self.symbol(main).flags & sf::NAMESPACE == 0 {
            self.error(module_name, d::Cannot_augment_module_0_because_it_resolves_to_a_non_module_entity, &[&text]);
            return;
        }
        let exports = self.symbol(main).exports;
        let star = self.atom("__export");
        if exports != 0 && self.table_get(exports, star) != 0 && self.table_len(self.symbol(symbol).exports) != 0 {
            self.unported("augmentation of a module with export stars");
        }
        self.merge_symbol(main, symbol, false);
    }

    fn merge_module_augmentation(&mut self, module_name: Node) {
        let augmentation = self.parent(module_name);
        let symbol = self.node_symbol(augmentation);
        if self.symbol(symbol).declarations.first() != Some(&augmentation) {
            return;
        }
        if self.is_global_scope_augmentation(augmentation) {
            let globals = self.globals;
            let exports = self.symbol(symbol).exports;
            self.merge_symbol_table(globals, exports, false, 0);
        } else {
            self.merge_augmented_module(module_name, augmentation);
        }
        let _ = self.child(augmentation, F::Name);
    }

    pub(crate) fn get_parent_of_symbol(&self, s: SymbolId) -> SymbolId {
        let parent = self.symbol(s).parent;
        if parent != 0 {
            self.get_merged_symbol(parent)
        } else {
            0
        }
    }

    /// `getSymbolOfDeclaration`.
    pub(crate) fn get_symbol_of_declaration(&mut self, n: Node) -> SymbolId {
        let s = self.node_symbol(n);
        if s == 0 {
            return 0;
        }
        let late = self.get_late_bound_symbol(s);
        self.get_merged_symbol(late)
    }

    pub(crate) fn resolve_symbol(&mut self, s: SymbolId) -> SymbolId {
        if self.is_non_local_alias(s, sf::VALUE | sf::TYPE | sf::NAMESPACE) {
            self.resolve_alias(s)
        } else {
            s
        }
    }

    pub(crate) fn resolve_symbol_ex(&mut self, s: SymbolId, dont_resolve_alias: bool) -> SymbolId {
        if dont_resolve_alias {
            s
        } else {
            self.resolve_symbol(s)
        }
    }

    pub(crate) fn is_non_local_alias(&self, s: SymbolId, excludes: u32) -> bool {
        if s == 0 {
            return false;
        }
        let flags = self.symbol(s).flags;
        flags & (sf::ALIAS | excludes) == sf::ALIAS || (flags & sf::ALIAS != 0 && flags & sf::ASSIGNMENT != 0)
    }

    pub(crate) fn resolve_alias(&mut self, s: SymbolId) -> SymbolId {
        let target = self.links(s).alias_target;
        if target == 0 {
            self.links_mut(s).alias_target = self.resolving_symbol;
            let node = self.get_declaration_of_alias_symbol(s);
            let resolved = self.get_target_of_alias_declaration(node, false);
            if self.links(s).alias_target == self.resolving_symbol {
                self.links_mut(s).alias_target = if resolved != 0 { resolved } else { self.unknown_symbol };
            } else {
                let name = self.symbol_to_string(s);
                self.error(node, d::Circular_definition_of_import_alias_0, &[&name]);
            }
        } else if target == self.resolving_symbol {
            self.links_mut(s).alias_target = self.unknown_symbol;
        }
        self.links(s).alias_target
    }

    pub(crate) fn get_declaration_of_alias_symbol(&mut self, s: SymbolId) -> Node {
        let declarations = self.symbol(s).declarations.clone();
        declarations.iter().rev().copied().find(|&n| self.is_alias_symbol_declaration(n)).unwrap_or(Node::NONE)
    }

    pub(crate) fn is_alias_symbol_declaration(&self, n: Node) -> bool {
        match self.kind(n) {
            k::IMPORT_EQUALS_DECLARATION | k::NAMESPACE_EXPORT_DECLARATION | k::NAMESPACE_IMPORT | k::NAMESPACE_EXPORT | k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => true,
            k::IMPORT_CLAUSE => self.name(n).is_some(),
            k::EXPORT_ASSIGNMENT => {
                let expression = self.expression(n);
                self.kind(expression) == k::CLASS_EXPRESSION || u::is_entity_name_expression(self.tree(expression), expression.id)
            }
            _ => {
                if self.is_in_js_file(n) {
                    self.unported("alias declarations in JavaScript");
                }
                false
            }
        }
    }

    pub(crate) fn get_symbol_flags(&mut self, symbol: SymbolId) -> u32 {
        let mut flags = self.symbol(symbol).flags;
        let mut current = symbol;
        let mut seen: Vec<SymbolId> = Vec::new();
        while self.symbol(current).flags & sf::ALIAS != 0 {
            let resolved = self.resolve_alias(current);
            let target = self.get_export_symbol_of_value_symbol_if_exported(resolved);
            if target == self.unknown_symbol {
                return sf::ALL;
            }
            if target == current || seen.contains(&target) {
                break;
            }
            if self.symbol(target).flags & sf::ALIAS != 0 {
                if seen.is_empty() {
                    seen.push(current);
                }
                seen.push(target);
            }
            flags |= self.symbol(target).flags;
            current = target;
        }
        flags
    }

    pub(crate) fn get_export_symbol_of_value_symbol_if_exported(&self, s: SymbolId) -> SymbolId {
        if s == 0 {
            return 0;
        }
        let symbol = self.symbol(s);
        let target = if symbol.flags & sf::EXPORT_VALUE != 0 && symbol.export_symbol != 0 { symbol.export_symbol } else { s };
        self.get_merged_symbol(target)
    }

    /// `getSymbol`: a name in a table, filtered by meaning.
    pub(crate) fn get_symbol(&mut self, table: TableId, name: Atom, meaning: u32) -> SymbolId {
        if meaning != 0 {
            let symbol = self.get_merged_symbol(self.table_get(table, name));
            if symbol != 0 {
                if self.symbol(symbol).flags & meaning != 0 {
                    return symbol;
                }
                if self.symbol(symbol).flags & sf::ALIAS != 0 {
                    let target_flags = self.get_symbol_flags(symbol);
                    if target_flags & meaning != 0 {
                        return symbol;
                    }
                }
            }
        }
        0
    }

    pub(crate) fn get_exports_of_symbol(&mut self, symbol: SymbolId) -> TableId {
        let flags = self.symbol(symbol).flags;
        if flags & sf::LATE_BINDING_CONTAINER != 0 {
            self.get_resolved_members_or_exports_of_symbol(symbol, true)
        } else if flags & sf::MODULE != 0 {
            self.get_exports_of_module(symbol)
        } else {
            let exports = self.symbol(symbol).exports;
            if exports != 0 {
                exports
            } else {
                self.empty_symbols
            }
        }
    }

    pub(crate) fn get_members_of_symbol(&mut self, symbol: SymbolId) -> TableId {
        if self.symbol(symbol).flags & sf::LATE_BINDING_CONTAINER != 0 {
            self.get_resolved_members_or_exports_of_symbol(symbol, false)
        } else {
            let members = self.symbol(symbol).members;
            if members != 0 {
                members
            } else {
                self.empty_symbols
            }
        }
    }

    pub(crate) fn get_exports_of_module(&mut self, symbol: SymbolId) -> TableId {
        let cached = self.links(symbol).resolved_exports;
        if cached != 0 {
            return cached;
        }
        let exports = self.symbol(symbol).exports;
        if exports != 0 && self.table_get(exports, self.names.export_star) == 0 && self.table_get(exports, self.names.export_equals) == 0 {
            self.links_mut(symbol).resolved_exports = exports;
            return exports;
        }
        if exports == 0 {
            let empty = self.empty_symbols;
            self.links_mut(symbol).resolved_exports = empty;
            return empty;
        }
        let table = self.get_exports_of_module_worker(symbol);
        self.links_mut(symbol).resolved_exports = table;
        table
    }

    pub(crate) fn symbol_to_string(&mut self, s: SymbolId) -> Vec<u16> {
        let symbol = self.symbol(s);
        if let Some(&declaration) = symbol.declarations.first() {
            let name = self.name_of_declaration(declaration);
            if name.is_some() {
                let tree = self.tree(name);
                let text = self.source(name);
                return rustaco_ts_syntax::utilities::source_text_of_node(tree, text, name.id).to_vec();
            }
        }
        self.atoms.get(self.symbol(s).name).to_vec()
    }
}
