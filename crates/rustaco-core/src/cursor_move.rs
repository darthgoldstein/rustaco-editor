//! Monaco's `CursorMove` command: `CursorMove.parse` (`cursorMoveCommands.ts`), `CursorMoveImpl._move`
//! and `CursorMoveCommands.simpleMove` (`coreCommands.ts`, `cursorMoveCommands.ts`).
//!
//! The editor has no wrapping, so view lines are the visible model lines:
//! the wrapped-line unit moves by visible lines (hidden lines are skipped),
//! the line unit by model lines, and the folded-line unit by
//! `_targetFoldedUp` / `_targetFoldedDown`. The viewport directions need the
//! scroll position and are parsed but not executed; see [`move_cursors`].

use crate::cursor::{
    first_non_whitespace_column, in_view, last_non_whitespace_column, max_column, move_down,
    move_down_view, move_left_view, move_right_view, move_up, move_up_view, CursorConfig,
    CursorState,
};
use crate::model::TextModel;

/// Monaco's `CursorMove.Direction`. The viewport directions are included so that the parser accepts
/// every name Monaco accepts; executing them is not ported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMoveDirection {
    Left,
    Right,
    Up,
    Down,
    PrevBlankLine,
    NextBlankLine,
    WrappedLineStart,
    WrappedLineFirstNonWhitespaceCharacter,
    WrappedLineColumnCenter,
    WrappedLineEnd,
    WrappedLineLastNonWhitespaceCharacter,
    ViewPortTop,
    ViewPortCenter,
    ViewPortBottom,
    ViewPortIfOutside,
}

/// Monaco's `CursorMove.Unit`. `None` is used when `by` is absent or not a known unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMoveUnit {
    None,
    Line,
    WrappedLine,
    Character,
    HalfLine,
    FoldedLine,
}

/// The parsed arguments of one `cursorMove` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorMoveArgs {
    pub direction: CursorMoveDirection,
    pub unit: CursorMoveUnit,
    pub select: bool,
    pub value: i64,
}

impl CursorMoveArgs {
    /// `CursorMove.parse`. Returns `None` for an unknown or missing `to`, which Monaco ignores without
    /// recording an undo stop. `value` defaults to 1 when absent or zero (`args.value || 1`).
    pub fn parse(to: &str, by: Option<&str>, select: bool, value: Option<i64>) -> Option<Self> {
        use CursorMoveDirection as D;
        let direction = match to {
            "left" => D::Left,
            "right" => D::Right,
            "up" => D::Up,
            "down" => D::Down,
            "prevBlankLine" => D::PrevBlankLine,
            "nextBlankLine" => D::NextBlankLine,
            "wrappedLineStart" => D::WrappedLineStart,
            "wrappedLineFirstNonWhitespaceCharacter" => D::WrappedLineFirstNonWhitespaceCharacter,
            "wrappedLineColumnCenter" => D::WrappedLineColumnCenter,
            "wrappedLineEnd" => D::WrappedLineEnd,
            "wrappedLineLastNonWhitespaceCharacter" => D::WrappedLineLastNonWhitespaceCharacter,
            "viewPortTop" => D::ViewPortTop,
            "viewPortCenter" => D::ViewPortCenter,
            "viewPortBottom" => D::ViewPortBottom,
            "viewPortIfOutside" => D::ViewPortIfOutside,
            _ => return None,
        };
        let unit = match by {
            Some("line") => CursorMoveUnit::Line,
            Some("wrappedLine") => CursorMoveUnit::WrappedLine,
            Some("character") => CursorMoveUnit::Character,
            Some("halfLine") => CursorMoveUnit::HalfLine,
            Some("foldedLine") => CursorMoveUnit::FoldedLine,
            _ => CursorMoveUnit::None,
        };
        let value = match value {
            Some(v) if v != 0 => v,
            _ => 1,
        };
        Some(Self {
            direction,
            unit,
            select,
            value,
        })
    }
}

/// `Math.round(getLineLength(line) / 2)`, the distance of a half-line move.
fn half_line(model: &TextModel, line: usize) -> i64 {
    let length = (max_column(model, line) - 1) as i64;
    (length + 1) / 2
}

fn is_blank_line(model: &TextModel, line: usize) -> bool {
    first_non_whitespace_column(model, line) == 0
}

