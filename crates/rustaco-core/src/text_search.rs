//! Monaco's `textModelSearch.js`: `findMatches`, `findNextMatch` and `findPreviousMatch` over a model, with the
//! regular expression built as `createRegExp` builds it (always with the `u` flag, `i` unless the match is
//! case-sensitive, `m` for a multiline search). Patterns are JavaScript regular expressions, run by `js_regex`.
//!
//! Multiline searches run on the text joined with `\n`, so `\n` matches the EOL of either model type, and the
//! offsets are mapped back to the model's CRLF offsets as `_getMultilineMatchRange` does. Word-separator checks
//! use `WordSeparators`, which classifies whitespace and separators alike, as `WordCharacterClassifier` does.

use crate::js_regex::{Match as ReMatch, Regex};
use crate::model::{Eol, TextModel};
use crate::position::{Position, Range};
use crate::word::WordSeparators;

/// Monaco's `LIMIT_FIND_COUNT`: the default limit of `findMatches`.
pub const LIMIT_FIND_COUNT: usize = 999;

/// `SearchParams`: what to search for and how.
#[derive(Clone, Debug)]
pub struct SearchParams {
    pub search_string: Vec<u16>,
    pub is_regex: bool,
    pub match_case: bool,
    pub word_separators: Option<String>,
}

/// `SearchData`: the compiled search.
pub struct SearchData {
    pub regex: Regex,
    pub multiline: bool,
    pub word_separators: Option<WordSeparators>,
    /// The search string itself, when a plain `indexOf` gives the same matches.
    pub simple_search: Option<Vec<u16>>,
}

/// A `FindMatch`: its range, and, when capture is on, the groups of the match (`None` for an unmatched group).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub range: Range,
    pub matches: Option<Vec<Option<Vec<u16>>>>,
}

fn is_line_break(c: u16) -> bool {
    c == 10 || c == 13
}

