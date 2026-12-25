//! Quick access (`platform/quickinput` and the standalone providers
//! of `editor/standalone/browser/quickAccess` over
//! `editor/contrib/quickAccess`): the provider registry the
//! standalone editor registers (help as the default provider, go to
//! line `:`, go to offset `::`, go to symbol `@`, commands `>` —
//! there is no workspace-symbol provider standalone), the go-to
//! line/offset parsing and labels, the quick-pick list filtering,
//! sorting and highlights (`quickInputList.js` over
//! `base/common/filters.js`), the command palette picks (word
//! filtering, tf-idf similar commands, the MRU history order and
//! its separators), the indentation tab-size picks, the find
//! go-to-match index, the list focus navigation and the keybinding
//! labels the rows show.
//!
//! The widget DOM is the Rust view's (`goto_widget.rs`); provider
//! collection, editor focus/selection restore and running the
//! accepted command are the shell's glue, as with go to definition.

use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::HashMap;

/// The providers the standalone editor registers, in registration
/// order (`editor.main.js`): go to line, go to offset, commands,
/// help (the default, empty prefix), go to symbol.
pub const PROVIDERS: &[(&str, &str)] = &[
    ("gotoLine", ":"),
    ("gotoOffset", "::"),
    ("commands", ">"),
    ("help", ""),
    ("outline", "@"),
];

/// `QuickAccessRegistry.getQuickAccessProvider`: the longest
/// registered prefix the value starts with, else the default
/// (help) provider.
pub fn provider_for_value(value: &str) -> Value {
    let mut best: Option<(&str, &str)> = None;
    for &(id, prefix) in PROVIDERS {
        if !prefix.is_empty()
            && value.starts_with(prefix)
            && best.is_none_or(|(_, p)| prefix.len() > p.len())
        {
            best = Some((id, prefix));
        }
    }
    let (id, prefix) = best.unwrap_or(("help", ""));
    json!({ "id": id, "prefix": prefix })
}

/// The help provider's picks (`helpQuickAccess.js`): every
/// registered provider's help entries, providers sorted by prefix
/// (`localeCompare`), the `?` provider itself excluded (the
/// standalone help provider is registered with the empty prefix,
/// so it is included with the `…` label).
pub fn help_picks() -> Value {
    // (prefix, description, commandId) per provider, in the
    // providers' sorted-by-prefix order: '', ':', '::', '@', '>'.
    let entries: &[(&str, &str, Option<&str>)] = &[
        ("", "Show all Quick Access Providers", None),
        (":", "Go to Line/Column...", Some("editor.action.gotoLine")),
        ("::", "Go to Offset...", Some("editor.action.gotoOffset")),
        ("@", "Go to Symbol...", Some("editor.action.quickOutline")),
        ("@:", "Go to Symbol by Category...", None),
        (">", "Show And Run Commands", Some("editor.action.quickCommand")),
    ];
    Value::Array(
        entries
            .iter()
            .map(|(prefix, description, command)| {
                let label = if prefix.is_empty() { "\u{2026}" } else { prefix };
                json!({
                    "prefix": prefix,
                    "label": label,
                    "description": description,
                    "ariaLabel": format!("{label}, {description}"),
                    "commandId": command,
                })
            })
            .collect(),
    )
}

/// JavaScript's `parseInt(value, 10)` (and, without a radix, the
/// `0x` form): leading whitespace and sign, then digits; `None`
/// for NaN.
pub fn js_parse_int(value: &str, radix10: bool) -> Option<i64> {
    let text = value.trim_start_matches(|c: char| c.is_whitespace());
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, text.strip_prefix('+').unwrap_or(text)),
    };
    if !radix10 {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            if digits.is_empty() {
                return None;
            }
            return i64::from_str_radix(&digits, 16).ok().map(|n| sign * n);
        }
    }
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    // Saturate like a JS number would lose precision, not overflow.
    let mut result: i64 = 0;
    for digit in digits.bytes() {
        result = result
            .saturating_mul(10)
            .saturating_add((digit - b'0') as i64);
    }
    Some(sign.saturating_mul(result))
}

/// `AbstractGotoLineQuickAccessProvider.parsePosition`, first
/// phase: `value` is the picker value trimmed with the first
/// prefix character removed. The line form still needs the clipped
/// line's content for the column conversion (see
/// [`goto_line_column`]); the offset form returns the model's
/// 0-based offset for `getPositionAt`.
pub fn goto_line_parse(
    value: &str,
    line_count: i64,
    value_length: i64,
    zero_based_offset: bool,
) -> Value {
    if let Some(offset_text) = value.strip_prefix(':') {
        // `::<offset>` notation.
        let Some(mut offset) = js_parse_int(offset_text, true) else {
            return json!({
                "inOffsetMode": true,
                "label": if zero_based_offset {
                    format!("Type a character position to go to (from 0 to {}).", value_length - 1)
                } else {
                    format!("Type a character position to go to (from 1 to {value_length}).")
                },
            });
        };
        let reverse = offset < 0;
        if !zero_based_offset {
            offset -= offset.signum();
        }
        if reverse {
            offset += value_length;
        }
        return json!({ "inOffsetMode": true, "offset": offset });
    }
    // `line,col`, `line:col`, `line#col`.
    let parts: Vec<&str> = value.split([',', ':', '#']).collect();
    let Some(mut line_number) = parts.first().and_then(|p| js_parse_int(p.trim(), true)) else {
        return json!({
            "label": format!("Type a line number to go to (from 1 to {line_count})."),
        });
    };
    line_number = if line_number >= 0 {
        line_number
    } else {
        (line_count + 1) + line_number
    };
    line_number = line_number.clamp(1, line_count.max(1));
    json!({
        "lineNumber": line_number,
        "columnPart": parts.get(1).map(|p| p.trim().to_string()),
        "hasColumnPart": parts.len() >= 2,
    })
}