/// `MoveOperations.moveToPrevBlankLine`: the value is ignored, and the cursor lands on column 1.
fn move_to_prev_blank_line(
    model: &TextModel,
    s: CursorState,
    select: bool,
    hidden: &[(usize, usize)],
) -> CursorState {
    // On the view model the walk steps over visible lines only.
    let prev = |line: usize| crate::folding::target_folded_up(line, 1, hidden);
    let mut line = s.position.line;
    while line > 1 && is_blank_line(model, line) {
        let next = prev(line);
        if next == line {
            break;
        }
        line = next;
    }
    while line > 1 && !is_blank_line(model, line) {
        let next = prev(line);
        if next == line {
            break;
        }
        line = next;
    }
    s.move_to(select, line, 1, 0)
}

/// `MoveOperations.moveToNextBlankLine`: the mirror of [`move_to_prev_blank_line`].
fn move_to_next_blank_line(
    model: &TextModel,
    s: CursorState,
    select: bool,
    hidden: &[(usize, usize)],
) -> CursorState {
    let line_count = model.line_count();
    let next = |line: usize| crate::folding::target_folded_down(line, 1, hidden, line_count);
    let mut line = s.position.line;
    while line < line_count && is_blank_line(model, line) {
        let stepped = next(line);
        if stepped == line {
            break;
        }
        line = stepped;
    }
    while line < line_count && !is_blank_line(model, line) {
        let stepped = next(line);
        if stepped == line {
            break;
        }
        line = stepped;
    }
    s.move_to(select, line, 1, 0)
}

/// `CursorMoveCommands._targetFoldedUp` followed by `_moveUpByFoldedLines`. With no hidden areas the
/// target is the requested count clamped to line 1. A zero delta returns the cursor unchanged, which
/// keeps its selection.
fn move_up_by_folded_lines(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    select: bool,
    count: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    let start = if s.has_selection() && !select {
        s.selection().range().start.line
    } else {
        s.position.line
    };
    let target = crate::folding::target_folded_up(start, count, hidden);
    let delta = start as i64 - target as i64;
    if delta == 0 {
        return s;
    }
    move_up(config, model, s, select, delta)
}

/// `CursorMoveCommands._targetFoldedDown` followed by `_moveDownByFoldedLines`, the mirror of
/// [`move_up_by_folded_lines`].
fn move_down_by_folded_lines(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    select: bool,
    count: i64,
    hidden: &[(usize, usize)],
) -> CursorState {
    let start = if s.has_selection() && !select {
        s.selection().range().end.line
    } else {
        s.position.line
    };
    let target =
        crate::folding::target_folded_down(start, count, hidden, model.line_count());
    let delta = target as i64 - start as i64;
    if delta == 0 {
        return s;
    }
    move_down(config, model, s, select, delta)
}

/// `CursorMoveCommands.simpleMove` for one cursor. Monaco reads the view state for the counted left and
/// right moves, the wrapped-line unit and the wrapped-line directions, and the model state otherwise.
fn simple_move(
    config: &CursorConfig,
    model: &TextModel,
    s: CursorState,
    args: CursorMoveArgs,
    hidden: &[(usize, usize)],
) -> Option<CursorState> {
    use CursorMoveDirection as D;
    use CursorMoveUnit as U;
    let select = args.select;
    let line = s.position.line;
    let wrapped = args.unit == U::WrappedLine;
    let moved = match args.direction {
        D::Left | D::Right => {
            let n = if args.unit == U::HalfLine {
                half_line(model, line)
            } else {
                args.value
            };
            if args.direction == D::Left {
                in_view(model, s, |v| move_left_view(config, model, v, select, n, hidden))
            } else {
                in_view(model, s, |v| move_right_view(config, model, v, select, n, hidden))
            }
        }
        D::Up => {
            if args.unit == U::FoldedLine {
                move_up_by_folded_lines(config, model, s, select, args.value, hidden)
            } else if wrapped {
                in_view(model, s, |v| {
                    move_up_view(config, model, v, select, args.value, hidden)
                })
            } else {
                move_up(config, model, s, select, args.value)
            }
        }
        D::Down => {
            if args.unit == U::FoldedLine {
                move_down_by_folded_lines(config, model, s, select, args.value, hidden)
            } else if wrapped {
                in_view(model, s, |v| {
                    move_down_view(config, model, v, select, args.value, hidden)
                })
            } else {
                move_down(config, model, s, select, args.value)
            }
        }
        D::PrevBlankLine if wrapped => {
            in_view(model, s, |v| move_to_prev_blank_line(model, v, select, hidden))
        }
        D::PrevBlankLine => move_to_prev_blank_line(model, s, select, &[]),
        D::NextBlankLine if wrapped => {
            in_view(model, s, |v| move_to_next_blank_line(model, v, select, hidden))
        }
        D::NextBlankLine => move_to_next_blank_line(model, s, select, &[]),
        D::WrappedLineStart
        | D::WrappedLineFirstNonWhitespaceCharacter
        | D::WrappedLineColumnCenter
        | D::WrappedLineEnd
        | D::WrappedLineLastNonWhitespaceCharacter => in_view(model, s, |v| {
            wrapped_line_column(model, v, select, args.direction)
        }),
        D::ViewPortTop | D::ViewPortCenter | D::ViewPortBottom | D::ViewPortIfOutside => {
            return None
        }
    };
    Some(moved)
}

