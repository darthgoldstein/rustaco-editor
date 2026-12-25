//! Monaco's JSON tokenizer (`languages/features/json/tokenization.js`), with the scanner of `jsonc-parser` it runs
//! on. JSON is the one bundled language whose tokenizer is not a Monarch definition.

use std::rc::Rc;

use crate::monarch::Token;

/// `ScanError`: the values the state is compared by.
const NO_ERROR: u8 = 0;
const END_OF_COMMENT: u8 = 1;
const END_OF_STRING: u8 = 2;
const END_OF_NUMBER: u8 = 3;
const INVALID_UNICODE: u8 = 4;
const INVALID_ESCAPE: u8 = 5;
const INVALID_CHARACTER: u8 = 6;

/// `ParentsStack`: the open objects and arrays.
#[derive(Debug)]
struct Parents {
    parent: Option<Rc<Parents>>,
    array: bool,
}

/// `JSONState`.
#[derive(Clone, Debug, Default)]
pub struct JsonState {
    /// `null` until a line has a token.
    scan_error: Option<u8>,
    last_was_colon: bool,
    parents: Option<Rc<Parents>>,
}

impl JsonState {
    pub fn equals(&self, other: &JsonState) -> bool {
        self.scan_error == other.scan_error
            && self.last_was_colon == other.last_was_colon
            && parents_equal(&self.parents, &other.parents)
    }
}

/// `ParentsStack.equals`. When one stack ends before the other, Monaco answers true, and so does the port.
fn parents_equal(a: &Option<Rc<Parents>>, b: &Option<Rc<Parents>>) -> bool {
    if a.is_some() != b.is_some() {
        return false;
    }
    let (mut a, mut b) = (a, b);
    while let (Some(x), Some(y)) = (a, b) {
        if Rc::ptr_eq(x, y) {
            return true;
        }
        if x.array != y.array {
            return false;
        }
        a = &x.parent;
        b = &y.parent;
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    OpenBrace,
    CloseBrace,
    OpenBracket,
    CloseBracket,
    Comma,
    Colon,
    Keyword,
    String,
    Number,
    LineComment,
    BlockComment,
    Other,
}

struct Scanner<'t> {
    text: &'t [u16],
    pos: usize,
    error: u8,
}

fn is_digit(u: Option<&u16>) -> bool {
    u.is_some_and(|&u| (48..=57).contains(&u))
}

fn is_white_space(u: u16) -> bool {
    u == 32 || u == 9
}

fn is_line_break(u: u16) -> bool {
    u == 10 || u == 13
}

fn is_unknown_content(u: u16) -> bool {
    !is_white_space(u)
        && !is_line_break(u)
        && !matches!(
            char::from_u32(u32::from(u)),
            Some('}' | ']' | '{' | '[' | '"' | ':' | ',' | '/')
        )
}

