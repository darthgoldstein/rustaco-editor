//! A port of TypeScript 5.9.3's type checker (`checker.ts`). One checker reads an immutable
//! [`Program`] and owns every object it makes, so checkers can run over different files in
//! parallel.

pub mod data;
mod late;
mod nodes;
mod resolve;
mod symbols;
mod types;

use std::collections::HashMap;

use rustaco_ts_syntax::ast::{Atom, Atoms};
use rustaco_ts_syntax::diagnostic::Message;
use rustaco_ts_syntax::utilities as u;

use crate::diagnostics::{Diagnostic, MessageChain};
use crate::generated::flags::{object_flags, symbol_flags, type_flags};
use crate::program::Program;
pub use data::*;

/// The names TypeScript's own symbols and members have.
pub struct Names {
    pub empty: Atom,
    pub undefined: Atom,
    pub unknown: Atom,
    pub arguments: Atom,
    pub require: Atom,
    pub global_this: Atom,
    pub resolving: Atom,
    pub default: Atom,
    pub export_equals: Atom,
    pub export_star: Atom,
    pub type_: Atom,
    pub constructor: Atom,
    pub call: Atom,
    pub new: Atom,
    pub index: Atom,
    pub const_: Atom,
    pub exports: Atom,
    pub this: Atom,
    pub length: Atom,
    pub prototype: Atom,
    pub computed: Atom,
}

impl Names {
    fn new(atoms: &mut Atoms) -> Names {
        let mut a = |s: &str| atoms.intern(&s.encode_utf16().collect::<Vec<_>>());
        Names {
            empty: a(""),
            undefined: a("undefined"),
            unknown: a("unknown"),
            arguments: a("arguments"),
            require: a("require"),
            global_this: a("globalThis"),
            resolving: a("__resolving__"),
            default: a("default"),
            export_equals: a("export="),
            export_star: a("__export"),
            type_: a("__type"),
            constructor: a("__constructor"),
            call: a("__call"),
            new: a("__new"),
            index: a("__index"),
            const_: a("const"),
            exports: a("exports"),
            this: a("this"),
            length: a("length"),
            prototype: a("prototype"),
            computed: a("__computed"),
        }
    }
}

pub struct Checker<'p> {
    pub program: &'p Program,
    /// The program's atoms and those the checker makes.
    pub atoms: Atoms,
    pub names: Names,
    pub symbols: Vec<Symbol>,
    pub tables: Vec<SymbolTable>,
    /// The first checker symbol and table of each file's binder symbols and tables.
    symbol_base: Vec<u32>,
    table_base: Vec<u32>,
    pub types: Vec<Type>,
    pub signatures: Vec<Signature>,
    pub mappers: Vec<TypeMapper>,
    pub index_infos: Vec<IndexInfo>,

    pub globals: TableId,
    pub empty_symbols: TableId,
    pub undefined_symbol: SymbolId,
    pub global_this_symbol: SymbolId,
    pub arguments_symbol: SymbolId,
    pub require_symbol: SymbolId,
    pub unknown_symbol: SymbolId,
    pub resolving_symbol: SymbolId,

    pub intrinsics: types::Intrinsics,
    pub(crate) string_literal_types: HashMap<Atom, TypeId>,
    pub(crate) number_literal_types: HashMap<u64, TypeId>,
    pub(crate) big_int_literal_types: HashMap<(bool, Atom), TypeId>,
    pub(crate) union_types: HashMap<String, TypeId>,
    pub(crate) union_of_union_types: HashMap<String, TypeId>,

    pub diagnostics: Vec<Diagnostic>,
}

