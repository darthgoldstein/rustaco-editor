//! The checker's diagnostics: like the parser's, with a file, message chains and tags.

use rustaco_ts_syntax::diagnostic::{format_message, Message};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageChain {
    pub code: u32,
    pub category: u32,
    pub text: Vec<u16>,
    pub next: Vec<MessageChain>,
}

impl MessageChain {
    pub fn new(message: Message, args: &[&[u16]]) -> Self {
        MessageChain { code: message.code, category: message.category, text: format_message(message.text, args), next: Vec::new() }
    }

    /// `chainDiagnosticMessages`.
    pub fn chain(details: Option<MessageChain>, message: Message, args: &[&[u16]]) -> Self {
        let mut chain = MessageChain::new(message, args);
        chain.next.extend(details);
        chain
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    /// The index of the file in the program; `None` for a global diagnostic.
    pub file: Option<usize>,
    pub start: u32,
    pub length: u32,
    pub message: MessageChain,
    pub related: Vec<Diagnostic>,
    pub reports_unnecessary: bool,
    pub reports_deprecated: bool,
}

impl Diagnostic {
    pub fn new(file: Option<usize>, start: u32, length: u32, message: MessageChain) -> Self {
        Diagnostic { file, start, length, message, related: Vec::new(), reports_unnecessary: false, reports_deprecated: false }
    }

    pub fn code(&self) -> u32 {
        self.message.code
    }
}

use std::cmp::Ordering;

/// `compareDiagnostics`, with the file names the diagnostics' files have.
pub fn compare_diagnostics(a: &Diagnostic, b: &Diagnostic, files: &[&str]) -> Ordering {
    compare_skip_related(a, b, files).then_with(|| compare_related(a, b, files))
}

pub fn compare_skip_related(a: &Diagnostic, b: &Diagnostic, files: &[&str]) -> Ordering {
    let path = |d: &Diagnostic| d.file.map(|f| files[f]);
    path(a)
        .cmp(&path(b))
        .then(a.start.cmp(&b.start))
        .then(a.length.cmp(&b.length))
        .then(a.message.code.cmp(&b.message.code))
        .then_with(|| a.message.text.cmp(&b.message.text))
        .then_with(|| compare_chains(&a.message.next, &b.message.next))
}

/// `compareMessageChain`: by length of each level, then by text.
fn compare_chains(a: &[MessageChain], b: &[MessageChain]) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => compare_chain_size(a, b).then_with(|| compare_chain_content(a, b)),
    }
}

fn compare_chain_size(a: &[MessageChain], b: &[MessageChain]) -> Ordering {
    b.len().cmp(&a.len()).then_with(|| {
        for (x, y) in a.iter().zip(b) {
            let order = match (x.next.is_empty(), y.next.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => compare_chain_size(&x.next, &y.next),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        Ordering::Equal
    })
}

fn compare_chain_content(a: &[MessageChain], b: &[MessageChain]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let order = x.text.cmp(&y.text);
        if order != Ordering::Equal {
            return order;
        }
        if x.next.is_empty() {
            continue;
        }
        let order = compare_chain_content(&x.next, &y.next);
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

fn compare_related(a: &Diagnostic, b: &Diagnostic, files: &[&str]) -> Ordering {
    match (a.related.is_empty(), b.related.is_empty()) {
        (true, true) => Ordering::Equal,
        (false, false) => b.related.len().cmp(&a.related.len()).then_with(|| {
            for (x, y) in a.related.iter().zip(&b.related) {
                let order = compare_diagnostics(x, y, files);
                if order != Ordering::Equal {
                    return order;
                }
            }
            Ordering::Equal
        }),
        (false, true) => Ordering::Less,
        (true, false) => Ordering::Greater,
    }
}

/// `sortAndDeduplicateDiagnostics`.
pub fn sort_and_deduplicate(mut diagnostics: Vec<Diagnostic>, files: &[&str]) -> Vec<Diagnostic> {
    diagnostics.sort_by(|a, b| compare_diagnostics(a, b, files));
    diagnostics.dedup_by(|b, a| {
        a.file == b.file && a.start == b.start && a.length == b.length && a.message.code == b.message.code && a.message.text == b.message.text
    });
    diagnostics
}

/// `flattenDiagnosticMessageText` with `\n`.
pub fn flatten(chain: &MessageChain) -> Vec<u16> {
    fn walk(chain: &MessageChain, indent: usize, out: &mut Vec<u16>) {
        if indent > 0 {
            out.push(u16::from(b'\n'));
            out.extend(std::iter::repeat_n(u16::from(b' '), indent * 2));
        }
        out.extend_from_slice(&chain.text);
        for next in &chain.next {
            walk(next, indent + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(chain, 0, &mut out);
    out
}
