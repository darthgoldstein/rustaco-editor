//! The reading members of Monaco's `ITextModel` that the editor core does not need itself: lengths, counts, line
//! columns, positions, the word at a position, and the decoration queries with the bracket pair colours.

use std::rc::Rc;

use crate::auto_indent::Line;
use crate::bracket_colors::ColoredBracket;
use crate::decorations::DecorationKind;
use crate::indent::normalize_indentation;
use crate::interval_tree::SearchFilter;
use crate::js_regex::{Match, Regex};
use crate::language_support::LanguageSupport;
use crate::model::{first_non_whitespace, is_high_surrogate, Eol, TextModel};
use crate::monarch::Registry;
use crate::position::{Position, Range};

/// `getWordAtText`: the length from which only the text around the position is searched.
const MAX_WORD_TEXT: i64 = 1000;
const WORD_WINDOW: i64 = 15;

/// Monaco's `IWordAtPosition`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordAtPosition {
    pub word: Vec<u16>,
    pub start_column: usize,
    pub end_column: usize,
}

/// A decoration that a query found: one of the model's own, or a coloured bracket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoundDecoration {
    Own(u64, Range),
    Bracket(ColoredBracket),
}

impl TextModel {
    /// The number of UTF-16 units of a line, or `None` when there is no such line.
    pub fn line_length(&self, line: usize) -> Option<usize> {
        self.line_max_column(line).map(|c| c - 1)
    }

    /// Monaco's `getLinesContent()`.
    pub fn lines_content(&self) -> Vec<Vec<u16>> {
        (1..=self.line_count())
            .map(|line| self.line_content_units(line).unwrap_or_default())
            .collect()
    }

    /// Monaco's `getFullModelRange()`.
    pub fn full_range(&self) -> Range {
        Range::new(Position::new(1, 1), self.end_position())
    }

    /// Monaco's `getValueInRange(range, eol)`. `None` is the line ending of the text.
    pub fn value_in_range_with_eol(&self, range: Range, eol: Option<Eol>) -> Vec<u16> {
        self.raw_value_in_range(self.validate_range(range), eol.unwrap_or(self.eol()))
    }

    /// Monaco's `getValueLengthInRange(range, eol)`.
    pub fn value_length_in_range(&self, range: Range, eol: Option<Eol>) -> usize {
        let r = self.validate_range(range);
        if r.start.line == r.end.line {
            return r.end.column - r.start.column;
        }
        let breaks = r.end.line - r.start.line;
        let length = self.offset_at(r.end) - self.offset_at(r.start);
        length - breaks * eol_length(self.eol()) + breaks * eol_length(eol.unwrap_or(self.eol()))
    }

    /// Monaco's `getCharacterCountInRange(range, eol)`: a surrogate pair counts as one character.
    pub fn character_count_in_range(&self, range: Range, eol: Option<Eol>) -> usize {
        let r = self.validate_range(range);
        let mut count = 0;
        for line in r.start.line..=r.end.line {
            let text = self.line_content_units(line).unwrap_or_default();
            let mut at = if line == r.start.line {
                r.start.column - 1
            } else {
                0
            };
            let to = if line == r.end.line {
                r.end.column - 1
            } else {
                text.len()
            };
            while at < to {
                at += if is_high_surrogate(text[at]) { 2 } else { 1 };
                count += 1;
            }
        }
        count + eol_length(eol.unwrap_or(self.eol())) * (r.end.line - r.start.line)
    }

    /// Monaco's `getLineFirstNonWhitespaceColumn(line)`: 0 when the line has only spaces and tabs.
    pub fn line_first_non_whitespace_column(&self, line: usize) -> Option<usize> {
        let text = self.line_content_units(line)?;
        Some(first_non_whitespace(&text).map_or(0, |i| i + 1))
    }

    /// Monaco's `getLineLastNonWhitespaceColumn(line)`: 0 when the line has only spaces and tabs.
    pub fn line_last_non_whitespace_column(&self, line: usize) -> Option<usize> {
        let text = self.line_content_units(line)?;
        let last = text.iter().rposition(|&u| u != 0x20 && u != 0x09);
        Some(last.map_or(0, |i| i + 2))
    }

    /// Monaco's `isValidRange(range)`, for a range of whole numbers. The ends are looked at separately, so a range
    /// that ends before it starts is valid too.
    pub fn is_valid_range(&self, range: Range) -> bool {
        let valid = |p: Position| {
            p.line >= 1
                && p.column >= 1
                && self.line_max_column(p.line).is_some_and(|c| p.column <= c)
        };
        if !valid(range.start) || !valid(range.end) {
            return false;
        }
        let inside_pair = |p: Position| {
            p.column > 1
                && self
                    .line_content_units(p.line)
                    .is_some_and(|text| is_high_surrogate(text[p.column - 2]))
        };
        let end_in_line = self
            .line_max_column(range.end.line)
            .is_some_and(|c| range.end.column < c);
        !(inside_pair(range.start) || end_in_line && inside_pair(range.end))
    }

