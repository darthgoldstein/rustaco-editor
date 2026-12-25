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
            EditError::Overlapping { .. } => {
                // Monaco's message.
                write!(f, "Overlapping ranges are not allowed!")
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
pub(crate) struct HistoryEntry {
    pub(crate) changes: Vec<TextChange>,
    before_eol: Eol,
    after_eol: Eol,
    /// The alternative version ids before and after the entry, which undo and redo restore.
    pub(crate) before_version: u64,
    pub(crate) after_version: u64,
    /// `None` when the edit came without cursors, or when they followed the text.
    pub(crate) cursor_before: Option<Vec<Selection>>,
    pub(crate) cursor_after: Option<Vec<Selection>>,
    /// Whether the next edit may join the entry. Monaco closes an element by serialising it.
    open: bool,
}

/// One of the edits that `applyEdits` returns to revert what it did: Monaco's `ReverseSingleEditOperation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseEdit {
    /// The index of the edit it reverts.
    pub index: usize,
    pub range: Range,
    pub text: Vec<u16>,
    pub text_change: TextChange,
}

/// What a batch of edits did.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    pub changes: Vec<ContentChange>,
    pub reverse: Vec<ReverseEdit>,
}

/// Monaco's `IModelContentChangedEvent`, with the `resultingSelection` that it gives the editors of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentEvent {
    pub changes: Vec<ContentChange>,
    /// The `forceMoveMarkers` of each change, or `None` for a change that did not come from an edit.
    pub forces: Vec<Option<bool>>,
    pub eol: Eol,
    pub version_id: u64,
    pub is_undoing: bool,
    pub is_redoing: bool,
    pub is_flush: bool,
    pub is_eol_change: bool,
    pub reasons_change_lengths: Vec<usize>,
    pub resulting_selection: Option<Vec<Selection>>,
    /// The events that were merged into this one. The editors get those, each as it happens. Empty when there was only
    /// one.
    pub parts: Vec<ContentEvent>,
}

