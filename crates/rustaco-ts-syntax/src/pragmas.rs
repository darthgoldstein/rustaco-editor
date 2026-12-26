//! `processCommentPragmas` and `processPragmasIntoFields`: the `///` directives and `@ts-check`,
//! `@jsx` comments at the top of a file. TypeScript matches them with regular expressions, which
//! are written out here over UTF-16.

use crate::ast::{AmdDependency, CheckJsDirective, FileReference, Tree};
use crate::chars::{self, is_regex_space, trim_end, trim_start};
use crate::diagnostic::{Diagnostic, Message};
use crate::diagnostics as d;
use crate::kind as k;

/// `PragmaKindFlags`
const TRIPLE_SLASH_XML: u8 = 1;
const SINGLE_LINE: u8 = 2;
const MULTI_LINE: u8 = 4;

struct Argument {
    name: &'static str,
    value: Vec<u16>,
    /// Set for the arguments whose span TypeScript records.
    pos: u32,
    end: u32,
}

struct Entry {
    arguments: Vec<Argument>,
    pos: u32,
    end: u32,
}

impl Entry {
    fn get(&self, name: &str) -> Option<&Argument> {
        self.arguments.iter().find(|a| a.name == name)
    }
}

/// (name, kind, arguments as (name, optional, capture span))
type Definition = (&'static str, u8, &'static [(&'static str, bool, bool)]);

const PRAGMAS: &[Definition] = &[
    (
        "reference",
        TRIPLE_SLASH_XML,
        &[
            ("types", true, true),
            ("lib", true, true),
            ("path", true, true),
            ("no-default-lib", true, false),
            ("resolution-mode", true, false),
            ("preserve", true, false),
        ],
    ),
    ("amd-dependency", TRIPLE_SLASH_XML, &[("path", false, false), ("name", true, false)]),
    ("amd-module", TRIPLE_SLASH_XML, &[("name", false, false)]),
    ("ts-check", SINGLE_LINE, &[]),
    ("ts-nocheck", SINGLE_LINE, &[]),
    ("jsx", MULTI_LINE, &[("factory", false, false)]),
    ("jsxfrag", MULTI_LINE, &[("factory", false, false)]),
    ("jsximportsource", MULTI_LINE, &[("factory", false, false)]),
    ("jsxruntime", MULTI_LINE, &[("factory", false, false)]),
];

fn definition(name: &[u16]) -> Option<&'static Definition> {
    let name = String::from_utf16_lossy(name).to_lowercase();
    PRAGMAS.iter().find(|p| p.0 == name)
}

fn space(unit: u16) -> bool {
    is_regex_space(i32::from(unit))
}

fn line_break(unit: u16) -> bool {
    matches!(unit, 10 | 13 | 0x2028 | 0x2029)
}

/// The first index from `from` where `stop` holds, or the length.
fn run(text: &[u16], from: usize, stop: impl Fn(u16) -> bool) -> usize {
    (from..text.len()).find(|&i| stop(text[i])).unwrap_or(text.len())
}

/// `^\/\/\/\s*<(\S+)\s.*?\/>`: the element name.
fn triple_slash_name(text: &[u16]) -> Option<&[u16]> {
    if !text.starts_with(&[47, 47, 47]) {
        return None;
    }
    let open = run(text, 3, |c| !space(c));
    if text.get(open) != Some(&u16::from(b'<')) {
        return None;
    }
    let name_end = run(text, open + 1, space);
    if name_end == open + 1 || name_end == text.len() {
        return None;
    }
    let rest = &text[name_end + 1..];
    let line = &rest[..run(rest, 0, line_break)];
    line.windows(2).any(|w| w == [47, 62]).then(|| &text[open + 1..name_end])
}

/// `(\s<name>\s*=\s*)(?:(?:'([^']*)')|(?:"([^"]*)"))`, ignoring case: (offset of the value, value).
fn named_argument<'a>(text: &'a [u16], name: &str) -> Option<(usize, &'a [u16])> {
    let lower = |c: u16| if (65..=90).contains(&c) { c + 32 } else { c };
    'starts: for start in 0..text.len() {
        if !space(text[start]) {
            continue;
        }
        let mut i = start + 1;
        for byte in name.bytes() {
            if text.get(i).is_none_or(|&c| lower(c) != u16::from(byte)) {
                continue 'starts;
            }
            i += 1;
        }
        i = run(text, i, |c| !space(c));
        if text.get(i) != Some(&u16::from(b'=')) {
            continue;
        }
        i = run(text, i + 1, |c| !space(c));
        let Some(&quote) = text.get(i).filter(|&&c| c == 34 || c == 39) else {
            continue;
        };
        let end = run(text, i + 1, |c| c == quote);
        if end == text.len() {
            continue;
        }
        return Some((i + 1, &text[i + 1..end]));
    }
    None
}

