//! The text model: a piece tree document, edits, and undo/redo history.
//!
//! Text is stored and exchanged as UTF-16 code units (`Vec<u16>`), as in Monaco, so lone surrogates
//! are kept exactly. The `String` accessors are lossy conveniences for Rust callers.
//!
//! Edits are applied bottom-up so that the positions of earlier edits in a batch stay valid. Each
//! applied edit records its inverse at the moment it is applied, which lets undo replay inverses in
//! reverse order without needing to re-map positions.

use std::fmt;

use crate::piece_tree::{normalize_breaks, PieceTree};
use crate::position::{Position, Range, Selection};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::CrLf => "\r\n",
        }
    }

    fn from_tree(s: &str) -> Self {
        if s == "\r\n" {
            Eol::CrLf
        } else {
            Eol::Lf
        }
    }
}

/// UTF-16 code units of a Rust string.
pub fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Lossy conversion of UTF-16 code units to a Rust string (lone surrogates become U+FFFD).
pub fn units_to_string(u: &[u16]) -> String {
    String::from_utf16_lossy(u)
}

/// A replacement of `range` with `text`, as UTF-16 code units. `text` may use `\n` or `\r\n`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range,
    pub text: Vec<u16>,
}

impl Edit {
    pub fn new(range: Range, text: &str) -> Self {
        Self {
            range,
            text: units(text),
        }
    }
}

/// A single applied change, shaped like Monaco's `IModelContentChange`, plus
/// `inserted_end` which cursor mapping needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentChange {
    /// Replaced range, in pre-edit coordinates.
    pub range: Range,
    /// UTF-16 offset of `range.start` before the edit.
    pub range_offset: usize,
    /// UTF-16 length of the replaced text, counting EOL as the model does.
    pub range_length: usize,
    /// Inserted text, normalised to the model's EOL.
    pub text: Vec<u16>,
    /// Post-edit position where the inserted text ends.
    pub inserted_end: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// Two edits in one batch touch overlapping ranges.
    Overlapping { first: Range, second: Range },
    /// The editor is read-only.
    ReadOnly,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::Overlapping { first, second } => {
                write!(f, "edits overlap: {:?} and {:?}", first, second)
            }
            EditError::ReadOnly => write!(f, "editor is read-only"),
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Debug, Clone)]
struct HistoryEntry {
    /// Edits in the order they were applied.
    forward: Vec<Edit>,
    /// Inverse of each applied edit, in the same order as `forward`.
    inverse: Vec<Edit>,
    cursor_before: Vec<Selection>,
    cursor_after: Vec<Selection>,
}

/// Result of an undo or redo: the content changes made and the selections to restore.
#[derive(Debug, Clone)]
pub struct HistoryResult {
    pub changes: Vec<ContentChange>,
    pub selections: Vec<Selection>,
}

#[derive(Debug, Clone)]
pub struct TextModel {
    tree: PieceTree,
    version_id: u64,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    /// When true, the next coalescing edit starts a new undo entry.
    break_coalescing: bool,
}

impl Default for TextModel {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextModel {
    pub fn new(text: &str) -> Self {
        Self::new_units(&units(text))
    }

    pub fn new_units(text: &[u16]) -> Self {
        Self {
            tree: PieceTree::from_text(&builder_input(text)),
            version_id: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            break_coalescing: true,
        }
    }

    pub fn eol(&self) -> Eol {
        Eol::from_tree(self.tree.eol())
    }

    pub fn version_id(&self) -> u64 {
        self.version_id
    }

    pub fn line_count(&self) -> usize {
        self.tree.line_count() as usize
    }

    /// Length of a 1-based line in UTF-16 code units, without its break.
    fn line_len(&self, line: usize) -> usize {
        self.tree.get_line_length(line as i64) as usize
    }

    /// The code unit at a 0-based index of a 1-based line. Out-of-range reads give 0, as Monaco's
    /// `getLineCharCode` does.
    fn unit(&self, line: usize, index: usize) -> u16 {
        self.tree.get_line_char_code(line as i64, index as i64)
    }

    /// Content of a 1-based line, without its terminator, as UTF-16 code units.
    pub fn line_content_units(&self, line: usize) -> Option<Vec<u16>> {
        if line >= 1 && line <= self.line_count() {
            Some(self.tree.get_line_content(line as i64))
        } else {
            None
        }
    }

    /// Lossy string form of `line_content_units`.
    pub fn line_content(&self, line: usize) -> Option<String> {
        self.line_content_units(line).map(|u| units_to_string(&u))
    }

    /// Largest valid 1-based column on a line (one past its last UTF-16 unit).
    pub fn line_max_column(&self, line: usize) -> Option<usize> {
        if line >= 1 && line <= self.line_count() {
            Some(self.line_len(line) + 1)
        } else {
            None
        }
    }

