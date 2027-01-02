//! Language selectors and provider ordering: `languageSelector.js`,
//! `languageFeatureRegistry.js` and the glob matching of
//! `base/common/glob.js` that selector patterns (and language
//! `filenamePatterns`) use.
//!
//! A selector is the JSON the host passes: a string, an array of
//! selectors, or a filter object `{language, scheme, pattern,
//! exclusive, isBuiltin, hasAccessToAllModels, notebookType}` where
//! `pattern` is a glob string or a relative pattern `{base, pattern}`.
//! The candidate has no notebook, as in the standalone editor.

use std::cmp::Ordering;

use serde_json::Value;

use crate::js_regex::Regex;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

// -- glob.js -------------------------------------------------------------------

const PATH_REGEX: &str = "[/\\\\]";
const NO_PATH_REGEX: &str = "[^/\\\\]";

fn escape_regexp_characters(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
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

fn stars_to_regexp(star_count: usize, is_last_pattern: bool) -> String {
    match star_count {
        0 => String::new(),
        1 => format!("{NO_PATH_REGEX}*?"),
        _ => format!(
            "(?:{PATH_REGEX}|{NO_PATH_REGEX}+{PATH_REGEX}{})*?",
            if is_last_pattern {
                format!("|{PATH_REGEX}{NO_PATH_REGEX}+")
            } else {
                String::new()
            }
        ),
    }
}

fn split_glob_aware(pattern: &str, split_char: char) -> Vec<String> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let mut segments = Vec::new();
    let mut in_braces = false;
    let mut in_brackets = false;
    let mut cur = String::new();
    for char in pattern.chars() {
        match char {
            c if c == split_char && !in_braces && !in_brackets => {
                segments.push(std::mem::take(&mut cur));
                continue;
            }
            '{' => in_braces = true,
            '}' => in_braces = false,
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            _ => {}
        }
        cur.push(char);
    }
    if !cur.is_empty() {
        segments.push(cur);
    }
    segments
}

/// `parseRegExp` of `glob.js`: a glob as a regular expression source.
fn parse_glob_regexp(pattern: &str) -> String {
    if pattern.is_empty() {
        return String::new();
    }
    let mut regex = String::new();
    let segments = split_glob_aware(pattern, '/');
    if segments.iter().all(|segment| segment == "**") {
        regex = ".*".to_string();
    } else {
        let mut previous_was_glob_star = false;
        for (index, segment) in segments.iter().enumerate() {
            if segment == "**" {
                if previous_was_glob_star {
                    continue;
                }
                regex.push_str(&stars_to_regexp(2, index == segments.len() - 1));
            } else {
                let mut in_braces = false;
                let mut brace_val = String::new();
                let mut in_brackets = false;
                let mut bracket_val = String::new();
                for char in segment.chars() {
                    if char != '}' && in_braces {
                        brace_val.push(char);
                        continue;
                    }
                    if in_brackets && (char != ']' || bracket_val.is_empty()) {
                        let res = if char == '-' {
                            "-".to_string()
                        } else if (char == '^' || char == '!') && bracket_val.is_empty() {
                            "^".to_string()
                        } else if char == '/' {
                            String::new()
                        } else {
                            escape_regexp_characters(&char.to_string())
                        };
                        bracket_val.push_str(&res);
                        continue;
                    }
                    match char {
                        '{' => in_braces = true,
                        '[' => in_brackets = true,
                        '}' => {
                            let choices = split_glob_aware(&brace_val, ',');
                            let brace_regexp = format!(
                                "(?:{})",
                                choices
                                    .iter()
                                    .map(|choice| parse_glob_regexp(choice))
                                    .collect::<Vec<_>>()
                                    .join("|")
                            );
                            regex.push_str(&brace_regexp);
                            in_braces = false;
                            brace_val.clear();
                        }
                        ']' => {
                            regex.push_str(&format!("[{bracket_val}]"));
                            in_brackets = false;
                            bracket_val.clear();
                        }
                        '?' => regex.push_str(NO_PATH_REGEX),
                        '*' => regex.push_str(&stars_to_regexp(1, false)),
                        _ => regex.push_str(&escape_regexp_characters(&char.to_string())),
                    }
                }
                if index < segments.len() - 1
                    && (segments[index + 1] != "**" || index + 2 < segments.len())
                {
                    regex.push_str(PATH_REGEX);
                }
            }
            previous_was_glob_star = segment == "**";
        }
    }
    regex
}

