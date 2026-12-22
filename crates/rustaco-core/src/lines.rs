//! The line, caret and case commands, ported from Monaco 0.58.0:
//!
//! - `contrib/linesOperations/browser/` (copy, sort, reverse, trim, delete, join, transpose, change case)
//! - `contrib/caretOperations/browser/` (move the selected text, transpose letters)
//! - `contrib/insertFinalNewLine/browser/insertFinalNewLineCommand.js`
//!
//! Moving lines is in `move_lines.rs`, because it follows the indentation rules.

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::auto_indent::Doc;
use crate::cursor::{first_non_whitespace_column, left_position, right_position};
use crate::edit_ops::{After, CommandPlan};
use crate::indent::tracked_stickiness;
use crate::js_regex::{Match, Regex};
use crate::model::{Edit, TextModel};
use crate::position::{Position, Range, Selection};
use crate::word::{word_at_position, WordSeparators};

const NEWLINE: u16 = b'\n' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;

/// The locale-dependent text functions of JavaScript, which the host answers.
pub trait Locale {
    /// `Intl.Collator().compare`.
    fn compare(&self, a: &[u16], b: &[u16]) -> Ordering;
    /// `String.prototype.toLocaleUpperCase`.
    fn upper(&self, text: &[u16]) -> Vec<u16>;
    /// `String.prototype.toLocaleLowerCase`.
    fn lower(&self, text: &[u16]) -> Vec<u16>;
}

/// Commands, one per cursor.
pub(crate) type Commands = Vec<Option<CommandPlan>>;

/// The arguments of an `executeEdits` call: the edits, and the cursors after them when they are given.
pub(crate) struct Edits {
    pub edits: Vec<Edit>,
    pub cursors: Option<Vec<Selection>>,
}

