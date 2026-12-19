//! The text model: line storage, edits, and undo/redo history.
//!
//! Edits are applied bottom-up so that the positions of earlier edits in a
//! batch stay valid. Each applied edit records its inverse at the moment it is
//! applied, which lets undo replay inverses in reverse order without needing
//! to re-map positions.

use std::fmt;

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

    pub fn byte_len(self) -> usize {
        self.as_str().len()
    }
}

/// A replacement of `range` with `text`. `text` may use `\n` or `\r\n`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range,
    pub text: String,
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
    /// Inserted text, using the model's EOL.
    pub text: String,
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
    lines: Vec<String>,
    eol: Eol,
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
        let eol = detect_eol(text);
        let lines = normalize(text).split('\n').map(str::to_owned).collect();
        Self {
            lines,
            eol,
            version_id: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            break_coalescing: true,
        }
    }

    pub fn eol(&self) -> Eol {
        self.eol
    }

    pub fn version_id(&self) -> u64 {
        self.version_id
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Content of a 1-based line, without its terminator.
    pub fn line_content(&self, line: usize) -> Option<&str> {
        if line >= 1 && line <= self.lines.len() {
            Some(&self.lines[line - 1])
        } else {
            None
        }
    }

    /// Largest valid 1-based column on a line (one past its last UTF-16 unit).
    pub fn line_max_column(&self, line: usize) -> Option<usize> {
        self.line_content(line).map(|s| utf16_len(s) + 1)
    }

    pub fn end_position(&self) -> Position {
        let last = self.lines.len();
        Position::new(last, utf16_len(&self.lines[last - 1]) + 1)
    }

    pub fn value(&self) -> String {
        self.lines.join(self.eol.as_str())
    }

    pub fn value_in_range(&self, range: Range) -> String {
        let r = self.validate_range(range);
        if r.start.line == r.end.line {
            let line = &self.lines[r.start.line - 1];
            let s = byte_index(line, r.start.column);
            let e = byte_index(line, r.end.column);
            return line[s..e].to_owned();
        }

        let eol = self.eol.as_str();
        let first = &self.lines[r.start.line - 1];
        let mut out = first[byte_index(first, r.start.column)..].to_owned();
        for n in (r.start.line + 1)..r.end.line {
            out.push_str(eol);
            out.push_str(&self.lines[n - 1]);
        }
        let last = &self.lines[r.end.line - 1];
        out.push_str(eol);
        out.push_str(&last[..byte_index(last, r.end.column)]);
        out
    }

    /// Clamps a position into the document.
    /// Monaco's `TextModel._validatePosition`: a line before the document maps to (1, 1),
    /// a line after it maps to the end of the document, and otherwise the column is clamped
    /// to the line.
    pub fn validate_position(&self, p: Position) -> Position {
        let last = self.lines.len();
        if p.line < 1 {
            return Position::new(1, 1);
        }
        if p.line > last {
            return Position::new(last, utf16_len(&self.lines[last - 1]) + 1);
        }
        let max = utf16_len(&self.lines[p.line - 1]) + 1;
        Position::new(p.line, p.column.clamp(1, max))
    }

    pub fn validate_range(&self, r: Range) -> Range {
        Range::new(
            self.validate_position(r.start),
            self.validate_position(r.end),
        )
    }

    /// UTF-16 offset of a position, counting each line break as the model's EOL.
    pub fn offset_at(&self, p: Position) -> usize {
        let p = self.validate_position(p);
        let eol = self.eol.byte_len();
        let before: usize = self.lines[..p.line - 1]
            .iter()
            .map(|l| utf16_len(l) + eol)
            .sum();
        before + (p.column - 1)
    }

    /// Inverse of `offset_at`. Offsets inside a line break clamp to the end of that line.
    pub fn position_at(&self, offset: usize) -> Position {
        let eol = self.eol.byte_len();
        let mut remaining = offset;
        let last = self.lines.len();
        for (i, line) in self.lines.iter().enumerate() {
            let len = utf16_len(line);
            if remaining <= len {
                return Position::new(i + 1, remaining + 1);
            }
            if i + 1 == last {
                break;
            }
            if remaining < len + eol {
                return Position::new(i + 1, len + 1);
            }
            remaining -= len + eol;
        }
        self.end_position()
    }

    /// Position one code point to the left, crossing line breaks.
    pub fn position_left(&self, p: Position) -> Position {
        let p = self.validate_position(p);
        if p.column > 1 {
            let line = &self.lines[p.line - 1];
            let ch = line[..byte_index(line, p.column)]
                .chars()
                .next_back()
                .expect("column > 1 implies a preceding char");
            Position::new(p.line, p.column - ch.len_utf16())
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
            let line = &self.lines[p.line - 1];
            let ch = line[byte_index(line, p.column)..]
                .chars()
                .next()
                .expect("column < max implies a following char");
            Position::new(p.line, p.column + ch.len_utf16())
        } else if p.line < self.lines.len() {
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

        let mut ordered: Vec<Edit> = edits
            .iter()
            .map(|e| Edit {
                range: self.validate_range(e.range),
                text: e.text.clone(),
            })
            .collect();
        ordered.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(a.range.end.cmp(&b.range.end))
        });
        for pair in ordered.windows(2) {
            if pair[0].range.end > pair[1].range.start {
                return Err(EditError::Overlapping {
                    first: pair[0].range,
                    second: pair[1].range,
                });
            }
        }

        let mut changes = Vec::with_capacity(ordered.len());
        let mut forward = Vec::with_capacity(ordered.len());
        let mut inverse = Vec::with_capacity(ordered.len());
        // Bottom-up so each edit's range is still valid when it is applied.
        for edit in ordered.iter().rev() {
            let (change, inv) = self.replace_range(edit.range, &edit.text);
            forward.push(Edit {
                range: edit.range,
                text: edit.text.clone(),
            });
            inverse.push(inv);
            changes.push(change);
        }

        self.record(forward, inverse, coalesce, cursor_before);
        self.redo_stack.clear();
        self.version_id += 1;
        Ok(changes)
    }

    /// Replaces the whole document. This clears undo and redo history, as
    /// Monaco's `setValue` does.
    pub fn set_value(&mut self, text: &str) -> ContentChange {
        let full = Range::new(Position::new(1, 1), self.end_position());
        let (change, _) = self.replace_range(full, text);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.break_coalescing = true;
        change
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
            let (change, _) = self.replace_range(inv.range, &inv.text);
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
            let (change, _) = self.replace_range(edit.range, &edit.text);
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

    /// Performs one replacement without recording history.
    /// Returns the change and the edit that would undo it.
    fn replace_range(&mut self, range: Range, text: &str) -> (ContentChange, Edit) {
        let range = self.validate_range(range);
        let range_offset = self.offset_at(range.start);
        let range_length = self.offset_at(range.end) - range_offset;
        let old_text = self.value_in_range(range);

        let text = normalize(text);
        let parts: Vec<&str> = text.split('\n').collect();

        let start_line = &self.lines[range.start.line - 1];
        let prefix = start_line[..byte_index(start_line, range.start.column)].to_owned();
        let end_line = &self.lines[range.end.line - 1];
        let suffix = end_line[byte_index(end_line, range.end.column)..].to_owned();

        let mut new_lines: Vec<String> = Vec::with_capacity(parts.len());
        let inserted_end = if parts.len() == 1 {
            new_lines.push(format!("{prefix}{}{suffix}", parts[0]));
            Position::new(
                range.start.line,
                utf16_len(&prefix) + utf16_len(parts[0]) + 1,
            )
        } else {
            let n = parts.len();
            new_lines.push(format!("{prefix}{}", parts[0]));
            for mid in &parts[1..n - 1] {
                new_lines.push((*mid).to_owned());
            }
            new_lines.push(format!("{}{suffix}", parts[n - 1]));
            Position::new(range.start.line + n - 1, utf16_len(parts[n - 1]) + 1)
        };

        let inserted = text.replace('\n', self.eol.as_str());
        self.lines
            .splice((range.start.line - 1)..range.end.line, new_lines);

        let change = ContentChange {
            range,
            range_offset,
            range_length,
            text: inserted,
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

pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Byte index of a 1-based UTF-16 column in `line`, clamped to the line.
/// A column that falls inside a surrogate pair rounds up to the next char.
pub(crate) fn byte_index(line: &str, column: usize) -> usize {
    let target = column.saturating_sub(1);
    let mut units = 0;
    for (i, c) in line.char_indices() {
        if units >= target {
            return i;
        }
        units += c.len_utf16();
    }
    line.len()
}

fn normalize(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

fn detect_eol(text: &str) -> Eol {
    match text.find('\n') {
        Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => Eol::CrLf,
        _ => Eol::Lf,
    }
}
