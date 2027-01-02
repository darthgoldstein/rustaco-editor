//! Inserting a snippet and walking its tabstops
//! (`snippetController2.js`, `snippetSession.js`). The edit, the
//! decorations and the selections are applied by the caller.

use std::collections::HashMap;

use crate::suggest::{expand_snippet_at, Insertion};

/// `[startLine, startColumn, endLine, endColumn]`.
pub type Range4 = [i64; 4];

/// The wall clock a snippet's `CURRENT_*` variables read.
#[derive(Debug, Default, Clone, Copy)]
pub struct Clock {
    pub year: i64,
    /// 1 to 12.
    pub month: u32,
    pub date: u32,
    /// 0 is Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
    pub unix_millis: i64,
}

/// What a snippet's variables resolve from, apart from the cursor.
#[derive(Debug, Default)]
pub struct Surroundings {
    /// The model URI's label: its file system path for a `file` URI, its path otherwise.
    pub path: String,
    /// The URI's `fsPath`.
    pub fs_path: String,
    pub clipboard: Vec<u16>,
    /// `multiCursorPaste: 'spread'`.
    pub spread_clipboard: bool,
    pub clock: Clock,
    /// `Date.getTimezoneOffset`: the minutes UTC is ahead of the local time.
    pub timezone_offset: i64,
    pub timezone_name: String,
}

/// The comment tokens of the language at a cursor.
#[derive(Debug, Default)]
pub struct Comments {
    pub line: Option<Vec<u16>>,
    pub block_start: Option<Vec<u16>>,
    pub block_end: Option<Vec<u16>>,
}

/// One cursor the snippet is inserted at.
#[derive(Debug, Default)]
pub struct Cursor {
    pub selection: Range4,
    /// The selection's active end: `(line, column)`.
    pub position: (i64, i64),
    pub word: Vec<u16>,
    /// The selected text, or what was last typed over.
    pub selected: Vec<u16>,
    pub random: String,
    pub random_hex: String,
    pub uuid: String,
    pub comments: Comments,
}

const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

/// `dirname` of a POSIX path.
fn dirname(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/",
        Some(slash) => &trimmed[..slash],
        None if path.starts_with('/') => "/",
        None => ".",
    }
}

/// `basename` of a POSIX path.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rfind('/').map_or(trimmed, |slash| &trimmed[slash + 1..])
}

