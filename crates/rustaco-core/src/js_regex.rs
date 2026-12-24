//! A JavaScript `RegExp` engine over UTF-16 code units, following ECMA-262 section 22.2 (the pattern grammar,
//! the Annex B additions for non-unicode patterns, and the backtracking semantics). Monaco's language rules are
//! JavaScript regular expressions, so the port needs their exact match results, not those of another engine.
//!
//! Supported: alternation, capturing, non-capturing and named groups, greedy and lazy quantifiers, character
//! classes, the escapes `\d \D \w \W \s \S \b \B`, control, hex, unicode and identity escapes, back references
//! (numbered and named), lookahead and lookbehind (matched backwards, as the spec does), the flags `i`, `m`,
//! `s` and `u`. `g`, `y` and `d` only change how a caller iterates, and `exec` here is the search from a start
//! index.
//!
//! Known limit: case-insensitive matching in unicode mode uses Rust's `char` case mapping, which is not the
//! spec's simple case folding table for every character. Non-unicode case-insensitive matching follows the spec's
//! `Canonicalize`, which uses the same mapping.

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
}

impl Flags {
    /// Parses a flag string such as `"gim"`. Unknown or repeated flags are an error, as in `RegExp`.
    pub fn parse(s: &str) -> Result<Flags, RegexError> {
        let mut f = Flags::default();
        let mut seen = [false; 128];
        for c in s.chars() {
            if !c.is_ascii() || seen[c as usize] {
                return Err(RegexError::new("invalid flags"));
            }
            seen[c as usize] = true;
            match c {
                'i' => f.ignore_case = true,
                'm' => f.multiline = true,
                's' => f.dot_all = true,
                'u' | 'v' => f.unicode = true,
                'g' | 'y' | 'd' => {}
                _ => return Err(RegexError::new("invalid flags")),
            }
        }
        Ok(f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexError(pub String);

impl RegexError {
    fn new(msg: &str) -> Self {
        RegexError(msg.to_string())
    }
}

impl fmt::Display for RegexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SyntaxError: {}", self.0)
    }
}

/// A character set item: a single code point, or an inclusive range.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ClassItem {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    /// `\p{...}` (true) or `\P{...}` (false): membership in a table of code point ranges.
    Property(&'static [(u32, u32)], bool),
}

/// The table of a `\p{name}` property: a binary property, or a general category by its name or with the
/// `General_Category=` or `gc=` prefix. Scripts and other properties are not supported.
fn property_table(name: &str) -> Option<&'static [(u32, u32)]> {
    use crate::unicode_props::{GENERAL_CATEGORY_NAMES, PROPERTIES};
    let (gc_only, bare) = match name
        .strip_prefix("General_Category=")
        .or_else(|| name.strip_prefix("gc="))
    {
        Some(v) => (true, v),
        None => (false, name),
    };
    if gc_only && !GENERAL_CATEGORY_NAMES.contains(&bare) {
        return None;
    }
    PROPERTIES.iter().find(|(n, _)| *n == bare).map(|(_, t)| *t)
}

