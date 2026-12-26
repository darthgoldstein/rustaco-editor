//! A bound tree as JSON, in the form `tests/conformance/ts-bind-run.cjs` builds from the pinned
//! compiler's.
//!
//! Nodes are numbered in preorder (a node's JSDoc before its children), symbols and flow nodes in
//! the order they are first referred to, so that the two sides agree on the numbers.

use std::collections::HashMap;
use std::fmt::Write;

use rustaco_ts_syntax::ast::{Atom, NodeId, Tree};
use rustaco_ts_syntax::diagnostic::Diagnostic;

use crate::{flow, Bound, FlowData, FlowId, SymbolId, TableId};

struct Dumper<'a> {
    tree: &'a Tree,
    bound: &'a Bound,
    order: Vec<NodeId>,
    index: HashMap<NodeId, usize>,
    symbols: Vec<SymbolId>,
    symbol_index: HashMap<SymbolId, usize>,
    flows: Vec<FlowId>,
    flow_index: HashMap<FlowId, usize>,
}

fn string(out: &mut String, units: &[u16]) {
    out.push('"');
    for unit in char::decode_utf16(units.iter().copied()) {
        match unit {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok(c) if c < ' ' => write!(out, "\\u{:04x}", u32::from(c)).unwrap(),
            Ok(c) => out.push(c),
            Err(lone) => write!(out, "\\u{:04x}", lone.unpaired_surrogate()).unwrap(),
        }
    }
    out.push('"');
}

fn join<T>(out: &mut String, items: &[T], mut item: impl FnMut(&mut String, &T)) {
    out.push('[');
    for (i, value) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        item(out, value);
    }
    out.push(']');
}

fn diagnostic(out: &mut String, d: &Diagnostic) {
    write!(out, "[{},{},{},{},", d.code, d.category, d.start, d.length).unwrap();
    string(out, &d.message);
    out.push(',');
    join(out, &d.related, diagnostic);
    out.push(']');
}

impl Dumper<'_> {
    /// The preorder of the tree.
    fn number_nodes(&mut self) {
        let mut stack = vec![self.tree.root];
        while let Some(id) = stack.pop() {
            if self.index.contains_key(&id) {
                continue;
            }
            self.index.insert(id, self.order.len());
            self.order.push(id);
            let mut children = self.tree.js_doc(id).to_vec();
            self.tree.for_each_child(id, &mut |child| {
                children.push(child);
                false
            });
            stack.extend(children.into_iter().rev());
        }
    }

    fn node(&self, out: &mut String, node: NodeId) {
        match self.index.get(&node) {
            Some(i) => write!(out, "{i}").unwrap(),
            None if node == 0 => out.push_str("null"),
            None => out.push_str("\"detached\""),
        }
    }

    fn symbol(&mut self, out: &mut String, symbol: SymbolId) {
        if symbol == 0 {
            out.push_str("null");
            return;
        }
        let next = self.symbols.len();
        let i = *self.symbol_index.entry(symbol).or_insert(next);
        if i == next {
            self.symbols.push(symbol);
        }
        write!(out, "{i}").unwrap();
    }

    fn flow(&mut self, out: &mut String, id: FlowId) {
        if id == 0 {
            out.push_str("null");
            return;
        }
        let next = self.flows.len();
        let i = *self.flow_index.entry(id).or_insert(next);
        if i == next {
            self.flows.push(id);
        }
        write!(out, "{i}").unwrap();
    }

    fn name(&self, out: &mut String, atom: Atom) {
        let text = self.tree.atoms.get(atom);
        // `__#<symbol id>@name`: the ids are each side's own.
        let prefix: [u16; 3] = [u16::from(b'_'), u16::from(b'_'), u16::from(b'#')];
        if text.starts_with(&prefix) {
            if let Some(at) = text.iter().position(|&c| c == u16::from(b'@')) {
                let mut normalized = prefix.to_vec();
                normalized.extend_from_slice(&text[at..]);
                string(out, &normalized);
                return;
            }
        }
        string(out, text);
    }

    fn table(&mut self, out: &mut String, table: TableId) {
        if table == 0 {
            out.push_str("null");
            return;
        }
        let entries = self.bound.table(table).entries.clone();
        join(out, &entries, |out, &(name, symbol)| {
            out.push('[');
            self.name(out, name);
            out.push(',');
            self.symbol(out, symbol);
            out.push(']');
        });
    }
}

