//! `formattingScanner.ts`: tokens with the trivia around them, rescanned as the node they belong
//! to needs.

use rustaco_ts_syntax::ast::NodeId;
use rustaco_ts_syntax::kind as k;
use rustaco_ts_syntax::scanner::Scanner;
use rustaco_ts_syntax::schema::F;

use super::context::Range;
use crate::cst::Cst;

#[derive(Clone, Debug)]
pub struct TokenInfo {
    pub leading: Option<Vec<Range>>,
    pub token: Range,
    pub trailing: Option<Vec<Range>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rescan {
    None,
    GreaterThan,
    Slash,
    Template,
    JsxIdentifier,
    JsxText,
    JsxAttributeValue,
}

fn is_trivia(kind: u16) -> bool {
    (k::SINGLE_LINE_COMMENT_TRIVIA..=k::CONFLICT_MARKER_TRIVIA).contains(&kind)
}

pub struct FormattingScanner<'a> {
    scanner: Scanner<'a>,
    start: usize,
    end: usize,
    was_new_line: bool,
    leading: Option<Vec<Range>>,
    trailing: Option<Vec<Range>>,
    saved: usize,
    last_action: Option<Rescan>,
    last: Option<TokenInfo>,
}

impl<'a> FormattingScanner<'a> {
    pub fn new(text: &'a [u16], jsx: bool, start: usize, end: usize) -> Self {
        let mut scanner = Scanner::new(text, 99, jsx);
        scanner.skip_trivia = false;
        scanner.reset_token_state(start);
        FormattingScanner { scanner, start, end, was_new_line: true, leading: None, trailing: None, saved: 0, last_action: None, last: None }
    }

    pub fn advance(&mut self) {
        self.last = None;
        if self.scanner.full_start_pos != self.start {
            self.was_new_line = self.trailing.as_ref().and_then(|t| t.last()).is_some_and(|t| t.kind == k::NEW_LINE_TRIVIA);
        } else {
            self.scanner.scan();
        }
        self.leading = None;
        self.trailing = None;
        let mut pos = self.scanner.full_start_pos;
        while pos < self.end {
            let token = self.scanner.token;
            if !is_trivia(token) {
                break;
            }
            self.scanner.scan();
            let item = Range { pos, end: self.scanner.full_start_pos, kind: token };
            pos = self.scanner.full_start_pos;
            self.leading.get_or_insert_with(Vec::new).push(item);
        }
        self.saved = self.scanner.full_start_pos;
    }

    fn expected_action(&self, cst: &Cst, node: NodeId) -> Rescan {
        let kind = cst.kind(node);
        if matches!(
            kind,
            k::GREATER_THAN_EQUALS_TOKEN
                | k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
                | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
                | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
                | k::GREATER_THAN_GREATER_THAN_TOKEN
        ) {
            return Rescan::GreaterThan;
        }
        if kind == k::REGULAR_EXPRESSION_LITERAL {
            return Rescan::Slash;
        }
        if kind == k::TEMPLATE_MIDDLE || kind == k::TEMPLATE_TAIL {
            return Rescan::Template;
        }
        let parent = cst.parent(node);
        let parent_kind = if parent == 0 { 0 } else { cst.kind(parent) };
        if matches!(parent_kind, k::JSX_ATTRIBUTE | k::JSX_OPENING_ELEMENT | k::JSX_CLOSING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT)
            && ((k::BREAK_KEYWORD..=k::DEFER_KEYWORD).contains(&kind) || kind == k::IDENTIFIER)
        {
            return Rescan::JsxIdentifier;
        }
        if kind == k::JSX_TEXT || kind == k::JSX_ELEMENT && self.last.as_ref().is_some_and(|l| l.token.kind == k::JSX_TEXT) {
            return Rescan::JsxText;
        }
        if parent_kind == k::JSX_ATTRIBUTE && cst.child(parent, F::Initializer) == node {
            return Rescan::JsxAttributeValue;
        }
        Rescan::None
    }

