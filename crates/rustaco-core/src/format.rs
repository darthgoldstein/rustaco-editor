//! Formatting (`editor/contrib/format`): the computation Monaco puts
//! in `format.js` (which provider is asked, how the ranges of a
//! selection formatting are merged, and when intersecting edits make
//! it ask again with a merged range), `formatActions.js` (the
//! format-on-type trigger character and its cancellation rule, the
//! selection ranges), `formattingEdit.js` (the end-of-line edit),
//! the editor worker's `computeMoreMinimalEdits`
//! (`editorWebWorker.js`, over `base/common/diff/diff.js`'s
//! `stringDiff`), and the provider ordering of
//! `languageFeatureRegistry.js` with `languageSelector.js` scoring.
//!
//! Provider collection, the asynchronous calls, cancellation tokens
//! and applying the edits are the shell's glue, as with hover, code
//! actions and rename. The standalone editor's formatter selector
//! picks the first ordered formatter (`editor.api.js`) and its
//! progress service shows nothing (`standaloneServices.js`), so
//! there is no choice UI or progress to port.

use serde_json::{json, Value};
use std::cmp::Ordering;

/// A range as `[startLine, startColumn, endLine, endColumn]`.
pub type Range4 = [i64; 4];

pub fn range4(value: &Value) -> Range4 {
    let get = |key: &str| value.get(key).and_then(Value::as_i64).unwrap_or(0);
    [
        get("startLineNumber"),
        get("startColumn"),
        get("endLineNumber"),
        get("endColumn"),
    ]
}

pub fn range_json(range: Range4) -> Value {
    json!({
        "startLineNumber": range[0],
        "startColumn": range[1],
        "endLineNumber": range[2],
        "endColumn": range[3],
    })
}

/// `Range.compareRangesUsingStarts`.
fn compare_ranges_using_starts(a: &Range4, b: &Range4) -> Ordering {
    (a[0], a[1], a[2], a[3]).cmp(&(b[0], b[1], b[2], b[3]))
}

/// `Range.areIntersectingOrTouching`.
fn are_intersecting_or_touching(a: &Range4, b: &Range4) -> bool {
    // a.start <= b.end && b.start <= a.end, in position order.
    (a[0], a[1]) <= (b[2], b[3]) && (b[0], b[1]) <= (a[2], a[3])
}

/// `Range.plusRange`.
fn plus_range(a: &Range4, b: &Range4) -> Range4 {
    let start = (a[0], a[1]).min((b[0], b[1]));
    let end = (a[2], a[3]).max((b[2], b[3]));
    [start.0, start.1, end.0, end.1]
}

/// `Range.intersectRanges`, as a boolean (whether it is non-null).
fn ranges_intersect(a: &Range4, b: &Range4) -> bool {
    let start = (a[0], a[1]).max((b[0], b[1]));
    let end = (a[2], a[3]).min((b[2], b[3]));
    start <= end
}

// -- format.js: range formatting ----------------------------------------------

/// The ranges a selection formatting asks about: an empty selection
/// expands to its whole line, any other selection is asked as it is
/// (`FormatSelectionAction.run`). Each entry is a selection range
/// with the max column of its start line.
pub fn selection_ranges(entries: &[(Range4, i64)]) -> Vec<Range4> {
    entries
        .iter()
        .map(|(range, line_max_column)| {
            if range[0] == range[2] && range[1] == range[3] {
                [range[0], 1, range[0], *line_max_column]
            } else {
                *range
            }
        })
        .collect()
}