pub(crate) fn text(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

pub(crate) fn max_column(model: &TextModel, line: usize) -> usize {
    model.line_max_column(line).unwrap_or(1)
}

pub(crate) fn at(line: usize, column: usize) -> Position {
    Position::new(line, column)
}

pub(crate) fn edit(range: Range, text: Vec<u16>) -> Edit {
    Edit {
        range,
        text,
        auto_whitespace: false,
        force_move_markers: false,
    }
}

fn is_blank_unit(unit: u16) -> bool {
    unit == SPACE || unit == TAB
}

/// Monaco's `lastNonWhitespaceIndex`, which knows only spaces and tabs.
pub(crate) fn last_non_whitespace(text: &[u16]) -> Option<usize> {
    text.iter().rposition(|&u| !is_blank_unit(u))
}

/// `Range.compareRangesUsingStarts`.
fn by_start(range: Range) -> (Position, Position) {
    (range.start, range.end)
}

/// The selections in document order (`sort(Range.compareRangesUsingStarts)`).
fn sorted(selections: &[Selection]) -> Vec<Selection> {
    let mut sorted = selections.to_vec();
    sorted.sort_by_key(|s| by_start(s.range()));
    sorted
}

/// `Range.intersectRanges(a, b) !== null`: touching ranges intersect.
pub(crate) fn intersect(a: Range, b: Range) -> bool {
    a.start.max(b.start) <= a.end.min(b.end)
}

/// The last line a selection covers. A selection of several lines that ends at the start of a line leaves that line out.
fn last_covered_line(range: Range) -> usize {
    if range.start.line < range.end.line && range.end.column == 1 {
        range.end.line - 1
    } else {
        range.end.line
    }
}

fn join(lines: &[Vec<u16>]) -> Vec<u16> {
    lines.join(&NEWLINE)
}

fn line_texts(model: &TextModel, first: usize, last: usize) -> Vec<Vec<u16>> {
    (first..=last).map(|line| text(model, line)).collect()
}

/// The whole document instead of a single selection inside one line, which is how several line commands read it.
fn whole_document(model: &TextModel, selections: &[Selection]) -> Option<Selection> {
    match selections {
        [only] if only.range().start.line == only.range().end.line => Some(Selection {
            anchor: at(1, 1),
            active: model.end_position(),
        }),
        _ => None,
    }
}

/// `CopyLinesCommand`.
fn copy_command(model: &TextModel, original: Selection, down: bool, ignored: bool) -> CommandPlan {
    let range = original.range();
    let (mut start_delta, mut end_delta) = (0, 0);
    let mut s = original;
    let last = last_covered_line(range);
    if last != range.end.line {
        end_delta = 1;
        s = original.with_end(at(last, max_column(model, last)));
    }
    let first = range.start.line;
    let source = join(&line_texts(model, first, last));
    if source.is_empty() && down {
        start_delta += 1;
        end_delta += 1;
    }
    let line_end = at(last, max_column(model, last));
    let copy = if ignored {
        let text = if last == model.line_count() {
            Vec::new()
        } else {
            vec![NEWLINE]
        };
        edit(Range::new(line_end, at(last + 1, 1)), text)
    } else if down {
        let mut text = source;
        text.push(NEWLINE);
        edit(Range::new(at(first, 1), at(first, 1)), text)
    } else {
        let mut text = vec![NEWLINE];
        text.extend(source);
        edit(Range::new(line_end, line_end), text)
    };
    let after = After::Copied {
        selection: s,
        stickiness: tracked_stickiness(model, s),
        start_delta,
        end_delta,
        ltr: original.is_ltr(),
    };
    CommandPlan::untracked(vec![copy], after)
}

/// `editor.action.copyLinesUpAction` and `editor.action.copyLinesDownAction`. When two selections share a line, only
/// the one that was made first copies it.
pub(crate) fn copy_lines(model: &TextModel, selections: &[Selection], down: bool) -> Commands {
    let mut order: Vec<usize> = (0..selections.len()).collect();
    order.sort_by_key(|&i| by_start(selections[i].range()));
    let mut ignored = vec![false; selections.len()];
    let mut previous = order[0];
    for &current in &order[1..] {
        if selections[previous].range().end.line == selections[current].range().start.line {
            if previous < current {
                ignored[current] = true;
            } else {
                ignored[previous] = true;
                previous = current;
            }
        }
    }
    order
        .iter()
        .map(|&i| Some(copy_command(model, selections[i], down, ignored[i])))
        .collect()
}

/// `editor.action.duplicateSelection`.
pub(crate) fn duplicate_selection(model: &TextModel, selections: &[Selection]) -> Commands {
    selections
        .iter()
        .map(|s| {
            if s.is_empty() {
                return Some(copy_command(model, *s, true, false));
            }
            let end = s.range().end;
            let text = model.value_in_range_units(s.range());
            Some(CommandPlan {
                after: After::SelectInserted,
                ..CommandPlan::replace(edit(Range::new(end, end), text))
            })
        })
        .collect()
}

/// `getSortData` of `sortLinesCommand.js`: the first and last line, and the lines before and after sorting.
#[allow(clippy::type_complexity)]
fn sort_data(
    model: &TextModel,
    selection: Selection,
    descending: bool,
    locale: &dyn Locale,
) -> Option<(usize, usize, Vec<Vec<u16>>, Vec<Vec<u16>>)> {
    let range = selection.range();
    let first = range.start.line;
    let last = range.end.line - usize::from(range.end.column == 1);
    if first >= last {
        return None;
    }
    let before = line_texts(model, first, last);
    let mut after = before.clone();
    after.sort_by(|a, b| locale.compare(a, b));
    if descending {
        after.reverse();
    }
    Some((first, last, before, after))
}

/// `editor.action.sortLinesAscending` and `editor.action.sortLinesDescending`. `None` when a selection has nothing to
/// sort: then no selection is sorted.
pub(crate) fn sort_lines(
    model: &TextModel,
    selections: &[Selection],
    descending: bool,
    locale: &dyn Locale,
) -> Option<Commands> {
    let whole = whole_document(model, selections).map(|s| [s]);
    whole
        .as_ref()
        .map_or(selections, |s| s.as_slice())
        .iter()
        .map(|&selection| {
            let (first, last, before, after) = sort_data(model, selection, descending, locale)?;
            if before == after {
                return None;
            }
            let range = Range::new(at(first, 1), at(last, max_column(model, last)));
            let edits = vec![edit(range, join(&after))];
            Some(Some(CommandPlan::tracking(model, edits, selection)))
        })
        .collect()
}

/// `editor.action.removeDuplicateLines`. `None` in an empty document.
pub(crate) fn remove_duplicate_lines(model: &TextModel, selections: &[Selection]) -> Option<Edits> {
    if model.line_count() == 1 && max_column(model, 1) == 1 {
        return None;
    }
    let whole = whole_document(model, selections).map(|s| [s]);
    let mut edits = Vec::new();
    let mut cursors = Vec::new();
    let mut deleted = 0;
    for selection in whole.as_ref().map_or(selections, |s| s.as_slice()) {
        let Range { start, end } = selection.range();
        let mut seen = HashSet::new();
        let mut lines = line_texts(model, start.line, end.line);
        let count = lines.len();
        lines.retain(|line| seen.insert(line.clone()));
        let range = Range::new(at(start.line, 1), at(end.line, max_column(model, end.line)));
        edits.push(edit(range, join(&lines)));
        // The selections may be in any order, so this can lead above the document, which means its start.
        let clamped = |line: usize, column: usize| match line.checked_sub(deleted) {
            None | Some(0) => at(1, 1),
            Some(line) => at(line, column),
        };
        let last = start.line + lines.len() - 1;
        cursors.push(Selection {
            anchor: clamped(start.line, 1),
            active: clamped(last, lines[lines.len() - 1].len() + 1),
        });
        deleted += count - lines.len();
    }
    Some(Edits {
        edits,
        cursors: whole.is_none().then_some(cursors),
    })
}

/// `editor.action.reverseLines`. An error when the document is empty, where Monaco asks for line 0.
pub(crate) fn reverse_lines(model: &TextModel, selections: &[Selection]) -> Result<Edits, String> {
    let whole = whole_document(model, selections).map(|s| [s]);
    let mut edits = Vec::new();
    let mut cursors = Vec::new();
    for (selection, original) in whole
        .as_ref()
        .map_or(selections, |s| s.as_slice())
        .iter()
        .zip(selections)
    {
        let first = selection.range().start.line;
        let last = last_covered_line(selection.range());
        let mut range = Range::new(at(first, 1), at(last, max_column(model, last)));
        if last == model.line_count() && text(model, last).is_empty() {
            if last == 1 {
                return Err("Illegal value for lineNumber".to_owned());
            }
            range = Range::new(range.start, at(last - 1, max_column(model, last - 1)));
        }
        let mut lines = line_texts(model, range.start.line, range.end.line);
        lines.reverse();
        edits.push(edit(range, join(&lines)));
        let update = |p: Position| {
            if p.line <= range.end.line {
                // A line above the range gives a line below it, as in Monaco.
                at(range.end.line + range.start.line - p.line, p.column)
            } else {
                p
            }
        };
        cursors.push(Selection {
            anchor: update(original.anchor),
            active: update(original.active),
        });
    }
    Ok(Edits {
        edits,
        cursors: Some(cursors),
    })
}

/// `editor.action.trimTrailingWhitespace`. With `keep_cursors` (the reason `auto-save`), the blanks before a cursor
/// stay.
pub(crate) fn trim_trailing_whitespace(
    doc: &mut Doc,
    selections: &[Selection],
    keep_cursors: bool,
) -> Result<Commands, String> {
    let mut edits = Vec::new();
    for line in 1..=doc.model.line_count() {
        let content = text(doc.model, line);
        let end = content.len() + 1;
        let min_column = selections
            .iter()
            .filter(|s| keep_cursors && s.active.line == line)
            .map(|s| s.active.column)
            .max()
            .unwrap_or(0);
        if min_column == end || content.is_empty() {
            continue;
        }
        let from = match last_non_whitespace(&content) {
            None => 1,
            Some(last) if last != content.len() - 1 => last + 2,
            Some(_) => continue,
        };
        let accurate = doc.model.has_accurate_tokens(doc.reg, line);
        if !accurate.map_err(|e| e.to_string())? {
            continue;
        }
        let tokens = doc.model_line(line)?;
        // Blanks in a string (2) or a regular expression (3) stay.
        if matches!(tokens.toks[tokens.find_index(from as i64)].std(), 2 | 3) {
            continue;
        }
        let range = Range::new(at(line, from.max(min_column)), at(line, end));
        edits.push(edit(range, Vec::new()));
    }
    Ok(vec![Some(CommandPlan::tracking(
        doc.model,
        edits,
        selections[0],
    ))])
}

/// `editor.action.deleteLines`. `None` in an empty document.
pub(crate) fn delete_lines(model: &TextModel, selections: &[Selection]) -> Option<Edits> {
    if model.line_count() == 1 && max_column(model, 1) == 1 {
        return None;
    }
    let mut operations: Vec<(usize, usize, usize)> = selections
        .iter()
        .map(|s| {
            let range = s.range();
            (range.start.line, last_covered_line(range), s.active.column)
        })
        .collect();
    operations.sort_by_key(|&(first, last, _)| (first, last));
    let mut merged: Vec<(usize, usize, usize)> = Vec::new();
    for operation in operations {
        match merged.last_mut() {
            Some(previous) if previous.1 + 1 >= operation.0 => previous.1 = operation.1,
            _ => merged.push(operation),
        }
    }
    let mut deleted = 0;
    let mut edits = Vec::new();
    let mut cursors = Vec::new();
    for (first, last, column) in merged {
        let mut start = at(first, 1);
        let mut end = at(last, max_column(model, last));
        if last < model.line_count() {
            end = at(last + 1, 1);
        } else if first > 1 {
            start = at(first - 1, max_column(model, first - 1));
        }
        edits.push(edit(Range::new(start, end), Vec::new()));
        cursors.push(Selection::caret(at(start.line - deleted, column)));
        deleted += last - first + 1;
    }
    Some(Edits {
        edits,
        cursors: Some(cursors),
    })
}

/// The edits of `AbstractDeleteAllToBoundaryAction`: ranges that touch are merged, and the cursor of the range that
/// touches the primary selection comes first.
fn delete_ranges(ranges: Vec<Range>, primary: Selection, lines_move: bool) -> Edits {
    let mut merged: Vec<Range> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(previous) if intersect(*previous, range) => {
                *previous =
                    Range::new(previous.start.min(range.start), previous.end.max(range.end));
            }
            _ => merged.push(range),
        }
    }
    let mut first = None;
    let mut cursors = Vec::new();
    let mut deleted = 0;
    for range in &merged {
        let mut caret = range.start;
        if lines_move && range.end.column == 1 && deleted > 0 {
            caret.line -= deleted;
        }
        deleted += range.end.line - range.start.line;
        if intersect(*range, primary.range()) {
            first = Some(Selection::caret(caret));
        } else {
            cursors.push(Selection::caret(caret));
        }
    }
    cursors.splice(0..0, first);
    Edits {
        edits: merged.into_iter().map(|r| edit(r, Vec::new())).collect(),
        cursors: Some(cursors),
    }
}