impl<'p> Checker<'p> {
    pub fn new(program: &'p Program) -> Checker<'p> {
        let mut atoms = program.atoms.clone();
        let names = Names::new(&mut atoms);
        let mut checker = Checker {
            program,
            atoms,
            names,
            symbols: vec![Symbol::default()],
            tables: vec![SymbolTable::default()],
            symbol_base: Vec::new(),
            table_base: Vec::new(),
            types: Vec::new(),
            signatures: vec![Signature::default()],
            mappers: vec![TypeMapper::Array { sources: empty_list(), targets: None }],
            index_infos: vec![IndexInfo { key_type: 0, type_: 0, is_readonly: false, declaration: Node::NONE, components: 0 }],
            globals: 0,
            empty_symbols: 0,
            undefined_symbol: 0,
            global_this_symbol: 0,
            arguments_symbol: 0,
            require_symbol: 0,
            unknown_symbol: 0,
            resolving_symbol: 0,
            intrinsics: types::Intrinsics::default(),
            string_literal_types: HashMap::new(),
            number_literal_types: HashMap::new(),
            big_int_literal_types: HashMap::new(),
            union_types: HashMap::new(),
            union_of_union_types: HashMap::new(),
            diagnostics: Vec::new(),
        };
        checker.load_symbols();
        checker.create_builtin_symbols();
        checker.create_intrinsic_types();
        checker.initialize_globals();
        checker
    }

    pub fn atom(&mut self, text: &str) -> Atom {
        let units: Vec<u16> = text.encode_utf16().collect();
        self.atoms.intern(&units)
    }

    pub fn atom_text(&self, atom: Atom) -> String {
        String::from_utf16_lossy(self.atoms.get(atom))
    }

    pub(crate) fn unported(&self, what: &str) -> ! {
        panic!("unported: {what}")
    }

    /// `createDiagnosticForNode`.
    pub(crate) fn diagnostic_for_node(&mut self, node: Node, message: Message, args: &[&[u16]]) -> Diagnostic {
        let chain = MessageChain::new(message, args);
        self.diagnostic_for_node_from_chain(node, chain)
    }

    pub(crate) fn diagnostic_for_node_from_chain(&mut self, node: Node, chain: MessageChain) -> Diagnostic {
        if node.is_none() {
            return Diagnostic::new(None, 0, 0, chain);
        }
        let (start, length) = u::error_span_for_node(self.tree(node), self.source(node), node.id);
        Diagnostic::new(Some(node.file as usize), start as u32, length as u32, chain)
    }

    /// `error`: adds a diagnostic for a node.
    pub(crate) fn error(&mut self, node: Node, message: Message, args: &[&[u16]]) -> usize {
        let diagnostic = self.diagnostic_for_node(node, message, args);
        self.add_diagnostic(diagnostic)
    }

    pub(crate) fn add_diagnostic(&mut self, diagnostic: Diagnostic) -> usize {
        self.diagnostics.push(diagnostic);
        self.diagnostics.len() - 1
    }

    pub(crate) fn symbol(&self, s: SymbolId) -> &Symbol {
        &self.symbols[s as usize]
    }

    pub(crate) fn sym(&mut self, s: SymbolId) -> &mut Symbol {
        &mut self.symbols[s as usize]
    }

    pub(crate) fn links(&self, s: SymbolId) -> &SymbolLinks {
        &self.symbols[s as usize].links
    }

    pub(crate) fn links_mut(&mut self, s: SymbolId) -> &mut SymbolLinks {
        &mut self.symbols[s as usize].links
    }

    pub(crate) fn ty(&self, t: TypeId) -> &Type {
        &self.types[t as usize - 1]
    }

    pub(crate) fn ty_mut(&mut self, t: TypeId) -> &mut Type {
        &mut self.types[t as usize - 1]
    }

    pub(crate) fn flags(&self, t: TypeId) -> u32 {
        self.ty(t).flags
    }

    pub(crate) fn object_flags(&self, t: TypeId) -> u32 {
        let ty = self.ty(t);
        if ty.flags & (type_flags::UNION_OR_INTERSECTION | type_flags::OBJECT) != 0 || ty.flags & 0 != 0 {
            ty.object_flags
        } else {
            0
        }
    }

    pub(crate) fn symbol_flags_of(&self, s: SymbolId) -> u32 {
        self.symbol(s).flags
    }

    pub(crate) fn has_object_flags(&self, t: TypeId, flags: u32) -> bool {
        self.ty(t).object_flags & flags != 0
    }

    pub(crate) fn is_reference_type(&self, t: TypeId) -> bool {
        self.flags(t) & type_flags::OBJECT != 0 && self.ty(t).object_flags & object_flags::REFERENCE != 0
    }

    pub(crate) fn is_alias_symbol(&self, s: SymbolId) -> bool {
        self.symbol(s).flags & symbol_flags::ALIAS != 0
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn initialize_global_types(&mut self) {}
}
