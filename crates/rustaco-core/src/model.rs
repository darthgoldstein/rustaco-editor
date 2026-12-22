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
use crate::text_change::{compress_consecutive_text_changes, TextChange};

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
    /// Monaco's `insertsAutoWhitespace`. An insertion flagged this way can leave whitespace behind on the
    /// line the cursor leaves, and the model may trim that whitespace with the next edit near the cursor.
    pub auto_whitespace: bool,
    /// Monaco's `forceMoveMarkers`: decorations that sit exactly at the edit's start move with the edit.
    pub force_move_markers: bool,
}

impl Edit {
    pub fn new(range: Range, text: &str) -> Self {
        Self {
            range,
            text: units(text),
            auto_whitespace: false,
            force_move_markers: false,
        }
    }

    /// Marks the edit as inserting auto whitespace, as Monaco's `ReplaceCommand` does for Enter.
    pub fn with_auto_whitespace(mut self) -> Self {
        self.auto_whitespace = true;
        self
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
    /// The language configuration or its tokens could not be read.
    Language(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::Overlapping { first, second } => {
                write!(f, "edits overlap: {:?} and {:?}", first, second)
            }
            EditError::ReadOnly => write!(f, "editor is read-only"),
            EditError::Language(message) => write!(f, "language configuration: {message}"),
        }
    }
}

impl std::error::Error for EditError {}

/// One undo entry, shaped like Monaco's `SingleModelEditStackElement`: text changes in offset form,
/// the EOL before and after, and the cursor states.
#[derive(Debug, Clone)]
struct HistoryEntry {
    changes: Vec<TextChange>,
    before_eol: Eol,
    after_eol: Eol,
    cursor_before: Vec<Selection>,
    /// `None` when the cursors followed the text.
    cursor_after: Option<Vec<Selection>>,
}

/// Result of an undo or redo: the content changes made and the selections to restore.
#[derive(Debug, Clone)]
pub struct HistoryResult {
    pub changes: Vec<ContentChange>,
    /// `None` when the cursors follow the text.
    pub selections: Option<Vec<Selection>>,
}

