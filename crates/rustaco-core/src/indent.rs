//! Indentation: Tab, indent and outdent, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorTypeEditOperations.js` (`TabOperation`) and `cursorTypeOperations.js` (`tab`,
//!   `outdent`): what Tab does to a caret, a selection on one line, and a selection over several lines.
//! - `common/commands/shiftCommand.js` (`ShiftCommand`): indenting and outdenting whole lines, with and
//!   without tab stops.
//! - `common/core/cursorColumns.js` (tab stops) and `common/core/misc/indentation.js` (`normalizeIndentation`).
//!
//! Not ported: Monaco's `getEnterAction`, which reads the language's enter rules. It matters for a line whose
//! indentation is not aligned to the indent size, and for the indentation a Tab on a blank line inherits from
//! the line above. With `autoIndent` none the good-indent lookup finds nothing, and the conformance language has
//! no enter rules, so both lookups find nothing and are left out. A language with enter rules needs this module
//! extended before it is faithful.

use crate::cursor::{next_render_tab_stop, visible_column_from_column, CursorConfig};
use crate::edit_ops::{After, CommandPlan};
use crate::model::{first_non_whitespace, Edit, TextModel};
use crate::position::{Position, Range, Selection};
use crate::tracking::Stickiness;

const TAB: u16 = b'\t' as u16;
const SPACE: u16 = b' ' as u16;

/// `CursorColumns.prevRenderTabStop` on a 0-based column.
fn prev_render_tab_stop(column: i64, tab_size: usize) -> i64 {
    let t = tab_size as i64;
    (column - 1 - (column - 1) % t).max(0)
}

/// `JS String.prototype.repeat` for a count that may be zero.
fn repeat(unit: &[u16], count: i64) -> Vec<u16> {
    (0..count.max(0))
        .flat_map(|_| unit.iter().copied())
        .collect()
}

/// `core/misc/indentation.js` `normalizeIndentation`: the leading whitespace of `text` is rewritten with
/// tabs or spaces, and the rest of the text is kept.
pub(crate) fn normalize_indentation(
    text: &[u16],
    indent_size: usize,
    insert_spaces: bool,
) -> Vec<u16> {
    let idx = first_non_whitespace(text).unwrap_or(text.len());
    let mut spaces: i64 = 0;
    for &u in &text[..idx] {
        if u == TAB {
            spaces = next_render_tab_stop(spaces, indent_size);
        } else {
            spaces += 1;
        }
    }
    let mut result = Vec::new();
    if !insert_spaces {
        let tabs = spaces / indent_size as i64;
        spaces %= indent_size as i64;
        result.extend(repeat(&[TAB], tabs));
    }
    result.extend(repeat(&[SPACE], spaces));
    result.extend_from_slice(&text[idx..]);
    result
}

/// `ShiftCommand.unshiftIndent`: the indentation that removes one level from a line whose content starts at
/// `column` (1-based).
pub(crate) fn unshift_indent(
    line: &[u16],
    column: usize,
    tab_size: usize,
    indent_size: usize,
    insert_spaces: bool,
) -> Vec<u16> {
    let content_start = visible_column_from_column(line, column, tab_size);
    if insert_spaces {
        let desired = prev_render_tab_stop(content_start, indent_size);
        repeat(&vec![SPACE; indent_size], desired / indent_size as i64)
    } else {
        let desired = prev_render_tab_stop(content_start, tab_size);
        repeat(&[TAB], desired / tab_size as i64)
    }
}

/// `ShiftCommand.shiftIndent`: the indentation that adds one level to a line whose content starts at `column`.
pub(crate) fn shift_indent(
    line: &[u16],
    column: usize,
    tab_size: usize,
    indent_size: usize,
    insert_spaces: bool,
) -> Vec<u16> {
    let content_start = visible_column_from_column(line, column, tab_size);
    if insert_spaces {
        let desired = next_render_tab_stop(content_start, indent_size);
        repeat(&vec![SPACE; indent_size], desired / indent_size as i64)
    } else {
        let desired = next_render_tab_stop(content_start, tab_size);
        repeat(&[TAB], desired / tab_size as i64)
    }
}