    /// Monaco's `normalizeIndentation(text)`.
    pub fn normalize_indentation(&self, text: &[u16]) -> Vec<u16> {
        let options = self.options();
        normalize_indentation(text, options.indent_size as usize, options.insert_spaces)
    }

    /// Monaco's `getWordAtPosition(position)`. A word must touch `position.column` as it was asked for, before the
    /// position is made valid.
    pub fn word_at_position(
        &mut self,
        reg: &Registry,
        asked: Position,
    ) -> Result<Option<WordAtPosition>, String> {
        let position = self.validate_position(asked);
        let line = Line::of_model(self, reg, position.line)?;
        let word_around = |offset: i64| -> Result<(usize, Option<WordAtPosition>), String> {
            let scope = line.scoped(offset);
            let support = LanguageSupport::get(reg, &scope.language)?;
            let end = scope.last_char.min(line.text.len());
            let start = scope.first_char.min(end);
            let text = &line.text[start..end];
            let word = word_at_text(position.column, &support.word, text, start);
            let touches =
                |w: &WordAtPosition| w.start_column <= asked.column && asked.column <= w.end_column;
            Ok((scope.first_char, word.filter(touches)))
        };
        let offset = position.column as i64 - 1;
        let (scope_start, right) = word_around(offset)?;
        if right.is_some() {
            return Ok(right);
        }
        let index = line.find_index(offset);
        if index > 0 && scope_start == position.column - 1 {
            // The position is between two languages, and the word may end there.
            let before = line.toks[index - 1].start as i64;
            return Ok(word_around(before)?.1);
        }
        Ok(None)
    }

