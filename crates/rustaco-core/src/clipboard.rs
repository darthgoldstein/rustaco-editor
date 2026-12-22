//! Cut and copy, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorDeleteOperations.js` (`DeleteOperations.cut`)
//! - `common/viewModel/viewModelImpl.js` (`getPlainTextToCopy`)
//! - `browser/controller/editContext/clipboardUtils.js` (`getDataToCopy`), without its HTML text

use crate::cursor::CursorConfig;
use crate::edit_ops::CommandPlan;
use crate::model::{Edit, Eol, TextModel};
use crate::position::{Position, Range, Selection};

const CR: u16 = 0x0D;
const LF: u16 = 0x0A;

/// What a copy puts on the clipboard (`dataToCopy`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyData {
    pub text: Vec<u16>,
    /// One text per copied range, when that is not exactly one.
    pub multicursor_text: Option<Vec<Vec<u16>>>,
    /// The text is the line of a single caret.
    pub is_from_empty_selection: bool,
    /// The selections are a column selection.
    pub is_block: bool,
}

/// The selections in the order of the document. A `cut` compares starts with ends and a copy compares starts, which
/// is the same order for the selections of an editor: they do not overlap.
fn in_order(selections: &[Selection]) -> Vec<Selection> {
    let mut sorted = selections.to_vec();
    sorted.sort_by_key(|s| (s.range().start, s.range().end));
    sorted
}

/// `DeleteOperations.cut`: the selected text goes, and with `emptySelectionClipboard` a caret takes its line. Plan `i`
/// belongs to the `i`th selection in the order of the document.
pub(crate) fn cut_plans(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
) -> Vec<Option<CommandPlan>> {
    let mut last_cut: Option<Range> = None;
    let mut line_range = |line: usize| {
        let end = Position::new(line, model.line_max_column(line).unwrap_or(1));
        let range = if line < model.line_count() {
            Range::new(Position::new(line, 1), Position::new(line + 1, 1))
        } else if line > 1 && last_cut.is_none_or(|r| r.end.line != line) {
            let previous = model.line_max_column(line - 1).unwrap_or(1);
            Range::new(Position::new(line - 1, previous), end)
        } else {
            Range::new(Position::new(line, 1), end)
        };
        last_cut = Some(range);
        range
    };
    let plan = |selection: &Selection| {
        let range = if !selection.is_empty() {
            selection.range()
        } else if config.empty_selection_clipboard {
            line_range(selection.active.line)
        } else {
            return None;
        };
        (range.start != range.end).then(|| {
            CommandPlan::replace(Edit {
                range,
                text: Vec::new(),
                auto_whitespace: false,
                force_move_markers: false,
            })
        })
    };
    in_order(selections).iter().map(plan).collect()
}

/// `getDataToCopy`. With `force_crlf`, as on Windows, the line breaks of the copied text are CRLF.
pub(crate) fn copy_data(
    model: &TextModel,
    config: &CursorConfig,
    selections: &[Selection],
    is_block: bool,
    force_crlf: bool,
) -> CopyData {
    let eol: Vec<u16> = model.eol().as_str().encode_utf16().collect();
    let line_break = if force_crlf {
        vec![CR, LF]
    } else {
        eol.clone()
    };
    let value = |range: Range| {
        let text = model.value_in_range_units(range);
        if force_crlf && model.eol() != Eol::CrLf {
            with_crlf(&text)
        } else {
            text
        }
    };
    let mut texts = Vec::new();
    let mut previous_line = 0;
    for selection in in_order(selections) {
        let range = selection.range();
        if !selection.is_empty() {
            texts.push(value(range));
        } else if config.empty_selection_clipboard && range.start.line != previous_line {
            let line = range.start.line;
            let end = Position::new(line, model.line_max_column(line).unwrap_or(1));
            let mut text = value(Range::new(Position::new(line, 1), end));
            text.extend_from_slice(&line_break);
            texts.push(text);
        }
        previous_line = range.start.line;
    }
    let single = matches!(selections, [s] if s.is_empty());
    CopyData {
        text: texts.join(&eol[..]),
        multicursor_text: (texts.len() > 1).then_some(texts),
        is_from_empty_selection: config.empty_selection_clipboard && single,
        is_block,
    }
}

/// `text.replace(/\r\n|\r|\n/g, '\r\n')`.
fn with_crlf(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    for (i, &unit) in text.iter().enumerate() {
        match unit {
            CR => out.extend([CR, LF]),
            LF if i > 0 && text[i - 1] == CR => {}
            LF => out.extend([CR, LF]),
            _ => out.push(unit),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;
    use crate::position::{Position, Selection};

    #[test]
    fn a_caret_on_the_last_line_cuts_the_line_break_before_it() {
        let mut editor = Editor::new("one\ntwo");
        editor.set_selections(&[Selection::caret(Position::new(2, 2))]);
        let copied = editor.copy_data(false);
        assert_eq!(String::from_utf16_lossy(&copied.text), "two\n");
        assert!(copied.is_from_empty_selection && copied.multicursor_text.is_none());
        editor.cut().unwrap();
        assert_eq!(editor.model().value(), "one");
    }
}
