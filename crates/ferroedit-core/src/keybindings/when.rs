//! Monaco's `when` expressions (`ContextKeyExpr`, `contextkey.js`): reading one, whether it
//! holds against the context keys, and whether one implies another (which a removed
//! keybinding asks).

use serde_json::Value;

use crate::js_regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    True,
    False,
    Key(String),
    Not(Box<Expr>),
    Equals(String, String),
    NotEquals(String, String),
    /// `key =~ /pattern/flags`.
    Matches(String, String, String),
    In(String, String),
    NotIn(String, String),
    /// `key <op> number`, the number as written.
    Compare(String, &'static str, String),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Op(&'static str),
    Word(String),
    Quoted(String),
    Regex(String, String),
}

const OPERATORS: [&str; 11] = ["&&", "||", "==", "!=", "=~", ">=", "<=", "(", ")", "!", "<"];

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else { return Some(out) };
        if let Some(op) = OPERATORS.iter().chain([&">"]).find(|op| rest.starts_with(**op)) {
            out.push(Token::Op(op));
            rest = &rest[op.len()..];
        } else if first == '\'' {
            let end = rest[1..].find('\'')? + 1;
            out.push(Token::Quoted(rest[1..end].to_string()));
            rest = &rest[end + 1..];
        } else if first == '/' && matches!(out.last(), Some(Token::Op("=~"))) {
            let mut escaped = false;
            let mut class = false;
            let end = rest.char_indices().skip(1).find(|&(_, c)| {
                let closes = !escaped && !class && c == '/';
                if !escaped && (c == '[' || c == ']') {
                    class = c == '[';
                }
                escaped = !escaped && c == '\\';
                closes
            })?;
            let pattern = rest[1..end.0].to_string();
            rest = &rest[end.0 + 1..];
            let flags: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
            rest = &rest[flags.len()..];
            out.push(Token::Regex(pattern, flags));
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || "()!=<>&|'".contains(c))
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            out.push(Token::Word(rest[..end].to_string()));
            rest = &rest[end..];
        }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn eat(&mut self, op: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Op(o)) if *o == op);
        if found {
            self.at += 1;
        }
        found
    }

    fn or(&mut self) -> Option<Expr> {
        let mut terms = vec![self.and()?];
        while self.eat("||") {
            terms.push(self.and()?);
        }
        Some(if terms.len() == 1 { terms.pop()? } else { Expr::Or(terms) })
    }

    fn and(&mut self) -> Option<Expr> {
        let mut terms = vec![self.term()?];
        while self.eat("&&") {
            terms.push(self.term()?);
        }
        Some(if terms.len() == 1 { terms.pop()? } else { Expr::And(terms) })
    }

    fn term(&mut self) -> Option<Expr> {
        if self.eat("!") {
            return Some(Expr::Not(Box::new(self.term()?)));
        }
        if self.eat("(") {
            let inner = self.or()?;
            return self.eat(")").then_some(inner);
        }
        let Token::Word(key) = self.next()? else { return None };
        match key.as_str() {
            "true" => return Some(Expr::True),
            "false" => return Some(Expr::False),
            _ => {}
        }
        let value = |parser: &mut Parser| match parser.next() {
            Some(Token::Word(value)) | Some(Token::Quoted(value)) => Some(value),
            _ => None,
        };
        if self.eat("==") {
            return Some(match value(self)?.as_str() {
                "true" => Expr::Key(key),
                "false" => Expr::Not(Box::new(Expr::Key(key))),
                other => Expr::Equals(key, other.to_string()),
            });
        }
        if self.eat("!=") {
            return Some(match value(self)?.as_str() {
                "true" => Expr::Not(Box::new(Expr::Key(key))),
                "false" => Expr::Key(key),
                other => Expr::NotEquals(key, other.to_string()),
            });
        }
        if self.eat("=~") {
            let Token::Regex(pattern, flags) = self.next()? else { return None };
            return Some(Expr::Matches(key, pattern, flags));
        }
        for op in [">=", "<=", ">", "<"] {
            if self.eat(op) {
                return Some(Expr::Compare(key, op, value(self)?));
            }
        }
        match self.tokens.get(self.at) {
            Some(Token::Word(word)) if word == "in" => {
                self.at += 1;
                Some(Expr::In(key, value(self)?))
            }
            Some(Token::Word(word)) if word == "not" => {
                self.at += 1;
                match self.next() {
                    Some(Token::Word(word)) if word == "in" => Some(Expr::NotIn(key, value(self)?)),
                    _ => None,
                }
            }
            _ => Some(Expr::Key(key)),
        }
    }
}