/// The visible column (0-based) of a model column, Monaco's
/// `CursorColumns.visibleColumnFromColumn` over the line content.
pub fn visible_column_from_column(line_content: &str, column: i64, tab_size: i64) -> i64 {
    let tab_size = tab_size.max(1);
    let mut visible = 0i64;
    let mut col = 1i64;
    for ch in line_content.chars() {
        if col >= column {
            break;
        }
        if ch == '\t' {
            visible += tab_size - (visible % tab_size);
        } else {
            visible += 1;
        }
        col += ch.len_utf16() as i64;
    }
    visible
}

/// `CursorColumns.columnFromVisibleColumn`.
pub fn column_from_visible_column(line_content: &str, visible_column: i64, tab_size: i64) -> i64 {
    let tab_size = tab_size.max(1);
    let mut visible = 0i64;
    let mut col = 1i64;
    for ch in line_content.chars() {
        if visible >= visible_column {
            break;
        }
        if ch == '\t' {
            visible += tab_size - (visible % tab_size);
        } else {
            visible += 1;
        }
        col += ch.len_utf16() as i64;
        if visible > visible_column {
            // Inside a tab: Monaco stops at the column after it
            // only when the visible column is past its start.
            break;
        }
    }
    col
}

/// `parsePosition`'s line form, second phase: the column is a
/// visible column, clipped (negatives count from the end), and
/// converted back to a model column.
pub fn goto_line_column(
    line_number: i64,
    column_part: Option<&str>,
    has_column_part: bool,
    line_content: &str,
    max_column: i64,
    tab_size: i64,
) -> Value {
    let max_visible = visible_column_from_column(line_content, max_column, tab_size) + 1;
    let Some(mut column) = column_part.and_then(|p| js_parse_int(p, true)) else {
        return json!({
            "lineNumber": line_number,
            "column": 1,
            "label": if !has_column_part {
                format!("Press 'Enter' to go to line {line_number} or enter colon : to add a column number.")
            } else {
                format!("Press 'Enter' to go to line {line_number} or enter a column number (from 1 to {max_visible}).")
            },
        });
    };
    column = if column >= 0 { column } else { max_visible + column };
    column = column.clamp(1, max_visible.max(1));
    let real_column = column_from_visible_column(line_content, column - 1, tab_size);
    json!({
        "lineNumber": line_number,
        "column": real_column,
        "label": format!("Press 'Enter' to go to line {line_number} at column {column}."),
    })
}

/// The offset form's label once the shell resolved the position.
pub fn goto_offset_label(line_number: i64, visible_column: i64) -> String {
    format!(
        "Press 'Enter' to go to line {line_number} at column {}.",
        visible_column + 1
    )
}

// -- filters (`base/common/filters.js`) --------------------------------------

type Matches = Vec<(usize, usize)>;

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The UTF-16 offset of each char boundary of `text`, plus the end.
fn utf16_offsets(text: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    for ch in text.chars() {
        offsets.push(offsets.last().unwrap() + ch.len_utf16());
    }
    offsets
}

fn join_match(head: (usize, usize), mut tail: Matches) -> Matches {
    if tail.is_empty() {
        vec![head]
    } else if head.1 == tail[0].0 {
        tail[0].0 = head.0;
        tail
    } else {
        tail.insert(0, head);
        tail
    }
}

fn is_lower(code: u32) -> bool {
    (97..=122).contains(&code)
}
fn is_upper(code: u32) -> bool {
    (65..=90).contains(&code)
}
fn is_number(code: u32) -> bool {
    (48..=57).contains(&code)
}
fn is_whitespace_code(code: u32) -> bool {
    matches!(code, 32 | 9 | 10 | 13)
}
fn is_word_separator(code: u32) -> bool {
    is_whitespace_code(code)
        || "()[]{}<>`'\"-/;:,.?!".chars().any(|c| c as u32 == code)
}
fn is_alphanumeric(code: u32) -> bool {
    is_lower(code) || is_upper(code) || is_number(code)
}

/// `tryNormalizeToBase`: NFKD, strip diacritics, lowercase. The
/// core has no Unicode decomposition table for this; ASCII and the
/// common Latin-1 letters are folded, other text is lowercased.
fn normalize_to_base(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let folded = match ch {
            'À'..='Å' | 'à'..='å' => 'a',
            'È'..='Ë' | 'è'..='ë' => 'e',
            'Ì'..='Ï' | 'ì'..='ï' => 'i',
            'Ò'..='Ö' | 'ò'..='ö' => 'o',
            'Ù'..='Ü' | 'ù'..='ü' => 'u',
            'Ý' | 'ý' | 'ÿ' => 'y',
            'Ñ' | 'ñ' => 'n',
            'Ç' | 'ç' => 'c',
            _ => ch,
        };
        out.extend(folded.to_lowercase());
    }
    out
}

/// `matchesPrefix` (case-insensitive form, as `matchesFuzzy`'s
/// `or` chain reaches it through the regexp first for most input).
fn matches_prefix(word: &str, target: &str) -> Option<Matches> {
    if target.to_lowercase().starts_with(&word.to_lowercase()) {
        Some(if word.is_empty() {
            Vec::new()
        } else {
            vec![(0, utf16_len(word))]
        })
    } else {
        None
    }
}

fn matches_contiguous_sub_string(word: &str, target: &str) -> Option<Matches> {
    if word.is_empty() {
        return Some(Vec::new());
    }
    if utf16_len(word) > utf16_len(target) {
        return None;
    }
    let index = target.to_lowercase().find(&word.to_lowercase())?;
    let start = utf16_len(&target[..index]);
    Some(vec![(start, start + utf16_len(word))])
}

/// `matchesBaseContiguousSubString`.
pub fn matches_base_contiguous(word: &str, target: &str) -> Option<Matches> {
    if word.is_empty() {
        return Some(Vec::new());
    }
    if utf16_len(word) > utf16_len(target) {
        return None;
    }
    let word = normalize_to_base(word);
    let target = normalize_to_base(target);
    let index = target.find(&word)?;
    let start = utf16_len(&target[..index]);
    Some(vec![(start, start + utf16_len(&word))])
}