/// Whether a code point is in a sorted table of inclusive ranges.
fn in_table(table: &[(u32, u32)], c: u32) -> bool {
    table
        .binary_search_by(|&(lo, hi)| {
            if hi < c {
                std::cmp::Ordering::Less
            } else if lo > c {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Empty,
    Char(u32),
    Dot,
    Class {
        items: Vec<ClassItem>,
        negated: bool,
    },
    LineStart,
    LineEnd,
    WordBoundary(bool),
    Group {
        index: Option<usize>,
        node: Box<Node>,
    },
    Look {
        ahead: bool,
        negated: bool,
        node: Box<Node>,
    },
    BackRef(usize),
    NamedBackRef(String),
    Alt(Vec<Node>),
    Concat(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        first_group: usize,
        last_group: usize,
    },
}

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Regex {
    root: Node,
    flags: Flags,
    group_count: usize,
    group_names: Vec<(String, usize)>,
}

/// One match: the whole match and each capture group, as code-unit ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    /// Index 0 is group 1. `None` is an unmatched group.
    pub groups: Vec<Option<(usize, usize)>>,
}

// ---------------------------------------------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------------------------------------------

struct Parser {
    src: Vec<u32>,
    pos: usize,
    flags: Flags,
    group_count: usize,
    group_names: Vec<(String, usize)>,
    /// Total capture groups in the pattern, counted before parsing, for the `\N` decision.
    total_groups: usize,
    has_named: bool,
}

fn is_syntax_char(c: u32) -> bool {
    matches!(
        char::from_u32(c),
        Some(
            '^' | '$'
                | '\\'
                | '.'
                | '*'
                | '+'
                | '?'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '|'
                | '/'
        )
    )
}

impl Parser {
    fn peek(&self) -> Option<u32> {
        self.src.get(self.pos).copied()
    }
    fn peek_is(&self, c: char) -> bool {
        self.peek() == Some(c as u32)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek_is(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn err<T>(&self, msg: &str) -> Result<T, RegexError> {
        Err(RegexError::new(msg))
    }

    fn parse_disjunction(&mut self) -> Result<Node, RegexError> {
        let mut alts = vec![self.parse_alternative()?];
        while self.eat('|') {
            alts.push(self.parse_alternative()?);
        }
        Ok(if alts.len() == 1 {
            alts.pop().unwrap()
        } else {
            Node::Alt(alts)
        })
    }

    fn parse_alternative(&mut self) -> Result<Node, RegexError> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' as u32 || c == ')' as u32 {
                break;
            }
            items.push(self.parse_term()?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Concat(items),
        })
    }

    fn parse_term(&mut self) -> Result<Node, RegexError> {
        let groups_before = self.group_count;
        let c = self.peek().unwrap();
        // Assertions. In Annex B, a lookahead may be quantified; a lookbehind may not.
        if c == '^' as u32 {
            self.pos += 1;
            return Ok(Node::LineStart);
        }
        if c == '$' as u32 {
            self.pos += 1;
            return Ok(Node::LineEnd);
        }
        if c == '\\' as u32
            && matches!(
                self.src.get(self.pos + 1).copied().and_then(char::from_u32),
                Some('b' | 'B')
            )
        {
            let positive = self.src[self.pos + 1] == 'b' as u32;
            self.pos += 2;
            return Ok(Node::WordBoundary(positive));
        }
        if c == '(' as u32 && self.src.get(self.pos + 1) == Some(&('?' as u32)) {
            let kind = self.src.get(self.pos + 2).copied();
            let look = match kind.and_then(char::from_u32) {
                Some('=') => Some((true, false, 3)),
                Some('!') => Some((true, true, 3)),
                Some('<') => match self.src.get(self.pos + 3).copied().and_then(char::from_u32) {
                    Some('=') => Some((false, false, 4)),
                    Some('!') => Some((false, true, 4)),
                    _ => None,
                },
                _ => None,
            };
            if let Some((ahead, negated, skip)) = look {
                self.pos += skip;
                let node = self.parse_disjunction()?;
                if !self.eat(')') {
                    return self.err("unterminated group");
                }
                let look = Node::Look {
                    ahead,
                    negated,
                    node: Box::new(node),
                };
                // Annex B: a lookahead (not in unicode mode) can be quantified.
                if ahead && !self.flags.unicode {
                    return self.parse_quantifier(look, groups_before);
                }
                return Ok(look);
            }
        }
        let atom = self.parse_atom()?;
        self.parse_quantifier(atom, groups_before)
    }

    fn parse_quantifier(&mut self, atom: Node, groups_before: usize) -> Result<Node, RegexError> {
        let (min, max) = match self.peek().and_then(char::from_u32) {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.try_braces()? {
                Some((min, max)) => (min, max),
                None => {
                    if self.flags.unicode {
                        return self.err("lone quantifier brackets");
                    }
                    return Ok(atom);
                }
            },
            _ => return Ok(atom),
        };
        if let Some(mx) = max {
            if mx < min {
                return self.err("numbers out of order in {} quantifier");
            }
        }
        let greedy = !self.eat('?');
        if matches!(
            atom,
            Node::LineStart | Node::LineEnd | Node::WordBoundary(_)
        ) {
            return self.err("nothing to repeat");
        }
        if let Node::Look { ahead: false, .. } = atom {
            return self.err("invalid quantifier on lookbehind");
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
            first_group: groups_before + 1,
            last_group: self.group_count,
        })
    }

    /// `{n}`, `{n,}` or `{n,m}` at the current position. `None` (and no consumption) when it is not a quantifier.
    fn try_braces(&mut self) -> Result<Option<(usize, Option<usize>)>, RegexError> {
        let save = self.pos;
        self.pos += 1;
        let min = self.read_number();
        let Some(min) = min else {
            self.pos = save;
            return Ok(None);
        };
        let max = if self.eat(',') {
            if self.peek_is('}') {
                None
            } else {
                match self.read_number() {
                    Some(m) => Some(m),
                    None => {
                        self.pos = save;
                        return Ok(None);
                    }
                }
            }
        } else {
            Some(min)
        };
        if !self.eat('}') {
            self.pos = save;
            return Ok(None);
        }
        Ok(Some((min, max)))
    }

    fn read_number(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut n: usize = 0;
        while let Some(c) = self.peek() {
            if (b'0' as u32..=b'9' as u32).contains(&c) {
                n = n
                    .saturating_mul(10)
                    .saturating_add((c - b'0' as u32) as usize);
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            None
        } else {
            Some(n)
        }
    }

    fn parse_atom(&mut self) -> Result<Node, RegexError> {
        let c = self.peek().unwrap();
        let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        match ch {
            '.' => {
                self.pos += 1;
                Ok(Node::Dot)
            }
            '(' => {
                self.pos += 1;
                let index = if self.peek_is('?') {
                    self.pos += 1;
                    if self.eat(':') {
                        None
                    } else if self.eat('<') {
                        let name = self.read_group_name()?;
                        self.group_count += 1;
                        let idx = self.group_count;
                        if self.group_names.iter().any(|(n, _)| *n == name) {
                            return self.err("duplicate capture group name");
                        }
                        self.group_names.push((name, idx));
                        Some(idx)
                    } else {
                        return self.err("invalid group");
                    }
                } else {
                    self.group_count += 1;
                    Some(self.group_count)
                };
                let node = self.parse_disjunction()?;
                if !self.eat(')') {
                    return self.err("unterminated group");
                }
                Ok(Node::Group {
                    index,
                    node: Box::new(node),
                })
            }
            ')' => self.err("unmatched )"),
            '[' => {
                self.pos += 1;
                self.parse_class()
            }
            '*' | '+' | '?' => self.err("nothing to repeat"),
            '{' => {
                if self.flags.unicode {
                    return self.err("lone quantifier brackets");
                }
                // Annex B: a '{' that does not start a quantifier is a literal.
                if self.try_braces()?.is_some() {
                    return self.err("nothing to repeat");
                }
                self.pos += 1;
                Ok(Node::Char(c))
            }
            '}' | ']' => {
                if self.flags.unicode {
                    return self.err("lone bracket");
                }
                self.pos += 1;
                Ok(Node::Char(c))
            }
            '\\' => {
                self.pos += 1;
                self.parse_atom_escape()
            }
            _ => {
                self.pos += 1;
                Ok(Node::Char(c))
            }
        }
    }

    fn read_group_name(&mut self) -> Result<String, RegexError> {
        let mut name = String::new();
        loop {
            match self.peek() {
                Some(c) if c == '>' as u32 => {
                    self.pos += 1;
                    break;
                }
                Some(c) => {
                    let ch = char::from_u32(c).unwrap_or('\u{fffd}');
                    if !(ch.is_alphanumeric() || ch == '_' || ch == '$') {
                        return self.err("invalid capture group name");
                    }
                    name.push(ch);
                    self.pos += 1;
                }
                None => return self.err("invalid capture group name"),
            }
        }
        if name.is_empty() || name.chars().next().unwrap().is_ascii_digit() {
            return self.err("invalid capture group name");
        }
        Ok(name)
    }

    fn parse_atom_escape(&mut self) -> Result<Node, RegexError> {
        let Some(c) = self.peek() else {
            return self.err("\\ at end of pattern");
        };
        let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        // Annex B: \0 followed by a digit is a legacy octal escape.
        if ch == '0'
            && !self.flags.unicode
            && self
                .src
                .get(self.pos + 1)
                .map(|&d| (b'0' as u32..=b'9' as u32).contains(&d))
                .unwrap_or(false)
        {
            return Ok(Node::Char(self.parse_legacy_octal()));
        }
        // Back references: \1 .. \N where N is a group that exists, and \k<name>.
        if ch.is_ascii_digit() && ch != '0' {
            let save = self.pos;
            let n = self.read_number().unwrap();
            if n <= self.total_groups {
                return Ok(Node::BackRef(n));
            }
            if self.flags.unicode {
                return self.err("invalid escape");
            }
            self.pos = save;
            // Annex B: an octal escape, or the identity for 8 and 9.
            return Ok(Node::Char(self.parse_legacy_octal()));
        }
        if ch == 'k' {
            if self.has_named || self.flags.unicode {
                self.pos += 1;
                if !self.eat('<') {
                    return self.err("invalid named reference");
                }
                let name = self.read_group_name()?;
                return Ok(Node::NamedBackRef(name));
            }
            self.pos += 1;
            return Ok(Node::Char(c));
        }
        if let Some(item) = self.try_class_escape()? {
            return Ok(Node::Class {
                items: vec![item],
                negated: false,
            });
        }
        Ok(Node::Char(self.parse_character_escape(false)?))
    }

    /// `\d \D \s \S \w \W` as a class item, or `None` when the escape is not one of these.
    fn try_class_escape(&mut self) -> Result<Option<ClassItem>, RegexError> {
        let Some(c) = self.peek().and_then(char::from_u32) else {
            return Ok(None);
        };
        if (c == 'p' || c == 'P') && self.flags.unicode {
            self.pos += 1;
            if self.peek() != Some('{' as u32) {
                return Err(RegexError("Invalid property name".to_string()));
            }
            let start = self.pos + 1;
            let mut end = start;
            while self.src.get(end).is_some_and(|&ch| ch != '}' as u32) {
                end += 1;
            }
            if self.src.get(end).is_none() {
                return Err(RegexError("Invalid property name".to_string()));
            }
            let name: String = self.src[start..end]
                .iter()
                .filter_map(|&ch| char::from_u32(ch))
                .collect();
            self.pos = end + 1;
            let Some(table) = property_table(&name) else {
                return Err(RegexError("Invalid property name".to_string()));
            };
            return Ok(Some(ClassItem::Property(table, c == 'p')));
        }
        let item = match c {
            'd' => ClassItem::Digit(true),
            'D' => ClassItem::Digit(false),
            'w' => ClassItem::Word(true),
            'W' => ClassItem::Word(false),
            's' => ClassItem::Space(true),
            'S' => ClassItem::Space(false),
            _ => return Ok(None),
        };
        self.pos += 1;
        Ok(Some(item))
    }

    /// The code point of a character escape, after the backslash. `in_class` allows `\b` as backspace and
    /// the Annex B `\-` in unicode classes.
    fn parse_character_escape(&mut self, in_class: bool) -> Result<u32, RegexError> {
        let c = self.peek().unwrap();
        let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        self.pos += 1;
        Ok(match ch {
            't' => 9,
            'n' => 10,
            'v' => 11,
            'f' => 12,
            'r' => 13,
            'b' if in_class => 8,
            '0' if !self
                .peek()
                .map(|d| (b'0' as u32..=b'9' as u32).contains(&d))
                .unwrap_or(false) =>
            {
                0
            }
            'c' => match self.peek().and_then(char::from_u32) {
                Some(l) if l.is_ascii_alphabetic() => {
                    self.pos += 1;
                    (l as u32) % 32
                }
                _ => {
                    if self.flags.unicode {
                        return self.err("invalid unicode escape");
                    }
                    // Annex B: a backslash that is not followed by a control letter is a literal backslash, and
                    // the 'c' is read again as a character.
                    self.pos -= 1;
                    '\\' as u32
                }
            },
            'x' => {
                let hi = self.hex(2);
                match hi {
                    Some(v) => v,
                    None => {
                        if self.flags.unicode {
                            return self.err("invalid escape");
                        }
                        'x' as u32
                    }
                }
            }
            'u' => {
                if self.flags.unicode && self.peek_is('{') {
                    self.pos += 1;
                    let mut v: u32 = 0;
                    let mut any = false;
                    while let Some(d) = self
                        .peek()
                        .and_then(char::from_u32)
                        .and_then(|c| c.to_digit(16))
                    {
                        v = v.saturating_mul(16).saturating_add(d);
                        any = true;
                        self.pos += 1;
                    }
                    if !any || !self.eat('}') || v > 0x10ffff {
                        return self.err("invalid unicode escape");
                    }
                    v
                } else {
                    match self.hex(4) {
                        Some(v) => {
                            // A surrogate pair written as two escapes is one code point in unicode mode.
                            if self.flags.unicode
                                && (0xd800..0xdc00).contains(&v)
                                && self.peek_is('\\')
                                && self.src.get(self.pos + 1) == Some(&('u' as u32))
                            {
                                let save = self.pos;
                                self.pos += 2;
                                match self.hex(4) {
                                    Some(lo) if (0xdc00..0xe000).contains(&lo) => {
                                        return Ok(0x10000 + ((v - 0xd800) << 10) + (lo - 0xdc00));
                                    }
                                    _ => self.pos = save,
                                }
                            }
                            v
                        }
                        None => {
                            if self.flags.unicode {
                                return self.err("invalid unicode escape");
                            }
                            'u' as u32
                        }
                    }
                }
            }
            _ => {
                if self.flags.unicode {
                    // Unicode mode allows only syntax characters and '/' as identity escapes, plus '-' in classes.
                    if is_syntax_char(c) || (in_class && ch == '-') {
                        return Ok(c);
                    }
                    return self.err("invalid escape");
                }
                c
            }
        })
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..n {
            let d = self
                .src
                .get(self.pos + i)
                .and_then(|&c| char::from_u32(c))
                .and_then(|c| c.to_digit(16))?;
            v = v * 16 + d;
        }
        self.pos += n;
        Some(v)
    }

    /// Annex B legacy octal escape at the current position, which starts with a digit 1-9 (or 0 followed by a
    /// digit). Reads up to three octal digits with a value up to 0o377.
    fn parse_legacy_octal(&mut self) -> u32 {
        let first = self.src[self.pos];
        if !(b'0' as u32..=b'7' as u32).contains(&first) {
            // \8 or \9 is the identity escape.
            self.pos += 1;
            return first;
        }
        let mut v = 0u32;
        let mut count = 0;
        while count < 3 {
            match self.peek() {
                Some(d) if (b'0' as u32..=b'7' as u32).contains(&d) => {
                    let next = v * 8 + (d - b'0' as u32);
                    if next > 0o377 {
                        break;
                    }
                    v = next;
                    self.pos += 1;
                    count += 1;
                }
                _ => break,
            }
        }
        v
    }

    fn parse_class(&mut self) -> Result<Node, RegexError> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return self.err("unterminated character class");
            };
            if c == ']' as u32 {
                self.pos += 1;
                break;
            }
            let first = self.class_atom()?;
            // A range: atom '-' atom, unless either side is a class escape (then '-' is literal, Annex B).
            if self.peek_is('-')
                && self.src.get(self.pos + 1).copied() != Some(']' as u32)
                && self.pos + 1 < self.src.len()
            {
                let save = self.pos;
                self.pos += 1;
                let second = self.class_atom()?;
                match (&first, &second) {
                    (ClassItem::Range(a, _), ClassItem::Range(b, _)) => {
                        if a > b {
                            return self.err("range out of order in character class");
                        }
                        items.push(ClassItem::Range(*a, *b));
                    }
                    _ => {
                        if self.flags.unicode {
                            return self.err("invalid character class range");
                        }
                        let _ = save;
                        items.push(first);
                        items.push(ClassItem::Range('-' as u32, '-' as u32));
                        items.push(second);
                    }
                }
            } else {
                items.push(first);
            }
        }
        Ok(Node::Class { items, negated })
    }

    /// One class atom: a code point (as a one-point range) or a class escape.
    fn class_atom(&mut self) -> Result<ClassItem, RegexError> {
        let c = self.peek().unwrap();
        if c != '\\' as u32 {
            self.pos += 1;
            return Ok(ClassItem::Range(c, c));
        }
        self.pos += 1;
        let Some(next) = self.peek() else {
            return self.err("\\ at end of pattern");
        };
        if let Some(item) = self.try_class_escape()? {
            return Ok(item);
        }
        let ch = char::from_u32(next).unwrap_or('\u{fffd}');
        if ch.is_ascii_digit()
            && !self.flags.unicode
            && (ch == '0' || ch == '8' || ch == '9' || ch < '8')
        {
            let v = self.parse_legacy_octal();
            return Ok(ClassItem::Range(v, v));
        }
        let v = self.parse_character_escape(true)?;
        Ok(ClassItem::Range(v, v))
    }
}