/// `isMultilineRegexSource`: a line feed, or an escape of `\n`, `\r` or `\W`, makes the search multiline.
pub fn is_multiline_regex_source(source: &[u16]) -> bool {
    let mut i = 0;
    while i < source.len() {
        if source[i] == 10 {
            return true;
        }
        if source[i] == 92 {
            i += 1;
            if i >= source.len() {
                break;
            }
            if matches!(source[i], 110 | 114 | 87) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// `escapeRegExpCharacters`: a backslash before `\ { } * + ? | ^ $ . [ ] ( )`.
fn escape_regexp(s: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        if matches!(
            c,
            92 | 123 | 125 | 42 | 43 | 63 | 124 | 94 | 36 | 46 | 91 | 93 | 40 | 41
        ) {
            out.push(92);
        }
        out.push(c);
    }
    out
}

impl SearchParams {
    /// `parseSearchRequest`: `None` for an empty string or a pattern that does not compile.
    pub fn parse_request(&self) -> Option<SearchData> {
        if self.search_string.is_empty() {
            return None;
        }
        let multiline = if self.is_regex {
            is_multiline_regex_source(&self.search_string)
        } else {
            self.search_string.contains(&10)
        };
        let source = if self.is_regex {
            self.search_string.clone()
        } else {
            escape_regexp(&self.search_string)
        };
        let mut flags = String::from("u");
        if !self.match_case {
            flags.push('i');
        }
        if multiline {
            flags.push('m');
        }
        let regex = Regex::new(&source, &flags).ok()?;
        let mut simple = !self.is_regex && !multiline;
        if simple {
            let s = String::from_utf16_lossy(&self.search_string);
            // Casing might make a difference, so the plain search is only used case-sensitively.
            if s.to_lowercase() != s.to_uppercase() {
                simple = self.match_case;
            }
        }
        Some(SearchData {
            regex,
            multiline,
            word_separators: self.word_separators.as_deref().map(WordSeparators::new),
            simple_search: if simple {
                Some(self.search_string.clone())
            } else {
                None
            },
        })
    }
}

/// `leftIsWordBounday`.
fn left_is_word_boundary(seps: &WordSeparators, text: &[u16], start: usize, len: usize) -> bool {
    if start == 0 {
        return true;
    }
    let before = text[start - 1];
    if !seps.is_regular(before) {
        return true;
    }
    if is_line_break(before) {
        return true;
    }
    if len > 0 && !seps.is_regular(text[start]) {
        return true;
    }
    false
}

/// `rightIsWordBounday`.
fn right_is_word_boundary(seps: &WordSeparators, text: &[u16], start: usize, len: usize) -> bool {
    if start + len == text.len() {
        return true;
    }
    let after = text[start + len];
    if !seps.is_regular(after) {
        return true;
    }
    if is_line_break(after) {
        return true;
    }
    if len > 0 && !seps.is_regular(text[start + len - 1]) {
        return true;
    }
    false
}

/// `isValidMatch`.
pub fn is_valid_match(seps: &WordSeparators, text: &[u16], start: usize, len: usize) -> bool {
    left_is_word_boundary(seps, text, start, len) && right_is_word_boundary(seps, text, start, len)
}

/// `getNextCodePoint(text, len, offset)`, as a number: the code point for a surrogate pair, else the unit, and
/// zero past the end (where JavaScript's `charCodeAt` gives `NaN`, which compares false).
fn next_code_point(text: &[u16], offset: usize) -> u32 {
    let Some(&c) = text.get(offset) else {
        return 0;
    };
    if (0xD800..=0xDBFF).contains(&c) {
        if let Some(&n) = text.get(offset + 1) {
            if (0xDC00..=0xDFFF).contains(&n) {
                return 0x10000 + (((c as u32) - 0xD800) << 10) + ((n as u32) - 0xDC00);
            }
        }
    }
    c as u32
}

/// `Searcher`: successive matches of one regular expression over a text, skipping repeated and invalid ones.
pub struct Searcher<'a> {
    seps: Option<&'a WordSeparators>,
    regex: &'a Regex,
    last_index: usize,
    prev_start: Option<usize>,
    prev_len: usize,
}

impl<'a> Searcher<'a> {
    pub fn new(data: &'a SearchData) -> Self {
        Searcher {
            seps: data.word_separators.as_ref(),
            regex: &data.regex,
            last_index: 0,
            prev_start: None,
            prev_len: 0,
        }
    }

    pub fn reset(&mut self, last_index: usize) {
        self.last_index = last_index;
        self.prev_start = None;
        self.prev_len = 0;
    }

    /// `next(text)`.
    pub fn next(&mut self, text: &[u16]) -> Option<ReMatch> {
        loop {
            if let Some(ps) = self.prev_start {
                if ps + self.prev_len == text.len() {
                    return None;
                }
            }
            let m = self.regex.exec(text, self.last_index)?;
            self.last_index = m.end;
            let start = m.start;
            let len = m.end - m.start;
            if self.prev_start == Some(start) && self.prev_len == len {
                if len == 0 {
                    // An empty match does not advance the search: step past it, by two units for a surrogate pair.
                    if next_code_point(text, self.last_index) > 0xFFFF {
                        self.last_index += 2;
                    } else {
                        self.last_index += 1;
                    }
                    continue;
                }
                return None;
            }
            self.prev_start = Some(start);
            self.prev_len = len;
            match self.seps {
                Some(seps) if !is_valid_match(seps, text, start, len) => continue,
                _ => return Some(m),
            }
        }
    }
}

pub(crate) fn create_find_match(
    range: Range,
    m: &ReMatch,
    text: &[u16],
    capture: bool,
) -> FindMatch {
    if !capture {
        return FindMatch {
            range,
            matches: None,
        };
    }
    let mut matches = vec![Some(text[m.start..m.end].to_vec())];
    for g in &m.groups {
        matches.push(g.map(|(s, e)| text[s..e].to_vec()));
    }
    FindMatch {
        range,
        matches: Some(matches),
    }
}

/// The line feeds of a text, to count them before an offset (`LineFeedCounter`).
struct LineFeeds(Vec<usize>);

impl LineFeeds {
    fn new(text: &[u16]) -> Self {
        LineFeeds(
            text.iter()
                .enumerate()
                .filter(|(_, &c)| c == 10)
                .map(|(i, _)| i)
                .collect(),
        )
    }

    /// The number of line feeds before `offset`.
    fn before(&self, offset: usize) -> usize {
        self.0.iter().take_while(|&&i| i < offset).count()
    }
}

/// `_getMultilineMatchRange`: maps a match in the LF-joined text back to the model's offsets, and then positions.
fn multiline_match_range(
    model: &TextModel,
    delta: usize,
    lf: Option<&LineFeeds>,
    index: usize,
    len: usize,
) -> Range {
    let (start_offset, end_offset) = match lf {
        Some(lf) => {
            let before_match = lf.before(index);
            let start = delta + index + before_match;
            let before_end = lf.before(index + len);
            let in_match = before_end - before_match;
            (start, start + len + in_match)
        }
        None => (delta + index, delta + index + len),
    };
    let s = model.position_at(start_offset);
    let e = model.position_at(end_offset);
    Range::new(s, e)
}

/// The text of a range with every EOL as `\n` (`getValueInRange` with the LF preference).
fn value_in_range_lf(model: &TextModel, range: Range) -> Vec<u16> {
    let units = model.value_in_range_units(range);
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        if units[i] == 13 && units.get(i + 1) == Some(&10) {
            out.push(10);
            i += 2;
        } else {
            out.push(units[i]);
            i += 1;
        }
    }
    out
}

