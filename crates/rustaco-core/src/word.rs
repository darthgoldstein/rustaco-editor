//! Word movement, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorWordOperations.js` (`WordOperations`, `WordPartOperations`)
//! - `common/core/wordCharacterClassifier.js` and `common/core/wordHelper.js` (character classes)
//! - `contrib/wordOperations/browser/wordOperations.js` and `contrib/wordPartOperations/browser/`
//!   (the `cursorWord*` and `cursorWordPart*` commands)
//!
//! Only the default `wordSegmenterLocales` (empty) path is ported. Monaco then never calls
//! `Intl.Segmenter`, so word boundaries come from the character classes below. A non-empty
//! `wordSegmenterLocales` depends on the platform's ICU segmenter and is not ported.

use crate::model::TextModel;
use crate::position::Position;

/// `wordHelper.js` `USUAL_WORD_SEPARATORS`: the default `wordSeparators` option.
pub const USUAL_WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

/// `WordCharacterClass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Regular,
    Whitespace,
    WordSeparator,
}

/// `WordType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordType {
    None,
    Regular,
    Separator,
}

/// `WordNavigationType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordNavigation {
    WordStart,
    WordStartFast,
    WordEnd,
    WordAccessibility,
}

/// `WordCharacterClassifier` without the Intl segmenter. Whitespace is space and tab, separators are the
/// characters of `wordSeparators`, and everything else is a regular character. Only ASCII can be a separator
/// or whitespace, so non-ASCII code units are always regular, as in Monaco.
#[derive(Debug, Clone)]
pub struct WordSeparators {
    separators: Vec<u16>,
}

impl WordSeparators {
    pub fn new(word_separators: &str) -> Self {
        Self {
            separators: word_separators.encode_utf16().collect(),
        }
    }

    /// Whether a code unit is a regular word character: neither whitespace nor a separator.
    pub(crate) fn is_regular(&self, code: u16) -> bool {
        matches!(self.class(code), CharClass::Regular)
    }

    fn class(&self, code: u16) -> CharClass {
        if code == 32 || code == 9 {
            CharClass::Whitespace
        } else if self.separators.contains(&code) {
            CharClass::WordSeparator
        } else {
            CharClass::Regular
        }
    }
}

/// A word found on a line, as `WordOperations._createWord`: `start` and `end` are 0-based code-unit
/// indices, and `next_char_class` is the class of the character that ended the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Word {
    start: isize,
    end: isize,
    word_type: WordType,
    next_char_class: CharClass,
}

/// The character at `index`, or `None` outside the line (JavaScript's `NaN`, which classifies as regular).
fn unit_at(line: &[u16], index: isize) -> Option<u16> {
    if index < 0 {
        None
    } else {
        line.get(index as usize).copied()
    }
}

fn class_at(sep: &WordSeparators, line: &[u16], index: isize) -> CharClass {
    unit_at(line, index).map_or(CharClass::Regular, |c| sep.class(c))
}

fn find_end_of_word(
    sep: &WordSeparators,
    line: &[u16],
    word_type: WordType,
    start: isize,
) -> isize {
    let len = line.len() as isize;
    let mut ch = start;
    while ch < len {
        let class = class_at(sep, line, ch);
        if class == CharClass::Whitespace
            || (word_type == WordType::Regular && class == CharClass::WordSeparator)
            || (word_type == WordType::Separator && class == CharClass::Regular)
        {
            return ch;
        }
        ch += 1;
    }
    len
}

fn find_start_of_word(
    sep: &WordSeparators,
    line: &[u16],
    word_type: WordType,
    start: isize,
) -> isize {
    let mut ch = start;
    while ch >= 0 {
        let class = class_at(sep, line, ch);
        if class == CharClass::Whitespace
            || (word_type == WordType::Regular && class == CharClass::WordSeparator)
            || (word_type == WordType::Separator && class == CharClass::Regular)
        {
            return ch + 1;
        }
        ch -= 1;
    }
    0
}

/// `WordOperations._doFindPreviousWordOnLine`.
fn find_previous_word_on_line(
    sep: &WordSeparators,
    line: &[u16],
    position: Position,
) -> Option<Word> {
    let mut word_type = WordType::None;
    let mut ch = position.column as isize - 2;
    while ch >= 0 {
        let class = class_at(sep, line, ch);
        match class {
            CharClass::Regular => {
                if word_type == WordType::Separator {
                    return Some(make_word(sep, line, word_type, class, ch + 1));
                }
                word_type = WordType::Regular;
            }
            CharClass::WordSeparator => {
                if word_type == WordType::Regular {
                    return Some(make_word(sep, line, word_type, class, ch + 1));
                }
                word_type = WordType::Separator;
            }
            CharClass::Whitespace => {
                if word_type != WordType::None {
                    return Some(make_word(sep, line, word_type, class, ch + 1));
                }
            }
        }
        ch -= 1;
    }
    if word_type != WordType::None {
        return Some(Word {
            start: 0,
            end: find_end_of_word(sep, line, word_type, 0),
            word_type,
            next_char_class: CharClass::Whitespace,
        });
    }
    None
}