/// The whole bound file as one line of JSON.
pub fn dump(tree: &Tree, bound: &Bound) -> String {
    let mut d = Dumper {
        tree,
        bound,
        order: Vec::new(),
        index: HashMap::new(),
        symbols: Vec::new(),
        symbol_index: HashMap::new(),
        flows: Vec::new(),
        flow_index: HashMap::new(),
    };
    d.number_nodes();
    let mut out = String::from("{\"nodes\":");
    let order = d.order.clone();
    join(&mut out, &order, |out, &id| {
        let n = *bound.node(id);
        write!(out, "[{},{},", tree.kind(id), tree.flags(id)).unwrap();
        d.symbol(out, n.symbol);
        out.push(',');
        d.symbol(out, n.local_symbol);
        out.push(',');
        d.table(out, n.locals);
        for f in [n.flow_node, n.end_flow_node, n.return_flow_node, n.fallthrough_flow_node] {
            out.push(',');
            d.flow(out, f);
        }
        let (when_true, when_false) = bound.conditional_flows.get(&id).copied().unwrap_or_default();
        out.push(',');
        d.flow(out, when_true);
        out.push(',');
        d.flow(out, when_false);
        write!(out, ",{},", n.possibly_exhaustive).unwrap();
        d.node(out, n.next_container);
        out.push(']');
    });
    out.push_str(",\"jsGlobalAugmentations\":");
    d.table(&mut out, bound.js_global_augmentations);
    out.push_str(",\"patternAmbientModules\":");
    join(&mut out, &bound.pattern_ambient_modules, |out, p| {
        out.push('[');
        string(out, &p.prefix);
        out.push(',');
        string(out, &p.suffix);
        out.push(',');
        d.symbol(out, p.symbol);
        out.push(']');
    });

    let mut symbols = Vec::new();
    let mut flows = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < d.symbols.len() || j < d.flows.len() {
        let mut row = String::new();
        if i < d.symbols.len() {
            let symbol = bound.symbol(d.symbols[i]).clone();
            i += 1;
            write!(row, "[{},", symbol.flags).unwrap();
            d.name(&mut row, symbol.name);
            row.push(',');
            join(&mut row, &symbol.declarations, |row, &n| d.node(row, n));
            row.push(',');
            d.node(&mut row, symbol.value_declaration);
            for table in [symbol.members, symbol.exports, symbol.global_exports] {
                row.push(',');
                d.table(&mut row, table);
            }
            row.push(',');
            d.symbol(&mut row, symbol.parent);
            row.push(',');
            d.symbol(&mut row, symbol.export_symbol);
            match symbol.const_enum_only_module {
                Some(value) => write!(row, ",{value}").unwrap(),
                None => row.push_str(",null"),
            }
            write!(row, ",{},", symbol.is_replaceable_by_method).unwrap();
            join(&mut row, &symbol.assignment_declaration_members, |row, &n| d.node(row, n));
            row.push(']');
            symbols.push(row);
        } else {
            let id = d.flows[j];
            let node = bound.flow_nodes[id as usize].clone();
            j += 1;
            let mut node_flags = node.flags;
            // The unreachable node is one object for every file in TypeScript.
            if node_flags & flow::UNREACHABLE != 0 {
                node_flags &= !(flow::REFERENCED | flow::SHARED);
            }
            write!(row, "[{node_flags},").unwrap();
            match &node.data {
                FlowData::None => row.push_str("null"),
                FlowData::Node(n) => d.node(&mut row, *n),
                FlowData::Switch { statement, start, end } => {
                    row.push('[');
                    d.node(&mut row, *statement);
                    write!(row, ",{start},{end}]").unwrap();
                }
                FlowData::Reduce { target, antecedents } => {
                    row.push('[');
                    d.flow(&mut row, *target);
                    row.push(',');
                    join(&mut row, antecedents, |row, &a| d.flow(row, a));
                    row.push(']');
                }
            }
            row.push(',');
            if node.flags & flow::LABEL != 0 {
                join(&mut row, &node.antecedents, |row, &a| d.flow(row, a));
            } else {
                d.flow(&mut row, node.antecedent);
            }
            row.push(']');
            flows.push(row);
        }
    }
    out.push_str(",\"symbols\":[");
    out.push_str(&symbols.join(","));
    out.push_str("],\"flows\":[");
    out.push_str(&flows.join(","));
    write!(out, "],\"symbolCount\":{},\"classifiableNames\":", bound.symbol_count).unwrap();
    join(&mut out, &bound.classifiable_names, |out, &a| d.name(out, a));
    out.push_str(",\"commonJsModuleIndicator\":");
    d.node(&mut out, bound.common_js_module_indicator);
    out.push_str(",\"bindDiagnostics\":");
    join(&mut out, &bound.bind_diagnostics, diagnostic);
    out.push_str(",\"bindSuggestionDiagnostics\":");
    join(&mut out, &bound.bind_suggestion_diagnostics, diagnostic);
    out.push('}');
    out
}