fn line_text(model: &TextModel, line: usize) -> Vec<u16> {
    model.line_content_units(line).unwrap_or_default()
}

/// `TextModelSearch.findMatches` for one search range.
pub fn find_matches_in_range(
    model: &TextModel,
    params: &SearchParams,
    range: Range,
    capture: bool,
    limit: usize,
) -> Vec<FindMatch> {
    let Some(data) = params.parse_request() else {
        return Vec::new();
    };
    if data.multiline {
        let mut searcher = Searcher::new(&data);
        return do_find_matches_multiline(model, range, &mut searcher, capture, limit);
    }
    do_find_matches_line_by_line(model, range, &data, capture, limit)
}

fn do_find_matches_multiline(
    model: &TextModel,
    range: Range,
    searcher: &mut Searcher<'_>,
    capture: bool,
    limit: usize,
) -> Vec<FindMatch> {
    let delta = model.offset_at(range.start);
    let text = value_in_range_lf(model, range);
    let lf = (model.eol() == Eol::CrLf).then(|| LineFeeds::new(&text));
    let mut result = Vec::new();
    searcher.reset(0);
    while let Some(m) = searcher.next(&text) {
        let r = multiline_match_range(model, delta, lf.as_ref(), m.start, m.end - m.start);
        result.push(create_find_match(r, &m, &text, capture));
        if result.len() >= limit {
            return result;
        }
    }
    result
}

fn do_find_matches_line_by_line(
    model: &TextModel,
    range: Range,
    data: &SearchData,
    capture: bool,
    limit: usize,
) -> Vec<FindMatch> {
    let mut result = Vec::new();
    let mut searcher = Searcher::new(data);
    if range.start.line == range.end.line {
        let text = slice_units(
            &line_text(model, range.start.line),
            range.start.column - 1,
            range.end.column - 1,
        );
        find_in_line(
            data,
            &mut searcher,
            &text,
            range.start.line,
            range.start.column - 1,
            &mut result,
            capture,
            limit,
        );
        return result;
    }
    let first = line_text(model, range.start.line);
    find_in_line(
        data,
        &mut searcher,
        &first[(range.start.column - 1).min(first.len())..],
        range.start.line,
        range.start.column - 1,
        &mut result,
        capture,
        limit,
    );
    let mut line = range.start.line + 1;
    while line < range.end.line && result.len() < limit {
        let text = line_text(model, line);
        find_in_line(
            data,
            &mut searcher,
            &text,
            line,
            0,
            &mut result,
            capture,
            limit,
        );
        line += 1;
    }
    if result.len() < limit {
        let last = line_text(model, range.end.line);
        let text = slice_units(&last, 0, range.end.column - 1);
        find_in_line(
            data,
            &mut searcher,
            &text,
            range.end.line,
            0,
            &mut result,
            capture,
            limit,
        );
    }
    result
}

fn slice_units(s: &[u16], from: usize, to: usize) -> Vec<u16> {
    let to = to.min(s.len());
    let from = from.min(to);
    s[from..to].to_vec()
}

/// `_findMatchesInLine`: the matches in one line's text, whose first unit is column `delta + 1`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_in_line(
    data: &SearchData,
    searcher: &mut Searcher<'_>,
    text: &[u16],
    line: usize,
    delta: usize,
    result: &mut Vec<FindMatch>,
    capture: bool,
    limit: usize,
) {
    if !capture {
        if let Some(needle) = &data.simple_search {
            let mut last = 0usize;
            let mut first = true;
            loop {
                let from = if first { 0 } else { last + needle.len() };
                first = false;
                let Some(idx) = index_of(text, needle, from) else {
                    return;
                };
                last = idx;
                if data
                    .word_separators
                    .as_ref()
                    .is_none_or(|s| is_valid_match(s, text, idx, needle.len()))
                {
                    result.push(FindMatch {
                        range: Range::new(
                            Position::new(line, idx + 1 + delta),
                            Position::new(line, idx + 1 + needle.len() + delta),
                        ),
                        matches: None,
                    });
                    if result.len() >= limit {
                        return;
                    }
                }
            }
        }
    }
    searcher.reset(0);
    while let Some(m) = searcher.next(text) {
        let r = Range::new(
            Position::new(line, m.start + 1 + delta),
            Position::new(line, m.end + 1 + delta),
        );
        result.push(create_find_match(r, &m, text, capture));
        if result.len() >= limit {
            return;
        }
    }
}

