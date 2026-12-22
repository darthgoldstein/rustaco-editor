//! The parts of a language configuration that decide what Enter does (`supports/onEnter.js`): the enter rules
//! from `onEnterRules`, and the bracket pairs that drive the indent-outdent and indent cases.
//!
//! The configuration is read from the JSON `conf` object of a bundled language definition. Monaco builds its
//! `OnEnterSupport` only when the configuration has `brackets`, `indentationRules` or `onEnterRules`, so a
//! language without any of them has no support at all and `onEnter` never answers.

use serde_json::Value;

use crate::js_regex::Regex;

/// Monaco's `EditorAutoIndentStrategy` levels, as the numbers `onEnter` compares against.
pub mod auto_indent {
    pub const NONE: u8 = 0;
    pub const KEEP: u8 = 1;
    pub const BRACKETS: u8 = 2;
    pub const ADVANCED: u8 = 3;
    pub const FULL: u8 = 4;
}

/// Monaco's `IndentAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentAction {
    None = 0,
    Indent = 1,
    IndentOutdent = 2,
    Outdent = 3,
}

impl IndentAction {
    fn from_number(n: i64) -> Result<IndentAction, String> {
        Ok(match n {
            0 => IndentAction::None,
            1 => IndentAction::Indent,
            2 => IndentAction::IndentOutdent,
            3 => IndentAction::Outdent,
            other => return Err(format!("unknown indent action {other}")),
        })
    }
}

/// Monaco's `EnterAction`: what the editor does on Enter. `append_text` and `remove_text` are the optional
/// extras an enter rule can carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnterAction {
    pub indent_action: IndentAction,
    pub append_text: Option<String>,
    pub remove_text: Option<usize>,
}

/// One entry of `onEnterRules`. A missing pattern matches anything, as in `onEnter.js`.
pub struct EnterRule {
    before_text: Option<Regex>,
    after_text: Option<Regex>,
    previous_line_text: Option<Regex>,
    action: EnterAction,
}

/// One bracket pair, with the two patterns `OnEnterSupport` builds from it.
pub struct Bracket {
    open: Regex,
    close: Regex,
}

/// The enter-related part of a language configuration.
pub struct EnterSupport {
    brackets: Vec<Bracket>,
    rules: Vec<EnterRule>,
}

/// The characters `escapeRegExpCharacters` escapes.
pub(crate) fn escape_regexp(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '{' | '}' | '*' | '+' | '?' | '|' | '^' | '$' | '.' | '[' | ']' | '(' | ')'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `\w` in a non-Unicode pattern: ASCII letters, digits and underscore. Monaco tests this with `\B` on one
/// character, which is the same test.
pub(crate) fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn compile(source: &str) -> Result<Regex, String> {
    let units: Vec<u16> = source.encode_utf16().collect();
    Regex::new(&units, "").map_err(|e| e.0)
}

/// Monaco's `_createOpenBracketRegExp`: the bracket, a word boundary before it when it starts with a word
/// character, and the end of the text after optional whitespace.
fn open_bracket_regex(bracket: &str) -> Result<Regex, String> {
    let mut source = String::new();
    if bracket.chars().next().is_some_and(is_word_char) {
        source.push_str("\\b");
    }
    source.push_str(&escape_regexp(bracket));
    source.push_str("\\s*$");
    compile(&source)
}

/// Monaco's `_createCloseBracketRegExp`: the start of the text after optional whitespace, the bracket, and a
/// word boundary after it when it ends with a word character.
fn close_bracket_regex(bracket: &str) -> Result<Regex, String> {
    let mut source = String::from("^\\s*");
    source.push_str(&escape_regexp(bracket));
    if bracket.chars().last().is_some_and(is_word_char) {
        source.push_str("\\b");
    }
    compile(&source)
}

/// Reads a `{"$re": source, "flags": flags}` value as the regular expression Monaco stored.
fn read_regex(value: &Value) -> Result<Regex, String> {
    let source = value
        .get("$re")
        .and_then(Value::as_str)
        .ok_or("expected a regular expression object")?;
    let flags = value.get("flags").and_then(Value::as_str).unwrap_or("");
    let units: Vec<u16> = source.encode_utf16().collect();
    Regex::new(&units, flags).map_err(|e| e.0)
}

pub(crate) fn read_optional_regex(object: &Value, key: &str) -> Result<Option<Regex>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => read_regex(v).map(Some),
    }
}

