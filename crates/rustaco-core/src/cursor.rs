//! Cursor state and cursor movement, ported from Monaco 0.58.0:
//!
//! - `common/cursorCommon.js` (`SingleCursorState`)
//! - `common/cursor/oneCursor.js` (`_setState` validation)
//! - `common/cursor/cursorCollection.js` (`setStates`, `normalize`, merge rules, `lastAddedCursorIndex`)
//! - `common/cursor/cursorMoveOperations.js` (left, right, up, down, line and buffer moves)
//! - `common/cursor/cursorMoveCommands.js` and `browser/coreCommands.js` (the commands routed to them)
//! - `common/core/cursorColumns.js` (tab-aware visible columns)
//!
//! Columns are 1-based UTF-16 offsets, as in Monaco. Two Monaco behaviours are not yet ported and are
//! excluded by the conformance cases instead: grapheme clusters (`GraphemeIterator` treats a base
//! character and its combining marks as one unit; here each code point is one unit), and word,
//! column-selection and wrapped-line moves. Code points, surrogate pairs, full-width characters and
//! emoji widths are ported exactly.

use std::cmp::Ordering;

use crate::grapheme;
use crate::model::TextModel;
use crate::position::{Position, Range, Selection};
use crate::word::{
    move_word_left, move_word_part_left_op, move_word_part_right_op, move_word_right,
    WordNavigation, WordSegmenter, WordSeparators, USUAL_WORD_SEPARATORS,
};

/// The values of `autoClosingBrackets`, `autoClosingQuotes` and `autoClosingComments`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutoClose {
    Always,
    #[default]
    LanguageDefined,
    BeforeWhitespace,
    Never,
}

/// The values of `autoClosingDelete` and `autoClosingOvertype`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutoCloseEdit {
    Always,
    #[default]
    Auto,
    Never,
}

/// The values of `autoSurround`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutoSurround {
    #[default]
    LanguageDefined,
    Quotes,
    Brackets,
    Never,
}

/// The configuration Monaco reads from editor and model options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorConfig {
    /// Monaco's `autoIndent` (`EditorAutoIndentStrategy`): 0 none, 1 keep, 2 brackets, 3 advanced, 4 full.
    pub auto_indent: u8,
    pub auto_closing_brackets: AutoClose,
    pub auto_closing_comments: AutoClose,
    pub auto_closing_quotes: AutoClose,
    pub auto_closing_delete: AutoCloseEdit,
    pub auto_closing_overtype: AutoCloseEdit,
    pub auto_surround: AutoSurround,
    pub tab_size: usize,
    pub indent_size: usize,
    /// Monaco's `insertSpaces`: indentation is spaces rather than tabs.
    pub insert_spaces: bool,
    pub use_tab_stops: bool,
    pub multi_cursor_merge_overlapping: bool,
    pub multi_cursor_limit: usize,
    /// Monaco's `multiCursorPaste` set to `spread`: a paste whose line count matches the cursor count is split
    /// over the cursors, and a block paste is spread over a single cursor.
    pub multi_cursor_paste_spread: bool,
    /// Monaco's `pageSize`: the line count of a page move. It comes from the layout (see `set_layout`).
    pub page_size: usize,
    /// Monaco's `stickyTabStops`: left and right moves in leading whitespace step over whole tab stops.
    pub sticky_tab_stops: bool,
    /// Monaco's `trimWhitespaceOnDelete`: delete right at a line end also removes the next line's indentation.
    pub trim_whitespace_on_delete: bool,
    /// Monaco's `emptySelectionClipboard`: a caret cuts and copies its line.
    pub empty_selection_clipboard: bool,
    /// Monaco's `wordSeparators`: the characters that split words for word moves.
    pub word_separators: String,
    /// The words of a line by `wordSegmenterLocales`, when that option names locales.
    pub word_segmenter: Option<WordSegmenter>,
}

impl Default for CursorConfig {
    /// Monaco's defaults: `tabSize` 4, `multiCursorMergeOverlapping` true, `multiCursorLimit` 10000.
    fn default() -> Self {
        Self {
            auto_indent: crate::language_config::auto_indent::FULL,
            auto_closing_brackets: AutoClose::default(),
            auto_closing_comments: AutoClose::default(),
            auto_closing_quotes: AutoClose::default(),
            auto_closing_delete: AutoCloseEdit::default(),
            auto_closing_overtype: AutoCloseEdit::default(),
            auto_surround: AutoSurround::default(),
            tab_size: 4,
            indent_size: 4,
            insert_spaces: true,
            use_tab_stops: true,
            multi_cursor_merge_overlapping: true,
            multi_cursor_limit: 10_000,
            multi_cursor_paste_spread: true,
            page_size: 1,
            sticky_tab_stops: false,
            trim_whitespace_on_delete: false,
            empty_selection_clipboard: true,
            word_separators: USUAL_WORD_SEPARATORS.to_string(),
            word_segmenter: None,
        }
    }
}

impl CursorConfig {
    /// Monaco's `CursorConfiguration` page size, from the editor's layout height and line height:
    /// `max(1, floor(height / lineHeight) - 2)`.
    pub fn set_layout(&mut self, height: f64, line_height: f64) {
        self.page_size = (height / line_height).floor().mul_add(1.0, -2.0).max(1.0) as usize;
    }
}

/// Monaco's `SelectionStartKind`. `Word` and `Line` are set by word and line selection, which are
/// ported in later slices; they are carried here so that state round-trips exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionStartKind {
    Simple,
    Word,
    Line,
}

