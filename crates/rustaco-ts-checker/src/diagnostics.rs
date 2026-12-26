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