impl Scanner<'_> {
    fn at(&self, i: usize) -> Option<&u16> {
        self.text.get(i)
    }

    fn is(&self, i: usize, c: char) -> bool {
        self.at(i).is_some_and(|&u| u32::from(u) == c as u32)
    }

    /// `scanNext`: the kind of the next token, with `pos` after it. `None` at the end.
    fn scan(&mut self) -> Option<Kind> {
        self.error = NO_ERROR;
        let code = *self.at(self.pos)?;
        if is_white_space(code) {
            while self.at(self.pos).is_some_and(|&u| is_white_space(u)) {
                self.pos += 1;
            }
            return Some(Kind::Other);
        }
        if is_line_break(code) {
            self.pos += 1;
            if code == 13 && self.at(self.pos) == Some(&10) {
                self.pos += 1;
            }
            return Some(Kind::Other);
        }
        let single = match char::from_u32(u32::from(code)) {
            Some('{') => Some(Kind::OpenBrace),
            Some('}') => Some(Kind::CloseBrace),
            Some('[') => Some(Kind::OpenBracket),
            Some(']') => Some(Kind::CloseBracket),
            Some(':') => Some(Kind::Colon),
            Some(',') => Some(Kind::Comma),
            _ => None,
        };
        if single.is_some() {
            self.pos += 1;
            return single;
        }
        if self.is(self.pos, '"') {
            self.pos += 1;
            self.scan_string();
            return Some(Kind::String);
        }
        if self.is(self.pos, '/') {
            return Some(self.scan_slash());
        }
        if self.is(self.pos, '-') {
            self.pos += 1;
            if !is_digit(self.at(self.pos)) {
                return Some(Kind::Other);
            }
            self.scan_number();
            return Some(Kind::Number);
        }
        if is_digit(Some(&code)) {
            self.scan_number();
            return Some(Kind::Number);
        }
        let start = self.pos;
        while self.at(self.pos).is_some_and(|&u| is_unknown_content(u)) {
            self.pos += 1;
        }
        let word = String::from_utf16_lossy(&self.text[start..self.pos]);
        Some(if matches!(&word[..], "true" | "false" | "null") {
            Kind::Keyword
        } else {
            Kind::Other
        })
    }

    fn scan_slash(&mut self) -> Kind {
        let len = self.text.len();
        if self.is(self.pos + 1, '/') {
            self.pos += 2;
            while self.at(self.pos).is_some_and(|&u| !is_line_break(u)) {
                self.pos += 1;
            }
            return Kind::LineComment;
        }
        if self.is(self.pos + 1, '*') {
            self.pos += 2;
            let mut closed = false;
            while self.pos + 1 < len {
                if self.is(self.pos, '*') && self.is(self.pos + 1, '/') {
                    self.pos += 2;
                    closed = true;
                    break;
                }
                self.pos += 1;
            }
            if !closed {
                self.pos += 1;
                self.error = END_OF_COMMENT;
            }
            return Kind::BlockComment;
        }
        self.pos += 1;
        Kind::Other
    }

    fn skip_digits(&mut self) {
        while is_digit(self.at(self.pos)) {
            self.pos += 1;
        }
    }

    fn scan_number(&mut self) {
        if self.is(self.pos, '0') {
            self.pos += 1;
        } else {
            self.pos += 1;
            self.skip_digits();
        }
        if self.is(self.pos, '.') {
            self.pos += 1;
            if !is_digit(self.at(self.pos)) {
                self.error = END_OF_NUMBER;
                return;
            }
            self.skip_digits();
        }
        if self.is(self.pos, 'e') || self.is(self.pos, 'E') {
            self.pos += 1;
            if self.is(self.pos, '+') || self.is(self.pos, '-') {
                self.pos += 1;
            }
            if is_digit(self.at(self.pos)) {
                self.skip_digits();
            } else {
                self.error = END_OF_NUMBER;
            }
        }
    }

    fn scan_string(&mut self) {
        loop {
            let Some(&ch) = self.at(self.pos) else {
                self.error = END_OF_STRING;
                return;
            };
            if ch == 34 {
                self.pos += 1;
                return;
            }
            if ch == 92 {
                self.pos += 1;
                let Some(&escaped) = self.at(self.pos) else {
                    self.error = END_OF_STRING;
                    return;
                };
                self.pos += 1;
                match char::from_u32(u32::from(escaped)) {
                    Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => {}
                    Some('u') => {
                        let mut digits = 0;
                        while digits < 4
                            && self.at(self.pos).is_some_and(|&u| {
                                char::from_u32(u32::from(u)).is_some_and(|c| c.is_ascii_hexdigit())
                            })
                        {
                            self.pos += 1;
                            digits += 1;
                        }
                        if digits < 4 {
                            self.error = INVALID_UNICODE;
                        }
                    }
                    _ => self.error = INVALID_ESCAPE,
                }
                continue;
            }
            if ch <= 0x1F {
                if is_line_break(ch) {
                    self.error = END_OF_STRING;
                    return;
                }
                self.error = INVALID_CHARACTER;
            }
            self.pos += 1;
        }
    }
}