    /// The word-based suggestion words of this model (`$textualSuggest`
    /// for one model): distinct words by the language's word
    /// definition, without the leading word and without numbers, in
    /// first-seen order, stopping past 10000 distinct words. Monaco
    /// computes this in its editor worker; here it is a streaming
    /// scan that stops at the cap instead of collecting every word
    /// of the document first, and the default word pattern is
    /// scanned directly instead of through the regex engine.
    pub fn word_based_words(
        &self,
        reg: &Registry,
        leading_word: Option<&[u16]>,
    ) -> Result<Vec<Vec<u16>>, String> {
        let support = LanguageSupport::get(reg, self.language_id())?;
        let mut seen: std::collections::HashSet<Vec<u16>> = Default::default();
        let mut out: Vec<Vec<u16>> = Vec::new();
        let mut text: Vec<u16> = Vec::new();
        'lines: for line in 1..=self.line_count() {
            self.line_content_units_into(line, &mut text);
            let mut visit = |word: &[u16]| -> bool {
                if Some(word) == leading_word || crate::suggest::is_number_word(word) {
                    return true;
                }
                if !seen.contains(word) {
                    seen.insert(word.to_vec());
                    out.push(word.to_vec());
                }
                seen.len() <= 10000
            };
            if crate::language_support::is_default_word_pattern(&support.word) {
                if !default_words_in_line(&text, &mut visit) {
                    break 'lines;
                }
            } else {
                let mut from = 0usize;
                while let Some(m) = support.word.exec(&text, from) {
                    if m.end == m.start {
                        break;
                    }
                    if !visit(&text[m.start..m.end]) {
                        break 'lines;
                    }
                    from = m.end;
                    if from > text.len() {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Monaco's `getDecorationsInRange`, for a range that `validateRange` gave.
    pub fn find_decorations(
        &mut self,
        reg: &Registry,
        range: Range,
        filter: SearchFilter,
        only_minimap: bool,
    ) -> Result<Vec<FoundDecoration>, String> {
        let own = self.search_decorations(range, filter, DecorationKind::All);
        let mut found: Vec<FoundDecoration> = own
            .into_iter()
            .map(|(id, range)| FoundDecoration::Own(id, range))
            .collect();
        if !only_minimap {
            let brackets = self.colored_brackets(reg, range)?;
            found.extend(brackets.into_iter().map(FoundDecoration::Bracket));
        }
        Ok(found)
    }

    /// Monaco's `getAllDecorations`.
    pub fn find_all_decorations(
        &mut self,
        reg: &Registry,
        filter: SearchFilter,
    ) -> Result<Vec<FoundDecoration>, String> {
        let own = self.all_decorations(filter, DecorationKind::All);
        let mut found: Vec<FoundDecoration> = own
            .into_iter()
            .map(|(id, range)| FoundDecoration::Own(id, range))
            .collect();
        // Monaco asks for the brackets up to the start of the last line only.
        let range = Range::new(Position::new(1, 1), Position::new(self.line_count(), 1));
        let brackets = self.colored_brackets(reg, range)?;
        found.extend(brackets.into_iter().map(FoundDecoration::Bracket));
        Ok(found)
    }
}

fn eol_length(eol: Eol) -> usize {
    eol.as_str().len()
}

/// `getWordAtText(column, wordDefinition, text, textOffset)`. Monaco gives up after 150 ms, and the port does not.
fn word_at_text(
    column: usize,
    word: &Rc<Regex>,
    text: &[u16],
    offset: usize,
) -> Option<WordAtPosition> {
    let (column, mut offset, mut text) = (column as i64, offset as i64, text);
    if text.len() as i64 > MAX_WORD_TEXT {
        let len = text.len() as i64;
        let start = column - MAX_WORD_TEXT / 2;
        let from = start.max(0);
        offset += from;
        let to = (column + MAX_WORD_TEXT / 2).min(len);
        // `substring` swaps its ends when they are out of order.
        let (a, b) = (from.min(len).min(to), from.min(len).max(to));
        text = &text[a as usize..b as usize];
    }
    let position = column - 1 - offset;
    let mut previous = -1;
    let mut found: Option<Match> = None;
    for i in 1.. {
        let from = position - WORD_WINDOW * i;
        let this = match_around(word, text, from.max(0) as usize, position, previous);
        if this.is_none() && found.is_some() {
            break;
        }
        found = this;
        if from <= 0 {
            break;
        }
        previous = from;
    }
    let found = found?;
    Some(WordAtPosition {
        word: text[found.start..found.end].to_vec(),
        start_column: (offset + 1) as usize + found.start,
        end_column: (offset + 1) as usize + found.end,
    })
}

/// `_findRegexMatchEnclosingPosition`.
fn match_around(
    word: &Regex,
    text: &[u16],
    mut from: usize,
    position: i64,
    stop: i64,
) -> Option<Match> {
    while let Some(m) = word.exec(text, from) {
        if m.start as i64 <= position && m.end as i64 >= position {
            return Some(m);
        }
        if stop > 0 && m.start as i64 > stop {
            return None;
        }
        // Monaco would search for ever at the end of an empty match. No word pattern of a language has one.
        from = m.end.max(m.start + 1);
        if from > text.len() {
            return None;
        }
    }
    None
}

/// The matches of `DEFAULT_WORD_REGEXP`
/// `(-?\d*\.\d\w*)|([^`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?\s]+)` in one
/// line, leftmost-first as the regex engine finds them. The visitor
/// answers whether to keep scanning.
fn default_words_in_line(text: &[u16], visit: &mut impl FnMut(&[u16]) -> bool) -> bool {
    fn is_space(c: u16) -> bool {
        matches!(c, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
    }
    fn is_separator(c: u16) -> bool {
        // `~!@#$%^&*()-=+[{]}\|;:'",.<>/?
        matches!(c, 0x60 | 0x7e | 0x21 | 0x40 | 0x23 | 0x24 | 0x25 | 0x5e | 0x26 | 0x2a
            | 0x28 | 0x29 | 0x2d | 0x3d | 0x2b | 0x5b | 0x7b | 0x5d | 0x7d | 0x5c | 0x7c
            | 0x3b | 0x3a | 0x27 | 0x22 | 0x2c | 0x2e | 0x3c | 0x3e | 0x2f | 0x3f)
    }
    let digit = |c: u16| (0x30..=0x39).contains(&c);
    let word_char = |c: u16| (0x30..=0x39).contains(&c) || (0x41..=0x5a).contains(&c) || (0x61..=0x7a).contains(&c) || c == 0x5f;
    let mut i = 0usize;
    while i < text.len() {
        // The number alternative: -? \d* \. \d \w*
        let mut j = i;
        if text[j] == 0x2d {
            j += 1;
        }
        while j < text.len() && digit(text[j]) {
            j += 1;
        }
        if j < text.len() && text[j] == 0x2e && j + 1 < text.len() && digit(text[j + 1]) {
            let mut k = j + 2;
            while k < text.len() && word_char(text[k]) {
                k += 1;
            }
            if !visit(&text[i..k]) {
                return false;
            }
            i = k;
            continue;
        }
        if is_space(text[i]) || is_separator(text[i]) {
            i += 1;
            continue;
        }
        let mut k = i + 1;
        while k < text.len() && !is_space(text[k]) && !is_separator(text[k]) {
            k += 1;
        }
        if !visit(&text[i..k]) {
            return false;
        }
        i = k;
    }
    true
}

#[cfg(test)]
mod word_scan_tests {
    use super::default_words_in_line;

    fn scan(text: &str) -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut out = Vec::new();
        default_words_in_line(&units, &mut |word| {
            out.push(String::from_utf16_lossy(word));
            true
        });
        out
    }

    #[test]
    fn default_word_scan_matches_the_regex_shape() {
        assert_eq!(scan("const value1 = compute2(input, \"text 3\");"),
            ["const", "value1", "compute2", "input", "text", "3"]);
        assert_eq!(scan("-1.5x .5 a.5 1.5.6 -abc --.5 1..5 x_y"),
            ["-1.5x", ".5", "a", ".5", "1.5", ".6", "abc", "-.5", "1", ".5", "x_y"]);
        assert_eq!(scan("a\u{a0}b\tc"), ["a", "b", "c"]);
    }
}