fn read_action(value: &Value) -> Result<EnterAction, String> {
    let indent_action = match value.get("indentAction") {
        None | Some(Value::Null) => IndentAction::None,
        Some(v) => IndentAction::from_number(v.as_i64().ok_or("indentAction is not a number")?)?,
    };
    let append_text = value
        .get("appendText")
        .and_then(Value::as_str)
        .map(str::to_string);
    let remove_text = value
        .get("removeText")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    Ok(EnterAction {
        indent_action,
        append_text,
        remove_text,
    })
}

impl EnterSupport {
    /// Builds the enter support from a language's `conf` object, or `None` when Monaco would build none.
    pub fn from_conf(conf: &Value) -> Result<Option<EnterSupport>, String> {
        let has = |key: &str| {
            conf.get(key)
                .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
        };
        if !(has("brackets") || has("indentationRules") || has("onEnterRules")) {
            return Ok(None);
        }
        let pairs: Vec<(String, String)> = match conf.get("brackets") {
            Some(Value::Array(list)) => list
                .iter()
                .map(|pair| {
                    let open = pair
                        .get(0)
                        .and_then(Value::as_str)
                        .ok_or("bracket without open")?;
                    let close = pair
                        .get(1)
                        .and_then(Value::as_str)
                        .ok_or("bracket without close")?;
                    Ok((open.to_string(), close.to_string()))
                })
                .collect::<Result<_, String>>()?,
            _ if !has("brackets") => vec![
                ("(".into(), ")".into()),
                ("{".into(), "}".into()),
                ("[".into(), "]".into()),
            ],
            _ => Vec::new(),
        };
        let mut brackets = Vec::with_capacity(pairs.len());
        for (open, close) in &pairs {
            brackets.push(Bracket {
                open: open_bracket_regex(open)?,
                close: close_bracket_regex(close)?,
            });
        }
        let mut rules = Vec::new();
        if let Some(Value::Array(list)) = conf.get("onEnterRules") {
            for rule in list {
                let before_text = read_optional_regex(rule, "beforeText")?;
                rules.push(EnterRule {
                    before_text,
                    after_text: read_optional_regex(rule, "afterText")?,
                    previous_line_text: read_optional_regex(rule, "previousLineText")?,
                    action: read_action(rule.get("action").ok_or("enter rule without action")?)?,
                });
            }
        }
        Ok(Some(EnterSupport { brackets, rules }))
    }

    /// Monaco's `OnEnterSupport.onEnter`. Texts are UTF-16: the previous line, the text before the caret on the
    /// line, and the text after it.
    pub fn on_enter(
        &self,
        auto_indent: u8,
        previous_line: &[u16],
        before: &[u16],
        after: &[u16],
    ) -> Option<EnterAction> {
        if auto_indent >= auto_indent::ADVANCED {
            for rule in &self.rules {
                let matches =
                    |re: &Option<Regex>, text: &[u16]| re.as_ref().is_none_or(|r| r.test(text, 0));
                if matches(&rule.before_text, before)
                    && matches(&rule.after_text, after)
                    && matches(&rule.previous_line_text, previous_line)
                {
                    return Some(rule.action.clone());
                }
            }
        }
        if auto_indent >= auto_indent::BRACKETS {
            if !before.is_empty() && !after.is_empty() {
                for bracket in &self.brackets {
                    if bracket.open.test(before, 0) && bracket.close.test(after, 0) {
                        return Some(EnterAction {
                            indent_action: IndentAction::IndentOutdent,
                            append_text: None,
                            remove_text: None,
                        });
                    }
                }
            }
            if !before.is_empty() {
                for bracket in &self.brackets {
                    if bracket.open.test(before, 0) {
                        return Some(EnterAction {
                            indent_action: IndentAction::Indent,
                            append_text: None,
                            remove_text: None,
                        });
                    }
                }
            }
        }
        None
    }
}

