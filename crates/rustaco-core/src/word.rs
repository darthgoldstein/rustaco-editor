//! Word movement, ported from Monaco 0.58.0:
//!
//! - `common/cursor/cursorWordOperations.js` (`WordOperations`, `WordPartOperations`)
//! - `common/core/wordCharacterClassifier.js` and `common/core/wordHelper.js` (character classes)
//! - `contrib/wordOperations/browser/wordOperations.js` and `contrib/wordPartOperations/browser/`
//!   (the `cursorWord*`, `cursorWordPart*`, `deleteWord*` and `deleteInsideWord` commands)
//!
//! With `wordSegmenterLocales`, the boundaries also come from the platform's `Intl.Segmenter`, which the host
//! provides as a [`WordSegmenter`].

use std::cell::RefCell;
use std::rc::Rc;

use crate::model::TextModel;
use crate::position::{Position, Range, Selection};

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

/// The words of a line as start and end offsets.
type Words = Vec<(usize, usize)>;

type FindWords = dyn Fn(&[u16]) -> Words;

/// The words of a line, as code-unit ranges in the order of the line: the `isWordLike` segments of `Intl.Segmenter`.
#[derive(Clone)]
pub struct WordSegmenter(Rc<FindWords>);

impl WordSegmenter {
    pub fn new(words: impl Fn(&[u16]) -> Vec<(usize, usize)> + 'static) -> Self {
        Self(Rc::new(words))
    }
}

impl std::fmt::Debug for WordSegmenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WordSegmenter")
    }
}

impl PartialEq for WordSegmenter {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for WordSegmenter {}

/// The last segmented line and its words (`_cachedLine` and `_cachedSegments`).
type SegmentedLine = (Vec<u16>, Words);

/// `WordCharacterClassifier`. Whitespace is space and tab, separators are the
/// characters of `wordSeparators`, and everything else is a regular character. Only ASCII can be a separator
/// or whitespace, so non-ASCII code units are always regular, as in Monaco.
#[derive(Debug, Clone)]
pub struct WordSeparators {
    separators: Vec<u16>,
    segmenter: Option<WordSegmenter>,
    segmented: RefCell<Option<SegmentedLine>>,
}

impl WordSeparators {
    pub fn new(word_separators: &str) -> Self {
        Self {
            separators: word_separators.encode_utf16().collect(),
            segmenter: None,
            segmented: RefCell::new(None),
        }
    }

    pub(crate) fn with_segmenter(mut self, segmenter: Option<WordSegmenter>) -> Self {
        self.segmenter = segmenter;
        self
    }

    /// Calls `find` with the words of a line.
    fn find_segment(
        &self,
        line: &[u16],
        find: impl Fn(&[(usize, usize)]) -> Option<(usize, usize)>,
    ) -> Option<(isize, isize)> {
        let segmenter = self.segmenter.as_ref()?;
        let mut cache = self.segmented.borrow_mut();
        if cache.as_ref().is_none_or(|(cached, _)| cached != line) {
            *cache = Some((line.to_vec(), (segmenter.0)(line)));
        }
        let (_, words) = cache.as_ref()?;
        find(words).map(|(start, end)| (start as isize, end as isize))
    }

    /// `findPrevIntlWordBeforeOrAtOffset`.
    fn segment_before(&self, line: &[u16], offset: isize) -> Option<(isize, isize)> {
        self.find_segment(line, |words| {
            let before = words.iter().take_while(|w| w.0 as isize <= offset);
            before.last().copied()
        })
    }

