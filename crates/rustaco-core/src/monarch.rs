//! Monarch, Monaco's declarative tokenizer (`editor/standalone/common/monarch`): the compiler that turns a language
//! definition into rules, and the lexer that runs them over a line. This is a port of `monarchCompile.js`,
//! `monarchCommon.js` and `monarchLexer.js` for the classic token output (`monaco.editor.tokenize`).
//!
//! Regular expressions are the JavaScript engine of `js_regex`. Strings that Monarch compares or substitutes are
//! kept as UTF-16 code units. Token types are `String`s, so a `$n` substitution of a lone surrogate into a token
//! type is written with U+FFFD; no bundled definition does this.
//!
//! Not yet ported: embedded languages (`nextEmbedded`, the nested tokenizers). A definition that uses them fails
//! with `MonarchError::EmbeddedNotPorted` rather than producing tokens that differ from Monaco's.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::js_regex::Regex;
use crate::json_tokens::{self, JsonState};
use crate::language_detection::Associations;
use crate::language_support::LanguageSupport;
use crate::token_theme::{TokenTheme, BALANCED_BRACKETS_MASK, DEFAULT_METADATA};

/// The `maxTokenizationLineLength` default of the standalone editor.
pub const DEFAULT_MAX_TOKENIZATION_LINE_LENGTH: usize = 20_000;
const MAX_STACK: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonarchError {
    /// A definition or state error, with Monaco's message text.
    Definition(String),
    /// The definition uses an embedded language, which this port does not run yet.
    EmbeddedNotPorted,
}

impl std::fmt::Display for MonarchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MonarchError::Definition(m) => write!(f, "{m}"),
            MonarchError::EmbeddedNotPorted => write!(f, "embedded languages are not ported yet"),
        }
    }
}

fn err<T>(lexer: &Lexer, msg: &str) -> Result<T, MonarchError> {
    Err(MonarchError::Definition(format!(
        "{}: {}",
        lexer.language_id, msg
    )))
}

// ---------------------------------------------------------------------------------------------------------------
// monarchCommon.js
// ---------------------------------------------------------------------------------------------------------------

/// `fixCase`: lower-cases a string when the lexer ignores case (JavaScript's `toLowerCase`).
fn fix_case(lexer: &Lexer, s: &str) -> String {
    if lexer.ignore_case && !s.is_empty() {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

fn fix_case_units(lexer: &Lexer, s: &[u16]) -> Vec<u16> {
    if lexer.ignore_case && !s.is_empty() {
        String::from_utf16_lossy(s)
            .to_lowercase()
            .encode_utf16()
            .collect()
    } else {
        s.to_vec()
    }
}

/// `sanitize`: the characters `&<>'"_` become `-` in a token class.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if "&<>'\"_".contains(c) { '-' } else { c })
        .collect()
}

/// `stateExists`: whether the state, or one of its parents, is defined.
fn state_exists(lexer: &Lexer, state: &str) -> bool {
    let mut s: Option<&str> = Some(state);
    while let Some(cur) = s {
        if cur.is_empty() {
            break;
        }
        if lexer.state_names.contains_key(cur) {
            return true;
        }
        s = parent_state(cur);
    }
    false
}

fn parent_state(state: &str) -> Option<&str> {
    state.rfind('.').map(|i| &state[..i])
}

/// `findRules`: the rules of a state, or of its nearest defined parent.
fn find_rules<'a>(lexer: &'a Lexer, state: &str) -> Option<&'a Vec<Rc<Rule>>> {
    let mut s: Option<&str> = Some(state);
    while let Some(cur) = s {
        if cur.is_empty() {
            break;
        }
        if let Some(rules) = lexer.tokenizer.get(cur) {
            return Some(rules);
        }
        s = parent_state(cur);
    }
    None
}

/// The state split as `substituteMatches` does it: the whole state, then its dot-separated parts.
fn state_parts(state: &str) -> Vec<String> {
    let mut parts: Vec<String> = state.split('.').map(|s| s.to_string()).collect();
    parts.insert(0, state.to_string());
    parts
}

