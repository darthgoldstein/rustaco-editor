//! The checker's diagnostics: like the parser's, with a file, message chains and tags.

use rustaco_ts_syntax::diagnostic::{format_message, Message};
use rustaco_ts_syntax::diagnostics::{REPORTS_DEPRECATED, REPORTS_UNNECESSARY};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageChain {
    pub code: u32,
    pub category: u32,
    pub text: Vec<u16>,
    pub next: Vec<MessageChain>,
    /// The code and text the diagnostic is sorted and deduplicated by, when not its own.
    pub canonical_head: Option<Box<(u32, Vec<u16>)>>,
}

impl MessageChain {
    pub fn new(message: Message, args: &[&[u16]]) -> Self {
        MessageChain {
            code: message.code,
            category: message.category,
            text: format_message(message.text, args),
            next: Vec::new(),
            canonical_head: None,
        }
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
    /// Related information that has its file's positions without holding the file.
    pub detached: bool,
}

impl Diagnostic {
    pub fn new(file: Option<usize>, start: u32, length: u32, message: MessageChain) -> Self {
        let reports_unnecessary = REPORTS_UNNECESSARY.contains(&message.code);
        let reports_deprecated = REPORTS_DEPRECATED.contains(&message.code);
        Diagnostic { file, start, length, message, related: Vec::new(), reports_unnecessary, reports_deprecated, detached: false }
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
        .then(sort_code(&a.message).cmp(&sort_code(&b.message)))
        .then_with(|| compare_message_text(&a.message, &b.message))
}

fn sort_code(chain: &MessageChain) -> u32 {
    chain.canonical_head.as_ref().map_or(chain.code, |c| c.0)
}

fn sort_text(chain: &MessageChain) -> &[u16] {
    chain.canonical_head.as_ref().map_or(&chain.text, |c| &c.1)
}

fn compare_message_text(a: &MessageChain, b: &MessageChain) -> Ordering {
    sort_text(a)
        .cmp(sort_text(b))
        .then_with(|| compare_chains(&a.next, &b.next))
        .then_with(|| b.canonical_head.is_some().cmp(&a.canonical_head.is_some()))
}

/// `compareMessageChain`: by length of each level, then by text. No chain sorts last.
fn compare_chains(a: &[MessageChain], b: &[MessageChain]) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => compare_chain_size(a, b).then_with(|| compare_chain_content(a, b)),
    }
}

fn compare_chain_size(a: &[MessageChain], b: &[MessageChain]) -> Ordering {
    b.len().cmp(&a.len()).then_with(|| {
        for (x, y) in a.iter().zip(b) {
            let order = match (x.next.is_empty(), y.next.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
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
        a.file == b.file
            && a.start == b.start
            && a.length == b.length
            && sort_code(&a.message) == sort_code(&b.message)
            && sort_text(&a.message) == sort_text(&b.message)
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