/// Counts the capturing groups of a pattern, and whether it has named groups, for the `\N` and `\k` decisions.
fn scan_groups(src: &[u32]) -> (usize, bool) {
    let mut count = 0;
    let mut named = false;
    let mut in_class = false;
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if c == '\\' as u32 {
            i += 2;
            continue;
        }
        if in_class {
            if c == ']' as u32 {
                in_class = false;
            }
        } else if c == '[' as u32 {
            in_class = true;
        } else if c == '(' as u32 {
            if src.get(i + 1) != Some(&('?' as u32)) {
                count += 1;
            } else if src.get(i + 2) == Some(&('<' as u32))
                && !matches!(
                    src.get(i + 3).and_then(|&c| char::from_u32(c)),
                    Some('=' | '!')
                )
            {
                count += 1;
                named = true;
            }
        }
        i += 1;
    }
    (count, named)
}

impl Regex {
    /// Compiles `pattern` with the given flags string, as `new RegExp(pattern, flags)` does.
    pub fn new(pattern: &[u16], flags: &str) -> Result<Regex, RegexError> {
        let flags = Flags::parse(flags)?;
        let src = decode(pattern, flags.unicode);
        let (total_groups, has_named) = scan_groups(&src);
        let mut p = Parser {
            src,
            pos: 0,
            flags,
            group_count: 0,
            group_names: Vec::new(),
            total_groups,
            has_named,
        };
        let root = p.parse_disjunction()?;
        if p.pos < p.src.len() {
            return p.err("unmatched )");
        }
        // Resolve named back references to numbers, and reject the unknown ones.
        let names = p.group_names.clone();
        let root = resolve_names(root, &names)?;
        Ok(Regex {
            root,
            flags,
            group_count: p.group_count,
            group_names: names,
        })
    }