/// `deleteAllLeft`.
pub(crate) fn delete_all_left(model: &TextModel, selections: &[Selection]) -> Edits {
    let ranges = sorted(selections)
        .into_iter()
        .map(|s| {
            let Range { start, end } = s.range();
            if s.is_empty() && start.column == 1 && start.line > 1 {
                Range::new(at(start.line - 1, max_column(model, start.line - 1)), start)
            } else {
                Range::new(at(start.line, 1), end)
            }
        })
        .collect();
    delete_ranges(ranges, selections[0], true)
}

/// `deleteAllRight`.
pub(crate) fn delete_all_right(model: &TextModel, selections: &[Selection]) -> Edits {
    let mut ranges: Vec<Range> = selections
        .iter()
        .map(|s| {
            let range = s.range();
            if !s.is_empty() {
                return range;
            }
            let line_end = max_column(model, range.start.line);
            let end = if range.start.column == line_end {
                at(range.start.line + 1, 1)
            } else {
                at(range.start.line, line_end)
            };
            Range::new(range.start, end)
        })
        .collect();
    ranges.sort_by_key(|r| by_start(*r));
    delete_ranges(ranges, selections[0], false)
}

/// `editor.action.joinLines`.
pub(crate) fn join_lines(model: &TextModel, selections: &[Selection]) -> Edits {
    let mut primary = selections[0];
    let mut reduced: Vec<Selection> = Vec::new();
    for current in sorted(selections) {
        let Some(previous) = reduced.last_mut() else {
            reduced.push(current);
            continue;
        };
        let (before, range) = (previous.range(), current.range());
        let gap = usize::from(previous.is_empty());
        if previous.is_empty() && before.end.line == range.start.line {
            if primary == *previous {
                primary = current;
            }
            *previous = current;
        } else if range.start.line > before.end.line + gap {
            reduced.push(current);
        } else {
            *previous = Selection::directed(before.start, range.end, before.start <= range.end);
        }
    }

    let mut edits = Vec::new();
    let mut cursors = Vec::new();
    let mut first_cursor = primary;
    let mut line_offset = 0;
    for selection in reduced {
        let Range { start, end } = selection.range();
        // One less than the count of units after the selection.
        let end_offset = max_column(model, end.line) as i64 - 1 - end.column as i64;
        let last = if start.line == end.line && start.line < model.line_count() {
            start.line + 1
        } else {
            end.line
        };
        let mut joined = text(model, start.line);
        let mut added = 0;
        for line in start.line + 1..=last {
            let column = first_non_whitespace_column(model, line);
            if column == 0 {
                added = 0;
                continue;
            }
            let content = text(model, line).split_off(column - 1);
            added = content.len();
            match joined.last() {
                None => {}
                Some(&unit) if is_blank_unit(unit) => {
                    while joined
                        .last()
                        .is_some_and(|&u| crate::model::is_js_whitespace(u))
                    {
                        joined.pop();
                    }
                    joined.push(SPACE);
                }
                Some(_) => {
                    joined.push(SPACE);
                    added += 1;
                }
            }
            joined.extend(content);
        }
        let range = Range::new(at(start.line, 1), at(last, max_column(model, last)));
        if !range.is_empty() {
            let line = start.line - line_offset;
            let result = if selection.is_empty() {
                Selection::caret(at(line, joined.len() - added + 1))
            } else if start.line == end.line {
                Selection {
                    anchor: at(line, start.column),
                    active: at(line, end.column),
                }
            } else {
                let column = joined.len() as i64 - end_offset;
                Selection {
                    anchor: at(line, start.column),
                    active: at(line, column.max(0) as usize),
                }
            };
            edits.push(edit(range, joined));
            if intersect(range, primary.range()) {
                first_cursor = result;
            } else {
                cursors.push(result);
            }
        }
        line_offset += last - start.line;
    }
    cursors.insert(0, first_cursor);
    Edits {
        edits,
        cursors: Some(cursors),
    }
}

