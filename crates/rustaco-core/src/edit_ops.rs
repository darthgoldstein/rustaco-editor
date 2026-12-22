//! Typing and deleting, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorTypeOperations.js` and `cursorTypeEditOperations.js`: the path a typed character
//!   takes when no interceptor applies (`SimpleCharacterTypeOperation`, `TypeWithoutInterceptorsOperation`).
//! - `common/cursor/cursorDeleteOperations.js` (`getDeleteLeftRange`, `getDeleteRightRange`,
//!   `getPositionAfterDeleteLeft`), with `base/common/strings.js` for emoji components.
//! - `common/cursor/cursor.js` (`CommandExecutor`): loser cursors when edits overlap, and the cursor
//!   states computed from each command's inverse edit.
//!
//! `typing.rs` holds the interceptors that Monaco asks before a character is typed this way.

use crate::cursor::{
    column_from_visible_column, first_non_whitespace_column, is_emoji_imprecise, right_position,
    right_position_atomic_soft_tabs, visible_column_from_column, CursorConfig,
};
use crate::model::{Edit, TextModel};
use crate::position::{Position, Range, Selection};
use crate::tracking::Stickiness;

/// Monaco's `EditOperationType`: the kind of the last cursor operation. It decides where undo stops go,
/// so consecutive keystrokes of one kind share an undo step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OpType {
    #[default]
    Other,
    DeletingLeft,
    DeletingRight,
    TypingOther,
    TypingFirstSpace,
    TypingConsecutiveSpace,
}

impl OpType {
    fn is_typing(self) -> bool {
        matches!(
            self,
            OpType::TypingOther | OpType::TypingFirstSpace | OpType::TypingConsecutiveSpace
        )
    }

    /// Monaco's `normalizeOperationType`: both kinds of space are one kind.
    fn normalized(self) -> OpType {
        match self {
            OpType::TypingConsecutiveSpace => OpType::TypingFirstSpace,
            other => other,
        }
    }
}

/// Monaco's `getTypingOperation`: a single space is a first or consecutive space, anything else is
/// `TypingOther`.
pub(crate) fn typing_operation(typed: &str, prev: OpType) -> OpType {
    if typed == " " {
        if matches!(
            prev,
            OpType::TypingFirstSpace | OpType::TypingConsecutiveSpace
        ) {
            OpType::TypingConsecutiveSpace
        } else {
            OpType::TypingFirstSpace
        }
    } else {
        OpType::TypingOther
    }
}

/// Monaco's `shouldPushStackElementBetween`: whether an undo stop goes before an operation of kind `op`
/// that follows one of kind `prev`.
pub(crate) fn should_push_between(prev: OpType, op: OpType) -> bool {
    if prev.is_typing() && !op.is_typing() {
        // Always an undo stop before a non-typing operation.
        return true;
    }
    if prev == OpType::TypingFirstSpace {
        // `abc |d`: no undo stop. `abc  |d`: an undo stop.
        return false;
    }
    prev.normalized() != op.normalized()
}