    pub fn group_count(&self) -> usize {
        self.group_count
    }

    pub fn group_names(&self) -> &[(String, usize)] {
        &self.group_names
    }

    /// `RegExp.prototype.exec` with the search starting at `start`: the first match at or after `start`.
    pub fn exec(&self, input: &[u16], start: usize) -> Option<Match> {
        let m = Matcher { re: self, input };
        // In unicode mode the input is a list of code points, so an index inside a surrogate pair starts at the
        // pair's lead surrogate.
        let mut pos = start;
        if self.flags.unicode
            && pos > 0
            && pos < input.len()
            && is_trail(input[pos])
            && is_lead(input[pos - 1])
        {
            pos -= 1;
        }
        while pos <= input.len() {
            // In unicode mode the search steps over whole code points.
            if let Some(mt) = m.match_at(pos) {
                return Some(mt);
            }
            if pos == input.len() {
                break;
            }
            pos += if self.flags.unicode
                && is_lead(input[pos])
                && pos + 1 < input.len()
                && is_trail(input[pos + 1])
            {
                2
            } else {
                1
            };
        }
        None
    }

    /// Whether the pattern matches anywhere in the input from `start`.
    pub fn test(&self, input: &[u16], start: usize) -> bool {
        self.exec(input, start).is_some()
    }
}