fn index_of(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return if from <= hay.len() { Some(from) } else { None };
    }
    if from >= hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// `TextModelSearch.findNextMatch`.
pub fn find_next_match(
    model: &TextModel,
    params: &SearchParams,
    start: Position,
    capture: bool,
) -> Option<FindMatch> {
    let data = params.parse_request()?;
    // `TextModel.findNextMatch` and `findPreviousMatch` validate the start, moving it out of a surrogate pair.
    let start = model.validate_position(start);
    if !params.is_regex && !params.search_string.contains(&10) {
        // `TextModel.findNextMatch`: the piece-tree walk from the position to the end, then from the start.
        let line_count = model.line_count();
        let end = Range::new(
            Position::new(start.line, start.column),
            Position::new(line_count, model.line_max_column(line_count).unwrap_or(1)),
        );
        if let Some(first) = model
            .find_matches_line_by_line(end, &data, capture, 1)
            .into_iter()
            .next()
        {
            return Some(first);
        }
        let range = Range::new(
            Position::new(1, 1),
            Position::new(start.line, model.line_max_column(start.line).unwrap_or(1)),
        );
        return model
            .find_matches_line_by_line(range, &data, capture, 1)
            .into_iter()
            .next();
    }
    let mut searcher = Searcher::new(&data);
    if data.multiline {
        return next_multiline(model, start, &mut searcher, capture);
    }
    next_line_by_line(model, start, &mut searcher, capture)
}

fn next_multiline(
    model: &TextModel,
    start: Position,
    searcher: &mut Searcher<'_>,
    capture: bool,
) -> Option<FindMatch> {
    let text_start = Position::new(start.line, 1);
    let delta = model.offset_at(text_start);
    let line_count = model.line_count();
    let end = Position::new(line_count, model.line_max_column(line_count).unwrap_or(1));
    let text = value_in_range_lf(model, Range::new(text_start, end));
    let lf = (model.eol() == Eol::CrLf).then(|| LineFeeds::new(&text));
    searcher.reset(start.column - 1);
    if let Some(m) = searcher.next(&text) {
        let r = multiline_match_range(model, delta, lf.as_ref(), m.start, m.end - m.start);
        return Some(create_find_match(r, &m, &text, capture));
    }
    if start.line != 1 || start.column != 1 {
        return next_multiline(model, Position::new(1, 1), searcher, capture);
    }
    None
}

fn next_line_by_line(
    model: &TextModel,
    start: Position,
    searcher: &mut Searcher<'_>,
    capture: bool,
) -> Option<FindMatch> {
    let line_count = model.line_count();
    let first = line_text(model, start.line);
    if let Some(r) = find_first_in_line(searcher, &first, start.line, start.column, capture) {
        return Some(r);
    }
    for i in 1..=line_count {
        let index = (start.line + i - 1) % line_count;
        let text = line_text(model, index + 1);
        if let Some(r) = find_first_in_line(searcher, &text, index + 1, 1, capture) {
            return Some(r);
        }
    }
    None
}

fn find_first_in_line(
    searcher: &mut Searcher<'_>,
    text: &[u16],
    line: usize,
    from_column: usize,
    capture: bool,
) -> Option<FindMatch> {
    searcher.reset(from_column - 1);
    let m = searcher.next(text)?;
    let r = Range::new(
        Position::new(line, m.start + 1),
        Position::new(line, m.end + 1),
    );
    Some(create_find_match(r, &m, text, capture))
}

/// `TextModelSearch.findPreviousMatch`.
pub fn find_previous_match(
    model: &TextModel,
    params: &SearchParams,
    start: Position,
    capture: bool,
) -> Option<FindMatch> {
    let data = params.parse_request()?;
    // `TextModel.findNextMatch` and `findPreviousMatch` validate the start, moving it out of a surrogate pair.
    let start = model.validate_position(start);
    let mut searcher = Searcher::new(&data);
    if data.multiline {
        return previous_multiline(model, start, &mut searcher, capture);
    }
    previous_line_by_line(model, start, &mut searcher, capture)
}