    fn next_token(&mut self, expected: Rescan) -> u16 {
        let token = self.scanner.token;
        self.last_action = Some(Rescan::None);
        match expected {
            Rescan::GreaterThan => {
                if token == k::GREATER_THAN_TOKEN {
                    self.last_action = Some(expected);
                    return self.scanner.re_scan_greater_token();
                }
            }
            Rescan::Slash => {
                if token == k::SLASH_TOKEN || token == k::SLASH_EQUALS_TOKEN {
                    self.last_action = Some(expected);
                    return self.scanner.re_scan_slash_token();
                }
            }
            Rescan::Template => {
                if token == k::CLOSE_BRACE_TOKEN {
                    self.last_action = Some(expected);
                    return self.scanner.re_scan_template_token(false);
                }
            }
            Rescan::JsxIdentifier => {
                self.last_action = Some(expected);
                return self.scanner.scan_jsx_identifier();
            }
            Rescan::JsxText => {
                self.last_action = Some(expected);
                return self.scanner.re_scan_jsx_token_single_line();
            }
            Rescan::JsxAttributeValue => {
                self.last_action = Some(expected);
                return self.scanner.re_scan_jsx_attribute_value();
            }
            Rescan::None => {}
        }
        token
    }

    fn fixed(&mut self, cst: &Cst, container: NodeId) -> TokenInfo {
        let info = self.last.as_mut().expect("token");
        if cst.is_token(container) && info.token.kind != cst.kind(container) {
            info.token.kind = cst.kind(container);
        }
        info.clone()
    }

    pub fn read_token_info(&mut self, cst: &Cst, node: NodeId) -> TokenInfo {
        let expected = self.expected_action(cst, node);
        if self.last.is_some() && self.last_action == Some(expected) {
            return self.fixed(cst, node);
        }
        if self.scanner.full_start_pos != self.saved {
            self.scanner.reset_token_state(self.saved);
            self.scanner.scan();
        }
        let current = self.next_token(expected);
        let token = Range { pos: self.scanner.full_start_pos, end: self.scanner.pos, kind: current };
        self.trailing = None;
        while self.scanner.full_start_pos < self.end {
            let current = self.scanner.scan();
            if !is_trivia(current) {
                break;
            }
            let trivia = Range { pos: self.scanner.full_start_pos, end: self.scanner.pos, kind: current };
            self.trailing.get_or_insert_with(Vec::new).push(trivia);
            if current == k::NEW_LINE_TRIVIA {
                self.scanner.scan();
                break;
            }
        }
        self.last = Some(TokenInfo { leading: self.leading.clone(), token, trailing: self.trailing.clone() });
        self.fixed(cst, node)
    }

    pub fn read_eof_token_range(&self) -> Range {
        Range { pos: self.scanner.full_start_pos, end: self.scanner.pos, kind: k::END_OF_FILE_TOKEN }
    }

    fn current_kind(&self) -> u16 {
        self.last.as_ref().map_or(self.scanner.token, |l| l.token.kind)
    }

    pub fn is_on_token(&self) -> bool {
        let current = self.current_kind();
        current != k::END_OF_FILE_TOKEN && !is_trivia(current)
    }

    pub fn is_on_eof(&self) -> bool {
        self.current_kind() == k::END_OF_FILE_TOKEN
    }

    pub fn current_leading_trivia(&self) -> Option<Vec<Range>> {
        self.leading.clone()
    }

    pub fn last_trailing_trivia_was_new_line(&self) -> bool {
        self.was_new_line
    }

    fn skip_to(&mut self, position: usize) {
        self.scanner.reset_token_state(position);
        self.saved = self.scanner.full_start_pos;
        self.last_action = None;
        self.last = None;
        self.was_new_line = false;
        self.leading = None;
        self.trailing = None;
    }

    pub fn skip_to_end_of(&mut self, end: usize) {
        self.skip_to(end);
    }

    pub fn skip_to_start_of(&mut self, pos: usize) {
        self.skip_to(pos);
    }

    pub fn token_full_start(&self) -> usize {
        self.last.as_ref().map_or(self.scanner.token_start, |l| l.token.pos)
    }
}