/// "Make sure that ranges don't overlap nor touch each other"
/// (`formatDocumentRangesWithProvider`): sort by start, then merge
/// intersecting or touching neighbours.
pub fn merge_ranges(ranges: &[Range4]) -> Vec<Range4> {
    let mut sorted = ranges.to_vec();
    sorted.sort_by(compare_ranges_using_starts);
    let mut merged: Vec<Range4> = Vec::new();
    for range in sorted {
        if let Some(last) = merged.last_mut() {
            if are_intersecting_or_touching(last, &range) {
                *last = [last[0], last[1], range[2], range[3]];
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

/// `hasIntersectingEdit` of `formatDocumentRangesWithProvider`.
fn has_intersecting_edit(a: &[Range4], b: &[Range4]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    // Quick exit if the list of ranges are completely unrelated.
    let merged_a = a.iter().fold(a[0], |acc, range| plus_range(&acc, range));
    if !b.iter().any(|range| ranges_intersect(&merged_a, range)) {
        return false;
    }
    a.iter()
        .any(|edit| b.iter().any(|other| ranges_intersect(edit, other)))
}

/// The first pair of ranges whose edits intersect, in the scan order
/// of `formatDocumentRangesWithProvider` (which restarts the scan
/// after merging a pair and asking again), with the merged range it
/// asks about next. `edits` holds the edit ranges per range.
pub fn first_intersecting_pair(
    ranges: &[Range4],
    edits: &[Vec<Range4>],
) -> Option<(usize, usize, Range4)> {
    for i in 0..ranges.len() {
        for j in (i + 1)..ranges.len() {
            if has_intersecting_edit(&edits[i], &edits[j]) {
                return Some((i, j, plus_range(&ranges[i], &ranges[j])));
            }
        }
    }
    None
}

// -- format.js: which provider -------------------------------------------------

fn extension_id(value: &Value) -> Option<String> {
    match value.get("extensionId") {
        Some(Value::String(id)) => Some(id.clone()),
        Some(object) => object
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_string),
        None => None,
    }
}

/// `getRealAndSyntheticDocumentFormattersOrdered`: every document
/// formatter, then every range formatter as a synthetic document
/// formatter, skipping a range formatter whose extension already
/// contributed a document formatter. The inputs are the ordered
/// providers of each registry, as `{extensionId}` objects; the
/// answer is `[kind, index]` pairs (`0` document, `1` range).
pub fn document_formatter_order(document: &[Value], range: &[Value]) -> Vec<(u8, usize)> {
    let mut result = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (index, formatter) in document.iter().enumerate() {
        result.push((0, index));
        if let Some(id) = extension_id(formatter) {
            seen.push(id);
        }
    }
    for (index, formatter) in range.iter().enumerate() {
        if let Some(id) = extension_id(formatter) {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
        }
        result.push((1, index));
    }
    result
}

// -- formattingEdit.js -----------------------------------------------------------

/// `FormattingEdit._handleEolEdits`: the last numeric `eol` wins,
/// and only edits with a range and a string text are applied. The
/// answer is `{eol, edits}` with the edits unchanged.
pub fn edit_plan(edits: &[Value]) -> Value {
    let mut eol = Value::Null;
    let mut single = Vec::new();
    for edit in edits {
        if let Some(value) = edit.get("eol").and_then(Value::as_i64) {
            eol = json!(value);
        }
        if edit.get("range").is_some_and(|range| !range.is_null())
            && edit.get("text").is_some_and(Value::is_string)
        {
            single.push(edit.clone());
        }
    }
    json!({ "eol": eol, "edits": single })
}

// -- formatActions.js: format on type --------------------------------------------

/// The character a typing triggers format-on-type with, or `None`:
/// the last code unit typed, when the (first) provider's
/// `autoFormatTriggerCharacters` contain it. A trigger string
/// contributes its first code unit (`CharacterSet`).
pub fn on_type_trigger(trigger_characters: &[Vec<u16>], text: &[u16]) -> Option<u16> {
    let last = *text.last()?;
    trigger_characters
        .iter()
        .any(|trigger| trigger.first() == Some(&last))
        .then_some(last)
}

/// Whether a content change cancels a pending format-on-type: a
/// flush always does, and so does any change ending on or before
/// the line the format was triggered on.
pub fn on_type_cancels(change_end_lines: &[i64], is_flush: bool, position_line: i64) -> bool {
    is_flush || change_end_lines.iter().any(|&line| line <= position_line)
}

// -- editorWebWorker.js: computeMoreMinimalEdits ---------------------------------

/// One text edit as the worker reads it. `range` is `None` for an
/// edit without one (only an `eol` edit can be), `text` is `None`
/// when it is not a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerEdit {
    pub range: Option<Range4>,
    pub text: Option<Vec<u16>>,
    pub eol: Option<i64>,
}

const DIFF_LIMIT: usize = 100_000;

/// The model's lines in its joined text: `(start offset, length)`
/// per line, the breaks being the model's end-of-line sequence.
fn model_lines(model: &[u16], eol: &[u16]) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < model.len() {
        if !eol.is_empty() && model[i..].starts_with(eol) {
            lines.push((start, i - start));
            i += eol.len();
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push((start, model.len() - start));
    lines
}

/// A position clamped to the model, as `validatePosition` /
/// `validateRange` do (without the surrogate adjustment).
fn clamp_position(lines: &[(usize, usize)], line: i64, column: i64) -> (usize, usize) {
    let line = line.clamp(1, lines.len() as i64) as usize;
    let column = column.clamp(1, lines[line - 1].1 as i64 + 1) as usize;
    (line, column)
}

fn offset_at(lines: &[(usize, usize)], line: i64, column: i64) -> usize {
    let (line, column) = clamp_position(lines, line, column);
    lines[line - 1].0 + column - 1
}

fn position_at(lines: &[(usize, usize)], offset: usize) -> (i64, i64) {
    for (index, &(start, length)) in lines.iter().enumerate() {
        if offset <= start + length {
            return (index as i64 + 1, (offset - start + 1) as i64);
        }
    }
    let (start, length) = *lines.last().unwrap();
    (lines.len() as i64, (start + length - start + 1) as i64)
}

fn value_in_range(model: &[u16], lines: &[(usize, usize)], range: Range4) -> Vec<u16> {
    let start = offset_at(lines, range[0], range[1]);
    let end = offset_at(lines, range[2], range[3]);
    if start >= end {
        return Vec::new();
    }
    model[start..end].to_vec()
}

/// The edit text with its line breaks rewritten to the model's
/// (`text.replace(/\r\n|\n|\r/g, model.eol)`).
fn normalize_eol(text: &[u16], eol: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            0x0d => {
                out.extend_from_slice(eol);
                i += if text.get(i + 1) == Some(&0x0a) { 2 } else { 1 };
            }
            0x0a => {
                out.extend_from_slice(eol);
                i += 1;
            }
            unit => {
                out.push(unit);
                i += 1;
            }
        }
    }
    out
}

fn is_high_surrogate(unit: u16) -> bool {
    (0xd800..0xdc00).contains(&unit)
}

/// `$computeMoreMinimalEdits` of the editor worker, over the model
/// text joined with its end-of-line sequence. Edits are sorted,
/// adjacent ones merged, no-ops dropped, and each remaining edit is
/// split by `stringDiff` into the minimal changes, unless a change
/// boundary would split a surrogate pair. A trailing `eol` edit is
/// appended when any edit carried one.
pub fn minimal_edits(model: &[u16], eol: &[u16], edits: Vec<WorkerEdit>) -> Vec<WorkerEdit> {
    if edits.is_empty() {
        return Vec::new();
    }
    let lines = model_lines(model, eol);
    let mut edits = edits;
    // Sort by range start; eol-only changes go to the end. The sort
    // is stable, as in JavaScript.
    edits.sort_by(|a, b| match (a.range, b.range) {
        (Some(a), Some(b)) => compare_ranges_using_starts(&a, &b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    // Merge adjacent edits.
    let mut merged: Vec<WorkerEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        let adjacent = match (merged.last(), edit.range) {
            (Some(last), Some(range)) => {
                last.range.is_some_and(|last| (last[2], last[3]) == (range[0], range[1]))
            }
            _ => false,
        };
        if adjacent {
            let last = merged.last_mut().unwrap();
            let range = edit.range.unwrap();
            last.range = Some([last.range.unwrap()[0], last.range.unwrap()[1], range[2], range[3]]);
            match (&mut last.text, edit.text) {
                (Some(text), Some(more)) => text.extend(more),
                (slot @ None, more) => *slot = more,
                _ => {}
            }
            // The merged-away edit's `eol` is lost, as in the worker.
        } else {
            merged.push(edit);
        }
    }

    let mut result: Vec<WorkerEdit> = Vec::new();
    let mut last_eol: Option<i64> = None;
    for edit in merged {
        if edit.eol.is_some() {
            last_eol = edit.eol;
        }
        let (Some(range), Some(text)) = (edit.range, edit.text) else {
            continue;
        };
        if range[0] == range[2] && range[1] == range[3] && text.is_empty() {
            // Empty change.
            continue;
        }
        let original = value_in_range(model, &lines, range);
        let text = normalize_eol(&text, eol);
        if original == text {
            // No-op.
            continue;
        }
        if text.len().max(original.len()) > DIFF_LIMIT {
            result.push(WorkerEdit {
                range: Some(range),
                text: Some(text),
                eol: None,
            });
            continue;
        }
        let changes = string_diff(&original, &text);
        let edit_offset = offset_at(&lines, range[0], range[1]);
        let mut new_edits: Vec<WorkerEdit> = Vec::new();
        let mut use_original_edit = false;
        for change in changes {
            let original_end = change.original_start + change.original_length;
            let start = position_at(&lines, edit_offset + change.original_start);
            let end = position_at(&lines, edit_offset + original_end);
            let follows_high_surrogate = |position: (i64, i64)| {
                let (line_start, line_length) = lines[position.0 as usize - 1];
                position.1 > 1
                    && position.1 <= line_length as i64 + 1
                    && is_high_surrogate(model[line_start + position.1 as usize - 2])
            };
            if follows_high_surrogate(start) || follows_high_surrogate(end) {
                use_original_edit = true;
                break;
            }
            let new_range = [start.0, start.1, end.0, end.1];
            let new_text =
                text[change.modified_start..change.modified_start + change.modified_length]
                    .to_vec();
            if value_in_range(model, &lines, new_range) != new_text {
                new_edits.push(WorkerEdit {
                    range: Some(new_range),
                    text: Some(new_text),
                    eol: None,
                });
            }
        }
        if use_original_edit {
            result.push(WorkerEdit {
                range: Some(range),
                text: Some(text),
                eol: None,
            });
        } else {
            result.extend(new_edits);
        }
    }
    if let Some(eol) = last_eol {
        result.push(WorkerEdit {
            range: Some([0, 0, 0, 0]),
            text: Some(Vec::new()),
            eol: Some(eol),
        });
    }
    result
}

// -- base/common/diff/diff.js: stringDiff -----------------------------------------
//
// The `pretty` cleanup is not ported: `computeMoreMinimalEdits`
// always asks for the unpretty diff. The sequences are code units,
// or code points when either side contains a surrogate pair.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffChange {
    pub original_start: usize,
    pub original_length: usize,
    pub modified_start: usize,
    pub modified_length: usize,
}

fn contains_surrogate_pair(value: &[u16]) -> bool {
    value.windows(2).any(|pair| {
        is_high_surrogate(pair[0]) && (0xdc00..0xe000).contains(&pair[1])
    })
}

/// The elements and their offsets: code points when `code_points`,
/// else the code units themselves.
fn diff_sequence(source: &[u16], code_points: bool) -> (Vec<i32>, Vec<usize>) {
    if !code_points {
        return (
            source.iter().map(|&unit| i32::from(unit)).collect(),
            (0..=source.len()).collect(),
        );
    }
    let mut elements = Vec::new();
    let mut offsets = Vec::new();
    let mut offset = 0;
    while offset < source.len() {
        offsets.push(offset);
        let unit = source[offset];
        if is_high_surrogate(unit)
            && offset + 1 < source.len()
            && (0xdc00..0xe000).contains(&source[offset + 1])
        {
            let code_point =
                0x10000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(source[offset + 1]) - 0xdc00);
            elements.push(code_point as i32);
            offset += 2;
        } else {
            elements.push(i32::from(unit));
            offset += 1;
        }
    }
    offsets.push(source.len());
    (elements, offsets)
}

/// `stringDiff(original, modified, false)`.
pub fn string_diff(original: &[u16], modified: &[u16]) -> Vec<DiffChange> {
    let code_points = contains_surrogate_pair(original) || contains_surrogate_pair(modified);
    let (original_elements, original_offsets) = diff_sequence(original, code_points);
    let (modified_elements, modified_offsets) = diff_sequence(modified, code_points);
    let mut diff = LcsDiff {
        original: original_elements,
        modified: modified_elements,
        forward_history: Vec::new(),
        reverse_history: Vec::new(),
    };
    let changes = diff.compute_diff_recursive(
        0,
        diff.original.len() as i64 - 1,
        0,
        diff.modified.len() as i64 - 1,
    );
    if !code_points {
        return changes;
    }
    changes
        .into_iter()
        .map(|change| {
            let original_start = original_offsets[change.original_start];
            let original_end = original_offsets[change.original_start + change.original_length];
            let modified_start = modified_offsets[change.modified_start];
            let modified_end = modified_offsets[change.modified_start + change.modified_length];
            DiffChange {
                original_start,
                original_length: original_end - original_start,
                modified_start,
                modified_length: modified_end - modified_start,
            }
        })
        .collect()
}

const MAX_SAFE_SMALL_INTEGER: i64 = 1_073_741_824;
const MAX_DIFFERENCES_HISTORY: i64 = 1447;

/// `DiffChangeHelper`.
#[derive(Default)]
struct DiffChangeHelper {
    changes: Vec<DiffChange>,
    original_start: i64,
    modified_start: i64,
    original_count: i64,
    modified_count: i64,
}

impl DiffChangeHelper {
    fn new() -> Self {
        DiffChangeHelper {
            changes: Vec::new(),
            original_start: MAX_SAFE_SMALL_INTEGER,
            modified_start: MAX_SAFE_SMALL_INTEGER,
            original_count: 0,
            modified_count: 0,
        }
    }

    fn mark_next_change(&mut self) {
        if self.original_count > 0 || self.modified_count > 0 {
            self.changes.push(DiffChange {
                original_start: self.original_start as usize,
                original_length: self.original_count as usize,
                modified_start: self.modified_start as usize,
                modified_length: self.modified_count as usize,
            });
        }
        self.original_count = 0;
        self.modified_count = 0;
        self.original_start = MAX_SAFE_SMALL_INTEGER;
        self.modified_start = MAX_SAFE_SMALL_INTEGER;
    }

    fn add_original_element(&mut self, original_index: i64, modified_index: i64) {
        self.original_start = self.original_start.min(original_index);
        self.modified_start = self.modified_start.min(modified_index);
        self.original_count += 1;
    }

    fn add_modified_element(&mut self, original_index: i64, modified_index: i64) {
        self.original_start = self.original_start.min(original_index);
        self.modified_start = self.modified_start.min(modified_index);
        self.modified_count += 1;
    }

    fn get_changes(mut self) -> Vec<DiffChange> {
        if self.original_count > 0 || self.modified_count > 0 {
            self.mark_next_change();
        }
        self.changes
    }

    fn get_reverse_changes(mut self) -> Vec<DiffChange> {
        if self.original_count > 0 || self.modified_count > 0 {
            self.mark_next_change();
        }
        self.changes.reverse();
        self.changes
    }
}

/// `LcsDiff`, Myers' algorithm as Monaco ports it from C#.
struct LcsDiff {
    original: Vec<i32>,
    modified: Vec<i32>,
    forward_history: Vec<Vec<i32>>,
    reverse_history: Vec<Vec<i32>>,
}

impl LcsDiff {
    fn elements_are_equal(&self, original_index: i64, modified_index: i64) -> bool {
        self.original[original_index as usize] == self.modified[modified_index as usize]
    }

    fn compute_diff_recursive(
        &mut self,
        mut original_start: i64,
        mut original_end: i64,
        mut modified_start: i64,
        mut modified_end: i64,
    ) -> Vec<DiffChange> {
        while original_start <= original_end
            && modified_start <= modified_end
            && self.elements_are_equal(original_start, modified_start)
        {
            original_start += 1;
            modified_start += 1;
        }
        while original_end >= original_start
            && modified_end >= modified_start
            && self.elements_are_equal(original_end, modified_end)
        {
            original_end -= 1;
            modified_end -= 1;
        }
        if original_start > original_end || modified_start > modified_end {
            if modified_start <= modified_end {
                // All insertions.
                return vec![DiffChange {
                    original_start: original_start as usize,
                    original_length: 0,
                    modified_start: modified_start as usize,
                    modified_length: (modified_end - modified_start + 1) as usize,
                }];
            }
            if original_start <= original_end {
                // All deletions.
                return vec![DiffChange {
                    original_start: original_start as usize,
                    original_length: (original_end - original_start + 1) as usize,
                    modified_start: modified_start as usize,
                    modified_length: 0,
                }];
            }
            return Vec::new();
        }
        let (mut mid_original, mut mid_modified) = (0, 0);
        let result = self.compute_recursion_point(
            original_start,
            original_end,
            modified_start,
            modified_end,
            &mut mid_original,
            &mut mid_modified,
        );
        if let Some(changes) = result {
            return changes;
        }
        let left = self.compute_diff_recursive(
            original_start,
            mid_original,
            modified_start,
            mid_modified,
        );
        let right = self.compute_diff_recursive(
            mid_original + 1,
            original_end,
            mid_modified + 1,
            modified_end,
        );
        concatenate_changes(left, right)
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_trace(
        &self,
        mut diagonal_forward_base: i64,
        diagonal_forward_start: i64,
        diagonal_forward_end: i64,
        diagonal_forward_offset: i64,
        mut diagonal_reverse_base: i64,
        diagonal_reverse_start: i64,
        diagonal_reverse_end: i64,
        diagonal_reverse_offset: i64,
        mut forward_points: Vec<i32>,
        mut reverse_points: Vec<i32>,
        mid_original: i64,
        _original_end: i64,
        mid_modified: i64,
        _modified_end: i64,
        delta_is_even: bool,
    ) -> Vec<DiffChange> {
        // Walk backward through the forward diagonals history.
        let mut change_helper = DiffChangeHelper::new();
        let mut diagonal_min = diagonal_forward_start;
        let mut diagonal_max = diagonal_forward_end;
        let mut diagonal_relative = (mid_original - mid_modified) - diagonal_forward_offset;
        let mut last_original_index = -MAX_SAFE_SMALL_INTEGER;
        let mut history_index = self.forward_history.len() as i64 - 1;
        loop {
            let diagonal = diagonal_relative + diagonal_forward_base;
            let (original_index, modified_index);
            if diagonal == diagonal_min
                || (diagonal < diagonal_max
                    && forward_points[(diagonal - 1) as usize]
                        < forward_points[(diagonal + 1) as usize])
            {
                // Vertical line (the element is an insert).
                original_index = i64::from(forward_points[(diagonal + 1) as usize]);
                modified_index = original_index - diagonal_relative - diagonal_forward_offset;
                if original_index < last_original_index {
                    change_helper.mark_next_change();
                }
                last_original_index = original_index;
                change_helper.add_modified_element(original_index + 1, modified_index);
                diagonal_relative = (diagonal + 1) - diagonal_forward_base;
            } else {
                // Horizontal line (the element is a deletion).
                original_index = i64::from(forward_points[(diagonal - 1) as usize]) + 1;
                modified_index = original_index - diagonal_relative - diagonal_forward_offset;
                if original_index < last_original_index {
                    change_helper.mark_next_change();
                }
                last_original_index = original_index - 1;
                change_helper.add_original_element(original_index, modified_index + 1);
                diagonal_relative = (diagonal - 1) - diagonal_forward_base;
            }
            if history_index >= 0 {
                forward_points = self.forward_history[history_index as usize].clone();
                diagonal_forward_base = i64::from(forward_points[0]);
                diagonal_min = 1;
                diagonal_max = forward_points.len() as i64 - 1;
            }
            history_index -= 1;
            if history_index < -1 {
                break;
            }
        }
        let forward_changes = change_helper.get_reverse_changes();

        // Walk backward through the reverse diagonals history.
        let mut change_helper = DiffChangeHelper::new();
        let mut diagonal_min = diagonal_reverse_start;
        let mut diagonal_max = diagonal_reverse_end;
        let mut diagonal_relative = (mid_original - mid_modified) - diagonal_reverse_offset;
        let mut last_original_index = MAX_SAFE_SMALL_INTEGER;
        let mut history_index = if delta_is_even {
            self.reverse_history.len() as i64 - 1
        } else {
            self.reverse_history.len() as i64 - 2
        };
        loop {
            let diagonal = diagonal_relative + diagonal_reverse_base;
            let (original_index, modified_index);
            if diagonal == diagonal_min
                || (diagonal < diagonal_max
                    && reverse_points[(diagonal - 1) as usize]
                        >= reverse_points[(diagonal + 1) as usize])
            {
                // Horizontal line (the element is a deletion).
                original_index = i64::from(reverse_points[(diagonal + 1) as usize]) - 1;
                modified_index = original_index - diagonal_relative - diagonal_reverse_offset;
                if original_index > last_original_index {
                    change_helper.mark_next_change();
                }
                last_original_index = original_index + 1;
                change_helper.add_original_element(original_index + 1, modified_index + 1);
                diagonal_relative = (diagonal + 1) - diagonal_reverse_base;
            } else {
                // Vertical line (the element is an insertion).
                original_index = i64::from(reverse_points[(diagonal - 1) as usize]);
                modified_index = original_index - diagonal_relative - diagonal_reverse_offset;
                if original_index > last_original_index {
                    change_helper.mark_next_change();
                }
                last_original_index = original_index;
                change_helper.add_modified_element(original_index + 1, modified_index + 1);
                diagonal_relative = (diagonal - 1) - diagonal_reverse_base;
            }
            if history_index >= 0 {
                reverse_points = self.reverse_history[history_index as usize].clone();
                diagonal_reverse_base = i64::from(reverse_points[0]);
                diagonal_min = 1;
                diagonal_max = reverse_points.len() as i64 - 1;
            }
            history_index -= 1;
            if history_index < -1 {
                break;
            }
        }
        let reverse_changes = change_helper.get_changes();
        concatenate_changes(forward_changes, reverse_changes)
    }

    #[allow(unused_assignments)]
    fn compute_recursion_point(
        &mut self,
        mut original_start: i64,
        original_end: i64,
        mut modified_start: i64,
        modified_end: i64,
        mid_original: &mut i64,
        mid_modified: &mut i64,
    ) -> Option<Vec<DiffChange>> {
        let (mut original_index, mut modified_index) = (0, 0);
        let (mut diagonal_forward_start, mut diagonal_forward_end) = (0, 0);
        let (mut diagonal_reverse_start, mut diagonal_reverse_end) = (0, 0);
        original_start -= 1;
        modified_start -= 1;
        *mid_original = 0;
        *mid_modified = 0;
        self.forward_history = Vec::new();
        self.reverse_history = Vec::new();
        let max_differences = (original_end - original_start) + (modified_end - modified_start);
        let num_diagonals = max_differences + 1;
        let mut forward_points = vec![0i32; num_diagonals as usize];
        let mut reverse_points = vec![0i32; num_diagonals as usize];
        let diagonal_forward_base = modified_end - modified_start;
        let diagonal_reverse_base = original_end - original_start;
        let diagonal_forward_offset = original_start - modified_start;
        let diagonal_reverse_offset = original_end - modified_end;
        let delta = diagonal_reverse_base - diagonal_forward_base;
        let delta_is_even = delta % 2 == 0;
        forward_points[diagonal_forward_base as usize] = original_start as i32;
        reverse_points[diagonal_reverse_base as usize] = original_end as i32;

        let mut num_differences = 1;
        while num_differences <= max_differences / 2 + 1 {
            // Forward direction.
            diagonal_forward_start = clip_diagonal_bound(
                diagonal_forward_base - num_differences,
                num_differences,
                diagonal_forward_base,
                num_diagonals,
            );
            diagonal_forward_end = clip_diagonal_bound(
                diagonal_forward_base + num_differences,
                num_differences,
                diagonal_forward_base,
                num_diagonals,
            );
            let mut diagonal = diagonal_forward_start;
            while diagonal <= diagonal_forward_end {
                if diagonal == diagonal_forward_start
                    || (diagonal < diagonal_forward_end
                        && forward_points[(diagonal - 1) as usize]
                            < forward_points[(diagonal + 1) as usize])
                {
                    original_index = i64::from(forward_points[(diagonal + 1) as usize]);
                } else {
                    original_index = i64::from(forward_points[(diagonal - 1) as usize]) + 1;
                }
                modified_index =
                    original_index - (diagonal - diagonal_forward_base) - diagonal_forward_offset;
                let temp_original_index = original_index;
                while original_index < original_end
                    && modified_index < modified_end
                    && self.elements_are_equal(original_index + 1, modified_index + 1)
                {
                    original_index += 1;
                    modified_index += 1;
                }
                forward_points[diagonal as usize] = original_index as i32;
                if !delta_is_even && (diagonal - diagonal_reverse_base).abs() <= num_differences - 1
                {
                    if original_index >= i64::from(reverse_points[diagonal as usize]) {
                        *mid_original = original_index;
                        *mid_modified = modified_index;
                        if temp_original_index
                            <= i64::from(reverse_points[diagonal as usize])
                            && num_differences <= MAX_DIFFERENCES_HISTORY + 1
                        {
                            return Some(self.walk_trace(
                                diagonal_forward_base,
                                diagonal_forward_start,
                                diagonal_forward_end,
                                diagonal_forward_offset,
                                diagonal_reverse_base,
                                diagonal_reverse_start,
                                diagonal_reverse_end,
                                diagonal_reverse_offset,
                                forward_points,
                                reverse_points,
                                *mid_original,
                                original_end,
                                *mid_modified,
                                modified_end,
                                delta_is_even,
                            ));
                        }
                        return None;
                    }
                }
                diagonal += 2;
            }
            // Reverse direction.
            diagonal_reverse_start = clip_diagonal_bound(
                diagonal_reverse_base - num_differences,
                num_differences,
                diagonal_reverse_base,
                num_diagonals,
            );
            diagonal_reverse_end = clip_diagonal_bound(
                diagonal_reverse_base + num_differences,
                num_differences,
                diagonal_reverse_base,
                num_diagonals,
            );
            let mut diagonal = diagonal_reverse_start;
            while diagonal <= diagonal_reverse_end {
                if diagonal == diagonal_reverse_start
                    || (diagonal < diagonal_reverse_end
                        && reverse_points[(diagonal - 1) as usize]
                            >= reverse_points[(diagonal + 1) as usize])
                {
                    original_index = i64::from(reverse_points[(diagonal + 1) as usize]) - 1;
                } else {
                    original_index = i64::from(reverse_points[(diagonal - 1) as usize]);
                }
                modified_index =
                    original_index - (diagonal - diagonal_reverse_base) - diagonal_reverse_offset;
                let temp_original_index = original_index;
                while original_index > original_start
                    && modified_index > modified_start
                    && self.elements_are_equal(original_index, modified_index)
                {
                    original_index -= 1;
                    modified_index -= 1;
                }
                reverse_points[diagonal as usize] = original_index as i32;
                if delta_is_even && (diagonal - diagonal_forward_base).abs() <= num_differences {
                    if original_index <= i64::from(forward_points[diagonal as usize]) {
                        *mid_original = original_index;
                        *mid_modified = modified_index;
                        if temp_original_index
                            >= i64::from(forward_points[diagonal as usize])
                            && num_differences <= MAX_DIFFERENCES_HISTORY + 1
                        {
                            return Some(self.walk_trace(
                                diagonal_forward_base,
                                diagonal_forward_start,
                                diagonal_forward_end,
                                diagonal_forward_offset,
                                diagonal_reverse_base,
                                diagonal_reverse_start,
                                diagonal_reverse_end,
                                diagonal_reverse_offset,
                                forward_points,
                                reverse_points,
                                *mid_original,
                                original_end,
                                *mid_modified,
                                modified_end,
                                delta_is_even,
                            ));
                        }
                        return None;
                    }
                }
                diagonal += 2;
            }
            // Save the current vectors to history.
            if num_differences <= MAX_DIFFERENCES_HISTORY {
                let mut temp =
                    vec![0i32; (diagonal_forward_end - diagonal_forward_start + 2) as usize];
                temp[0] = (diagonal_forward_base - diagonal_forward_start + 1) as i32;
                temp[1..].copy_from_slice(
                    &forward_points
                        [diagonal_forward_start as usize..=diagonal_forward_end as usize],
                );
                self.forward_history.push(temp);
                let mut temp =
                    vec![0i32; (diagonal_reverse_end - diagonal_reverse_start + 2) as usize];
                temp[0] = (diagonal_reverse_base - diagonal_reverse_start + 1) as i32;
                temp[1..].copy_from_slice(
                    &reverse_points
                        [diagonal_reverse_start as usize..=diagonal_reverse_end as usize],
                );
                self.reverse_history.push(temp);
            }
            num_differences += 1;
        }
        Some(self.walk_trace(
            diagonal_forward_base,
            diagonal_forward_start,
            diagonal_forward_end,
            diagonal_forward_offset,
            diagonal_reverse_base,
            diagonal_reverse_start,
            diagonal_reverse_end,
            diagonal_reverse_offset,
            forward_points,
            reverse_points,
            *mid_original,
            original_end,
            *mid_modified,
            modified_end,
            delta_is_even,
        ))
    }
}

/// `ConcatenateChanges`.
fn concatenate_changes(left: Vec<DiffChange>, right: Vec<DiffChange>) -> Vec<DiffChange> {
    if left.is_empty() || right.is_empty() {
        return if right.is_empty() { left } else { right };
    }
    if let Some(merged) = changes_overlap(&left[left.len() - 1], &right[0]) {
        let mut result = left[..left.len() - 1].to_vec();
        result.push(merged);
        result.extend_from_slice(&right[1..]);
        result
    } else {
        let mut result = left;
        result.extend(right);
        result
    }
}

/// `ChangesOverlap`: the merged change, when the two overlap.
fn changes_overlap(left: &DiffChange, right: &DiffChange) -> Option<DiffChange> {
    if left.original_start + left.original_length >= right.original_start
        || left.modified_start + left.modified_length >= right.modified_start
    {
        let original_length = if left.original_start + left.original_length >= right.original_start
        {
            right.original_start + right.original_length - left.original_start
        } else {
            left.original_length
        };
        let modified_length = if left.modified_start + left.modified_length >= right.modified_start
        {
            right.modified_start + right.modified_length - left.modified_start
        } else {
            left.modified_length
        };
        Some(DiffChange {
            original_start: left.original_start,
            original_length,
            modified_start: left.modified_start,
            modified_length,
        })
    } else {
        None
    }
}

/// `ClipDiagonalBound`.
fn clip_diagonal_bound(
    diagonal: i64,
    num_differences: i64,
    diagonal_base_index: i64,
    num_diagonals: i64,
) -> i64 {
    if diagonal >= 0 && diagonal < num_diagonals {
        return diagonal;
    }
    let diagonals_below = diagonal_base_index;
    let diagonals_above = num_diagonals - diagonal_base_index - 1;
    let diff_even = num_differences % 2 == 0;
    if diagonal < 0 {
        let lower_bound_even = diagonals_below % 2 == 0;
        if diff_even == lower_bound_even {
            0
        } else {
            1
        }
    } else {
        let upper_bound_even = diagonals_above % 2 == 0;
        if diff_even == upper_bound_even {
            num_diagonals - 1
        } else {
            num_diagonals - 2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn change(o: usize, ol: usize, m: usize, ml: usize) -> DiffChange {
        DiffChange {
            original_start: o,
            original_length: ol,
            modified_start: m,
            modified_length: ml,
        }
    }

    #[test]
    fn string_diff_splits_a_full_replace() {
        // The changes Monaco's worker made of the probe's format.
        assert_eq!(
            string_diff(&units("aaa bbb\nccc ddd"), &units("XXX YYY\nZZZ WWW")),
            vec![
                change(0, 3, 0, 3),
                change(4, 3, 4, 3),
                change(8, 3, 8, 3),
                change(12, 3, 12, 3),
            ]
        );
        assert_eq!(string_diff(&units("abc"), &units("abc")), vec![]);
        assert_eq!(
            string_diff(&units("abc"), &units("axbyc")),
            vec![change(1, 0, 1, 1), change(2, 0, 3, 1)]
        );
        assert_eq!(
            string_diff(&units(""), &units("ab")),
            vec![change(0, 0, 0, 2)]
        );
        assert_eq!(
            string_diff(&units("ab"), &units("")),
            vec![change(0, 2, 0, 0)]
        );
        // A surrogate pair is one element.
        assert_eq!(
            string_diff(&units("a\u{1f600}b"), &units("a\u{1f601}b")),
            vec![change(1, 2, 1, 2)]
        );
    }

    #[test]
    fn string_diff_applies_cleanly() {
        // Deterministic pseudo-random pairs: applying the changes
        // to the original gives the modified text.
        let mut seed = 0x2545_u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) as usize
        };
        for _ in 0..200 {
            let alphabet = b"abcd \n";
            let original: Vec<u16> = (0..next() % 40)
                .map(|_| u16::from(alphabet[next() % alphabet.len()]))
                .collect();
            let modified: Vec<u16> = (0..next() % 40)
                .map(|_| u16::from(alphabet[next() % alphabet.len()]))
                .collect();
            let changes = string_diff(&original, &modified);
            let mut rebuilt = Vec::new();
            let mut at = 0;
            for change in &changes {
                rebuilt.extend_from_slice(&original[at..change.original_start]);
                rebuilt.extend_from_slice(
                    &modified[change.modified_start..change.modified_start + change.modified_length],
                );
                at = change.original_start + change.original_length;
            }
            rebuilt.extend_from_slice(&original[at..]);
            assert_eq!(rebuilt, modified);
        }
    }

    #[test]
    fn minimal_edits_drop_noops_and_keep_eol() {
        let model = units("aaa bbb\nccc ddd");
        let edits = vec![
            WorkerEdit {
                range: Some([1, 1, 2, 8]),
                text: Some(units("XXX YYY\r\nZZZ WWW")),
                eol: Some(1),
            },
            WorkerEdit {
                range: Some([1, 1, 1, 4]),
                text: Some(units("aaa")),
                eol: None,
            },
        ];
        let result = minimal_edits(&model, &units("\n"), edits);
        // The second edit sorts first and is a no-op; the first is
        // split, and the eol edit is appended.
        assert_eq!(result.len(), 5);
        assert_eq!(result[0].range, Some([1, 1, 1, 4]));
        assert_eq!(result[0].text, Some(units("XXX")));
        assert_eq!(result[4].range, Some([0, 0, 0, 0]));
        assert_eq!(result[4].eol, Some(1));
    }

    #[test]
    fn ranges_merge_when_touching() {
        assert_eq!(
            merge_ranges(&[[3, 1, 3, 5], [1, 1, 1, 5], [1, 5, 2, 3], [5, 1, 5, 2]]),
            vec![[1, 1, 2, 3], [3, 1, 3, 5], [5, 1, 5, 2]]
        );
        assert_eq!(
            selection_ranges(&[([2, 3, 2, 3], 9), ([2, 3, 2, 6], 9)]),
            vec![[2, 1, 2, 9], [2, 3, 2, 6]]
        );
    }

    #[test]
    fn synthetic_document_formatters() {
        let document = vec![json!({ "extensionId": "a" }), json!({})];
        let range = vec![
            json!({ "extensionId": "a" }),
            json!({ "extensionId": "b" }),
            json!({ "extensionId": "b" }),
            json!({}),
        ];
        assert_eq!(
            document_formatter_order(&document, &range),
            vec![(0, 0), (0, 1), (1, 1), (1, 3)]
        );
    }
}
