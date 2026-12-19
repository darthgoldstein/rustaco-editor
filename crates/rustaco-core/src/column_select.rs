//! Column selection, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorColumnSelection.js` (`ColumnSelection`): the cursors of a rectangle, one per line,
//!   from the anchor's visible column to the active visible column.
//! - `browser/coreCommands.js` (`ColumnSelectCommand`, `CursorColumnSelectLeft`, `...Right`, `...Up`,
//!   `...PageUp`, `...Down`, `...PageDown`, and the mouse `ColumnSelect`): each one pushes an undo stop, then
//!   sets the cursors and remembers the rectangle for the next column move.
//!
//! The rectangle is kept in view coordinates in Monaco. Wrapped and folded lines are not ported, so a view line
//! is a model line here, which is exact while word wrap and folding are off.

use crate::cursor::{column_from_visible_column, visible_column_from_column, CursorConfig};
use crate::model::TextModel;
use crate::position::{Position, Selection};

/// Monaco's `_columnSelectData`: the rectangle a column move continues from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnSelectData {
    pub from_line: usize,
    pub from_visible: i64,
    pub to_line: usize,
    pub to_visible: i64,
}

/// The result of a column selection: the cursors and the rectangle they cover. Monaco also reports whether the
/// rectangle runs upwards, which only decides where the view reveals the cursors; that is not ported yet.
#[derive(Debug, Clone)]
pub(crate) struct ColumnSelection {
    pub selections: Vec<Selection>,
    pub data: ColumnSelectData,
}

/// The column move that a command performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnMove {
    Left,
    Right,
    Up,
    PageUp,
    Down,
    PageDown,
}

/// Monaco's `ColumnSelection.columnSelect`.
pub(crate) fn column_select(
    model: &TextModel,
    config: &CursorConfig,
    from_line: usize,
    from_visible: i64,
    to_line: usize,
    to_visible: i64,
) -> ColumnSelection {
    let line_count = from_line.abs_diff(to_line) + 1;
    let reversed = from_line > to_line;
    let is_rtl = from_visible > to_visible;
    let is_ltr = from_visible < to_visible;
    let line_at = |i: usize| {
        if reversed {
            from_line - i
        } else {
            from_line + i
        }
    };
    let mut selections = Vec::new();
    for i in 0..line_count {
        let line = line_at(i);
        let start_column = column_from_visible(model, config, line, from_visible);
        let end_column = column_from_visible(model, config, line, to_visible);
        let visible_start = visible_column(model, config, line, start_column);
        let visible_end = visible_column(model, config, line, end_column);
        if is_ltr && (visible_start > to_visible || visible_end < from_visible) {
            continue;
        }
        if is_rtl && (visible_end > from_visible || visible_start < to_visible) {
            continue;
        }
        selections.push(Selection {
            anchor: Position {
                line,
                column: start_column,
            },
            active: Position {
                line,
                column: end_column,
            },
        });
    }
    if selections.is_empty() {
        // Past the last line of text: one cursor at the end of each line.
        for i in 0..line_count {
            let line = line_at(i);
            let max = max_column(model, line);
            selections.push(Selection::caret(Position { line, column: max }));
        }
    }
    ColumnSelection {
        selections,
        data: ColumnSelectData {
            from_line,
            from_visible,
            to_line,
            to_visible,
        },
    }
}

/// Monaco's `ColumnSelection.columnSelectLeft`, `columnSelectRight`, `columnSelectUp` and `columnSelectDown`.
/// `page_size` is the line count of a page move, which Monaco reads from the cursor configuration.
pub(crate) fn column_move(
    model: &TextModel,
    config: &CursorConfig,
    previous: ColumnSelectData,
    kind: ColumnMove,
    page_size: usize,
) -> ColumnSelection {
    let ColumnSelectData {
        from_line,
        from_visible,
        to_line,
        to_visible,
    } = previous;
    match kind {
        ColumnMove::Left => {
            let to = if to_visible > 0 {
                to_visible - 1
            } else {
                to_visible
            };
            column_select(model, config, from_line, from_visible, to_line, to)
        }
        ColumnMove::Right => {
            let (low, high) = (from_line.min(to_line), from_line.max(to_line));
            let max_visible = (low..=high)
                .map(|line| visible_column(model, config, line, max_column(model, line)))
                .fold(0, i64::max);
            let to = if to_visible < max_visible {
                to_visible + 1
            } else {
                to_visible
            };
            column_select(model, config, from_line, from_visible, to_line, to)
        }
        ColumnMove::Up | ColumnMove::PageUp => {
            let lines = if kind == ColumnMove::PageUp {
                page_size as i64
            } else {
                1
            };
            let to = (to_line as i64 - lines).max(1) as usize;
            column_select(model, config, from_line, from_visible, to, to_visible)
        }
        ColumnMove::Down | ColumnMove::PageDown => {
            let lines = if kind == ColumnMove::PageDown {
                page_size
            } else {
                1
            };
            let to = (to_line + lines).min(model.line_count());
            column_select(model, config, from_line, from_visible, to, to_visible)
        }
    }
}

/// Monaco's `ColumnSelectCommand._getColumnSelectResult` for the mouse form: the mouse column is a visual
/// column, and `do_column_select` continues the rectangle from its previous anchor.
pub(crate) fn mouse_column_select(
    model: &TextModel,
    config: &CursorConfig,
    previous: ColumnSelectData,
    line: usize,
    mouse_column: i64,
    do_column_select: bool,
) -> ColumnSelection {
    let line = line.clamp(1, model.line_count());
    let from_line = if do_column_select {
        previous.from_line
    } else {
        line
    };
    let from_visible = if do_column_select {
        previous.from_visible
    } else {
        mouse_column - 1
    };
    column_select(
        model,
        config,
        from_line,
        from_visible,
        line,
        mouse_column - 1,
    )
}

/// Monaco's `getCursorColumnSelectData` when no rectangle is remembered: it starts from the primary cursor's
/// `selectionStart`, which is the anchor (not the start of the ordered range), and ends at its position.
pub(crate) fn data_from_primary(
    model: &TextModel,
    config: &CursorConfig,
    primary: Selection,
) -> ColumnSelectData {
    let anchor = primary.anchor;
    ColumnSelectData {
        from_line: anchor.line,
        from_visible: visible_column(model, config, anchor.line, anchor.column),
        to_line: primary.active.line,
        to_visible: visible_column(model, config, primary.active.line, primary.active.column),
    }
}

fn visible_column(model: &TextModel, config: &CursorConfig, line: usize, column: usize) -> i64 {
    visible_column_from_column(&line_units(model, line), column, config.tab_size)
}

/// Monaco's `CursorConfiguration.columnFromVisibleColumn`, which never returns less than the minimum column.
fn column_from_visible(
    model: &TextModel,
    config: &CursorConfig,
    line: usize,
    visible: i64,
) -> usize {
    column_from_visible_column(&line_units(model, line), visible, config.tab_size).max(1)
}

fn max_column(model: &TextModel, line: usize) -> usize {
    model.line_max_column(line).unwrap_or(1)
}

fn line_units(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}
