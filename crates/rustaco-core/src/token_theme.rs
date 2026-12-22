//! The part of a token's metadata that the theme decides: `TokenTheme` (`languages/supports/tokenization.js`)
//! with the token rules of the default theme `vs` (`standalone/common/themes.js`).
//!
//! It matters outside of colours because Monaco joins neighbouring tokens of equal metadata, and the bracket
//! tokenizer reads joined tokens as one text.

use std::cell::RefCell;
use std::collections::HashMap;

/// `(token, foreground, font style)`. An empty foreground or font style is not set by the rule.
const VS_RULES: &[(&str, &str, &str)] = &[
    ("invalid", "cd3131", ""),
    ("emphasis", "", "italic"),
    ("strong", "", "bold"),
    ("variable", "001188", ""),
    ("variable.predefined", "4864AA", ""),
    ("constant", "dd0000", ""),
    ("comment", "008000", ""),
    ("number", "098658", ""),
    ("number.hex", "3030c0", ""),
    ("regexp", "800000", ""),
    ("annotation", "808080", ""),
    ("type", "008080", ""),
    ("delimiter", "000000", ""),
    ("delimiter.html", "383838", ""),
    ("delimiter.xml", "0000FF", ""),
    ("tag", "800000", ""),
    ("tag.id.pug", "4F76AC", ""),
    ("tag.class.pug", "4F76AC", ""),
    ("meta.scss", "800000", ""),
    ("metatag", "e00000", ""),
    ("metatag.content.html", "FF0000", ""),
    ("metatag.html", "808080", ""),
    ("metatag.xml", "808080", ""),
    ("metatag.php", "", "bold"),
    ("key", "863B00", ""),
    ("string.key.json", "A31515", ""),
    ("string.value.json", "0451A5", ""),
    ("attribute.name", "FF0000", ""),
    ("attribute.value", "0451A5", ""),
    ("attribute.value.number", "098658", ""),
    ("attribute.value.unit", "098658", ""),
    ("attribute.value.html", "0000FF", ""),
    ("attribute.value.xml", "0000FF", ""),
    ("string", "A31515", ""),
    ("string.html", "0000FF", ""),
    ("string.sql", "FF0000", ""),
    ("string.yaml", "0451A5", ""),
    ("keyword", "0000FF", ""),
    ("keyword.json", "0451A5", ""),
    ("keyword.flow", "AF00DB", ""),
    ("keyword.flow.scss", "0000FF", ""),
    ("operator.scss", "666666", ""),
    ("operator.sql", "778899", ""),
    ("operator.swift", "666666", ""),
    ("predefined.sql", "C700C7", ""),
];

/// The colours of the rule for the empty token, which every other rule starts from.
const DEFAULT_FOREGROUND: &str = "000000";

/// Monaco's `toStandardTokenType`: the first of `comment`, `string`, `regex` or `regexp` that is a whole word of
/// the token type, with `\b` word boundaries on `\w` characters.
pub(crate) fn standard_token_type(token_type: &str) -> u8 {
    for word in token_type.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        match word {
            "comment" => return STD_COMMENT,
            "string" => return STD_STRING,
            "regex" | "regexp" => return STD_REGEX,
            _ => {}
        }
    }
    STD_OTHER
}

/// `StandardTokenType`: `Other`, `Comment`, `String`, `RegEx`.
pub(crate) const STD_OTHER: u8 = 0;
pub(crate) const STD_COMMENT: u8 = 1;
pub(crate) const STD_STRING: u8 = 2;
pub(crate) const STD_REGEX: u8 = 3;

/// The metadata of a token type without its language: the standard type, the foreground and the font style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Metadata {
    pub std: u8,
    foreground: &'static str,
    font: &'static str,
}

impl Metadata {
    /// The metadata of a line that has no tokens (`getDefaultMetadata`).
    pub(crate) const DEFAULT: Metadata = Metadata {
        std: STD_OTHER,
        foreground: DEFAULT_FOREGROUND,
        font: "",
    };
}

/// `TokenTheme.match(languageId, tokenType)`, without the language.
pub(crate) fn metadata(token_type: &str) -> Metadata {
    thread_local! {
        static CACHE: RefCell<HashMap<String, Metadata>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|cache| {
        if let Some(m) = cache.borrow().get(token_type) {
            return *m;
        }
        let m = compute(token_type);
        cache.borrow_mut().insert(token_type.to_string(), m);
        m
    })
}

/// The rules of every dotted prefix apply, the shortest first, as a walk down the theme's trie does.
fn compute(token_type: &str) -> Metadata {
    let mut m = Metadata {
        std: standard_token_type(token_type),
        ..Metadata::DEFAULT
    };
    let ends = token_type
        .char_indices()
        .filter(|(_, c)| *c == '.')
        .map(|(i, _)| i)
        .chain([token_type.len()]);
    for end in ends {
        let prefix = &token_type[..end];
        if let Some((_, foreground, font)) = VS_RULES.iter().find(|(t, _, _)| *t == prefix) {
            if !foreground.is_empty() {
                m.foreground = foreground;
            }
            if !font.is_empty() {
                m.font = font;
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deeper_rules_override_and_unknown_segments_keep_the_parent() {
        assert_eq!(metadata("keyword.flow.js").foreground, "AF00DB");
        assert_eq!(metadata("keyword.js"), metadata("keyword.operator.js"));
        assert_eq!(metadata("identifier.js"), metadata("delimiter.js"));
        assert_ne!(metadata("identifier.js"), metadata("delimiter.html"));
        assert_eq!(metadata("metatag.php").font, "bold");
        assert_eq!(metadata("metatag.php").foreground, "e00000");
    }

    #[test]
    fn standard_token_types_come_from_whole_words() {
        assert_eq!(standard_token_type("comment.doc"), STD_COMMENT);
        assert_eq!(standard_token_type("regexp.js"), STD_REGEX);
        assert_eq!(standard_token_type("substring"), STD_OTHER);
        assert_eq!(standard_token_type("a.string-b"), STD_STRING);
    }
}