/// `tokenize(true, line, state)`, as `TokenizationSupportAdapter` hands it on: the first token starts at 0.
pub(crate) fn tokenize(line: &[u16], state: &JsonState) -> (Vec<Token>, JsonState) {
    // A string or comment that the line before left open is opened again.
    let prefix: &[u16] = match state.scan_error {
        Some(END_OF_STRING) => &[34],
        Some(END_OF_COMMENT) => &[47, 42],
        _ => &[],
    };
    let mut text = prefix.to_vec();
    text.extend_from_slice(line);
    let mut scanner = Scanner {
        text: &text,
        pos: 0,
        error: NO_ERROR,
    };
    let mut end = state.clone();
    let mut tokens: Vec<Token> = Vec::new();
    loop {
        let start = scanner.pos;
        let Some(kind) = scanner.scan() else { break };
        let push = |end: &mut JsonState, array: bool| {
            end.parents = Some(Rc::new(Parents {
                parent: end.parents.take(),
                array,
            }));
        };
        let pop = |end: &mut JsonState| {
            end.parents = end.parents.take().and_then(|p| p.parent.clone());
        };
        let token_type = match kind {
            Kind::OpenBrace => {
                push(&mut end, false);
                "delimiter.bracket.json"
            }
            Kind::CloseBrace => {
                pop(&mut end);
                "delimiter.bracket.json"
            }
            Kind::OpenBracket => {
                push(&mut end, true);
                "delimiter.array.json"
            }
            Kind::CloseBracket => {
                pop(&mut end);
                "delimiter.array.json"
            }
            Kind::Colon => "delimiter.colon.json",
            Kind::Comma => "delimiter.comma.json",
            Kind::Keyword => "keyword.json",
            Kind::Number => "number.json",
            Kind::String => {
                if end.last_was_colon || end.parents.as_ref().is_some_and(|p| p.array) {
                    "string.value.json"
                } else {
                    "string.key.json"
                }
            }
            Kind::LineComment => "comment.line.json",
            Kind::BlockComment => "comment.block.json",
            Kind::Other => "",
        };
        match kind {
            Kind::Colon => end.last_was_colon = true,
            Kind::LineComment | Kind::BlockComment | Kind::Other => {}
            _ => end.last_was_colon = false,
        }
        end.scan_error = Some(scanner.error);
        tokens.push(Token {
            offset: start.saturating_sub(prefix.len()),
            token_type: token_type.to_string(),
            language: "json".to_string(),
            metadata: None,
        });
    }
    (tokens, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[&str]) -> Vec<Vec<(usize, String)>> {
        let mut state = JsonState::default();
        lines
            .iter()
            .map(|l| {
                let units: Vec<u16> = l.encode_utf16().collect();
                let (tokens, end) = tokenize(&units, &state);
                state = end;
                tokens
                    .into_iter()
                    .map(|t| (t.offset, t.token_type))
                    .collect()
            })
            .collect()
    }

    fn row(items: &[(usize, &str)]) -> Vec<(usize, String)> {
        items.iter().map(|(o, t)| (*o, t.to_string())).collect()
    }

    #[test]
    fn keys_and_values() {
        assert_eq!(
            run(&["{\"a\": [\"b\", -1]}"])[0],
            row(&[
                (0, "delimiter.bracket.json"),
                (1, "string.key.json"),
                (4, "delimiter.colon.json"),
                (5, ""),
                (6, "delimiter.array.json"),
                (7, "string.value.json"),
                (10, "delimiter.comma.json"),
                (11, ""),
                (12, "number.json"),
                (14, "delimiter.array.json"),
                (15, "delimiter.bracket.json"),
            ])
        );
    }

    #[test]
    fn a_comment_continues_on_the_next_line() {
        assert_eq!(
            run(&["/* a", "b */ null"]),
            vec![
                row(&[(0, "comment.block.json")]),
                row(&[(0, "comment.block.json"), (4, ""), (5, "keyword.json")]),
            ]
        );
    }

    #[test]
    fn stacks_of_different_depth_are_equal_when_one_ends() {
        let deep = tokenize(&[91, 91], &JsonState::default()).1;
        let shallow = tokenize(&[91], &JsonState::default()).1;
        assert!(deep.equals(&shallow));
        assert!(!deep.equals(&JsonState::default()));
    }
}
