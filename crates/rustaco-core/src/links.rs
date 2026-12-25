//! Links (`editor/contrib/links`): the link-list union of
//! `getLinks.js` (`LinksList._union`), the hover message of
//! `links.js` (`getHoverMessage`, over `MarkdownString.appendLink` /
//! `appendText` and their escaping in `base/common/htmlContent.js`),
//! the click-link gesture options (`clickLinkGesture.js`
//! `createOptions`) and the opener decision (`openerService.js`:
//! which targets open externally, as commands, or in an editor).
//!
//! The controller glue (asking providers, decorations, the gesture
//! state, resolving and opening) is the shell's, in `web/rustaco.js`.

use serde_json::{json, Value};

/// A 1-based range as `[startLine, startColumn, endLine, endColumn]`.
pub type LinkRange = [i64; 4];

fn range_of(value: &Value) -> Option<LinkRange> {
    let parts = value.as_array()?;
    if parts.len() != 4 {
        return None;
    }
    let mut range = [0i64; 4];
    for (slot, part) in range.iter_mut().zip(parts) {
        *slot = part.as_i64()?;
    }
    Some(range)
}

/// `Range.areIntersectingOrTouching`.
fn intersecting_or_touching(a: LinkRange, b: LinkRange) -> bool {
    // a starts before b ends (touching counts) and b starts before a ends.
    (a[0] < b[2] || (a[0] == b[2] && a[1] <= b[3]))
        && (b[0] < a[2] || (b[0] == a[2] && b[1] <= a[3]))
}

/// `Range.compareRangesUsingStarts`.
fn compare_starts(a: LinkRange, b: LinkRange) -> i64 {
    if a[0] == b[0] {
        if a[1] == b[1] {
            if a[2] == b[2] {
                return a[3] - b[3];
            }
            return a[2] - b[2];
        }
        return a[1] - b[1];
    }
    a[0] - b[0]
}

/// `LinksList._union`: merge two sorted link lists, dropping an old
/// link that intersects or touches a new one. Answers the surviving
/// links as `[source, index]` pairs (source 0 = old, 1 = new), in
/// result order. Ranges that do not parse are dropped from their
/// list before the merge, as a provider link without a range cannot
/// be decorated.
pub fn links_union(old: &[Value], new: &[Value]) -> Value {
    let old_ranges: Vec<Option<LinkRange>> = old.iter().map(range_of).collect();
    let new_ranges: Vec<Option<LinkRange>> = new.iter().map(range_of).collect();
    let old_idx: Vec<usize> = (0..old.len()).filter(|&i| old_ranges[i].is_some()).collect();
    let new_idx: Vec<usize> = (0..new.len()).filter(|&i| new_ranges[i].is_some()).collect();
    let mut result: Vec<Value> = Vec::new();
    let (mut oi, mut ni) = (0usize, 0usize);
    while oi < old_idx.len() && ni < new_idx.len() {
        let old_range = old_ranges[old_idx[oi]].unwrap();
        let new_range = new_ranges[new_idx[ni]].unwrap();
        if intersecting_or_touching(old_range, new_range) {
            // Remove the old link.
            oi += 1;
            continue;
        }
        if compare_starts(old_range, new_range) < 0 {
            result.push(json!([0, old_idx[oi]]));
            oi += 1;
        } else {
            result.push(json!([1, new_idx[ni]]));
            ni += 1;
        }
    }
    for &i in &old_idx[oi..] {
        result.push(json!([0, i]));
    }
    for &i in &new_idx[ni..] {
        result.push(json!([1, i]));
    }
    Value::Array(result)
}