fn previous_multiline(
    model: &TextModel,
    start: Position,
    searcher: &mut Searcher<'_>,
    capture: bool,
) -> Option<FindMatch> {
    let range = Range::new(Position::new(1, 1), start);
    let matches = do_find_matches_multiline(model, range, searcher, capture, 10 * LIMIT_FIND_COUNT);
    if let Some(last) = matches.last() {
        return Some(last.clone());
    }
    let line_count = model.line_count();
    let end = Position::new(line_count, model.line_max_column(line_count).unwrap_or(1));
    if start.line != line_count || start.column != end.column {
        return previous_multiline(model, end, searcher, capture);
    }
    None
}

fn previous_line_by_line(
    model: &TextModel,
    start: Position,
    searcher: &mut Searcher<'_>,
    capture: bool,
) -> Option<FindMatch> {
    let line_count = model.line_count();
    let first = line_text(model, start.line);
    let text = slice_units(&first, 0, start.column - 1);
    if let Some(r) = find_last_in_line(searcher, &text, start.line, capture) {
        return Some(r);
    }
    for i in 1..=line_count {
        let index = (line_count + start.line - i - 1) % line_count;
        let text = line_text(model, index + 1);
        if let Some(r) = find_last_in_line(searcher, &text, index + 1, capture) {
            return Some(r);
        }
    }
    None
}

fn find_last_in_line(
    searcher: &mut Searcher<'_>,
    text: &[u16],
    line: usize,
    capture: bool,
) -> Option<FindMatch> {
    let mut best = None;
    searcher.reset(0);
    while let Some(m) = searcher.next(text) {
        let r = Range::new(
            Position::new(line, m.start + 1),
            Position::new(line, m.end + 1),
        );
        best = Some(create_find_match(r, &m, text, capture));
    }
    best
}

/// `TextModel.findMatches`: the search over the given ranges (the whole model when `None`), merged where they
/// overlap, then searched range by range with each range's own limit.
pub fn find_matches(
    model: &TextModel,
    params: &SearchParams,
    scopes: Option<Vec<Range>>,
    capture: bool,
    limit: usize,
) -> Vec<FindMatch> {
    let ranges = match scopes {
        Some(list) => list
            .into_iter()
            .map(|r| model.validate_range(r))
            .collect::<Vec<_>>(),
        None => vec![Range::new(Position::new(1, 1), model.end_position())],
    };
    let mut sorted = ranges;
    sorted.sort_by(|a, b| {
        a.start
            .line
            .cmp(&b.start.line)
            .then(a.start.column.cmp(&b.start.column))
    });
    let unique = merge_ranges(sorted);
    if !params.is_regex && !params.search_string.contains(&10) {
        // Monaco's piece-tree walk, which searches the raw buffer and so can match a CR across a break.
        let Some(data) = params.parse_request() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for r in unique {
            out.extend(model.find_matches_line_by_line(r, &data, capture, limit));
        }
        return out;
    }
    let mut out = Vec::new();
    for r in unique {
        out.extend(find_matches_in_range(model, params, r, capture, limit));
    }
    out
}

/// `Range.areIntersecting`: the ranges share a position, and touching ends do not count.
fn ranges_intersect(a: Range, b: Range) -> bool {
    let a_before_b =
        a.end.line < b.start.line || (a.end.line == b.start.line && a.end.column <= b.start.column);
    let b_before_a =
        b.end.line < a.start.line || (b.end.line == a.start.line && b.end.column <= a.start.column);
    !a_before_b && !b_before_a
}

/// The `reduce` in `TextModel.findMatches`: intersecting ranges are joined into their union.
fn merge_ranges(sorted: Vec<Range>) -> Vec<Range> {
    let mut out = Vec::new();
    let mut iter = sorted.into_iter();
    let Some(mut prev) = iter.next() else {
        return out;
    };
    for curr in iter {
        if ranges_intersect(prev, curr) {
            prev = Range::new(
                if prev.start <= curr.start {
                    prev.start
                } else {
                    curr.start
                },
                if prev.end >= curr.end {
                    prev.end
                } else {
                    curr.end
                },
            );
        } else {
            out.push(prev);
            prev = curr;
        }
    }
    out.push(prev);
    out
}