/// The variables that have a value at a cursor (`snippetVariables.js`). A name that is left out keeps
/// its default.
fn variables(
    around: &Surroundings,
    cursor: &Cursor,
    index: usize,
    count: usize,
    line: &[u16],
) -> HashMap<String, Vec<u16>> {
    let clock = around.clock;
    let filename = basename(&around.fs_path);
    let base = match filename.rfind('.') {
        Some(dot) if dot > 0 => &filename[..dot],
        _ => filename,
    };
    let (directory, directory_base) = if dirname(&around.fs_path) == "." {
        ("", "")
    } else {
        (dirname(&around.path), basename(dirname(&around.fs_path)))
    };
    let day = DAYS[clock.weekday as usize % 7];
    let month = MONTHS[(clock.month.max(1) as usize - 1) % 12];
    let text = |value: &str| value.encode_utf16().collect::<Vec<u16>>();
    let two = |value: u32| text(&format!("{value:02}"));
    let line_number = cursor.position.0;
    let offset = around.timezone_offset.unsigned_abs();
    let timezone = format!(
        "{}{:02}:{:02}",
        if around.timezone_offset > 0 { '-' } else { '+' },
        offset / 60,
        offset % 60
    );
    let mut out = HashMap::new();
    for (name, value) in [
        ("TM_CURRENT_LINE", line.to_vec()),
        ("TM_LINE_INDEX", text(&(line_number - 1).to_string())),
        ("TM_LINE_NUMBER", text(&line_number.to_string())),
        ("TM_FILENAME", text(filename)),
        ("TM_FILENAME_BASE", text(base)),
        ("TM_DIRECTORY", text(directory)),
        ("TM_DIRECTORY_BASE", text(directory_base)),
        ("TM_FILEPATH", text(&around.path)),
        ("RELATIVE_FILEPATH", text(&around.path)),
        // The standalone editor's workspace is one folder without a name.
        ("WORKSPACE_NAME", Vec::new()),
        ("WORKSPACE_FOLDER", text("/")),
        ("CURRENT_YEAR", text(&clock.year.to_string())),
        ("CURRENT_YEAR_SHORT", two((clock.year % 100) as u32)),
        ("CURRENT_MONTH", two(clock.month)),
        ("CURRENT_DATE", two(clock.date)),
        ("CURRENT_HOUR", two(clock.hour)),
        ("CURRENT_MINUTE", two(clock.minute)),
        ("CURRENT_SECOND", two(clock.second)),
        ("CURRENT_MILLISECOND", text(&format!("{:03}", clock.millisecond))),
        ("CURRENT_DAY_NAME", text(day)),
        ("CURRENT_DAY_NAME_SHORT", text(&day[..3])),
        ("CURRENT_MONTH_NAME", text(month)),
        ("CURRENT_MONTH_NAME_SHORT", text(&month[..3])),
        ("CURRENT_SECONDS_UNIX", text(&clock.unix_millis.div_euclid(1000).to_string())),
        ("CURRENT_MILLISECONDS_UNIX", text(&clock.unix_millis.to_string())),
        ("CURRENT_TIMEZONE_OFFSET", text(&timezone)),
        ("CURRENT_TIMEZONE_NAME", text(&around.timezone_name)),
        ("RANDOM", text(&cursor.random)),
        ("RANDOM_HEX", text(&cursor.random_hex)),
        ("UUID", text(&cursor.uuid)),
        ("CURSOR_INDEX", text(&index.to_string())),
        ("CURSOR_NUMBER", text(&(index + 1).to_string())),
    ] {
        out.insert(name.to_string(), value);
    }
    // These have no value where there is nothing to give.
    let clipboard = clipboard_for(around, index, count);
    for (name, value) in [
        ("SELECTION", Some(cursor.selected.clone())),
        ("TM_SELECTED_TEXT", Some(cursor.selected.clone())),
        ("TM_CURRENT_WORD", Some(cursor.word.clone())),
        ("CLIPBOARD", clipboard),
        ("LINE_COMMENT", cursor.comments.line.clone()),
        ("BLOCK_COMMENT_START", cursor.comments.block_start.clone()),
        ("BLOCK_COMMENT_END", cursor.comments.block_end.clone()),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            out.insert(name.to_string(), value);
        }
    }
    out
}

/// The clipboard text one cursor gets: with `spread`, a line each when there are as many as cursors.
fn clipboard_for(around: &Surroundings, index: usize, count: usize) -> Option<Vec<u16>> {
    let text = &around.clipboard;
    if text.is_empty() {
        return None;
    }
    if around.spread_clipboard {
        let lines: Vec<&[u16]> = text
            .split(|&unit| unit == 10 || unit == 13)
            .filter(|line| !line.iter().all(|&unit| is_space(unit)))
            .collect();
        if lines.len() == count {
            return Some(lines[index].to_vec());
        }
    }
    Some(text.clone())
}

/// `\s` in a JavaScript pattern.
fn is_space(unit: u16) -> bool {
    matches!(
        unit,
        9..=13 | 32 | 160 | 5760 | 8192..=8202 | 8232 | 8233 | 8239 | 8287 | 12288 | 65279
    )
}

fn leading_space(text: &[u16]) -> usize {
    text.iter().take_while(|&&unit| is_space(unit)).count()
}

fn lines(text: &[u16]) -> Vec<&[u16]> {
    text.split(|&unit| unit == u16::from(b'\n')).collect()
}

/// The range of `text[from..to]` once `text` is inserted at `start`.
pub fn offset_range(start: (i64, i64), text: &[u16], from: usize, to: usize) -> Range4 {
    let at = |offset: usize| {
        let before = lines(&text[..offset.min(text.len())]);
        match before.as_slice() {
            [only] => (start.0, start.1 + only.len() as i64),
            [.., last] => (start.0 + before.len() as i64 - 1, last.len() as i64 + 1),
            [] => start,
        }
    };
    let (from, to) = (at(from), at(to));
    [from.0, from.1, to.0, to.1]
}

/// One edit of the insertion.
#[derive(Debug)]
pub struct Edit {
    pub range: Range4,
    pub text: Vec<u16>,
}

