//! Rename (`editor/contrib/rename`), linked editing
//! (`editor/contrib/linkedEditing`) and word highlighting
//! (`editor/contrib/wordHighlighter`): the computation Monaco puts in
//! `rename.js` (`RenameSkeleton`: the resolve/provide iteration over
//! providers and the word fallback), `renameWidget.js` (the input
//! selection, sizing, placement preference, candidate filtering and
//! focus movement, list sizing), `linkedEditing.js` (the reference
//! range choice and the mirror-sync edits), `wordHighlighter.js`
//! (the query validity, highlight merging and next/previous
//! navigation), `highlightDecorations.js` (the decoration options
//! per highlight kind) and the standalone bulk-edit service's
//! validation and grouping (`standaloneServices.js`).
//!
//! Provider collection, timers, applying the edits and the widget
//! DOM are the shell's glue and the wasm view's
//! (`rename_widget.rs`), as with hover and code actions. The
//! standalone editor has no bulk-edit preview handler, so
//! `editor.rename.enablePreview` never shows a preview here.

use serde_json::{json, Value};

/// A range as `[startLine, startColumn, endLine, endColumn]`.
pub type Range4 = [i64; 4];

fn range4(value: &Value) -> Range4 {
    let get = |key: &str| value.get(key).and_then(Value::as_i64).unwrap_or(0);
    [
        get("startLineNumber"),
        get("startColumn"),
        get("endLineNumber"),
        get("endColumn"),
    ]
}

fn range_json(range: Range4) -> Value {
    json!({
        "startLineNumber": range[0],
        "startColumn": range[1],
        "endLineNumber": range[2],
        "endColumn": range[3],
    })
}

/// `Range.containsPosition`: start <= position <= end.
fn contains_position(range: Range4, line: i64, column: i64) -> bool {
    (range[0], range[1]) <= (line, column) && (line, column) <= (range[2], range[3])
}

/// `Range.containsRange`.
fn contains_range(outer: Range4, inner: Range4) -> bool {
    (outer[0], outer[1]) <= (inner[0], inner[1]) && (inner[2], inner[3]) <= (outer[2], outer[3])
}

// -- RenameSkeleton ----------------------------------------------------------

/// One provider's `resolveRenameLocation` answer, as the skeleton
/// reads it: `null` continues, a `rejectReason` is collected and
/// continues, anything else is the location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveStep {
    Continue,
    Reject(String),
    Location,
}

pub fn resolve_step(result: &Value) -> ResolveStep {
    if result.is_null() {
        return ResolveStep::Continue;
    }
    match result.get("rejectReason").and_then(Value::as_str) {
        Some(reason) if !reason.is_empty() => ResolveStep::Reject(reason.to_string()),
        _ => ResolveStep::Location,
    }
}

/// One provider's `provideRenameEdits` answer: `null` and a
/// `rejectReason` move to the next provider, collecting the reason
/// (`"No result."` for `null`); anything else is the edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProvideStep {
    Next(String),
    Edit,
}

pub fn provide_step(result: &Value) -> ProvideStep {
    if result.is_null() {
        return ProvideStep::Next("No result.".to_string());
    }
    match result.get("rejectReason").and_then(Value::as_str) {
        Some(reason) if !reason.is_empty() => ProvideStep::Next(reason.to_string()),
        _ => ProvideStep::Edit,
    }
}

/// The skeleton's fallback when no provider prepared a location: the
/// word at the position, or an empty range there, carrying the
/// collected rejections joined by newlines.
pub fn fallback_location(
    line: i64,
    column: i64,
    word: Option<(i64, i64, &str)>,
    rejects: &[String],
) -> Value {
    let reject_reason = if rejects.is_empty() {
        Value::Null
    } else {
        json!(rejects.join("\n"))
    };
    match word {
        Some((start_column, end_column, text)) => json!({
            "range": range_json([line, start_column, line, end_column]),
            "text": text,
            "rejectReason": reject_reason,
        }),
        None => json!({
            "range": range_json([line, column, line, column]),
            "text": "",
            "rejectReason": reject_reason,
        }),
    }
}