/// `editor.action.transpose`. A selection that is skipped leaves no command, so the commands after it run for the
/// cursors before theirs, as in Monaco.
pub(crate) fn transpose(model: &TextModel, selections: &[Selection]) -> Commands {
    let mut commands = Vec::new();
    for selection in selections.iter().filter(|s| s.is_empty()) {
        let caret = selection.active;
        let start = at(caret.line, caret.column.max(2) - 1);
        let line_end = caret.column >= max_column(model, caret.line);
        if line_end && caret.line == model.line_count() {
            continue;
        }
        let next = at(caret.line, caret.column + 1);
        let end = if line_end {
            at(caret.line + 1, 1)
        } else {
            next
        };
        let range = Range::new(start, end);
        let mut chars = model.value_in_range_units(range);
        chars.reverse();
        let command = CommandPlan::replace(edit(range, chars));
        commands.push(Some(if line_end {
            command
        } else {
            let selection = Selection::caret(next);
            CommandPlan {
                after: After::Tracked {
                    selection,
                    stickiness: tracked_stickiness(model, selection),
                    stays_put: false,
                },
                ..command
            }
        }));
    }
    commands
}

/// `editor.action.transposeLetters`, which moves whole characters. Skipped selections act as in `transpose`.
pub(crate) fn transpose_letters(model: &TextModel, selections: &[Selection]) -> Commands {
    let mut commands = Vec::new();
    for selection in selections.iter().filter(|s| s.is_empty()) {
        let Position { line, column } = selection.active;
        let last = max_column(model, line);
        if line == 1 && (column == 1 || (column == 2 && last == 2)) {
            continue;
        }
        let end = if column == last {
            selection.active
        } else {
            right_position(model, line, column)
        };
        let middle = left_position(model, end);
        let begin = left_position(model, middle);
        let mut chars = model.value_in_range_units(Range::new(middle, end));
        chars.extend(model.value_in_range_units(Range::new(begin, middle)));
        commands.push(Some(CommandPlan::replace(edit(
            Range::new(begin, end),
            chars,
        ))));
    }
    commands
}