/// Where a command leaves the selection, as Monaco's `computeCursorState` decides it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum After {
    /// The caret goes to the end of the command's first inserted text (`inverseEditOperations[0]`).
    LastEdit,
    /// The caret goes to the end of the command's last inserted text, as `ColumnSelectionPasteCommand` places it.
    LastOpEnd,
    /// `ReplaceCommandWithOffsetCursorState`: the caret goes to the end of the inserted text, moved by a line and a
    /// column delta.
    Offset { line_delta: i64, column_delta: i64 },
    /// `SurroundSelectionCommand`: the selection goes from the end of the first inserted text to the start of the
    /// closing text, which is the last `close_len` characters of the second one.
    Surround { close_len: usize },
    /// `CompositionSurroundSelectionCommand`: the inserted text is selected, without its last `close_len` characters.
    SelectInsertedBefore { close_len: usize },
    /// The selection is tracked from `selection` through the whole batch. When `stays_put`, its start column is
    /// kept if an edit at the start of the selection inserted text after it (`_selectionStartColumnStaysPut`).
    Tracked {
        selection: Selection,
        stickiness: Stickiness,
        stays_put: bool,
    },
    /// `ReplaceCommandThatSelectsText`: the command's first inserted text is selected.
    SelectInserted,
    /// `ReplaceCommandWithoutChangingPosition`: the caret goes to the start of the command's first inserted text.
    InsertedStart,
    /// A selection that does not depend on the edits, as `MoveCaretCommand` gives.
    Fixed(Selection),
    /// `CopyLinesCommand`: a tracked selection. An end with a line delta moves down by it, to the first column. The
    /// result then has the direction `ltr`.
    Copied {
        selection: Selection,
        stickiness: Stickiness,
        start_delta: usize,
        end_delta: usize,
        ltr: bool,
    },
    /// `MoveLinesCommand`: a tracked selection. With `end_down` its end moves to the start of the next line, and with
    /// `shrink` the end of a selection of several lines goes to column 2.
    Moved {
        selection: Selection,
        stickiness: Stickiness,
        end_down: bool,
        shrink: bool,
    },
}

impl After {
    /// The selection that is tracked through the batch, if the command tracks one.
    pub fn tracked(&self) -> Option<(Selection, Stickiness)> {
        match *self {
            After::Tracked {
                selection,
                stickiness,
                ..
            }
            | After::Copied {
                selection,
                stickiness,
                ..
            }
            | After::Moved {
                selection,
                stickiness,
                ..
            } => Some((selection, stickiness)),
            _ => None,
        }
    }
}

/// One command's edits and how it places the selection afterwards, as one `ICommand` in Monaco's executor.
#[derive(Clone, Debug)]
pub(crate) struct CommandPlan {
    pub edits: Vec<Edit>,
    pub after: After,
    /// Whether the command adds tracked edit operations. A batch with one is not reduced
    /// (`PieceTreeTextBuffer.applyEdits` checks `_isTracked`).
    pub tracked_ops: bool,
    /// Monaco's `forceMoveMarkers` for this command's edits: a tracked range at an insertion point moves past
    /// the inserted text (`ReplaceCommandThatPreservesSelection`).
    pub force_move: bool,
    /// The lengths of the opening and closing texts that this command auto-closes
    /// (`BaseTypeWithAutoClosingCommand`). They end where the command's last inserted text ends.
    pub auto_closes: Option<(usize, usize)>,
    /// Whether the edits that change nothing are run too. `MoveLinesCommand` adds one, with a null text, so that its
    /// cursor moves.
    pub keep_empty: bool,
}

impl CommandPlan {
    /// A `ReplaceCommand`: one edit, with the caret at its end. `ReplaceCommand.getEditOperations` uses
    /// `addTrackedEditOperation`, so the batch is tracked and is not reduced.
    pub fn replace(edit: Edit) -> Self {
        Self {
            edits: vec![edit],
            after: After::LastEdit,
            tracked_ops: true,
            force_move: false,
            auto_closes: None,
            keep_empty: false,
        }
    }

    /// A command of plain `addEditOperation` edits, which keeps `selection` with `trackSelection`.
    pub fn tracking(model: &TextModel, edits: Vec<Edit>, selection: Selection) -> Self {
        Self::untracked(
            edits,
            After::Tracked {
                selection,
                stickiness: crate::indent::tracked_stickiness(model, selection),
                stays_put: false,
            },
        )
    }

    /// A command of plain `addEditOperation` edits.
    pub fn untracked(edits: Vec<Edit>, after: After) -> Self {
        Self {
            edits,
            after,
            tracked_ops: false,
            force_move: false,
            auto_closes: None,
            keep_empty: false,
        }
    }
}