fn next_anchor(chars: &[char], start: usize) -> usize {
    for i in start..chars.len() {
        let c = chars[i] as u32;
        if is_upper(c) || is_number(c) || (i > 0 && !is_alphanumeric(chars[i - 1] as u32)) {
            return i;
        }
    }
    chars.len()
}

fn matches_camel_case_at(
    word: &[char],
    target: &[char],
    offsets: &[usize],
    i: usize,
    j: usize,
) -> Option<Matches> {
    if i == word.len() {
        return Some(Vec::new());
    }
    if j == target.len() {
        return None;
    }
    if word[i] != target[j].to_lowercase().next().unwrap_or(target[j]) {
        return None;
    }
    let mut result = matches_camel_case_at(word, target, offsets, i + 1, j + 1);
    let mut next = j + 1;
    while result.is_none() {
        next = next_anchor(target, next);
        if next >= target.len() {
            break;
        }
        result = matches_camel_case_at(word, target, offsets, i + 1, next);
        next += 1;
    }
    result.map(|tail| join_match((offsets[j], offsets[j + 1]), tail))
}

/// `matchesCamelCase`.
fn matches_camel_case(word: &str, target: &str) -> Option<Matches> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    // `isCamelCasePattern`.
    let (mut upper, mut lower, mut whitespace) = (0, 0, 0);
    for ch in word.chars() {
        let code = ch as u32;
        if is_upper(code) {
            upper += 1;
        }
        if is_lower(code) {
            lower += 1;
        }
        if is_whitespace_code(code) {
            whitespace += 1;
        }
    }
    let pattern_ok = if (upper == 0 || lower == 0) && whitespace == 0 {
        utf16_len(word) <= 30
    } else {
        upper <= 5
    };
    if !pattern_ok {
        return None;
    }
    let target: String = target.chars().take(60).collect();
    // `analyzeCamelCaseWord`.
    let (mut upper, mut lower, mut alpha, mut numeric) = (0f64, 0f64, 0f64, 0f64);
    for ch in target.chars() {
        let code = ch as u32;
        if is_upper(code) {
            upper += 1.0;
        }
        if is_lower(code) {
            lower += 1.0;
        }
        if is_alphanumeric(code) {
            alpha += 1.0;
        }
        if is_number(code) {
            numeric += 1.0;
        }
    }
    let len = utf16_len(&target) as f64;
    let (upper_p, lower_p, alpha_p, numeric_p) =
        (upper / len, lower / len, alpha / len, numeric / len);
    let is_camel = lower_p > 0.2 && upper_p < 0.8 && alpha_p > 0.6 && numeric_p < 0.2;
    let is_upper_word = lower_p == 0.0 && upper_p > 0.6;
    let target = if is_camel {
        target
    } else if is_upper_word {
        target.to_lowercase()
    } else {
        return None;
    };
    let word_chars: Vec<char> = word.to_lowercase().chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    let offsets = utf16_offsets(&target);
    let mut i = 0;
    loop {
        if let Some(result) =
            matches_camel_case_at(&word_chars, &target_chars, &offsets, 0, i)
        {
            return Some(result);
        }
        i = next_anchor(&target_chars, i + 1);
        if i >= target_chars.len() {
            return None;
        }
    }
}

/// The wildcard regexp of `matchesFuzzy`
/// (`convertSimple2RegExpPattern`: `*` is `.*`, everything else
/// literal, case-insensitive, leftmost-longest like JS `.*`).
fn matches_wildcard(word: &str, target: &str) -> Option<Matches> {
    if !word.contains('*') {
        // The regexp is then the literal word: a contiguous match.
        return matches_contiguous_sub_string(word, target);
    }
    let parts: Vec<&str> = word.split('*').collect();
    let lower_target = target.to_lowercase();
    let mut search_from = 0usize;
    let mut match_start: Option<usize> = None;
    let mut match_end = 0usize;
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let lower_part = part.to_lowercase();
        let found = if index == parts.len() - 1 && parts.len() > 1 {
            // Greedy `.*` before the last part: last occurrence
            // that still completes the match.
            lower_target[search_from..]
                .rfind(&lower_part)
                .map(|at| search_from + at)
        } else {
            lower_target[search_from..]
                .find(&lower_part)
                .map(|at| search_from + at)
        }?;
        if match_start.is_none() {
            match_start = Some(found);
        }
        match_end = found + lower_part.len();
        search_from = match_end;
    }
    let start = match_start.unwrap_or(0);
    Some(vec![(
        utf16_len(&target[..start.min(target.len())]),
        utf16_len(&target[..match_end.min(target.len())]),
    )])
}

/// `matchesFuzzy` (contiguous form).
pub fn matches_fuzzy(word: &str, target: &str) -> Option<Matches> {
    if word.is_empty() {
        return Some(Vec::new());
    }
    if let Some(matches) = matches_wildcard(word, target) {
        return Some(matches);
    }
    matches_prefix(word, target)
        .or_else(|| matches_camel_case(word, target))
        .or_else(|| matches_contiguous_sub_string(word, target))
}

/// `parseLabelWithIcons`: the label text with `$(icon)` markers
/// removed (a space remains where the marker was) and the offset
/// mapping back. Returns the text and, per UTF-16 offset of the
/// text, the offset in the original label.
fn parse_label_with_icons(label: &str) -> (String, Vec<usize>) {
    let chars: Vec<char> = label.chars().collect();
    let mut text = String::new();
    let mut offsets: Vec<usize> = Vec::new();
    let mut original = 0usize; // UTF-16 offset in the label
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
            if let Some(close) = chars[i + 2..].iter().position(|c| *c == ')') {
                let marker_len: usize =
                    chars[i..i + 3 + close].iter().map(|c| c.len_utf16()).sum();
                // Monaco replaces the marker with nothing but the
                // icon renders in its place; matching runs over
                // the text with the marker's following space.
                original += marker_len;
                i += 3 + close;
                continue;
            }
        }
        offsets.push(original);
        text.push(chars[i]);
        original += chars[i].len_utf16();
        i += 1;
    }
    offsets.push(original);
    (text, offsets)
}