/// Monaco's `SingleCursorState`: the anchor range, the moving position and the leftover visible columns
/// that vertical movement keeps between lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    pub selection_start: Range,
    pub selection_start_kind: SelectionStartKind,
    pub selection_start_leftover: i64,
    pub position: Position,
    pub leftover: i64,
    /// Monaco's `viewState`, kept only when it differs from the model state. A view position that the model
    /// had to validate, such as a column inside a surrogate pair, keeps its raw coordinates here, and the
    /// view-coordinate commands read them. `None` means the view state equals the model state.
    pub view: Option<ViewCoords>,
}

/// The raw view coordinates of a cursor whose model state was validated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewCoords {
    pub selection_start: Range,
    pub selection_start_leftover: i64,
    pub position: Position,
    pub leftover: i64,
}

impl CursorState {
    /// Monaco's `CursorState.fromModelSelection`: a collapsed anchor at the selection anchor. The leftover
    /// columns are reset to zero.
    pub fn from_selection(selection: Selection) -> Self {
        Self {
            selection_start: Range::new(selection.anchor, selection.anchor),
            selection_start_kind: SelectionStartKind::Simple,
            selection_start_leftover: 0,
            position: selection.active,
            leftover: 0,
            view: None,
        }
    }

    /// Monaco's `viewState`: the raw view coordinates when they differ from the model, and the model state
    /// otherwise. The view-coordinate commands run on this state.
    pub(crate) fn view_state(&self) -> CursorState {
        match self.view {
            None => CursorState {
                view: None,
                ..*self
            },
            Some(v) => CursorState {
                selection_start: v.selection_start,
                selection_start_kind: self.selection_start_kind,
                selection_start_leftover: v.selection_start_leftover,
                position: v.position,
                leftover: v.leftover,
                view: None,
            },
        }
    }

    /// The selection, as `SingleCursorState._computeSelection`: the anchor is the start of the selection
    /// start when the position is not after it, and the end otherwise.
    pub fn selection(&self) -> Selection {
        let start = self.selection_start.start;
        let anchor = if self.selection_start.is_empty() || self.position <= start {
            start
        } else {
            self.selection_start.end
        };
        Selection {
            anchor,
            active: self.position,
        }
    }

    /// Monaco's `SingleCursorState.equals` on the model states.
    pub(crate) fn same_model_state(&self, other: &Self) -> bool {
        Self {
            view: None,
            ..*self
        } == Self {
            view: None,
            ..*other
        }
    }

    pub fn has_selection(&self) -> bool {
        !self.selection().is_empty() || !self.selection_start.is_empty()
    }

    /// Monaco's `SingleCursorState.move`. In selection mode only the position moves, and the anchor and its
    /// kind are kept. Otherwise the cursor collapses to the new position and `leftover` is recorded as the
    /// anchor's leftover too.
    pub fn move_to(
        &self,
        in_selection_mode: bool,
        line: usize,
        column: usize,
        leftover: i64,
    ) -> Self {
        let p = Position::new(line, column);
        if in_selection_mode {
            Self {
                selection_start: self.selection_start,
                selection_start_kind: self.selection_start_kind,
                selection_start_leftover: self.selection_start_leftover,
                position: p,
                leftover,
                view: None,
            }
        } else {
            Self {
                selection_start: Range::new(p, p),
                selection_start_kind: SelectionStartKind::Simple,
                selection_start_leftover: leftover,
                position: p,
                leftover,
                view: None,
            }
        }
    }

    /// A collapsed caret with no leftover columns, at `position`.
    pub fn caret(position: Position) -> Self {
        Self {
            selection_start: Range::new(position, position),
            selection_start_kind: SelectionStartKind::Simple,
            selection_start_leftover: 0,
            position,
            leftover: 0,
            view: None,
        }
    }
}

/// Monaco's `CursorState.fromViewState`: the model state is the view state validated against the model. The
/// raw view coordinates are kept only when validation changed them, since they then differ from the model.
pub(crate) fn from_view_state(model: &TextModel, v: CursorState) -> CursorState {
    let v = CursorState { view: None, ..v };
    let m = validate_state(model, v);
    if m.selection_start == v.selection_start && m.position == v.position {
        return m;
    }
    CursorState {
        view: Some(ViewCoords {
            selection_start: v.selection_start,
            selection_start_leftover: v.selection_start_leftover,
            position: v.position,
            leftover: v.leftover,
        }),
        ..m
    }
}

/// Monaco's `Cursor._setState` validation against the model: the anchor range and the position are
/// validated, and a leftover value survives only when its position did not change.
pub fn validate_state(model: &TextModel, s: CursorState) -> CursorState {
    let selection_start = model.validate_range(s.selection_start);
    let selection_start_leftover = if s.selection_start == selection_start {
        s.selection_start_leftover
    } else {
        0
    };
    let position = model.validate_position(s.position);
    let leftover = if s.position == position {
        s.leftover
    } else {
        0
    };
    CursorState {
        selection_start,
        selection_start_kind: s.selection_start_kind,
        selection_start_leftover,
        position,
        leftover,
        view: s.view,
    }
}

/// The cursors of one editor. Index 0 is the primary cursor. `last_added` is Monaco's
/// `lastAddedCursorIndex`, which decides which side wins a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursors {
    states: Vec<CursorState>,
    last_added: usize,
}

impl Default for Cursors {
    fn default() -> Self {
        Self {
            states: vec![CursorState::caret(Position::new(1, 1))],
            last_added: 0,
        }
    }
}

impl Cursors {
    pub fn states(&self) -> &[CursorState] {
        &self.states
    }

    pub fn primary(&self) -> CursorState {
        self.states[0]
    }

    /// Monaco's `getSelections`: one selection per cursor, in cursor order.
    pub fn selections(&self) -> Vec<Selection> {
        self.states.iter().map(CursorState::selection).collect()
    }