fn is_lead(u: u16) -> bool {
    (0xd800..0xdc00).contains(&u)
}
fn is_trail(u: u16) -> bool {
    (0xdc00..0xe000).contains(&u)
}

/// The pattern as code points: pairs of surrogates are one point in unicode mode, and code units otherwise.
fn decode(pattern: &[u16], unicode: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(pattern.len());
    let mut i = 0;
    while i < pattern.len() {
        let u = pattern[i];
        if unicode && is_lead(u) && i + 1 < pattern.len() && is_trail(pattern[i + 1]) {
            out.push(0x10000 + (((u as u32) - 0xd800) << 10) + (pattern[i + 1] as u32 - 0xdc00));
            i += 2;
        } else {
            out.push(u as u32);
            i += 1;
        }
    }
    out
}

fn resolve_names(node: Node, names: &[(String, usize)]) -> Result<Node, RegexError> {
    Ok(match node {
        Node::NamedBackRef(name) => match names.iter().find(|(n, _)| *n == name) {
            Some((_, idx)) => Node::BackRef(*idx),
            None => return Err(RegexError::new("invalid named capture referenced")),
        },
        Node::Group { index, node } => Node::Group {
            index,
            node: Box::new(resolve_names(*node, names)?),
        },
        Node::Look {
            ahead,
            negated,
            node,
        } => Node::Look {
            ahead,
            negated,
            node: Box::new(resolve_names(*node, names)?),
        },
        Node::Alt(v) => Node::Alt(
            v.into_iter()
                .map(|n| resolve_names(n, names))
                .collect::<Result<_, _>>()?,
        ),
        Node::Concat(v) => Node::Concat(
            v.into_iter()
                .map(|n| resolve_names(n, names))
                .collect::<Result<_, _>>()?,
        ),
        Node::Repeat {
            node,
            min,
            max,
            greedy,
            first_group,
            last_group,
        } => Node::Repeat {
            node: Box::new(resolve_names(*node, names)?),
            min,
            max,
            greedy,
            first_group,
            last_group,
        },
        other => other,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Matcher
// ---------------------------------------------------------------------------------------------------------------

type Caps = Vec<Option<(usize, usize)>>;

struct Matcher<'a> {
    re: &'a Regex,
    input: &'a [u16],
}

/// The read state of a backtracking step: the captures set so far.
struct State {
    caps: Caps,
}

impl<'a> Matcher<'a> {
    fn match_at(&self, start: usize) -> Option<Match> {
        let mut st = State {
            caps: vec![None; self.re.group_count + 1],
        };
        let mut end_pos = None;
        let ok = self.m(&self.re.root, start, true, &mut st, &mut |p, _st| {
            end_pos = Some(p);
            true
        });
        if !ok {
            return None;
        }
        let end = end_pos.unwrap();
        let (s, e) = (start.min(end), start.max(end));
        Some(Match {
            start: s,
            end: e,
            groups: st.caps[1..].to_vec(),
        })
    }

    /// The code point at `pos` (going forward), with its length, in the active mode. In backward matching, the
    /// code point ending at `pos`.
    fn read_fwd(&self, pos: usize) -> Option<(u32, usize)> {
        if pos >= self.input.len() {
            return None;
        }
        let u = self.input[pos];
        if self.re.flags.unicode
            && is_lead(u)
            && pos + 1 < self.input.len()
            && is_trail(self.input[pos + 1])
        {
            let cp =
                0x10000 + (((u as u32) - 0xd800) << 10) + (self.input[pos + 1] as u32 - 0xdc00);
            return Some((cp, 2));
        }
        Some((u as u32, 1))
    }

    fn read_bwd(&self, pos: usize) -> Option<(u32, usize)> {
        if pos == 0 {
            return None;
        }
        let u = self.input[pos - 1];
        if self.re.flags.unicode && is_trail(u) && pos >= 2 && is_lead(self.input[pos - 2]) {
            let cp =
                0x10000 + (((self.input[pos - 2] as u32) - 0xd800) << 10) + (u as u32 - 0xdc00);
            return Some((cp, 2));
        }
        Some((u as u32, 1))
    }

    /// Matches `node` at `pos`, in the forward direction if `fwd`, then calls `k` with the end position. Returns
    /// whether the whole continuation succeeded. Captures are restored when it fails.
    fn m(
        &self,
        node: &Node,
        pos: usize,
        fwd: bool,
        st: &mut State,
        k: &mut dyn FnMut(usize, &mut State) -> bool,
    ) -> bool {
        match node {
            Node::Empty => k(pos, st),
            Node::Char(c) => {
                let got = if fwd {
                    self.read_fwd(pos)
                } else {
                    self.read_bwd(pos)
                };
                match got {
                    Some((cp, len)) if self.eq_char(cp, *c) => {
                        let next = if fwd { pos + len } else { pos - len };
                        k(next, st)
                    }
                    _ => false,
                }
            }
            Node::Dot => {
                let got = if fwd {
                    self.read_fwd(pos)
                } else {
                    self.read_bwd(pos)
                };
                match got {
                    Some((cp, len)) if self.re.flags.dot_all || !is_line_terminator(cp) => {
                        let next = if fwd { pos + len } else { pos - len };
                        k(next, st)
                    }
                    _ => false,
                }
            }
            Node::Class { items, negated } => {
                let got = if fwd {
                    self.read_fwd(pos)
                } else {
                    self.read_bwd(pos)
                };
                match got {
                    Some((cp, len)) if self.class_matches(items, *negated, cp) => {
                        let next = if fwd { pos + len } else { pos - len };
                        k(next, st)
                    }
                    _ => false,
                }
            }
            Node::LineStart => {
                let ok = pos == 0
                    || (self.re.flags.multiline && is_line_terminator(self.input[pos - 1] as u32));
                ok && k(pos, st)
            }
            Node::LineEnd => {
                let ok = pos == self.input.len()
                    || (self.re.flags.multiline && is_line_terminator(self.input[pos] as u32));
                ok && k(pos, st)
            }
            Node::WordBoundary(positive) => {
                let a = pos > 0 && is_word(self.input[pos - 1] as u32, self.re.flags);
                let b = pos < self.input.len() && is_word(self.input[pos] as u32, self.re.flags);
                let boundary = a != b;
                (boundary == *positive) && k(pos, st)
            }
            Node::Group { index, node } => match index {
                None => self.m(node, pos, fwd, st, k),
                Some(idx) => {
                    let idx = *idx;
                    self.m(node, pos, fwd, st, &mut |p, st2| {
                        let saved = st2.caps[idx];
                        st2.caps[idx] = Some(if fwd { (pos, p) } else { (p, pos) });
                        if k(p, st2) {
                            return true;
                        }
                        st2.caps[idx] = saved;
                        false
                    })
                }
            },
            Node::Look {
                ahead,
                negated,
                node,
            } => {
                // A lookaround is atomic: it succeeds with the captures of its first match.
                let saved = st.caps.clone();
                let matched = self.m(node, pos, *ahead, st, &mut |_p, _st| true);
                if *negated {
                    st.caps = saved;
                    if matched {
                        return false;
                    }
                    k(pos, st)
                } else {
                    if !matched {
                        st.caps = saved;
                        return false;
                    }
                    if k(pos, st) {
                        return true;
                    }
                    st.caps = saved;
                    false
                }
            }
            Node::BackRef(n) => {
                let Some((s, e)) = st.caps[*n] else {
                    return k(pos, st);
                };
                let len = e - s;
                let ok = if fwd {
                    pos + len <= self.input.len() && self.same(s, pos, len)
                } else {
                    pos >= len && self.same(s, pos - len, len)
                };
                if !ok {
                    return false;
                }
                let next = if fwd { pos + len } else { pos - len };
                k(next, st)
            }
            Node::NamedBackRef(_) => false,
            Node::Alt(alts) => {
                for a in alts {
                    if self.m(a, pos, fwd, st, k) {
                        return true;
                    }
                }
                false
            }
            Node::Concat(items) => {
                let order: Vec<&Node> = if fwd {
                    items.iter().collect()
                } else {
                    items.iter().rev().collect()
                };
                self.concat(&order, 0, pos, fwd, st, k)
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
                first_group,
                last_group,
            } => self.repeat(
                node,
                *min,
                *max,
                *greedy,
                *first_group,
                *last_group,
                pos,
                fwd,
                st,
                k,
            ),
        }
    }

    fn concat(
        &self,
        items: &[&Node],
        i: usize,
        pos: usize,
        fwd: bool,
        st: &mut State,
        k: &mut dyn FnMut(usize, &mut State) -> bool,
    ) -> bool {
        if i == items.len() {
            return k(pos, st);
        }
        self.m(items[i], pos, fwd, st, &mut |p, st2| {
            self.concat(items, i + 1, p, fwd, st2, k)
        })
    }

    /// The spec's RepeatMatcher: each iteration clears the captures of the atom, an iteration may not match
    /// empty once the minimum is met, and greedy or lazy choice follows the flag.
    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        node: &Node,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        first_group: usize,
        last_group: usize,
        pos: usize,
        fwd: bool,
        st: &mut State,
        k: &mut dyn FnMut(usize, &mut State) -> bool,
    ) -> bool {
        if max == Some(0) {
            return k(pos, st);
        }
        let next_min = min.saturating_sub(1);
        let next_max = max.map(|m| m - 1);
        // One more iteration: clear the atom's captures, match it, then recurse.
        let try_iter = |st: &mut State, k: &mut dyn FnMut(usize, &mut State) -> bool| -> bool {
            let saved: Vec<Option<(usize, usize)>> = st.caps[first_group..last_group + 1].to_vec();
            for c in st.caps[first_group..last_group + 1].iter_mut() {
                *c = None;
            }
            let ok = self.m(node, pos, fwd, st, &mut |p, st2| {
                if min == 0 && p == pos {
                    return false;
                }
                self.repeat(
                    node,
                    next_min,
                    next_max,
                    greedy,
                    first_group,
                    last_group,
                    p,
                    fwd,
                    st2,
                    k,
                )
            });
            if !ok {
                st.caps[first_group..last_group + 1].copy_from_slice(&saved);
            }
            ok
        };
        if min > 0 {
            return try_iter(st, k);
        }
        if greedy {
            if try_iter(st, k) {
                return true;
            }
            k(pos, st)
        } else {
            if k(pos, st) {
                return true;
            }
            try_iter(st, k)
        }
    }

    fn same(&self, a: usize, b: usize, len: usize) -> bool {
        if self.re.flags.ignore_case {
            (0..len).all(|i| {
                canonicalize(self.input[a + i] as u32, self.re.flags)
                    == canonicalize(self.input[b + i] as u32, self.re.flags)
            })
        } else {
            self.input[a..a + len] == self.input[b..b + len]
        }
    }

    fn eq_char(&self, a: u32, b: u32) -> bool {
        if a == b {
            return true;
        }
        self.re.flags.ignore_case
            && canonicalize(a, self.re.flags) == canonicalize(b, self.re.flags)
    }

    fn class_matches(&self, items: &[ClassItem], negated: bool, cp: u32) -> bool {
        let flags = self.re.flags;
        let hit = |c: u32| {
            items.iter().any(|item| match item {
                ClassItem::Range(lo, hi) => *lo <= c && c <= *hi,
                ClassItem::Digit(pos) => is_digit(c) == *pos,
                ClassItem::Word(pos) => is_word(c, flags) == *pos,
                ClassItem::Space(pos) => is_space(c) == *pos,
                ClassItem::Property(table, pos) => in_table(table, c) == *pos,
            })
        };
        let mut found = hit(cp);
        if !found && flags.ignore_case {
            // Case-insensitive classes match the canonical forms of the input against the canonical forms of the
            // members, which the spec states as: some member c with canonicalize(c) == canonicalize(cp).
            let canon = canonicalize(cp, flags);
            found = items.iter().any(|item| match item {
                ClassItem::Range(lo, hi) => (*lo..=*hi).any(|c| canonicalize(c, flags) == canon),
                ClassItem::Digit(pos) => is_digit(cp) == *pos,
                ClassItem::Word(pos) => is_word(cp, flags) == *pos,
                ClassItem::Space(pos) => is_space(cp) == *pos,
                // A member of the property whose canonical form is the input's: one of the input's case variants.
                ClassItem::Property(table, pos) => case_variants(cp)
                    .into_iter()
                    .any(|c| in_table(table, c) == *pos),
            });
        }
        found != negated
    }
}

/// The input and its single-character case variants. Under ignore-case, a member of a set matches the input when
/// the two have the same canonical form, which for the common letters is one of these variants.
fn case_variants(cp: u32) -> Vec<u32> {
    let mut out = vec![cp];
    let Some(ch) = char::from_u32(cp) else {
        return out;
    };
    let single = |it: &mut dyn Iterator<Item = char>| {
        let v: Vec<char> = it.collect();
        if v.len() == 1 {
            Some(v[0] as u32)
        } else {
            None
        }
    };
    let lower = single(&mut ch.to_lowercase());
    let upper = single(&mut ch.to_uppercase());
    for v in [lower, upper].into_iter().flatten() {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    // Simple case folding pairs that the single-character mappings above do not reach.
    let extra: &[u32] = match cp {
        0xDF | 0x1E9E => &[0xDF, 0x1E9E],
        0x73 | 0x53 | 0x17F => &[0x73, 0x53, 0x17F],
        _ => &[],
    };
    for &v in extra {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    if let Some(u) = upper.and_then(char::from_u32) {
        if let Some(l) = single(&mut u.to_lowercase()) {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

fn is_line_terminator(c: u32) -> bool {
    matches!(c, 0x0a | 0x0d | 0x2028 | 0x2029)
}

fn is_digit(c: u32) -> bool {
    (b'0' as u32..=b'9' as u32).contains(&c)
}

/// `\w`: ASCII letters, digits and underscore. In unicode with ignore-case, the two extra characters of the spec
/// (U+017F and U+212A) are word characters too.
fn is_word(c: u32, flags: Flags) -> bool {
    if (c < 128) && ((c as u8).is_ascii_alphanumeric() || c == b'_' as u32) {
        return true;
    }
    flags.unicode && flags.ignore_case && (c == 0x017f || c == 0x212a)
}

/// `\s`: the WhiteSpace and LineTerminator code points of ECMA-262 section 12.2 and 12.3.
fn is_space(c: u32) -> bool {
    matches!(
        c,
        0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000
            ..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
    )
}

/// `Canonicalize` of ECMA-262 22.2.2.7.3. Non-unicode: the single-code-unit uppercase, except that a non-ASCII
/// character never maps to an ASCII one. Unicode: the lowercase single character (an approximation, see the
/// module note).
fn canonicalize(c: u32, flags: Flags) -> u32 {
    // ASCII fast path: canonicalize is called per character during
    // ignore-case matching, and the Unicode case tables dominate
    // tokenization of large ASCII files without it.
    if c < 128 {
        return if flags.unicode {
            if (65..=90).contains(&c) { c + 32 } else { c }
        } else if (97..=122).contains(&c) {
            c - 32
        } else {
            c
        };
    }
    let Some(ch) = char::from_u32(c) else {
        return c;
    };
    if flags.unicode {
        let mut it = ch.to_lowercase();
        return match (it.next(), it.next()) {
            (Some(l), None) => l as u32,
            _ => c,
        };
    }
    if c > 0xffff {
        return c;
    }
    let mut up = ch.to_uppercase();
    let (Some(u), None) = (up.next(), up.next()) else {
        return c;
    };
    let u = u as u32;
    if u > 0xffff {
        return c;
    }
    if c >= 128 && u < 128 {
        return c;
    }
    u
}
