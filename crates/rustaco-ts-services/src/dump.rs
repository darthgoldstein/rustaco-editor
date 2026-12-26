//! Results as JSON, in the form `tests/conformance/ts-service-run.cjs` builds from the pinned
//! compiler's.

use std::fmt::Write;

use rustaco_ts_syntax::diagnostic::Diagnostic;

use crate::navigation::{NavigationTree, Span};

pub fn string(out: &mut String, units: &[u16]) {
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

pub fn array<T>(out: &mut String, items: &[T], mut item: impl FnMut(&mut String, &T)) {
    out.push('[');
    for (i, value) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        item(out, value);
    }
    out.push(']');
}

/// `[code, category, start, length, message, related]`.
pub fn diagnostic(out: &mut String, d: &Diagnostic) {
    write!(out, "[{},{},{},{},", d.code, d.category, d.start, d.length).unwrap();
    string(out, &d.message);
    out.push(',');
    array(out, &d.related, diagnostic);
    out.push(']');
}

fn span(out: &mut String, (start, length): &Span) {
    write!(out, "{{\"start\":{start},\"length\":{length}}}").unwrap();
}

/// The object `getNavigationTree` returns.
pub fn navigation_tree(out: &mut String, tree: &NavigationTree) {
    out.push_str("{\"text\":");
    string(out, &tree.text);
    write!(out, ",\"kind\":\"{}\",\"kindModifiers\":\"{}\",\"spans\":", tree.kind, tree.kind_modifiers).unwrap();
    array(out, &tree.spans, span);
    if let Some(name_span) = &tree.name_span {
        out.push_str(",\"nameSpan\":");
        span(out, name_span);
    }
    if let Some(children) = &tree.child_items {
        out.push_str(",\"childItems\":");
        array(out, children, navigation_tree);
    }
    out.push('}');
}