/// `ContextKeyExpr.deserialize`: `None`, which always holds, for no text or text it cannot read.
pub fn parse(text: &str) -> Option<Expr> {
    let mut parser = Parser { tokens: tokens(text)?, at: 0 };
    let expr = parser.or()?;
    (parser.at == parser.tokens.len()).then_some(expr)
}

/// JavaScript's `Boolean(value)`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// JavaScript's `value == text`.
fn equals(value: &Value, text: &str) -> bool {
    match value {
        Value::String(s) => s == text,
        Value::Number(n) => text.trim().parse::<f64>().ok() == n.as_f64(),
        Value::Bool(b) => text.trim().parse::<f64>().ok() == Some(f64::from(u8::from(*b))),
        _ => false,
    }
}

/// JavaScript's `String(value)`; `null` stands for `undefined`.
fn text_of(value: &Value) -> String {
    match value {
        Value::Null => "undefined".to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(text_of).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

impl Expr {
    /// Whether the expression holds, `get` giving a context key's value (`null` for none).
    pub fn holds(&self, get: &dyn Fn(&str) -> Value) -> bool {
        match self {
            Expr::True => true,
            Expr::False => false,
            Expr::Key(key) => truthy(&get(key)),
            Expr::Not(inner) => !inner.holds(get),
            Expr::Equals(key, value) => equals(&get(key), value),
            Expr::NotEquals(key, value) => !equals(&get(key), value),
            Expr::Matches(key, pattern, flags) => {
                let pattern: Vec<u16> = pattern.encode_utf16().collect();
                let text: Vec<u16> = text_of(&get(key)).encode_utf16().collect();
                Regex::new(&pattern, flags).is_ok_and(|regex| regex.test(&text, 0))
            }
            Expr::In(key, list) => contains(&get(list), &get(key)),
            Expr::NotIn(key, list) => !contains(&get(list), &get(key)),
            Expr::Compare(key, op, number) => {
                let (Some(left), Ok(right)) =
                    (text_of(&get(key)).trim().parse::<f64>().ok(), number.parse::<f64>())
                else {
                    return false;
                };
                match *op {
                    ">" => left > right,
                    ">=" => left >= right,
                    "<" => left < right,
                    _ => left <= right,
                }
            }
            Expr::And(terms) => terms.iter().all(|term| term.holds(get)),
            Expr::Or(terms) => terms.iter().any(|term| term.holds(get)),
        }
    }

    /// `implies(self, other)`: whether `other` provably holds whenever `self` does.
    pub fn implies(&self, other: &Expr) -> bool {
        let all_in = |few: &[Expr], many: &[Expr]| few.iter().all(|term| many.contains(term));
        match (self, other) {
            (Expr::False, _) | (_, Expr::True) => true,
            (Expr::Or(a), Expr::Or(b)) => all_in(a, b),
            (Expr::Or(_), _) => false,
            (a, Expr::Or(b)) => b.iter().any(|term| a.implies(term)),
            (Expr::And(a), Expr::And(b)) => all_in(b, a),
            (Expr::And(a), b) => a.contains(b),
            (a, b) => a == b,
        }
    }
}

fn contains(source: &Value, item: &Value) -> bool {
    match source {
        Value::Array(items) => items.contains(item),
        Value::Object(map) => item.as_str().is_some_and(|key| map.contains_key(key)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn holds(text: &str) -> bool {
        let get = |key: &str| match key {
            "yes" => json!(true),
            "name" => json!("abc"),
            "count" => json!(3),
            "list" => json!(["abc", "d"]),
            _ => Value::Null,
        };
        parse(text).expect(text).holds(&get)
    }

    #[test]
    fn expressions() {
        assert!(holds("yes && !no"));
        assert!(holds("no || yes && name"));
        assert!(!holds("(no || yes) && no"));
        assert!(holds("name == 'abc' && name == abc && name != x && count == 3"));
        assert!(holds("yes == true && no == false && no != 'x'"));
        assert!(holds("name =~ /^A.c$/i && name =~ /[/b]/"));
        assert!(holds("count > 2 && count <= 3 && !(count < 3)"));
        assert!(holds("name in list && no not in list"));
        assert_eq!(parse("a &&"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn implication() {
        let p = |text| parse(text).expect("expression");
        assert!(p("a && b").implies(&p("a")));
        assert!(!p("a").implies(&p("a && b")));
        assert!(p("a").implies(&p("a || b")));
        assert!(p("a || b").implies(&p("b || a || c")));
    }
}