/// A word that starts at `start` and ends where `find_end_of_word` says.
fn make_word(
    sep: &WordSeparators,
    line: &[u16],
    word_type: WordType,
    next_char_class: CharClass,
    start: isize,
) -> Word {
    Word {
        start,
        end: find_end_of_word(sep, line, word_type, start),
        word_type,
        next_char_class,
    }
}

/// `WordOperations._doFindNextWordOnLine`.
fn find_next_word_on_line(sep: &WordSeparators, line: &[u16], position: Position) -> Option<Word> {
    let mut word_type = WordType::None;
    let len = line.len() as isize;
    let mut ch = position.column as isize - 1;
    while ch < len {
        let class = class_at(sep, line, ch);
        match class {
            CharClass::Regular => {
                if word_type == WordType::Separator {
                    return Some(Word {
                        start: find_start_of_word(sep, line, word_type, ch - 1),
                        end: ch,
                        word_type,
                        next_char_class: class,
                    });
                }
                word_type = WordType::Regular;
            }
            CharClass::WordSeparator => {
                if word_type == WordType::Regular {
                    return Some(Word {
                        start: find_start_of_word(sep, line, word_type, ch - 1),
                        end: ch,
                        word_type,
                        next_char_class: class,
                    });
                }
                word_type = WordType::Separator;
            }
            CharClass::Whitespace => {
                if word_type != WordType::None {
                    return Some(Word {
                        start: find_start_of_word(sep, line, word_type, ch - 1),
                        end: ch,
                        word_type,
                        next_char_class: class,
                    });
                }
            }
        }
        ch += 1;
    }
    if word_type != WordType::None {
        return Some(Word {
            start: find_start_of_word(sep, line, word_type, len - 1),
            end: len,
            word_type,
            next_char_class: CharClass::Whitespace,
        });
    }
    None
}