    /// `findNextIntlWordAtOrAfterOffset`.
    fn segment_after(&self, line: &[u16], offset: isize) -> Option<(isize, isize)> {
        self.find_segment(line, |words| {
            words.iter().find(|w| w.0 as isize >= offset).copied()
        })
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
    let segment = sep.segment_after(line, start);
    let mut ch = start;
    while ch < len {
        let class = class_at(sep, line, ch);
        if segment.is_some_and(|(_, end)| ch == end)
            || class == CharClass::Whitespace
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
    let segment = sep.segment_before(line, start);
    let mut ch = start;
    while ch >= 0 {
        let class = class_at(sep, line, ch);
        if segment.is_some_and(|(start, _)| ch == start) {
            return ch;
        }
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
    let segment = sep.segment_before(line, ch);
    while ch >= 0 {
        let class = class_at(sep, line, ch);
        if let Some(word) = segment.filter(|(start, _)| ch == *start) {
            return Some(segment_word(word, class));
        }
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

/// `WordOperations._createIntlWord`.
fn segment_word((start, end): (isize, isize), next_char_class: CharClass) -> Word {
    Word {
        start,
        end,
        word_type: WordType::Regular,
        next_char_class,
    }
}

/// `WordOperations._doFindNextWordOnLine`.
fn find_next_word_on_line(sep: &WordSeparators, line: &[u16], position: Position) -> Option<Word> {
    let mut word_type = WordType::None;
    let len = line.len() as isize;
    let mut ch = position.column as isize - 1;
    let segment = sep.segment_after(line, ch);
    while ch < len {
        let class = class_at(sep, line, ch);
        if let Some(word) = segment.filter(|(start, _)| ch == *start) {
            return Some(segment_word(word, class));
        }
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

fn is_blank_unit(line: &[u16], index: usize) -> bool {
    matches!(line.get(index), Some(32 | 9))
}

/// `WordOperations.getWordAtPosition`: the columns of the regular word that touches the position.
pub(crate) fn word_at_position(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
) -> Option<(usize, usize)> {
    let at = position.column as isize - 1;
    [find_previous_word, find_next_word]
        .iter()
        .filter_map(|find| find(sep, model, position))
        .find(|w| w.word_type == WordType::Regular && w.start <= at && at <= w.end)
        .map(|w| (w.start as usize + 1, w.end as usize + 1))
}

/// Which text a word deletion takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WordDelete {
    /// `deleteWordStartLeft`, `deleteWordEndLeft` and `deleteWordLeft`. With `heuristics`, two or more blanks before
    /// the caret go on their own.
    Left {
        to_start: bool,
        heuristics: bool,
    },
    /// `deleteWordStartRight`, `deleteWordEndRight` and `deleteWordRight`. With `heuristics`, the blanks after the
    /// caret go on their own.
    Right {
        to_end: bool,
        heuristics: bool,
    },
    PartLeft,
    PartRight,
    /// `deleteInsideWord`. With `only_word`, the blanks around the word stay.
    Inside {
        only_word: bool,
    },
}

/// The range that a word deletion takes for one selection. `pair` answers whether the caret is inside an
/// auto-closed pair, which goes as a whole when deleting to the left.
pub(crate) fn delete_word_range(
    sep: &WordSeparators,
    model: &TextModel,
    selection: Selection,
    kind: WordDelete,
    pair: bool,
) -> Range {
    if !selection.is_empty() {
        return selection.range();
    }
    let position = selection.active;
    let document_start = Range::new(Position::new(1, 1), Position::new(1, 1));
    let document_end = Range::new(model.end_position(), model.end_position());
    match kind {
        WordDelete::Left {
            to_start,
            heuristics,
        } => delete_word_left(sep, model, position, to_start, heuristics, pair)
            .unwrap_or(document_start),
        WordDelete::Right { to_end, heuristics } => {
            delete_word_right(sep, model, position, to_end, heuristics).unwrap_or(document_end)
        }
        WordDelete::PartLeft => {
            let part = Range::new(position, move_word_part_left(model, position));
            let mut candidates = vec![
                delete_word_left(sep, model, position, true, true, pair),
                delete_word_left(sep, model, position, false, true, pair),
                Some(part),
            ];
            candidates.retain(Option::is_some);
            candidates.sort_by_key(|r| r.map(|r| (r.end, r.start)));
            candidates
                .get(2)
                .copied()
                .flatten()
                .unwrap_or(document_start)
        }
        WordDelete::PartRight => {
            let part = Range::new(position, move_word_part_right(model, position));
            [
                delete_word_right(sep, model, position, false, true),
                delete_word_right(sep, model, position, true, true),
                Some(part),
            ]
            .into_iter()
            .flatten()
            .min_by_key(|r| (r.start, r.end))
            .unwrap_or(document_end)
        }
        WordDelete::Inside { only_word } => delete_inside_word(sep, model, position, only_word),
    }
}

/// `WordOperations.deleteWordLeft` at a caret.
fn delete_word_left(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    to_start: bool,
    heuristics: bool,
    pair: bool,
) -> Option<Range> {
    let Position { line, column } = position;
    if pair {
        return Some(Range::new(
            Position::new(line, column - 1),
            Position::new(line, column + 1),
        ));
    }
    if line == 1 && column == 1 {
        return None;
    }
    if heuristics {
        // `_deleteWordLeftWhitespace`
        let text = line_of(model, line);
        let blanks = (0..column - 1)
            .rev()
            .take_while(|&i| is_blank_unit(&text, i))
            .count();
        if blanks >= 2 {
            return Some(Range::new(Position::new(line, column - blanks), position));
        }
    }
    let mut word = find_previous_word(sep, model, position);
    if !to_start {
        if let Some(w) = word {
            if column as isize <= w.end + 1 {
                word = find_previous_word(sep, model, Position::new(line, w.start as usize + 1));
            }
        }
    }
    let start = match word {
        Some(w) if to_start => Position::new(line, w.start as usize + 1),
        Some(w) => Position::new(line, w.end as usize + 1),
        None if column > 1 => Position::new(line, 1),
        None => Position::new(line - 1, max_column(model, line - 1)),
    };
    Some(Range::new(start, position))
}

/// `WordOperations.deleteWordRight` at a caret.
fn delete_word_right(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    to_end: bool,
    heuristics: bool,
) -> Option<Range> {
    let Position { line, column } = position;
    let last_line = model.line_count();
    let max = max_column(model, line);
    if line == last_line && column == max {
        return None;
    }
    if heuristics {
        // `_deleteWordRightWhitespace`
        let text = line_of(model, line);
        let blanks = (column - 1..text.len())
            .take_while(|&i| is_blank_unit(&text, i))
            .count();
        if blanks > 0 {
            return Some(Range::new(position, Position::new(line, column + blanks)));
        }
    }
    let mut word = find_next_word(sep, model, position);
    if !to_end {
        if let Some(w) = word {
            if column as isize > w.start {
                word = find_next_word(sep, model, Position::new(line, w.end as usize + 1));
            }
        }
    }
    let end = match word {
        Some(w) if to_end => Position::new(line, w.end as usize + 1),
        Some(w) => Position::new(line, w.start as usize + 1),
        None if column < max || line == last_line => Position::new(line, max),
        None => {
            let next = find_next_word(sep, model, Position::new(line + 1, 1));
            let column = next.map_or_else(|| max_column(model, line + 1), |w| w.start as usize + 1);
            Position::new(line + 1, column)
        }
    };
    Some(Range::new(end, position))
}

/// `WordOperations.deleteInsideWord` at a caret.
fn delete_inside_word(
    sep: &WordSeparators,
    model: &TextModel,
    position: Position,
    only_word: bool,
) -> Range {
    let Position { line, column } = position;
    let text = line_of(model, line);
    let len = text.len();
    if len == 0 {
        let caret = Position::new(line, 1);
        return if line > 1 {
            Range::new(Position::new(line - 1, max_column(model, line - 1)), caret)
        } else if line < model.line_count() {
            Range::new(caret, Position::new(line + 1, 1))
        } else {
            Range::new(caret, caret)
        };
    }
    // `_deleteInsideWordWhitespace`: blanks on both sides go together.
    let mut left = column.saturating_sub(2);
    let mut right = (column - 1).min(len - 1);
    if is_blank_unit(&text, left) && is_blank_unit(&text, right) {
        while left > 0 && is_blank_unit(&text, left - 1) {
            left -= 1;
        }
        while is_blank_unit(&text, right + 1) {
            right += 1;
        }
        return Range::new(
            Position::new(line, left + 1),
            Position::new(line, right + 2),
        );
    }
    let with_position = |start: usize, end: usize| {
        Range::new(
            Position::new(line, start.min(column)),
            Position::new(line, end.max(column)),
        )
    };
    let columns = |w: Word| (w.start as usize + 1, w.end as usize + 1);
    let previous = find_previous_word(sep, model, position).map(columns);
    let next = find_next_word(sep, model, position).map(columns);
    let touching = [previous, next]
        .into_iter()
        .flatten()
        .find(|&(start, end)| start <= column && column <= end);
    if let Some((mut start, mut end)) = touching {
        if !only_word {
            let word_end = end;
            while is_blank_unit(&text, end - 1) {
                end += 1;
            }
            if end == word_end {
                while start > 1 && is_blank_unit(&text, start - 2) {
                    start -= 1;
                }
            }
        }
        return with_position(start, end);
    }
    match (previous, next) {
        (Some((_, end)), Some((start, _))) => with_position(end, start),
        (Some((start, end)), None) | (None, Some((start, end))) => with_position(start, end),
        (None, None) => with_position(1, len + 1),
    }
}