/// Monaco's `trackSelection` stickiness when no `trackPreviousOnEmpty` is given: an empty selection at the end
/// of its line grows only when typing before it, and any other empty selection grows only when typing after.
pub(crate) fn tracked_stickiness(model: &TextModel, selection: Selection) -> Stickiness {
    if selection.is_empty() {
        let start = selection.range().start;
        if Some(start.column) == model.line_max_column(start.line) {
            Stickiness::GrowsOnlyWhenTypingBefore
        } else {
            Stickiness::GrowsOnlyWhenTypingAfter
        }
    } else {
        Stickiness::NeverGrowsWhenTypingAtEdges
    }
}

fn line_units(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

/// Monaco's `ShiftCommand`: the edits that indent (or, with `is_unshift`, outdent) the lines of `selection`.
pub(crate) fn shift_command(
    model: &TextModel,
    config: &CursorConfig,
    selection: Selection,
    is_unshift: bool,
) -> CommandPlan {
    let range = selection.range();
    let start_line = range.start.line;
    let mut end_line = range.end.line;
    if range.end.column == 1 && start_line != end_line {
        end_line -= 1;
    }
    let should_indent_empty_lines = start_line == end_line;
    let tab = config.tab_size;
    let indent = config.indent_size;
    let spaces = config.insert_spaces;
    let empty = selection.is_empty();

    let mut edits: Vec<Edit> = Vec::new();
    let mut add = |range: Range, text: Vec<u16>| {
        // Monaco's `addEditOperation` skips an operation that is empty on both sides.
        if !(range.is_empty() && text.is_empty()) {
            edits.push(Edit {
                range,
                text,
                auto_whitespace: false,
                force_move_markers: false,
            });
        }
    };
    let mut starts_stay_put = false;
    // `_useLastEditRangeForCursorEndPosition`: a Tab on an empty whitespace-only line, or an outdent at the
    // start of an empty line, puts the caret at the end of its edit rather than tracking the selection.
    let use_last_edit;

    if config.use_tab_stops {
        use_last_edit = empty && first_non_whitespace(&line_units(model, start_line)).is_none();
        for line_number in start_line..=end_line {
            let text = line_units(model, line_number);
            let indentation_end = first_non_whitespace(&text);
            if is_unshift && (text.is_empty() || indentation_end == Some(0)) {
                continue;
            }
            if !should_indent_empty_lines && !is_unshift && text.is_empty() {
                continue;
            }
            // The entire line is whitespace: the indentation runs to the end of the line.
            let end_index = indentation_end.unwrap_or(text.len());
            // Monaco also re-aligns a line that is not on an indent stop when an enter rule expects it. The
            // enter rules are not ported, so that branch never changes anything here.
            if is_unshift && end_index == 0 {
                continue;
            }
            let desired = if is_unshift {
                unshift_indent(&text, end_index + 1, tab, indent, spaces)
            } else {
                shift_indent(&text, end_index + 1, tab, indent, spaces)
            };
            add(
                Range::new(
                    Position::new(line_number, 1),
                    Position::new(line_number, end_index + 1),
                ),
                desired,
            );
            if line_number == start_line && !empty {
                // The start stays put when the edit is inserted after it.
                starts_stay_put = range.start.column <= end_index + 1;
            }
        }
    } else {
        use_last_edit = !is_unshift && empty && line_units(model, start_line).is_empty();
        let one_indent: Vec<u16> = if spaces {
            vec![SPACE; indent]
        } else {
            vec![TAB]
        };
        for line_number in start_line..=end_line {
            let text = line_units(model, line_number);
            let indentation_end = first_non_whitespace(&text);
            if is_unshift && (text.is_empty() || indentation_end == Some(0)) {
                continue;
            }
            if !should_indent_empty_lines && !is_unshift && text.is_empty() {
                continue;
            }
            let mut end_index = indentation_end.unwrap_or(text.len());
            if is_unshift && end_index == 0 {
                continue;
            }
            if is_unshift {
                end_index = end_index.min(indent);
                for (i, &u) in text.iter().enumerate().take(end_index) {
                    if u == TAB {
                        end_index = i + 1;
                        break;
                    }
                }
                add(
                    Range::new(
                        Position::new(line_number, 1),
                        Position::new(line_number, end_index + 1),
                    ),
                    Vec::new(),
                );
            } else {
                add(
                    Range::new(Position::new(line_number, 1), Position::new(line_number, 1)),
                    one_indent.clone(),
                );
                if line_number == start_line && !empty {
                    starts_stay_put = range.start.column == 1;
                }
            }
        }
    }

    let after = if use_last_edit {
        After::LastEdit
    } else {
        After::Tracked {
            selection,
            stickiness: tracked_stickiness(model, selection),
            stays_put: starts_stay_put,
        }
    };
    CommandPlan {
        edits,
        after,
        tracked_ops: use_last_edit,
        force_move: false,
    }
}

/// Monaco's `TypeOperations.tab` for one selection (`TabOperation.getCommands`). A Tab on a blank line sets the
/// line to one indent level, when the good indent for the line finds nothing, which is always the case here (see
/// the module notes). Otherwise it inserts spaces to the next indent stop, and a multi-line selection is indented.
fn tab_command(model: &TextModel, config: &CursorConfig, selection: Selection) -> CommandPlan {
    let range = selection.range();
    if selection.is_empty() {
        let line = line_units(model, range.start.line);
        if first_non_whitespace(&line).is_none() {
            let possible = normalize_indentation(&[TAB], config.indent_size, config.insert_spaces);
            if !line.starts_with(&possible) {
                let whole_line = Range::new(
                    Position::new(range.start.line, 1),
                    Position::new(range.start.line, line.len() + 1),
                );
                return CommandPlan::replace(Edit {
                    range: whole_line,
                    text: possible,
                    auto_whitespace: true,
                    force_move_markers: false,
                });
            }
        }
        return CommandPlan::replace(replace_jump_to_next_indent(model, config, selection, true));
    }
    if range.start.line == range.end.line {
        let max_column = model.line_max_column(range.start.line).unwrap_or(1);
        if range.start.column != 1 || range.end.column != max_column {
            // A single-line selection that is not the whole line is replaced by the indentation.
            return CommandPlan::replace(replace_jump_to_next_indent(
                model, config, selection, false,
            ));
        }
    }
    shift_command(model, config, selection, false)
}

/// Monaco's `_replaceJumpToNextIndent`: the selection is replaced by spaces up to the next indent stop, or by a
/// tab when the editor inserts tabs.
fn replace_jump_to_next_indent(
    model: &TextModel,
    config: &CursorConfig,
    selection: Selection,
    auto_whitespace: bool,
) -> Edit {
    let position = selection.range().start;
    let text = if config.insert_spaces {
        let visible = visible_column_from_column(
            &line_units(model, position.line),
            position.column,
            config.tab_size,
        );
        let indent = config.indent_size as i64;
        vec![SPACE; (indent - visible % indent) as usize]
    } else {
        vec![TAB]
    };
    Edit {
        range: selection.range(),
        text,
        auto_whitespace,
        force_move_markers: false,
    }
}

/// The Tab command for each selection, as Monaco's `TypeOperations.tab` returns it.
pub(crate) fn tab_plans(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
) -> Vec<Option<CommandPlan>> {
    selections
        .iter()
        .map(|s| Some(tab_command(model, config, *s)))
        .collect()
}

/// The outdent command for each selection, as Monaco's `TypeOperations.outdent` returns it.
pub(crate) fn outdent_plans(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
) -> Vec<Option<CommandPlan>> {
    selections
        .iter()
        .map(|s| Some(shift_command(model, config, *s, true)))
        .collect()
}