/// `^\/\/\/?\s*@([^\s:]+)((?:[^\S\r\n]|:).*)?$`: (name, the rest).
fn single_line_pragma(text: &[u16]) -> Option<(&[u16], Option<&[u16]>)> {
    if !text.starts_with(&[47, 47]) {
        return None;
    }
    let after_slashes = if text.get(2) == Some(&47) { 3 } else { 2 };
    let at = run(text, after_slashes, |c| !space(c));
    if text.get(at) != Some(&u16::from(b'@')) {
        return None;
    }
    let name_end = run(text, at + 1, |c| space(c) || c == u16::from(b':'));
    if name_end == at + 1 {
        return None;
    }
    let rest = (name_end < text.len()).then(|| &text[name_end..]);
    Some((&text[at + 1..name_end], rest))
}

/// Every match of `@(\S+)(\s+(?:\S.*)?)?$` with the `g` and `m` flags: (name, the rest).
fn multi_line_pragmas(text: &[u16]) -> Vec<(&[u16], Option<&[u16]>)> {
    let mut matches = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let at = run(text, from, |c| c == u16::from(b'@'));
        if at >= text.len() {
            break;
        }
        let name_end = run(text, at + 1, space);
        if name_end == at + 1 {
            from = at + 1;
            continue;
        }
        let (end, rest) = if name_end == text.len() {
            (name_end, None)
        } else {
            let next = run(text, name_end, |c| !space(c));
            let end = run(text, next, line_break);
            (end, Some(&text[name_end..end]))
        };
        matches.push((&text[at + 1..name_end], rest));
        from = end;
    }
    matches
}

