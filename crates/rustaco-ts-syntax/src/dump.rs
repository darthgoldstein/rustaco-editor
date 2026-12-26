//! A tree as JSON, in the form `tests/conformance/ts-parse-run.cjs` builds from the pinned
//! compiler's tree.
//!
//! A node is `[kind, pos, end, flags, text, raw, aux, bits, [properties], jsDoc]`, its properties in
//! `forEachChildTable` order; a node array is `{"p": pos, "e": end, "t": trailingComma, "n": [...]}`.

use std::fmt::Write;

use crate::ast::{FileReference, NodeId, Tree, LIST_BIT};
use crate::diagnostic::Diagnostic;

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

fn optional_string(out: &mut String, units: Option<&[u16]>) {
    match units {
        Some(units) => string(out, units),
        None => out.push_str("null"),
    }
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

fn list(out: &mut String, tree: &Tree, value: u32) {
    let list = tree.list_of(value);
    write!(out, "{{\"p\":{},\"e\":{},\"t\":{},\"n\":", list.pos, list.end, list.has_trailing_comma).unwrap();
    join(out, &list.nodes, |out, &id| node(out, tree, id));
    out.push('}');
}

fn value(out: &mut String, tree: &Tree, slot: u32) {
    if slot == 0 {
        out.push_str("null");
    } else if slot & LIST_BIT != 0 {
        list(out, tree, slot);
    } else {
        node(out, tree, slot);
    }
}

fn node(out: &mut String, tree: &Tree, id: NodeId) {
    let n = tree.node(id);
    write!(out, "[{},{},{},{},", n.kind, n.pos, n.end, n.flags).unwrap();
    optional_string(out, (n.text != 0).then(|| tree.atoms.get(n.text)));
    out.push(',');
    optional_string(out, (n.raw != 0).then(|| tree.atoms.get(n.raw)));
    write!(out, ",{},{},", n.aux, n.bits).unwrap();
    let slots = tree.slot_values(id);
    join(out, slots, |out, &slot| value(out, tree, slot));
    out.push(',');
    value(out, tree, n.js_doc);
    out.push(']');
}

fn diagnostic(out: &mut String, d: &Diagnostic) {
    write!(out, "[{},{},{},", d.code, d.start, d.length).unwrap();
    string(out, &d.message);
    out.push(',');
    join(out, &d.related, diagnostic);
    out.push(']');
}

fn file_reference(out: &mut String, r: &FileReference) {
    write!(out, "[{},{},", r.pos, r.end).unwrap();
    string(out, &r.file_name);
    match r.resolution_mode {
        Some(mode) => write!(out, ",{mode},{}]", r.preserve).unwrap(),
        None => write!(out, ",null,{}]", r.preserve).unwrap(),
    }
}

/// The whole source file as one line of JSON.
pub fn dump(tree: &Tree) -> String {
    let mut out = String::new();
    out.push_str("{\"root\":");
    node(&mut out, tree, tree.root);
    out.push_str(",\"parseDiagnostics\":");
    join(&mut out, &tree.parse_diagnostics, diagnostic);
    out.push_str(",\"jsDocDiagnostics\":");
    join(&mut out, &tree.js_doc_diagnostics, diagnostic);
    out.push_str(",\"commentDirectives\":");
    join(&mut out, &tree.comment_directives, |out, d| write!(out, "[{},{},{}]", d.pos, d.end, d.kind).unwrap());
    out.push_str(",\"referencedFiles\":");
    join(&mut out, &tree.referenced_files, file_reference);
    out.push_str(",\"typeReferenceDirectives\":");
    join(&mut out, &tree.type_reference_directives, file_reference);
    out.push_str(",\"libReferenceDirectives\":");
    join(&mut out, &tree.lib_reference_directives, file_reference);
    out.push_str(",\"amdDependencies\":");
    join(&mut out, &tree.amd_dependencies, |out, a| {
        out.push('[');
        optional_string(out, a.name.as_deref());
        out.push(',');
        optional_string(out, a.path.as_deref());
        out.push(']');
    });
    out.push_str(",\"moduleName\":");
    optional_string(&mut out, tree.module_name.as_deref());
    write!(out, ",\"hasNoDefaultLib\":{}", tree.has_no_default_lib).unwrap();
    match tree.check_js_directive {
        Some(c) => write!(out, ",\"checkJsDirective\":[{},{},{}]", c.enabled, c.pos, c.end).unwrap(),
        None => out.push_str(",\"checkJsDirective\":null"),
    }
    match tree.external_module_indicator {
        0 => out.push_str(",\"externalModuleIndicator\":null"),
        id => write!(out, ",\"externalModuleIndicator\":[{},{}]", tree.kind(id), tree.node(id).pos).unwrap(),
    }
    write!(out, ",\"isDeclarationFile\":{},\"scriptKind\":{}}}", tree.is_declaration_file, tree.script_kind).unwrap();
    out
}