/// The exhausted-providers answer of `_provideRenameEdits`.
pub fn exhausted_edits(rejects: &[String]) -> Value {
    json!({ "edits": [], "rejectReason": rejects.join("\n") })
}

/// `RenameWidget._currentAcceptInput`'s validation: accepting the
/// current name, or a name of only whitespace, cancels instead.
/// There is no other validation and no placeholder in Monaco.
pub fn accept_cancels(current_name: &str, new_name: &str) -> bool {
    new_name == current_name || new_name.trim().is_empty()
}

// -- RenameWidget ------------------------------------------------------------

/// `_getSelection`: the part of the input to select, from the editor
/// selection when it lies inside the rename range on one line.
pub fn input_selection(range: Range4, current_name: &str, selection: Range4) -> (i64, i64) {
    let name_len = current_name.encode_utf16().count() as i64;
    let empty = selection[0] == selection[2] && selection[1] == selection[3];
    let spans_lines = selection[0] != selection[2];
    if !empty && !spans_lines && contains_range(range, selection) {
        let start = (selection[1] - range[1]).max(0);
        let end = range[3].min(selection[3]) - range[1];
        (start, end)
    } else {
        (0, name_len)
    }
}

/// The input's `size` attribute, which determines its width.
pub fn input_size(range: Range4) -> f64 {
    ((range[3] - range[1]) as f64 * 1.1).max(20.0)
}

/// `_computeLabelFontSize`.
pub fn label_font_size(editor_font_size: f64) -> f64 {
    editor_font_size * 0.8
}

/// `RenameCandidateView.getLayoutInfo`: line height plus padding.
pub fn candidate_height(line_height: f64) -> f64 {
    line_height + 4.0
}

/// `getPosition`'s preference: below first when the space below fits
/// about six candidate rows (input and label included), else above.
/// ContentWidgetPositionPreference: ABOVE = 1, BELOW = 2.
pub fn position_preference(px_available_below: f64, line_height: f64) -> [i64; 2] {
    if px_available_below > candidate_height(line_height) * 6.0 {
        [2, 1]
    } else {
        [1, 2]
    }
}

/// `_updateRenameCandidates`' filtering: deduplicate by name (first
/// wins), then drop blank names, the input's current value, the
/// current name and names already shown. Answers the indices kept.
pub fn filter_candidates(
    names: &[String],
    input_value: &str,
    current_name: &str,
    already: &[String],
) -> Vec<usize> {
    let mut seen: Vec<&str> = Vec::new();
    let mut kept = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if seen.contains(&name.as_str()) {
            continue;
        }
        seen.push(name.as_str());
        if name.trim().is_empty()
            || name == input_value
            || name == current_name
            || already.iter().any(|shown| shown == name)
        {
            continue;
        }
        kept.push(index);
    }
    kept
}

/// `focusNext`/`focusPrevious` of the candidate list. `focused` is
/// the focused index or -1. Answers `(new_focus, restore_input)`:
/// stepping past either end clears the focus and the widget puts
/// the current name back into the input.
pub fn candidate_focus(focused: i64, count: i64, next: bool) -> (i64, bool) {
    if count == 0 {
        return (-1, true);
    }
    if next {
        if focused < 0 {
            (0, false)
        } else if focused == count - 1 {
            (-1, true)
        } else {
            (focused + 1, false)
        }
    } else if focused < 0 {
        (count - 1, false)
    } else if focused == 0 {
        (-1, true)
    } else {
        (focused - 1, false)
    }
}

/// `_pickListHeight`: at most seven candidates, at most the
/// available height.
pub fn candidate_list_height(count: i64, available: f64, line_height: f64) -> f64 {
    let height = candidate_height(line_height);
    (height * count as f64).min(available).min(height * 7.0)
}

/// `_pickListWidth`: the longest candidate at the typical halfwidth
/// character width, plus padding, the sparkle icon and a scrollbar,
/// at least the input's width.
pub fn candidate_list_width(
    name_lengths: &[i64],
    minimum_width: f64,
    typical_halfwidth: f64,
) -> f64 {
    let longest = name_lengths.iter().max().copied().unwrap_or(0) as f64;
    let width = 4.0 + 16.0 + 5.0 + (longest * typical_halfwidth).ceil() + 10.0;
    width.max(minimum_width)
}