/// `matchesFuzzyIconAware`.
fn matches_fuzzy_icon_aware(word: &str, label: &str) -> Option<Matches> {
    let (text, offsets) = parse_label_with_icons(label);
    if offsets.len() == utf16_len(label) + 1 && text == label {
        return matches_fuzzy(word, label);
    }
    // Match against the icon-free text trimmed of leading space,
    // then map the spans back over the icon offsets.
    let trimmed = text.trim_start_matches(' ');
    let leading = text.len() - trimmed.len();
    let matches = matches_fuzzy(word, trimmed)?;
    Some(
        matches
            .into_iter()
            .map(|(start, end)| {
                let map = |at: usize| {
                    let char_index = trimmed[..]
                        .char_indices()
                        .take_while(|(byte, _)| utf16_len(&trimmed[..*byte]) < at)
                        .count();
                    offsets.get(leading + char_index).copied().unwrap_or(at)
                };
                (map(start), map(end))
            })
            .collect(),
    )
}

fn next_word(chars: &[char], start: usize) -> usize {
    for i in start..chars.len() {
        if is_word_separator(chars[i] as u32)
            || (i > 0 && is_word_separator(chars[i - 1] as u32))
        {
            return i;
        }
    }
    chars.len()
}

fn characters_match(a: char, b: char) -> bool {
    a == b || (is_word_separator(a as u32) && is_word_separator(b as u32))
}

fn matches_words_at(
    word: &[char],
    target: &[char],
    offsets: &[usize],
    word_index: usize,
    target_index: usize,
    memo: &mut HashMap<(usize, usize), Option<Matches>>,
) -> Option<Matches> {
    if word_index == word.len() {
        return Some(Vec::new());
    }
    if target_index == target.len() {
        return None;
    }
    if let Some(cached) = memo.get(&(word_index, target_index)) {
        return cached.clone();
    }
    let result = (|| {
        if !characters_match(word[word_index], target[target_index]) {
            return None;
        }
        let mut next = target_index + 1;
        let mut tail = matches_words_at(word, target, offsets, word_index + 1, next, memo);
        while tail.is_none() {
            next = next_word(target, next);
            if next >= target.len() {
                break;
            }
            tail = matches_words_at(word, target, offsets, word_index + 1, next, memo);
            next += 1;
        }
        let tail = tail?;
        if word[word_index] != target[target_index] {
            // Separator equivalence: not part of the highlights.
            return Some(tail);
        }
        Some(join_match(
            (offsets[target_index], offsets[target_index + 1]),
            tail,
        ))
    })();
    memo.insert((word_index, target_index), result.clone());
    result
}

/// `matchesWords` (non-contiguous form).
pub fn matches_words(word: &str, target: &str) -> Option<Matches> {
    if target.is_empty() {
        return None;
    }
    let word = normalize_to_base(word);
    let target = normalize_to_base(target);
    let word_chars: Vec<char> = word.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    let offsets = utf16_offsets(&target);
    let mut memo = HashMap::new();
    let mut target_index = 0;
    while target_index < target_chars.len() {
        if let Some(result) = matches_words_at(
            &word_chars,
            &target_chars,
            &offsets,
            0,
            target_index,
            &mut memo,
        ) {
            return Some(result);
        }
        target_index = next_word(&target_chars, target_index + 1);
    }
    None
}