fn line_of(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

fn max_column(model: &TextModel, line: usize) -> usize {
    model.line_max_column(line).unwrap_or(1)
}

fn find_previous_word(sep: &WordSeparators, model: &TextModel, p: Position) -> Option<Word> {
    find_previous_word_on_line(sep, &line_of(model, p.line), p)
}

fn find_next_word(sep: &WordSeparators, model: &TextModel, p: Position) -> Option<Word> {
    find_next_word_on_line(sep, &line_of(model, p.line), p)
}

/// `WordOperations.moveWordLeft`.
pub fn move_word_left(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    navigation: WordNavigation,
    has_multicursor: bool,
) -> Position {
    let mut line = position.line;
    let mut column = position.column;
    if column == 1 && line > 1 {
        line -= 1;
        column = max_column(model, line);
    }
    let mut prev = find_previous_word(sep, model, Position::new(line, column));
    match navigation {
        WordNavigation::WordStart => {
            return Position::new(line, prev.map_or(1, |w| w.start as usize + 1));
        }
        WordNavigation::WordStartFast => {
            // Avoid having several cursors stop at different places when they move to a word start.
            if !has_multicursor {
                if let Some(w) = prev {
                    if w.word_type == WordType::Separator
                        && w.end - w.start == 1
                        && w.next_char_class == CharClass::Regular
                    {
                        prev = find_previous_word(
                            sep,
                            model,
                            Position::new(line, w.start as usize + 1),
                        );
                    }
                }
            }
            return Position::new(line, prev.map_or(1, |w| w.start as usize + 1));
        }
        WordNavigation::WordAccessibility => {
            while let Some(w) = prev {
                if w.word_type != WordType::Separator {
                    break;
                }
                prev = find_previous_word(sep, model, Position::new(line, w.start as usize + 1));
            }
            return Position::new(line, prev.map_or(1, |w| w.start as usize + 1));
        }
        WordNavigation::WordEnd => {}
    }
    if let Some(w) = prev {
        if column as isize <= w.end + 1 {
            prev = find_previous_word(sep, model, Position::new(line, w.start as usize + 1));
        }
    }
    Position::new(line, prev.map_or(1, |w| w.end as usize + 1))
}

/// `WordOperations.moveWordRight`.
pub fn move_word_right(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    navigation: WordNavigation,
) -> Position {
    let mut line = position.line;
    let mut column = position.column;
    let mut moved_down = false;
    if column == max_column(model, line) && line < model.line_count() {
        moved_down = true;
        line += 1;
        column = 1;
    }
    let mut next = find_next_word(sep, model, Position::new(line, column));
    match navigation {
        WordNavigation::WordEnd => {
            if let Some(w) = next {
                if w.word_type == WordType::Separator
                    && w.end - w.start == 1
                    && w.next_char_class == CharClass::Regular
                {
                    next = find_next_word(sep, model, Position::new(line, w.end as usize + 1));
                }
            }
            column = match next {
                Some(w) => w.end as usize + 1,
                None => max_column(model, line),
            };
        }
        WordNavigation::WordAccessibility => {
            if moved_down {
                column = 0;
            }
            while let Some(w) = next {
                if !(w.word_type == WordType::Separator || w.start < column as isize) {
                    break;
                }
                next = find_next_word(sep, model, Position::new(line, w.end as usize + 1));
            }
            column = match next {
                Some(w) => w.start as usize + 1,
                None => max_column(model, line),
            };
        }
        WordNavigation::WordStart | WordNavigation::WordStartFast => {
            if let Some(w) = next {
                if !moved_down && column as isize > w.start {
                    next = find_next_word(sep, model, Position::new(line, w.end as usize + 1));
                }
            }
            column = match next {
                Some(w) => w.start as usize + 1,
                None => max_column(model, line),
            };
        }
    }
    Position::new(line, column)
}

fn is_lower_ascii(c: Option<u16>) -> bool {
    matches!(c, Some(97..=122))
}

fn is_upper_ascii(c: Option<u16>) -> bool {
    matches!(c, Some(65..=90))
}

fn is_ascii_digit(c: Option<u16>) -> bool {
    matches!(c, Some(48..=57))
}

/// `WordOperations._moveWordPartLeft`: stops at underscores, dashes, and camel-case boundaries.
fn move_word_part_left(model: &TextModel, position: Position) -> Position {
    let line_number = position.line;
    let max = max_column(model, line_number);
    if position.column == 1 {
        return if line_number > 1 {
            Position::new(line_number - 1, max_column(model, line_number - 1))
        } else {
            position
        };
    }
    let line = line_of(model, line_number);
    let mut column = position.column as isize - 1;
    while column > 1 {
        let left = unit_at(&line, column - 2);
        let right = unit_at(&line, column - 1);
        if left == Some(95) && right != Some(95) {
            return Position::new(line_number, column as usize);
        }
        if left == Some(45) && right != Some(45) {
            return Position::new(line_number, column as usize);
        }
        if (is_lower_ascii(left) || is_ascii_digit(left)) && is_upper_ascii(right) {
            return Position::new(line_number, column as usize);
        }
        if is_upper_ascii(left) && is_upper_ascii(right) && (column as usize + 1) < max {
            let right_right = unit_at(&line, column);
            if is_lower_ascii(right_right) || is_ascii_digit(right_right) {
                return Position::new(line_number, column as usize);
            }
        }
        column -= 1;
    }
    Position::new(line_number, 1)
}

/// `WordOperations._moveWordPartRight`.
fn move_word_part_right(model: &TextModel, position: Position) -> Position {
    let line_number = position.line;
    let max = max_column(model, line_number);
    if position.column == max {
        return if line_number < model.line_count() {
            Position::new(line_number + 1, 1)
        } else {
            position
        };
    }
    let line = line_of(model, line_number);
    let mut column = position.column + 1;
    while column < max {
        let left = unit_at(&line, column as isize - 2);
        let right = unit_at(&line, column as isize - 1);
        if left != Some(95) && right == Some(95) {
            return Position::new(line_number, column);
        }
        if left != Some(45) && right == Some(45) {
            return Position::new(line_number, column);
        }
        if (is_lower_ascii(left) || is_ascii_digit(left)) && is_upper_ascii(right) {
            return Position::new(line_number, column);
        }
        if is_upper_ascii(left) && is_upper_ascii(right) && column + 1 < max {
            let right_right = unit_at(&line, column as isize);
            if is_lower_ascii(right_right) || is_ascii_digit(right_right) {
                return Position::new(line_number, column);
            }
        }
        column += 1;
    }
    Position::new(line_number, max)
}

/// `WordPartOperations.moveWordPartLeft`: the nearest of the word-start, word-end and part boundaries.
pub fn move_word_part_left_op(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    has_multicursor: bool,
) -> Position {
    let mut candidates = [
        move_word_left(
            sep,
            model,
            position,
            WordNavigation::WordStart,
            has_multicursor,
        ),
        move_word_left(
            sep,
            model,
            position,
            WordNavigation::WordEnd,
            has_multicursor,
        ),
        move_word_part_left(model, position),
    ];
    candidates.sort();
    candidates[2]
}

/// `WordPartOperations.moveWordPartRight`.
pub fn move_word_part_right_op(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
) -> Position {
    let mut candidates = [
        move_word_right(sep, model, position, WordNavigation::WordStart),
        move_word_right(sep, model, position, WordNavigation::WordEnd),
        move_word_part_right(model, position),
    ];
    candidates.sort();
    candidates[0]
}
