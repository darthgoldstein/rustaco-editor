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

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::js_regex::Regex;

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
            if chars[i] == '@' {
                // An `@attr` reference, with \w+ after the '@'.
                let mut j = i + 1;
                while j < chars.len() && is_word_char(chars[j]) {
                    j += 1;
                }
                if j > i + 1 {
                    let attr: String = chars[i + 1..j].iter().collect();
                    if let Some(v) = lexer.attr_string(&attr) {
                        out.push_str(&v);
                    }
                    i = j;
                    continue;
                }
            }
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
    Static(Regex),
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
        Ok(re) => Ok(RuleRegex::Static(re)),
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
            RuleRegex::Static(re) => Ok(re.clone()),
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
                    RuleRegex::Static(re) => re,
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
                RuleRegex::Static(re) => GuardTester::Regex(RuleRegex::Static(re)),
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
    Cases(Vec<(Option<Guard>, CaseKind, Rc<Action>)>),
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
            Ok(Rc::new(Action::Cases(list)))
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

/// The state carried from one line to the next.
#[derive(Clone, Debug)]
pub struct LineState {
    pub stack: Rc<StackElement>,
}

/// One classic token: its start offset and its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub offset: usize,
    pub token_type: String,
    pub language: String,
}

pub struct TokenizeResult {
    pub tokens: Vec<Token>,
    pub end_state: LineState,
}

impl Lexer {
    /// Monaco's `getInitialState`.
    pub fn initial_state(&self) -> LineState {
        LineState {
            stack: StackElement::root(&self.start),
        }
    }

    /// Monaco's classic `tokenize(line, hasEOL, lineState)`.
    pub fn tokenize(
        &self,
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
                end_state: state.clone(),
            });
        }
        let mut collector = Collector {
            tokens: Vec::new(),
            last: None,
            language: self.language_id.clone(),
        };
        let end = self.my_tokenize(line, has_eol, state, 0, &mut collector)?;
        Ok(TokenizeResult {
            tokens: collector.tokens,
            end_state: end,
        })
    }

    fn my_tokenize(
        &self,
        line_without_lf: &[u16],
        has_eol: bool,
        state: &LineState,
        offset_delta: usize,
        out: &mut Collector,
    ) -> Result<LineState, MonarchError> {
        let line_without_lf_len = line_without_lf.len();
        let line: Vec<u16> = if has_eol && self.include_lf {
            let mut v = line_without_lf.to_vec();
            v.push(b'\n' as u16);
            v
        } else {
            line_without_lf.to_vec()
        };
        let line_len = line.len();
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
                let rules = match find_rules(self, &state_name) {
                    Some(r) => r,
                    None => {
                        return err(
                            self,
                            &format!("tokenizer state is not defined: {state_name}"),
                        )
                    }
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
            while let Action::Cases(list) = &*action {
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
            enum Res {
                Token(String),
                Group(Vec<Rc<Action>>),
            }
            let mut result: Res = match &*action {
                Action::Str(s) => Res::Token(s.clone()),
                Action::Group(list) => Res::Group(list.clone()),
                Action::Obj(o) => {
                    let token = if o.token_subst {
                        substitute_matches(self, &o.token, &matched_v, &matches_v, &state_name)
                    } else {
                        o.token.clone()
                    };
                    if o.next_embedded.is_some() {
                        return Err(MonarchError::EmbeddedNotPorted);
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
                            return err(self, &format!("trying to switch to a state '{next_state}' that is undefined in rule: {rule_name}"));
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
                                    return err(self, &format!("trying to set a next state '{next_state}' that is undefined in rule: {rule_name}"));
                                }
                                stack = stack.push(&next_state);
                            }
                        }
                    }
                    // `log` writes to the console only; it has no effect on the tokens.
                    Res::Token(token)
                }
                Action::Cases(_) => unreachable!("cases were resolved above"),
            };
            if let Res::Group(list) = &result {
                if group_matching
                    .as_ref()
                    .is_some_and(|g| !g.groups.is_empty())
                {
                    return err(self, &format!("groups cannot be nested: {rule_name}"));
                }
                if matches_v.len() != list.len() + 1 {
                    return err(self, &format!("matched number of groups does not match the number of actions in rule: {rule_name}"));
                }
                let mut total = 0usize;
                for m in matches_v.iter().skip(1) {
                    match m {
                        Some(u) => total += u.len(),
                        None => {
                            return err(
                                self,
                                "TypeError: cannot read properties of undefined (reading 'length')",
                            )
                        }
                    }
                }
                if total != matched_v.len() {
                    return err(self, &format!("with groups, all characters should be matched in consecutive groups in rule: {rule_name}"));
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
                pos -= matched_v.len();
                continue;
            }
            let Res::Token(mut token_result) =
                std::mem::replace(&mut result, Res::Token(String::new()))
            else {
                unreachable!();
            };
            let mut matched_v = matched_v;
            if token_result == "@rematch" {
                pos -= matched_v.len();
                matched_v = Vec::new();
                token_result = String::new();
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
                out.emit(pos0 + offset_delta, token_type);
            }
        }
        Ok(LineState { stack })
    }
}

struct GroupMatching {
    rule_name: String,
    matches: Matches,
    groups: Vec<(Rc<Action>, Option<Vec<u16>>)>,
}

/// The classic collector: a token is skipped when it has the same type as the one before it.
struct Collector {
    tokens: Vec<Token>,
    last: Option<String>,
    language: String,
}

impl Collector {
    fn emit(&mut self, offset: usize, token_type: String) {
        if self.last.as_deref() == Some(token_type.as_str()) {
            return;
        }
        self.last = Some(token_type.clone());
        self.tokens.push(Token {
            offset,
            token_type,
            language: self.language.clone(),
        });
    }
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

/// The compiled definitions of every Monarch language in monaco-editor 0.58.0, from
/// `data/monarch-definitions.json` (written by `scripts/gen-monarch-definitions.cjs`).
pub fn bundled_definitions() -> Result<Map<String, Value>, String> {
    let text = include_str!("../data/monarch-definitions.json");
    let entries: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Map::new();
    for e in entries {
        let id = e
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or("entry without id")?
            .to_string();
        let language = e.get("language").cloned().ok_or("entry without language")?;
        out.insert(id, language);
    }
    Ok(out)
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
            &[b'y' as u16],
            true,
            &lexer.initial_state(),
            DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
        );
        assert!(matches!(r, Err(MonarchError::Definition(m)) if m.contains("no progress")));
    }

    #[test]
    fn bundled_definitions_load() {
        let defs = bundled_definitions().unwrap();
        assert!(defs.len() >= 70);
    }
}