/// `editor.action.moveCarretLeftAction` and `editor.action.moveCarretRightAction` (Monaco's spelling): the selected
/// text moves by one column.
pub(crate) fn move_caret(model: &TextModel, selections: &[Selection], left: bool) -> Commands {
    selections
        .iter()
        .map(|s| {
            let Range { start, end } = s.range();
            let line = start.line;
            let at_edge = if left {
                start.column == 1
            } else {
                end.column == max_column(model, line)
            };
            if line != end.line || s.is_empty() || at_edge {
                return None;
            }
            let (taken, target, first, last) = if left {
                let before = at(line, start.column - 1);
                (Range::new(before, start), end, before, end.column - 1)
            } else {
                let after = at(line, end.column + 1);
                let first = at(line, start.column + 1);
                (Range::new(end, after), start, first, end.column + 1)
            };
            let char = model.value_in_range_units(taken);
            Some(CommandPlan::untracked(
                vec![
                    edit(taken, Vec::new()),
                    edit(Range::new(target, target), char),
                ],
                After::Fixed(Selection {
                    anchor: first,
                    active: at(line, last),
                }),
            ))
        })
        .collect()
}

/// `InsertFinalNewLineCommand`: a line break at the end of the document.
pub(crate) fn insert_final_new_line(model: &TextModel, primary: Selection) -> Commands {
    let end = model.end_position();
    let eol = model.eol().as_str().encode_utf16().collect();
    let edits = vec![edit(Range::new(end, end), eol)];
    vec![Some(CommandPlan::tracking(model, edits, primary))]
}