/// Monaco's `ReplaceCommand(selection, text)` for each selection. Entry `i` is the command for cursor `i`.
pub fn replace_commands(selections: &[Selection], text: &[u16]) -> Vec<Option<Edit>> {
    selections
        .iter()
        .map(|s| {
            let edit = Edit {
                range: s.range(),
                text: text.to_vec(),
                auto_whitespace: false,
                force_move_markers: false,
            };
            Some(edit)
        })
        .collect()
}

fn line_units(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

/// Monaco's `DeleteOperations.deleteLeft` commands: the range before each caret, or the selection.
/// A command is `None` when its range is empty.
pub fn delete_left_commands(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
) -> Vec<Option<Edit>> {
    selections
        .iter()
        .map(|s| {
            let range = delete_left_range(model, config, *s);
            (!range.is_empty()).then(|| Edit {
                range,
                text: Vec::new(),
                auto_whitespace: false,
                force_move_markers: false,
            })
        })
        .collect()
}

/// Monaco's `DeleteOperations.deleteRight` commands. `trimWhitespaceOnDelete` is off by default, and it is
/// not ported.
pub fn delete_right_commands(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
) -> Vec<Option<Edit>> {
    selections
        .iter()
        .map(|s| {
            let range = delete_right_range(model, config, *s);
            (!range.is_empty()).then(|| Edit {
                range,
                text: Vec::new(),
                auto_whitespace: false,
                force_move_markers: false,
            })
        })
        .collect()
}

/// `DeleteOperations.getDeleteLeftRange`. With tab stops on, a caret inside the indentation deletes back to
/// the previous indent stop.
fn delete_left_range(model: &TextModel, config: &CursorConfig, selection: Selection) -> Range {
    if !selection.is_empty() {
        return selection.range();
    }
    let position = selection.active;
    if config.use_tab_stops && position.column > 1 {
        let line = line_units(model, position.line);
        let last_indentation_column = match line.iter().position(|&u| u != 32 && u != 9) {
            // The whole line is whitespace.
            None => line.len() + 1,
            Some(i) => i + 1,
        };
        if position.column <= last_indentation_column {
            let from_visible = visible_column_from_column(&line, position.column, config.tab_size);
            let to_visible = prev_indent_tab_stop(from_visible, config.indent_size);
            let to_column = column_from_visible_column(&line, to_visible, config.tab_size);
            return Range::new(Position::new(position.line, to_column), position);
        }
    }
    Range::new(position_after_delete_left(model, position), position)
}

/// `CursorColumns.prevIndentTabStop` on a 0-based visible column.
fn prev_indent_tab_stop(column: i64, indent_size: usize) -> i64 {
    let t = indent_size as i64;
    let c = column - 1;
    (c - c % t).max(0)
}

/// `DeleteOperations.getPositionAfterDeleteLeft`.
fn position_after_delete_left(model: &TextModel, position: Position) -> Position {
    if position.column > 1 {
        let line = line_units(model, position.line);
        let idx = left_delete_offset(position.column - 1, &line);
        Position::new(position.line, idx + 1)
    } else if position.line > 1 {
        let previous = position.line - 1;
        Position::new(previous, model.line_max_column(previous).unwrap_or(1))
    } else {
        position
    }
}

/// `getLeftDeleteOffset` from `base/common/strings.js`: an emoji sequence goes as one unit, and otherwise a
/// single code point does.
fn left_delete_offset(offset: usize, line: &[u16]) -> usize {
    if offset == 0 {
        return 0;
    }
    if let Some(emoji) = offset_before_last_emoji_component(offset, line) {
        return emoji;
    }
    let mut at = offset;
    prev_code_point(line, &mut at);
    at
}

/// Reads the code point that ends at `*at`, and moves `*at` back over it.
fn prev_code_point(line: &[u16], at: &mut usize) -> Option<u32> {
    if *at == 0 {
        return None;
    }
    let unit = line[*at - 1] as u32;
    if (0xDC00..=0xDFFF).contains(&unit) && *at >= 2 {
        let high = line[*at - 2] as u32;
        if (0xD800..=0xDBFF).contains(&high) {
            *at -= 2;
            return Some(((high - 0xD800) << 10) + (unit - 0xDC00) + 0x10000);
        }
    }
    *at -= 1;
    Some(unit)
}

/// `getOffsetBeforeLastEmojiComponent`: skips emoji modifiers, variation selectors and keycaps, then the
/// base emoji, then an optional ZWJ.
fn offset_before_last_emoji_component(initial: usize, line: &[u16]) -> Option<usize> {
    let mut at = initial;
    let mut code_point = prev_code_point(line, &mut at);
    while let Some(cp) = code_point {
        let is_modifier = (0x1F3FB..=0x1F3FF).contains(&cp);
        if !(is_modifier || cp == 0xFE0F || cp == 0x20E3) {
            break;
        }
        if at == 0 {
            return None;
        }
        code_point = prev_code_point(line, &mut at);
    }
    let base = code_point?;
    if !is_emoji_imprecise(base) {
        return None;
    }
    let mut result = at;
    if result > 0 && prev_code_point(line, &mut at) == Some(0x200D) {
        result = at;
    }
    Some(result)
}

/// `DeleteOperations.getDeleteRightRange`.
fn delete_right_range(model: &TextModel, config: &CursorConfig, selection: Selection) -> Range {
    if !selection.is_empty() {
        return selection.range();
    }
    let position = selection.active;
    // Monaco's `getDeleteRightRange` uses `MoveOperations.right`, which honours `stickyTabStops`.
    let right = if config.sticky_tab_stops {
        right_position_atomic_soft_tabs(model, position.line, position.column, config.tab_size)
    } else {
        right_position(model, position.line, position.column)
    };
    // Monaco's `getDeleteRightRange` with `trimWhitespaceOnDelete`: at a line end, delete up to the first
    // non-whitespace column of the next line, when the current line has content and the next line has some.
    if config.trim_whitespace_on_delete && right.line != position.line {
        let current_has_content = first_non_whitespace_column(model, position.line) > 0;
        let first = first_non_whitespace_column(model, right.line);
        if current_has_content && first > 0 {
            return Range::new(position, Position::new(right.line, first));
        }
    }
    Range::new(right, position)
}

/// Monaco's loser-cursor rule (`CommandExecutor._getLoserCursorMap`). Operations are the `(cursor, range)`
/// pairs of the commands, in command order. When two operations overlap, the cursor with the larger index
/// loses, and every operation of the loser is dropped. The loop is ported literally, including its way of
/// revisiting a pair after a removal.
///
/// Returns the losing cursors, in the order Monaco records them. The caller treats a loss by cursor 0 as "no
/// change".
pub fn loser_cursors(operations: &[(usize, Range)]) -> Vec<usize> {
    let mut ops: Vec<(usize, Range)> = operations.to_vec();
    // Monaco sorts with `-compareRangesUsingEnds`, which is descending by end, then by start.
    ops.sort_by(|a, b| compare_ranges_using_ends(b.1, a.1));
    let mut losers: Vec<usize> = Vec::new();
    let mut i = 1usize;
    while i < ops.len() {
        let previous = ops[i - 1];
        let current = ops[i];
        if previous.1.start < current.1.end {
            let loser = if previous.0 > current.0 {
                previous.0
            } else {
                current.0
            };
            if !losers.contains(&loser) {
                losers.push(loser);
            }
            let mut j = 0usize;
            while j < ops.len() {
                if ops[j].0 == loser {
                    ops.remove(j);
                    if j < i {
                        i -= 1;
                    }
                } else {
                    j += 1;
                }
            }
            i = i.saturating_sub(1);
        }
        i += 1;
    }
    losers
}

/// `Range.compareRangesUsingEnds`.
fn compare_ranges_using_ends(a: Range, b: Range) -> std::cmp::Ordering {
    (a.end.line, a.end.column, a.start.line, a.start.column).cmp(&(
        b.end.line,
        b.end.column,
        b.start.line,
        b.start.column,
    ))
}