/// `compareAnything` with the file-name collator approximated by
/// a numeric-aware, case-insensitive comparison (the labels here
/// are command/help labels, where the collator and this agree).
fn compare_anything(one: &str, other: &str, look_for: &str) -> Ordering {
    let a = one.to_lowercase();
    let b = other.to_lowercase();
    // Prefix matches first, shorter first.
    let (a_prefix, b_prefix) = (a.starts_with(look_for), b.starts_with(look_for));
    if a_prefix != b_prefix {
        return if a_prefix {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if a_prefix && b_prefix && a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    let (a_suffix, b_suffix) = (a.ends_with(look_for), b.ends_with(look_for));
    if a_suffix != b_suffix {
        return if a_suffix {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    compare_file_names(&a, &b).then_with(|| a.cmp(&b))
}

fn compare_file_names(a: &str, b: &str) -> Ordering {
    let (a_chars, b_chars): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a_chars.len() && j < b_chars.len() {
        if a_chars[i].is_ascii_digit() && b_chars[j].is_ascii_digit() {
            let start_i = i;
            while i < a_chars.len() && a_chars[i].is_ascii_digit() {
                i += 1;
            }
            let start_j = j;
            while j < b_chars.len() && b_chars[j].is_ascii_digit() {
                j += 1;
            }
            let num_a: String = a_chars[start_i..i].iter().collect();
            let num_b: String = b_chars[start_j..j].iter().collect();
            let trimmed_a = num_a.trim_start_matches('0');
            let trimmed_b = num_b.trim_start_matches('0');
            let order = trimmed_a
                .len()
                .cmp(&trimmed_b.len())
                .then_with(|| trimmed_a.cmp(trimmed_b));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = a_chars[i].cmp(&b_chars[j]);
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    (a_chars.len() - i).cmp(&(b_chars.len() - j))
}

fn highlights_json(matches: &Option<Matches>) -> Value {
    match matches {
        Some(matches) => Value::Array(
            matches
                .iter()
                .map(|(start, end)| json!({ "start": start, "end": end }))
                .collect(),
        ),
        None => Value::Null,
    }
}

/// `QuickInputList.filter`: which items stay visible for a query,
/// their highlights, the separator each visible item carries
/// (only when not sorting), and the sorted order when
/// `sortByLabel`. `items` are `{label, description, detail,
/// type, alwaysShow}`; the result rows are
/// `{index, label, description, detail, separator}` in display
/// order, separators themselves excluded (Monaco renders a
/// separator without buttons as part of the following item).
pub fn filter_picks(
    items: &[Value],
    query: &str,
    match_on_label: bool,
    match_on_description: bool,
    match_on_detail: bool,
    sort_by_label: bool,
) -> Value {
    let text = |item: &Value, key: &str| {
        item.get(key).and_then(Value::as_str).unwrap_or("").to_string()
    };
    let is_separator = |item: &Value| text(item, "type") == "separator";
    let trimmed = query.trim();
    struct Row {
        index: usize,
        label: Option<Matches>,
        description: Option<Matches>,
        detail: Option<Matches>,
        separator: Option<String>,
        sort_label: String,
    }
    let mut rows: Vec<Row> = Vec::new();
    if trimmed.is_empty() || !(match_on_label || match_on_description || match_on_detail) {
        for (index, item) in items.iter().enumerate() {
            if is_separator(item) {
                continue;
            }
            let separator = if index > 0 && is_separator(&items[index - 1]) {
                Some(text(&items[index - 1], "label"))
            } else {
                None
            };
            rows.push(Row {
                index,
                label: None,
                description: None,
                detail: None,
                separator,
                sort_label: parse_label_with_icons(&text(item, "label"))
                    .0
                    .trim()
                    .to_string(),
            });
        }
    } else {
        let mut current_separator: Option<String> = None;
        for (index, item) in items.iter().enumerate() {
            if is_separator(item) {
                if !sort_by_label {
                    current_separator = Some(text(item, "label"));
                }
                continue;
            }
            let label = if match_on_label {
                matches_fuzzy_icon_aware(trimmed, &text(item, "label"))
            } else {
                None
            };
            let description = if match_on_description {
                matches_fuzzy_icon_aware(trimmed, &text(item, "description"))
            } else {
                None
            };
            let detail = if match_on_detail {
                matches_fuzzy_icon_aware(trimmed, &text(item, "detail"))
            } else {
                None
            };
            let always_show = item
                .get("alwaysShow")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if label.is_none() && description.is_none() && detail.is_none() && !always_show {
                continue;
            }
            let separator = if sort_by_label {
                None
            } else if let Some(separator) = current_separator.take() {
                Some(separator)
            } else {
                None
            };
            rows.push(Row {
                index,
                label,
                description,
                detail,
                separator,
                sort_label: parse_label_with_icons(&text(item, "label"))
                    .0
                    .trim()
                    .to_string(),
            });
        }
        if sort_by_label {
            let look_for = trimmed.to_lowercase();
            rows.sort_by(|a, b| {
                let (a_has, b_has) = (
                    a.label.as_ref().is_some_and(|m| !m.is_empty()),
                    b.label.as_ref().is_some_and(|m| !m.is_empty()),
                );
                if a_has != b_has {
                    return if a_has {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                if !a_has {
                    return Ordering::Equal;
                }
                compare_anything(&a.sort_label, &b.sort_label, &look_for)
            });
        }
    }
    Value::Array(
        rows.into_iter()
            .map(|row| {
                json!({
                    "index": row.index,
                    "label": highlights_json(&row.label),
                    "description": highlights_json(&row.description),
                    "detail": highlights_json(&row.detail),
                    "separator": row.separator,
                })
            })
            .collect(),
    )
}

// -- command palette ---------------------------------------------------------

fn tfidf_terms(input: &str) -> Vec<String> {
    // `\b\p{Letter}[\p{Letter}\d]{2,}\b` plus camel-case parts.
    let chars: Vec<char> = input.chars().collect();
    let mut terms = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphabetic()
            && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_'))
        {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric()) {
                i += 1;
            }
            // The match must end at a word boundary and be at
            // least 3 chars; a trailing `_` breaks the boundary.
            if i - start >= 3 && (i == chars.len() || chars[i] != '_') {
                let word: String = chars[start..i].iter().collect();
                terms.push(word.to_lowercase());
                // Camel parts: split between lower and upper.
                let word_chars: Vec<char> = word.chars().collect();
                let mut parts: Vec<String> = Vec::new();
                let mut part_start = 0;
                for k in 1..word_chars.len() {
                    if word_chars[k - 1].is_lowercase() && word_chars[k].is_uppercase() {
                        parts.push(word_chars[part_start..k].iter().collect());
                        part_start = k;
                    }
                }
                parts.push(word_chars[part_start..].iter().collect());
                if parts.len() > 1 {
                    for part in parts {
                        if part.chars().count() > 2
                            && part.chars().filter(|c| c.is_alphabetic()).count() >= 3
                        {
                            terms.push(part.to_lowercase());
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    terms
}

/// The command palette picks (`commandsQuickAccess.js`):
/// `commands` are `{commandId, label, alias, description}`,
/// `history` the MRU counters as `[[commandId, counter], ...]`.
/// The result rows are picks or `{type: 'separator', label}` in
/// display order, each pick carrying its highlights, duplicate-
/// label description and recently-used flag.
pub fn command_picks(commands: &[Value], filter: &str, history: &[Value]) -> Value {
    let text = |item: &Value, key: &str| {
        item.get(key).and_then(Value::as_str).map(str::to_string)
    };
    let history: HashMap<String, i64> = history
        .iter()
        .filter_map(|entry| {
            let pair = entry.as_array()?;
            Some((
                pair.first()?.as_str()?.to_string(),
                pair.get(1)?.as_i64()?,
            ))
        })
        .collect();

    // Tf-idf over all command picks, computed lazily like Monaco.
    let tfidf_scores = |filter: &str| -> Vec<(String, f64)> {
        let chunks: Vec<(String, String)> = commands
            .iter()
            .map(|command| {
                let label = text(command, "label").unwrap_or_default();
                let alias = text(command, "alias");
                let description = text(command, "description");
                let mut chunk = label.clone();
                if let Some(alias) = &alias {
                    if *alias != label {
                        chunk += &format!(" - {alias}");
                    }
                }
                if let Some(description) = &description {
                    if *description != label {
                        chunk += &format!(" - {description}");
                    }
                }
                (text(command, "commandId").unwrap_or_default(), chunk)
            })
            .collect();
        let chunk_count = chunks.len() as f64;
        let mut occurrences: HashMap<String, usize> = HashMap::new();
        let mut doc_terms: Vec<HashMap<String, usize>> = Vec::new();
        for (_, chunk) in &chunks {
            let mut tf: HashMap<String, usize> = HashMap::new();
            for term in tfidf_terms(chunk) {
                *tf.entry(term).or_default() += 1;
            }
            for term in tf.keys() {
                *occurrences.entry(term.clone()).or_default() += 1;
            }
            doc_terms.push(tf);
        }
        let idf = |term: &str| -> f64 {
            match occurrences.get(term) {
                Some(&count) if count > 0 => ((chunk_count + 1.0) / count as f64).ln(),
                _ => 0.0,
            }
        };
        let mut query_tf: HashMap<String, usize> = HashMap::new();
        for term in tfidf_terms(filter) {
            *query_tf.entry(term).or_default() += 1;
        }
        let query_embedding: Vec<(String, f64)> = query_tf
            .into_iter()
            .filter_map(|(term, count)| {
                let idf = idf(&term);
                (idf > 0.0).then(|| (term, count as f64 * idf))
            })
            .collect();
        let mut scores: Vec<(String, f64)> = Vec::new();
        for (index, (key, _)) in chunks.iter().enumerate() {
            let mut sum = 0.0;
            for (term, term_tfidf) in &query_embedding {
                if let Some(&chunk_tf) = doc_terms[index].get(term) {
                    sum += chunk_tf as f64 * idf(term) * term_tfidf;
                }
            }
            if sum > 0.0 {
                scores.push((key.clone(), sum));
            }
        }
        scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        let max = scores.first().map(|(_, score)| *score).unwrap_or(0.0);
        if max > 0.0 {
            for (_, score) in &mut scores {
                *score /= max;
            }
        }
        scores
            .into_iter()
            .filter(|(_, score)| *score > 0.5)
            .take(5)
            .collect()
    };

    struct Pick {
        index: usize,
        label_highlights: Option<Matches>,
        tfidf: Option<f64>,
        description: Option<String>,
    }
    let mut picks: Vec<Pick> = Vec::new();
    let mut tfidf: Option<Vec<(String, f64)>> = None;
    for (index, command) in commands.iter().enumerate() {
        let label = text(command, "label").unwrap_or_default();
        let alias = text(command, "alias");
        let word_filter = |target: &str| {
            matches_base_contiguous(filter, target).or_else(|| matches_words(filter, target))
        };
        let label_highlights = word_filter(&label);
        let alias_highlights = alias.as_deref().and_then(word_filter);
        if label_highlights.is_some() || alias_highlights.is_some() {
            picks.push(Pick {
                index,
                label_highlights,
                tfidf: None,
                description: None,
            });
        } else if filter == text(command, "commandId").unwrap_or_default() {
            picks.push(Pick {
                index,
                label_highlights: None,
                tfidf: None,
                description: None,
            });
        } else if filter.chars().count() >= 3 {
            let scores = tfidf.get_or_insert_with(|| tfidf_scores(filter));
            let command_id = text(command, "commandId").unwrap_or_default();
            if let Some((_, score)) = scores.iter().find(|(key, _)| *key == command_id) {
                picks.push(Pick {
                    index,
                    label_highlights: None,
                    tfidf: Some(*score),
                    description: None,
                });
            }
        }
    }
    // Duplicate labels get the command id as description.
    let mut by_label: HashMap<String, usize> = HashMap::new();
    for position in 0..picks.len() {
        let label = text(&commands[picks[position].index], "label").unwrap_or_default();
        if let Some(&existing) = by_label.get(&label) {
            let existing_id =
                text(&commands[picks[existing].index], "commandId").unwrap_or_default();
            picks[existing].description = Some(existing_id);
            let id = text(&commands[picks[position].index], "commandId").unwrap_or_default();
            picks[position].description = Some(id);
        } else {
            by_label.insert(label, position);
        }
    }
    // MRU order, tf-idf at the bottom, then by label.
    picks.sort_by(|a, b| {
        match (a.tfidf, b.tfidf) {
            (Some(a_score), Some(b_score)) => {
                if a_score != b_score {
                    return b_score.partial_cmp(&a_score).unwrap_or(Ordering::Equal);
                }
                let a_label = text(&commands[a.index], "label").unwrap_or_default();
                let b_label = text(&commands[b.index], "label").unwrap_or_default();
                return a_label.cmp(&b_label);
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => {}
        }
        let a_id = text(&commands[a.index], "commandId").unwrap_or_default();
        let b_id = text(&commands[b.index], "commandId").unwrap_or_default();
        match (history.get(&a_id), history.get(&b_id)) {
            (Some(a_counter), Some(b_counter)) => {
                return if a_counter > b_counter {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
        let a_label = text(&commands[a.index], "label").unwrap_or_default();
        let b_label = text(&commands[b.index], "label").unwrap_or_default();
        a_label.cmp(&b_label)
    });

    let mut out: Vec<Value> = Vec::new();
    let mut add_other_separator = false;
    let mut add_similar_separator = true;
    for (i, pick) in picks.iter().enumerate() {
        let command = &commands[pick.index];
        let command_id = text(command, "commandId").unwrap_or_default();
        let in_history = history.contains_key(&command_id);
        if i == 0 && in_history {
            out.push(json!({ "type": "separator", "label": "recently used" }));
            add_other_separator = true;
        }
        if add_similar_separator && pick.tfidf.is_some() {
            out.push(json!({ "type": "separator", "label": "similar commands" }));
            add_similar_separator = false;
        }
        if add_other_separator && pick.tfidf.is_none() && !in_history {
            out.push(json!({ "type": "separator", "label": "other commands" }));
            add_other_separator = false;
        }
        out.push(json!({
            "index": pick.index,
            "commandId": command_id,
            "label": text(command, "label"),
            "description": pick.description,
            "highlights": highlights_json(&pick.label_highlights),
            "recentlyUsed": in_history,
            "tfIdf": pick.tfidf.is_some(),
        }));
    }
    Value::Array(out)
}

/// The indentation tab-size picks (`indentation.js`): 1..8 with
/// the configured/default/current descriptions, and the index to
/// activate (the model's tab size, capped).
pub fn indentation_picks(creation_tab_size: i64, model_tab_size: i64) -> Value {
    let picks: Vec<Value> = (1..=8)
        .map(|n| {
            let description = if n == creation_tab_size && n == model_tab_size {
                Some("Configured Tab Size")
            } else if n == creation_tab_size {
                Some("Default Tab Size")
            } else if n == model_tab_size {
                Some("Current Tab Size")
            } else {
                None
            };
            json!({
                "id": n.to_string(),
                "label": n.to_string(),
                "description": description,
            })
        })
        .collect();
    json!({
        "picks": picks,
        "activeIndex": (model_tab_size - 1).min(7).max(0),
        "placeHolder": "Select Tab Size for Current File",
    })
}

/// The find go-to-match index (`findController.js`
/// `toFindMatchIndex`): 1-based from the start, negative from
/// the end, `None` when invalid.
pub fn find_match_index(value: &str, matches_count: i64) -> Option<i64> {
    let index = js_parse_int(value, false)?;
    if index > 0 && index <= matches_count {
        Some(index - 1)
    } else if index < 0 && index >= -matches_count {
        Some(matches_count + index)
    } else {
        None
    }
}

/// List focus navigation (`QuickInputList.focus`): the next
/// active index for `what` (`first`, `second`, `last`, `next`,
/// `previous`, `nextPage`, `previousPage`, `nextSeparator`,
/// `previousSeparator`), looping for next/previous. `separators`
/// holds, per row, whether a separator label is attached to it
/// (a section starts there). `page_size` is the visible row
/// count the tree pages by.
pub fn focus_index(
    count: usize,
    active: i64,
    what: &str,
    separators: &[bool],
    page_size: usize,
) -> i64 {
    if count == 0 {
        return -1;
    }
    let last = count as i64 - 1;
    match what {
        "first" => 0,
        "second" => if count < 2 { 0 } else { 1 },
        "last" => last,
        "next" => {
            if active < 0 {
                0
            } else {
                (active + 1) % count as i64
            }
        }
        "previous" => {
            if active < 0 {
                last
            } else {
                (active - 1).rem_euclid(count as i64)
            }
        }
        "nextPage" => (active.max(0) + page_size.max(1) as i64).min(last),
        "previousPage" => (active.max(0) - page_size.max(1) as i64).max(0),
        "nextSeparator" | "previousSeparator" => {
            // Sections start at row 0 and at rows carrying a
            // separator label.
            let mut sections: Vec<i64> = vec![0];
            for (index, attached) in separators.iter().enumerate() {
                if *attached && index > 0 {
                    sections.push(index as i64);
                }
            }
            if sections.is_empty() {
                return active;
            }
            let current = sections
                .iter()
                .rposition(|start| *start <= active)
                .unwrap_or(0);
            if what == "nextSeparator" {
                let next = sections[(current + 1) % sections.len()];
                if next == active {
                    last
                } else {
                    next
                }
            } else {
                let at_start = active == sections[current];
                let delta: i64 = if at_start { -1 } else { 0 };
                sections[(current as i64 + delta).rem_euclid(sections.len() as i64) as usize]
            }
        }
        _ => active,
    }
}

/// The label of a key code (`KeyCodeUtils.toString`, the UI map).
fn key_code_label(code: u32) -> String {
    match code {
        1 => "Backspace".into(),
        2 => "Tab".into(),
        3 => "Enter".into(),
        4 => "Shift".into(),
        5 => "Ctrl".into(),
        6 => "Alt".into(),
        7 => "PauseBreak".into(),
        8 => "CapsLock".into(),
        9 => "Escape".into(),
        10 => "Space".into(),
        11 => "PageUp".into(),
        12 => "PageDown".into(),
        13 => "End".into(),
        14 => "Home".into(),
        15 => "LeftArrow".into(),
        16 => "UpArrow".into(),
        17 => "RightArrow".into(),
        18 => "DownArrow".into(),
        19 => "Insert".into(),
        20 => "Del".into(),
        21..=30 => (((code - 21) as u8 + b'0') as char).to_string(),
        31..=56 => (((code - 31) as u8 + b'A') as char).to_string(),
        57 => "Meta".into(),
        58 => "ContextMenu".into(),
        59..=82 => format!("F{}", code - 58),
        83 => "NumLock".into(),
        84 => "ScrollLock".into(),
        85 => ";".into(),
        86 => "=".into(),
        87 => ",".into(),
        88 => "-".into(),
        89 => ".".into(),
        90 => "/".into(),
        91 => "`".into(),
        92 => "[".into(),
        93 => "\\".into(),
        94 => "]".into(),
        95 => "'".into(),
        96 => "OEM_8".into(),
        97 => "OEM_102".into(),
        98..=107 => format!("NumPad{}", code - 98),
        108 => "NumPad_Multiply".into(),
        109 => "NumPad_Add".into(),
        110 => "NumPad_Separator".into(),
        111 => "NumPad_Subtract".into(),
        112 => "NumPad_Decimal".into(),
        113 => "NumPad_Divide".into(),
        _ => String::new(),
    }
}

/// A keybinding's label parts (`ResolvedKeybinding.getLabel` /
/// `getAriaLabel` over the standalone keybinding service):
/// chords of modifier+key parts. On macOS CtrlCmd is Cmd (⌘ in
/// the label, `Command` in aria), WinCtrl is Ctrl; elsewhere
/// CtrlCmd is Ctrl and WinCtrl is the Windows key.
pub fn keybinding_label(binding: u32, is_mac: bool) -> Value {
    if binding == 0 {
        return Value::Null;
    }
    let part = |bits: u32| -> Vec<String> {
        let mut parts = Vec::new();
        if bits & 2048 != 0 {
            parts.push(if is_mac { "⌘".into() } else { "Ctrl".into() });
        }
        if bits & 1024 != 0 {
            parts.push(if is_mac { "⇧".into() } else { "Shift".into() });
        }
        if bits & 512 != 0 {
            parts.push(if is_mac { "⌥".into() } else { "Alt".into() });
        }
        if bits & 256 != 0 {
            parts.push(if is_mac { "⌃".into() } else { "Win".into() });
        }
        let key = key_code_label(bits & 0xff);
        if !key.is_empty() {
            parts.push(key);
        }
        parts
    };
    let aria_part = |bits: u32| -> Vec<String> {
        let mut parts = Vec::new();
        if bits & 2048 != 0 {
            parts.push(if is_mac { "Command".into() } else { "Control".into() });
        }
        if bits & 1024 != 0 {
            parts.push("Shift".into());
        }
        if bits & 512 != 0 {
            parts.push(if is_mac { "Option".into() } else { "Alt".into() });
        }
        if bits & 256 != 0 {
            parts.push(if is_mac { "Control".into() } else { "Windows".into() });
        }
        let key = key_code_label(bits & 0xff);
        if !key.is_empty() {
            parts.push(key);
        }
        parts
    };
    let first = binding & 0xffff;
    let second = binding >> 16;
    let mut chords = vec![part(first)];
    let mut aria_chords = vec![aria_part(first)];
    if second != 0 {
        chords.push(part(second));
        aria_chords.push(aria_part(second));
    }
    let label = chords
        .iter()
        .map(|parts| parts.join(if is_mac { "" } else { "+" }))
        .collect::<Vec<_>>()
        .join(" ");
    let aria_label = aria_chords
        .iter()
        .map(|parts| parts.join("+"))
        .collect::<Vec<_>>()
        .join(" ");
    json!({
        "label": label,
        "ariaLabel": aria_label,
        "chords": chords,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_resolution() {
        assert_eq!(provider_for_value("")["id"], "help");
        assert_eq!(provider_for_value("?")["id"], "help");
        assert_eq!(provider_for_value("foo")["id"], "help");
        assert_eq!(provider_for_value(":12")["id"], "gotoLine");
        assert_eq!(provider_for_value("::12")["id"], "gotoOffset");
        assert_eq!(provider_for_value("@:")["id"], "outline");
        assert_eq!(provider_for_value(">find")["id"], "commands");
    }

    #[test]
    fn goto_line_parsing() {
        assert_eq!(
            goto_line_parse("", 30, 100, false)["label"],
            "Type a line number to go to (from 1 to 30)."
        );
        assert_eq!(goto_line_parse("5", 30, 100, false)["lineNumber"], 5);
        assert_eq!(goto_line_parse("-1", 30, 100, false)["lineNumber"], 30);
        assert_eq!(goto_line_parse("999", 30, 100, false)["lineNumber"], 30);
        assert_eq!(goto_line_parse("0", 30, 100, false)["lineNumber"], 1);
        assert_eq!(goto_line_parse(":12", 30, 100, false)["offset"], 11);
        assert_eq!(goto_line_parse(":12", 30, 100, true)["offset"], 12);
        assert_eq!(goto_line_parse(":-1", 30, 100, false)["offset"], 100);
        assert_eq!(
            goto_line_parse(":", 30, 100, false)["label"],
            "Type a character position to go to (from 1 to 100)."
        );
        let column = goto_line_column(5, Some("3"), true, "abcdef", 7, 4);
        assert_eq!(column["column"], 3);
        assert_eq!(column["label"], "Press 'Enter' to go to line 5 at column 3.");
        let no_column = goto_line_column(5, None, false, "abcdef", 7, 4);
        assert_eq!(
            no_column["label"],
            "Press 'Enter' to go to line 5 or enter colon : to add a column number."
        );
        // A tab counts to the next tab stop.
        assert_eq!(visible_column_from_column("\tab", 2, 4), 4);
        assert_eq!(column_from_visible_column("\tab", 4, 4), 2);
    }

    #[test]
    fn filtering_and_sorting() {
        let items = vec![
            json!({ "label": "Go to Line/Column..." }),
            json!({ "label": "Go to Symbol..." }),
            json!({ "label": "Find" }),
        ];
        let rows = filter_picks(&items, "go to", true, false, false, true);
        assert_eq!(rows.as_array().unwrap().len(), 2);
        let rows = filter_picks(&items, "gtx", true, false, false, true);
        assert_eq!(rows.as_array().unwrap().len(), 0);
        let rows = filter_picks(&items, "GTL", true, false, false, true);
        assert_eq!(rows.as_array().unwrap().len(), 1);
    }

    #[test]
    fn command_picks_mru_and_separators() {
        let commands = vec![
            json!({ "commandId": "a", "label": "Alpha" }),
            json!({ "commandId": "b", "label": "Beta" }),
            json!({ "commandId": "c", "label": "Gamma" }),
        ];
        let rows = command_picks(&commands, "", &[json!(["b", 3])]);
        let labels: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            ["recently used", "Beta", "other commands", "Alpha", "Gamma"]
        );
    }

    #[test]
    fn find_match_and_focus() {
        assert_eq!(find_match_index("2", 5), Some(1));
        assert_eq!(find_match_index("-1", 5), Some(4));
        assert_eq!(find_match_index("0", 5), None);
        assert_eq!(find_match_index("x", 5), None);
        assert_eq!(focus_index(3, 2, "next", &[false; 3], 10), 0);
        assert_eq!(focus_index(3, 0, "previous", &[false; 3], 10), 2);
        assert_eq!(
            focus_index(6, 0, "nextSeparator", &[false, false, false, true, false, false], 10),
            3
        );
    }

    #[test]
    fn keybinding_labels() {
        let label = keybinding_label(2048 | 37, false);
        assert_eq!(label["label"], "Ctrl+G");
        assert_eq!(label["ariaLabel"], "Control+G");
        let chord = keybinding_label(
            (2048 | 41) | ((2048 | 33) << 16),
            false,
        );
        assert_eq!(chord["label"], "Ctrl+K Ctrl+C");
    }
}