/// The `transformTo…` commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Upper,
    Lower,
    Title,
    Snake,
    Camel,
    Pascal,
    Kebab,
}

/// `AbstractCaseAction`: each selection, or the word at each caret, changes its case.
pub(crate) fn change_case(
    model: &TextModel,
    separators: &WordSeparators,
    selections: &[Selection],
    case: Case,
    locale: &dyn Locale,
) -> Edits {
    let edits = selections
        .iter()
        .filter_map(|s| {
            let range = if s.is_empty() {
                let (start, end) = word_at_position(separators, model, s.active)?;
                Range::new(at(s.active.line, start), at(s.active.line, end))
            } else {
                s.range()
            };
            let text = transform(&model.value_in_range_units(range), case, locale);
            Some(edit(range, text))
        })
        .collect();
    Edits {
        edits,
        cursors: None,
    }
}

fn regex(pattern: &str, flags: &str) -> Regex {
    let pattern: Vec<u16> = pattern.encode_utf16().collect();
    Regex::new(&pattern, flags).expect("the pattern is fixed and valid")
}

/// `String.prototype.replace` with a global regular expression that never matches an empty text. The callback gets
/// each match.
fn replace_all(text: &[u16], regex: &Regex, replacement: impl Fn(&Match) -> Vec<u16>) -> Vec<u16> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(m) = regex.exec(text, from) {
        out.extend_from_slice(&text[from..m.start]);
        out.extend(replacement(&m));
        from = m.end;
    }
    out.extend_from_slice(&text[from..]);
    out
}

