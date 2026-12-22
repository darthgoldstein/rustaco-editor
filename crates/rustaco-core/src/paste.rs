//! Paste, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorTypeEditOperations.js` (`PasteOperation`) and `cursorTypeOperations.js`
//!   (`TypeOperations.paste`): the text is spread over the cursors when its line count matches, a
//!   multi-cursor paste is used as given, a paste on a new line goes to the start of the line, and a
//!   block paste is distributed to a single cursor.
//! - `common/commands/columnSelectionPasteCommand.js` (`ColumnSelectionPasteCommand`), for a block paste.
//! - `common/commands/replaceCommand.js` (`ReplaceCommandThatPreservesSelection`), for a paste on a new line.
//!
//! Overtype on paste (`overtypeOnPaste` in the overtype input mode) is not ported: the input mode is fixed
//! to insert, as for the rest of the typing path.

use crate::cursor::{column_from_visible_column, visible_column_from_column, CursorConfig};
use crate::edit_ops::{After, CommandPlan};
use crate::indent::tracked_stickiness;
use crate::model::{Edit, TextModel};
use crate::position::{Position, Range, Selection};

const LF: u16 = 0x0A;
const CR: u16 = 0x0D;
const SPACE: u16 = 0x20;

/// Monaco's `TypeOperations.paste`: one plan per cursor, in the order Monaco's command list has them. The
/// spread paste sorts the selections first, so plan `i` belongs to the `i`th selection in sorted order.
pub(crate) fn paste_plans(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
    text: &[u16],
    paste_on_new_line: bool,
    multicursor_text: &[Vec<u16>],
    is_block: bool,
) -> Vec<Option<CommandPlan>> {
    if is_block && config.multi_cursor_paste_spread && selections.len() == 1 {
        let lines = split_lines(text);
        return vec![Some(block_paste(model, config, selections[0], &lines))];
    }
    if let Some(texts) = distribute(
        config,
        selections.len(),
        text,
        paste_on_new_line,
        multicursor_text,
    ) {
        let mut sorted = selections.to_vec();
        sorted.sort_by(|a, b| {
            a.range()
                .start
                .cmp(&b.range().start)
                .then(a.range().end.cmp(&b.range().end))
        });
        return sorted
            .iter()
            .zip(texts)
            .map(|(sel, t)| Some(replace_plan(sel.range(), &t)))
            .collect();
    }
    simple_paste(model, selections, text, paste_on_new_line)
}

/// Monaco's `PasteOperation._distributePasteToCursors`: the text for each cursor, when the paste is spread.
fn distribute(
    config: &CursorConfig,
    count: usize,
    text: &[u16],
    paste_on_new_line: bool,
    multicursor_text: &[Vec<u16>],
) -> Option<Vec<Vec<u16>>> {
    if count == 1 {
        return None;
    }
    if multicursor_text.len() == count {
        return Some(multicursor_text.to_vec());
    }
    if paste_on_new_line {
        return None;
    }
    if config.multi_cursor_paste_spread {
        // A trailing line break, then a trailing carriage return, is dropped before the lines are counted.
        let mut t = text;
        if t.last() == Some(&LF) {
            t = &t[..t.len() - 1];
        }
        if t.last() == Some(&CR) {
            t = &t[..t.len() - 1];
        }
        let lines = split_lines(t);
        if lines.len() == count {
            return Some(lines);
        }
    }
    None
}

/// Monaco's `PasteOperation._simplePaste`. The `pasteOnNewLine` flag is shared by the cursors, so one non-empty
/// selection, or a text that is not a single line break at its end, turns it off for the rest.
fn simple_paste(
    model: &TextModel,
    selections: &[Selection],
    text: &[u16],
    mut paste_on_new_line: bool,
) -> Vec<Option<CommandPlan>> {
    let single_break_at_end = first_line_break(text) == text.len() as i64 - 1;
    selections
        .iter()
        .map(|sel| {
            if paste_on_new_line && !sel.is_empty() {
                paste_on_new_line = false;
            }
            if paste_on_new_line && !single_break_at_end {
                paste_on_new_line = false;
            }
            if paste_on_new_line {
                // The entire text goes to the start of the line, and the selection is tracked through the edit.
                let at = Position {
                    line: sel.active.line,
                    column: 1,
                };
                Some(CommandPlan {
                    edits: vec![Edit {
                        range: Range { start: at, end: at },
                        text: text.to_vec(),
                        auto_whitespace: false,
                        force_move_markers: false,
                    }],
                    after: After::Tracked {
                        selection: *sel,
                        stickiness: tracked_stickiness(model, *sel),
                        stays_put: false,
                    },
                    tracked_ops: true,
                    force_move: true,
                    auto_closes: None,
                    keep_empty: false,
                })
            } else {
                Some(replace_plan(sel.range(), text))
            }
        })
        .collect()
}

