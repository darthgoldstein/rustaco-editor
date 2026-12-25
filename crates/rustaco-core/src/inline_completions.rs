//! Inline completions (`editor/contrib/inlineCompletions`): the
//! computation Monaco puts in `model/computeGhostText.js`,
//! `model/ghostText.js`, `model/singleTextEditHelpers.js`,
//! `model/inlineCompletionIsVisible.js`, the partial-accept index
//! computation of `model/inlineCompletionsModel.js`, and the
//! `InlineEditorSuggest` option validation of `editorOptions.js`.
//!
//! The controller, provider collection and timers are the shell's
//! glue; the ghost-text DOM is the wasm view's
//! (`inline_widget.rs`) plus injected-text decorations. Strings
//! crossing this boundary are measured in UTF-16 code units, as
//! JavaScript measures them; columns are 1-based UTF-16 columns.

use serde_json::{json, Value};

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn from_utf16(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn boolean(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(default)
}

fn string_set(value: Option<&Value>, default: &str, allowed: &[&str]) -> String {
    match value.and_then(Value::as_str) {
        Some(v) if allowed.contains(&v) => v.to_string(),
        _ => default.to_string(),
    }
}

/// The `inlineSuggest` editor option (`InlineEditorSuggest.validate`).
#[derive(Clone, Debug, PartialEq)]
pub struct InlineSuggestOptions {
    pub enabled: bool,
    pub mode: String,
    pub show_toolbar: String,
    pub suppress_suggestions: bool,
    pub keep_on_blur: bool,
    pub font_family: String,
    pub syntax_highlighting_enabled: bool,
    pub min_show_delay: i64,
    pub suppress_in_snippet_mode: bool,
    pub edits_enabled: bool,
    pub edits_show_collapsed: bool,
    pub edits_render_side_by_side: String,
    pub edits_allow_code_shifting: String,
    pub edits_show_long_distance_hint: bool,
    pub edits_long_distance_hint_context_line_count: i64,
    pub trigger_command_on_provider_change: bool,
    pub experimental_suppress_inline_suggestions: String,
    pub experimental_show_on_suggest_conflict: String,
    pub experimental_empty_response_information: bool,
}

impl Default for InlineSuggestOptions {
    fn default() -> Self {
        InlineSuggestOptions {
            enabled: true,
            mode: "subwordSmart".to_string(),
            show_toolbar: "onHover".to_string(),
            suppress_suggestions: false,
            keep_on_blur: false,
            font_family: "default".to_string(),
            syntax_highlighting_enabled: true,
            min_show_delay: 0,
            suppress_in_snippet_mode: true,
            edits_enabled: true,
            edits_show_collapsed: false,
            edits_render_side_by_side: "auto".to_string(),
            edits_allow_code_shifting: "always".to_string(),
            edits_show_long_distance_hint: true,
            edits_long_distance_hint_context_line_count: 0,
            trigger_command_on_provider_change: false,
            experimental_suppress_inline_suggestions: String::new(),
            experimental_show_on_suggest_conflict: "never".to_string(),
            experimental_empty_response_information: true,
        }
    }
}

impl InlineSuggestOptions {
    pub fn validate(input: Option<&Value>) -> InlineSuggestOptions {
        let defaults = InlineSuggestOptions::default();
        let Some(input) = input.filter(|v| v.is_object()) else {
            return defaults;
        };
        let edits = input.get("edits").filter(|v| v.is_object());
        let experimental = input.get("experimental").filter(|v| v.is_object());
        let clamped = |value: Option<&Value>, default: i64, min: i64, max: i64| {
            match value.and_then(Value::as_f64) {
                Some(n) if n.is_finite() => (n as i64).clamp(min, max),
                _ => default,
            }
        };
        InlineSuggestOptions {
            enabled: boolean(input.get("enabled"), defaults.enabled),
            mode: string_set(
                input.get("mode"),
                &defaults.mode,
                &["prefix", "subword", "subwordSmart"],
            ),
            show_toolbar: string_set(
                input.get("showToolbar"),
                &defaults.show_toolbar,
                &["always", "onHover", "never"],
            ),
            suppress_suggestions: boolean(
                input.get("suppressSuggestions"),
                defaults.suppress_suggestions,
            ),
            keep_on_blur: boolean(input.get("keepOnBlur"), defaults.keep_on_blur),
            font_family: input
                .get("fontFamily")
                .and_then(Value::as_str)
                .unwrap_or(&defaults.font_family)
                .to_string(),
            syntax_highlighting_enabled: boolean(
                input.get("syntaxHighlightingEnabled"),
                defaults.syntax_highlighting_enabled,
            ),
            min_show_delay: clamped(input.get("minShowDelay"), 0, 0, 10000),
            suppress_in_snippet_mode: boolean(
                input.get("suppressInSnippetMode"),
                defaults.suppress_in_snippet_mode,
            ),
            edits_enabled: boolean(
                edits.and_then(|e| e.get("enabled")),
                defaults.edits_enabled,
            ),
            edits_show_collapsed: boolean(
                edits.and_then(|e| e.get("showCollapsed")),
                defaults.edits_show_collapsed,
            ),
            edits_render_side_by_side: string_set(
                edits.and_then(|e| e.get("renderSideBySide")),
                &defaults.edits_render_side_by_side,
                &["auto", "never"],
            ),
            edits_allow_code_shifting: string_set(
                edits.and_then(|e| e.get("allowCodeShifting")),
                &defaults.edits_allow_code_shifting,
                &["always", "horizontal", "never"],
            ),
            edits_show_long_distance_hint: boolean(
                edits.and_then(|e| e.get("showLongDistanceHint")),
                defaults.edits_show_long_distance_hint,
            ),
            edits_long_distance_hint_context_line_count: clamped(
                edits.and_then(|e| e.get("longDistanceHintContextLineCount")),
                0,
                0,
                10,
            ),
            trigger_command_on_provider_change: boolean(
                input.get("triggerCommandOnProviderChange"),
                defaults.trigger_command_on_provider_change,
            ),
            experimental_suppress_inline_suggestions: experimental
                .and_then(|e| e.get("suppressInlineSuggestions"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            experimental_show_on_suggest_conflict: string_set(
                experimental.and_then(|e| e.get("showOnSuggestConflict")),
                &defaults.experimental_show_on_suggest_conflict,
                &["always", "never", "whenSuggestListIsIncomplete"],
            ),
            experimental_empty_response_information: boolean(
                experimental.and_then(|e| e.get("emptyResponseInformation")),
                defaults.experimental_empty_response_information,
            ),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "mode": self.mode,
            "showToolbar": self.show_toolbar,
            "suppressSuggestions": self.suppress_suggestions,
            "keepOnBlur": self.keep_on_blur,
            "fontFamily": self.font_family,
            "syntaxHighlightingEnabled": self.syntax_highlighting_enabled,
            "minShowDelay": self.min_show_delay,
            "suppressInSnippetMode": self.suppress_in_snippet_mode,
            "edits": {
                "enabled": self.edits_enabled,
                "showCollapsed": self.edits_show_collapsed,
                "renderSideBySide": self.edits_render_side_by_side,
                "allowCodeShifting": self.edits_allow_code_shifting,
                "showLongDistanceHint": self.edits_show_long_distance_hint,
                "longDistanceHintContextLineCount":
                    self.edits_long_distance_hint_context_line_count,
            },
            "triggerCommandOnProviderChange": self.trigger_command_on_provider_change,
            "experimental": {
                "suppressInlineSuggestions":
                    self.experimental_suppress_inline_suggestions,
                "showOnSuggestConflict":
                    self.experimental_show_on_suggest_conflict,
                "emptyResponseInformation":
                    self.experimental_empty_response_information,
            },
        })
    }
}

/// One ghost text part (`GhostTextPart`): text shown at `column`.
#[derive(Clone, Debug, PartialEq)]
pub struct GhostTextPart {
    pub column: i64,
    pub text: String,
    pub preview: bool,
}

impl GhostTextPart {
    pub fn to_json(&self) -> Value {
        json!({ "column": self.column, "text": self.text, "preview": self.preview })
    }
    /// The part's lines (`splitLines`).
    pub fn lines(&self) -> Vec<String> {
        split_lines(&self.text)
    }
}

/// `splitLines` of `base/common/strings.js`.
pub fn split_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let units = utf16(text);
    let mut start = 0usize;
    let mut i = 0usize;
    while i < units.len() {
        if units[i] == b'\r' as u16 {
            lines.push(from_utf16(&units[start..i]));
            if i + 1 < units.len() && units[i + 1] == b'\n' as u16 {
                i += 1;
            }
            i += 1;
            start = i;
        } else if units[i] == b'\n' as u16 {
            lines.push(from_utf16(&units[start..i]));
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(from_utf16(&units[start..]));
    lines
}

fn common_prefix_length(a: &[u16], b: &[u16]) -> usize {
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    i
}

/// A single text edit: range (1-based) plus replacement text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
    pub start_line: i64,
    pub start_column: i64,
    pub end_line: i64,
    pub end_column: i64,
    pub text: String,
}

/// `singleTextRemoveCommonPrefix`: `value_in_range` is the model's
/// text in the edit range (LF), `valid_range` optionally clips it.
pub fn remove_common_prefix(
    edit: &TextEdit,
    value_in_range: &str,
    valid_range: Option<(i64, i64, i64, i64)>,
) -> TextEdit {
    // Intersecting the edit range with the valid range; the caller
    // passes the value of the intersected range.
    let (range_start_line, range_start_column, range_end_line, range_end_column) =
        match valid_range {
            Some((sl, sc, el, ec)) => {
                let start = if (edit.start_line, edit.start_column) > (sl, sc) {
                    (edit.start_line, edit.start_column)
                } else {
                    (sl, sc)
                };
                let end = if (edit.end_line, edit.end_column) < (el, ec) {
                    (edit.end_line, edit.end_column)
                } else {
                    (el, ec)
                };
                if start > end {
                    return edit.clone();
                }
                (start.0, start.1, end.0, end.1)
            }
            None => (
                edit.start_line,
                edit.start_column,
                edit.end_line,
                edit.end_column,
            ),
        };
    let _ = (range_start_line, range_end_line);
    let normalized = edit.text.replace("\r\n", "\n");
    let value = utf16(value_in_range);
    let text = utf16(&normalized);
    let prefix = common_prefix_length(&value, &text);
    // `TextLength.ofText(value.substring(0, prefix)).addToPosition(start)`.
    let prefix_text = from_utf16(&value[..prefix]);
    let prefix_lines = split_lines(&prefix_text);
    let (start_line, start_column) = if prefix_lines.len() > 1 {
        (
            edit.start_line + prefix_lines.len() as i64 - 1,
            utf16(prefix_lines.last().unwrap()).len() as i64 + 1,
        )
    } else {
        (edit.start_line, edit.start_column + prefix as i64)
    };
    let _ = range_start_column;
    let _ = range_end_column;
    TextEdit {
        start_line,
        start_column,
        end_line: edit.end_line,
        end_column: edit.end_column,
        text: from_utf16(&text[prefix..]),
    }
}

/// `singleTextEditAugments`: the edit replaces at least the base
/// range and its text starts with the base text.
pub fn edit_augments(edit: &TextEdit, base: &TextEdit) -> bool {
    edit.text.starts_with(&base.text)
        && (edit.start_line, edit.start_column) == (base.start_line, base.start_column)
        && (base.end_line, base.end_column) <= (edit.end_line, edit.end_column)
}

struct DiffChange {
    original_start: usize,
    original_length: usize,
    modified_start: usize,
    modified_length: usize,
}

/// The LCS diff of `base/common/diff/diff.js` (`LcsDiff.ComputeDiff(false)`)
/// over element arrays, as the change list Monaco returns. A dynamic
/// programming LCS: the same minimal change set, with ties broken
/// towards deletions while backtracking.
fn lcs_diff(original: &[i64], modified: &[i64]) -> Vec<DiffChange> {
    let n = original.len();
    let m = modified.len();
    // dp[i][j] = LCS length of original[i..], modified[j..].
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if original[i] == modified[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut changes = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n || j < m {
        if i < n && j < m && original[i] == modified[j] {
            i += 1;
            j += 1;
            continue;
        }
        let change = DiffChange {
            original_start: i,
            original_length: 0,
            modified_start: j,
            modified_length: 0,
        };
        let mut change = change;
        while i < n || j < m {
            if i < n && j < m && original[i] == modified[j] {
                break;
            }
            if j < m && (i >= n || dp[i][j + 1] > dp[i + 1][j]) {
                change.modified_length += 1;
                j += 1;
            } else if i < n {
                change.original_length += 1;
                i += 1;
            } else {
                change.modified_length += 1;
                j += 1;
            }
        }
        changes.push(change);
    }
    changes
}

/// `smartDiff` of `computeGhostText.js`: bracket-aware element
/// encoding, then the LCS diff. `None` for over-long strings.
fn smart_diff(
    original: &[u16],
    modified: &[u16],
    smart_bracket_matching: bool,
) -> Option<Vec<DiffChange>> {
    if original.len() > 5000 || modified.len() > 5000 {
        return None;
    }
    let max_char_code = original
        .iter()
        .chain(modified.iter())
        .max()
        .copied()
        .unwrap_or(0) as i64;
    let elements = |source: &[u16]| -> Vec<i64> {
        let mut level: i64 = 0;
        let mut group: i64 = 0;
        let mut out = Vec::with_capacity(source.len());
        for &unit in source {
            if smart_bracket_matching && unit == b'(' as u16 {
                let id = group * 100 + level;
                out.push(max_char_code + 2 * id + 1);
                level += 1;
            } else if smart_bracket_matching && unit == b')' as u16 {
                level = (level - 1).max(0);
                let id = group * 100 + level;
                out.push(max_char_code + 2 * id + 1 + 1);
                if level == 0 {
                    group += 1;
                }
            } else {
                out.push(i64::from(unit));
            }
        }
        out
    };
    Some(lcs_diff(&elements(original), &elements(modified)))
}

fn deleted_characters(changes: &[DiffChange]) -> usize {
    changes.iter().map(|c| c.original_length).sum()
}

/// `cachingDiff` without the cache (the cache is an optimisation).
fn caching_diff(original: &[u16], modified: &[u16]) -> Option<Vec<DiffChange>> {
    let mut changes = smart_diff(original, modified, true)?;
    let deleted = deleted_characters(&changes);
    if deleted > 0 {
        if let Some(new_changes) = smart_diff(original, modified, false) {
            if deleted_characters(&new_changes) < deleted {
                changes = new_changes;
            }
        }
    }
    Some(changes)
}

fn leading_whitespace_len(units: &[u16]) -> usize {
    // `getLeadingWhitespace`: spaces and tabs.
    units
        .iter()
        .take_while(|&&u| u == b' ' as u16 || u == b'\t' as u16)
        .count()
}

/// `computeGhostText`: the ghost text parts for `edit` on its line,
/// or `None` when Monaco shows none. `source_line` is the model's
/// line content, `value_in_range` the model's text in the edit
/// range (LF) before common-prefix removal, `mode` one of
/// `prefix`/`subword`/`subwordSmart`, `cursor_column` the cursor
/// column on the edit line (0 when elsewhere), and
/// `preview_suffix_length` the suggest-preview suffix split.
pub fn compute_ghost_text(
    edit: &TextEdit,
    source_line: &str,
    value_in_range: &str,
    mode: &str,
    cursor_column: i64,
    preview_suffix_length: usize,
) -> Option<Vec<GhostTextPart>> {
    let mut e = remove_common_prefix(edit, value_in_range, None);
    if e.end_line != e.start_line {
        return None;
    }
    let source = utf16(source_line);
    let source_indentation_length = leading_whitespace_len(&source);
    let suggestion_touches_indentation =
        (e.start_column - 1) as usize <= source_indentation_length;
    if suggestion_touches_indentation {
        let text_units = utf16(&e.text);
        let suggestion_added_indentation = leading_whitespace_len(&text_units);
        let replaced_indentation: Vec<u16> = source
            [(e.start_column - 1) as usize..source_indentation_length]
            .to_vec();
        let new_start_column = if e.start_column + replaced_indentation.len() as i64
            <= e.end_column
        {
            e.start_column + replaced_indentation.len() as i64
        } else {
            e.end_column
        };
        let suggestion_without_indentation: Vec<u16> =
            if text_units.starts_with(&replaced_indentation) {
                text_units[replaced_indentation.len()..].to_vec()
            } else {
                text_units[suggestion_added_indentation..].to_vec()
            };
        e = TextEdit {
            start_line: e.start_line,
            start_column: new_start_column,
            end_line: e.end_line,
            end_column: e.end_column,
            text: from_utf16(&suggestion_without_indentation),
        };
    }
    // The value to be replaced after the adjustments above.
    let value_to_be_replaced: Vec<u16> = source
        [(e.start_column - 1) as usize..(e.end_column - 1) as usize]
        .to_vec();
    let text_units = utf16(&e.text);
    let changes = caching_diff(&value_to_be_replaced, &text_units)?;
    let mut parts = Vec::new();
    if mode == "prefix" {
        let filtered: Vec<&DiffChange> =
            changes.iter().filter(|c| c.original_length == 0).collect();
        if filtered.len() > 1
            || (filtered.len() == 1 && filtered[0].original_start != value_to_be_replaced.len())
        {
            return None;
        }
    }
    let preview_start = text_units.len().saturating_sub(preview_suffix_length);
    for c in &changes {
        let insert_column =
            e.start_column + c.original_start as i64 + c.original_length as i64;
        if mode == "subwordSmart" && cursor_column > 0 && insert_column < cursor_column {
            return None;
        }
        if c.original_length > 0 {
            return None;
        }
        if c.modified_length == 0 {
            continue;
        }
        let modified_end = c.modified_start + c.modified_length;
        let non_preview_end = c
            .modified_start
            .max(modified_end.min(preview_start));
        let non_preview = &text_units[c.modified_start..non_preview_end];
        let italic = &text_units[non_preview_end..modified_end.max(c.modified_start)];
        if !non_preview.is_empty() {
            parts.push(GhostTextPart {
                column: insert_column,
                text: from_utf16(non_preview),
                preview: false,
            });
        }
        if !italic.is_empty() {
            parts.push(GhostTextPart {
                column: insert_column,
                text: from_utf16(italic),
                preview: true,
            });
        }
    }
    Some(parts)
}

/// `matchesSubString` of `base/common/filters.js` (existence only):
/// `word` is a case-insensitive subsequence of `against`, matched
/// greedily from the left as Monaco's recursion does.
pub fn matches_sub_string(word: &str, against: &str) -> bool {
    let word: Vec<u16> = utf16(&word.to_lowercase());
    let against: Vec<u16> = utf16(&against.to_lowercase());
    if word.len() > against.len() {
        return false;
    }
    fn rec(word: &[u16], against: &[u16], i: usize, j: usize) -> bool {
        if i == word.len() {
            return true;
        }
        if j == against.len() {
            return false;
        }
        if word[i] == against[j] {
            return rec(word, against, i + 1, j + 1);
        }
        rec(word, against, i, j + 1)
    }
    rec(&word, &against, 0, 0)
}

/// `inlineCompletionIsVisible`: whether the (minimised) edit would
/// show as ghost text at the cursor. `value_in_range` is the model
/// text in the edit range (LF); `line_indent_column` is
/// `getLineIndentColumn` of the edit's start line.
pub fn is_visible(
    edit: &TextEdit,
    value_in_range: &str,
    cursor_line: i64,
    cursor_column: i64,
    line_indent_column: i64,
) -> bool {
    let minimized = remove_common_prefix(edit, value_in_range, None);
    if cursor_line != minimized.start_line {
        return false;
    }
    if minimized.start_line == minimized.end_line
        && minimized.start_column == minimized.end_column
        && minimized.text.is_empty()
    {
        return false;
    }
    // The value in the minimised range: the tail of the original
    // value after the removed common prefix.
    let original_units = utf16(value_in_range);
    let removed = original_units.len()
        - utf16(&minimized_range_value(value_in_range, edit, &minimized)).len();
    let original_value = from_utf16(&original_units[removed..]);
    let filter_text = minimized.text.clone();
    let cursor_index = (cursor_column - minimized.start_column).max(0) as usize;
    let split = |text: &str, index: usize| -> (String, String) {
        let units = utf16(text);
        let index = index.min(units.len());
        (
            from_utf16(&units[..index]),
            from_utf16(&units[index..]),
        )
    };
    let (mut filter_before, mut filter_after) = split(&filter_text, cursor_index);
    let (mut original_before, mut original_after) = split(&original_value, cursor_index);
    if minimized.start_column <= line_indent_column {
        original_before = original_before.trim_start().to_string();
        if original_before.is_empty() {
            original_after = original_after.trim_start().to_string();
        }
        filter_before = filter_before.trim_start().to_string();
        if filter_before.is_empty() {
            filter_after = filter_after.trim_start().to_string();
        }
    }
    filter_before.starts_with(&original_before)
        && matches_sub_string(&original_after, &filter_after)
}

/// The model text in the minimised range, derived from the value in
/// the original range: everything from the minimised start on.
fn minimized_range_value(value_in_range: &str, edit: &TextEdit, minimized: &TextEdit) -> String {
    // Offset of the minimised start within the original value.
    let lines: Vec<&str> = value_in_range.split('\n').collect();
    let line_index = (minimized.start_line - edit.start_line) as usize;
    let mut offset = 0usize;
    for line in lines.iter().take(line_index) {
        offset += utf16(line).len() + 1;
    }
    let column_offset = if line_index == 0 {
        (minimized.start_column - edit.start_column) as usize
    } else {
        (minimized.start_column - 1) as usize
    };
    let units = utf16(value_in_range);
    let start = (offset + column_offset).min(units.len());
    from_utf16(&units[start..])
}

/// The accept-next-word index of `acceptNextWord`: `word_match` is
/// the language word-definition match in the ghost text as
/// `(index, length)` in UTF-16 units, found by the shell's RegExp.
pub fn accept_next_word_index(text: &str, word_match: Option<(usize, usize)>) -> usize {
    let units = utf16(text);
    let mut accept_until = match word_match {
        Some((0, length)) => length,
        Some((index, _)) => index,
        None => units.len(),
    };
    // The first whitespace run.
    let is_ws = |u: u16| char::from_u32(u32::from(u)).is_some_and(|c| c.is_whitespace());
    if let Some(start) = units.iter().position(|&u| is_ws(u)) {
        let mut end = start;
        while end < units.len() && is_ws(units[end]) {
            end += 1;
        }
        if end < accept_until {
            accept_until = end;
        }
    }
    accept_until
}

/// The accept-next-line index of `acceptNextLine`.
pub fn accept_next_line_index(text: &str) -> usize {
    let units = utf16(text);
    match units.iter().position(|&u| u == b'\n' as u16) {
        Some(index) => index + 1,
        None => units.len(),
    }
}

/// `getIndentationInfo`: whether the ghost text starts with
/// indentation, and whether that indentation is less than a tab
/// stop. `line_indent_column` is `getLineIndentColumn` of the
/// ghost line; `tab_size` the model's.
pub fn indentation_info(
    first_part_column: i64,
    first_line: &str,
    line_indent_column: i64,
    tab_size: i64,
) -> (bool, bool) {
    let mut starts_with_indentation = false;
    let mut less_than_tab_size = true;
    if first_part_column <= line_indent_column {
        let units = utf16(first_line);
        let first_non_ws = units
            .iter()
            .position(|&u| u != b' ' as u16 && u != b'\t' as u16)
            .map(|i| i as i64)
            .unwrap_or(units.len() as i64 - 1);
        starts_with_indentation = first_non_ws > 0;
        // `CursorColumns.visibleColumnFromColumn`.
        let mut visible = 0i64;
        for &unit in units.iter().take(first_non_ws.max(0) as usize) {
            if unit == b'\t' as u16 {
                visible += tab_size - (visible % tab_size);
            } else {
                visible += 1;
            }
        }
        less_than_tab_size = visible < tab_size;
    }
    (starts_with_indentation, less_than_tab_size)
}

/// `computeGhostTextViewData`: splits ghost parts into inline texts
/// on the ghost line and additional lines below it. Returns
/// `(inline_texts, additional_lines, hidden_range)` where inline
/// texts are `(column, text, preview)`, additional lines are
/// `(content, decorations)` with decorations `(start, end)` column
/// ranges of ghost text, and the hidden range is the column range
/// of the original line hidden behind the additional lines.
pub fn ghost_text_view_data(
    parts: &[GhostTextPart],
    line_content: &str,
) -> (
    Vec<(i64, String, bool)>,
    Vec<(String, Vec<(i64, i64)>)>,
    Option<(i64, i64)>,
) {
    let line = utf16(line_content);
    let mut inline_texts: Vec<(i64, String, bool)> = Vec::new();
    let mut additional: Vec<(String, Vec<(i64, i64)>)> = Vec::new();
    let mut hidden_start: Option<i64> = None;
    let mut last_idx = 0usize;
    let add_to_additional = |additional: &mut Vec<(String, Vec<(i64, i64)>)>,
                             gh_lines: &[String],
                             ghost: bool| {
        let mut rest: &[String] = gh_lines;
        if let Some(last) = additional.last_mut() {
            if ghost {
                let start = utf16(&last.0).len() as i64 + 1;
                last.1
                    .push((start, start + utf16(&rest[0]).len() as i64));
            }
            last.0.push_str(&rest[0]);
            rest = &rest[1..];
        }
        for gh_line in rest {
            let decorations = if ghost {
                vec![(1, utf16(gh_line).len() as i64 + 1)]
            } else {
                Vec::new()
            };
            additional.push((gh_line.clone(), decorations));
        }
    };
    for part in parts {
        let gh_lines = part.lines();
        let mut rest: &[String] = &gh_lines;
        if hidden_start.is_none() {
            inline_texts.push((part.column, gh_lines[0].clone(), part.preview));
            rest = &gh_lines[1..];
        } else {
            let between = from_utf16(&line[last_idx..(part.column - 1) as usize]);
            add_to_additional(&mut additional, &[between], false);
        }
        if !rest.is_empty() {
            add_to_additional(&mut additional, rest, true);
            if hidden_start.is_none() && part.column <= line.len() as i64 {
                hidden_start = Some(part.column);
            }
        }
        last_idx = (part.column - 1) as usize;
    }
    // The original suffix after the last part joins the last
    // additional line (rendered, not ghost-styled).
    if hidden_start.is_some() {
        let suffix = from_utf16(&line[last_idx..]);
        if let Some(last) = additional.last_mut() {
            last.0.push_str(&suffix);
        }
    }
    let hidden_range = hidden_start.map(|start| (start, line.len() as i64 + 1));
    (inline_texts, additional, hidden_range)
}

/// The ghost view's `InlineCompletionViewData` (the telemetry the
/// `handleItemDidShow` `EditDeltaInfo` and the end-of-lifetime
/// summary are built from), as JSON with Monaco's field names.
/// `cursor_column` is the selection start column when the ghost was
/// shown. Character counts are UTF-16 lengths, as Monaco's
/// `text.length`/`getTextLength` are.
pub fn ghost_telemetry_view_data(
    parts: &[GhostTextPart],
    line_content: &str,
    cursor_column: i64,
) -> Value {
    let (inline_texts, additional, _hidden) = ghost_text_view_data(parts, line_content);
    let disjoint: Vec<&(i64, String, bool)> =
        inline_texts.iter().filter(|(_, text, _)| !text.is_empty()).collect();
    let has_insertion = !disjoint.is_empty();
    let inline_chars: i64 = disjoint
        .iter()
        .map(|(_, text, _)| utf16(text).len() as i64)
        .sum();
    let additional_chars: i64 = additional
        .iter()
        .map(|(content, _)| utf16(content).len() as i64)
        .sum();
    json!({
        "cursorColumnDistance": (if has_insertion { disjoint[0].0 } else { 1 }) - cursor_column,
        "cursorLineDistance": if has_insertion {
            0
        } else {
            additional.iter().position(|(content, _)| !content.is_empty())
                .map(|index| index as i64 + 1)
                .unwrap_or(0)
        },
        "lineCountOriginal": if has_insertion { 1 } else { 0 },
        "lineCountModified": additional.len() as i64 + if has_insertion { 1 } else { 0 },
        "characterCountOriginal": 0,
        "characterCountModified": inline_chars + additional_chars,
        "disjointReplacements": disjoint.len() as i64 + if additional.is_empty() { 0 } else { 1 },
        "sameShapeReplacements": if disjoint.len() > 1 && additional.is_empty() {
            Value::Bool(disjoint.iter().all(|(_, text, _)| *text == disjoint[0].1))
        } else {
            Value::Null
        },
    })
}

/// `computeEditKind` for one replacement (`editKind.js`), as the
/// JSON string `InlineSuggestionEditKind.toString` produces.
/// `old_text` is the replaced text, `line_content`/`insert_column`
/// locate an insertion in its line.
pub fn edit_kind(old_text: &str, new_text: &str, line_content: &str, insert_column: i64) -> String {
    fn analyze(text: &str) -> Value {
        let lines: Vec<&str> = text.split(['\r', '\n']).collect();
        // `split(/\r\n|\r|\n/)`: a CRLF is one break.
        let line_count = text.matches('\n').count()
            + text
                .chars()
                .zip(text.chars().skip(1).chain([' ']))
                .filter(|(c, next)| *c == '\r' && *next != '\n')
                .count()
            + 1;
        if line_count > 1 {
            return json!({ "kind": "multiLine", "lineCount": line_count });
        }
        let _ = lines;
        let units = utf16(text);
        let is_single = units.len() == 1;
        let single_kind = if is_single {
            let c = text.chars().next().unwrap_or(' ');
            if ";,=+-*/{}()[]<>:'.!?&|^%@#~`\\'\"$".contains(c) {
                Some("syntactical")
            } else if c.is_ascii_alphanumeric() || c == '_' {
                Some("identifier")
            } else if c == ' ' || c == '\t' {
                Some("whitespace")
            } else {
                None
            }
        } else {
            None
        };
        let mut is_multiple_whitespace = false;
        let mut has_duplicated = false;
        let mut run = 0usize;
        let mut prev = '\0';
        for c in text.chars() {
            if c == ' ' || c == '\t' {
                run += 1;
                if run > 1 {
                    is_multiple_whitespace = true;
                }
                if prev == c {
                    has_duplicated = true;
                }
            } else {
                run = 0;
            }
            prev = c;
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        let is_word = words.len() == 1
            && words[0]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && words[0]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
        let mut shape = serde_json::Map::new();
        shape.insert("kind".into(), json!("singleLine"));
        shape.insert("isSingleCharacter".into(), json!(is_single));
        if let Some(kind) = single_kind {
            shape.insert("singleCharacterKind".into(), json!(kind));
        }
        shape.insert("isWord".into(), json!(is_word));
        shape.insert("isMultipleWords".into(), json!(words.len() > 1));
        shape.insert(
            "isMultipleWhitespace".into(),
            json!(is_multiple_whitespace),
        );
        shape.insert(
            "hasDuplicatedWhitespace".into(),
            json!(has_duplicated),
        );
        Value::Object(shape)
    }
    fn count_lines(text: &str) -> i64 {
        if text.is_empty() {
            0
        } else {
            (text.matches('\n').count()
                + text
                    .chars()
                    .zip(text.chars().skip(1).chain([' ']))
                    .filter(|(c, next)| *c == '\r' && *next != '\n')
                    .count()) as i64
        }
    }
    let deleted = utf16(old_text).len() as i64;
    let inserted = utf16(new_text).len() as i64;
    let edit = if old_text.is_empty() {
        let location = if line_content.trim().is_empty() {
            "emptyLine"
        } else if insert_column > utf16(line_content).len() as i64 {
            "endOfLine"
        } else if insert_column == 1 {
            "startOfLine"
        } else {
            "middleOfLine"
        };
        json!({
            "operation": "insert",
            "properties": { "textShape": analyze(new_text), "locationShape": location },
            "charactersInserted": inserted,
            "charactersDeleted": 0,
            "linesInserted": count_lines(new_text),
            "linesDeleted": 0,
        })
    } else if new_text.is_empty() {
        json!({
            "operation": "delete",
            "properties": {
                "textShape": analyze(old_text),
                "isAtEndOfLine": insert_column > utf16(line_content).len() as i64,
                "deletesEntireLineContent": false,
            },
            "charactersInserted": 0,
            "charactersDeleted": deleted,
            "linesInserted": 0,
            "linesDeleted": count_lines(old_text),
        })
    } else {
        let old_shape = analyze(old_text);
        let new_shape = analyze(new_text);
        let single = |shape: &Value| shape["kind"] == "singleLine";
        let word = |shape: &Value| shape["isWord"].as_bool().unwrap_or(false);
        json!({
            "operation": "replace",
            "properties": {
                "isWordToWordReplacement": single(&old_shape) && word(&old_shape)
                    && single(&new_shape) && word(&new_shape),
                "isAdditive": inserted > deleted,
                "isSubtractive": inserted < deleted,
                "isSingleLineToSingleLine": single(&old_shape) && single(&new_shape),
                "isSingleLineToMultiLine": single(&old_shape) && !single(&new_shape),
                "isMultiLineToSingleLine": !single(&old_shape) && single(&new_shape),
            },
            "charactersInserted": inserted,
            "charactersDeleted": deleted,
            "linesInserted": count_lines(new_text),
            "linesDeleted": count_lines(old_text),
        })
    };
    json!({ "edits": [edit] }).to_string()
}


/// One inner change of an inline edit: the character-level diff
/// Monaco's diff computer reports inside the edit's line range
/// (`InlineEditsView._determineRenderState`'s `stringChanges`).
#[derive(Clone, Debug, PartialEq)]
pub struct InlineInnerChange {
    pub original: TextEdit,
    pub modified_start_line: i64,
    pub modified_start_column: i64,
    pub modified_end_line: i64,
    pub modified_end_column: i64,
    pub original_text: String,
    pub modified_text: String,
}

fn position_after(start_line: i64, start_column: i64, text: &str) -> (i64, i64) {
    let lines = split_lines(text);
    if lines.len() <= 1 {
        (start_line, start_column + utf16(text).len() as i64)
    } else {
        (
            start_line + lines.len() as i64 - 1,
            utf16(lines.last().unwrap()).len() as i64 + 1,
        )
    }
}

/// The inner changes of replacing `original` (the text in the edit
/// range) with the edit text: common prefix/suffix trimmed, then a
/// character LCS diff. Very large edits (past the prefilter bound)
/// collapse to one change, as a whole-document scan per keystroke
/// would be worse than the coarser view.
pub fn inline_inner_changes(edit: &TextEdit, original: &str) -> Vec<InlineInnerChange> {
    let original_units = utf16(&original.replace("\r\n", "\n"));
    let modified_units = utf16(&edit.text.replace("\r\n", "\n"));
    let mut prefix = common_prefix_length(&original_units, &modified_units);
    let mut suffix = 0usize;
    while suffix < original_units.len() - prefix
        && suffix < modified_units.len() - prefix
        && original_units[original_units.len() - 1 - suffix]
            == modified_units[modified_units.len() - 1 - suffix]
    {
        suffix += 1;
    }
    // Do not split a surrogate pair at the trim points.
    let is_low = |u: u16| (0xDC00..0xE000).contains(&u);
    if prefix > 0
        && prefix < original_units.len()
        && is_low(original_units[prefix])
    {
        prefix -= 1;
    }
    let original_mid = &original_units[prefix..original_units.len() - suffix];
    let modified_mid = &modified_units[prefix..modified_units.len() - suffix];
    if original_mid.is_empty() && modified_mid.is_empty() {
        return Vec::new();
    }
    let prefix_text = from_utf16(&original_units[..prefix]);
    let (base_line, base_column) =
        position_after(edit.start_line, edit.start_column, &prefix_text);
    let modified_prefix_text = from_utf16(&modified_units[..prefix]);
    let (mod_base_line, mod_base_column) =
        position_after(edit.start_line, edit.start_column, &modified_prefix_text);
    let make = |original_text: String,
                modified_text: String,
                original_before: &str,
                modified_before: &str|
     -> InlineInnerChange {
        let (sl, sc) = position_after(base_line, base_column, original_before);
        let (el, ec) = position_after(sl, sc, &original_text);
        let (msl, msc) = position_after(mod_base_line, mod_base_column, modified_before);
        let (mel, mec) = position_after(msl, msc, &modified_text);
        InlineInnerChange {
            original: TextEdit {
                start_line: sl,
                start_column: sc,
                end_line: el,
                end_column: ec,
                text: modified_text.clone(),
            },
            modified_start_line: msl,
            modified_start_column: msc,
            modified_end_line: mel,
            modified_end_column: mec,
            original_text,
            modified_text,
        }
    };
    const LIMIT: usize = 4000;
    if original_mid.len() > LIMIT || modified_mid.len() > LIMIT {
        return vec![make(
            from_utf16(original_mid),
            from_utf16(modified_mid),
            "",
            "",
        )];
    }
    let original_ids: Vec<i64> = original_mid.iter().map(|u| *u as i64).collect();
    let modified_ids: Vec<i64> = modified_mid.iter().map(|u| *u as i64).collect();
    lcs_diff(&original_ids, &modified_ids)
        .iter()
        .map(|change| {
            make(
                from_utf16(
                    &original_mid
                        [change.original_start..change.original_start + change.original_length],
                ),
                from_utf16(
                    &modified_mid
                        [change.modified_start..change.modified_start + change.modified_length],
                ),
                &from_utf16(&original_mid[..change.original_start]),
                &from_utf16(&modified_mid[..change.modified_start]),
            )
        })
        .collect()
}

/// `growEditsToEntireWord` / `growEditsUntilWhitespace`
/// (`inlineEditsView.js`): grow each replacement over the word (or
/// non-whitespace run) it touches in its line, merging touching
/// results. `lines` are the original lines from the first
/// replacement's line on.
fn grow_replacements(
    replacements: &[TextEdit],
    lines: &[String],
    first_line: i64,
    word_only: bool,
) -> Vec<TextEdit> {
    let included = |c: Option<u16>| -> bool {
        match c {
            None => false,
            Some(u) => {
                let ch = char::from_u32(u as u32).unwrap_or(' ');
                if word_only {
                    ch.is_ascii_alphabetic()
                } else {
                    !ch.is_whitespace()
                }
            }
        }
    };
    let mut result: Vec<TextEdit> = Vec::new();
    for edit in replacements {
        let start_line = lines
            .get((edit.start_line - first_line).max(0) as usize)
            .cloned()
            .unwrap_or_default();
        let end_line = lines
            .get((edit.end_line - first_line).max(0) as usize)
            .cloned()
            .unwrap_or_default();
        let start_units = utf16(&start_line);
        let end_units = utf16(&end_line);
        let mut start_index = (edit.start_column - 1).max(0) as usize;
        let mut end_index = (edit.end_column - 2).max(-1);
        let mut prefix = String::new();
        let mut suffix = String::new();
        if included(start_units.get(start_index).copied()) {
            while start_index > 0 && included(start_units.get(start_index - 1).copied()) {
                prefix = format!(
                    "{}{}",
                    from_utf16(&[start_units[start_index - 1]]),
                    prefix
                );
                start_index -= 1;
            }
        }
        if included(
            if end_index >= 0 {
                end_units.get(end_index as usize).copied()
            } else {
                None
            },
        ) || end_index < start_index as i64
        {
            while included(end_units.get((end_index + 1) as usize).copied()) {
                suffix.push_str(&from_utf16(&[end_units[(end_index + 1) as usize]]));
                end_index += 1;
            }
        }
        let grown = TextEdit {
            start_line: edit.start_line,
            start_column: start_index as i64 + 1,
            end_line: edit.end_line,
            end_column: end_index + 2,
            text: format!("{prefix}{}{suffix}", edit.text),
        };
        if let Some(last) = result.last_mut() {
            let touching = (last.end_line, last.end_column)
                >= (grown.start_line, grown.start_column)
                && (grown.end_line, grown.end_column) >= (last.start_line, last.start_column);
            if touching && last.start_line == grown.start_line && last.end_line == grown.end_line {
                // `joinReplacements` over the original line text.
                let between_start = (last.end_column - 1).max(0) as usize;
                let between_end = (grown.start_column - 1).max(0) as usize;
                let between = if between_end > between_start {
                    from_utf16(
                        &start_units[between_start.min(start_units.len())
                            ..between_end.min(start_units.len())],
                    )
                } else {
                    String::new()
                };
                last.text = format!("{}{}{}", last.text, between, grown.text);
                last.end_column = grown.end_column;
                continue;
            }
        }
        result.push(grown);
    }
    result
}

/// The inline-edit render plan (`InlineEditsView._determineView` +
/// `_determineRenderState`, and the model's tab-action rules):
/// which view shows, the inner changes, the grown word
/// replacements, the modified lines, the text reported to
/// `handleItemDidShow`, and what Tab does. `original_lines` are the
/// full model lines the edit range spans; `fits_side_by_side` is
/// the shell's width measurement.
#[allow(clippy::too_many_arguments)]
pub fn inline_edit_plan(
    edit: &TextEdit,
    original: &str,
    original_lines: &[String],
    cursor_line: i64,
    cursor_column: i64,
    show_collapsed: bool,
    render_side_by_side: &str,
    allow_code_shifting: &str,
    fits_side_by_side: bool,
    in_accept_flow: bool,
    jumped_to: bool,
    tab_should_indent: bool,
) -> Value {
    let inner = inline_inner_changes(edit, original);
    // The modified lines: the edit applied to the spanned lines.
    let first_line = original_lines.first().cloned().unwrap_or_default();
    let last_line = original_lines.last().cloned().unwrap_or_default();
    let first_units = utf16(&first_line);
    let last_units = utf16(&last_line);
    let head = from_utf16(
        &first_units[..((edit.start_column - 1).max(0) as usize).min(first_units.len())],
    );
    let tail = from_utf16(
        &last_units[((edit.end_column - 1).max(0) as usize).min(last_units.len())..],
    );
    let modified_text = format!("{head}{}{tail}", edit.text.replace("\r\n", "\n"));
    let modified_lines = split_lines(&modified_text);
    let num_original_lines = original_lines.len().max(1);
    let num_modified_lines = modified_lines.len().max(1);
    let single_inner = inner.len() == 1;
    let is_insertion = |change: &InlineInnerChange| {
        change.original.start_line == change.original.end_line
            && change.original.start_column == change.original.end_column
    };
    let single_line_insertion = !inner.is_empty()
        && inner.iter().all(|change| {
            is_insertion(change)
                && change.modified_start_line == change.modified_end_line
        });
    let insertion_after_cursor = single_line_insertion
        && inner.iter().all(|change| {
            let pos = (change.original.start_line, change.original.start_column);
            (cursor_line, cursor_column) <= pos || pos.0 < cursor_line
        });
    let is_deletion = !inner.is_empty()
        && inner.iter().all(|change| {
            change.modified_text.trim().is_empty()
                && !change.original_text.is_empty()
                && (change.original_text.len() > change.modified_text.len()
                    || !change.original_text.trim().is_empty())
        });
    let single_multiline_insertion = single_inner
        && is_insertion(&inner[0])
        && inner[0].modified_start_line != inner[0].modified_end_line;
    let mut kind = if single_inner
        && allow_code_shifting != "never"
        && single_line_insertion
    {
        if insertion_after_cursor {
            "insertionInline"
        } else {
            "lineReplacement"
        }
    } else if is_deletion {
        "deletion"
    } else if single_multiline_insertion && allow_code_shifting == "always" {
        "insertionMultiLine"
    } else if single_inner
        && num_original_lines == 1
        && num_modified_lines == 1
        && inner.iter().all(|change| {
            utf16(&change.original_text).len() < 100
                && utf16(&change.modified_text).len() < 100
        })
        && !inner.iter().any(|change| {
            change.original_text.contains('\t') || change.modified_text.contains('\t')
        })
        && (!inner.iter().any(is_insertion)
            || grow_replacements(
                &inner
                    .iter()
                    .map(|change| TextEdit {
                        text: String::new(),
                        ..change.original.clone()
                    })
                    .collect::<Vec<_>>(),
                original_lines,
                edit.start_line,
                false,
            )
            .iter()
            .all(|grown| {
                !(grown.start_column == grown.end_column
                    && grown.end_column - grown.start_column < 100)
            }))
    {
        "wordReplacements"
    } else if num_original_lines == 1 && num_modified_lines == 1 {
        "lineReplacement"
    } else if render_side_by_side != "never" && fits_side_by_side {
        "sideBySide"
    } else {
        "lineReplacement"
    };
    if show_collapsed {
        kind = "collapsed";
    }
    let replacements: Vec<TextEdit> = inner.iter().map(|c| c.original.clone()).collect();
    let grown = if kind == "wordReplacements" || show_collapsed {
        let mut grown = grow_replacements(&replacements, original_lines, edit.start_line, true);
        if grown
            .iter()
            .any(|g| g.start_column == g.end_column && g.start_line == g.end_line)
        {
            grown = grow_replacements(&replacements, original_lines, edit.start_line, false);
        }
        grown
    } else {
        Vec::new()
    };
    // `tabShouldJumpToInlineEdit` / `tabShouldAcceptInlineEdit`.
    let cursor_at_edit = cursor_line >= edit.start_line - 1
        && cursor_line <= edit.end_line + 1;
    let tab_action = if tab_should_indent {
        "inactive"
    } else if show_collapsed {
        "jump"
    } else if in_accept_flow {
        "accept"
    } else if edit.start_line == cursor_line || jumped_to || cursor_at_edit {
        "accept"
    } else {
        "jump"
    };
    // The updated insert text `handleItemDidShow` receives: the
    // minimal edit's text (common prefix/suffix removed).
    let updated_insert_text = if inner.len() == 1
        && (edit.start_line != edit.end_line || edit.text.contains('\n'))
    {
        inner[0].modified_text.clone()
    } else {
        edit.text.clone()
    };
    let edit_json = |e: &TextEdit| {
        json!({
            "startLineNumber": e.start_line,
            "startColumn": e.start_column,
            "endLineNumber": e.end_line,
            "endColumn": e.end_column,
            "text": e.text,
        })
    };
    json!({
        "kind": kind,
        "tabAction": tab_action,
        "cursorAtEdit": cursor_at_edit,
        "inner": inner.iter().map(|change| json!({
            "originalRange": edit_json(&change.original),
            "modifiedRange": {
                "startLineNumber": change.modified_start_line,
                "startColumn": change.modified_start_column,
                "endLineNumber": change.modified_end_line,
                "endColumn": change.modified_end_column,
            },
            "original": change.original_text,
            "modified": change.modified_text,
        })).collect::<Vec<_>>(),
        "grown": grown.iter().map(edit_json).collect::<Vec<_>>(),
        "modifiedLines": modified_lines,
        "updatedInsertText": updated_insert_text,
        "characterCountOriginal": inner.iter()
            .map(|c| utf16(&c.original_text).len()).sum::<usize>(),
        "characterCountModified": inner.iter()
            .map(|c| utf16(&c.modified_text).len()).sum::<usize>(),
    })
}

/// `fixBracketsInLine` over one proposed line, simplified to the
/// bracket pairs of the language configuration: unexpected closing
/// brackets are dropped and unclosed opening brackets gain their
/// closing bracket at the end, in nesting order. `skip` marks
/// UTF-16 ranges (strings/comments) whose brackets do not count.
pub fn fix_brackets(text: &str, pairs: &[(String, String)], skip: &[(usize, usize)]) -> String {
    let units = utf16(text);
    let skipped = |index: usize| skip.iter().any(|(from, to)| index >= *from && index < *to);
    let mut out: Vec<u16> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < units.len() {
        if !skipped(i) {
            let rest = from_utf16(&units[i..]);
            let mut matched = false;
            for (open, close) in pairs {
                if !open.is_empty() && rest.starts_with(open.as_str()) {
                    stack.push(close.clone());
                    out.extend(utf16(open));
                    i += utf16(open).len();
                    matched = true;
                    break;
                }
                if !close.is_empty() && rest.starts_with(close.as_str()) {
                    if stack.last().is_some_and(|top| top == close) {
                        stack.pop();
                        out.extend(utf16(close));
                    }
                    // An unexpected closing bracket is dropped.
                    i += utf16(close).len();
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
        }
        out.push(units[i]);
        i += 1;
    }
    while let Some(close) = stack.pop() {
        out.extend(utf16(&close));
    }
    from_utf16(&out)
}

/// The secondary-cursor edits (`getSecondaryEdits`): the primary
/// edit replayed at each secondary cursor whose surrounding context
/// matches the primary's. Positions are (line, column); the shell
/// supplies each cursor's context text and the edit's offset from
/// the primary cursor, all measured by the model.
pub fn secondary_edit_applies(primary_context: &str, secondary_context: &str) -> bool {
    primary_context == secondary_context
}


#[cfg(test)]
mod tests {
    use super::*;

    fn edit(sl: i64, sc: i64, el: i64, ec: i64, text: &str) -> TextEdit {
        TextEdit {
            start_line: sl,
            start_column: sc,
            end_line: el,
            end_column: ec,
            text: text.to_string(),
        }
    }

    #[test]
    fn options_defaults_and_validation() {
        let defaults = InlineSuggestOptions::validate(None);
        assert!(defaults.enabled);
        assert_eq!(defaults.mode, "subwordSmart");
        assert_eq!(defaults.show_toolbar, "onHover");
        let value = json!({ "enabled": false, "mode": "bogus", "showToolbar": "always",
            "minShowDelay": 99999, "fontFamily": "Menlo", "edits": { "showCollapsed": true } });
        let options = InlineSuggestOptions::validate(Some(&value));
        assert!(!options.enabled);
        assert_eq!(options.mode, "subwordSmart");
        assert_eq!(options.show_toolbar, "always");
        assert_eq!(options.min_show_delay, 10000);
        assert_eq!(options.font_family, "Menlo");
        assert!(options.edits_show_collapsed);
    }

    #[test]
    fn ghost_text_prefix_insertion() {
        // Model `con`, completion replaces it with `console.log`.
        let parts = compute_ghost_text(
            &edit(1, 1, 1, 4, "console.log"),
            "con",
            "con",
            "subwordSmart",
            4,
            0,
        )
        .unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].column, 4);
        assert_eq!(parts[0].text, "sole.log");
    }

    #[test]
    fn ghost_text_subword_around_existing_text() {
        // Model `if ()`, completion `if (x) {}` over the whole line.
        let parts = compute_ghost_text(
            &edit(1, 1, 1, 6, "if (x) {}"),
            "if ()",
            "if ()",
            "subword",
            5,
            0,
        )
        .unwrap();
        let texts: Vec<(&str, i64)> = parts
            .iter()
            .map(|p| (p.text.as_str(), p.column))
            .collect();
        assert_eq!(texts, vec![("x", 5), (" {}", 6)]);
    }

    #[test]
    fn ghost_text_prefix_mode_rejects_subword() {
        assert!(compute_ghost_text(
            &edit(1, 1, 1, 6, "if (x) {}"),
            "if ()",
            "if ()",
            "prefix",
            5,
            0,
        )
        .is_none());
    }

    #[test]
    fn ghost_text_multiline_and_indentation() {
        let parts = compute_ghost_text(
            &edit(1, 3, 1, 3, "foo\n  bar"),
            "  ",
            "",
            "subwordSmart",
            3,
            0,
        )
        .unwrap();
        assert_eq!(parts[0].text, "foo\n  bar");
        let (inline, additional, hidden) = ghost_text_view_data(&parts, "  ");
        assert_eq!(inline, vec![(3, "foo".to_string(), false)]);
        assert_eq!(additional.len(), 1);
        assert_eq!(additional[0].0, "  bar");
        assert_eq!(hidden, None);
    }

    #[test]
    fn ghost_telemetry_view_data_counts() {
        // Single-line insertion at the cursor.
        let parts = vec![GhostTextPart {
            column: 4,
            text: "sole.log".to_string(),
            preview: false,
        }];
        let data = ghost_telemetry_view_data(&parts, "con", 4);
        assert_eq!(data["cursorColumnDistance"], 0);
        assert_eq!(data["cursorLineDistance"], 0);
        assert_eq!(data["lineCountOriginal"], 1);
        assert_eq!(data["lineCountModified"], 1);
        assert_eq!(data["characterCountOriginal"], 0);
        assert_eq!(data["characterCountModified"], 8);
        assert_eq!(data["disjointReplacements"], 1);
        assert!(data["sameShapeReplacements"].is_null());
        // Multiline: the additional line's whole content counts.
        let parts = vec![GhostTextPart {
            column: 3,
            text: "foo\n  bar".to_string(),
            preview: false,
        }];
        let data = ghost_telemetry_view_data(&parts, "  ", 3);
        assert_eq!(data["lineCountModified"], 2);
        assert_eq!(data["characterCountModified"], 3 + 5);
        assert_eq!(data["disjointReplacements"], 2);
    }

    #[test]
    fn ghost_text_replacement_is_not_shown() {
        // Replacing `abc` with `xyz` deletes text: no ghost text.
        assert!(compute_ghost_text(
            &edit(1, 1, 1, 4, "xyz"),
            "abc",
            "abc",
            "subword",
            4,
            0,
        )
        .is_none());
    }

    #[test]
    fn visibility_rules() {
        assert!(is_visible(&edit(1, 1, 1, 4, "console"), "con", 1, 4, 1));
        assert!(!is_visible(&edit(1, 1, 1, 4, "con"), "con", 1, 4, 1));
        assert!(!is_visible(&edit(1, 1, 1, 4, "console"), "con", 2, 4, 1));
        assert!(!is_visible(&edit(1, 1, 1, 4, "xyz"), "abc", 1, 4, 1));
    }

    #[test]
    fn partial_accept_indices() {
        assert_eq!(accept_next_word_index("hello world", Some((0, 5))), 5);
        assert_eq!(accept_next_word_index("  hello", Some((2, 5))), 2);
        assert_eq!(accept_next_word_index("foo.bar", Some((0, 3))), 3);
        assert_eq!(accept_next_line_index("one\ntwo"), 4);
        assert_eq!(accept_next_line_index("one"), 3);
    }

    #[test]
    fn indentation_info_rules() {
        assert_eq!(indentation_info(1, "  foo", 3, 4), (true, true));
        assert_eq!(indentation_info(1, "      foo", 7, 4), (true, false));
        assert_eq!(indentation_info(5, "foo", 1, 4), (false, true));
    }

    #[test]
    fn inline_edit_plan_kinds_and_tab() {
        let plan = inline_edit_plan(
            &edit(1, 11, 1, 14, "bar"), "foo",
            &["const x = foo;".to_string()], 1, 1,
            false, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["kind"], "wordReplacements");
        assert_eq!(plan["tabAction"], "accept");
        assert_eq!(plan["grown"][0]["text"], "bar");
        assert_eq!(plan["updatedInsertText"], "bar");
        // Far away, automatic: Tab jumps first.
        let plan = inline_edit_plan(
            &edit(5, 11, 5, 14, "bar"), "foo",
            &["const x = foo;".to_string()], 1, 1,
            false, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["tabAction"], "jump");
        // Collapsed jumps even on the same line.
        let plan = inline_edit_plan(
            &edit(1, 11, 1, 14, "bar"), "foo",
            &["const x = foo;".to_string()], 1, 1,
            true, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["kind"], "collapsed");
        assert_eq!(plan["tabAction"], "jump");
        // Deletion and insertion.
        let plan = inline_edit_plan(
            &edit(1, 14, 1, 18, ""), " + 0",
            &["const x = foo + 0;".to_string()], 1, 1,
            false, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["kind"], "deletion");
        let plan = inline_edit_plan(
            &edit(1, 14, 1, 14, " + 1"), "",
            &["const x = foo;".to_string()], 1, 1,
            false, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["kind"], "insertionInline");
        // Multiline replacement: minimal text trims the common suffix.
        let plan = inline_edit_plan(
            &edit(2, 1, 2, 5, "x();\ny();"), "b();",
            &["b();".to_string()], 1, 1,
            false, "auto", "always", true, false, false, false,
        );
        assert_eq!(plan["updatedInsertText"], "x();\ny");
        assert_eq!(plan["modifiedLines"][1], "y();");
    }

    #[test]
    fn fix_brackets_closes_and_drops() {
        let pairs = vec![
            ("(".to_string(), ")".to_string()),
            ("[".to_string(), "]".to_string()),
            ("{".to_string(), "}".to_string()),
        ];
        assert_eq!(fix_brackets("foo(", &pairs, &[]), "foo()");
        assert_eq!(fix_brackets("foo(bar", &pairs, &[]), "foo(bar)");
        assert_eq!(fix_brackets("a)b", &pairs, &[]), "ab");
        assert_eq!(fix_brackets("f([", &pairs, &[]), "f([])");
        assert_eq!(fix_brackets("\"(\"", &pairs, &[(0, 3)]), "\"(\"");
    }
}