impl ContentEvent {
    /// `InternalModelContentChangeEvent.merge`, for the events of one deferred operation.
    fn merge(mut self, other: ContentEvent) -> ContentEvent {
        if self.parts.is_empty() {
            self.parts.push(self.clone());
        }
        self.parts.push(other.clone());
        self.changes.extend(other.changes);
        self.forces.extend(other.forces);
        self.eol = other.eol;
        self.version_id = other.version_id;
        self.is_undoing |= other.is_undoing;
        self.is_redoing |= other.is_redoing;
        self.is_flush |= other.is_flush;
        self.is_eol_change &= other.is_eol_change;
        self.reasons_change_lengths
            .extend(other.reasons_change_lengths);
        self
    }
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
    /// Monaco's `getAlternativeVersionId`: undo and redo give back the id of the text they restore.
    alternative_version_id: u64,
    pub(crate) undo_stack: Vec<HistoryEntry>,
    pub(crate) redo_stack: Vec<HistoryEntry>,
    /// Whether content changes go in the event log, next to the events of the decorations.
    log_content: bool,
    /// Monaco's `_trimAutoWhitespaceLines`: lines that the last edit left whitespace-only, which the next
    /// pushed edit may trim. `None` when there are none.
    trim_auto_whitespace_lines: Option<Vec<usize>>,
    /// For each change of the last applied batch, in the order the changes were applied, whether it forces the
    /// markers at its position to move (`forceMoveMarkers`).
    applied_forces: Vec<bool>,
    /// The content event of the operation that is running.
    pending_event: Option<ContentEvent>,
    /// The model's decorations, moved by every applied change.
    pub(crate) decorations: crate::decorations::Decorations,
    /// The resolved options, as Monaco's `getOptions` reports them.
    pub(crate) options: crate::model_options::ModelOptions,
    /// Monaco's `_attachedEditorCount`: how many editors show the model.
    attached_editor_count: usize,
    disposed: bool,
    /// Monaco's buffer flag behind `mightContainUnusualLineTerminators`:
    /// set when the built or inserted text contains U+2028/U+2029, and
    /// cleared only by `removeUnusualLineTerminators`.
    might_contain_unusual_line_terminators: bool,
    /// The model's language and cached line tokens.
    pub(crate) tokens: crate::model_tokens::ModelTokens,
    /// Which brackets the decorations show.
    pub(crate) brackets: crate::bracket_colors::BracketTree,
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
            alternative_version_id: 1,
            log_content: false,
            trim_auto_whitespace_lines: None,
            applied_forces: Vec::new(),
            pending_event: None,
            decorations: Default::default(),
            attached_editor_count: 0,
            disposed: false,
            might_contain_unusual_line_terminators: text
                .iter()
                .any(|&unit| unit == 0x2028 || unit == 0x2029),
            tokens: Default::default(),
            brackets: Default::default(),
            options: crate::model_options::ModelOptions::resolve(
                options.tab_size,
                options.indent_size,
                options.insert_spaces,
                options.default_eol,
                options.trim_auto_whitespace,
                options.bracket_pair_colorization,
            ),
        };
        model.apply_default_eol(options.default_eol);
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

    /// Monaco's `mightContainUnusualLineTerminators`.
    pub fn might_contain_unusual_line_terminators(&self) -> bool {
        self.might_contain_unusual_line_terminators
    }

    /// The flag reset inside Monaco's `removeUnusualLineTerminators`;
    /// the removal edits themselves go through `push_edit_operations`.
    pub fn reset_unusual_line_terminators_flag(&mut self) {
        self.might_contain_unusual_line_terminators = false;
    }

    /// Monaco's `getAlternativeVersionId()`.
    pub fn alternative_version_id(&self) -> u64 {
        self.alternative_version_id
    }

    /// Restores the version ids of a disposed model that had the same text.
    pub(crate) fn overwrite_version_ids(&mut self, version_id: u64, alternative: u64) {
        self.version_id = version_id;
        self.alternative_version_id = alternative;
    }

    fn increase_version_id(&mut self) {
        self.version_id += 1;
        self.alternative_version_id = self.version_id;
    }

    /// From now on, each content change is a `ContentChanged` event in the model's event log.
    pub fn log_content_events(&mut self) {
        self.log_content = true;
    }

    fn log_content_event(&mut self, event: ContentEvent) {
        if self.log_content && !self.disposed {
            self.decorations
                .emitter
                .events
                .push(crate::decorations::ModelEvent::ContentChanged(event));
        }
    }

    /// Monaco's `isDisposed()`.
    pub fn is_disposed(&self) -> bool {
        self.disposed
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

    /// Monaco's `getBOM()`.
    pub fn bom(&self) -> &[u16] {
        self.tree.bom()
    }

    pub fn line_count(&self) -> usize {
        self.tree.line_count() as usize
    }

    /// Monaco's `getValueLength()`.
    pub fn length(&self) -> usize {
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

    /// The content of a 1-based line in a buffer the caller reuses, for a scan of many lines. Answers whether the
    /// line is in the model; the buffer is cleared when it is not.
    pub(crate) fn line_content_units_into(&self, line: usize, out: &mut Vec<u16>) -> bool {
        if line >= 1 && line <= self.line_count() {
            self.tree.get_line_content_into(line as i64, out);
            true
        } else {
            out.clear();
            false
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
        self.raw_value_in_range(self.validate_range(range), self.eol())
    }

    pub(crate) fn raw_value_in_range(&self, r: Range, eol: Eol) -> Vec<u16> {
        self.tree.get_value_in_range(
            r.start.line as i64,
            r.start.column as i64,
            r.end.line as i64,
            r.end.column as i64,
            eol.as_str(),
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

    /// `offset_at` for a position that may be past the end of its line.
    pub(crate) fn offset_of_kept(&self, p: Position) -> usize {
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
        if !coalesce {
            self.push_stack_element();
        }
        let result = self.apply_in_history(edits, Some(cursor_before), may_reduce);
        self.flush_batch_event(None);
        if !coalesce {
            self.push_stack_element();
        }
        let applied = result?;
        let mut inverse = vec![None; edits.len()];
        for r in &applied.reverse {
            inverse[r.index] = Some(r.range);
        }
        Ok((applied.changes, inverse))
    }

    /// `EditStack.pushEditOperation`, up to the cursors after the edit, which `set_cursor_after` stores. Until then
    /// they are unknown, and redo leaves the cursors to follow the text.
    fn apply_in_history(
        &mut self,
        edits: &[Edit],
        cursor_before: Option<&[Selection]>,
        may_reduce: bool,
    ) -> Result<Applied, EditError> {
        self.open_entry(cursor_before);
        let applied = self.apply_batch(edits, may_reduce, false, false)?;
        // editStack.js orders the recorded changes by old position; the sort is stable.
        let mut text_changes: Vec<TextChange> = applied
            .reverse
            .iter()
            .map(|r| r.text_change.clone())
            .collect();
        text_changes.sort_by_key(|c| c.old_position);
        self.append_to_entry(&text_changes);
        Ok(applied)
    }

    /// Monaco's `applyEdits`: the edits are applied, and the undo history does not hear of them.
    pub fn apply_edits_without_history(&mut self, edits: &[Edit]) -> Result<Applied, EditError> {
        let applied = self.apply_batch(edits, true, false, false)?;
        self.flush_batch_event(None);
        Ok(applied)
    }

    /// Monaco's `pushEditOperations`. The caller stores the cursors after the edit with `set_cursor_after`.
    pub fn push_edit_operations(
        &mut self,
        edits: &[Edit],
        cursor_before: Option<&[Selection]>,
        may_reduce: bool,
    ) -> Result<Applied, EditError> {
        let mut all = edits.to_vec();
        if self.options.trim_auto_whitespace {
            if let Some(lines) = self.trim_auto_whitespace_lines.take() {
                all.extend(self.trim_edits(edits, cursor_before.unwrap_or_default(), &lines));
            }
        }
        let applied = self.apply_in_history(&all, cursor_before, may_reduce);
        self.flush_batch_event(None);
        applied
    }

    /// Monaco's `_doApplyEdits`. Its content event waits for `flush_batch_event`, so that an operation that changes
    /// the text and the line ending has one event.
    fn apply_batch(
        &mut self,
        edits: &[Edit],
        may_reduce: bool,
        is_undoing: bool,
        is_redoing: bool,
    ) -> Result<Applied, EditError> {
        let (ops, touching) = self.prepare_ops(edits)?;
        if !self.might_contain_unusual_line_terminators
            && ops.iter().any(|op| {
                op.text
                    .iter()
                    .any(|&unit| unit == 0x2028 || unit == 0x2029)
            })
        {
            self.might_contain_unusual_line_terminators = true;
        }
        self.decorations.begin_batch();
        let ops = if may_reduce { self.reduce(ops) } else { ops };
        // Monaco's `applyEdits` notes, before the edit, the start line of each auto whitespace insertion.
        // `None` means that line has text on it, so it can never become a trim candidate.
        let record_trim = self.options.trim_auto_whitespace;
        let pending: Vec<(usize, Option<Vec<u16>>)> = ops
            .iter()
            .enumerate()
            .filter(|(_, op)| record_trim && op.auto_whitespace && op.range.is_empty())
            .map(|(i, op)| {
                let old = self
                    .line_content_units(op.range.start.line)
                    .unwrap_or_default();
                (i, first_non_whitespace(&old).is_none().then_some(old))
            })
            .collect();
        let text_changes = self.inverse_changes(&ops);
        let (changes, forces) = self.do_apply(&ops);
        if !changes.is_empty() {
            self.increase_version_id();
            let event = ContentEvent {
                forces: forces.iter().map(|f| Some(*f)).collect(),
                eol: self.eol(),
                version_id: self.version_id,
                is_undoing,
                is_redoing,
                is_flush: false,
                is_eol_change: false,
                reasons_change_lengths: vec![changes.len()],
                resulting_selection: None,
                parts: Vec::new(),
                changes: changes.clone(),
            };
            self.pending_event = Some(event);
        }
        self.applied_forces = forces;
        let final_starts: Vec<(usize, usize)> = text_changes
            .iter()
            .map(|c| (c.new_position, c.new_text.len()))
            .collect();
        self.trim_auto_whitespace_lines = self.auto_whitespace_candidates(&pending, &final_starts);
        let mut reverse: Vec<ReverseEdit> = ops
            .iter()
            .zip(text_changes)
            .map(|(op, change)| ReverseEdit {
                index: op.sort_index,
                range: Range::new(
                    self.position_at(change.new_position),
                    self.position_at(change.new_end()),
                ),
                text: change.old_text.clone(),
                text_change: change,
            })
            .collect();
        // Monaco can only sort the reverse edits by the order of the edits when no two of them touch.
        if !touching {
            reverse.sort_by_key(|r| r.index);
        }
        Ok(Applied { changes, reverse })
    }

    /// `DidChangeContentEmitter.endDeferredEmit(resultingSelection)`.
    fn flush_batch_event(&mut self, resulting_selection: Option<Vec<Selection>>) {
        if let Some(mut event) = self.pending_event.take() {
            // The edits come first. A change of the line ending after them says nothing about the cursors.
            if let Some(edits) = event.parts.first_mut() {
                edits.resulting_selection.clone_from(&resulting_selection);
            } else if event.is_eol_change {
                event.parts = vec![event.clone()];
            }
            event.resulting_selection = resulting_selection;
            self.log_content_event(event);
        }
        self.decorations.flush_batch();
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
        if !coalesce {
            self.push_stack_element();
        }
        let result = self.push_edit_operations(edits, Some(cursor_before), may_reduce);
        if !coalesce {
            self.push_stack_element();
        }
        let applied = result?;
        let mut inverse = vec![None; edits.len()];
        for r in applied.reverse {
            if let Some(slot) = inverse.get_mut(r.index) {
                *slot = Some(r.range);
            }
        }
        Ok((applied.changes, inverse))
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
        final_starts: &[(usize, usize)],
    ) -> Option<Vec<usize>> {
        let mut candidates: Vec<(usize, Vec<u16>)> = Vec::new();
        for (op, old) in pending {
            let (start, len) = final_starts[*op];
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
    fn inverse_changes(&self, ops: &[Op]) -> Vec<TextChange> {
        let mut delta: i64 = 0;
        ops.iter()
            .map(|op| {
                let buffer_text = self.value_in_range_units(op.range);
                let new_position = (op.range_offset as i64 + delta) as usize;
                delta += op.text.len() as i64 - buffer_text.len() as i64;
                TextChange::new(op.range_offset, buffer_text, new_position, op.text.clone())
            })
            .collect()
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
        self.tokens.accept_changes(&changes);
        self.bracket_text_changed(&changes);
        (changes, forces)
    }

    /// Monaco's `TextModel.setEOL`: the buffer's line ending changes and every break is rewritten to it. The
    /// version id moves on and one change covers the whole document, as Monaco's `eolChange` event does. The
    /// undo stack is not touched. `None` when the line ending is already `eol`, which Monaco also reports as
    /// nothing to do.
    pub fn set_eol(&mut self, eol: Eol) -> Option<ContentChange> {
        let change = self.change_eol(eol)?;
        self.flush_batch_event(None);
        Some(change)
    }

    /// `set_eol` within an operation: its event joins the pending one.
    fn change_eol(&mut self, eol: Eol) -> Option<ContentChange> {
        if self.eol() == eol {
            return None;
        }
        let end = self.end_position();
        let range_length = self.offset_at(end);
        // `_onBeforeEOLChange` and `_onAfterEOLChange`: each decoration keeps its lines and columns.
        let kept = self.decoration_positions();
        self.tree.normalize_eol(eol.as_str());
        self.increase_version_id();
        self.restore_decoration_positions(kept);
        let change = ContentChange {
            range: Range::new(Position::new(1, 1), end),
            range_offset: 0,
            range_length,
            text: self.value_units(),
            inserted_end: end,
        };
        self.bracket_text_changed(std::slice::from_ref(&change));
        // Monaco's `setEOL` says neither undo nor redo, and in a merged event the edits say it.
        let event = self.whole_document_event(change.clone(), false);
        self.pending_event = Some(match self.pending_event.take() {
            Some(pending) => pending.merge(event),
            None => event,
        });
        Some(change)
    }

    fn whole_document_event(&self, change: ContentChange, is_flush: bool) -> ContentEvent {
        ContentEvent {
            changes: vec![change],
            forces: vec![None],
            eol: self.eol(),
            version_id: self.version_id,
            is_undoing: false,
            is_redoing: false,
            is_flush,
            is_eol_change: !is_flush,
            reasons_change_lengths: vec![1],
            resulting_selection: None,
            parts: Vec::new(),
        }
    }

    /// Monaco's `pushEOL`: `set_eol` as an undoable operation.
    pub fn push_eol(&mut self, eol: Eol) -> Option<ContentChange> {
        if self.eol() == eol {
            return None;
        }
        self.open_entry(None);
        let change = self.set_eol(eol);
        self.append_to_entry(&[]);
        self.clear_cursor_after();
        change
    }

    /// Replaces the whole document. This clears undo and redo history, as Monaco's `setValue` does.
    /// The text is built into a new piece tree, so the EOL is detected from the new text. A text without line breaks
    /// takes the line ending of the options.
    pub fn set_value_units(&mut self, text: &[u16]) -> ContentChange {
        self.trim_auto_whitespace_lines = None;
        let text = builder_input(text);
        let end = self.end_position();
        let full = Range::new(Position::new(1, 1), end);
        let range_length = self.offset_at(end);
        self.tree = PieceTree::from_text(&text);
        self.might_contain_unusual_line_terminators = text
            .iter()
            .any(|&unit| unit == 0x2028 || unit == 0x2029);
        self.apply_default_eol(self.options.default_eol);
        self.decorations.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.increase_version_id();
        self.reset_tokens();
        let change = ContentChange {
            range: full,
            range_offset: 0,
            range_length,
            text: self.value_units(),
            inserted_end: self.end_position(),
        };
        self.bracket_text_changed(std::slice::from_ref(&change));
        self.log_content_event(self.whole_document_event(change.clone(), true));
        change
    }

    /// The part of `PieceTreeTextBufferFactory._getEOL` for a text without line breaks.
    fn apply_default_eol(&mut self, default_eol: i64) {
        if self.line_count() == 1 {
            let eol = if default_eol == 1 { "\n" } else { "\r\n" };
            if self.tree.eol() != eol {
                self.tree.normalize_eol(eol);
            }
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
    pub fn clear_cursor_after(&mut self) {
        if let Some(entry) = self.undo_stack.last_mut() {
            entry.cursor_after = None;
        }
    }

    /// Monaco's `getLastElement`: the last undo entry, which is hidden while there is something to redo.
    fn last_entry(&mut self) -> Option<&mut HistoryEntry> {
        if !self.redo_stack.is_empty() {
            return None;
        }
        self.undo_stack.last_mut()
    }

    /// Ends the current undo entry, so the next edit starts a new one.
    pub fn push_stack_element(&mut self) {
        if let Some(entry) = self.last_entry() {
            entry.open = false;
        }
    }

    /// Monaco's `popStackElement`: the next edit may join the last undo entry again.
    pub fn pop_stack_element(&mut self) {
        if let Some(entry) = self.last_entry() {
            entry.open = true;
        }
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
        let mut entry = self.undo_stack.pop()?;
        entry.open = false;
        let edits: Vec<Edit> = entry
            .changes
            .iter()
            .map(|c| self.history_edit(c.new_position, c.new_end(), &c.old_text))
            .collect();
        let selections = entry.cursor_before.clone();
        let changes = self.apply_undo_redo(&edits, entry.before_eol, true, selections.clone())?;
        self.alternative_version_id = entry.before_version;
        self.redo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    /// Redo, the counterpart of `undo`: each change becomes an edit from its old range to its new text.
    pub fn redo(&mut self) -> Option<HistoryResult> {
        let mut entry = self.redo_stack.pop()?;
        entry.open = false;
        let edits: Vec<Edit> = entry
            .changes
            .iter()
            .map(|c| self.history_edit(c.old_position, c.old_end(), &c.new_text))
            .collect();
        let selections = entry.cursor_after.clone();
        let changes = self.apply_undo_redo(&edits, entry.after_eol, false, selections.clone())?;
        self.alternative_version_id = entry.after_version;
        self.undo_stack.push(entry);
        Some(HistoryResult {
            changes,
            selections,
        })
    }

    fn history_edit(&self, start: usize, end: usize, text: &[u16]) -> Edit {
        Edit {
            range: Range::new(self.position_at(start), self.position_at(end)),
            text: history_text(text),
            auto_whitespace: false,
            force_move_markers: false,
        }
    }

    /// Monaco's `_applyUndoRedoEdits`: the edits are applied as an ordinary batch, then the EOL is set
    /// to the one the entry records. A change of EOL normalises the whole document and is reported as
    /// one change covering it, in the same event. `None` when the edits do not fit the text.
    fn apply_undo_redo(
        &mut self,
        edits: &[Edit],
        eol: Eol,
        undo: bool,
        selections: Option<Vec<Selection>>,
    ) -> Option<Vec<ContentChange>> {
        let mut changes = match self.apply_batch(edits, true, undo, !undo) {
            Ok(applied) => applied.changes,
            Err(error) => {
                // The text was edited without the history, whose offsets are now wrong. `UndoRedoService._onError` drops
                // it all.
                self.undo_stack.clear();
                self.redo_stack.clear();
                let event = crate::decorations::ModelEvent::Failed(error.to_string());
                self.decorations.emitter.events.push(event);
                return None;
            }
        };
        if let Some(change) = self.change_eol(eol) {
            self.applied_forces.push(false);
            changes.push(change);
        }
        self.flush_batch_event(selections);
        Some(changes)
    }

    /// Monaco's `EditStack._getOrCreateEditStackElement`, which comes before the edit is looked at: a new entry
    /// forgets what could be redone.
    fn open_entry(&mut self, cursor_before: Option<&[Selection]>) {
        if self.last_entry().is_some_and(|entry| entry.open) {
            return;
        }
        let cursors = cursor_before.map(<[Selection]>::to_vec);
        self.redo_stack.clear();
        self.undo_stack.push(HistoryEntry {
            changes: Vec::new(),
            before_eol: self.eol(),
            after_eol: self.eol(),
            before_version: self.alternative_version_id,
            after_version: self.alternative_version_id,
            cursor_before: cursors.clone(),
            cursor_after: cursors,
            open: true,
        });
    }

    /// Monaco's `SingleModelEditStackData.append`, without the cursors.
    fn append_to_entry(&mut self, text_changes: &[TextChange]) {
        let (eol, version) = (self.eol(), self.alternative_version_id);
        let Some(entry) = self.undo_stack.last_mut() else {
            return;
        };
        if !text_changes.is_empty() {
            entry.changes = compress_consecutive_text_changes(&entry.changes, text_changes);
        }
        entry.after_eol = eol;
        entry.after_version = version;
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

pub(crate) fn is_high_surrogate(u: u16) -> bool {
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