    pub fn end_position(&self) -> Position {
        let last = self.line_count();
        Position::new(last, self.line_len(last) + 1)
    }

    /// The whole document as UTF-16 code units, with breaks in the model's EOL.
    pub fn value_units(&self) -> Vec<u16> {
        let end = self.end_position();
        self.tree
            .get_value_in_range(1, 1, end.line as i64, end.column as i64, self.tree.eol())
    }

    /// Lossy string form of `value_units`.
    pub fn value(&self) -> String {
        units_to_string(&self.value_units())
    }

    /// The text in a range, as UTF-16 code units. The range is validated first.
    pub fn value_in_range_units(&self, range: Range) -> Vec<u16> {
        let r = self.validate_range(range);
        self.tree.get_value_in_range(
            r.start.line as i64,
            r.start.column as i64,
            r.end.line as i64,
            r.end.column as i64,
            self.tree.eol(),
        )
    }

    /// Lossy string form of `value_in_range_units`.
    pub fn value_in_range(&self, range: Range) -> String {
        units_to_string(&self.value_in_range_units(range))
    }

    /// Monaco's `TextModel._validatePosition` with `StringOffsetValidationType.Relaxed`: a line before
    /// the document maps to (1, 1), a line after it maps to the document end, and otherwise the column
    /// is clamped to the line. Used by `getOffsetAt`.
    pub fn validate_position_relaxed(&self, p: Position) -> Position {
        let last = self.line_count();
        if p.line < 1 {
            return Position::new(1, 1);
        }
        if p.line > last {
            return Position::new(last, self.line_len(last) + 1);
        }
        let max = self.line_len(p.line) + 1;
        Position::new(p.line, p.column.clamp(1, max))
    }

    /// Monaco's `validatePosition`: the relaxed rules, plus a column just after a high surrogate moves
    /// back in front of it (`StringOffsetValidationType.SurrogatePairs`).
    pub fn validate_position(&self, p: Position) -> Position {
        let r = self.validate_position_relaxed(p);
        let max = self.line_len(r.line) + 1;
        if r.column <= 1 || r.column >= max {
            return r;
        }
        if is_high_surrogate(self.unit(r.line, r.column - 2)) {
            return Position::new(r.line, r.column - 1);
        }
        r
    }

    /// Monaco's `validateRange`: positions are validated relaxed, then a start or end inside a
    /// surrogate pair is widened to cover the whole pair. A collapsed range moves instead of widening.
    pub fn validate_range(&self, r: Range) -> Range {
        // Endpoints are validated by role; the pair is ordered only at the end, as Monaco's Range does.
        let start = self.validate_position_relaxed(r.start);
        let end = self.validate_position_relaxed(r.end);
        let start_inside =
            start.column > 1 && is_high_surrogate(self.unit(start.line, start.column - 2));
        let end_len = self.line_len(end.line);
        let end_inside = end.column > 1
            && end.column <= end_len
            && is_high_surrogate(self.unit(end.line, end.column - 2));
        match (start_inside, end_inside) {
            (false, false) => Range::new(start, end),
            _ if start == end => Range::new(
                Position::new(start.line, start.column - 1),
                Position::new(end.line, end.column - 1),
            ),
            (true, true) => Range::new(
                Position::new(start.line, start.column - 1),
                Position::new(end.line, end.column + 1),
            ),
            (true, false) => Range::new(Position::new(start.line, start.column - 1), end),
            (false, true) => Range::new(start, Position::new(end.line, end.column + 1)),
        }
    }

    /// UTF-16 offset of a position, counting each line break as the model's EOL. Monaco's `getOffsetAt`.
    pub fn offset_at(&self, p: Position) -> usize {
        let p = self.validate_position_relaxed(p);
        self.tree.get_offset_at(p.line as i64, p.column as i64) as usize
    }

    /// Inverse of `offset_at`, matching Monaco's `getPositionAt`, which clamps the offset to the document.
    pub fn position_at(&self, offset: usize) -> Position {
        let offset = offset.min(self.tree.length() as usize) as i64;
        let (line, column) = self.tree.get_position_at(offset);
        Position::new(line as usize, column as usize)
    }

    /// Position one code point to the left, crossing line breaks.
    pub fn position_left(&self, p: Position) -> Position {
        let p = self.validate_position(p);
        if p.column > 1 {
            let step = if is_low_surrogate(self.unit(p.line, p.column - 2))
                && p.column > 2
                && is_high_surrogate(self.unit(p.line, p.column - 3))
            {
                2
            } else {
                1
            };
            Position::new(p.line, p.column - step)
        } else if p.line > 1 {
            Position::new(p.line - 1, self.line_max_column(p.line - 1).unwrap())
        } else {
            p
        }
    }