/// Joins the given groups of a match with `glue` after the first one.
fn glue_groups(text: &[u16], regex: &Regex, groups: (usize, usize), glue: char) -> Vec<u16> {
    replace_all(text, regex, |found| {
        let group =
            |i: usize| found.groups[i - 1].map_or(&[][..], |(start, end)| &text[start..end]);
        let mut out = group(groups.0).to_vec();
        out.push(glue as u16);
        out.extend_from_slice(group(groups.1));
        out
    })
}

fn upper_first(word: &[u16], locale: &dyn Locale) -> Vec<u16> {
    let (first, rest) = word.split_at(word.len().min(1));
    let mut out = locale.upper(first);
    out.extend_from_slice(rest);
    out
}

fn transform(text: &[u16], case: Case, locale: &dyn Locale) -> Vec<u16> {
    match case {
        Case::Upper => locale.upper(text),
        Case::Lower => locale.lower(text),
        Case::Title => {
            let lower = locale.lower(text);
            let boundary = regex(r"(^|[^\p{L}\p{N}']|((^|\P{L})'))\p{L}", "gmu");
            replace_all(&lower, &boundary, |m| locale.upper(&lower[m.start..m.end]))
        }
        Case::Snake => {
            let text = glue_groups(text, &regex(r"(\p{Ll})(\p{Lu})", "gmu"), (1, 2), '_');
            let single = regex(r"(\p{Lu}|\p{N})(\p{Lu}\p{Ll})", "gmu");
            locale.lower(&glue_groups(&text, &single, (1, 2), '_'))
        }
        Case::Kebab => {
            let text = glue_groups(text, &regex(r"(\S)(_)(\S)", "gm"), (1, 3), '-');
            let text = glue_groups(&text, &regex(r"(\p{Ll})(\p{Lu})", "gmu"), (1, 2), '-');
            let single = regex(r"(\p{Lu}|\p{N})(\p{Lu}\p{Ll})", "gmu");
            locale.lower(&glue_groups(&text, &single, (1, 2), '-'))
        }
        Case::Camel => {
            let several_lines = text.iter().any(|&u| u == NEWLINE || u == b'\r' as u16);
            let separator = |u: u16| {
                u == b'_' as u16
                    || u == b'-' as u16
                    || (!several_lines && crate::model::is_js_whitespace(u))
            };
            let mut words = split_runs(text, separator).into_iter();
            let first = words.next().unwrap_or_default();
            let start = regex(r"^(\p{Lu}[^\p{Lu}])", "gmu");
            let mut out = replace_all(&first, &start, |m| locale.lower(&first[m.start..m.end]));
            out.extend(words.flat_map(|word| upper_first(&word, locale)));
            out
        }
        Case::Pascal => {
            let all_upper = regex(r"^\p{Lu}+$", "mu");
            // A dot ends a word and stays.
            text.split_inclusive(|&u| u == b'.' as u16)
                .flat_map(|part| {
                    part.split(|&u| is_blank_unit(u) || u == b'_' as u16 || u == b'-' as u16)
                })
                .flat_map(|word| {
                    let word = upper_first(word, locale);
                    if word.len() > 1 && all_upper.test(&word, 0) {
                        let mut out = word[..1].to_vec();
                        out.extend(locale.lower(&word[1..]));
                        out
                    } else {
                        word
                    }
                })
                .collect()
        }
    }
}

/// `text.split(/[…]+/)`: the parts between the runs of separators.
fn split_runs(text: &[u16], separator: impl Fn(u16) -> bool) -> Vec<Vec<u16>> {
    let mut parts = vec![Vec::new()];
    let mut in_run = false;
    for &unit in text {
        if separator(unit) {
            if !in_run {
                parts.push(Vec::new());
            }
            in_run = true;
        } else {
            in_run = false;
            parts.last_mut().expect("there is a part").push(unit);
        }
    }
    parts
}