    /// Monaco's `Cursor.setStates`: truncates to `multi_cursor_limit`, sets every cursor, then normalizes.
    /// `states` must not be empty, as Monaco's callers always pass at least the primary cursor.
    pub fn set_states(&mut self, model: &TextModel, config: &CursorConfig, states: &[CursorState]) {
        let states = &states[..states.len().min(config.multi_cursor_limit.max(1))];
        self.states[0] = validate_state(model, states[0]);
        self.set_secondary_states(model, &states[1..]);
        self.normalize(model, config);
    }

    /// Monaco's `_setSecondaryStates`: creates or removes cursors to match, then sets each of them.
    fn set_secondary_states(&mut self, model: &TextModel, secondary: &[CursorState]) {
        let current = self.states.len() - 1;
        let wanted = secondary.len();
        if current < wanted {
            for _ in 0..wanted - current {
                self.states.push(CursorState::caret(Position::new(1, 1)));
                self.last_added = self.states.len() - 1;
            }
        } else if current > wanted {
            for _ in 0..current - wanted {
                self.remove_secondary(self.states.len() - 2);
            }
        }
        for (i, s) in secondary.iter().enumerate() {
            self.states[i + 1] = validate_state(model, *s);
        }
    }

    /// Monaco's `_removeSecondaryCursor(removeIndex)`: removes the cursor after `remove_index`.
    fn remove_secondary(&mut self, remove_index: usize) {
        if self.last_added > remove_index {
            self.last_added -= 1;
        }
        self.states.remove(remove_index + 1);
    }

    /// Monaco's `CursorCollection.normalize`. Cursors are sorted by selection start (ties by end). Adjacent
    /// cursors whose selections overlap merge, and touching cursors merge when either one is collapsed.
    /// The winner keeps its place. If the loser was the last added cursor, the merged selection takes the
    /// loser's direction and the winner becomes the last added cursor.
    pub fn normalize(&mut self, model: &TextModel, config: &CursorConfig) {
        if self.states.len() == 1 {
            return;
        }
        // (index in `self.states`, selection). Monaco sorts a copy and keeps the real indices.
        let mut sorted: Vec<(usize, Selection)> = self
            .states
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.selection()))
            .collect();
        sorted.sort_by(|a, b| compare_ranges_using_starts(a.1.range(), b.1.range()));

        let mut k = 0;
        while k + 1 < sorted.len() {
            if !config.multi_cursor_merge_overlapping {
                k += 1;
                continue;
            }
            let (current_index, current) = sorted[k];
            let (next_index, next) = sorted[k + 1];
            let (current_range, next_range) = (current.range(), next.range());
            let should_merge = if next_range.is_empty() || current_range.is_empty() {
                next_range.start <= current_range.end
            } else {
                next_range.start < current_range.end
            };
            if !should_merge {
                k += 1;
                continue;
            }

            let (winner_s, looser_s) = if current_index < next_index {
                (k, k + 1)
            } else {
                (k + 1, k)
            };
            let looser_index = sorted[looser_s].0;
            let winner_index = sorted[winner_s].0;
            let looser_selection = sorted[looser_s].1;
            let winner_selection = sorted[winner_s].1;

            if looser_selection != winner_selection {
                let resulting = Range::new(
                    min_position(
                        looser_selection.range().start,
                        winner_selection.range().start,
                    ),
                    max_position(looser_selection.range().end, winner_selection.range().end),
                );
                let looser_ltr = looser_selection.anchor == looser_selection.range().start;
                let winner_ltr = winner_selection.anchor == winner_selection.range().start;
                // The last added cursor gives its direction to the merged selection.
                let resulting_ltr = if looser_index == self.last_added {
                    self.last_added = winner_index;
                    looser_ltr
                } else {
                    winner_ltr
                };
                let resulting_selection = if resulting_ltr {
                    Selection {
                        anchor: resulting.start,
                        active: resulting.end,
                    }
                } else {
                    Selection {
                        anchor: resulting.end,
                        active: resulting.start,
                    }
                };
                sorted[winner_s].1 = resulting_selection;
                self.states[winner_index] =
                    validate_state(model, CursorState::from_selection(resulting_selection));
            }

            for entry in sorted.iter_mut() {
                if entry.0 > looser_index {
                    entry.0 -= 1;
                }
            }
            sorted.remove(looser_s);
            self.remove_secondary(looser_index - 1);
            // Monaco decrements and re-checks the same pair, which is the same as not advancing.
        }
    }
}

/// Monaco's `Range.compareRangesUsingStarts`: by start, then by end.
fn compare_ranges_using_starts(a: Range, b: Range) -> Ordering {
    (a.start.line, a.start.column, a.end.line, a.end.column).cmp(&(
        b.start.line,
        b.start.column,
        b.end.line,
        b.end.column,
    ))
}

fn min_position(a: Position, b: Position) -> Position {
    if a <= b {
        a
    } else {
        b
    }
}

fn max_position(a: Position, b: Position) -> Position {
    if a >= b {
        a
    } else {
        b
    }
}

// ---------------------------------------------------------------------------------------------------
// Visible columns (`core/cursorColumns.js`)
// ---------------------------------------------------------------------------------------------------

/// `isFullWidthCharacter` from `base/common/strings.js`.
fn is_full_width_character(c: u32) -> bool {
    (0x2E80..=0xD7AF).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFF01..=0xFF5E).contains(&c)
        || (0xFFE0..=0xFFE6).contains(&c)
}

/// `isEmojiImprecise` from `base/common/strings.js`.
pub(crate) fn is_emoji_imprecise(x: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&x)
        || x == 8986
        || x == 8987
        || x == 9200
        || x == 9203
        || (9728..=10175).contains(&x)
        || x == 11088
        || x == 11093
        || (127744..=128591).contains(&x)
        || (128640..=128764).contains(&x)
        || (128992..=129008).contains(&x)
        || (129280..=129535).contains(&x)
        || (129648..=129782).contains(&x)
}