/// One placeholder decoration.
#[derive(Debug, PartialEq, Eq)]
pub struct Mark {
    pub range: Range4,
    /// The final tabstop's class.
    pub finish: bool,
    /// The marks of the placeholders this one is nested in.
    pub enclosing: Vec<usize>,
}

/// The tabstops of one index, as positions in the marks.
#[derive(Debug)]
pub struct Group {
    pub index: u32,
    pub marks: Vec<usize>,
    pub choice: Option<Vec<Vec<u16>>>,
}

/// What inserting a snippet does.
#[derive(Debug)]
pub struct Plan {
    pub edits: Vec<Edit>,
    /// The selections after the edit.
    pub selections: Vec<Range4>,
    /// No tabstop to visit: nothing to walk.
    pub trivial: bool,
    /// The placeholders of every cursor's insertion, which are tracked.
    pub marks: Vec<Mark>,
}

/// Where the tabstops of `index` come in the walk: `$0` last.
fn order(index: u32) -> u64 {
    if index == 0 {
        u64::MAX
    } else {
        u64::from(index)
    }
}

/// The column of a line's first character that is not a space or a tab, or 0.
fn first_non_blank(line: &[u16]) -> usize {
    line.iter().position(|&c| c != 9 && c != 32).map_or(0, |at| at + 1)
}

/// `adjustSelection`: the range around the cursor that `before` and `after` reach, or its selection.
fn reach(cursor: &Cursor, before: i64, after: i64, length: i64) -> Range4 {
    if before == 0 && after == 0 {
        return cursor.selection;
    }
    let (line, column) = cursor.position;
    let clamp = |column: i64| column.clamp(1, length + 1);
    [line, clamp(column - before), line, clamp(column + after)]
}

/// Where a position ends up after the replacements before it: `old` and `new` are where the last one
/// ended before and after.
fn shifted(at: (i64, i64), old: (i64, i64), new: (i64, i64)) -> (i64, i64) {
    if at.0 == old.0 {
        (new.0, new.1 + at.1 - old.1)
    } else {
        (at.0 + new.0 - old.0, at.1)
    }
}