/// The wrapped-line column directions. With no wrapping, the view line is the model line, and the column is
/// computed on the cursor's own view line.
fn wrapped_line_column(
    model: &TextModel,
    v: CursorState,
    select: bool,
    direction: CursorMoveDirection,
) -> CursorState {
    use CursorMoveDirection as D;
    let line = v.position.line;
    let column = match direction {
        D::WrappedLineStart => 1,
        D::WrappedLineFirstNonWhitespaceCharacter => first_non_whitespace_column(model, line),
        // Math.round((max + min) / 2) with min = 1.
        D::WrappedLineColumnCenter => (max_column(model, line) + 2) / 2,
        D::WrappedLineEnd => max_column(model, line),
        _ => last_non_whitespace_column(model, line),
    };
    v.move_to(select, line, column, 0)
}

/// `CursorMoveImpl._move` over every cursor, in order. Returns the new cursor states, or `None` for the
/// viewport directions, which need the visible range and are not ported.
///
/// The `noHistory` flag of Monaco's command only changes the selection source it reports, so it has no
/// counterpart here.
pub fn move_cursors(
    model: &TextModel,
    config: &CursorConfig,
    cursors: &[CursorState],
    args: CursorMoveArgs,
    hidden: &[(usize, usize)],
) -> Option<Vec<CursorState>> {
    cursors
        .iter()
        .map(|s| simple_move(config, model, *s, args, hidden))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use crate::position::{Position, Selection};

    fn args(to: &str, by: Option<&str>, select: bool, value: Option<i64>) -> CursorMoveArgs {
        CursorMoveArgs::parse(to, by, select, value).expect("a known direction")
    }

    #[test]
    fn parse_defaults_the_value_and_the_unit() {
        let plain = args("right", None, false, None);
        assert_eq!(plain.value, 1);
        assert_eq!(plain.unit, CursorMoveUnit::None);
        // `args.value || 1`: a zero value is the default.
        assert_eq!(args("left", Some("halfLine"), true, Some(0)).value, 1);
        assert_eq!(
            args("left", Some("halfLine"), true, Some(0)).unit,
            CursorMoveUnit::HalfLine
        );
        // An unknown unit is no unit at all, as in Monaco.
        assert_eq!(
            args("up", Some("sentence"), false, Some(3)).unit,
            CursorMoveUnit::None
        );
    }

    #[test]
    fn parse_rejects_an_unknown_direction() {
        assert!(CursorMoveArgs::parse("sideways", None, false, None).is_none());
    }

    #[test]
    fn viewport_directions_are_not_executed() {
        let mut editor = Editor::new("abc\ndef");
        assert!(editor
            .cursor_move(args("viewPortTop", None, false, None))
            .is_none());
        // Nothing moved and no undo stop was pushed for the refused command.
        assert_eq!(editor.primary_selection().active, Position::new(1, 1));
    }

    #[test]
    fn counted_and_blank_line_moves_run_on_the_editor() {
        let mut editor = Editor::new("abcdefghij\nxy\n\nlast");
        editor.set_selections(&[Selection {
            anchor: Position::new(1, 8),
            active: Position::new(1, 8),
        }]);
        assert!(editor
            .cursor_move(args("right", None, false, Some(5)))
            .is_some());
        // Clipped to the end of line 1, then one step right crosses to line 2.
        assert_eq!(editor.primary_selection().active, Position::new(2, 1));
        assert!(editor
            .cursor_move(args("nextBlankLine", None, false, Some(9)))
            .is_some());
        assert_eq!(editor.primary_selection().active, Position::new(3, 1));
    }
}