/// `getNextCodePoint(str, len, offset)`: a surrogate pair inside `len` becomes one code point.
fn code_point_at(text: &[u16], len: usize, offset: usize) -> u32 {
    let c = text[offset] as u32;
    if (0xD800..=0xDBFF).contains(&c) && offset + 1 < len {
        let d = text[offset + 1] as u32;
        if (0xDC00..=0xDFFF).contains(&d) {
            return ((c - 0xD800) << 10) + (d - 0xDC00) + 0x10000;
        }
    }
    c
}

/// `CursorColumns._nextVisibleColumn`.
fn next_visible_column(cp: u32, visible: i64, tab_size: usize) -> i64 {
    if cp == 9 {
        return next_render_tab_stop(visible, tab_size);
    }
    if is_full_width_character(cp) || is_emoji_imprecise(cp) {
        return visible + 2;
    }
    visible + 1
}

/// `CursorColumns.nextRenderTabStop` on a 0-based visible column.
pub(crate) fn next_render_tab_stop(visible: i64, tab_size: usize) -> i64 {
    let t = tab_size as i64;
    visible + t - visible % t
}

/// `CursorColumns.visibleColumnFromColumn`. The width of each grapheme cluster is that of its first code
/// point, so a combining mark adds nothing.
pub fn visible_column_from_column(line: &[u16], column: usize, tab_size: usize) -> i64 {
    let text_len = (column.saturating_sub(1)).min(line.len());
    let text = &line[..text_len];
    let mut result = 0;
    let mut offset = 0;
    while offset < text_len {
        let cp = code_point_at(text, text_len, offset);
        offset += grapheme::next_grapheme_length(text, offset);
        result = next_visible_column(cp, result, tab_size);
    }
    result
}

/// `CursorColumns.columnFromVisibleColumn`, stepping by grapheme cluster.
pub fn column_from_visible_column(line: &[u16], visible: i64, tab_size: usize) -> usize {
    if visible <= 0 {
        return 1;
    }
    let len = line.len();
    let mut before_visible = 0;
    let mut before_column = 1;
    let mut offset = 0;
    while offset < len {
        let cp = code_point_at(line, len, offset);
        offset += grapheme::next_grapheme_length(line, offset);
        let after_visible = next_visible_column(cp, before_visible, tab_size);
        let after_column = offset + 1;
        if after_visible >= visible {
            let before_delta = visible - before_visible;
            let after_delta = after_visible - visible;
            return if after_delta < before_delta {
                after_column
            } else {
                before_column
            };
        }
        before_visible = after_visible;
        before_column = after_column;
    }
    len + 1
}

// ---------------------------------------------------------------------------------------------------
// Movement (`cursorMoveOperations.js`)
// ---------------------------------------------------------------------------------------------------

/// Monaco's `CursorPosition`: a target position with its leftover visible columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CursorPosition {
    line: usize,
    column: usize,
    leftover: i64,
}