fn add_pragma_for_match(
    pragmas: &mut Vec<(&'static str, Entry)>,
    range: (u32, u32),
    kind: u8,
    name: &[u16],
    rest: Option<&[u16]>,
) {
    let Some(&(name, pragma_kind, parameters)) = definition(name) else {
        return;
    };
    if pragma_kind & kind == 0 {
        return;
    }
    let mut arguments = Vec::new();
    if let Some(rest) = rest.filter(|r| !r.is_empty()) {
        let trimmed = trim_start(trim_end(rest));
        let mut words = trimmed.split(|&c| space(c)).filter(|w| !w.is_empty());
        for &(parameter, optional, _) in parameters {
            match words.next() {
                Some(word) => arguments.push(Argument { name: parameter, value: word.to_vec(), pos: 0, end: 0 }),
                None if !optional => return,
                None => {}
            }
        }
    }
    pragmas.push((name, Entry { arguments, pos: range.0, end: range.1 }));
}

fn extract_pragmas(pragmas: &mut Vec<(&'static str, Entry)>, range: &chars::CommentRange, text: &[u16]) {
    let span = (range.pos as u32, range.end as u32);
    if range.kind == k::SINGLE_LINE_COMMENT_TRIVIA {
        if let Some(name) = triple_slash_name(text) {
            let Some(&(name, kind, parameters)) = definition(name) else {
                return;
            };
            if kind & TRIPLE_SLASH_XML == 0 {
                return;
            }
            let mut arguments = Vec::new();
            for &(parameter, optional, capture_span) in parameters {
                match named_argument(text, parameter) {
                    Some((offset, value)) => {
                        let pos = if capture_span { (range.pos + offset) as u32 } else { 0 };
                        let end = if capture_span { pos + value.len() as u32 } else { 0 };
                        arguments.push(Argument { name: parameter, value: value.to_vec(), pos, end });
                    }
                    None if !optional => return,
                    None => {}
                }
            }
            pragmas.push((name, Entry { arguments, pos: span.0, end: span.1 }));
            return;
        }
        if let Some((name, rest)) = single_line_pragma(text) {
            add_pragma_for_match(pragmas, span, SINGLE_LINE, name, rest);
        }
    } else if range.kind == k::MULTI_LINE_COMMENT_TRIVIA {
        for (name, rest) in multi_line_pragmas(text) {
            add_pragma_for_match(pragmas, span, MULTI_LINE, name, rest);
        }
    }
}

fn report(tree: &mut Tree, pos: u32, length: u32, message: Message) {
    tree.parse_diagnostics.push(Diagnostic::new(pos, length, message, &[]));
}

pub(crate) fn process(text: &[u16], tree: &mut Tree) {
    let mut pragmas = Vec::new();
    for range in chars::leading_comment_ranges(text, 0) {
        extract_pragmas(&mut pragmas, &range, &text[range.pos..range.end]);
    }
    // A `Map` from name to its entries, in the order the names first appeared.
    let mut by_name: Vec<(&'static str, Vec<Entry>)> = Vec::new();
    for (name, entry) in pragmas {
        match by_name.iter_mut().find(|(n, _)| *n == name) {
            Some((_, entries)) => entries.push(entry),
            None => by_name.push((name, vec![entry])),
        }
    }
    for (key, entries) in by_name {
        match key {
            "reference" => {
                for entry in entries {
                    reference(tree, &entry);
                }
            }
            "amd-dependency" => {
                tree.amd_dependencies = entries
                    .iter()
                    .map(|e| AmdDependency {
                        name: e.get("name").map(|a| a.value.clone()),
                        path: e.get("path").map(|a| a.value.clone()),
                    })
                    .collect();
            }
            "amd-module" => {
                for entry in &entries {
                    if tree.module_name.as_ref().is_some_and(|n| !n.is_empty()) {
                        report(tree, entry.pos, entry.end - entry.pos, d::An_AMD_module_cannot_have_multiple_name_assignments);
                    }
                    tree.module_name = entry.get("name").map(|a| a.value.clone());
                }
            }
            "ts-check" | "ts-nocheck" => {
                for entry in &entries {
                    if tree.check_js_directive.is_none_or(|current| entry.pos > current.pos) {
                        tree.check_js_directive =
                            Some(CheckJsDirective { enabled: key == "ts-check", pos: entry.pos, end: entry.end });
                    }
                }
            }
            _ => {
                for entry in &entries {
                    tree.jsx_pragmas.push((key, entry.get("factory").map(|a| a.value.clone())));
                }
            }
        }
    }
}

fn reference(tree: &mut Tree, entry: &Entry) {
    let preserve = entry.get("preserve").is_some_and(|a| crate::scanner::eq_str(&a.value, "true"));
    let file = |a: &Argument, resolution_mode| FileReference {
        pos: a.pos,
        end: a.end,
        file_name: a.value.clone(),
        resolution_mode,
        preserve,
    };
    if entry.get("no-default-lib").is_some_and(|a| crate::scanner::eq_str(&a.value, "true")) {
        tree.has_no_default_lib = true;
    } else if let Some(types) = entry.get("types") {
        let mode = match entry.get("resolution-mode").map(|a| a.value.as_slice()).filter(|v| !v.is_empty()) {
            None => None,
            Some(value) if crate::scanner::eq_str(value, "import") => Some(99),
            Some(value) if crate::scanner::eq_str(value, "require") => Some(1),
            Some(_) => {
                report(tree, types.pos, types.end - types.pos, d::resolution_mode_should_be_either_require_or_import);
                None
            }
        };
        let reference = file(types, mode);
        tree.type_reference_directives.push(reference);
    } else if let Some(lib) = entry.get("lib") {
        let reference = file(lib, None);
        tree.lib_reference_directives.push(reference);
    } else if let Some(path) = entry.get("path") {
        let reference = file(path, None);
        tree.referenced_files.push(reference);
    } else {
        report(tree, entry.pos, entry.end - entry.pos, d::Invalid_reference_directive_syntax);
    }
}
