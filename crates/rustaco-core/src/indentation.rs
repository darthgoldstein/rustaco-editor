//! Monaco's indentation guesser (`model/indentationGuesser.js`): from the first 10,000 lines, whether the
//! document is indented with spaces or tabs, and with how many spaces.

use crate::model::TextModel;

/// Monaco's `SpacesDiffResult`.
struct SpacesDiff {
    spaces_diff: usize,
    looks_like_alignment: bool,
}

const SPACE: u16 = 32;
const TAB: u16 = 9;
const COMMA: u16 = 44;

/// Monaco's `spacesDiff(a, aLength, b, bLength, result)`. `a` and `b` are whole lines; the lengths are the
/// indentation lengths the caller found.
fn spaces_diff(a: &[u16], a_length: usize, b: &[u16], b_length: usize) -> SpacesDiff {
    let mut result = SpacesDiff {
        spaces_diff: 0,
        looks_like_alignment: false,
    };
    let mut i = 0;
    while i < a_length && i < b_length {
        if a.get(i) != b.get(i) {
            break;
        }
        i += 1;
    }
    let mut a_spaces: usize = 0;
    let mut a_tabs: usize = 0;
    for &c in a.iter().take(a_length).skip(i) {
        if c == SPACE {
            a_spaces += 1;
        } else {
            a_tabs += 1;
        }
    }
    let mut b_spaces: usize = 0;
    let mut b_tabs: usize = 0;
    for &c in b.iter().take(b_length).skip(i) {
        if c == SPACE {
            b_spaces += 1;
        } else {
            b_tabs += 1;
        }
    }
    if (a_spaces > 0 && a_tabs > 0) || (b_spaces > 0 && b_tabs > 0) {
        return result;
    }
    let tabs_diff = a_tabs.abs_diff(b_tabs);
    let spaces_diff = a_spaces.abs_diff(b_spaces);
    if tabs_diff == 0 {
        // A difference that comes from alignment is not a hint.
        result.spaces_diff = spaces_diff;
        if spaces_diff > 0
            && b_spaces >= 1
            && b_spaces - 1 < a.len()
            && b_spaces < b.len()
            && b.get(b_spaces) != Some(&SPACE)
            && a.get(b_spaces - 1) == Some(&SPACE)
            && a.last() == Some(&COMMA)
        {
            result.looks_like_alignment = true;
        }
        return result;
    }
    if spaces_diff.is_multiple_of(tabs_diff) {
        result.spaces_diff = spaces_diff / tabs_diff;
    }
    result
}

/// Monaco's `guessIndentation(source, defaultTabSize, defaultInsertSpaces)`: `(insertSpaces, tabSize)`.
pub fn guess_indentation(
    model: &TextModel,
    default_tab_size: i64,
    default_insert_spaces: bool,
) -> (bool, i64) {
    let lines_count = model.line_count().min(10_000);
    let mut lines_indented_with_tabs = 0usize;
    let mut lines_indented_with_spaces = 0usize;
    let mut previous_line: Vec<u16> = Vec::new();
    let mut previous_indentation = 0usize;
    const ALLOWED_TAB_SIZE_GUESSES: [usize; 7] = [2, 4, 6, 8, 3, 5, 7];
    const MAX_ALLOWED_TAB_SIZE_GUESS: usize = 8;
    let mut spaces_diff_count = [0usize; 9];
    for line_number in 1..=lines_count {
        let line = model.line_content_units(line_number).unwrap_or_default();
        let mut has_content = false;
        let mut indentation = 0usize;
        let mut spaces = 0usize;
        let mut tabs = 0usize;
        for (j, &c) in line.iter().enumerate() {
            if c == TAB {
                tabs += 1;
            } else if c == SPACE {
                spaces += 1;
            } else {
                has_content = true;
                indentation = j;
                break;
            }
        }
        if !has_content {
            continue;
        }
        if tabs > 0 {
            lines_indented_with_tabs += 1;
        } else if spaces > 1 {
            lines_indented_with_spaces += 1;
        }
        let diff = spaces_diff(&previous_line, previous_indentation, &line, indentation);
        if diff.looks_like_alignment
            && !(default_insert_spaces && default_tab_size == diff.spaces_diff as i64)
        {
            continue;
        }
        if diff.spaces_diff <= MAX_ALLOWED_TAB_SIZE_GUESS {
            spaces_diff_count[diff.spaces_diff] += 1;
        }
        previous_line = line;
        previous_indentation = indentation;
    }
    let mut insert_spaces = default_insert_spaces;
    if lines_indented_with_tabs != lines_indented_with_spaces {
        insert_spaces = lines_indented_with_tabs < lines_indented_with_spaces;
    }
    let mut tab_size = default_tab_size;
    if insert_spaces {
        let mut score = 0;
        for &possible in &ALLOWED_TAB_SIZE_GUESSES {
            let possible_score = spaces_diff_count[possible];
            if possible_score > score {
                score = possible_score;
                tab_size = possible as i64;
            }
        }
        // 2 wins over 4 only with at least two thirds of the occurrences of 4.
        if tab_size == 4
            && spaces_diff_count[4] > 0
            && spaces_diff_count[2] > 0
            && spaces_diff_count[2] * 3 >= spaces_diff_count[4] * 2
        {
            tab_size = 2;
        }
    }
    (insert_spaces, tab_size)
}