    /// Position one code point to the right, crossing line breaks.
    pub fn position_right(&self, p: Position) -> Position {
        let p = self.validate_position(p);
        let max = self.line_max_column(p.line).unwrap();
        if p.column < max {
            let step = if is_high_surrogate(self.unit(p.line, p.column - 1))
                && p.column + 1 < max
                && is_low_surrogate(self.unit(p.line, p.column))
            {
                2
            } else {
                1
            };
            Position::new(p.line, p.column + step)
        } else if p.line < self.line_count() {
            Position::new(p.line + 1, 1)
        } else {
            p
        }
    }

    /// Applies a batch of edits as one operation.
    ///
    /// Edits must not overlap. Returns the changes in the order they were
    /// applied. `cursor_before` is stored with the undo entry so that undo can
    /// restore it. When `coalesce` is true and the previous edit was also
    /// coalescing, this batch joins the previous undo entry.
    pub fn apply_edits(
        &mut self,
        edits: &[Edit],
        coalesce: bool,
        cursor_before: &[Selection],
    ) -> Result<Vec<ContentChange>, EditError> {
        if edits.is_empty() {
            return Ok(Vec::new());
        }

        // Monaco's PieceTreeTextBuffer.applyEdits: validate, sort ascending by range end (then start,
        // then input index), reject any range that starts before the previous one ends, then apply
        // bottom-up. Touching ranges are allowed.
        let mut ordered: Vec<(usize, Edit)> = edits
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let (range, text) = self.validate_edit(e.range, &e.text);
                (i, Edit { range, text })
            })
            .collect();
        ordered.sort_by(|(ia, a), (ib, b)| {
            a.range
                .end
                .cmp(&b.range.end)
                .then(a.range.start.cmp(&b.range.start))
                .then(ia.cmp(ib))
        });
        for pair in ordered.windows(2) {
            if pair[1].1.range.start < pair[0].1.range.end {
                return Err(EditError::Overlapping {
                    first: pair[0].1.range,
                    second: pair[1].1.range,
                });
            }
        }
        // Monaco skips an empty-range, empty-text operation entirely: no change, no inverse.
        let ordered: Vec<Edit> = ordered
            .into_iter()
            .map(|(_, e)| e)
            .filter(|e| !(e.range.start == e.range.end && e.text.is_empty()))
            .collect();

        let mut changes = Vec::with_capacity(ordered.len());
        let mut forward = Vec::with_capacity(ordered.len());
        let mut inverse = Vec::with_capacity(ordered.len());
        // Bottom-up, the reverse of the ascending order, as Monaco's _doApplyEdits does.
        for edit in ordered.iter().rev() {
            let (change, inv) = self.replace_range(edit.range, &edit.text);
            forward.push(edit.clone());
            inverse.push(inv);
            changes.push(change);
        }