#[derive(Debug, Clone)]
pub struct TextModel {
    tree: PieceTree,
    version_id: u64,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    /// When true, the next coalescing edit starts a new undo entry.
    break_coalescing: bool,
    /// Monaco's `_trimAutoWhitespaceLines`: lines that the last edit left whitespace-only, which the next
    /// pushed edit may trim. `None` when there are none.
    trim_auto_whitespace_lines: Option<Vec<usize>>,
    /// For each change of the last applied batch, in the order the changes were applied, whether it forces the
    /// markers at its position to move (`forceMoveMarkers`).
    applied_forces: Vec<bool>,
    /// The model's decorations, moved by every applied change.
    pub(crate) decorations: crate::decorations::Decorations,
    /// The resolved options, as Monaco's `getOptions` reports them.
    pub(crate) options: crate::model_options::ModelOptions,
    /// Monaco's `_attachedEditorCount`: how many editors show the model.
    attached_editor_count: usize,
    disposed: bool,
    /// The model's language and cached line tokens.
    pub(crate) tokens: crate::model_tokens::ModelTokens,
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
        Self::with_creation_options(text, crate::model_options::CreationOptions::default())
    }

    /// Monaco's `TextModel` constructor: the options are resolved from the text when `detect_indentation`.
    pub fn with_creation_options(
        text: &[u16],
        options: crate::model_options::CreationOptions,
    ) -> Self {
        let mut model = Self {
            tree: PieceTree::from_text(&builder_input(text)),
            version_id: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            break_coalescing: true,
            trim_auto_whitespace_lines: None,
            applied_forces: Vec::new(),
            decorations: Default::default(),
            attached_editor_count: 0,
            disposed: false,
            tokens: Default::default(),
            options: crate::model_options::ModelOptions::resolve(
                options.tab_size,
                options.indent_size,
                options.insert_spaces,
                options.default_eol,
                options.trim_auto_whitespace,
                options.bracket_pair_colorization,
            ),
        };
        model.options = model.resolve_creation_options(options);
        model
            .tokens
            .set_initial_size(model.length(), model.line_count());
        model
    }

    /// Monaco's `onBeforeAttached`: the first editor to attach fires `AttachedChanged(true)`.
    pub fn on_before_attached(&mut self) {
        self.attached_editor_count += 1;
        if self.attached_editor_count == 1 {
            self.decorations
                .emitter
                .events
                .push(crate::decorations::ModelEvent::AttachedChanged(true));
        }
    }

    /// Monaco's `onBeforeDetached`: the last editor to detach fires `AttachedChanged(false)`.
    pub fn on_before_detached(&mut self) {
        self.attached_editor_count -= 1;
        if self.attached_editor_count == 0 {
            self.decorations
                .emitter
                .events
                .push(crate::decorations::ModelEvent::AttachedChanged(false));
        }
    }

    /// Monaco's `isAttachedToEditor()`.
    pub fn is_attached_to_editor(&self) -> bool {
        self.attached_editor_count > 0
    }

    /// Monaco's `model.dispose()`: `WillDispose` fires first. Disposing twice fires once.
    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.decorations
            .emitter
            .events
            .push(crate::decorations::ModelEvent::WillDispose);
    }

    pub fn eol(&self) -> Eol {
        Eol::from_tree(self.tree.eol())
    }

    pub fn version_id(&self) -> u64 {
        self.version_id
    }

    /// The `forceMoveMarkers` flag of each change of the last applied batch.
    pub(crate) fn applied_forces(&self) -> &[bool] {
        &self.applied_forces
    }

    /// Monaco's `TextModel.findMatchesLineByLine`: the piece tree's own walk over the raw buffer.
    pub(crate) fn find_matches_line_by_line(
        &self,
        range: Range,
        data: &crate::text_search::SearchData,
        capture: bool,
        limit: usize,
    ) -> Vec<crate::text_search::FindMatch> {
        self.tree.find_matches_line_by_line(
            range.start.line as i64,
            range.start.column as i64,
            range.end.line as i64,
            range.end.column as i64,
            data,
            capture,
            limit,
        )
    }

    /// Monaco's `TextModel.createSnapshot(preserveBOM)`, read to the end in chunks.
    pub fn snapshot_chunks(&self, preserve_bom: bool) -> Vec<Vec<u16>> {
        let bom: Vec<u16> = if preserve_bom {
            self.tree.bom().to_vec()
        } else {
            Vec::new()
        };
        let mut snapshot = self.tree.create_snapshot(&bom);
        let mut chunks = Vec::new();
        while let Some(chunk) = snapshot.read(&self.tree) {
            chunks.push(chunk);
        }
        chunks
    }

    /// Monaco's piece tree `getNearestChunk(offset)`, for offsets in the text.
    pub fn nearest_chunk(&self, offset: usize) -> Option<Vec<u16>> {
        self.tree.nearest_chunk(offset as i64)
    }

    pub fn line_count(&self) -> usize {
        self.tree.line_count() as usize
    }

    /// Monaco's `getValueLength()`.
    pub(crate) fn length(&self) -> usize {
        self.tree.length() as usize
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

    /// Applies a batch of edits as one operation, as Monaco's `EditStack.pushEditOperation` does:
    /// `applyEdits` computes the inverse text changes against the document before the edit, the edit is
    /// applied bottom-up, and the text changes are recorded in the current undo entry.
    pub fn apply_edits(
        &mut self,
        edits: &[Edit],
        coalesce: bool,
        cursor_before: &[Selection],
    ) -> Result<Vec<ContentChange>, EditError> {
        self.apply_edits_with_ends(edits, coalesce, cursor_before, true)
            .map(|(changes, _)| changes)
    }

    /// `apply_edits`, and also the range of each edit's inserted text in the document after the batch: the range of
    /// Monaco's inverse edit, which the commands place their cursors by. Entry `i` belongs to `edits[i]`. When a
    /// batch of 1,000 or more edits is merged by `reduce`, the merged edit carries the identity of the first edit
    /// in the document, and the other entries are `None`.
    ///
    /// A batch that changes nothing still makes an undo entry, but the version stays. So does a batch that is refused
    /// because its ranges overlap: Monaco opens the undo entry before it looks at the edits.
    pub fn apply_edits_with_ends(
        &mut self,
        edits: &[Edit],
        coalesce: bool,
        cursor_before: &[Selection],
        may_reduce: bool,
    ) -> Result<(Vec<ContentChange>, Vec<Option<Range>>), EditError> {
        let mut inverse = vec![None; edits.len()];
        let before_eol = self.eol();
        let (ops, touching) = match self.prepare_ops(edits) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record(Vec::new(), before_eol, coalesce, cursor_before);
                self.redo_stack.clear();
                return Err(error);
            }
        };
        let ops = if may_reduce { self.reduce(ops) } else { ops };
        // Monaco's `applyEdits` notes, before the edit, the start line of each auto whitespace insertion.
        // `None` means that line has text on it, so it can never become a trim candidate.
        let pending: Vec<(usize, Option<Vec<u16>>)> = ops
            .iter()
            .enumerate()
            .filter(|(_, op)| op.auto_whitespace && op.range.is_empty())
            .map(|(i, op)| {
                let old = self
                    .line_content_units(op.range.start.line)
                    .unwrap_or_default();
                (i, first_non_whitespace(&old).is_none().then_some(old))
            })
            .collect();
        let mut text_changes = self.inverse_changes(&ops, touching);
        // Final offsets, as `inverse_changes` computes them: each operation starts where it ends up
        // after the operations below it have changed the length of the text.
        let mut final_starts = Vec::with_capacity(ops.len());
        let mut delta: i64 = 0;
        for op in &ops {
            let buffer_len = self.value_in_range_units(op.range).len() as i64;
            final_starts.push((
                op.sort_index,
                (op.range_offset as i64 + delta) as usize,
                op.text.len(),
            ));
            delta += op.text.len() as i64 - buffer_len;
        }
        // editStack.js orders the recorded changes by old position; the sort is stable.
        text_changes.sort_by_key(|c| c.old_position);
        let (changes, forces) = self.do_apply(&ops);
        self.applied_forces = forces;
        self.record(text_changes, before_eol, coalesce, cursor_before);
        self.redo_stack.clear();
        if !changes.is_empty() {
            self.version_id += 1;
        }
        self.trim_auto_whitespace_lines = self.auto_whitespace_candidates(&pending, &final_starts);
        for (index, start, len) in final_starts {
            inverse[index] = Some(Range::new(
                self.position_at(start),
                self.position_at(start + len),
            ));
        }
        Ok((changes, inverse))
    }

    /// `apply_edits_with_ends` for an edit that is pushed as an undoable operation, as Monaco's
    /// `pushEditOperations` does. When the previous edit left whitespace-only lines and these edits do not
    /// touch them, the whitespace is trimmed in the same operation, after the given edits.
    pub fn push_edits_with_ends(
        &mut self,
        edits: &[Edit],
        coalesce: bool,
        cursor_before: &[Selection],
        may_reduce: bool,
    ) -> Result<(Vec<ContentChange>, Vec<Option<Range>>), EditError> {
        let mut all = edits.to_vec();
        if let Some(lines) = self.trim_auto_whitespace_lines.take() {
            all.extend(self.trim_edits(edits, cursor_before, &lines));
        }
        self.apply_edits_with_ends(&all, coalesce, cursor_before, may_reduce)
    }

    /// Monaco's `_pushEditOperations` trim step. A line is trimmed only when every edit that touches it is an
    /// insertion of a new line just after it, or just before it. The edits must also be near every cursor.
    fn trim_edits(
        &self,
        edits: &[Edit],
        cursor_before: &[Selection],
        lines: &[usize],
    ) -> Vec<Edit> {
        let incoming: Vec<Range> = edits.iter().map(|e| self.validate_range(e.range)).collect();
        let near = cursor_before.iter().all(|sel| {
            let s = sel.range();
            incoming
                .iter()
                .any(|r| !(r.start.line > s.end.line) && !(s.start.line > r.end.line))
        });
        if !near {
            return Vec::new();
        }
        let newline = u16::from(b'\n');
        let mut trims = Vec::new();
        for &line in lines {
            let Some(max_column) = self.line_max_column(line) else {
                continue;
            };
            let allowed = edits.iter().zip(&incoming).all(|(edit, r)| {
                if line < r.start.line || line > r.end.line {
                    return true;
                }
                if line == r.start.line
                    && r.start.column == max_column
                    && r.is_empty()
                    && edit.text.first() == Some(&newline)
                {
                    return true;
                }
                line == r.start.line
                    && r.start.column == 1
                    && r.is_empty()
                    && edit.text.last() == Some(&newline)
            });
            if allowed {
                trims.push(Edit::new(
                    Range::new(Position::new(line, 1), Position::new(line, max_column)),
                    "",
                ));
            }
        }
        trims
    }

    /// Monaco's trim candidates, from `applyEdits`, taken after the edit. `pending` holds, for each auto
    /// whitespace insertion, its operation index and the start line before the edit. Every line that the
    /// inserted text spans is a candidate. The start line is a candidate only when it had no text before.
    /// A candidate is kept when it is still whitespace-only and has changed.
    fn auto_whitespace_candidates(
        &self,
        pending: &[(usize, Option<Vec<u16>>)],
        final_starts: &[(usize, usize, usize)],
    ) -> Option<Vec<usize>> {
        let mut candidates: Vec<(usize, Vec<u16>)> = Vec::new();
        for (op, old) in pending {
            let (_, start, len) = final_starts[*op];
            let first = self.position_at(start).line;
            let last = self.position_at(start + len).line;
            for line in first..=last {
                if line != first {
                    candidates.push((line, Vec::new()));
                } else if let Some(old) = old {
                    candidates.push((line, old.clone()));
                }
            }
        }
        if candidates.is_empty() {
            return None;
        }
        // Monaco sorts the candidates descending by line; a stable sort keeps the first of each line.
        candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
        let mut lines = Vec::new();
        for (i, (line, prev)) in candidates.iter().enumerate() {
            if i > 0 && candidates[i - 1].0 == *line {
                continue;
            }
            let content = self.line_content_units(*line).unwrap_or_default();
            if content.is_empty() || content == *prev || first_non_whitespace(&content).is_some() {
                continue;
            }
            lines.push(*line);
        }
        Some(lines)
    }

    /// Monaco's `PieceTreeTextBuffer.applyEdits` preparation: each range is validated, the text is
    /// normalised to the buffer EOL, and the operations are sorted ascending. Overlapping ranges are
    /// rejected. Returns the operations and whether any two touch.
    fn prepare_ops(&self, edits: &[Edit]) -> Result<(Vec<Op>, bool), EditError> {
        let mut ops: Vec<Op> = edits
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let (range, text) = self.validate_edit(e.range, &e.text);
                let text = normalize_breaks(&text, self.tree.eol());
                let range_offset = self.offset_at(range.start);
                let range_length = self.offset_at(range.end) - range_offset;
                Op {
                    range,
                    text,
                    sort_index: i,
                    range_offset,
                    range_length,
                    auto_whitespace: e.auto_whitespace,
                    force_move_markers: e.force_move_markers,
                }
            })
            .collect();
        ops.sort_by(|a, b| {
            a.range
                .end
                .cmp(&b.range.end)
                .then(a.range.start.cmp(&b.range.start))
                .then(a.sort_index.cmp(&b.sort_index))
        });
        let mut touching = false;
        for pair in ops.windows(2) {
            if pair[1].range.start < pair[0].range.end {
                return Err(EditError::Overlapping {
                    first: pair[0].range,
                    second: pair[1].range,
                });
            }
            if pair[1].range.start == pair[0].range.end {
                touching = true;
            }
        }
        Ok((ops, touching))
    }

    /// Monaco's `_reduceOperations`: from 1,000 operations on, they collapse into one edit that spans
    /// the whole range and carries the text between them.
    fn reduce(&self, ops: Vec<Op>) -> Vec<Op> {
        if ops.len() < 1000 {
            return ops;
        }
        let first = ops[0].range;
        let last = ops[ops.len() - 1].range;
        let entire = Range::new(first.start, last.end);
        let mut text = Vec::new();
        let mut last_end = first.start;
        for op in &ops {
            text.extend(self.value_in_range_units(Range::new(last_end, op.range.start)));
            if !op.text.is_empty() {
                text.extend_from_slice(&op.text);
            }
            last_end = op.range.end;
        }
        let range_offset = self.offset_at(entire.start);
        let range_length = self.offset_at(entire.end) - range_offset;
        // Monaco's `_reduceOperations` builds a plain operation, so the merged edit is not auto whitespace.
        // Its `forceMoveMarkers` is set when any merged operation has it.
        let force_move_markers = ops.iter().any(|op| op.force_move_markers);
        vec![Op {
            range: entire,
            text,
            sort_index: ops[0].sort_index,
            range_offset,
            range_length,
            auto_whitespace: false,
            force_move_markers,
        }]
    }

    /// Monaco's `applyEdits` inverse computation, taken before any operation is applied. Each change
    /// records the old text, and the new position is shifted by the net length of earlier operations.
    fn inverse_changes(&self, ops: &[Op], touching: bool) -> Vec<TextChange> {
        let mut delta: i64 = 0;
        let mut out: Vec<(usize, TextChange)> = Vec::with_capacity(ops.len());
        for op in ops {
            let buffer_text = self.value_in_range_units(op.range);
            let reverse_offset = (op.range_offset as i64 + delta) as usize;
            delta += op.text.len() as i64 - buffer_text.len() as i64;
            out.push((
                op.sort_index,
                TextChange::new(
                    op.range_offset,
                    buffer_text,
                    reverse_offset,
                    op.text.clone(),
                ),
            ));
        }
        if !touching {
            out.sort_by_key(|(i, _)| *i);
        }
        out.into_iter().map(|(_, c)| c).collect()
    }

    /// Monaco's `_doApplyEdits`: operations are applied from the bottom up, and each one that does
    /// anything yields a content change. Empty operations are skipped.
    fn do_apply(&mut self, ops: &[Op]) -> (Vec<ContentChange>, Vec<bool>) {
        let mut order: Vec<&Op> = ops.iter().collect();
        order.sort_by(|a, b| {
            b.range
                .end
                .cmp(&a.range.end)
                .then(b.range.start.cmp(&a.range.start))
                .then(b.sort_index.cmp(&a.sort_index))
        });
        let mut changes = Vec::with_capacity(order.len());
        let mut forces = Vec::with_capacity(order.len());
        // Monaco's `applyEdits` defers decoration events across the whole batch.
        self.decorations.begin_deferred();
        for op in order {
            if op.range.start == op.range.end && op.text.is_empty() {
                continue;
            }
            self.tree
                .delete(op.range_offset as i64, op.range_length as i64);
            if !op.text.is_empty() {
                self.tree.insert(op.range_offset as i64, &op.text, true);
            }
            self.decorations.accept_replace(
                op.range_offset,
                op.range_length,
                op.text.len(),
                op.force_move_markers,
            );
            self.decorations.fire();
            changes.push(ContentChange {
                range: op.range,
                range_offset: op.range_offset,
                range_length: op.range_length,
                text: op.text.clone(),
                inserted_end: end_after(op.range.start, &op.text),
            });
            forces.push(op.force_move_markers);
        }
        self.decorations.end_deferred();
        self.tokens.accept_changes(&changes);
        (changes, forces)
    }

    /// Replaces the whole document. This clears undo and redo history, as Monaco's `setValue` does.
    /// The text is built into a new piece tree, so the EOL is detected from the new text.
    /// Monaco's `TextModel.setEOL`: the buffer's line ending changes and every break is rewritten to it. The
    /// version id moves on and one change covers the whole document, as Monaco's `eolChange` event does. The
    /// undo stack is not touched. `None` when the line ending is already `eol`, which Monaco also reports as
    /// nothing to do.
    pub fn set_eol(&mut self, eol: Eol) -> Option<ContentChange> {
        if self.eol() == eol {
            return None;
        }
        let end = self.end_position();
        let range_length = self.offset_at(end);
        self.tree.normalize_eol(eol.as_str());
        self.version_id += 1;
        Some(ContentChange {
            range: Range::new(Position::new(1, 1), end),
            range_offset: 0,
            range_length,
            text: self.value_units(),
            inserted_end: end,
        })
    }

    pub fn set_value_units(&mut self, text: &[u16]) -> ContentChange {
        self.trim_auto_whitespace_lines = None;
        let text = builder_input(text);
        let end = self.end_position();
        let full = Range::new(Position::new(1, 1), end);
        let range_length = self.offset_at(end);
        let new_tree = PieceTree::from_text(&text);
        let inserted = normalize_breaks(&text, new_tree.eol());
        let inserted_end = end_after(Position::new(1, 1), &inserted);
        self.tree = new_tree;
        self.decorations.clear();
        self.tokens.flush();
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
            entry.cursor_after = Some(selections.to_vec());
        }
    }

    /// Records that the most recent edit left the cursors to follow the text, as Monaco does with a null cursor
    /// state: redo then moves the cursors with the text too.
    pub(crate) fn clear_cursor_after(&mut self) {
        if let Some(entry) = self.undo_stack.last_mut() {
            entry.cursor_after = None;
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

    /// Undo, as Monaco's `SingleModelEditStackElement.undo`: each recorded change becomes an edit from
    /// its new range back to its old text. All ranges are read before any edit is applied.
    pub fn undo(&mut self) -> Option<HistoryResult> {
        let entry = self.undo_stack.pop()?;
        let edits: Vec<Edit> = entry
            .changes
            .iter()
            .map(|c| Edit {
                range: Range::new(
                    self.position_at(c.new_position),
                    self.position_at(c.new_end()),
                ),
                text: history_text(&c.old_text),
                auto_whitespace: false,
                force_move_markers: false,
            })
            .collect();
        let changes = self.apply_undo_redo(&edits, entry.before_eol);
        self.break_coalescing = true;
        let selections = Some(entry.cursor_before.clone());
        self.redo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    /// Redo, the counterpart of `undo`: each change becomes an edit from its old range to its new text.
    pub fn redo(&mut self) -> Option<HistoryResult> {
        let entry = self.redo_stack.pop()?;
        let edits: Vec<Edit> = entry
            .changes
            .iter()
            .map(|c| Edit {
                range: Range::new(
                    self.position_at(c.old_position),
                    self.position_at(c.old_end()),
                ),
                text: history_text(&c.new_text),
                auto_whitespace: false,
                force_move_markers: false,
            })
            .collect();
        let changes = self.apply_undo_redo(&edits, entry.after_eol);
        self.break_coalescing = true;
        let selections = entry.cursor_after.clone();
        self.undo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    /// Monaco's `_applyUndoRedoEdits`: the edits are applied as an ordinary batch, then the EOL is set
    /// to the one the entry records. A change of EOL normalises the whole document and is reported as
    /// one change covering it.
    fn apply_undo_redo(&mut self, edits: &[Edit], eol: Eol) -> Vec<ContentChange> {
        // Monaco's `_doApplyEdits` takes the candidates of this batch, which has none.
        self.trim_auto_whitespace_lines = None;
        // Edits built from a valid history cannot overlap, so the preparation cannot fail here.
        let (ops, _) = self
            .prepare_ops(edits)
            .expect("history edits do not overlap");
        let ops = self.reduce(ops);
        let (mut changes, forces) = self.do_apply(&ops);
        self.applied_forces = forces;
        if !changes.is_empty() {
            self.version_id += 1;
        }
        if self.eol() != eol {
            self.version_id += 1;
            let end = self.end_position();
            let old_length = self.offset_at(end);
            self.tree.normalize_eol(eol.as_str());
            self.applied_forces.push(false);
            changes.push(ContentChange {
                range: Range::new(Position::new(1, 1), end),
                range_offset: 0,
                range_length: old_length,
                text: self.value_units(),
                inserted_end: end,
            });
        }
        changes
    }

    /// Monaco's `EditStack._getOrCreateEditStackElement` and `SingleModelEditStackData.append`. The
    /// changes join the last entry when it may be appended to, and otherwise start a new entry.
    fn record(
        &mut self,
        text_changes: Vec<TextChange>,
        before_eol: Eol,
        coalesce: bool,
        cursor_before: &[Selection],
    ) {
        let merge = coalesce && !self.break_coalescing && !self.undo_stack.is_empty();
        let after_eol = self.eol();
        if merge {
            let last = self.undo_stack.last_mut().expect("checked non-empty");
            if !text_changes.is_empty() {
                last.changes = compress_consecutive_text_changes(&last.changes, &text_changes);
            }
            last.after_eol = after_eol;
        } else {
            self.undo_stack.push(HistoryEntry {
                changes: text_changes,
                before_eol,
                after_eol,
                cursor_before: cursor_before.to_vec(),
                cursor_after: Some(cursor_before.to_vec()),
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
}

/// One operation of a batch, prepared against the document before the batch is applied.
#[derive(Debug, Clone)]
struct Op {
    range: Range,
    /// Text normalised to the buffer EOL.
    text: Vec<u16>,
    sort_index: usize,
    range_offset: usize,
    range_length: usize,
    auto_whitespace: bool,
    force_move_markers: bool,
}

/// The text an undo or redo applies. Monaco stores each undo entry serialised as UTF-16 and reads it back
/// with `decodeUTF16LE`, which uses a `TextDecoder`, so every unpaired surrogate becomes U+FFFD. Only a
/// text that starts with a BOM code unit (U+FEFF or U+FFFE) takes Monaco's exact decoding path. The
/// stored changes are not affected: each undo and redo decodes from the same serialised form.
fn history_text(units: &[u16]) -> Vec<u16> {
    match units.first() {
        Some(&0xFEFF) | Some(&0xFFFE) => units.to_vec(),
        _ => String::from_utf16_lossy(units).encode_utf16().collect(),
    }
}

/// Index of the first unit that is not a space or a tab, as Monaco's `firstNonWhitespaceIndex`. Other JavaScript
/// whitespace, such as a no-break space, counts as text.
pub(crate) fn first_non_whitespace(units: &[u16]) -> Option<usize> {
    units.iter().position(|&u| u != 0x20 && u != 0x09)
}

/// JavaScript's `\s`: the white space and line terminator code points that `String.prototype.trim` removes.
pub(crate) fn is_js_whitespace(u: u16) -> bool {
    matches!(
        u,
        0x0009..=0x000D
            | 0x0020
            | 0x00A0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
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
