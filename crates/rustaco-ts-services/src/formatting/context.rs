//! `FormattingContext`: the pair of tokens a rule is asked about.

use rustaco_ts_syntax::ast::NodeId;
use rustaco_ts_syntax::kind as k;

use super::Settings;
use crate::cst::Cst;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestKind {
    Document,
    Selection,
    OnEnter,
    OnSemicolon,
    OnOpeningCurly,
    OnClosingCurly,
}

/// A token or a piece of trivia.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Range {
    pub pos: usize,
    pub end: usize,
    pub kind: u16,
}

pub struct Context<'c, 'a> {
    pub cst: &'c mut Cst<'a>,
    pub options: &'c Settings,
    pub request: RequestKind,
    pub current: Range,
    pub next: Range,
    pub current_parent: NodeId,
    pub next_parent: NodeId,
    pub context_node: NodeId,
    cache: [Option<bool>; 5],
}

impl<'c, 'a> Context<'c, 'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cst: &'c mut Cst<'a>,
        options: &'c Settings,
        request: RequestKind,
        current: Range,
        current_parent: NodeId,
        next: Range,
        next_parent: NodeId,
        context_node: NodeId,
    ) -> Self {
        Context { cst, options, request, current, next, current_parent, next_parent, context_node, cache: [None; 5] }
    }

    fn cached(&mut self, at: usize, compute: impl FnOnce(&mut Self) -> bool) -> bool {
        if let Some(value) = self.cache[at] {
            return value;
        }
        let value = compute(self);
        self.cache[at] = Some(value);
        value
    }

    fn node_on_one_line(&mut self, node: NodeId) -> bool {
        self.cst.line(self.cst.start(node)) == self.cst.line(self.cst.end(node))
    }

    fn block_on_one_line(&mut self, node: NodeId) -> bool {
        let open = self.cst.child_of_kind(node, k::OPEN_BRACE_TOKEN);
        let close = self.cst.child_of_kind(node, k::CLOSE_BRACE_TOKEN);
        match (open, close) {
            (Some(open), Some(close)) => self.cst.line(self.cst.end(open)) == self.cst.line(self.cst.start(close)),
            _ => false,
        }
    }

    pub fn context_node_on_one_line(&mut self) -> bool {
        self.cached(0, |c| c.node_on_one_line(c.context_node))
    }

    pub fn next_node_on_one_line(&mut self) -> bool {
        self.cached(1, |c| c.node_on_one_line(c.next_parent))
    }

    pub fn tokens_on_same_line(&mut self) -> bool {
        self.cached(2, |c| c.cst.line(c.current.pos) == c.cst.line(c.next.pos))
    }

    pub fn context_block_on_one_line(&mut self) -> bool {
        self.cached(3, |c| c.block_on_one_line(c.context_node))
    }

    pub fn next_block_on_one_line(&mut self) -> bool {
        self.cached(4, |c| c.block_on_one_line(c.next_parent))
    }
}