/// `overwrite` is how much to replace before and after each cursor;
/// `line_of` gives a line's text and `normalize` is the model's
/// `normalizeIndentation`.
#[allow(clippy::too_many_arguments)]
pub fn insert(
    template: &[u16],
    cursors: &[Cursor],
    around: &Surroundings,
    overwrite: (i64, i64),
    adjust_whitespace: bool,
    line_of: impl Fn(i64) -> Vec<u16>,
    normalize: impl Fn(&[u16]) -> Vec<u16>,
) -> (Plan, Vec<Group>) {
    let (before, after) = overwrite;
    let text_of = |range: Range4| {
        let line = line_of(range[0]);
        let from = ((range[1] - 1).max(0) as usize).min(line.len());
        let to = ((range[3] - 1).max(0) as usize).min(line.len()).max(from);
        line[from..to].to_vec()
    };
    let around_cursor = |cursor: &Cursor, before, after| {
        reach(cursor, before, after, line_of(cursor.position.0).len() as i64)
    };
    // A further cursor is widened only where it has the text that the first one replaces.
    let first_before = cursors
        .first()
        .map(|cursor| text_of(around_cursor(cursor, before, 0)));
    let first_after = cursors
        .first()
        .map(|cursor| text_of(around_cursor(cursor, 0, after)));
    let first_indent = cursors
        .first()
        .map(|cursor| first_non_blank(&line_of(cursor.position.0)));

    let mut edits = Vec::new();
    let mut expanded_at = Vec::new();
    for (index, cursor) in cursors.iter().enumerate() {
        let mut from = around_cursor(cursor, before, 0);
        let mut to = around_cursor(cursor, 0, after);
        if first_before.as_ref() != Some(&text_of(from)) {
            from = cursor.selection;
        }
        if first_after.as_ref() != Some(&text_of(to)) {
            to = cursor.selection;
        }
        let range = [from[0], from[1], to[2], to[3]];
        let line = line_of(cursor.position.0);
        let values = variables(around, cursor, index, cursors.len(), &line);
        let into = line_of(range[0]);
        let head = &into[..((range[1] - 1).max(0) as usize).min(into.len())];
        let adjust = adjust_whitespace
            || (index > 0 && first_indent != Some(first_non_blank(&line)));
        let expanded = expand_snippet_at(
            template,
            &values,
            Some(&Insertion {
                leading: &head[..leading_space(head)],
                adjust,
                normalize: &normalize,
            }),
        );
        edits.push(Edit { range, text: expanded.text.clone() });
        expanded_at.push(expanded);
    }

    // Where each insertion starts once those before it are in.
    let mut order_of: Vec<usize> = (0..edits.len()).collect();
    order_of.sort_by_key(|&i| edits[i].range);
    let mut starts = vec![(0, 0); edits.len()];
    let (mut old_end, mut new_end) = ((0, 0), (0, 0));
    for i in order_of {
        let range = edits[i].range;
        let start = shifted((range[0], range[1]), old_end, new_end);
        let end = offset_range(start, &edits[i].text, edits[i].text.len(), edits[i].text.len());
        starts[i] = start;
        old_end = (range[2], range[3]);
        new_end = (end[0], end[1]);
    }

    let mut marks = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for (start, expanded) in starts.iter().zip(&expanded_at) {
        // This insertion's marks, by index and where each starts.
        let mut own: Vec<(u32, usize, usize)> = Vec::new();
        for placeholder in &expanded.placeholders {
            let group = match groups.iter().position(|g| g.index == placeholder.index) {
                Some(found) => &mut groups[found],
                None => {
                    groups.push(Group {
                        index: placeholder.index,
                        marks: Vec::new(),
                        choice: None,
                    });
                    groups.last_mut().expect("just pushed")
                }
            };
            let enclosing: Vec<usize> = placeholder
                .within
                .iter()
                .filter_map(|&(index, at)| {
                    own.iter()
                        .find(|&&(i, from, _)| i == index && from == at)
                        .map(|&(_, _, mark)| mark)
                })
                .collect();
            for &(from, to) in &placeholder.ranges {
                own.push((placeholder.index, from, marks.len()));
                group.marks.push(marks.len());
                marks.push(Mark {
                    range: offset_range(*start, &expanded.text, from, to),
                    finish: placeholder.index == 0,
                    enclosing: enclosing.clone(),
                });
            }
            if placeholder.choice.is_some() {
                group.choice.clone_from(&placeholder.choice);
            }
        }
    }
    groups.sort_by_key(|group| order(group.index));
    let selections = match groups.first() {
        Some(first) => first.marks.iter().map(|&mark| marks[mark].range).collect(),
        None => starts
            .iter()
            .zip(&expanded_at)
            .map(|(start, e)| offset_range(*start, &e.text, e.text.len(), e.text.len()))
            .collect(),
    };
    let only_final_at_end = expanded_at.iter().all(|expanded| {
        expanded.placeholders.iter().all(|placeholder| {
            placeholder.index == 0
                && placeholder.ranges.iter().all(|&(_, to)| to == expanded.text.len())
        })
    });
    let trivial = only_final_at_end && after == 0;
    (Plan { edits, selections, trivial, marks }, groups)
}

/// Where a move through the tabstops lands.
#[derive(Debug, PartialEq, Eq)]
pub enum Move {
    /// Select the group at this place. `finish` ends the session: the
    /// final tabstop, reached by moving forward.
    To { group: usize, finish: bool },
    /// Past the last one going forward ends the session.
    Past { cancel: bool },
}

/// The walk through one inserted snippet.
#[derive(Debug)]
pub struct Walk {
    groups: Vec<Group>,
    at: i64,
    version: i64,
}

impl Walk {
    /// `version` is the model's after the insertion.
    pub fn new(groups: Vec<Group>, version: i64) -> Walk {
        Walk { groups, at: -1, version }
    }

    pub fn set_version(&mut self, version: i64) {
        self.version = version;
    }

    pub fn group(&self, at: usize) -> Option<&Group> {
        self.groups.get(at)
    }

    /// The group the cursor was last moved to.
    pub fn current(&self) -> Option<&Group> {
        usize::try_from(self.at).ok().and_then(|at| self.groups.get(at))
    }

    /// Whether a tabstop follows the current one (`hasNextTabstop`).
    pub fn has_next(&self) -> bool {
        self.at + 1 < self.groups.len() as i64
    }