pub(crate) fn line_units(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

pub(crate) fn max_column(model: &TextModel, line: usize) -> usize {
    model.line_max_column(line).unwrap_or(1)
}

/// `getLineFirstNonWhitespaceColumn`: 0 when the line holds only spaces and tabs.
pub(crate) fn first_non_whitespace_column(model: &TextModel, line: usize) -> usize {
    let content = line_units(model, line);
    match content.iter().position(|&u| u != 32 && u != 9) {
        Some(i) => i + 1,
        None => 0,
    }
}

/// `getLineLastNonWhitespaceColumn`: the column just after the last space-or-tab-free unit, or 0 when
/// the line holds only spaces and tabs (`lastNonWhitespaceIndex` in Monaco's `strings.ts`).
pub(crate) fn last_non_whitespace_column(model: &TextModel, line: usize) -> usize {
    let content = line_units(model, line);
    match content.iter().rposition(|&u| u != 32 && u != 9) {
        Some(i) => i + 2,
        None => 0,
    }
}

/// `MoveOperations.leftPosition`. `normalizePosition` is the identity for a text model.
pub(crate) fn left_position(model: &TextModel, p: Position) -> Position {
    if p.column > 1 {
        let content = line_units(model, p.line);
        let step = grapheme::prev_grapheme_length(&content, p.column - 1);
        Position::new(p.line, p.column - step)
    } else if p.line > 1 {
        let previous = p.line - 1;
        Position::new(previous, max_column(model, previous))
    } else {
        p
    }
}

/// `MoveOperations.rightPosition`.
pub(crate) fn right_position(model: &TextModel, line: usize, column: usize) -> Position {
    if column < max_column(model, line) {
        let content = line_units(model, line);
        Position::new(
            line,
            column + grapheme::next_grapheme_length(&content, column - 1),
        )
    } else if line < model.line_count() {
        Position::new(line + 1, 1)
    } else {
        Position::new(line, column)
    }
}

/// `AtomicTabMoveOperations.whitespaceVisibleColumn`. For a position inside leading whitespace, returns the
/// last tab stop at or before it (its 0-based position and visible column) and the visible column of the
/// position. `None` when the position is past non-whitespace, which Monaco reports as `-1`.
fn whitespace_visible_column(
    content: &[u16],
    position: usize,
    tab: usize,
) -> Option<(i64, i64, i64)> {
    let t = tab as i64;
    let mut visible: i64 = 0;
    let mut prev_pos: i64 = -1;
    let mut prev_visible: i64 = -1;
    for (i, &unit) in content.iter().enumerate() {
        if i == position {
            return Some((prev_pos, prev_visible, visible));
        }
        if visible % t == 0 {
            prev_pos = i as i64;
            prev_visible = visible;
        }
        match unit {
            32 => visible += 1,
            9 => visible = next_render_tab_stop(visible, tab),
            _ => return None,
        }
    }
    if position == content.len() {
        Some((prev_pos, prev_visible, visible))
    } else {
        None
    }
}

/// `AtomicTabMoveOperations.atomicPosition` for `Direction.Left` and `Direction.Right` (the nearest
/// direction is the mouse path and is ported with the mouse). Positions are 0-based, as in Monaco.
fn atomic_position(content: &[u16], position: usize, tab: usize, left: bool) -> Option<usize> {
    let t = tab as i64;
    let (prev_pos, prev_visible, visible) = whitespace_visible_column(content, position, tab)?;
    if left {
        if prev_pos == -1 {
            return None;
        }
        // Keep scanning right so that a partial indentation moves only one character, as in Monaco.
        let mut current = prev_visible;
        for &unit in &content[prev_pos as usize..] {
            if current == prev_visible + t {
                return Some(prev_pos as usize);
            }
            match unit {
                32 => current += 1,
                9 => current = next_render_tab_stop(current, tab),
                _ => return None,
            }
        }
        if current == prev_visible + t {
            Some(prev_pos as usize)
        } else {
            None
        }
    } else {
        let target = next_render_tab_stop(visible, tab);
        let mut current = visible;
        for (offset, &unit) in content[position..].iter().enumerate() {
            if current == target {
                return Some(position + offset);
            }
            match unit {
                32 => current += 1,
                9 => current = next_render_tab_stop(current, tab),
                _ => return None,
            }
        }
        if current == target {
            Some(content.len())
        } else {
            None
        }
    }
}

/// `MoveOperations.leftPositionAtomicSoftTabs`: inside the indentation, a move left goes to the previous
/// tab stop when the whitespace allows it, and otherwise is `leftPosition`.
pub(crate) fn left_position_atomic_soft_tabs(
    model: &TextModel,
    p: Position,
    tab: usize,
) -> Position {
    let indent_column = leading_whitespace(model, p.line) + 1;
    if p.column <= indent_column {
        let content = line_units(model, p.line);
        if let Some(new) = atomic_position(&content, p.column - 1, tab, true) {
            return Position::new(p.line, new + 1);
        }
    }
    left_position(model, p)
}

/// `MoveOperations.rightPositionAtomicSoftTabs`, the mirror of [`left_position_atomic_soft_tabs`].
pub(crate) fn right_position_atomic_soft_tabs(
    model: &TextModel,
    line: usize,
    column: usize,
    tab: usize,
) -> Position {
    let indent_column = leading_whitespace(model, line) + 1;
    if column < indent_column {
        let content = line_units(model, line);
        if let Some(new) = atomic_position(&content, column - 1, tab, false) {
            return Position::new(line, new + 1);
        }
    }
    right_position(model, line, column)
}

/// The number of leading spaces and tabs in a line, Monaco's `indentOfLine`.
fn leading_whitespace(model: &TextModel, line: usize) -> usize {
    line_units(model, line)
        .iter()
        .take_while(|&&u| u == 32 || u == 9)
        .count()
}

/// `clipPositionColumn`: a column clipped to the line's min and max columns.
fn clip_column(model: &TextModel, line: usize, column: i64) -> usize {
    column.clamp(1, max_column(model, line) as i64) as usize
}

/// `MoveOperations.moveLeft` with `no_of_columns`. Without a selection to collapse, the column moves left
/// by `n - 1`, is clipped to the line, and then takes one step left.
pub(crate) fn move_left(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    no_of_columns: i64,
) -> CursorState {
    let (line, column) = if s.has_selection() && !in_selection_mode {
        let start = s.selection().range().start;
        (start.line, start.column)
    } else {
        let line = s.position.line;
        let shifted = clip_column(model, line, s.position.column as i64 - (no_of_columns - 1));
        let p = if config.sticky_tab_stops {
            left_position_atomic_soft_tabs(model, Position::new(line, shifted), config.tab_size)
        } else {
            left_position(model, Position::new(line, shifted))
        };
        (p.line, p.column)
    };
    s.move_to(in_selection_mode, line, column, 0)
}

/// `MoveOperations.moveRight` with `no_of_columns`, the mirror of [`move_left`].
pub(crate) fn move_right(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    no_of_columns: i64,
) -> CursorState {
    let (line, column) = if s.has_selection() && !in_selection_mode {
        let end = s.selection().range().end;
        (end.line, end.column)
    } else {
        let line = s.position.line;
        let shifted = clip_column(model, line, s.position.column as i64 + (no_of_columns - 1));
        let p = if config.sticky_tab_stops {
            right_position_atomic_soft_tabs(model, line, shifted, config.tab_size)
        } else {
            right_position(model, line, shifted)
        };
        (p.line, p.column)
    };
    s.move_to(in_selection_mode, line, column, 0)
}

/// `MoveOperations.vertical`. `new_line` may be outside the document; the target is then clamped to the
/// first or last line, and `allow_move_on_edge_line` decides whether the column moves to that line's edge.
fn vertical(
    config: &CursorConfig,
    model: &TextModel,
    line: usize,
    column: usize,
    leftover: i64,
    new_line: i64,
    allow_move_on_edge_line: bool,
) -> CursorPosition {
    let tab = config.tab_size;
    let current_visible =
        visible_column_from_column(&line_units(model, line), column, tab) + leftover;
    let line_count = model.line_count();
    let was_on_first = line == 1 && column == 1;
    let was_on_last = line == line_count && column == max_column(model, line);
    let was_at_edge = if new_line < line as i64 {
        was_on_first
    } else {
        was_on_last
    };

    let (target_line, target_column) = if new_line < 1 {
        let l = 1;
        let c = if allow_move_on_edge_line {
            1
        } else {
            max_column(model, l).min(column)
        };
        (l, c)
    } else if new_line > line_count as i64 {
        let l = line_count;
        let c = if allow_move_on_edge_line {
            max_column(model, l)
        } else {
            max_column(model, l).min(column)
        };
        (l, c)
    } else {
        let l = new_line as usize;
        let c = column_from_visible_column(&line_units(model, l), current_visible, tab);
        (l, c)
    };

    let leftover = if was_at_edge {
        0
    } else {
        current_visible
            - visible_column_from_column(&line_units(model, target_line), target_column, tab)
    };
    CursorPosition {
        line: target_line,
        column: target_column,
        leftover,
    }
}

fn down(
    config: &CursorConfig,
    model: &TextModel,
    line: usize,
    column: usize,
    leftover: i64,
    count: i64,
    allow_move_on_last_line: bool,
) -> CursorPosition {
    vertical(
        config,
        model,
        line,
        column,
        leftover,
        line as i64 + count,
        allow_move_on_last_line,
    )
}

fn up(
    config: &CursorConfig,
    model: &TextModel,
    line: usize,
    column: usize,
    leftover: i64,
    count: i64,
    allow_move_on_first_line: bool,
) -> CursorPosition {
    vertical(
        config,
        model,
        line,
        column,
        leftover,
        line as i64 - count,
        allow_move_on_first_line,
    )
}

/// `MoveOperations.moveDown`. Starts from the selection end when a selection exists and the move is not in
/// selection mode. It retries up to ten lines further down when the target does not leave the start line.
pub(crate) fn move_down(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    lines_count: i64,
) -> CursorState {
    let (line, column) = if s.has_selection() && !in_selection_mode {
        let end = s.selection().range().end;
        (end.line, end.column)
    } else {
        (s.position.line, s.position.column)
    };
    let line_count = model.line_count();
    let mut i = 0usize;
    let mut r;
    loop {
        r = down(
            config,
            model,
            line + i,
            column,
            s.leftover,
            lines_count,
            true,
        );
        if r.line > line {
            break;
        }
        let keep_going = i < 10;
        i += 1;
        if !(keep_going && line + i < line_count) {
            break;
        }
    }
    s.move_to(in_selection_mode, r.line, r.column, r.leftover)
}

/// `MoveOperations.moveUp`. Starts from the selection start when a selection exists and the move is not in
/// selection mode.
pub(crate) fn move_up(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    lines_count: i64,
) -> CursorState {
    let (line, column) = if s.has_selection() && !in_selection_mode {
        let start = s.selection().range().start;
        (start.line, start.column)
    } else {
        (s.position.line, s.position.column)
    };
    let r = up(config, model, line, column, s.leftover, lines_count, true);
    s.move_to(in_selection_mode, r.line, r.column, r.leftover)
}

/// A move down by view lines (`_moveDownByViewLines`): hidden lines are
/// skipped, so the model-line delta is whatever the folded target gives.
pub(crate) fn move_down_view(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    lines_count: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    if hidden.is_empty() {
        return move_down(config, model, s, in_selection_mode, lines_count);
    }
    let start = if s.has_selection() && !in_selection_mode {
        s.selection().range().end.line
    } else {
        s.position.line
    };
    let target = crate::folding::target_folded_down(start, lines_count, hidden, model.line_count());
    if target == start {
        // The last view line: the column goes to its end.
        return s.move_to(in_selection_mode, start, max_column(model, start), 0);
    }
    move_down(config, model, s, in_selection_mode, (target - start) as i64)
}

/// A move up by view lines, the mirror of [`move_down_view`].
pub(crate) fn move_up_view(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    lines_count: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    if hidden.is_empty() {
        return move_up(config, model, s, in_selection_mode, lines_count);
    }
    let start = if s.has_selection() && !in_selection_mode {
        s.selection().range().start.line
    } else {
        s.position.line
    };
    let target = crate::folding::target_folded_up(start, lines_count, hidden);
    if target == start {
        return s.move_to(in_selection_mode, start, 1, 0);
    }
    move_up(config, model, s, in_selection_mode, (start - target) as i64)
}

/// A move left by view columns: stepping off the start of a line lands at
/// the end of the previous visible line.
pub(crate) fn move_left_view(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    no_of_columns: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    let moved = move_left(config, model, s, in_selection_mode, no_of_columns);
    if hidden.is_empty() || (s.has_selection() && !in_selection_mode) {
        return moved;
    }
    if let Some(&(start, _)) = hidden
        .iter()
        .find(|&&(hs, he)| hs <= moved.position.line && moved.position.line <= he)
    {
        let line = start - 1;
        return moved.move_to(in_selection_mode, line, max_column(model, line), 0);
    }
    moved
}

/// A move right by view columns, the mirror of [`move_left_view`].
pub(crate) fn move_right_view(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
    no_of_columns: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    let moved = move_right(config, model, s, in_selection_mode, no_of_columns);
    if hidden.is_empty() || (s.has_selection() && !in_selection_mode) {
        return moved;
    }
    if let Some(&(_, end)) = hidden
        .iter()
        .find(|&&(hs, he)| hs <= moved.position.line && moved.position.line <= he)
    {
        if end < model.line_count() {
            return moved.move_to(in_selection_mode, end + 1, 1, 0);
        }
        // The fold reaches the end of the document: stay at the end of the
        // collapsed line.
        let line = s.position.line;
        return moved.move_to(in_selection_mode, line, max_column(model, line), 0);
    }
    moved
}

/// `MoveOperations.moveToBeginningOfLine`: toggles between the first column and the first non-whitespace
/// column.
/// Runs a view-coordinate move on the cursor's view state, then validates the result into the model.
pub(crate) fn in_view(
    model: &TextModel,
    s: CursorState,
    movement: impl FnOnce(CursorState) -> CursorState,
) -> CursorState {
    from_view_state(model, movement(s.view_state()))
}

/// `CursorMoveCommands._moveToLineStart`. A cursor inside a wrapped line, or away from the first
/// non-blank column of its view line, moves by view coordinates; otherwise it moves by model coordinates.
fn move_to_line_start(model: &TextModel, s: CursorState, in_selection_mode: bool) -> CursorState {
    let v = s.view_state();
    let is_first_line_of_wrapped_line = v.position.column == s.position.column;
    let first_non_blank = first_non_whitespace_column(model, v.position.line);
    let is_beginning_of_view_line = v.position.column == first_non_blank;
    if !is_first_line_of_wrapped_line && !is_beginning_of_view_line {
        from_view_state(
            model,
            move_to_beginning_of_line(model, v, in_selection_mode),
        )
    } else {
        move_to_beginning_of_line(model, s, in_selection_mode)
    }
}

/// `CursorMoveCommands._moveToLineEnd`, the mirror of [`move_to_line_start`] for the end of the line.
fn move_to_line_end(model: &TextModel, s: CursorState, in_selection_mode: bool) -> CursorState {
    let v = s.view_state();
    let view_max = max_column(model, v.position.line) as i64;
    let is_end_of_view_line = v.position.column as i64 == view_max;
    let model_max = max_column(model, s.position.line) as i64;
    let is_end_line_of_wrapped_line =
        view_max - v.position.column as i64 == model_max - s.position.column as i64;
    if is_end_of_view_line || is_end_line_of_wrapped_line {
        move_to_end_of_line(model, s, in_selection_mode)
    } else {
        from_view_state(model, move_to_end_of_line(model, v, in_selection_mode))
    }
}

fn move_to_beginning_of_line(
    model: &TextModel,
    s: CursorState,
    in_selection_mode: bool,
) -> CursorState {
    let line = s.position.line;
    let min_column = 1;
    let first_non_blank = match first_non_whitespace_column(model, line) {
        0 => min_column,
        c => c,
    };
    let column = if s.position.column == first_non_blank {
        min_column
    } else {
        first_non_blank
    };
    s.move_to(in_selection_mode, line, column, 0)
}

/// `MoveOperations.moveToEndOfLine` without sticky columns.
fn move_to_end_of_line(model: &TextModel, s: CursorState, in_selection_mode: bool) -> CursorState {
    let line = s.position.line;
    s.move_to(in_selection_mode, line, max_column(model, line), 0)
}

/// `MoveOperations.translateDown` / `translateUp`: the collapsed copy of a cursor one line away, used by
/// "add cursor above/below".
fn translate_vertically(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    direction_down: bool,
    hidden: &[(usize, usize)],
) -> CursorState {
    let selection = s.selection();
    let step = |line: usize, column: usize, leftover: i64| {
        // `translateDown` / `translateUp` run on the view model, so the
        // copy lands on the next visible line.
        let target = if direction_down {
            crate::folding::target_folded_down(line, 1, hidden, model.line_count())
        } else {
            crate::folding::target_folded_up(line, 1, hidden)
        };
        let delta = target as i64 - line as i64;
        if delta == 0 {
            // At the first or last view line the copy stays where it is.
            return CursorPosition {
                line,
                column,
                leftover,
            };
        }
        if direction_down {
            down(config, model, line, column, leftover, delta, false)
        } else {
            up(config, model, line, column, leftover, -delta, false)
        }
    };
    let selection_start = step(
        selection.anchor.line,
        selection.anchor.column,
        s.selection_start_leftover,
    );
    let position = step(selection.active.line, selection.active.column, s.leftover);
    let p = Position::new(selection_start.line, selection_start.column);
    CursorState {
        selection_start: Range::new(p, p),
        selection_start_kind: SelectionStartKind::Simple,
        selection_start_leftover: selection_start.leftover,
        position: Position::new(position.line, position.column),
        leftover: position.leftover,
        view: None,
    }
}

// ---------------------------------------------------------------------------------------------------
// Commands (`cursorMoveCommands.js`, `coreCommands.js`)
// ---------------------------------------------------------------------------------------------------

/// The cursor commands ported so far. Each maps to the Monaco command named in its comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `cursorLeft` / `cursorLeftSelect`
    Left,
    /// `cursorRight` / `cursorRightSelect`
    Right,
    /// `cursorUp` / `cursorUpSelect`
    Up,
    /// `cursorDown` / `cursorDownSelect`
    Down,
    /// `cursorHome` / `cursorHomeSelect`: smart home
    Home,
    /// `cursorLineStart` / `cursorLineStartSelect`
    LineStart,
    /// `cursorEnd` / `cursorEndSelect`
    End,
    /// `cursorLineEnd` / `cursorLineEndSelect`
    LineEnd,
    /// `cursorTop` / `cursorTopSelect`
    Top,
    /// `cursorBottom` / `cursorBottomSelect`
    Bottom,
    /// `editor.action.selectAll`
    SelectAll,
    /// `cancelSelection`
    CancelSelection,
    /// `removeSecondaryCursors`
    RemoveSecondaryCursors,
    /// `editor.action.insertCursorAbove`
    AddCursorAbove,
    /// `editor.action.insertCursorBelow`
    AddCursorBelow,
    /// `cursorWordStartLeft`, `cursorWordEndLeft`, `cursorWordLeft`, `cursorWordAccessibilityLeft`, and
    /// their `...Select` forms. The navigation type is the one Monaco passes for each id.
    WordLeft(WordNavigation),
    /// `cursorWordStartRight`, `cursorWordEndRight`, `cursorWordRight`, `cursorWordAccessibilityRight`.
    WordRight(WordNavigation),
    /// `cursorPageUp` and `cursorPageUpSelect`: a move up by `CursorConfig::page_size` lines.
    PageUp,
    /// `cursorPageDown` and `cursorPageDownSelect`: a move down by `CursorConfig::page_size` lines.
    PageDown,
    /// `cursorWordPartLeft` and `...Select`
    WordPartLeft,
    /// `cursorWordPartRight` and `...Select`
    WordPartRight,
}