/// `createBracketOrRegExp`'s piece for one bracket text: word boundaries when it is only word characters and
/// spaces, and every character escaped.
pub(crate) fn bracket_piece(text: &str) -> String {
    let words = !text.is_empty() && text.chars().all(|c| is_word_char(c) || c == ' ');
    let escaped = escape_regexp(text);
    if words {
        format!("\\b{escaped}\\b")
    } else {
        escaped
    }
}

/// `LanguageBracketsConfiguration.getBracketRegExp({ global: true })`: one pattern that matches any bracket
/// text of the configuration, in the order Monaco collects them. `None` when the language has no brackets.
pub fn bracket_regex(conf: &Value) -> Result<Option<Regex>, String> {
    let pairs_of = |key: &str| -> Option<Vec<(String, String)>> {
        match conf.get(key) {
            Some(Value::Array(list)) => Some(
                list.iter()
                    .filter_map(|pair| {
                        let open = pair.get(0)?.as_str()?;
                        let close = pair.get(1)?.as_str()?;
                        (!open.is_empty() && !close.is_empty())
                            .then(|| (open.to_string(), close.to_string()))
                    })
                    .collect(),
            ),
            _ => None,
        }
    };
    let brackets = pairs_of("brackets").unwrap_or_default();
    // Monaco keeps the opening and closing texts in two maps, each with unique keys, and joins them.
    let mut opening: Vec<String> = Vec::new();
    let mut closing: Vec<String> = Vec::new();
    let add = |list: &mut Vec<String>, text: &str| {
        if !list.iter().any(|p| p == text) {
            list.push(text.to_string());
        }
    };
    for (open, close) in &brackets {
        add(&mut opening, open);
        add(&mut closing, close);
    }
    // Colorized pairs default to the bracket pairs without `<>`, and add keys only when given.
    let colorized = pairs_of("colorizedBracketPairs").unwrap_or_else(|| {
        brackets
            .iter()
            .filter(|(o, c)| !(o == "<" && c == ">"))
            .cloned()
            .collect()
    });
    for (open, close) in &colorized {
        add(&mut opening, open);
        add(&mut closing, close);
    }
    let pieces: Vec<String> = opening.into_iter().chain(closing).collect();
    if pieces.is_empty() {
        return Ok(None);
    }
    let source = format!(
        "({})",
        pieces
            .iter()
            .map(|p| bracket_piece(p))
            .collect::<Vec<_>>()
            .join(")|(")
    );
    let units: Vec<u16> = source.encode_utf16().collect();
    Regex::new(&units, "gi").map(Some).map_err(|e| e.0)
}

/// Monaco's `IndentRulesSupport`: the patterns of `indentationRules`.
pub struct IndentRules {
    increase: Option<Regex>,
    decrease: Option<Regex>,
    indent_next_line: Option<Regex>,
    unindented: Option<Regex>,
}

/// `IndentConsts` bits of `getIndentMetadata`.
pub mod indent_mask {
    pub const INCREASE: u8 = 1;
    pub const DECREASE: u8 = 2;
    pub const INDENT_NEXT_LINE: u8 = 4;
    pub const UNINDENT: u8 = 8;
}

impl IndentRules {
    /// The indentation rules of a `conf` object, or `None` when it has none.
    pub fn from_conf(conf: &Value) -> Result<Option<IndentRules>, String> {
        let Some(rules) = conf.get("indentationRules").filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        Ok(Some(IndentRules {
            increase: read_optional_regex(rules, "increaseIndentPattern")?,
            decrease: read_optional_regex(rules, "decreaseIndentPattern")?,
            indent_next_line: read_optional_regex(rules, "indentNextLinePattern")?,
            unindented: read_optional_regex(rules, "unIndentedLinePattern")?,
        }))
    }

    fn matches(re: &Option<Regex>, text: &[u16]) -> bool {
        re.as_ref().is_some_and(|r| r.test(text, 0))
    }

    pub fn should_increase(&self, text: &[u16]) -> bool {
        Self::matches(&self.increase, text)
    }

    pub fn should_decrease(&self, text: &[u16]) -> bool {
        Self::matches(&self.decrease, text)
    }