/// `substituteMatches`: expands `$$`, `$#`, `$n`, `$Sn` and `@attr` in a string.
fn substitute_matches(
    lexer: &Lexer,
    s: &str,
    id: &[u16],
    matches: &Matches,
    state: &str,
) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' || i + 1 >= chars.len() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let next = chars[i + 1];
        match next {
            '$' => {
                out.push('$');
                i += 2;
            }
            '#' => {
                out.push_str(&fix_case(lexer, &String::from_utf16_lossy(id)));
                i += 2;
            }
            '@' => {
                // `$@attr`: a string attribute of the lexer. An unknown attribute, or no word after the '@', gives
                // nothing for the attribute form; without a word the '$' stays as it is.
                let mut j = i + 2;
                while j < chars.len() && is_word_char(chars[j]) {
                    j += 1;
                }
                if j > i + 2 {
                    let attr: String = chars[i + 2..j].iter().collect();
                    if let Some(v) = lexer.attr_string(&attr) {
                        out.push_str(&v);
                    }
                    i = j;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            '0'..='9' => {
                // \d\d? : one or two digits.
                let mut digits = String::from(next);
                let mut j = i + 2;
                if j < chars.len() && chars[j].is_ascii_digit() {
                    digits.push(chars[j]);
                    j += 1;
                }
                let n: usize = digits.parse().unwrap();
                if n < matches.len() {
                    match &matches[n] {
                        Some(u) => out.push_str(&fix_case(lexer, &String::from_utf16_lossy(u))),
                        None => out.push_str("undefined"),
                    }
                }
                i = j;
            }
            's' | 'S' => {
                let mut j = i + 2;
                if j < chars.len() && chars[j].is_ascii_digit() {
                    let mut digits = String::new();
                    digits.push(chars[j]);
                    j += 1;
                    if j < chars.len() && chars[j].is_ascii_digit() {
                        digits.push(chars[j]);
                        j += 1;
                    }
                    let n: usize = digits.parse().unwrap();
                    let parts = state_parts(state);
                    if n < parts.len() {
                        out.push_str(&fix_case(lexer, &parts[n]));
                    }
                    i = j;
                } else {
                    // `$s` or `$S` with no digits is not a reference: copied as is.
                    out.push('$');
                    i += 1;
                }
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `substituteMatchesRe`: expands `$Sn` in a regular expression source, escaping the state parts.
fn substitute_matches_re(lexer: &Lexer, s: &str, state: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$'
            && i + 2 < chars.len()
            && (chars[i + 1] == 's' || chars[i + 1] == 'S')
            && chars[i + 2].is_ascii_digit()
        {
            let mut j = i + 2;
            let mut digits = String::new();
            digits.push(chars[j]);
            j += 1;
            if j < chars.len() && chars[j].is_ascii_digit() {
                digits.push(chars[j]);
                j += 1;
            }
            let n: usize = digits.parse().unwrap();
            let parts = state_parts(state);
            if n < parts.len() {
                out.push_str(&escape_regexp(&fix_case(lexer, &parts[n])));
            }
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// `escapeRegExpCharacters`: `\ { } * + ? | ^ $ . [ ] ( )` get a backslash.
fn escape_regexp(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\{}*+?|^$.[]()".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// monarchCompile.js
// ---------------------------------------------------------------------------------------------------------------

/// The groups of one match: index 0 is the whole match, as Monaco's `matches` array.
type Matches = Vec<Option<Vec<u16>>>;

/// A compiled rule regular expression. A pattern with `$Sn` is built for each state, as `resolveRegex` does.
enum RuleRegex {
    /// The compiled regex and its full source (`^(?:...)`), which the embedded-language search reads.
    Static(Regex, String),
    /// The expanded source, and the flags; compiled for the state at match time.
    Dynamic {
        source: String,
        flags: String,
        cache: std::cell::RefCell<Option<(String, Regex)>>,
    },
}

/// Monaco's `compileRegExp`: expands `@@`, `@attr` (up to five passes), then compiles with the lexer's flags.
fn compile_regexp(
    lexer: &Lexer,
    rule_name: &str,
    input: &str,
    handle_sn: bool,
) -> Result<RuleRegex, MonarchError> {
    let mut s = input.replace("@@", "\u{1}");
    let mut n = 0;
    loop {
        let mut had_expansion = false;
        let mut out = String::new();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '@' {
                let mut j = i + 1;
                while j < chars.len() && is_word_char(chars[j]) {
                    j += 1;
                }
                if j > i + 1 {
                    had_expansion = true;
                    let attr: String = chars[i + 1..j].iter().collect();
                    let sub = match lexer.attr_regex_or_string(&attr) {
                        Some(sub) => sub,
                        None => {
                            return if lexer.raw.get(&attr).is_none() {
                                err(lexer, &format!("language definition does not contain attribute '{attr}', used at: {s}"))
                            } else {
                                err(lexer, &format!("attribute reference '{attr}' must be a string, used at: {s}"))
                            };
                        }
                    };
                    if !sub.is_empty() {
                        out.push_str("(?:");
                        out.push_str(&sub);
                        out.push(')');
                    }
                    i = j;
                    continue;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        s = out;
        n += 1;
        if !(had_expansion && n < 5) {
            break;
        }
    }
    let s = s.replace('\u{1}', "@");
    let flags = format!(
        "{}{}",
        if lexer.ignore_case { "i" } else { "" },
        if lexer.unicode { "u" } else { "" }
    );
    if handle_sn && has_sn(&s) {
        return Ok(RuleRegex::Dynamic {
            source: s,
            flags,
            cache: std::cell::RefCell::new(None),
        });
    }
    match Regex::new(&s.encode_utf16().collect::<Vec<u16>>(), &flags) {
        Ok(re) => Ok(RuleRegex::Static(re, s.clone())),
        Err(e) => err(lexer, &format!("{e} in rule: {rule_name}")),
    }
}

/// Whether the source has a `$Sn` reference, as `str.match(/\$[sS](\d\d?)/g)` finds one.
fn has_sn(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len().saturating_sub(2)).any(|i| {
        b[i] == b'$' && (b[i + 1] == b's' || b[i + 1] == b'S') && b[i + 2].is_ascii_digit()
    })
}

impl RuleRegex {
    /// `resolveRegex(state)`: the regex for a state. Static regexes are returned as they are.
    fn resolve(&self, lexer: &Lexer, state: &str) -> Result<Regex, MonarchError> {
        match self {
            RuleRegex::Static(re, _) => Ok(re.clone()),
            RuleRegex::Dynamic {
                source,
                flags,
                cache,
            } => {
                if let Some((s, re)) = cache.borrow().as_ref() {
                    if s == state {
                        return Ok(re.clone());
                    }
                }
                let src = substitute_matches_re(lexer, source, state);
                let re = match Regex::new(&src.encode_utf16().collect::<Vec<u16>>(), flags) {
                    Ok(re) => re,
                    Err(e) => return err(lexer, &format!("{e}")),
                };
                *cache.borrow_mut() = Some((state.to_string(), re.clone()));
                Ok(re)
            }
        }
    }
}

/// The keyword sets a `@name` or `~a|b` case compares against.
fn keyword_set(words: &[String], ignore_case: bool) -> HashSet<Vec<u16>> {
    words
        .iter()
        .map(|w| {
            let w = if ignore_case {
                w.to_lowercase()
            } else {
                w.clone()
            };
            w.encode_utf16().collect()
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuardOp {
    Match,
    NotMatch,
    Equal,
    NotEqual,
    InWords,
    NotInWords,
}

enum GuardTester {
    Keywords(HashSet<Vec<u16>>),
    Regex(RuleRegex),
    /// `==` or `!=` with a fixed pattern (already case-fixed).
    Literal(Vec<u16>),
    /// `==` or `!=` with `$` references, expanded at match time from the case-fixed pattern.
    LiteralExpanded(String),
    /// `~` or `!~` with `$` references, expanded at match time, then compiled as `^...$`.
    RegexExpanded(String),
}

/// A `cases` guard: which matched text to test (`scrut`), the operator and the tester.
struct Guard {
    /// -1: the matched text; 0-99: a match group; 100+n: a part of the state.
    scrut: i64,
    op: GuardOp,
    tester: GuardTester,
}

/// The default `$` for a `cases` key: which text a guard reads.
fn select_scrutinee(id: &[u16], matches: &Matches, state: &str, num: i64) -> Option<Vec<u16>> {
    if num < 0 {
        return Some(id.to_vec());
    }
    if (num as usize) < matches.len() && num < 100 {
        return matches[num as usize].clone();
    }
    if num >= 100 {
        let n = (num - 100) as usize;
        let parts = state_parts(state);
        if n < parts.len() {
            return Some(parts[n].encode_utf16().collect());
        }
    }
    None
}

impl Guard {
    fn test(
        &self,
        lexer: &Lexer,
        id: &[u16],
        matches: &Matches,
        state: &str,
    ) -> Result<bool, MonarchError> {
        let scrutinee = if self.scrut == -1 {
            Some(id.to_vec())
        } else {
            select_scrutinee(id, matches, state, self.scrut)
        };
        let s: Vec<u16> = match scrutinee {
            Some(v) if !v.is_empty() => v,
            _ => Vec::new(),
        };
        let r = match &self.tester {
            GuardTester::Keywords(set) => {
                let key = if lexer.ignore_case {
                    String::from_utf16_lossy(&s)
                        .to_lowercase()
                        .encode_utf16()
                        .collect()
                } else {
                    s
                };
                set.contains(&key)
            }
            GuardTester::Regex(re) => {
                let re = re.resolve(lexer, state)?;
                re.test(&s, 0)
            }
            GuardTester::Literal(pat) => s == *pat,
            GuardTester::LiteralExpanded(pat) => {
                let expanded = substitute_matches(lexer, pat, id, matches, state);
                s == expanded.encode_utf16().collect::<Vec<u16>>()
            }
            GuardTester::RegexExpanded(pat) => {
                let expanded = substitute_matches(lexer, pat, id, matches, state);
                let src = format!("^{expanded}$");
                let re = match compile_regexp(lexer, "", &src, false)? {
                    RuleRegex::Static(re, _) => re,
                    RuleRegex::Dynamic { .. } => unreachable!("handle_sn is false"),
                };
                re.test(&s, 0)
            }
        };
        Ok(match self.op {
            GuardOp::Match | GuardOp::InWords => r,
            GuardOp::NotMatch | GuardOp::NotInWords => !r,
            GuardOp::Equal => r,
            GuardOp::NotEqual => !r,
        })
    }
}

/// Monaco's `createGuard`: parses a `cases` key such as `$1@words`, `~\d+`, `==foo` or `@eos`.
fn create_guard(lexer: &Lexer, rule_name: &str, tkey: &str) -> Result<Guard, MonarchError> {
    // `^\$(([sS]?)(\d\d?)|#)(.*)$`
    let mut scrut: i64 = -1;
    let mut oppat = tkey.to_string();
    if let Some(rest) = tkey.strip_prefix('$') {
        let (sn, after_digits) = if let Some(r) = rest.strip_prefix('#') {
            (None, r)
        } else {
            let (is_s, r) = match rest.chars().next() {
                Some('s') | Some('S') => (true, &rest[1..]),
                _ => (false, rest),
            };
            let digits: String = r
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .take(2)
                .collect();
            if digits.is_empty() {
                (None, rest)
            } else {
                let n: i64 = digits.parse().unwrap();
                scrut = if is_s { n + 100 } else { n };
                (Some(()), &r[digits.len()..])
            }
        };
        if sn.is_some() || rest.starts_with('#') {
            oppat = after_digits.to_string();
        }
    }
    // The operator.
    let mut op_name = "~";
    let mut pat = oppat.clone();
    if oppat.is_empty() {
        op_name = "!=";
        pat = String::new();
    } else if oppat.chars().all(is_word_char) {
        op_name = "==";
    } else {
        for candidate in ["@", "!@", "~", "!~", "==", "!="] {
            if let Some(rest) = oppat.strip_prefix(candidate) {
                op_name = candidate;
                pat = rest.to_string();
                break;
            }
        }
    }
    let op = match op_name {
        "~" => GuardOp::Match,
        "!~" => GuardOp::NotMatch,
        "==" => GuardOp::Equal,
        "!=" => GuardOp::NotEqual,
        "@" => GuardOp::InWords,
        _ => GuardOp::NotInWords,
    };
    let tester = if matches!(op, GuardOp::Match | GuardOp::NotMatch)
        && !pat.is_empty()
        && pat.chars().all(|c| is_word_char(c) || c == '|')
    {
        // A regex of words and '|' is a keyword set.
        let words: Vec<String> = pat.split('|').map(|s| s.to_string()).collect();
        GuardTester::Keywords(keyword_set(&words, lexer.ignore_case))
    } else if matches!(op, GuardOp::InWords | GuardOp::NotInWords) {
        let words = match lexer.raw.get(&pat) {
            Some(Value::Array(items)) if items.iter().all(|v| v.is_string()) => items
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            Some(_) => {
                return err(lexer, &format!("the @ match target '{pat}' must be an array of strings, in rule: {rule_name}"));
            }
            None => {
                return err(
                    lexer,
                    &format!("the @ match target '{pat}' is not defined, in rule: {rule_name}"),
                );
            }
        };
        GuardTester::Keywords(keyword_set(&words, lexer.ignore_case))
    } else if matches!(op, GuardOp::Match | GuardOp::NotMatch) {
        if !pat.contains('$') {
            match compile_regexp(lexer, rule_name, &format!("^{pat}$"), false)? {
                RuleRegex::Static(re, src) => GuardTester::Regex(RuleRegex::Static(re, src)),
                RuleRegex::Dynamic { .. } => unreachable!("handle_sn is false"),
            }
        } else {
            GuardTester::RegexExpanded(pat.clone())
        }
    } else {
        let patx = fix_case(lexer, &pat);
        if !pat.contains('$') {
            GuardTester::Literal(patx.encode_utf16().collect())
        } else {
            GuardTester::LiteralExpanded(patx)
        }
    };
    Ok(Guard { scrut, op, tester })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionObj {
    pub token: String,
    pub token_subst: bool,
    /// 1 for `@open`, -1 for `@close`, 0 when absent.
    pub bracket: i8,
    pub next: Option<String>,
    pub go_back: Option<i64>,
    pub switch_to: Option<String>,
    pub next_embedded: Option<String>,
}

/// A compiled action. `Cases` picks one of its entries when the rule matches.
enum Action {
    Str(String),
    Obj(ActionObj),
    Group(Vec<Rc<Action>>),
    /// The cases, and whether one of them leaves an embedded language (`hasEmbeddedEndInCases`).
    Cases(Vec<(Option<Guard>, CaseKind, Rc<Action>)>, bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaseKind {
    /// `@default`, `@` or the empty key: always matches.
    Default,
    /// `@eos`: matches at the end of the line.
    Eos,
    /// A guard.
    Guard,
}

/// A compiled rule.
struct Rule {
    name: String,
    regex: RuleRegex,
    match_only_at_line_start: bool,
    action: Rc<Action>,
}

/// Monaco's `hasEmbeddedEndInCases` contribution of one action: `@pop` or `@popall` leaves an embedded language.
fn action_has_embedded_end(a: &Action) -> bool {
    match a {
        Action::Obj(o) => matches!(o.next_embedded.as_deref(), Some("@pop") | Some("@popall")),
        Action::Cases(_, has_end) => *has_end,
        _ => false,
    }
}

/// Monaco's `compileAction`.
fn compile_action(
    lexer: &Lexer,
    rule_name: &str,
    action: Option<&Value>,
) -> Result<Rc<Action>, MonarchError> {
    let Some(action) = action else {
        return Ok(Rc::new(Action::Obj(ActionObj::empty())));
    };
    match action {
        Value::Null => Ok(Rc::new(Action::Obj(ActionObj::empty()))),
        Value::Bool(false) => Ok(Rc::new(Action::Obj(ActionObj::empty()))),
        Value::String(s) if s.is_empty() => Ok(Rc::new(Action::Obj(ActionObj::empty()))),
        Value::Number(n) if n.as_f64() == Some(0.0) => Ok(Rc::new(Action::Obj(ActionObj::empty()))),
        Value::String(s) => Ok(Rc::new(Action::Str(s.clone()))),
        Value::Array(items) => {
            let mut group = Vec::with_capacity(items.len());
            for item in items {
                group.push(compile_action(lexer, rule_name, Some(item))?);
            }
            Ok(Rc::new(Action::Group(group)))
        }
        Value::Object(obj) if obj.get("token").is_some_and(|t| !t.is_null()) || matches!(obj.get("token"), Some(Value::String(s)) if s.is_empty()) => {
            let token = match obj.get("token") {
                Some(Value::String(s)) => s.clone(),
                _ => return err(lexer, &format!("a 'token' attribute must be of type string, in rule: {rule_name}")),
            };
            let mut out = ActionObj { token: token.clone(), token_subst: token.contains('$'), bracket: 0, next: None, go_back: None, switch_to: None, next_embedded: None };
            if let Some(b) = obj.get("bracket") {
                match b.as_str() {
                    Some("@open") => out.bracket = 1,
                    Some("@close") => out.bracket = -1,
                    _ if b.is_string() => {
                        return err(lexer, &format!("a 'bracket' attribute must be either '@open' or '@close', in rule: {rule_name}"));
                    }
                    _ => {}
                }
            }
            if let Some(next) = obj.get("next").filter(|v| truthy(v)) {
                let Some(next) = next.as_str() else {
                    return err(lexer, &format!("the next state must be a string value in rule: {rule_name}"));
                };
                let mut next = next.to_string();
                if !matches!(next.as_str(), "@pop" | "@push" | "@popall") {
                    if let Some(stripped) = next.strip_prefix('@') {
                        next = stripped.to_string();
                    }
                    if !next.contains('$') && !state_exists(lexer, &substitute_matches(lexer, &next, &[], &Vec::new(), "")) {
                        return err(lexer, &format!("the next state '{}' is not defined in rule: {rule_name}", obj.get("next").unwrap().as_str().unwrap()));
                    }
                }
                out.next = Some(next);
            }
            if let Some(g) = obj.get("goBack").and_then(|v| v.as_f64()) {
                out.go_back = Some(g as i64);
            }
            if let Some(s) = obj.get("switchTo").and_then(|v| v.as_str()) {
                out.switch_to = Some(s.to_string());
            }
            if let Some(s) = obj.get("nextEmbedded").and_then(|v| v.as_str()) {
                out.next_embedded = Some(s.to_string());
            }
            Ok(Rc::new(Action::Obj(out)))
        }
        Value::Object(obj) if obj.get("cases").is_some() => {
            let Some(Value::Object(cases)) = obj.get("cases") else {
                return err(lexer, &format!("an action must be a string, an object with a 'token' or 'cases' attribute, or an array of actions; in rule: {rule_name}"));
            };
            let mut list = Vec::with_capacity(cases.len());
            for (tkey, val) in cases {
                let compiled = compile_action(lexer, rule_name, Some(val))?;
                if tkey == "@default" || tkey == "@" || tkey.is_empty() {
                    list.push((None, CaseKind::Default, compiled));
                } else if tkey == "@eos" {
                    list.push((None, CaseKind::Eos, compiled));
                } else {
                    let guard = create_guard(lexer, rule_name, tkey)?;
                    list.push((Some(guard), CaseKind::Guard, compiled));
                }
            }
            let has_end = list.iter().any(|(_, _, v)| action_has_embedded_end(v));
            Ok(Rc::new(Action::Cases(list, has_end)))
        }
        _ => err(lexer, &format!("an action must be a string, an object with a 'token' or 'cases' attribute, or an array of actions; in rule: {rule_name}")),
    }
}

/// JavaScript truthiness for the JSON values a definition holds.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

impl ActionObj {
    fn empty() -> Self {
        ActionObj {
            token: String::new(),
            token_subst: false,
            bracket: 0,
            next: None,
            go_back: None,
            switch_to: None,
            next_embedded: None,
        }
    }
}

/// The lexer as Monaco compiles it.
pub struct Lexer {
    pub language_id: String,
    pub include_lf: bool,
    pub ignore_case: bool,
    pub unicode: bool,
    pub token_postfix: String,
    pub default_token: String,
    pub start: String,
    tokenizer: HashMap<String, Vec<Rc<Rule>>>,
    state_names: HashMap<String, ()>,
    /// The definition object, which `@attr` references read.
    raw: Map<String, Value>,
    brackets: Vec<(String, String, String)>,
    pub uses_embedded: bool,
}

impl Lexer {
    fn attr_string(&self, attr: &str) -> Option<String> {
        self.raw
            .get(attr)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    /// A string attribute, or a regular expression's source, as `compileRegExp` expands `@attr`.
    fn attr_regex_or_string(&self, attr: &str) -> Option<String> {
        match self.raw.get(attr)? {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) if o.contains_key("$re") => {
                o.get("$re").and_then(|v| v.as_str()).map(|s| s.to_string())
            }
            _ => None,
        }
    }
}

/// Monaco's `compile(languageId, json)`.
pub fn compile(language_id: &str, json: &Value) -> Result<Lexer, MonarchError> {
    let Value::Object(raw) = json else {
        return Err(MonarchError::Definition(
            "Monarch: expecting a language definition object".to_string(),
        ));
    };
    let bool_of = |k: &str| raw.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let string_of = |k: &str| raw.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    let tokenizer_json = match raw.get("tokenizer") {
        Some(Value::Object(t)) => t.clone(),
        _ => {
            return Err(MonarchError::Definition(format!("{language_id}: a language definition must define the 'tokenizer' attribute as an object")));
        }
    };
    let mut lexer = Lexer {
        language_id: language_id.to_string(),
        include_lf: bool_of("includeLF"),
        ignore_case: bool_of("ignoreCase"),
        unicode: bool_of("unicode"),
        token_postfix: string_of("tokenPostfix").unwrap_or_else(|| format!(".{language_id}")),
        default_token: string_of("defaultToken").unwrap_or_else(|| "source".to_string()),
        start: String::new(),
        tokenizer: HashMap::new(),
        state_names: tokenizer_json.keys().map(|k| (k.clone(), ())).collect(),
        raw: raw.clone(),
        brackets: Vec::new(),
        uses_embedded: false,
    };
    lexer.start = match raw.get("start").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => tokenizer_json.keys().next().cloned().unwrap_or_default(),
    };
    // The tokenizer rules, with includes expanded.
    let mut compiled: HashMap<String, Vec<Rc<Rule>>> = HashMap::new();
    for (key, rules) in &tokenizer_json {
        let mut out = Vec::new();
        add_rules(
            &mut lexer,
            &tokenizer_json,
            &format!("tokenizer.{key}"),
            &mut out,
            rules,
        )?;
        compiled.insert(key.clone(), out);
    }
    lexer.tokenizer = compiled;
    // The brackets: the definition's, or Monaco's defaults.
    let brackets_json: Vec<Value> = match raw.get("brackets") {
        Some(Value::Array(items)) => items.clone(),
        Some(_) => {
            return err(
                &lexer,
                "the 'brackets' attribute must be defined as an array",
            )
        }
        None => vec![
            serde_json::json!({"open": "{", "close": "}", "token": "delimiter.curly"}),
            serde_json::json!({"open": "[", "close": "]", "token": "delimiter.square"}),
            serde_json::json!({"open": "(", "close": ")", "token": "delimiter.parenthesis"}),
            serde_json::json!({"open": "<", "close": ">", "token": "delimiter.angle"}),
        ],
    };
    for el in &brackets_json {
        let (open, close, token) = match el {
            Value::Array(a) if a.len() == 3 => (a[0].clone(), a[1].clone(), a[2].clone()),
            Value::Object(o) => (
                o.get("open").cloned().unwrap_or(Value::Null),
                o.get("close").cloned().unwrap_or(Value::Null),
                o.get("token").cloned().unwrap_or(Value::Null),
            ),
            _ => return err(&lexer, "every element in the 'brackets' array must be a '{open,close,token}' object or array"),
        };
        let (Some(open), Some(close), Some(token)) =
            (open.as_str(), close.as_str(), token.as_str())
        else {
            return err(&lexer, "every element in the 'brackets' array must be a '{open,close,token}' object or array");
        };
        if open == close {
            return err(&lexer, &format!("open and close brackets in a 'brackets' attribute must be different: {open}\n hint: use the 'bracket' attribute if matching on equal brackets is required."));
        }
        let open = fix_case(&lexer, open);
        let close = fix_case(&lexer, close);
        lexer
            .brackets
            .push((format!("{token}{}", lexer.token_postfix), open, close));
    }
    Ok(lexer)
}

/// Monaco's `addRules`: expands `include`s and compiles each rule.
fn add_rules(
    lexer: &mut Lexer,
    tokenizer: &Map<String, Value>,
    state: &str,
    out: &mut Vec<Rc<Rule>>,
    rules: &Value,
) -> Result<(), MonarchError> {
    let Value::Array(rules) = rules else {
        return err(lexer, &format!("a rule list must be an array at: {state}"));
    };
    for rule in rules {
        if let Some(include) = rule.get("include") {
            let Some(include) = include.as_str() else {
                return err(
                    lexer,
                    &format!("an 'include' attribute must be a string at: {state}"),
                );
            };
            let include = include.strip_prefix('@').unwrap_or(include);
            let Some(target) = tokenizer.get(include) else {
                return err(
                    lexer,
                    &format!("include target '{include}' is not defined at: {state}"),
                );
            };
            add_rules(lexer, tokenizer, &format!("{state}.{include}"), out, target)?;
            continue;
        }
        let mut name = state.to_string();
        let rule = match rule {
            Value::Array(parts) if (1..=3).contains(&parts.len()) => {
                let (regex_src, rest_action) = (parts[0].clone(), parts.get(1).cloned());
                let mut rule = compile_regex_rule(lexer, &mut name, &regex_src)?;
                if parts.len() >= 3 {
                    let next = parts[2].clone();
                    let action = match &rest_action {
                        Some(Value::String(t)) => serde_json::json!({"token": t, "next": next}),
                        Some(Value::Object(o)) => {
                            let mut o = o.clone();
                            o.insert("next".to_string(), next);
                            Value::Object(o)
                        }
                        // Monaco sets `next` on the array, where compileAction ignores it: a group action.
                        Some(Value::Array(a)) => Value::Array(a.clone()),
                        _ => return err(lexer, &format!("a next state as the last element of a rule can only be given if the action is either an object or a string, at: {state}")),
                    };
                    rule.action = compile_action(lexer, &name, Some(&action))?;
                } else {
                    rule.action = compile_action(lexer, &name, rest_action.as_ref())?;
                }
                rule
            }
            Value::Object(o) if o.get("regex").is_some_and(truthy) => {
                if let Some(Value::String(n)) = o.get("name") {
                    name = n.clone();
                }
                let mut rule = compile_regex_rule(lexer, &mut name, o.get("regex").unwrap())?;
                rule.action = compile_action(lexer, &name, o.get("action"))?;
                rule
            }
            _ => return err(lexer, &format!("a rule must either be an array, or an object with a 'regex' or 'include' field at: {state}")),
        };
        out.push(Rc::new(rule));
    }
    Ok(())
}

/// Monaco's `Rule.setRegex`: a leading `^` anchors the rule at the start of the line (or of the substring).
fn compile_regex_rule(lexer: &Lexer, name: &mut String, re: &Value) -> Result<Rule, MonarchError> {
    let sregex = match re {
        Value::String(s) => s.clone(),
        Value::Object(o) if o.contains_key("$re") => o
            .get("$re")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        _ => {
            return err(
                lexer,
                &format!("rules must start with a match string or regular expression: {name}"),
            )
        }
    };
    let match_only_at_line_start = sregex.starts_with('^');
    *name = format!("{name}: {sregex}");
    let body = if match_only_at_line_start {
        &sregex[1..]
    } else {
        &sregex[..]
    };
    let regex = compile_regexp(lexer, name, &format!("^(?:{body})"), true)?;
    Ok(Rule {
        name: name.clone(),
        regex,
        match_only_at_line_start,
        action: Rc::new(Action::Obj(ActionObj::empty())),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// monarchLexer.js
// ---------------------------------------------------------------------------------------------------------------

/// One element of the Monarch state stack.
#[derive(Debug)]
pub struct StackElement {
    pub parent: Option<Rc<StackElement>>,
    pub state: String,
    pub depth: usize,
}

impl StackElement {
    fn root(state: &str) -> Rc<StackElement> {
        Rc::new(StackElement {
            parent: None,
            state: state.to_string(),
            depth: 1,
        })
    }

    fn push(self: &Rc<Self>, state: &str) -> Rc<StackElement> {
        Rc::new(StackElement {
            parent: Some(self.clone()),
            state: state.to_string(),
            depth: self.depth + 1,
        })
    }

    fn pop(self: &Rc<Self>) -> Option<Rc<StackElement>> {
        self.parent.clone()
    }

    fn popall(self: &Rc<Self>) -> Rc<StackElement> {
        let mut cur = self.clone();
        while let Some(p) = cur.parent.clone() {
            cur = p;
        }
        cur
    }

    fn switch_to(self: &Rc<Self>, state: &str) -> Rc<StackElement> {
        Rc::new(StackElement {
            parent: self.parent.clone(),
            state: state.to_string(),
            depth: self.depth,
        })
    }

    /// Monaco's `MonarchStackElement.equals`: the same states, all the way down.
    pub fn equals(&self, other: &StackElement) -> bool {
        if self.state != other.state {
            return false;
        }
        match (&self.parent, &other.parent) {
            (None, None) => true,
            (Some(a), Some(b)) => a.equals(b),
            _ => false,
        }
    }
}

/// The language an embedded region is in, and that language's own line state. `state` is `None` for Monaco's
/// `NullState`: the language is not registered, or has no tokenizer.
#[derive(Clone, Debug)]
pub struct Embedded {
    pub language_id: String,
    pub state: Option<Box<LineState>>,
}

/// The state carried from one line to the next (`MonarchLineState`).
#[derive(Clone, Debug)]
pub struct LineState {
    pub stack: Rc<StackElement>,
    pub embedded: Option<Embedded>,
    /// The state of the JSON tokenizer, which has no Monarch stack.
    pub json: Option<JsonState>,
}

impl LineState {
    /// Monaco's `MonarchLineState.equals`.
    pub fn equals(&self, other: &LineState) -> bool {
        if let (Some(a), Some(b)) = (&self.json, &other.json) {
            return a.equals(b);
        }
        if !self.stack.equals(&other.stack) {
            return false;
        }
        match (&self.embedded, &other.embedded) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.language_id == b.language_id
                    && match (&a.state, &b.state) {
                        (None, None) => true,
                        (Some(x), Some(y)) => x.equals(y),
                        _ => false,
                    }
            }
            _ => false,
        }
    }
}

/// One classic token: its start offset, its type and its language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub offset: usize,
    pub token_type: String,
    pub language: String,
}

pub struct TokenizeResult {
    pub tokens: Vec<Token>,
    /// The tokens an embedded region kept apart from their neighbours: the first token of a nested
    /// tokenization, and the first one after it. Monaco's collectors reset there, so such a token is not
    /// joined with the one before it even when they look the same.
    pub seams: Vec<usize>,
    pub end_state: LineState,
}

/// The encoded tokens of a line: start offset and metadata pairs, as `tokenizeEncoded` answers them.
pub struct EncodedTokenizeResult {
    pub tokens: Vec<u32>,
    pub end_state: LineState,
}

enum CollectorKind {
    /// `MonarchClassicTokensCollector`: a token is skipped when it has the same type and language as the one
    /// before.
    Classic {
        tokens: Vec<Token>,
        last: Option<(String, Option<String>)>,
        language: Option<String>,
    },
    /// `MonarchModernTokensCollector`: a token is skipped when its metadata is the same as the one before.
    Modern {
        theme: Rc<TokenTheme>,
        prepend: Vec<u32>,
        tokens: Vec<u32>,
        language: u32,
        last_metadata: u32,
    },
}

struct Collector {
    kind: CollectorKind,
    seams: Vec<usize>,
    /// The next classic token starts after an embedded region, and is kept apart from the one before it.
    seam_next: bool,
}

impl Collector {
    fn classic() -> Collector {
        Collector {
            kind: CollectorKind::Classic {
                tokens: Vec::new(),
                last: None,
                language: None,
            },
            seams: Vec::new(),
            seam_next: false,
        }
    }

    fn modern(theme: Rc<TokenTheme>) -> Collector {
        Collector {
            kind: CollectorKind::Modern {
                theme,
                prepend: Vec::new(),
                tokens: Vec::new(),
                language: 0,
                last_metadata: 0,
            },
            seams: Vec::new(),
            seam_next: false,
        }
    }

    fn enter_language(&mut self, reg: &Registry, id: &str) {
        match &mut self.kind {
            CollectorKind::Classic { language, .. } => *language = Some(id.to_string()),
            CollectorKind::Modern { language, .. } => *language = reg.encode_language_id(id),
        }
    }

    fn emit(&mut self, offset: usize, token_type: String) {
        match &mut self.kind {
            CollectorKind::Classic {
                tokens,
                last,
                language,
            } => {
                let key = (token_type.clone(), language.clone());
                if last.as_ref() == Some(&key) {
                    return;
                }
                *last = Some(key);
                if self.seam_next && !tokens.is_empty() {
                    self.seams.push(tokens.len());
                }
                self.seam_next = false;
                tokens.push(Token {
                    offset,
                    token_type,
                    language: language.clone().unwrap_or_default(),
                });
            }
            CollectorKind::Modern {
                theme,
                tokens,
                language,
                last_metadata,
                ..
            } => {
                let metadata = theme.match_token(*language, &token_type) | BALANCED_BRACKETS_MASK;
                if *last_metadata == metadata {
                    return;
                }
                *last_metadata = metadata;
                tokens.push(offset as u32);
                tokens.push(metadata);
            }
        }
    }

    /// `nestedLanguageTokenize` of both collectors. Returns the nested language's end state, or `None` when
    /// the nested language has no tokenizer (`NullState`).
    fn nested(
        &mut self,
        reg: &Registry,
        line: &[u16],
        has_eol: bool,
        emb: &Embedded,
        offset_delta: usize,
    ) -> Result<Option<LineState>, MonarchError> {
        let Some(state) = reg.embedded_state(emb)? else {
            self.enter_language(reg, &emb.language_id);
            self.emit(offset_delta, String::new());
            return Ok(emb.state.as_deref().cloned());
        };
        match &mut self.kind {
            CollectorKind::Classic {
                tokens,
                last,
                language,
            } => {
                let (nested, nested_seams, end_state) =
                    reg.tokenize_line(&emb.language_id, line, has_eol, &state)?;
                if !tokens.is_empty() && !nested.is_empty() {
                    self.seams.push(tokens.len());
                }
                let base = tokens.len();
                self.seams.extend(nested_seams.iter().map(|i| i + base));
                for t in nested {
                    tokens.push(Token {
                        offset: t.offset + offset_delta,
                        token_type: t.token_type,
                        language: t.language,
                    });
                }
                *last = None;
                *language = None;
                self.seam_next = true;
                Ok(Some(end_state))
            }
            CollectorKind::Modern {
                theme,
                prepend,
                tokens,
                language,
                last_metadata,
            } => {
                let (mut nested, end_state) =
                    reg.tokenize_line_encoded(&emb.language_id, line, has_eol, &state, theme)?;
                if offset_delta != 0 {
                    for i in (0..nested.len()).step_by(2) {
                        nested[i] += offset_delta as u32;
                    }
                }
                // `_merge(prepend, tokens, nested)`, which is the three lists in order.
                prepend.append(tokens);
                prepend.append(&mut nested);
                *language = 0;
                *last_metadata = 0;
                Ok(Some(end_state))
            }
        }
    }

    fn finish_classic(self, end_state: LineState) -> TokenizeResult {
        let CollectorKind::Classic { tokens, .. } = self.kind else {
            unreachable!("a classic collector finishes classic tokens");
        };
        TokenizeResult {
            tokens,
            seams: self.seams,
            end_state,
        }
    }

    fn finish_modern(self, end_state: LineState) -> EncodedTokenizeResult {
        let CollectorKind::Modern {
            mut prepend,
            mut tokens,
            ..
        } = self.kind
        else {
            unreachable!("a modern collector finishes encoded tokens");
        };
        prepend.append(&mut tokens);
        EncodedTokenizeResult {
            tokens: prepend,
            end_state,
        }
    }
}

impl LineState {
    /// Monaco's `NullState`: the state of a language with no tokenizer.
    pub fn null() -> LineState {
        LineState {
            stack: StackElement::root(""),
            embedded: None,
            json: None,
        }
    }

    fn from_json(state: JsonState) -> LineState {
        LineState {
            json: Some(state),
            ..LineState::null()
        }
    }
}

impl Lexer {
    /// Monaco's `getInitialState`.
    pub fn initial_state(&self) -> LineState {
        LineState {
            stack: StackElement::root(&self.start),
            embedded: None,
            json: None,
        }
    }

    /// Monaco's classic `tokenize(line, hasEOL, lineState)`. `reg` resolves the languages of embedded regions.
    pub fn tokenize(
        &self,
        reg: &Registry,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
        max_line_length: usize,
    ) -> Result<TokenizeResult, MonarchError> {
        if line.len() >= max_line_length {
            return Ok(TokenizeResult {
                tokens: vec![Token {
                    offset: 0,
                    token_type: String::new(),
                    language: self.language_id.clone(),
                }],
                seams: Vec::new(),
                end_state: state.clone(),
            });
        }
        let mut c = Collector::classic();
        let end = self.tokenize_dispatch(reg, line, has_eol, state, 0, &mut c)?;
        Ok(c.finish_classic(end))
    }

    /// Monaco's `tokenizeEncoded(line, hasEOL, lineState)`, under the theme the editor has.
    pub fn tokenize_encoded(
        &self,
        reg: &Registry,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
        max_line_length: usize,
        theme: &Rc<TokenTheme>,
    ) -> Result<EncodedTokenizeResult, MonarchError> {
        if line.len() >= max_line_length {
            return Ok(EncodedTokenizeResult {
                tokens: vec![
                    0,
                    reg.encode_language_id(&self.language_id) | DEFAULT_METADATA,
                ],
                end_state: state.clone(),
            });
        }
        let mut c = Collector::modern(theme.clone());
        let end = self.tokenize_dispatch(reg, line, has_eol, state, 0, &mut c)?;
        Ok(c.finish_modern(end))
    }

    /// Monaco's `_tokenize`: inside an embedded region the nested language tokenizes, else this one does.
    fn tokenize_dispatch(
        &self,
        reg: &Registry,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
        offset_delta: usize,
        c: &mut Collector,
    ) -> Result<LineState, MonarchError> {
        if state.embedded.is_some() {
            self.nested_tokenize(reg, line, has_eol, state, offset_delta, c)
        } else {
            self.my_tokenize(reg, line, has_eol, state, offset_delta, c)
        }
    }

    /// Monaco's `_findLeavingNestedLanguageOffset`: where the line leaves the embedded language, or -1.
    fn find_leaving_nested_offset(
        &self,
        line: &[u16],
        state: &LineState,
    ) -> Result<i64, MonarchError> {
        let Some(rules) = find_rules(self, &state.stack.state) else {
            return err(
                self,
                &format!("tokenizer state is not defined: {}", state.stack.state),
            );
        };
        let mut pop_offset: i64 = -1;
        let mut has_pop_rule = false;
        for rule in rules {
            if !action_has_embedded_pop(&rule.action) {
                continue;
            }
            has_pop_rule = true;
            let re = rule.regex.search_regex(self, &state.stack.state)?;
            let result = match re.exec(line, 0) {
                Some(m) => m.start as i64,
                None => continue,
            };
            if result != 0 && rule.match_only_at_line_start {
                continue;
            }
            if pop_offset == -1 || result < pop_offset {
                pop_offset = result;
            }
        }
        if !has_pop_rule {
            return err(
                self,
                &format!(
                    "no rule containing nextEmbedded: \"@pop\" in tokenizer embedded state: {}",
                    state.stack.state
                ),
            );
        }
        Ok(pop_offset)
    }

    /// Monaco's `_nestedTokenize`.
    fn nested_tokenize(
        &self,
        reg: &Registry,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
        offset_delta: usize,
        c: &mut Collector,
    ) -> Result<LineState, MonarchError> {
        let emb = state
            .embedded
            .as_ref()
            .expect("nested_tokenize needs an embedded region");
        let pop = self.find_leaving_nested_offset(line, state)?;
        if pop == -1 {
            // Tokenization does not leave the nested language.
            let end = c.nested(reg, line, has_eol, emb, offset_delta)?;
            return Ok(LineState {
                stack: state.stack.clone(),
                embedded: Some(Embedded {
                    language_id: emb.language_id.clone(),
                    state: end.map(Box::new),
                }),
                json: None,
            });
        }
        let pop = pop as usize;
        if pop > 0 {
            c.nested(reg, &line[..pop], false, emb, offset_delta)?;
        }
        self.my_tokenize(reg, &line[pop..], has_eol, state, offset_delta + pop, c)
    }

    /// Monaco's `_myTokenize`: runs this language's rules over one line.
    fn my_tokenize(
        &self,
        reg: &Registry,
        line_without_lf: &[u16],
        has_eol: bool,
        state: &LineState,
        offset_delta: usize,
        c: &mut Collector,
    ) -> Result<LineState, MonarchError> {
        c.enter_language(reg, &self.language_id);
        let line_without_lf_len = line_without_lf.len();
        let line: Vec<u16> = if has_eol && self.include_lf {
            let mut v = line_without_lf.to_vec();
            v.push(b'\n' as u16);
            v
        } else {
            line_without_lf.to_vec()
        };
        let line_len = line.len();
        let mut embedded = state.embedded.clone();
        let mut stack = state.stack.clone();
        let mut pos = 0usize;
        let mut group_matching: Option<GroupMatching> = None;
        // Evaluate the rules at least once, so an empty line is tokenized.
        let mut force_evaluation = true;
        while force_evaluation || pos < line_len {
            let pos0 = pos;
            let stack_len0 = stack.depth;
            let group_len0 = group_matching.as_ref().map_or(0, |g| g.groups.len());
            let state_name = stack.state.clone();
            let mut matches: Option<Matches> = None;
            let mut matched: Option<Vec<u16>> = None;
            let mut action: Option<Rc<Action>> = None;
            let mut rule_name = String::from("(unknown)");
            if let Some(g) = group_matching.as_mut() {
                matches = Some(g.matches.clone());
                let (entry_action, entry_matched) = g.groups.remove(0);
                let Some(entry_matched) = entry_matched else {
                    return err(
                        self,
                        "TypeError: cannot read properties of undefined (reading 'length')",
                    );
                };
                matched = Some(entry_matched);
                action = Some(entry_action);
                rule_name = g.rule_name.clone();
                if g.groups.is_empty() {
                    group_matching = None;
                }
            } else {
                if !force_evaluation && pos >= line_len {
                    break;
                }
                force_evaluation = false;
                let Some(rules) = find_rules(self, &state_name) else {
                    return err(
                        self,
                        &format!("tokenizer state is not defined: {state_name}"),
                    );
                };
                let rest = &line[pos..];
                for rule in rules {
                    if pos == 0 || !rule.match_only_at_line_start {
                        let re = rule.regex.resolve(self, &state_name)?;
                        if let Some(m) = re.exec(rest, 0) {
                            let mut groups: Matches = vec![Some(rest[m.start..m.end].to_vec())];
                            for g in &m.groups {
                                groups.push(g.map(|(s, e)| rest[s..e].to_vec()));
                            }
                            matched = Some(groups[0].clone().unwrap());
                            matches = Some(groups);
                            action = Some(rule.action.clone());
                            rule_name = rule.name.clone();
                            break;
                        }
                    }
                }
            }
            // A missing match: an empty match, and the default token (one code unit, when there is one).
            if matches.is_none() {
                matches = Some(vec![Some(Vec::new())]);
                matched = Some(Vec::new());
            }
            if action.is_none() {
                if pos < line_len {
                    let ch = vec![line[pos]];
                    matches = Some(vec![Some(ch.clone())]);
                    matched = Some(ch);
                }
                action = Some(Rc::new(Action::Str(self.default_token.clone())));
            }
            let matches_v = matches.take().unwrap();
            let matched_v = matched.take().unwrap();
            pos += matched_v.len();
            // Cases pick their action, as Monaco's `test` calls do.
            let mut action = action.unwrap();
            while let Action::Cases(list, _) = &*action {
                let mut chosen = None;
                for (guard, kind, value) in list {
                    let did = match kind {
                        CaseKind::Default => true,
                        CaseKind::Eos => pos == line_len,
                        CaseKind::Guard => guard.as_ref().unwrap().test(
                            self,
                            &matched_v,
                            &matches_v,
                            &state_name,
                        )?,
                    };
                    if did {
                        chosen = Some(value.clone());
                        break;
                    }
                }
                action = chosen.unwrap_or_else(|| Rc::new(Action::Str(self.default_token.clone())));
            }
            // The result: a token string, or a group of actions.
            let mut entering: Option<String> = None;
            let mut token_result: String = match &*action {
                Action::Str(s) => s.clone(),
                Action::Group(list) => {
                    if group_matching
                        .as_ref()
                        .is_some_and(|g| !g.groups.is_empty())
                    {
                        return err(self, &format!("groups cannot be nested: {rule_name}"));
                    }
                    if matches_v.len() != list.len() + 1 {
                        return err(
                            self,
                            &format!("matched number of groups does not match the number of actions in rule: {rule_name}"),
                        );
                    }
                    let mut total = 0usize;
                    for m in matches_v.iter().skip(1) {
                        match m {
                            Some(u) => total += u.len(),
                            None => return err(
                                self,
                                "TypeError: cannot read properties of undefined (reading 'length')",
                            ),
                        }
                    }
                    if total != matched_v.len() {
                        return err(
                            self,
                            &format!("with groups, all characters should be matched in consecutive groups in rule: {rule_name}"),
                        );
                    }
                    let groups: Vec<(Rc<Action>, Option<Vec<u16>>)> = list
                        .iter()
                        .enumerate()
                        .map(|(i, a)| (a.clone(), matches_v[i + 1].clone()))
                        .collect();
                    group_matching = Some(GroupMatching {
                        rule_name: rule_name.clone(),
                        matches: matches_v.clone(),
                        groups,
                    });
                    // Call again to initiate the first group match.
                    pos -= matched_v.len();
                    continue;
                }
                Action::Obj(o) => {
                    let token = if o.token_subst {
                        substitute_matches(self, &o.token, &matched_v, &matches_v, &state_name)
                    } else {
                        o.token.clone()
                    };
                    if let Some(ne) = &o.next_embedded {
                        if ne == "@pop" {
                            if embedded.is_none() {
                                return err(self, "cannot pop embedded language if not inside one");
                            }
                            embedded = None;
                        } else if embedded.is_some() {
                            return err(
                                self,
                                "cannot enter embedded language from within an embedded language",
                            );
                        } else {
                            entering = Some(substitute_matches(
                                self,
                                ne,
                                &matched_v,
                                &matches_v,
                                &state_name,
                            ));
                        }
                    }
                    if let Some(gb) = o.go_back {
                        pos = (pos as i64 - gb).max(0) as usize;
                    }
                    if let Some(sw) = &o.switch_to {
                        let mut next_state =
                            substitute_matches(self, sw, &matched_v, &matches_v, &state_name);
                        if let Some(stripped) = next_state.strip_prefix('@') {
                            next_state = stripped.to_string();
                        }
                        if find_rules(self, &next_state).is_none() {
                            return err(
                                self,
                                &format!("trying to switch to a state '{next_state}' that is undefined in rule: {rule_name}"),
                            );
                        }
                        stack = stack.switch_to(&next_state);
                    } else if let Some(next) = &o.next {
                        match next.as_str() {
                            "@push" => {
                                if stack.depth >= MAX_STACK {
                                    return err(
                                        self,
                                        &format!(
                                            "maximum tokenizer stack size reached: [{},{},...]",
                                            stack.state,
                                            stack
                                                .parent
                                                .as_ref()
                                                .map_or(String::new(), |p| p.state.clone())
                                        ),
                                    );
                                }
                                stack = stack.push(&state_name);
                            }
                            "@pop" => {
                                if stack.depth <= 1 {
                                    return err(
                                        self,
                                        &format!(
                                            "trying to pop an empty stack in rule: {rule_name}"
                                        ),
                                    );
                                }
                                stack = stack.pop().unwrap();
                            }
                            "@popall" => stack = stack.popall(),
                            _ => {
                                let mut next_state = substitute_matches(
                                    self,
                                    next,
                                    &matched_v,
                                    &matches_v,
                                    &state_name,
                                );
                                if let Some(stripped) = next_state.strip_prefix('@') {
                                    next_state = stripped.to_string();
                                }
                                if find_rules(self, &next_state).is_none() {
                                    return err(
                                        self,
                                        &format!("trying to set a next state '{next_state}' that is undefined in rule: {rule_name}"),
                                    );
                                }
                                stack = stack.push(&next_state);
                            }
                        }
                    }
                    // `log` writes to the console only; it has no effect on the tokens.
                    token
                }
                Action::Cases(_, _) => unreachable!("cases were resolved above"),
            };
            let mut matched_v = matched_v;
            if token_result == "@rematch" {
                pos -= matched_v.len();
                matched_v = Vec::new();
                token_result = String::new();
                // A state transition still happens when the rule enters an embedded language.
                if let Some(ent) = entering.take() {
                    return self.enter_embedded(
                        reg,
                        &ent,
                        line_without_lf,
                        pos,
                        has_eol,
                        &stack,
                        offset_delta,
                        c,
                    );
                }
            }
            // Progress: an empty match must change the state, or the lexer would loop.
            if matched_v.is_empty() {
                let groups_now = group_matching.as_ref().map_or(0, |g| g.groups.len());
                if line_len == 0
                    || stack_len0 != stack.depth
                    || state_name != stack.state
                    || groups_now != group_len0
                {
                    continue;
                }
                return err(
                    self,
                    &format!("no progress in tokenizer in rule: {rule_name}"),
                );
            }
            let token_type = if let Some(rest) = token_result.strip_prefix("@brackets") {
                let Some(bracket) = find_bracket(self, &matched_v) else {
                    return err(
                        self,
                        &format!(
                            "@brackets token returned but no bracket defined as: {}",
                            String::from_utf16_lossy(&matched_v)
                        ),
                    );
                };
                sanitize(&format!("{}{}", bracket.0, rest))
            } else {
                let token = if token_result.is_empty() {
                    String::new()
                } else {
                    format!("{}{}", token_result, self.token_postfix)
                };
                sanitize(&token)
            };
            if pos0 < line_without_lf_len {
                c.emit(pos0 + offset_delta, token_type);
            }
            if let Some(ent) = entering.take() {
                return self.enter_embedded(
                    reg,
                    &ent,
                    line_without_lf,
                    pos,
                    has_eol,
                    &stack,
                    offset_delta,
                    c,
                );
            }
        }
        Ok(LineState {
            stack,
            embedded,
            json: None,
        })
    }

    /// Monaco's `computeNewStateForEmbeddedLanguage`: enters the language named by `name`, and tokenizes the rest
    /// of the line in it.
    #[allow(clippy::too_many_arguments)]
    fn enter_embedded(
        &self,
        reg: &Registry,
        name: &str,
        line_without_lf: &[u16],
        pos: usize,
        has_eol: bool,
        stack: &Rc<StackElement>,
        offset_delta: usize,
        c: &mut Collector,
    ) -> Result<LineState, MonarchError> {
        let language_id = reg.resolve_language_name(name);
        let data = Embedded {
            language_id: language_id.clone(),
            state: reg.initial_state_of(&language_id)?,
        };
        let entered = LineState {
            stack: stack.clone(),
            embedded: Some(data),
            json: None,
        };
        // The content after `pos` is in the embedded language; with a line feed, `pos` may be past the end.
        if pos < line_without_lf.len() + usize::from(self.include_lf && has_eol) {
            let rest = &line_without_lf[pos.min(line_without_lf.len())..];
            return self.nested_tokenize(reg, rest, has_eol, &entered, offset_delta + pos, c);
        }
        Ok(entered)
    }
}

impl RuleRegex {
    /// The regex Monaco's `_findLeavingNestedLanguageOffset` searches with: the rule's source without `^(?:` and `)`.
    fn search_regex(&self, lexer: &Lexer, state: &str) -> Result<Regex, MonarchError> {
        let src = match self {
            RuleRegex::Static(_, src) => src.clone(),
            RuleRegex::Dynamic { source, .. } => substitute_matches_re(lexer, source, state),
        };
        let body = if src.starts_with("^(?:") && src.ends_with(')') {
            &src[4..src.len() - 1]
        } else {
            &src[..]
        };
        let flags = format!(
            "{}{}",
            if lexer.ignore_case { "i" } else { "" },
            if lexer.unicode { "u" } else { "" }
        );
        match Regex::new(&body.encode_utf16().collect::<Vec<u16>>(), &flags) {
            Ok(re) => Ok(re),
            Err(e) => err(lexer, &format!("{e}")),
        }
    }
}

/// Whether an action leaves an embedded language (`nextEmbedded === '@pop'`, or a `cases` that does).
fn action_has_embedded_pop(a: &Action) -> bool {
    match a {
        Action::Obj(o) => o.next_embedded.as_deref() == Some("@pop"),
        Action::Cases(_, has_end) => *has_end,
        _ => false,
    }
}

struct GroupMatching {
    rule_name: String,
    matches: Matches,
    groups: Vec<(Rc<Action>, Option<Vec<u16>>)>,
}

/// Monaco's `findBracket`: the bracket token and its kind for matched text.
fn find_bracket(lexer: &Lexer, matched: &[u16]) -> Option<(String, i8)> {
    if matched.is_empty() {
        return None;
    }
    let m = fix_case_units(lexer, matched);
    for (token, open, close) in &lexer.brackets {
        if open.encode_utf16().collect::<Vec<u16>>() == m {
            return Some((token.clone(), 1));
        }
        if close.encode_utf16().collect::<Vec<u16>>() == m {
            return Some((token.clone(), -1));
        }
    }
    None
}

/// The Monarch languages of one registry: definitions compiled on first use, and the names that resolve to them.
pub struct Registry {
    /// Which registry this is, for caches of encoded tokens: the language numbers are this registry's.
    id: u64,
    definitions: HashMap<String, Value>,
    /// Each language's `conf` object, for languages with or without a tokenizer (`LanguageConfigurationRegistry`).
    confs: HashMap<String, Value>,
    /// Every registered language id (`ModesRegistry`), with or without a tokenizer.
    registered: std::collections::HashSet<String>,
    /// The registered language ids in registration order, which is what `LanguageIdCodec` numbers them by.
    order: Vec<String>,
    /// The `LanguageIdCodec` number of each registered language id but `plaintext`, which is 1. Encoding a token
    /// asks for this per token, so it is a map rather than a scan of `order`.
    encoded_ids: HashMap<String, u32>,
    /// Lower-cased alias to language id (`_lowercaseNameMap`).
    names: HashMap<String, String>,
    /// MIME type to language id (`_mimeTypesMap`).
    mimes: HashMap<String, String>,
    associations: Associations,
    compiled: RefCell<HashMap<String, Option<Rc<Lexer>>>>,
    /// What the editor reads from each language configuration, built on first use.
    pub(crate) supports: RefCell<HashMap<String, Rc<LanguageSupport>>>,
    /// The dense keys of bracket texts (`DenseKeyProvider`), each `language:::text`.
    bracket_keys: RefCell<HashMap<String, u32>>,
}

/// The bundled languages, parsed once per thread.
pub fn bundled_registry() -> Rc<Registry> {
    thread_local! {
        static BUNDLED: Rc<Registry> = Rc::new(
            Registry::bundled().expect("the bundled language definitions parse"),
        );
    }
    BUNDLED.with(|r| r.clone())
}

/// The one language with a tokenizer that is not a Monarch definition.
const JSON: &str = "json";

thread_local! {
    static JSON_REQUESTED: Cell<bool> = const { Cell::new(false) };
}

/// `requestRichLanguageFeatures`: a model is in this language. Monaco loads its JSON tokenizer at the first JSON
/// model. Before that, JSON has no tokens, in `tokenize` and inside another language.
pub(crate) fn request_language(id: &str) {
    if id == JSON {
        JSON_REQUESTED.set(true);
    }
}

fn json_requested() -> bool {
    JSON_REQUESTED.get()
}

impl Registry {
    /// The registry of monaco-editor 0.58.0's Monarch languages (`data/monarch-definitions.json`).
    pub fn bundled() -> Result<Registry, String> {
        let text = include_str!("../data/monarch-definitions.json");
        let entries: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut reg = Registry::empty();
        for e in entries {
            let id = e
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or("entry without id")?
                .to_string();
            for alias in e
                .get("aliases")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                if let Some(a) = alias.as_str() {
                    reg.names.insert(a.to_lowercase(), id.clone());
                }
            }
            let mimes: Vec<&str> = e
                .get("mimetypes")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|m| m.as_str())
                .collect();
            if mimes.is_empty() {
                reg.mimes.insert(format!("text/x-{id}"), id.clone());
            }
            for mime in mimes {
                reg.mimes.insert(mime.to_string(), id.clone());
            }
            reg.associations.register(&id, &e);
            reg.registered.insert(id.clone());
            reg.order.push(id.clone());
            if let Some(conf) = e.get("conf").filter(|v| !v.is_null()) {
                reg.confs.insert(id.clone(), conf.clone());
            }
            if let Some(language) = e.get("language").filter(|v| !v.is_null()) {
                reg.definitions.insert(id, language.clone());
            }
        }
        // Monaco registers `plaintext` and then `json` (from the JSON language feature) before the Monarch
        // definitions, which is the order `LanguageIdCodec` numbers and `getLanguages` answers.
        reg.order.sort_by_key(|id| match id.as_str() {
            "plaintext" => 0,
            "json" => 1,
            _ => 2,
        });
        for (index, id) in reg.order.iter().filter(|id| *id != "plaintext").enumerate() {
            reg.encoded_ids.entry(id.clone()).or_insert(index as u32 + 2);
        }
        Ok(reg)
    }

    /// A registry with no languages, for a lexer that never enters another one.
    pub fn empty() -> Registry {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Registry {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            definitions: HashMap::new(),
            confs: HashMap::new(),
            registered: Default::default(),
            order: Vec::new(),
            encoded_ids: HashMap::new(),
            names: HashMap::new(),
            mimes: HashMap::new(),
            associations: Associations::default(),
            compiled: RefCell::new(HashMap::new()),
            supports: RefCell::new(HashMap::new()),
            bracket_keys: RefCell::new(HashMap::new()),
        }
    }

    /// Which registry this is, for caches keyed by registry.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The `conf` object of a language (`LanguageConfigurationRegistry`), or `None` when it has none.
    pub fn conf(&self, id: &str) -> Option<&Value> {
        self.confs.get(id)
    }

    /// The compiled language with this id, or `None` when no Monarch tokenizer is defined for it.
    pub fn language(&self, id: &str) -> Result<Option<Rc<Lexer>>, MonarchError> {
        if let Some(v) = self.compiled.borrow().get(id) {
            return Ok(v.clone());
        }
        let compiled = match self.definitions.get(id) {
            None => None,
            Some(json) => Some(Rc::new(compile(id, json)?)),
        };
        self.compiled
            .borrow_mut()
            .insert(id.to_string(), compiled.clone());
        Ok(compiled)
    }

    /// Whether a language id is registered. Monaco's `createModel` and `setModelLanguage` use `plaintext` for any
    /// other id.
    pub fn is_registered(&self, id: &str) -> bool {
        id == "plaintext" || self.registered.contains(id)
    }

    pub(crate) fn associations(&self) -> &Associations {
        &self.associations
    }

    /// Monaco's `getLanguageIdByMimeType(mimeType)`.
    pub fn language_of_mime_type(&self, mime: &str) -> Option<&str> {
        self.mimes.get(mime).map(String::as_str)
    }

    /// Every registered language id, sorted.
    pub fn language_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.registered.iter().cloned().collect();
        ids.sort();
        ids
    }

    /// Monaco's lookup of an embedded language named in a rule: by name, then by MIME type, else as given.
    pub fn resolve_language_name(&self, name: &str) -> String {
        if let Some(id) = self.names.get(&name.to_lowercase()) {
            return id.clone();
        }
        if let Some(id) = self.mimes.get(name) {
            return id.clone();
        }
        name.to_string()
    }

    /// Whether a language has a tokenizer, when a model is in that language.
    pub fn has_tokenizer(&self, id: &str) -> Result<bool, MonarchError> {
        Ok((id == JSON && json_requested()) || self.language(id)?.is_some())
    }

    /// A number that changes when the tokens of an unchanged model may change: Monaco tokenizes a model again when
    /// a tokenizer it embeds arrives.
    pub(crate) fn generation(&self) -> u32 {
        u32::from(json_requested())
    }

    /// The dense key of a bracket text of a language.
    pub(crate) fn bracket_key(&self, language_id: &str, text: &str) -> u32 {
        let mut keys = self.bracket_keys.borrow_mut();
        let next = keys.len() as u32;
        *keys
            .entry(format!("{language_id}:::{text}"))
            .or_insert(next)
    }

    /// Whether a line is too long for the tokenizer, which then answers one token with no brackets.
    pub(crate) fn is_too_long(&self, language_id: &str, length: usize) -> bool {
        language_id != JSON && length >= DEFAULT_MAX_TOKENIZATION_LINE_LENGTH
    }

    /// `getInitialState` of an embedded language, or `None` (`NullState`) when it has no tokenizer.
    fn initial_state_of(&self, id: &str) -> Result<Option<Box<LineState>>, MonarchError> {
        Ok(if self.has_tokenizer(id)? {
            Some(Box::new(self.initial_state_for(id)?))
        } else {
            None
        })
    }

    /// The state an embedded region goes on with, or `None` when its language has no tokenizer.
    fn embedded_state(&self, emb: &Embedded) -> Result<Option<LineState>, MonarchError> {
        let initial = self.initial_state_of(&emb.language_id)?;
        Ok(initial.map(|initial| match &emb.state {
            Some(state) => (**state).clone(),
            None => *initial,
        }))
    }

    /// `getInitialState` of a language by id: its tokenizer's state, or `NullState` when it has no tokenizer.
    pub fn initial_state_for(&self, language_id: &str) -> Result<LineState, MonarchError> {
        if language_id == JSON && json_requested() {
            return Ok(LineState::from_json(JsonState::default()));
        }
        Ok(match self.language(language_id)? {
            Some(l) => l.initial_state(),
            None => LineState::null(),
        })
    }

    /// `LanguageIdCodec.encodeLanguageId`: `plaintext` is 1, the other registered languages follow in
    /// registration order, and a language that is not registered is 0.
    pub fn encode_language_id(&self, language_id: &str) -> u32 {
        if language_id == "plaintext" {
            return 1;
        }
        self.encoded_ids.get(language_id).copied().unwrap_or(0)
    }

    /// `LanguageIdCodec.decodeLanguageId`.
    pub fn decode_language_id(&self, language_id: u32) -> String {
        match language_id {
            0 => "vs.editor.nullLanguage".to_string(),
            1 => "plaintext".to_string(),
            n => self
                .order
                .iter()
                .filter(|id| *id != "plaintext")
                .nth(n as usize - 2)
                .cloned()
                .unwrap_or_else(|| "vs.editor.nullLanguage".to_string()),
        }
    }

    /// Tokenizes one line in a language, as a model does: the classic tokens, the seams an embedded region
    /// left between them, and the end state. A language with no tokenizer gives one empty token, as Monaco's
    /// `nullTokenize`, and keeps the state.
    pub fn tokenize_line(
        &self,
        language_id: &str,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
    ) -> Result<(Vec<Token>, Vec<usize>, LineState), MonarchError> {
        if language_id == JSON && json_requested() {
            let json = state.json.clone().unwrap_or_default();
            let (tokens, end) = json_tokens::tokenize(line, &json);
            return Ok((tokens, Vec::new(), LineState::from_json(end)));
        }
        match self.language(language_id)? {
            Some(lexer) => {
                let r = lexer.tokenize(
                    self,
                    line,
                    has_eol,
                    state,
                    DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
                )?;
                Ok((r.tokens, r.seams, r.end_state))
            }
            None => Ok((
                vec![Token {
                    offset: 0,
                    token_type: String::new(),
                    language: language_id.to_string(),
                }],
                Vec::new(),
                state.clone(),
            )),
        }
    }

    /// Tokenizes one line in a language as encoded tokens, as a model does: start offset and metadata pairs.
    /// A language with no tokenizer gives `nullTokenizeEncoded`, and keeps the state.
    pub fn tokenize_line_encoded(
        &self,
        language_id: &str,
        line: &[u16],
        has_eol: bool,
        state: &LineState,
        theme: &Rc<TokenTheme>,
    ) -> Result<(Vec<u32>, LineState), MonarchError> {
        if language_id == JSON && json_requested() {
            // The JSON tokenizer is a classic tokens provider, which Monaco adapts with
            // `TokenizationSupportAdapter._toBinaryTokens`.
            let json = state.json.clone().unwrap_or_default();
            let (tokens, end) = json_tokens::tokenize(line, &json);
            let encoded = self.encode_language_id(language_id);
            let mut out: Vec<u32> = Vec::new();
            let mut previous_start = 0usize;
            for (i, token) in tokens.iter().enumerate() {
                let metadata =
                    theme.match_token(encoded, &token.token_type) | BALANCED_BRACKETS_MASK;
                if out.last() == Some(&metadata) {
                    continue;
                }
                let start = if i == 0 {
                    0
                } else {
                    token.offset.max(previous_start)
                };
                out.push(start as u32);
                out.push(metadata);
                previous_start = start;
            }
            return Ok((out, LineState::from_json(end)));
        }
        match self.language(language_id)? {
            Some(lexer) => {
                let r = lexer.tokenize_encoded(
                    self,
                    line,
                    has_eol,
                    state,
                    DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
                    theme,
                )?;
                Ok((r.tokens, r.end_state))
            }
            None => Ok((
                vec![
                    0,
                    self.encode_language_id(language_id) | DEFAULT_METADATA,
                ],
                state.clone(),
            )),
        }
    }

    /// `monaco.editor.tokenize(text, languageId)`: per line, the classic tokens.
    pub fn tokenize_text(
        &self,
        language_id: &str,
        text: &str,
    ) -> Result<Vec<Vec<Token>>, MonarchError> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut state = self.initial_state_for(language_id)?;
        let mut out = Vec::new();
        for line in text.split('\n') {
            let units: Vec<u16> = line.encode_utf16().collect();
            let (tokens, _, end) = self.tokenize_line(language_id, &units, true, &state)?;
            out.push(tokens);
            state = end;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(def: &str, line: &str) -> Vec<Token> {
        let json: Value = serde_json::from_str(def).unwrap();
        let lexer = compile("test", &json).unwrap();
        let units: Vec<u16> = line.encode_utf16().collect();
        lexer
            .tokenize(
                &Registry::empty(),
                &units,
                true,
                &lexer.initial_state(),
                DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
            )
            .unwrap()
            .tokens
    }

    #[test]
    fn simple_words_and_numbers() {
        let def = r#"{"tokenizer":{"root":[[{"$re":"[a-z]+","flags":""},"identifier"],[{"$re":"\\d+","flags":""},"number"],[{"$re":"\\s+","flags":""},"white"]]}}"#;
        let t = lex(def, "abc 12");
        let types: Vec<(usize, &str)> = t
            .iter()
            .map(|t| (t.offset, t.token_type.as_str()))
            .collect();
        assert_eq!(
            types,
            vec![
                (0, "identifier.test"),
                (3, "white.test"),
                (4, "number.test")
            ]
        );
    }

    #[test]
    fn cases_keywords_and_brackets() {
        let def = r#"{"keywords":["if","else"],"tokenizer":{"root":[[{"$re":"[a-z]+","flags":""},{"cases":{"@keywords":"keyword","@default":"identifier"}}],[{"$re":"[{}]","flags":""},"@brackets"]]}}"#;
        let t = lex(def, "if x{");
        let types: Vec<&str> = t.iter().map(|t| t.token_type.as_str()).collect();
        assert_eq!(
            types,
            vec![
                "keyword.test",
                "source.test",
                "identifier.test",
                "delimiter.curly.test"
            ]
        );
    }

    #[test]
    fn empty_line_is_tokenized_and_no_progress_is_an_error() {
        let json: Value =
            serde_json::from_str(r#"{"tokenizer":{"root":[[{"$re":"x*","flags":""},"a"]]}}"#)
                .unwrap();
        let lexer = compile("test", &json).unwrap();
        let r = lexer.tokenize(
            &Registry::empty(),
            &[b'y' as u16],
            true,
            &lexer.initial_state(),
            DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
        );
        assert!(matches!(r, Err(MonarchError::Definition(m)) if m.contains("no progress")));
    }

    #[test]
    fn bundled_definitions_load() {
        let reg = Registry::bundled().unwrap();
        let ok = reg.language("html").unwrap().is_some();
        assert!(ok);
        assert!(reg.language("freemarker2").unwrap().is_some());
        assert!(reg.is_registered("json"));
        assert!(reg.language("json").unwrap().is_none());
        assert!(!reg.is_registered("no-such-language"));
    }
    #[test]
    fn language_ids_are_numbered_in_registration_order() {
        let reg = Registry::bundled().unwrap();
        assert_eq!(reg.encode_language_id("plaintext"), 1);
        assert_eq!(reg.encode_language_id("json"), 2);
        assert_eq!(reg.encode_language_id("abap"), 3);
        assert_eq!(reg.encode_language_id("javascript"), 37);
        assert_eq!(reg.encode_language_id("no-such-language"), 0);
        assert_eq!(reg.decode_language_id(1), "plaintext");
        assert_eq!(reg.decode_language_id(2), "json");
        assert_eq!(reg.decode_language_id(3), "abap");
        assert_eq!(reg.decode_language_id(0), "vs.editor.nullLanguage");
        let json = reg.encode_language_id("json");
        assert_eq!(reg.decode_language_id(json), "json");
    }
}