/// `MoveWordCommand.runEditorCommand`: moves the position of every selection. `has_multicursor` is true when
/// there is more than one selection, as in Monaco. In selection mode the anchor stays, and otherwise the
/// result is a caret. The result is set with `CursorState.fromModelSelection`, so leftover columns reset.
fn run_word_command(
    cursors: &Cursors,
    select: bool,
    mv: impl Fn(Position, bool) -> Position,
) -> Vec<CursorState> {
    let selections = cursors.selections();
    let has_multicursor = selections.len() > 1;
    selections
        .iter()
        .map(|sel| {
            let out = mv(sel.active, has_multicursor);
            let next = if select {
                Selection {
                    anchor: sel.anchor,
                    active: out,
                }
            } else {
                Selection::caret(out)
            };
            CursorState::from_selection(next)
        })
        .collect()
}

/// Runs a command on every cursor and returns the new states, which the caller passes to
/// `Cursors::set_states`. `select` is the `...Select` form of a move; commands without one ignore it.
pub fn run_command(
    model: &TextModel,
    config: &CursorConfig,
    cursors: &Cursors,
    command: Command,
    select: bool,
    hidden: &[(usize, usize)],
) -> Vec<CursorState> {
    let states = cursors.states();
    // Monaco's `wordSeparators` option, read once per command.
    let segmented = |separators: &str| {
        WordSeparators::new(separators).with_segmenter(config.word_segmenter.clone())
    };
    let seps = segmented(&config.word_separators);
    let default_seps = segmented(USUAL_WORD_SEPARATORS);
    match command {
        Command::Left => states
            .iter()
            .map(|s| in_view(model, *s, |v| move_left_view(config, model, v, select, 1, hidden)))
            .collect(),
        Command::Right => states
            .iter()
            .map(|s| in_view(model, *s, |v| move_right_view(config, model, v, select, 1, hidden)))
            .collect(),
        Command::Up => states
            .iter()
            .map(|s| in_view(model, *s, |v| move_up_view(config, model, v, select, 1, hidden)))
            .collect(),
        Command::Down => states
            .iter()
            .map(|s| in_view(model, *s, |v| move_down_view(config, model, v, select, 1, hidden)))
            .collect(),
        Command::PageUp => states
            .iter()
            .map(|s| {
                in_view(model, *s, |v| {
                    move_up_view(config, model, v, select, config.page_size as i64, hidden)
                })
            })
            .collect(),
        Command::PageDown => states
            .iter()
            .map(|s| {
                in_view(model, *s, |v| {
                    move_down_view(config, model, v, select, config.page_size as i64, hidden)
                })
            })
            .collect(),
        Command::Home => states
            .iter()
            .map(|s| move_to_line_start(model, *s, select))
            .collect(),
        Command::LineStart => states
            .iter()
            .map(|s| s.move_to(select, s.position.line, 1, 0))
            .collect(),
        Command::End => states
            .iter()
            .map(|s| move_to_line_end(model, *s, select))
            .collect(),
        Command::LineEnd => states
            .iter()
            .map(|s| {
                let line = s.position.line;
                s.move_to(select, line, max_column(model, line), 0)
            })
            .collect(),
        Command::Top => states.iter().map(|s| s.move_to(select, 1, 1, 0)).collect(),
        Command::Bottom => {
            let last = model.line_count();
            states
                .iter()
                .map(|s| s.move_to(select, last, max_column(model, last), 0))
                .collect()
        }
        Command::SelectAll => {
            let last = model.line_count();
            vec![CursorState {
                selection_start: Range::new(Position::new(1, 1), Position::new(1, 1)),
                selection_start_kind: SelectionStartKind::Simple,
                selection_start_leftover: 0,
                position: Position::new(last, max_column(model, last)),
                leftover: 0,
                view: None,
            }]
        }
        Command::CancelSelection => {
            let primary = states[0];
            let cancelled = if primary.has_selection() {
                CursorState::caret(primary.position)
            } else {
                primary
            };
            vec![cancelled]
        }
        Command::RemoveSecondaryCursors => vec![states[0]],
        // The accessibility variants ignore the `wordSeparators` option: Monaco's `CursorWordAccessibilityLeft`
        // and `Right` pass `EditorOptions.wordSeparators.defaultValue`.
        Command::WordLeft(nav) => run_word_command(cursors, select, |p, multi| {
            let sep = if nav == WordNavigation::WordAccessibility {
                &default_seps
            } else {
                &seps
            };
            move_word_left(sep, model, p, nav, multi)
        }),
        Command::WordRight(nav) => run_word_command(cursors, select, |p, _| {
            let sep = if nav == WordNavigation::WordAccessibility {
                &default_seps
            } else {
                &seps
            };
            move_word_right(sep, model, p, nav)
        }),
        Command::WordPartLeft => run_word_command(cursors, select, |p, multi| {
            move_word_part_left_op(&seps, model, p, multi)
        }),
        Command::WordPartRight => run_word_command(cursors, select, |p, _| {
            move_word_part_right_op(&seps, model, p)
        }),
        Command::AddCursorAbove | Command::AddCursorBelow => {
            let down = command == Command::AddCursorBelow;
            let mut out = Vec::with_capacity(states.len() * 2);
            for s in states {
                out.push(*s);
                out.push(translate_vertically(config, model, *s, down, hidden));
            }
            out
        }
    }
}