    pub fn should_indent_next_line(&self, text: &[u16]) -> bool {
        Self::matches(&self.indent_next_line, text)
    }

    pub fn should_ignore(&self, text: &[u16]) -> bool {
        Self::matches(&self.unindented, text)
    }

    /// `getIndentMetadata`: the `indent_mask` bits of a line's text.
    pub fn indent_metadata(&self, text: &[u16]) -> u8 {
        let mut ret = 0;
        if self.should_increase(text) {
            ret += indent_mask::INCREASE;
        }
        if self.should_decrease(text) {
            ret += indent_mask::DECREASE;
        }
        if self.should_indent_next_line(text) {
            ret += indent_mask::INDENT_NEXT_LINE;
        }
        if self.should_ignore(text) {
            ret += indent_mask::UNINDENT;
        }
        ret
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn support(conf: Value) -> EnterSupport {
        EnterSupport::from_conf(&conf).unwrap().unwrap()
    }

    #[test]
    fn no_support_without_the_relevant_keys() {
        assert!(
            EnterSupport::from_conf(&json!({"comments": {"lineComment": "#"}}))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn default_brackets_indent_after_an_open_bracket() {
        let s = support(json!({"onEnterRules": []}));
        let action = s
            .on_enter(auto_indent::BRACKETS, &[], &units("if (x) {"), &[])
            .unwrap();
        assert_eq!(action.indent_action, IndentAction::Indent);
        assert!(s
            .on_enter(auto_indent::KEEP, &[], &units("if (x) {"), &[])
            .is_none());
    }

    #[test]
    fn brackets_around_the_caret_outdent() {
        let s = support(json!({"brackets": [["{", "}"]]}));
        let action = s
            .on_enter(auto_indent::BRACKETS, &[], &units("{"), &units("}"))
            .unwrap();
        assert_eq!(action.indent_action, IndentAction::IndentOutdent);
    }

    #[test]
    fn word_brackets_use_boundaries() {
        let s = support(json!({"brackets": [["begin", "end"]]}));
        assert!(s
            .on_enter(auto_indent::BRACKETS, &[], &units("xbegin"), &[])
            .is_none());
        assert!(s
            .on_enter(auto_indent::BRACKETS, &[], &units("begin"), &[])
            .is_some());
        assert!(s
            .on_enter(auto_indent::BRACKETS, &[], &units("end"), &[])
            .is_none());
    }

    #[test]
    fn enter_rules_need_advanced_and_match_in_order() {
        let s = support(json!({"onEnterRules": [
            {"beforeText": {"$re": "^\\s*\\/\\*\\*(?!\\/)([^\\*]|\\*(?!\\/))*$", "flags": ""},
             "afterText": {"$re": "^\\s*\\*\\/$", "flags": ""},
             "action": {"indentAction": 2, "appendText": " * "}},
            {"beforeText": {"$re": "^\\s*\\/\\*\\*", "flags": ""},
             "action": {"indentAction": 1, "appendText": " * "}}
        ]}));
        let before = units("/**");
        let after = units(" */");
        assert!(s
            .on_enter(auto_indent::BRACKETS, &[], &before, &after)
            .is_none());
        let action = s
            .on_enter(auto_indent::ADVANCED, &[], &before, &after)
            .unwrap();
        assert_eq!(action.indent_action, IndentAction::IndentOutdent);
        assert_eq!(action.append_text.as_deref(), Some(" * "));
        let action = s
            .on_enter(auto_indent::ADVANCED, &[], &before, &[])
            .unwrap();
        assert_eq!(action.indent_action, IndentAction::Indent);
    }

    #[test]
    fn previous_line_rule_is_checked() {
        let s = support(json!({"onEnterRules": [
            {"beforeText": {"$re": ".*", "flags": ""},
             "previousLineText": {"$re": "^x$", "flags": ""},
             "action": {"indentAction": 3}}
        ]}));
        let action = s
            .on_enter(auto_indent::ADVANCED, &units("x"), &units("a"), &[])
            .unwrap();
        assert_eq!(action.indent_action, IndentAction::Outdent);
        assert!(s
            .on_enter(auto_indent::ADVANCED, &units("y"), &units("a"), &[])
            .is_none());
    }
}