/// A `ReplaceCommand` with `text`, placing the caret at its end.
fn replace_plan(range: Range, text: &[u16]) -> CommandPlan {
    CommandPlan {
        edits: vec![Edit {
            range,
            text: text.to_vec(),
            auto_whitespace: false,
            force_move_markers: false,
        }],
        after: After::LastEdit,
        tracked_ops: true,
        force_move: false,
        auto_closes: None,
        keep_empty: false,
    }
}

/// Monaco's `ColumnSelectionPasteCommand`: each line of the block goes on the line below the selection, at the
/// visible column of the selection's start. Lines past the end of the document are appended. The block is
/// padded to a common width, so the text after it stays aligned.
fn block_paste(
    model: &TextModel,
    config: &CursorConfig,
    selection: Selection,
    lines: &[Vec<u16>],
) -> CommandPlan {
    let tab = config.tab_size;
    let range = selection.range();
    let start = range.start;
    let end = range.end;
    let visible = visible_column_from_column(&line_units(model, start.line), start.column, tab);
    let text = pad_text_to_block_width(lines, visible, tab);
    let line_count = model.line_count();
    let mut edits = Vec::new();
    for (i, line_text) in text.iter().enumerate() {
        let line_number = end.line + i;
        if line_number > line_count {
            let end_column = max_column(model, line_count);
            let padding = spaces(visible);
            let mut appended = vec![LF];
            for (j, t) in text[i..].iter().enumerate() {
                if j > 0 {
                    appended.push(LF);
                    appended.extend_from_slice(&padding);
                }
                if j == 0 {
                    appended.extend_from_slice(&padding);
                }
                appended.extend_from_slice(t);
            }
            let at = Position {
                line: line_count,
                column: end_column,
            };
            edits.push(Edit {
                range: Range { start: at, end: at },
                text: appended,
                auto_whitespace: false,
                force_move_markers: false,
            });
            break;
        }
        let (edit_range, edit_text) = if i == 0 {
            (range, line_text.clone())
        } else {
            let content = line_units(model, line_number);
            let column = column_from_visible_column(&content, visible, tab);
            let at = Position {
                line: line_number,
                column,
            };
            let mut t = line_text.clone();
            if column == max_column(model, line_number) {
                // Past the end of the line the block starts at its visible column, so the gap is padded.
                let end_visible = visible_column_from_column(&content, column, tab);
                let mut padded = spaces(visible - end_visible);
                padded.append(&mut t);
                t = padded;
            }
            (Range { start: at, end: at }, t)
        };
        edits.push(Edit {
            range: edit_range,
            text: edit_text,
            auto_whitespace: false,
            force_move_markers: false,
        });
    }
    CommandPlan {
        edits,
        after: After::LastOpEnd,
        tracked_ops: true,
        force_move: false,
        auto_closes: None,
        keep_empty: false,
    }
}

/// Monaco's `ColumnSelectionPasteCommand._padTextToBlockWidth`.
fn pad_text_to_block_width(lines: &[Vec<u16>], visible: i64, tab: usize) -> Vec<Vec<u16>> {
    let prefix = spaces(visible);
    let mut ends = Vec::with_capacity(lines.len());
    let mut block_end = visible;
    for line in lines {
        let mut with_prefix = prefix.clone();
        with_prefix.extend_from_slice(line);
        let end = visible_column_from_column(&with_prefix, with_prefix.len() + 1, tab);
        ends.push(end);
        block_end = block_end.max(end);
    }
    lines
        .iter()
        .zip(ends)
        .map(|(line, end)| {
            let mut padded = line.clone();
            padded.extend(spaces(block_end - end));
            padded
        })
        .collect()
}

/// Monaco's `splitLines`: `text.split(/\r\n|\r|\n/)`, which keeps the empty lines at either end.
pub(crate) fn split_lines(text: &[u16]) -> Vec<Vec<u16>> {
    let mut lines = Vec::new();
    let mut current = Vec::new();
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            CR => {
                lines.push(std::mem::take(&mut current));
                if text.get(i + 1) == Some(&LF) {
                    i += 1;
                }
            }
            LF => lines.push(std::mem::take(&mut current)),
            u => current.push(u),
        }
        i += 1;
    }
    lines.push(current);
    lines
}

/// The index of the first line break, as `indexOf('\n')`, or -1.
fn first_line_break(text: &[u16]) -> i64 {
    text.iter().position(|&u| u == LF).map_or(-1, |i| i as i64)
}

fn spaces(count: i64) -> Vec<u16> {
    vec![SPACE; count.max(0) as usize]
}

fn line_units(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

fn max_column(model: &TextModel, line: usize) -> usize {
    model.line_max_column(line).unwrap_or(1)
}