/// `escapeMarkdownLinkText`: line breaks become spaces and every
/// ASCII punctuation character is backslash-escaped.
fn escape_link_text(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if c.is_ascii_punctuation() {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// `MarkdownString._escape(value, ']')`.
fn escape_label(value: &str) -> String {
    let mut result = String::new();
    let mut backslashes = 0usize;
    for c in value.chars() {
        if c == ']' && backslashes % 2 == 0 {
            result.push('\\');
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        result.push(c);
    }
    if backslashes % 2 == 1 {
        result.push('\\');
    }
    result
}

/// `escapeMarkdownLinkDestination`.
fn escape_destination(target: &str) -> String {
    let mut out = String::new();
    for c in target.chars() {
        if c.is_whitespace() || (c as u32) < 0x20 || c as u32 == 0x7f {
            // `encodeURIComponent(ch)` for whitespace/control characters.
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else if matches!(c, '\\' | '(' | ')' | '<' | '>') {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// `escapeMarkdownLinkTitle`.
fn escape_title(title: &str) -> String {
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\0' => out.push('\u{fffd}'),
            '&' | '\\' | '"' | '(' | ')' | '\t' => {
                out.push_str(&format!("&#{};", c as u32));
            }
            _ => out.push(c),
        }
    }
    out
}

/// `escapeMarkdownSyntaxTokens` plus the rest of
/// `MarkdownString.appendText` (paragraph newline style, no theme
/// icons): spaces and tabs become `&nbsp;` runs, `>` is escaped and
/// newlines become paragraph breaks.
fn append_text(value: &str) -> String {
    let mut escaped = String::new();
    for line in value.split_inclusive('\n') {
        let (text, newline) = match line.strip_suffix('\n') {
            Some(text) => (text, true),
            None => (line, false),
        };
        // /^([ \t]*)-/gm -> '$1\\-'
        let indent_len = text.len() - text.trim_start_matches([' ', '\t']).len();
        for (i, c) in text.char_indices() {
            if i == indent_len && c == '-' {
                escaped.push('\\');
            }
            if matches!(c, '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '!' | '~') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        if newline {
            escaped.push('\n');
        }
    }
    // /([ \t]+)/g -> '&nbsp;'.repeat(length)
    let mut out = String::new();
    let mut run = 0usize;
    for c in escaped.chars() {
        if c == ' ' || c == '\t' {
            run += 1;
            continue;
        }
        for _ in 0..run {
            out.push_str("&nbsp;");
        }
        run = 0;
        if c == '>' {
            out.push_str("\\>");
        } else if c == '\n' {
            out.push_str("\n\n");
        } else {
            out.push(c);
        }
    }
    for _ in 0..run {
        out.push_str("&nbsp;");
    }
    out
}

/// `getHoverMessage(link, useMetaKey)`: the decoration hover message
/// as `{value, isTrusted}`. `url` is the link target as
/// `uri.toString(true)` (skip encoding), or null when the link has
/// no url yet; `tooltip` is the provider's tooltip or null.
pub fn link_hover_message(url: Option<&str>, tooltip: Option<&str>, use_meta_key: bool, is_mac: bool) -> Value {
    let execute_cmd = url.is_some_and(|url| {
        url.len() >= 8 && url[..8].eq_ignore_ascii_case("command:")
    });
    let label = match tooltip {
        Some(tooltip) if !tooltip.is_empty() => tooltip.to_string(),
        _ if execute_cmd => "Execute command".to_string(),
        _ => "Follow link".to_string(),
    };
    let kb = if use_meta_key {
        if is_mac { "cmd + click" } else { "ctrl + click" }
    } else if is_mac {
        "option + click"
    } else {
        "alt + click"
    };
    match url {
        Some(url) => {
            let mut native_label = String::new();
            if execute_cmd {
                // /^command:([^?#]+)/
                let rest = &url[8..];
                let end = rest.find(['?', '#']).unwrap_or(rest.len());
                if end > 0 {
                    native_label = format!("Execute command {}", &rest[..end]);
                }
            }
            let mut value = String::new();
            value.push('[');
            value.push_str(&escape_label(&escape_link_text(&label)));
            value.push_str("](");
            value.push_str(&escape_destination(&url.replace(' ', "%20")));
            if !native_label.is_empty() {
                value.push_str(&format!(" \"{}\"", escape_title(&native_label)));
            }
            value.push(')');
            value.push_str(&format!(" ({kb})"));
            json!({ "value": value, "isTrusted": true })
        }
        None => json!({ "value": append_text(&format!("{label} ({kb})")), "isTrusted": false }),
    }
}

/// `createOptions(multiCursorModifier, mouseMiddleClickAction)` of
/// the click-link gesture: which modifier triggers a link and which
/// opens it to the side, as event property names.
pub fn link_gesture_options(multi_cursor_modifier: &str, is_mac: bool) -> Value {
    let (trigger, side) = if multi_cursor_modifier == "altKey" {
        if is_mac { ("metaKey", "altKey") } else { ("ctrlKey", "altKey") }
    } else if is_mac {
        ("altKey", "metaKey")
    } else {
        ("altKey", "ctrlKey")
    };
    json!({ "triggerModifier": trigger, "sideBySideModifier": side })
}

/// The opener decision of `OpenerService.open` for one target
/// scheme: `internal` targets never open, `command` targets run as
/// commands, `mailto`/`http`/`https`/`vsls` open externally and
/// everything else goes to the editor opener. Contributed link
/// openers are asked first by the shell.
pub fn link_open_kind(scheme: &str) -> &'static str {
    match scheme {
        "internal" => "internal",
        "command" => "command",
        "mailto" | "http" | "https" | "vsls" => "external",
        _ => "editor",
    }
}

/// The relative-file rewrite of `openLinkOccurrence`: for a string
/// target of the shape `file://./relative` (or the `//./` form)
/// against a `file:` model, the relative path to join onto the
/// model URI, or null. `fs_path` is the parsed target's `fsPath`.
pub fn link_relative_path(model_scheme: &str, target: &str, fs_path: &str) -> Option<String> {
    if model_scheme != "file" || !target.starts_with("file:") {
        return None;
    }
    if let Some(rest) = fs_path.strip_prefix("/./") {
        return Some(format!("./{rest}"));
    }
    if let Some(rest) = fs_path.strip_prefix("\\.\\") {
        return Some(format!(".\\{rest}"));
    }
    if let Some(rest) = fs_path.strip_prefix("//./") {
        return Some(format!("./{rest}"));
    }
    if let Some(rest) = fs_path.strip_prefix("\\\\.\\") {
        return Some(format!(".\\{rest}"));
    }
    None
}

/// `LinkComputer.computeLinks`: the default link provider's
/// state machine over `http://`, `https://` and `file://`, with
/// Monaco's termination classes (force-termination characters,
/// cannot-end-in punctuation, bracket/quote wrapping). Lines are
/// UTF-16 code units; ranges are 1-based columns.
pub fn compute_links(lines: &[String]) -> Value {
    const FORCE_TERMINATION: &str =
        " \t<>'\"、。｡､，．：；‘〈「『〔（［｛｢｣｝］）〕』」〉’｀～…|";
    let class_of = |ch: u16| -> u8 {
        let c = char::from_u32(ch as u32).unwrap_or('\0');
        if FORCE_TERMINATION.contains(c) {
            1
        } else if ".,;:".contains(c) {
            2
        } else {
            0
        }
    };
    // State machine edges: (from, lower-case char, to); matching is
    // case-insensitive for the scheme letters.
    let next_state = |state: u8, ch: u16| -> u8 {
        let lower = (ch as u8).to_ascii_lowercase() as u16;
        match (state, lower) {
            (1, 104) => 2,       // h
            (1, 102) => 6,       // f
            (2, 116) => 3,       // t
            (3, 116) => 4,       // t
            (4, 112) => 5,       // p
            (5, 115) => 9,       // s
            (5, 58) => 10,       // :
            (6, 105) => 7,       // i
            (7, 108) => 8,       // l
            (8, 101) => 9,       // e
            (9, 58) => 10,       // :
            (10, 47) => 11,      // /
            (11, 47) => 12,      // /
            _ => 0,
        }
    };
    let create_link = |line: &[u16], line_number: usize, begin: usize, end: usize| -> Value {
        let mut last = end - 1;
        loop {
            if class_of(line[last]) != 2 {
                break;
            }
            if last <= begin {
                break;
            }
            last -= 1;
        }
        if begin > 0 {
            let before = line[begin - 1];
            let last_ch = line[last];
            if (before == 40 && last_ch == 41)
                || (before == 91 && last_ch == 93)
                || (before == 123 && last_ch == 125)
            {
                last -= 1;
            }
        }
        json!({
            "range": {
                "startLineNumber": line_number,
                "startColumn": begin + 1,
                "endLineNumber": line_number,
                "endColumn": last + 2,
            },
            "url": String::from_utf16_lossy(&line[begin..=last]),
        })
    };
    let mut result = Vec::new();
    for (index, text) in lines.iter().enumerate() {
        // Every link contains "://"; skip the state machine (and the
        // UTF-16 copy) on lines without it.
        if !text.contains("://") {
            continue;
        }
        let line: Vec<u16> = text.encode_utf16().collect();
        let len = line.len();
        let mut j = 0usize;
        let mut link_begin = 0usize;
        let mut link_begin_ch = 0u16;
        let mut state = 1u8;
        let mut has_open_parens = false;
        let mut has_open_square = false;
        let mut in_square = false;
        let mut has_open_curly = false;
        while j < len {
            let mut reset = false;
            let ch = line[j];
            if state == 13 {
                let ch_class = match ch {
                    40 => { has_open_parens = true; 0 }
                    41 => if has_open_parens { 0 } else { 1 },
                    91 => { in_square = true; has_open_square = true; 0 }
                    93 => { in_square = false; if has_open_square { 0 } else { 1 } }
                    123 => { has_open_curly = true; 0 }
                    125 => if has_open_curly { 0 } else { 1 },
                    39 | 34 | 96 => {
                        if link_begin_ch == ch {
                            1
                        } else if [39, 34, 96].contains(&link_begin_ch) {
                            0
                        } else {
                            1
                        }
                    }
                    42 => if link_begin_ch == 42 { 1 } else { 0 },
                    32 => if in_square { 0 } else { 1 },
                    _ => class_of(ch),
                };
                if ch_class == 1 {
                    result.push(create_link(&line, index + 1, link_begin, j));
                    reset = true;
                }
            } else if state == 12 {
                let ch_class = if ch == 91 {
                    has_open_square = true;
                    0
                } else {
                    class_of(ch)
                };
                if ch_class == 1 {
                    reset = true;
                } else {
                    state = 13;
                }
            } else {
                state = next_state(state, ch);
                if state == 0 {
                    reset = true;
                }
            }
            if reset {
                state = 1;
                has_open_parens = false;
                has_open_square = false;
                has_open_curly = false;
                link_begin = j + 1;
                link_begin_ch = ch;
            }
            j += 1;
        }
        if state == 13 {
            result.push(create_link(&line, index + 1, link_begin, len));
        }
    }
    Value::Array(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(list: &[[i64; 4]]) -> Vec<Value> {
        list.iter().map(|r| json!(r)).collect()
    }

    #[test]
    fn union_drops_intersecting_old_links() {
        // Sorted lists; the new link touching the first old one
        // removes it, the rest merge in start order.
        let old = ranges(&[[1, 1, 1, 5], [1, 10, 1, 15], [2, 1, 2, 4]]);
        let new = ranges(&[[1, 5, 1, 8], [1, 20, 1, 25]]);
        assert_eq!(
            links_union(&old, &new),
            json!([[1, 0], [0, 1], [1, 1], [0, 2]])
        );
        // An old link entirely before, and one entirely after.
        let old = ranges(&[[1, 1, 1, 5]]);
        let new = ranges(&[[1, 6, 1, 9]]);
        assert_eq!(links_union(&old, &new), json!([[0, 0], [1, 0]]));
        assert_eq!(links_union(&[], &new), json!([[1, 0]]));
        assert_eq!(links_union(&old, &[]), json!([[0, 0]]));
    }

    #[test]
    fn hover_messages() {
        assert_eq!(
            link_hover_message(Some("https://example.com/a b"), None, true, false),
            json!({ "value": "[Follow link](https://example.com/a%20b) (ctrl + click)", "isTrusted": true })
        );
        assert_eq!(
            link_hover_message(Some("command:test.run?%5B1%5D"), None, true, true),
            json!({ "value": "[Execute command](command:test.run?%5B1%5D \"Execute command test.run\") (cmd + click)", "isTrusted": true })
        );
        assert_eq!(
            link_hover_message(Some("https://example.com"), Some("Open [docs]"), false, false),
            json!({ "value": "[Open \\[docs\\]](https://example.com) (alt + click)", "isTrusted": true })
        );
        assert_eq!(
            link_hover_message(None, None, false, true),
            json!({ "value": "Follow&nbsp;link&nbsp;\\(option&nbsp;\\+&nbsp;click\\)", "isTrusted": false })
        );
    }

    #[test]
    fn gesture_and_open_kinds() {
        assert_eq!(
            link_gesture_options("altKey", false),
            json!({ "triggerModifier": "ctrlKey", "sideBySideModifier": "altKey" })
        );
        assert_eq!(
            link_gesture_options("ctrlCmd", true),
            json!({ "triggerModifier": "altKey", "sideBySideModifier": "metaKey" })
        );
        assert_eq!(link_open_kind("https"), "external");
        assert_eq!(link_open_kind("command"), "command");
        assert_eq!(link_open_kind("file"), "editor");
        assert_eq!(link_open_kind("internal"), "internal");
        assert_eq!(
            link_relative_path("file", "file://./other.txt", "/./other.txt"),
            Some("./other.txt".to_string())
        );
        assert_eq!(link_relative_path("file", "file:///abs.txt", "/abs.txt"), None);
        assert_eq!(
            link_relative_path("untitled", "file://./other.txt", "/./other.txt"),
            None
        );
    }
}