// -- Linked editing ----------------------------------------------------------

/// `updateRanges`' reference choice: the first range containing the
/// position moves to the front; -1 when none contains it (linked
/// editing cannot start).
pub fn linked_reference_index(ranges: &[Range4], line: i64, column: i64) -> i64 {
    ranges
        .iter()
        .position(|range| contains_position(*range, line, column))
        .map(|index| index as i64)
        .unwrap_or(-1)
}

fn common_prefix(a: &[u16], b: &[u16]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

fn common_suffix(a: &[u16], b: &[u16]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// `_syncRanges`: the edits that mirror the reference range's value
/// into the other ranges, trimmed by their common prefix and suffix
/// with the new value. `mirrors` are `(range, current value)`.
/// Answers `{clear, edits}`: `clear` when the reference spans lines
/// or fails the word pattern (`word_pattern_ok` is the shell's
/// RegExp test, which only JavaScript can run).
pub fn linked_sync_edits(
    reference_range: Range4,
    reference_value: &str,
    word_pattern_ok: bool,
    mirrors: &[(Range4, String)],
) -> Value {
    if reference_range[0] != reference_range[2] || !word_pattern_ok {
        return json!({ "clear": true, "edits": [] });
    }
    let new_units: Vec<u16> = reference_value.encode_utf16().collect();
    let mut edits = Vec::new();
    for (range, old_value) in mirrors {
        if range[0] != range[2] {
            edits.push(json!({ "range": range_json(*range), "text": reference_value }));
            continue;
        }
        let old_units: Vec<u16> = old_value.encode_utf16().collect();
        let prefix = common_prefix(&old_units, &new_units);
        let suffix = common_suffix(&old_units[prefix..], &new_units[prefix..]);
        let start_column = range[1] + prefix as i64;
        let end_column = range[3] - suffix as i64;
        let text: Vec<u16> = new_units[prefix..new_units.len() - suffix].to_vec();
        if start_column != end_column || !text.is_empty() {
            edits.push(json!({
                "range": range_json([range[0], start_column, range[2], end_column]),
                "text": String::from_utf16_lossy(&text),
            }));
        }
    }
    json!({ "clear": false, "edits": edits })
}

// -- Word highlighting -------------------------------------------------------

/// `DocumentHighlightKind`: Text = 0, Read = 1, Write = 2.
pub const HIGHLIGHT_TEXT: i64 = 0;
pub const HIGHLIGHT_READ: i64 = 1;
pub const HIGHLIGHT_WRITE: i64 = 2;

/// `getHighlightDecorationOptions`: the decoration options for a
/// highlight kind (the overview-ruler and minimap colours are theme
/// colour ids, as the shell's decoration options take them).
pub fn highlight_options(kind: i64) -> Value {
    let (description, class_name, overview) = match kind {
        HIGHLIGHT_WRITE => (
            "word-highlight-strong",
            "wordHighlightStrong",
            "editorOverviewRuler.wordHighlightStrongForeground",
        ),
        HIGHLIGHT_TEXT => (
            "word-highlight-text",
            "wordHighlightText",
            "editorOverviewRuler.wordHighlightTextForeground",
        ),
        _ => (
            "word-highlight",
            "wordHighlight",
            "editorOverviewRuler.wordHighlightForeground",
        ),
    };
    json!({
        "description": description,
        "stickiness": 1,
        "className": class_name,
        "overviewRuler": { "color": overview, "position": 2 },
        "minimap": { "color": "minimap.selectionOccurrenceHighlight", "position": 1 },
    })
}

/// `mergeHighlights`: flatten provider results, keeping the first
/// highlight of each range. The input is the results as JSON arrays
/// of `{range, kind}`; the answer is the merged array.
pub fn merge_highlights(results: &Value) -> Value {
    let mut seen: Vec<Range4> = Vec::new();
    let mut merged = Vec::new();
    if let Some(lists) = results.as_array() {
        for list in lists {
            if let Some(highlights) = list.as_array() {
                for highlight in highlights {
                    let range = highlight
                        .get("range")
                        .map(range4)
                        .unwrap_or([0, 0, 0, 0]);
                    if seen.contains(&range) {
                        continue;
                    }
                    seen.push(range);
                    merged.push(highlight.clone());
                }
            }
        }
    }
    Value::Array(merged)
}

/// `_run`'s query validity: the selection is on one line and inside
/// a word, or surrounds one word at most. `word` is the word at the
/// selection's start as `(startColumn, endColumn)`.
pub fn occurrence_query_valid(selection: Range4, word: Option<(i64, i64)>) -> bool {
    if selection[0] != selection[2] {
        return false;
    }
    match word {
        Some((start_column, end_column)) => {
            start_column <= selection[1] && end_column >= selection[3]
        }
        None => false,
    }
}

/// `moveNext`/`moveBack`: the index of the highlight after (or
/// before) the one containing the position, wrapping around. The
/// ranges are sorted by start. -1 when there are none.
pub fn highlight_move(ranges: &[Range4], line: i64, column: i64, next: bool) -> i64 {
    if ranges.is_empty() {
        return -1;
    }
    let count = ranges.len() as i64;
    let index = ranges
        .iter()
        .position(|range| contains_position(*range, line, column))
        .map(|index| index as i64)
        .unwrap_or(-1);
    if next {
        (index + 1) % count
    } else {
        (index - 1 + count) % count
    }
}

// -- Standalone bulk edit ----------------------------------------------------

/// One workspace edit entry as the shell describes it.
#[derive(Clone, Debug, Default)]
pub struct BulkEditEntry {
    /// The resource uri string, when the entry has one.
    pub resource: Option<String>,
    /// Whether the entry is a text edit (`resource` + `textEdit`).
    pub is_text_edit: bool,
    /// Whether the entry is a file edit (old/new resource).
    pub is_file_edit: bool,
    /// The model exists for the resource.
    pub model_found: bool,
    /// The entry's `versionId`, when a number.
    pub version_id: Option<i64>,
    /// The model's current version id.
    pub model_version_id: i64,
}

/// The standalone bulk-edit service's validation and grouping:
/// `ResourceEdit.convert` throws `Unsupported edit` for an entry
/// that is neither text nor file edit; `apply` then throws
/// `bad edit - only text edits are supported`, `bad edit - model
/// not found` or `bad state - model changed in the meantime`, all
/// before anything is applied. Answers `{error}` or
/// `{groups: [[resource, [entry indices]], ...], totalEdits,
/// totalFiles}` with groups in first-seen resource order.
pub fn bulk_edit_plan(entries: &[BulkEditEntry]) -> Value {
    for entry in entries {
        if !entry.is_text_edit && !entry.is_file_edit {
            return json!({ "error": "Unsupported edit" });
        }
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if !entry.is_text_edit {
            return json!({ "error": "bad edit - only text edits are supported" });
        }
        if !entry.model_found {
            return json!({ "error": "bad edit - model not found" });
        }
        if let Some(version_id) = entry.version_id {
            if version_id != entry.model_version_id {
                return json!({ "error": "bad state - model changed in the meantime" });
            }
        }
        let resource = entry.resource.clone().unwrap_or_default();
        match groups.iter_mut().find(|(seen, _)| *seen == resource) {
            Some((_, indices)) => indices.push(index),
            None => groups.push((resource, vec![index])),
        }
    }
    json!({
        "groups": groups
            .iter()
            .map(|(resource, indices)| json!([resource, indices]))
            .collect::<Vec<_>>(),
        "totalEdits": entries.len(),
        "totalFiles": groups.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skeleton_steps() {
        assert_eq!(resolve_step(&Value::Null), ResolveStep::Continue);
        assert_eq!(
            resolve_step(&json!({ "rejectReason": "no" })),
            ResolveStep::Reject("no".to_string())
        );
        assert_eq!(
            resolve_step(&json!({ "range": {}, "text": "x" })),
            ResolveStep::Location
        );
        assert_eq!(
            provide_step(&Value::Null),
            ProvideStep::Next("No result.".to_string())
        );
        assert_eq!(
            provide_step(&json!({ "rejectReason": "no" })),
            ProvideStep::Next("no".to_string())
        );
        assert_eq!(provide_step(&json!({ "edits": [] })), ProvideStep::Edit);
        let fallback = fallback_location(2, 5, Some((3, 8, "alpha")), &["a".into(), "b".into()]);
        assert_eq!(fallback["text"], "alpha");
        assert_eq!(fallback["range"]["startColumn"], 3);
        assert_eq!(fallback["rejectReason"], "a\nb");
        let empty = fallback_location(2, 5, None, &[]);
        assert_eq!(empty["text"], "");
        assert_eq!(empty["range"]["startColumn"], 5);
        assert!(empty["rejectReason"].is_null());
        assert_eq!(exhausted_edits(&["x".into()])["rejectReason"], "x");
    }

    #[test]
    fn accept_validation() {
        assert!(accept_cancels("alpha", "alpha"));
        assert!(accept_cancels("alpha", "  "));
        assert!(accept_cancels("alpha", ""));
        assert!(!accept_cancels("alpha", "beta"));
        assert!(!accept_cancels("alpha", " alpha"));
    }

    #[test]
    fn widget_geometry() {
        // Selection inside the range selects that part of the input.
        assert_eq!(
            input_selection([1, 7, 1, 12], "alpha", [1, 8, 1, 11]),
            (1, 4)
        );
        assert_eq!(
            input_selection([1, 7, 1, 12], "alpha", [1, 8, 1, 8]),
            (0, 5)
        );
        assert_eq!(
            input_selection([1, 7, 1, 12], "alpha", [1, 7, 2, 3]),
            (0, 5)
        );
        assert_eq!(input_size([1, 7, 1, 12]), 20.0);
        assert_eq!(input_size([1, 1, 1, 31]), 33.0);
        assert!((label_font_size(14.0) - 11.2).abs() < 1e-9);
        assert_eq!(candidate_height(20.0), 24.0);
        assert_eq!(position_preference(200.0, 20.0), [2, 1]);
        assert_eq!(position_preference(144.0, 20.0), [1, 2]);
        assert_eq!(candidate_list_height(3, 500.0, 20.0), 72.0);
        assert_eq!(candidate_list_height(10, 500.0, 20.0), 168.0);
        assert_eq!(candidate_list_height(3, 0.0, 20.0), 0.0);
        assert_eq!(candidate_list_width(&[5, 9], 100.0, 8.4), 111.0);
        assert_eq!(candidate_list_width(&[5], 200.0, 8.4), 200.0);
    }

    #[test]
    fn candidates() {
        let names: Vec<String> = ["beta", "gamma", "beta", "alpha", " ", "delta"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(
            filter_candidates(&names, "alpha", "alpha", &["delta".to_string()]),
            vec![0, 1]
        );
        assert_eq!(candidate_focus(-1, 3, true), (0, false));
        assert_eq!(candidate_focus(2, 3, true), (-1, true));
        assert_eq!(candidate_focus(0, 3, true), (1, false));
        assert_eq!(candidate_focus(-1, 3, false), (2, false));
        assert_eq!(candidate_focus(0, 3, false), (-1, true));
        assert_eq!(candidate_focus(-1, 0, true), (-1, true));
    }

    #[test]
    fn linked_editing() {
        let ranges = [[1, 7, 1, 12], [2, 1, 2, 6], [2, 7, 2, 12]];
        assert_eq!(linked_reference_index(&ranges, 2, 3), 1);
        assert_eq!(linked_reference_index(&ranges, 1, 12), 0);
        assert_eq!(linked_reference_index(&ranges, 3, 1), -1);
        // Typing X into the reference mirrors as an insertion.
        let sync = linked_sync_edits(
            [1, 7, 1, 13],
            "alXpha",
            true,
            &[([2, 1, 2, 6], "alpha".to_string())],
        );
        assert_eq!(sync["clear"], false);
        assert_eq!(sync["edits"][0]["range"]["startColumn"], 3);
        assert_eq!(sync["edits"][0]["text"], "X");
        // A rename mirrors as a trimmed replacement.
        let sync = linked_sync_edits(
            [1, 7, 1, 12],
            "beta",
            true,
            &[([2, 1, 2, 6], "alpha".to_string())],
        );
        assert_eq!(sync["edits"][0]["range"]["startColumn"], 1);
        // The common suffix "a" is trimmed from both sides.
        assert_eq!(sync["edits"][0]["range"]["endColumn"], 5);
        assert_eq!(sync["edits"][0]["text"], "bet");
        // No change, no edit; a failed word pattern clears.
        let sync = linked_sync_edits(
            [1, 7, 1, 12],
            "alpha",
            true,
            &[([2, 1, 2, 6], "alpha".to_string())],
        );
        assert_eq!(sync["edits"].as_array().unwrap().len(), 0);
        assert_eq!(
            linked_sync_edits([1, 7, 1, 12], "a b", false, &[])["clear"],
            true
        );
        assert_eq!(
            linked_sync_edits([1, 7, 2, 12], "alpha", true, &[])["clear"],
            true
        );
    }

    #[test]
    fn word_highlighting() {
        assert_eq!(highlight_options(2)["className"], "wordHighlightStrong");
        assert_eq!(highlight_options(0)["className"], "wordHighlightText");
        assert_eq!(highlight_options(1)["className"], "wordHighlight");
        assert_eq!(highlight_options(99)["className"], "wordHighlight");
        let merged = merge_highlights(&json!([
            [{ "range": { "startLineNumber": 1, "startColumn": 1, "endLineNumber": 1, "endColumn": 6 }, "kind": 1 }],
            [
                { "range": { "startLineNumber": 1, "startColumn": 1, "endLineNumber": 1, "endColumn": 6 }, "kind": 2 },
                { "range": { "startLineNumber": 2, "startColumn": 1, "endLineNumber": 2, "endColumn": 6 } }
            ]
        ]));
        assert_eq!(merged.as_array().unwrap().len(), 2);
        assert_eq!(merged[0]["kind"], 1);
        assert!(occurrence_query_valid([1, 8, 1, 8], Some((7, 12))));
        assert!(occurrence_query_valid([1, 7, 1, 12], Some((7, 12))));
        assert!(!occurrence_query_valid([1, 7, 1, 13], Some((7, 12))));
        assert!(!occurrence_query_valid([1, 8, 2, 8], Some((7, 12))));
        assert!(!occurrence_query_valid([1, 8, 1, 8], None));
        let ranges = [[1, 7, 1, 12], [1, 15, 1, 20], [2, 1, 2, 6]];
        assert_eq!(highlight_move(&ranges, 1, 8, true), 1);
        assert_eq!(highlight_move(&ranges, 2, 3, true), 0);
        assert_eq!(highlight_move(&ranges, 1, 8, false), 2);
        assert_eq!(highlight_move(&ranges, 3, 1, true), 0);
        assert_eq!(highlight_move(&[], 1, 1, true), -1);
    }

    #[test]
    fn bulk_edit() {
        let text = |resource: &str| BulkEditEntry {
            resource: Some(resource.to_string()),
            is_text_edit: true,
            model_found: true,
            model_version_id: 3,
            ..BulkEditEntry::default()
        };
        let plan = bulk_edit_plan(&[text("a"), text("b"), text("a")]);
        assert_eq!(plan["totalEdits"], 3);
        assert_eq!(plan["totalFiles"], 2);
        assert_eq!(plan["groups"][0][1], json!([0, 2]));
        let mut file = text("a");
        file.is_text_edit = false;
        file.is_file_edit = true;
        assert_eq!(
            bulk_edit_plan(&[file])["error"],
            "bad edit - only text edits are supported"
        );
        let custom = BulkEditEntry::default();
        assert_eq!(bulk_edit_plan(&[custom])["error"], "Unsupported edit");
        let mut missing = text("a");
        missing.model_found = false;
        assert_eq!(
            bulk_edit_plan(&[missing])["error"],
            "bad edit - model not found"
        );
        let mut stale = text("a");
        stale.version_id = Some(2);
        assert_eq!(
            bulk_edit_plan(&[stale])["error"],
            "bad state - model changed in the meantime"
        );
    }
}