/// The trivial-pattern shapes of `glob.js`, which match by suffix or
/// equality where the general regex would not (a `**/*.txt` pattern
/// matches a bare `a.txt`).
enum Trivial {
    /// `**/*.something`: ends-with.
    EndsWith(String),
    /// `**/something`: basename equality, or ends-with `/something`.
    Basename(String),
    /// `**/something/else`: equality or ends-with `/something/else`.
    PathEnds(String),
    /// `something/else`: equality.
    Equals(String),
}

fn is_trivial_word(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// The `T1`..`T5` checks of `parsePattern`, without exclusions
/// trimming (selector patterns never trim).
fn trivial(pattern: &str) -> Option<Trivial> {
    // T1: ^\*\*/\*\.[-\w.]+$
    if let Some(rest) = pattern.strip_prefix("**/*.") {
        if is_trivial_word(rest) {
            return Some(Trivial::EndsWith(format!(".{rest}")));
        }
    }
    // T3: {**/*.a,**/b,...} is handled by the caller splitting braces.
    // T2: ^\*\*/([-\w.]+)/?$
    if let Some(rest) = pattern.strip_prefix("**/") {
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if is_trivial_word(rest) {
            return Some(Trivial::Basename(rest.to_string()));
        }
        // T4: ^\*\*((/[-\w.]+)+)/?$, with the one slash at the end that is already off.
        if rest.split('/').all(is_trivial_word) {
            return Some(Trivial::PathEnds(rest.to_string()));
        }
    }
    // T5: ^([-\w.]+(/[-\w.]+)*)/?$
    let rest = pattern.strip_suffix('/').unwrap_or(pattern);
    if !rest.is_empty() && rest.split('/').all(is_trivial_word) {
        return Some(Trivial::Equals(rest.to_string()));
    }
    None
}

fn trivial_matches(trivial: &Trivial, path: &str, ignore_case: bool) -> bool {
    let eq = |a: &str, b: &str| {
        if ignore_case {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    // By bytes: the cut may fall inside a character of the path.
    let ends = |a: &str, b: &str| {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        a.len() >= b.len() && {
            let tail = &a[a.len() - b.len()..];
            if ignore_case { tail.eq_ignore_ascii_case(b) } else { tail == b }
        }
    };
    match trivial {
        Trivial::EndsWith(suffix) => ends(path, suffix),
        Trivial::Basename(base) => {
            eq(path, base) || ends(path, &format!("/{base}")) || ends(path, &format!("\\{base}"))
        }
        Trivial::PathEnds(target) => eq(path, target) || ends(path, &format!("/{target}")),
        Trivial::Equals(target) => eq(path, target),
    }
}

/// One parsed glob pattern (a string pattern, already trimmed).
fn glob_pattern_matches(pattern: &str, path: &str, ignore_case: bool) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    // T3: {**/*.txt,**/*.png} and friends.
    if pattern.starts_with('{') && pattern.ends_with('}') && pattern.len() > 1 {
        let inner = &pattern[1..pattern.len() - 1];
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.iter().all(|part| {
            part.strip_prefix("**/").is_some_and(|rest| {
                let rest = rest.strip_suffix('/').unwrap_or(rest);
                is_trivial_word(rest.strip_prefix('*').unwrap_or(rest))
            })
        }) {
            return parts
                .iter()
                .any(|part| glob_pattern_matches(part, path, ignore_case));
        }
    }
    if let Some(trivial) = trivial(pattern) {
        return trivial_matches(&trivial, path, ignore_case);
    }
    let source = format!("^{}$", parse_glob_regexp(pattern));
    let flags = if ignore_case { "i" } else { "" };
    match Regex::new(&units(&source), flags) {
        Ok(regex) => regex.test(&units(path), 0),
        Err(_) => false,
    }
}

/// `posix.normalize`, for a relative pattern's base.
pub fn normalize_path(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let mut joined = parts.join("/");
    if joined.is_empty() {
        return match (absolute, trailing) {
            (true, _) => "/",
            (false, true) => "./",
            (false, false) => ".",
        }
        .to_string();
    }
    // A slash at the end stays.
    if trailing {
        joined.push('/');
    }
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// `isEqualOrParent(base, parentCandidate, ignoreCase)` of
/// `extpath.js`, with the posix separator.
fn is_equal_or_parent(base: &str, parent_candidate: &str, ignore_case: bool) -> bool {
    if base == parent_candidate {
        return true;
    }
    if base.is_empty() || parent_candidate.is_empty() {
        return false;
    }
    let (base_owned, parent_owned);
    let (base, parent_candidate) = if base.contains("..") || parent_candidate.contains("..") {
        base_owned = normalize_path(base);
        parent_owned = normalize_path(parent_candidate);
        (base_owned.as_str(), parent_owned.as_str())
    } else {
        (base, parent_candidate)
    };
    if parent_candidate.len() > base.len() {
        return false;
    }
    if !ignore_case {
        // The candidate as a directory: equal paths do not count once they are normalized.
        return match parent_candidate.strip_suffix('/') {
            Some(_) => base.starts_with(parent_candidate),
            None => base.strip_prefix(parent_candidate).is_some_and(|rest| rest.starts_with('/')),
        };
    }
    if !base.as_bytes()[..parent_candidate.len()].eq_ignore_ascii_case(parent_candidate.as_bytes()) {
        return false;
    }
    if parent_candidate.len() == base.len() {
        return true;
    }
    let sep_offset = if parent_candidate.ends_with('/') {
        parent_candidate.len() - 1
    } else {
        parent_candidate.len()
    };
    base.as_bytes().get(sep_offset) == Some(&b'/')
}

/// `match(pattern, path)` of `glob.js` for a string pattern or a
/// relative pattern `{base, pattern}`. `ignore_case` is the glob
/// option; relative-pattern parent checks ignore case off Linux, as
/// Monaco's `parsePattern` defaults.
pub fn glob_matches(pattern: &Value, path: &str, ignore_case: bool, is_linux: bool) -> bool {
    match pattern {
        Value::String(pattern) => glob_pattern_matches(pattern, path, ignore_case),
        Value::Object(object) => {
            let (Some(base), Some(inner)) = (
                object.get("base").and_then(Value::as_str),
                object.get("pattern").and_then(Value::as_str),
            ) else {
                return false;
            };
            if !is_equal_or_parent(path, base, !is_linux) {
                return false;
            }
            let rest = path.get(base.len().min(path.len())..).unwrap_or_default();
            let rest = rest.trim_start_matches('/');
            glob_pattern_matches(inner, rest, ignore_case)
        }
        _ => false,
    }
}

// -- languageSelector.js --------------------------------------------------------

/// `score` of `languageSelector.js` for one selector against a
/// candidate URI (scheme and fsPath) and language. The candidate has
/// no notebook, as in the standalone editor.
pub fn selector_score(
    selector: &Value,
    scheme: &str,
    fs_path: &str,
    language: &str,
    synchronized: bool,
    is_linux: bool,
) -> i64 {
    if let Some(filters) = selector.as_array() {
        let mut ret = 0;
        for filter in filters {
            let value = selector_score(filter, scheme, fs_path, language, synchronized, is_linux);
            if value == 10 {
                return value;
            }
            ret = ret.max(value);
        }
        return ret;
    }
    if let Some(selector) = selector.as_str() {
        if !synchronized {
            return 0;
        }
        if selector == "*" {
            return 5;
        }
        return if selector == language { 10 } else { 0 };
    }
    if !selector.is_object() {
        return 0;
    }
    let has_access = selector
        .get("hasAccessToAllModels")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !synchronized && !has_access {
        return 0;
    }
    let mut ret = 0;
    if let Some(want) = selector.get("scheme").and_then(Value::as_str) {
        if want == scheme {
            ret = 10;
        } else if want == "*" {
            ret = 5;
        } else {
            return 0;
        }
    }
    if let Some(want) = selector.get("language").and_then(Value::as_str) {
        if want == language {
            ret = 10;
        } else if want == "*" {
            ret = ret.max(5);
        } else {
            return 0;
        }
    }
    if selector.get("notebookType").is_some() {
        // No notebook candidate in the standalone editor.
        return 0;
    }
    if let Some(pattern) = selector.get("pattern") {
        let pattern = match pattern {
            Value::Object(object) => {
                // The base is normalized before matching against fsPath.
                let mut object = object.clone();
                if let Some(base) = object.get("base").and_then(Value::as_str) {
                    let base = normalize_path(base);
                    object.insert("base".to_string(), Value::String(base));
                }
                Value::Object(object)
            }
            other => other.clone(),
        };
        let exact = pattern.as_str().is_some_and(|pattern| pattern == fs_path);
        if exact || glob_matches(&pattern, fs_path, false, is_linux) {
            ret = 10;
        } else {
            return 0;
        }
    }
    ret
}

fn is_exclusive(selector: &Value) -> bool {
    if selector.is_string() {
        return false;
    }
    if let Some(filters) = selector.as_array() {
        return filters.iter().all(is_exclusive);
    }
    selector
        .get("exclusive")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn is_builtin_selector(selector: &Value) -> bool {
    if selector.is_string() {
        return false;
    }
    if let Some(filters) = selector.as_array() {
        return filters.iter().any(is_builtin_selector);
    }
    selector
        .get("isBuiltin")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

// -- languageFeatureRegistry.js -------------------------------------------------

/// `LanguageFeatureRegistry._updateScores` + `_compareByScoreAndTime`
/// over entries `{selector, time}` in their current registry order:
/// the new registry order (indices into the input) and the score of
/// each entry. An exclusive selector that matches zeroes every other
/// entry and scores 1000; the scan stops there, so a later exclusive
/// entry keeps its initial score of -1 in Monaco and sorts last —
/// here it keeps 0 and the stable sort by time decides, which is the
/// same order among the zero-scored entries Monaco leaves unsorted
/// relative to each other only when their times also tie, which they
/// never do.
pub fn order_entries(
    entries: &[Value],
    scheme: &str,
    fs_path: &str,
    language: &str,
    synchronized: bool,
    is_linux: bool,
) -> (Vec<usize>, Vec<i64>) {
    let mut scores = vec![0i64; entries.len()];
    for (index, entry) in entries.iter().enumerate() {
        let selector = entry.get("selector").cloned().unwrap_or(Value::Null);
        scores[index] = selector_score(&selector, scheme, fs_path, language, synchronized, is_linux);
        if is_exclusive(&selector) && scores[index] > 0 {
            for score in scores.iter_mut() {
                *score = 0;
            }
            scores[index] = 1000;
            break;
        }
    }
    let time = |index: usize| entries[index].get("time").and_then(Value::as_f64).unwrap_or(0.0) as i64;
    let builtin = |index: usize| {
        is_builtin_selector(&entries[index].get("selector").cloned().unwrap_or(Value::Null))
    };
    let mut order: Vec<usize> = (0..entries.len()).collect();
    // The registry sorts its entries in place; the sort is stable.
    order.sort_by(|&a, &b| {
        if scores[a] != scores[b] {
            return scores[b].cmp(&scores[a]);
        }
        // De-prioritize built-in providers.
        if builtin(a) && !builtin(b) {
            return Ordering::Greater;
        }
        if !builtin(a) && builtin(b) {
            return Ordering::Less;
        }
        // Later registration first.
        time(b).cmp(&time(a))
    });
    (order, scores)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn score(selector: Value) -> i64 {
        selector_score(&selector, "file", "/src/main.rs", "rust", true, true)
    }

    #[test]
    fn selector_scores() {
        assert_eq!(score(json!("rust")), 10);
        assert_eq!(score(json!("*")), 5);
        assert_eq!(score(json!("go")), 0);
        assert_eq!(score(json!({ "scheme": "file" })), 10);
        assert_eq!(score(json!({ "scheme": "*" })), 5);
        assert_eq!(score(json!({ "language": "*", "scheme": "file" })), 10);
        assert_eq!(score(json!({})), 0);
        assert_eq!(score(json!({ "pattern": "**/*.rs" })), 10);
        assert_eq!(score(json!({ "pattern": "*.rs" })), 0);
        assert_eq!(score(json!({ "pattern": "/src/*.rs" })), 10);
        assert_eq!(
            score(json!({ "pattern": { "base": "/src", "pattern": "*.rs" } })),
            10
        );
        assert_eq!(
            score(json!({ "pattern": { "base": "/other", "pattern": "*.rs" } })),
            0
        );
        assert_eq!(
            score(json!({ "pattern": { "base": "/src/", "pattern": "*.rs" } })),
            10
        );
        assert_eq!(score(json!([{ "language": "go" }, { "scheme": "*" }])), 5);
        assert_eq!(score(json!(null)), 0);
        // Not synchronized: only hasAccessToAllModels filters score.
        assert_eq!(
            selector_score(&json!("rust"), "file", "/src/main.rs", "rust", false, true),
            0
        );
        assert_eq!(
            selector_score(
                &json!({ "language": "*", "hasAccessToAllModels": true }),
                "file",
                "/src/main.rs",
                "rust",
                false,
                true
            ),
            5
        );
    }

    #[test]
    fn glob_shapes() {
        let m = |pattern: &str, path: &str| glob_matches(&json!(pattern), path, false, true);
        assert!(m("**/*.txt", "a.txt"));
        assert!(m("**/*.txt", "/a/b.txt"));
        assert!(!m("**/*.txt", "/a/b.md"));
        assert!(m("**/Makefile", "Makefile"));
        assert!(m("**/Makefile", "/a/Makefile"));
        assert!(!m("**/Makefile", "/a/xMakefile"));
        assert!(m("src/**/test?.rs", "src/a/b/test1.rs"));
        assert!(m("src/**/test?.rs", "src/test1.rs"));
        assert!(!m("src/*.rs", "src/a/b.rs"));
        assert!(m("**/*.{rs,toml}", "/a/b.toml"));
        assert!(m("**/[a-z]*.rs", "/a/main.rs"));
        assert!(!m("**/[!a-z]*.rs", "/a/main.rs"));
        assert!(m("**", "/anything/at/all"));
        assert!(m("/src/main.rs", "/src/main.rs"));
        assert!(!m("/src/main.rs", "/x/src/main.rs"));
        assert!(m("**/src/main.rs", "/x/src/main.rs"));
        assert!(m("**/src/main.rs", "src/main.rs"));
        // filenamePatterns match case-insensitively.
        assert!(glob_matches(&json!("*.TXT"), "a.txt", true, true));
    }

    #[test]
    fn ordering_scores_and_exclusive() {
        let entries = vec![
            json!({ "selector": "*", "time": 0 }),
            json!({ "selector": "rust", "time": 1 }),
            json!({ "selector": "rust", "time": 2 }),
        ];
        let (order, scores) = order_entries(&entries, "file", "/src/main.rs", "rust", true, true);
        assert_eq!(scores, vec![5, 10, 10]);
        assert_eq!(order, vec![2, 1, 0]);
        let entries = vec![
            json!({ "selector": "rust", "time": 0 }),
            json!({ "selector": { "language": "*", "exclusive": true }, "time": 1 }),
        ];
        let (order, scores) = order_entries(&entries, "file", "/src/main.rs", "rust", true, true);
        assert_eq!(scores, vec![0, 1000]);
        assert_eq!(order, vec![1, 0]);
    }
}