        self.record(forward, inverse, coalesce, cursor_before);
        self.redo_stack.clear();
        self.version_id += 1;
        Ok(changes)
    }

    /// Replaces the whole document. This clears undo and redo history, as Monaco's `setValue` does.
    /// The text is built into a new piece tree, so the EOL is detected from the new text.
    pub fn set_value_units(&mut self, text: &[u16]) -> ContentChange {
        let text = builder_input(text);
        let end = self.end_position();
        let full = Range::new(Position::new(1, 1), end);
        let range_length = self.offset_at(end);
        let new_tree = PieceTree::from_text(&text);
        let inserted = normalize_breaks(&text, new_tree.eol());
        let inserted_end = end_after(Position::new(1, 1), &inserted);
        self.tree = new_tree;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.break_coalescing = true;
        self.version_id += 1;
        ContentChange {
            range: full,
            range_offset: 0,
            range_length,
            text: inserted,
            inserted_end,
        }
    }

    /// `set_value_units` for a Rust string.
    pub fn set_value(&mut self, text: &str) -> ContentChange {
        self.set_value_units(&units(text))
    }

    /// Stores the selections that follow the most recent edit, so redo can restore them.
    pub fn set_cursor_after(&mut self, selections: &[Selection]) {
        if let Some(entry) = self.undo_stack.last_mut() {
            entry.cursor_after = selections.to_vec();
        }
    }

    /// Ends the current undo group so the next coalescing edit starts a new one.
    pub fn push_stack_element(&mut self) {
        self.break_coalescing = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> Option<HistoryResult> {
        let entry = self.undo_stack.pop()?;
        let mut changes = Vec::with_capacity(entry.inverse.len());
        for inv in entry.inverse.iter().rev() {
            let (range, text) = self.validate_edit(inv.range, &inv.text);
            let (change, _) = self.replace_range(range, &text);
            changes.push(change);
        }
        self.break_coalescing = true;
        self.version_id += 1;
        let selections = entry.cursor_before.clone();
        self.redo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    pub fn redo(&mut self) -> Option<HistoryResult> {
        let entry = self.redo_stack.pop()?;
        let mut changes = Vec::with_capacity(entry.forward.len());
        for edit in &entry.forward {
            let (range, text) = self.validate_edit(edit.range, &edit.text);
            let (change, _) = self.replace_range(range, &text);
            changes.push(change);
        }
        self.break_coalescing = true;
        self.version_id += 1;
        let selections = entry.cursor_after.clone();
        self.undo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    fn record(
        &mut self,
        forward: Vec<Edit>,
        inverse: Vec<Edit>,
        coalesce: bool,
        cursor_before: &[Selection],
    ) {
        let merge = coalesce && !self.break_coalescing && !self.undo_stack.is_empty();
        if merge {
            let last = self.undo_stack.last_mut().expect("checked non-empty");
            last.forward.extend(forward);
            last.inverse.extend(inverse);
        } else {
            self.undo_stack.push(HistoryEntry {
                forward,
                inverse,
                cursor_before: cursor_before.to_vec(),
                cursor_after: cursor_before.to_vec(),
            });
        }
        self.break_coalescing = !coalesce;
    }

    /// Monaco's `TextModel._validateEditOperation`: the range is validated, and when the document is
    /// CRLF, the text ends with a CR and the range ends at the end of its line, that trailing CR is
    /// dropped. Every model edit path (`applyEdits`, `pushEditOperations`, undo and redo) applies it.
    fn validate_edit(&self, range: Range, text: &[u16]) -> (Range, Vec<u16>) {
        let range = self.validate_range(range);
        let mut text = text.to_vec();
        let ends_with_cr = text.last() == Some(&13);
        if self.eol() == Eol::CrLf
            && ends_with_cr
            && range.end.column == self.line_max_column(range.end.line).unwrap()
        {
            text.pop();
        }
        (range, text)
    }

    /// Performs one replacement without recording history, as Monaco's `_doApplyEdits` does for one
    /// operation: delete the old offsets, then insert the text normalised to the document's EOL.
    /// Returns the change and the edit that would undo it.
    fn replace_range(&mut self, range: Range, text: &[u16]) -> (ContentChange, Edit) {
        let range = self.validate_range(range);
        let range_offset = self.offset_at(range.start);
        let range_length = self.offset_at(range.end) - range_offset;
        let old_text = self.value_in_range_units(range);

        let text = normalize_breaks(text, self.tree.eol());
        self.tree.delete(range_offset as i64, range_length as i64);
        if !text.is_empty() {
            self.tree.insert(range_offset as i64, &text, true);
        }
        let inserted_end = end_after(range.start, &text);

        let change = ContentChange {
            range,
            range_offset,
            range_length,
            text,
            inserted_end,
        };
        let inverse = Edit {
            range: Range::new(range.start, inserted_end),
            text: old_text,
        };
        (change, inverse)
    }
}

/// Re-maps selections through a sequence of changes, in the order they were applied.
pub(crate) fn map_through(p: Position, changes: &[ContentChange]) -> Position {
    changes.iter().fold(p, |p, c| {
        crate::position::map_position(p, c.range, c.inserted_end)
    })
}

fn is_high_surrogate(u: u16) -> bool {
    (0xD800..=0xDBFF).contains(&u)
}

fn is_low_surrogate(u: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&u)
}

/// The position where `text` ends when inserted at `start`, given EOL-normalised text.
fn end_after(start: Position, text: &[u16]) -> Position {
    let breaks = text.iter().filter(|&&u| u == b'\n' as u16).count();
    if breaks == 0 {
        return Position::new(start.line, start.column + text.len());
    }
    let last_break = text
        .iter()
        .rposition(|&u| u == b'\n' as u16)
        .expect("breaks > 0");
    Position::new(start.line + breaks, text.len() - last_break)
}

/// Text as Monaco's text buffer builder sees it when it creates a document or replaces one.
/// A text that is a single CR is held back as a pending character and then appended a second time
/// in `PieceTreeTextBufferBuilder._finish` (the buffer chunk is empty, so nothing else takes the CR),
/// which gives two CRs. Other texts are unchanged.
fn builder_input(text: &[u16]) -> std::borrow::Cow<'_, [u16]> {
    if text == [13u16] {
        std::borrow::Cow::Owned(vec![13, 13])
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}