    /// Whether a tabstop precedes the current one (`hasPrevTabstop`).
    pub fn has_prev(&self) -> bool {
        self.at > 0
    }

    pub fn step(&mut self, delta: i64) -> Move {
        let index = self.at + delta;
        match usize::try_from(index).ok().and_then(|i| self.groups.get(i).map(|g| (i, g.index))) {
            Some((group, tabstop)) => {
                self.at = index;
                let last = group == self.groups.len() - 1;
                let finish = delta > 0 && self.groups.len() > 1 && last && tabstop == 0;
                Move::To { group, finish }
            }
            None => Move::Past { cancel: delta > 0 },
        }
    }

    /// A change to the model ends the walk on a reload, or an undo
    /// back past the insertion.
    pub fn ends_on_change(&self, flush: bool, undoing: bool, version: i64) -> bool {
        flush || (undoing && version < self.version)
    }
}

/// Whether the cursor is still in one of the current tabstop's ranges.
pub fn cursor_inside(ranges: &[Range4], line: i64, column: i64) -> bool {
    ranges.iter().any(|&[start_line, start_column, end_line, end_column]| {
        let contains = line >= start_line
            && line <= end_line
            && !(line == start_line && column < start_column)
            && !(line == end_line && column > end_column);
        contains || (start_line == line && column >= start_column && column <= end_column)
    })
}

/// The choice list's `(filterText, sortText)` per option: with the
/// current text one of the options, each filter text starts with it so
/// that every option stays listed.
pub fn choice_keys(options: &[Vec<u16>], current: &[u16]) -> Vec<(Vec<u16>, Vec<u16>)> {
    let prefixed = options.iter().any(|option| option == current);
    options
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let filter = if prefixed {
                [current, &[u16::from(b'_')], option].concat()
            } else {
                option.clone()
            };
            (filter, vec![u16::from(b'a'); index + 1])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn run(template: &str, line: &str, column: i64) -> (Plan, Vec<Group>) {
        let cursor = Cursor {
            selection: [1, column, 1, column],
            position: (1, column),
            ..Default::default()
        };
        let path = String::from("/a/b/c.test.ts");
        let around = Surroundings { fs_path: path.clone(), path, ..Default::default() };
        let line = units(line);
        insert(
            &units(template),
            &[cursor],
            &around,
            (0, 0),
            true,
            |_| line.clone(),
            |text| text.to_vec(),
        )
    }

    #[test]
    fn inserts_with_indentation_and_walks() {
        let (plan, groups) = run("if (${1:x}) {\n\t$0\n}", "  ", 3);
        assert_eq!(plan.edits[0].text, units("if (x) {\n  \t\n  }"));
        assert_eq!(plan.selections, [[1, 7, 1, 8]]);
        assert!(!plan.trivial);
        assert_eq!(plan.marks[1], Mark { range: [2, 4, 2, 4], finish: true, enclosing: Vec::new() });
        let mut walk = Walk::new(groups, 5);
        assert_eq!(walk.step(1), Move::To { group: 0, finish: false });
        assert_eq!(walk.step(1), Move::To { group: 1, finish: true });
        assert_eq!(walk.step(1), Move::Past { cancel: true });
        assert_eq!(walk.step(-1), Move::To { group: 0, finish: false });
        assert_eq!(walk.step(-1), Move::Past { cancel: false });
        assert!(walk.ends_on_change(false, true, 4) && !walk.ends_on_change(false, true, 5));
    }

    #[test]
    fn variables_and_trivial_snippets() {
        let (plan, groups) =
            run("$TM_FILENAME_BASE $TM_DIRECTORY_BASE $CURRENT_DAY_NAME_SHORT", "", 1);
        assert_eq!(plan.edits[0].text, units("c.test b Sun"));
        assert!(plan.trivial && groups.is_empty());
        assert_eq!(plan.selections, [[1, 13, 1, 13]]);
    }

    #[test]
    fn choices_and_containment() {
        let options = [units("a"), units("b")];
        assert_eq!(choice_keys(&options, &units("b"))[0].0, units("b_a"));
        assert_eq!(choice_keys(&options, &units("c"))[1], (units("b"), units("aa")));
        assert!(cursor_inside(&[[1, 2, 2, 3]], 2, 1));
        assert!(!cursor_inside(&[[1, 2, 2, 3]], 2, 4));
    }
}
