//! Suggest (IntelliSense completion): the scoring, filtering and sorting of
//! `editor/contrib/suggest/browser/completionModel.js` and `suggest.js`,
//! the fuzzy scorer of `base/common/filters.js` (`fuzzyScore`,
//! `fuzzyScoreGracefulAggressive`, `anyScore`, `createMatches`), the
//! word-based provider's word collection
//! (`editor/common/services/editorWebWorker.js` `$textualSuggest`), and the
//! snippet expansion of `editor/contrib/snippet/browser/snippetParser.js`
//! (text, placeholders, choices, variables and transforms; the session
//! that tracks placeholders while typing is the shell's, over decorations).
//!
//! Strings are UTF-16 code units, as everywhere in the core. Lowercasing
//! follows JavaScript's `toLowerCase`, including that the lowered form may
//! have a different length than the original (Monaco indexes into both).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::js_regex::Regex;
use crate::language_support::lower;
use crate::model::units;

fn is_lower(code: u16) -> bool {
    (97..=122).contains(&code)
}
fn is_upper(code: u16) -> bool {
    (65..=90).contains(&code)
}
fn is_number(code: u16) -> bool {
    (48..=57).contains(&code)
}

/// `isEmojiImprecise` of `base/common/strings.js`.
fn is_emoji_imprecise(x: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&x)
        || x == 8986
        || x == 8987
        || x == 9200
        || x == 9203
        || (9728..=10175).contains(&x)
        || x == 11088
        || x == 11093
        || (127744..=128591).contains(&x)
        || (128640..=128764).contains(&x)
        || (128992..=129008).contains(&x)
        || (129280..=129535).contains(&x)
        || (129648..=129782).contains(&x)
}

/// The code point at a UTF-16 index, as `String.prototype.codePointAt`.
fn code_point_at(value: &[u16], index: usize) -> Option<u32> {
    let first = *value.get(index)? as u32;
    if (0xD800..=0xDBFF).contains(&first) {
        if let Some(&second) = value.get(index + 1) {
            let second = second as u32;
            if (0xDC00..=0xDFFF).contains(&second) {
                return Some((first - 0xD800) * 0x400 + (second - 0xDC00) + 0x10000);
            }
        }
    }
    Some(first)
}

fn is_separator_at_pos(value: &[u16], index: i64) -> bool {
    if index < 0 || index as usize >= value.len() {
        return false;
    }
    let Some(code) = code_point_at(value, index as usize) else {
        return false;
    };
    matches!(
        code,
        95 | 45 | 46 | 32 | 47 | 92 | 39 | 34 | 58 | 36 | 60 | 62 | 40 | 41 | 91 | 93 | 123 | 125
    ) || is_emoji_imprecise(code)
}

fn is_whitespace_at_pos(value: &[u16], index: i64) -> bool {
    if index < 0 || index as usize >= value.len() {
        return false;
    }
    matches!(value[index as usize], 32 | 9)
}

fn is_upper_case_at_pos(pos: usize, word: &[u16], word_low: &[u16]) -> bool {
    word.get(pos) != word_low.get(pos)
}

/// A fuzzy score: the rank and the matched word positions, in the order
/// `createMatches` reads them (last match first), plus the word start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyScore {
    pub score: i32,
    pub word_start: usize,
    /// Matched positions relative to `word_start`, last first.
    pub positions: Vec<usize>,
}

impl FuzzyScore {
    /// `FuzzyScore.Default`.
    pub fn default_score() -> FuzzyScore {
        FuzzyScore {
            score: -100,
            word_start: 0,
            positions: Vec::new(),
        }
    }

    /// `createMatches(score)`: highlight ranges in the word.
    pub fn matches(&self) -> Vec<(usize, usize)> {
        let mut res: Vec<(usize, usize)> = Vec::new();
        for &pos in self.positions.iter().rev() {
            let pos = pos + self.word_start;
            if let Some(last) = res.last_mut() {
                if last.1 == pos {
                    last.1 = pos + 1;
                    continue;
                }
            }
            res.push((pos, pos + 1));
        }
        res
    }
}

const MAX_LEN: usize = 128;

fn is_pattern_in_word(
    pattern_low: &[u16],
    mut pattern_pos: usize,
    pattern_len: usize,
    word_low: &[u16],
    mut word_pos: usize,
    word_len: usize,
    min_word_match_pos: Option<&mut [usize]>,
) -> bool {
    let mut min_word_match_pos = min_word_match_pos;
    while pattern_pos < pattern_len && word_pos < word_len {
        if pattern_low.get(pattern_pos) == word_low.get(word_pos)
            && pattern_low.get(pattern_pos).is_some()
        {
            if let Some(min) = min_word_match_pos.as_deref_mut() {
                min[pattern_pos] = word_pos;
            }
            pattern_pos += 1;
        }
        word_pos += 1;
    }
    pattern_pos == pattern_len
}

#[allow(clippy::too_many_arguments)]
fn do_score(
    pattern: &[u16],
    pattern_low: &[u16],
    pattern_pos: usize,
    pattern_start: usize,
    word: &[u16],
    word_low: &[u16],
    word_pos: usize,
    word_len: usize,
    word_start: usize,
    new_match_start: bool,
    out_first_match_strong: &mut bool,
) -> Option<i32> {
    if pattern_low.get(pattern_pos) != word_low.get(word_pos)
        || pattern_low.get(pattern_pos).is_none()
    {
        return None;
    }
    let mut score = 1;
    let mut is_gap_location = false;
    if word_pos == pattern_pos - pattern_start {
        // common prefix
        score = if pattern.get(pattern_pos) == word.get(word_pos) {
            7
        } else {
            5
        };
    } else if is_upper_case_at_pos(word_pos, word, word_low)
        && (word_pos == 0 || !is_upper_case_at_pos(word_pos - 1, word, word_low))
    {
        // hitting upper-case
        score = if pattern.get(pattern_pos) == word.get(word_pos) {
            7
        } else {
            5
        };
        is_gap_location = true;
    } else if is_separator_at_pos(word_low, word_pos as i64)
        && (word_pos == 0 || !is_separator_at_pos(word_low, word_pos as i64 - 1))
    {
        // hitting a separator
        score = 5;
    } else if is_separator_at_pos(word_low, word_pos as i64 - 1)
        || is_whitespace_at_pos(word_low, word_pos as i64 - 1)
    {
        // post separator
        score = 5;
        is_gap_location = true;
    }
    if score > 1 && pattern_pos == pattern_start {
        *out_first_match_strong = true;
    }
    if !is_gap_location {
        is_gap_location = is_upper_case_at_pos(word_pos, word, word_low)
            || is_separator_at_pos(word_low, word_pos as i64 - 1)
            || is_whitespace_at_pos(word_low, word_pos as i64 - 1);
    }
    if pattern_pos == pattern_start {
        if word_pos > word_start {
            score -= if is_gap_location { 3 } else { 5 };
        }
    } else if new_match_start {
        score += if is_gap_location { 2 } else { 0 };
    } else {
        score += if is_gap_location { 0 } else { 1 };
    }
    if word_pos + 1 == word_len {
        score -= if is_gap_location { 3 } else { 5 };
    }
    Some(score)
}

/// `fuzzyScore(pattern, patternLow, patternStart, word, wordLow, wordStart,
/// options)` of `base/common/filters.js`.
pub fn fuzzy_score(
    pattern: &[u16],
    pattern_low: &[u16],
    pattern_start: usize,
    word: &[u16],
    word_low: &[u16],
    word_start: usize,
    first_match_can_be_weak: bool,
    boost_full_match: bool,
) -> Option<FuzzyScore> {
    let pattern_len = pattern.len().min(MAX_LEN);
    let word_len = word.len().min(MAX_LEN);
    if pattern_start >= pattern_len
        || word_start >= word_len
        || (pattern_len - pattern_start) > (word_len - word_start)
    {
        return None;
    }
    let mut min_word_match_pos = vec![0usize; 2 * MAX_LEN];
    let mut max_word_match_pos = vec![0usize; 2 * MAX_LEN];
    if !is_pattern_in_word(
        pattern_low,
        pattern_start,
        pattern_len,
        word_low,
        word_start,
        word_len,
        Some(&mut min_word_match_pos),
    ) {
        return None;
    }
    // `_fillInMaxWordMatchPos`
    {
        let mut pattern_pos = pattern_len as i64 - 1;
        let mut word_pos = word_len as i64 - 1;
        while pattern_pos >= pattern_start as i64 && word_pos >= word_start as i64 {
            if pattern_low.get(pattern_pos as usize) == word_low.get(word_pos as usize)
                && pattern_low.get(pattern_pos as usize).is_some()
            {
                max_word_match_pos[pattern_pos as usize] = word_pos as usize;
                pattern_pos -= 1;
            }
            word_pos -= 1;
        }
    }
    // Tables indexed [row][column], rows 0..=pattern length, columns
    // 0..=word length, as Monaco's shared tables (only the cells the
    // algorithm writes are read, so fresh tables match).
    let rows = pattern_len - pattern_start + 1;
    let cols = word_len - word_start + 1;
    let mut diag = vec![vec![0i32; cols + 1]; rows + 1];
    let mut table = vec![vec![0i32; cols + 1]; rows + 1];
    let mut arrows = vec![vec![0u8; cols + 1]; rows + 1];
    let mut has_strong_first_match = false;
    let mut row = 1usize;
    let mut column = 1usize;
    for pattern_pos in pattern_start..pattern_len {
        let min_pos = min_word_match_pos[pattern_pos];
        let max_pos = max_word_match_pos[pattern_pos];
        let next_max_pos = if pattern_pos + 1 < pattern_len {
            max_word_match_pos[pattern_pos + 1]
        } else {
            word_len
        };
        column = min_pos - word_start + 1;
        for word_pos in min_pos..next_max_pos {
            let mut score = None;
            if word_pos <= max_pos {
                score = do_score(
                    pattern,
                    pattern_low,
                    pattern_pos,
                    pattern_start,
                    word,
                    word_low,
                    word_pos,
                    word_len,
                    word_start,
                    diag[row - 1][column - 1] == 0,
                    &mut has_strong_first_match,
                );
            }
            let can_come_diag = score.is_some();
            let diag_score = score.map(|s| s + table[row - 1][column - 1]).unwrap_or(0);
            let can_come_left = word_pos > min_pos;
            let left_score = if can_come_left {
                table[row][column - 1] + if diag[row][column - 1] > 0 { -5 } else { 0 }
            } else {
                0
            };
            let can_come_left_left = word_pos > min_pos + 1 && diag[row][column - 1] > 0;
            let left_left_score = if can_come_left_left {
                table[row][column - 2] + if diag[row][column - 2] > 0 { -5 } else { 0 }
            } else {
                0
            };
            if can_come_left_left
                && (!can_come_left || left_left_score >= left_score)
                && (!can_come_diag || left_left_score >= diag_score)
            {
                table[row][column] = left_left_score;
                arrows[row][column] = 3;
                diag[row][column] = 0;
            } else if can_come_left && (!can_come_diag || left_score >= diag_score) {
                table[row][column] = left_score;
                arrows[row][column] = 2;
                diag[row][column] = 0;
            } else if can_come_diag {
                table[row][column] = diag_score;
                arrows[row][column] = 1;
                diag[row][column] = diag[row - 1][column - 1] + 1;
            } else {
                // Monaco throws `not possible`; treat as no match.
                return None;
            }
            column += 1;
        }
        row += 1;
    }
    if !has_strong_first_match && !first_match_can_be_weak {
        return None;
    }
    row -= 1;
    column -= 1;
    let mut result_score = table[row][column];
    let mut positions = Vec::new();
    let mut backwards_diag_length = 0i32;
    let mut max_match_column = 0usize;
    while row >= 1 {
        let mut diag_column = column;
        loop {
            let arrow = arrows[row][diag_column];
            if arrow == 3 {
                diag_column -= 2;
            } else if arrow == 2 {
                diag_column -= 1;
            } else {
                break;
            }
            if diag_column < 1 {
                break;
            }
        }
        if backwards_diag_length > 1
            && pattern_low.get(pattern_start + row - 1)
                == word_low.get(word_start + column - 1)
            && pattern_low.get(pattern_start + row - 1).is_some()
            && !is_upper_case_at_pos(diag_column + word_start - 1, word, word_low)
            && backwards_diag_length + 1 > diag[row][diag_column]
        {
            diag_column = column;
        }
        if diag_column == column {
            backwards_diag_length += 1;
        } else {
            backwards_diag_length = 1;
        }
        if max_match_column == 0 {
            max_match_column = diag_column;
        }
        row -= 1;
        column = diag_column - 1;
        positions.push(column);
    }
    if word_len - word_start == pattern_len && boost_full_match {
        result_score += 2;
    }
    let skipped = max_match_column as i32 - pattern_len as i32;
    result_score -= skipped;
    Some(FuzzyScore {
        score: result_score,
        word_start,
        positions,
    })
}

fn next_typo_permutation(pattern: &[u16], pattern_pos: usize) -> Option<Vec<u16>> {
    if pattern_pos + 1 >= pattern.len() {
        return None;
    }
    let swap1 = pattern[pattern_pos];
    let swap2 = pattern[pattern_pos + 1];
    if swap1 == swap2 {
        return None;
    }
    let mut out = pattern.to_vec();
    out[pattern_pos] = swap2;
    out[pattern_pos + 1] = swap1;
    Some(out)
}

/// `fuzzyScoreGracefulAggressive` (with permutations).
pub fn fuzzy_score_graceful_aggressive(
    pattern: &[u16],
    pattern_low: &[u16],
    pattern_pos: usize,
    word: &[u16],
    word_low: &[u16],
    word_pos: usize,
    first_match_can_be_weak: bool,
    boost_full_match: bool,
) -> Option<FuzzyScore> {
    let mut top = fuzzy_score(
        pattern,
        pattern_low,
        pattern_pos,
        word,
        word_low,
        word_pos,
        first_match_can_be_weak,
        boost_full_match,
    );
    if pattern.len() >= 3 {
        let tries = 7usize.min(pattern.len() - 1);
        for moving in (pattern_pos + 1)..tries {
            if let Some(new_pattern) = next_typo_permutation(pattern, moving) {
                let new_low = lower(&new_pattern);
                if let Some(mut candidate) = fuzzy_score(
                    &new_pattern,
                    &new_low,
                    pattern_pos,
                    word,
                    word_low,
                    word_pos,
                    first_match_can_be_weak,
                    boost_full_match,
                ) {
                    candidate.score -= 3;
                    if top.as_ref().is_none_or(|t| candidate.score > t.score) {
                        top = Some(candidate);
                    }
                }
            }
        }
    }
    top
}

/// `anyScore`.
pub fn any_score(
    pattern: &[u16],
    low_pattern: &[u16],
    mut pattern_pos: usize,
    word: &[u16],
    low_word: &[u16],
    word_pos: usize,
) -> FuzzyScore {
    let max = 13usize.min(pattern.len());
    while pattern_pos < max {
        if let Some(result) =
            fuzzy_score(pattern, low_pattern, pattern_pos, word, low_word, word_pos, true, true)
        {
            return result;
        }
        pattern_pos += 1;
    }
    FuzzyScore {
        score: 0,
        word_start: word_pos,
        positions: Vec::new(),
    }
}

/// One completion item as filtering and sorting read it.
#[derive(Clone, Debug)]
pub struct CompletionItemInfo {
    pub label: Vec<u16>,
    pub filter_text: Option<Vec<u16>>,
    pub sort_text: Option<Vec<u16>>,
    pub kind: i32,
    /// The column the item's edit starts at, and the column completion was
    /// requested at (both 1-based, on the request line).
    pub edit_start_column: usize,
    pub position_column: usize,
    pub invalid: bool,
    /// The locality-bonus distance (`WordDistance.distance`); 0
    /// when the bonus is off.
    pub distance: i64,
}

/// `defaultComparator` of `suggest.js` (sortText, label, kind), with the
/// snippet comparators for `snippetSortOrder` 0 (top) and 2 (bottom).
pub fn initial_sort(items: &[CompletionItemInfo], snippet_sort_order: i32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let label_low: Vec<Vec<u16>> = items.iter().map(|i| lower(&i.label)).collect();
    let sort_low: Vec<Option<Vec<u16>>> = items
        .iter()
        .map(|i| i.sort_text.as_ref().map(|s| lower(s)))
        .collect();
    let default_cmp = |a: usize, b: usize| -> Ordering {
        if let (Some(sa), Some(sb)) = (&sort_low[a], &sort_low[b]) {
            match sa.cmp(sb) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        match items[a].label.cmp(&items[b].label) {
            Ordering::Equal => {}
            other => return other,
        }
        items[a].kind.cmp(&items[b].kind)
    };
    let _ = label_low;
    order.sort_by(|&a, &b| {
        if snippet_sort_order != 1 && items[a].kind != items[b].kind {
            // Snippet is kind 28; top puts it first, bottom last.
            if items[a].kind == 28 {
                return if snippet_sort_order == 0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if items[b].kind == 28 {
                return if snippet_sort_order == 0 {
                    Ordering::Greater
                } else {
                    Ordering::Less
                };
            }
        }
        default_cmp(a, b)
    });
    order
}

/// A filtered item: its index in the source list, its score, the word it
/// was scored against and its index in the source (Monaco's `idx`).
#[derive(Clone, Debug)]
pub struct FilteredItem {
    pub index: usize,
    pub score: FuzzyScore,
    pub word: Vec<u16>,
}

/// `CompletionModel._createCachedState`: filter and sort `source` (the full
/// item list, or the previously filtered items for an incremental refilter)
/// against the line context. `column` is the column completion was
/// requested at; `character_count_delta` how far the cursor has moved
/// since. Distance is the locality-bonus distance each item carries.
#[allow(clippy::too_many_arguments)]
pub fn filter_items(
    source: &[CompletionItemInfo],
    leading_line_content: &[u16],
    character_count_delta: i64,
    column: usize,
    filter_graceful: bool,
    match_on_word_start_only: bool,
    snippet_suggestions: &str,
) -> Vec<FilteredItem> {
    let mut word: Vec<u16> = Vec::new();
    let mut word_low: Vec<u16> = Vec::new();
    let mut target: Vec<FilteredItem> = Vec::new();
    let graceful = filter_graceful && source.len() <= 2000;
    let score_fn = |pattern: &[u16],
                    pattern_low: &[u16],
                    pattern_pos: usize,
                    text: &[u16],
                    text_low: &[u16]|
     -> Option<FuzzyScore> {
        if graceful {
            fuzzy_score_graceful_aggressive(
                pattern,
                pattern_low,
                pattern_pos,
                text,
                text_low,
                0,
                !match_on_word_start_only,
                true,
            )
        } else {
            fuzzy_score(
                pattern,
                pattern_low,
                pattern_pos,
                text,
                text_low,
                0,
                !match_on_word_start_only,
                true,
            )
        }
    };
    for (i, item) in source.iter().enumerate() {
        if item.invalid {
            continue;
        }
        let overwrite_before = item.position_column as i64 - item.edit_start_column as i64;
        let word_len = overwrite_before + character_count_delta
            - (item.position_column as i64 - column as i64);
        if word.len() as i64 != word_len {
            word = if word_len <= 0 {
                Vec::new()
            } else {
                let take = (word_len as usize).min(leading_line_content.len());
                leading_line_content[leading_line_content.len() - take..].to_vec()
            };
            word_low = lower(&word);
        }
        let label_low = lower(&item.label);
        let score = if word_len == 0 {
            FuzzyScore::default_score()
        } else {
            // Skip whitespace until the replace range.
            let mut word_pos = 0usize;
            while (word_pos as i64) < overwrite_before {
                match word.get(word_pos) {
                    Some(32) | Some(9) => word_pos += 1,
                    _ => break,
                }
            }
            if word_pos as i64 >= word_len {
                FuzzyScore::default_score()
            } else if let Some(filter_text) = &item.filter_text {
                let filter_low = lower(filter_text);
                let Some(match_score) =
                    score_fn(&word, &word_low, word_pos, filter_text, &filter_low)
                else {
                    continue;
                };
                if lower(filter_text) == label_low {
                    match_score
                } else {
                    let mut score = any_score(&word, &word_low, word_pos, &item.label, &label_low, 0);
                    score.score = match_score.score;
                    score
                }
            } else {
                let Some(match_score) = score_fn(&word, &word_low, word_pos, &item.label, &label_low)
                else {
                    continue;
                };
                match_score
            }
        };
        target.push(FilteredItem {
            index: i,
            score,
            word: word.clone(),
        });
    }
    target.sort_by(|a, b| {
        if snippet_suggestions == "top" || snippet_suggestions == "bottom" {
            let (ka, kb) = (source[a.index].kind, source[b.index].kind);
            if ka != kb {
                if ka == 28 {
                    return if snippet_suggestions == "top" {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                if kb == 28 {
                    return if snippet_suggestions == "top" {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    };
                }
            }
        }
        // `_compareCompletionItems`: score, distance, idx.
        b.score
            .score
            .cmp(&a.score.score)
            .then(source[a.index].distance.cmp(&source[b.index].distance))
            .then(a.index.cmp(&b.index))
    });
    target
}

/// The 85th-percentile label length (`CompletionModel` stats `pLabelLen`),
/// by Monaco's `quickSelect(labelLengths.length - .85, ...)`.
pub fn p_label_len(lengths: &[usize]) -> usize {
    if lengths.is_empty() {
        return 0;
    }
    let mut sorted = lengths.to_vec();
    sorted.sort_unstable();
    // quickSelect(k) with k = len - 0.85 picks the element that would sit
    // at index floor(k) in sorted order for the comparator used there.
    let k = (lengths.len() as f64 - 0.85).floor() as usize;
    sorted[k.min(sorted.len() - 1)]
}

/// Whether `Number(word)` is not NaN, for the word-based provider. Words
/// come from a word pattern, so this covers the numeric forms one can
/// produce: decimal, hex/octal/binary, exponent and `Infinity`.
pub fn is_number_word(word: &[u16]) -> bool {
    // Prefilter: a word starting with an ASCII letter other than
    // the `I` of `Infinity`, or with `_`/`$`, is never a number,
    // and most words scanned for word-based suggestions are those.
    if let Some(&first) = word.first() {
        if (((0x41..=0x5a).contains(&first) || (0x61..=0x7a).contains(&first)) && first != b'I' as u16)
            || first == b'_' as u16
            || first == b'$' as u16
        {
            return false;
        }
    }
    let text = String::from_utf16_lossy(word);
    let text = text.trim();
    if text.is_empty() {
        return true; // Number('') is 0; Monaco checks !isNaN(Number(word))
    }
    if matches!(text, "Infinity" | "+Infinity" | "-Infinity") {
        return true;
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(rest) = unsigned.strip_prefix(prefix) {
            return !rest.is_empty() && rest.chars().all(|c| c.is_digit(radix));
        }
    }
    // JavaScript numeric literal as Number() reads it.
    let mut chars = unsigned.chars().peekable();
    let mut digits = 0;
    while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
        chars.next();
        digits += 1;
    }
    if chars.peek() == Some(&'.') {
        chars.next();
        while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
            chars.next();
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if matches!(chars.peek(), Some('e') | Some('E')) {
        chars.next();
        if matches!(chars.peek(), Some('+') | Some('-')) {
            chars.next();
        }
        let mut exp_digits = 0;
        while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
            chars.next();
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    chars.next().is_none()
}

/// `$textualSuggest`: the distinct words of the given models' word lists,
/// in first-seen order, without the leading word and without numbers, up
/// to Monaco's limit of 10000 (the check is `seen.size > limit` after
/// adding, so 10001 can be returned).
pub fn word_based_words<'a>(
    models_words: impl IntoIterator<Item = impl IntoIterator<Item = Vec<u16>>>,
    leading_word: Option<&[u16]>,
) -> Vec<Vec<u16>> {
    let mut seen: HashSet<Vec<u16>> = HashSet::new();
    let mut out: Vec<Vec<u16>> = Vec::new();
    'outer: for words in models_words {
        for word in words {
            if Some(word.as_slice()) == leading_word || is_number_word(&word) {
                continue;
            }
            if seen.insert(word.clone()) {
                out.push(word);
            }
            if seen.len() > 10000 {
                break 'outer;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Snippets (`snippetParser.js`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Marker {
    Text(Vec<u16>),
    Placeholder {
        index: u32,
        children: Vec<Marker>,
        transform: Option<Transform>,
    },
    Choice(Vec<Vec<u16>>),
    Variable {
        name: String,
        children: Vec<Marker>,
        transform: Option<Transform>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Transform {
    regexp: Vec<u16>,
    options: String,
    format: Vec<FormatPart>,
}

#[derive(Clone, Debug, PartialEq)]
enum FormatPart {
    Text(Vec<u16>),
    Format {
        index: u32,
        shorthand: Option<String>,
        if_value: Option<Vec<u16>>,
        else_value: Option<Vec<u16>>,
    },
}

fn is_digit(ch: u16) -> bool {
    is_number(ch)
}
fn is_variable_char(ch: u16) -> bool {
    ch == 95 || is_lower(ch) || is_upper(ch)
}

struct Parser<'a> {
    text: &'a [u16],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u16> {
        self.text.get(self.pos).copied()
    }
    fn eat(&mut self, ch: u16) -> bool {
        if self.peek() == Some(ch) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn eat_int(&mut self) -> Option<u32> {
        let start = self.pos;
        while self.peek().is_some_and(is_digit) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        let text = String::from_utf16_lossy(&self.text[start..self.pos]);
        text.parse::<u32>().ok().or(Some(u32::MAX))
    }
    fn eat_variable_name(&mut self) -> Option<String> {
        let start = self.pos;
        if !self.peek().is_some_and(is_variable_char) {
            return None;
        }
        while self
            .peek()
            .is_some_and(|ch| is_variable_char(ch) || is_digit(ch))
        {
            self.pos += 1;
        }
        Some(String::from_utf16_lossy(&self.text[start..self.pos]))
    }

    /// Parses one marker; false at the end or at an unmatched `}`.
    fn parse_one(&mut self, out: &mut Vec<Marker>) -> bool {
        let Some(ch) = self.peek() else {
            return false;
        };
        match ch {
            92 => {
                self.pos += 1;
                match self.peek() {
                    Some(c @ (36 | 125 | 92)) => {
                        self.pos += 1;
                        push_text(out, vec![c]);
                    }
                    _ => push_text(out, vec![92]),
                }
                true
            }
            36 => {
                let save = self.pos;
                self.pos += 1;
                if let Some(index) = self.eat_int() {
                    out.push(Marker::Placeholder {
                        index,
                        children: Vec::new(),
                        transform: None,
                    });
                    return true;
                }
                if let Some(name) = self.eat_variable_name() {
                    out.push(Marker::Variable {
                        name,
                        children: Vec::new(),
                        transform: None,
                    });
                    return true;
                }
                if self.eat(b'{' as u16) {
                    if let Some(index) = self.eat_int() {
                        return self.parse_complex_placeholder(out, index, save);
                    }
                    if let Some(name) = self.eat_variable_name() {
                        return self.parse_complex_variable(out, name, save);
                    }
                }
                self.pos = save;
                // `_parseAnything`: the `$` as text.
                self.pos += 1;
                push_text(out, vec![36]);
                true
            }
            125 => false,
            _ => {
                // A run of plain text up to the next special character.
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if matches!(c, 36 | 92 | 125) {
                        break;
                    }
                    self.pos += 1;
                }
                push_text(out, self.text[start..self.pos].to_vec());
                true
            }
        }
    }

    fn parse_children(&mut self, out: &mut Vec<Marker>) -> bool {
        // Children up to `}`; true when the closing brace was eaten.
        loop {
            if self.eat(b'}' as u16) {
                return true;
            }
            if !self.parse_one(out) {
                return false;
            }
        }
    }

    fn parse_complex_placeholder(
        &mut self,
        out: &mut Vec<Marker>,
        index: u32,
        save: usize,
    ) -> bool {
        if self.eat(b':' as u16) {
            let mut children = Vec::new();
            if self.parse_children(&mut children) {
                out.push(Marker::Placeholder {
                    index,
                    children,
                    transform: None,
                });
            } else {
                // Fallback: `${index:` as text, then the children.
                push_text(out, units(&format!("${{{index}:")));
                out.extend(children);
            }
            return true;
        }
        if index > 0 && self.eat(b'|' as u16) {
            if let Some(options) = self.parse_choice() {
                out.push(Marker::Placeholder {
                    index,
                    children: vec![Marker::Choice(options)],
                    transform: None,
                });
                return true;
            }
            self.pos = save;
            self.pos += 1;
            push_text(out, vec![36]);
            return true;
        }
        if self.eat(b'/' as u16) {
            if let Some(transform) = self.parse_transform() {
                out.push(Marker::Placeholder {
                    index,
                    children: Vec::new(),
                    transform: Some(transform),
                });
                return true;
            }
            self.pos = save;
            self.pos += 1;
            push_text(out, vec![36]);
            return true;
        }
        if self.eat(b'}' as u16) {
            out.push(Marker::Placeholder {
                index,
                children: Vec::new(),
                transform: None,
            });
            return true;
        }
        self.pos = save;
        self.pos += 1;
        push_text(out, vec![36]);
        true
    }

    fn parse_complex_variable(&mut self, out: &mut Vec<Marker>, name: String, save: usize) -> bool {
        if self.eat(b':' as u16) {
            let mut children = Vec::new();
            if self.parse_children(&mut children) {
                out.push(Marker::Variable {
                    name,
                    children,
                    transform: None,
                });
            } else {
                push_text(out, units(&format!("${{{name}:")));
                out.extend(children);
            }
            return true;
        }
        if self.eat(b'/' as u16) {
            if let Some(transform) = self.parse_transform() {
                out.push(Marker::Variable {
                    name,
                    children: Vec::new(),
                    transform: Some(transform),
                });
                return true;
            }
            self.pos = save;
            self.pos += 1;
            push_text(out, vec![36]);
            return true;
        }
        if self.eat(b'}' as u16) {
            out.push(Marker::Variable {
                name,
                children: Vec::new(),
                transform: None,
            });
            return true;
        }
        self.pos = save;
        self.pos += 1;
        push_text(out, vec![36]);
        true
    }

    fn parse_choice(&mut self) -> Option<Vec<Vec<u16>>> {
        let mut options = Vec::new();
        loop {
            // One element: text up to `,` or `|`, with `\,`, `\|`, `\\`.
            let mut value: Vec<u16> = Vec::new();
            loop {
                match self.peek() {
                    None => return None,
                    Some(44) | Some(124) => break,
                    Some(92) => {
                        self.pos += 1;
                        match self.peek() {
                            Some(c @ (44 | 124 | 92)) => {
                                self.pos += 1;
                                value.push(c);
                            }
                            _ => value.push(92),
                        }
                    }
                    Some(c) => {
                        self.pos += 1;
                        value.push(c);
                    }
                }
            }
            if value.is_empty() {
                return None;
            }
            options.push(value);
            if self.eat(b',' as u16) {
                continue;
            }
            if self.eat(b'|' as u16) {
                if self.eat(b'}' as u16) {
                    return Some(options);
                }
                return None;
            }
            return None;
        }
    }

    /// `_parseTransform`, after the opening `/` was eaten.
    fn parse_transform(&mut self) -> Option<Transform> {
        let mut regexp: Vec<u16> = Vec::new();
        loop {
            if self.eat(b'/' as u16) {
                break;
            }
            match self.peek() {
                None => return None,
                Some(92) => {
                    self.pos += 1;
                    if self.eat(b'/' as u16) {
                        regexp.push(47);
                    } else {
                        regexp.push(92);
                    }
                }
                Some(c) => {
                    self.pos += 1;
                    regexp.push(c);
                }
            }
        }
        let mut format: Vec<FormatPart> = Vec::new();
        loop {
            if self.eat(b'/' as u16) {
                break;
            }
            match self.peek() {
                None => return None,
                Some(92) => {
                    self.pos += 1;
                    match self.peek() {
                        Some(c @ (92 | 47)) => {
                            self.pos += 1;
                            push_format_text(&mut format, vec![c]);
                        }
                        _ => push_format_text(&mut format, vec![92]),
                    }
                }
                Some(36) => {
                    if !self.parse_format_string(&mut format) {
                        // `_parseAnything`
                        self.pos += 1;
                        push_format_text(&mut format, vec![36]);
                    }
                }
                Some(c) => {
                    self.pos += 1;
                    push_format_text(&mut format, vec![c]);
                }
            }
        }
        let mut options = String::new();
        loop {
            if self.eat(b'}' as u16) {
                break;
            }
            match self.peek() {
                None => return None,
                Some(c) => {
                    self.pos += 1;
                    options.push_str(&String::from_utf16_lossy(&[c]));
                }
            }
        }
        // An invalid regexp fails the transform, as in Monaco.
        Regex::new(&regexp, &options).ok()?;
        Some(Transform {
            regexp,
            options,
            format,
        })
    }

    fn parse_format_string(&mut self, out: &mut Vec<FormatPart>) -> bool {
        let save = self.pos;
        if !self.eat(b'$' as u16) {
            return false;
        }
        let complex = self.eat(b'{' as u16);
        let Some(index) = self.eat_int() else {
            self.pos = save;
            return false;
        };
        if !complex {
            out.push(FormatPart::Format {
                index,
                shorthand: None,
                if_value: None,
                else_value: None,
            });
            return true;
        }
        if self.eat(b'}' as u16) {
            out.push(FormatPart::Format {
                index,
                shorthand: None,
                if_value: None,
                else_value: None,
            });
            return true;
        }
        if !self.eat(b':' as u16) {
            self.pos = save;
            return false;
        }
        if self.eat(b'/' as u16) {
            let Some(shorthand) = self.eat_variable_name() else {
                self.pos = save;
                return false;
            };
            if !self.eat(b'}' as u16) {
                self.pos = save;
                return false;
            }
            out.push(FormatPart::Format {
                index,
                shorthand: Some(shorthand),
                if_value: None,
                else_value: None,
            });
            return true;
        }
        if self.eat(b'+' as u16) {
            if let Some(if_value) = self.until(b'}' as u16) {
                out.push(FormatPart::Format {
                    index,
                    shorthand: None,
                    if_value: Some(if_value),
                    else_value: None,
                });
                return true;
            }
        } else if self.eat(b'-' as u16) {
            if let Some(else_value) = self.until(b'}' as u16) {
                out.push(FormatPart::Format {
                    index,
                    shorthand: None,
                    if_value: None,
                    else_value: Some(else_value),
                });
                return true;
            }
        } else if self.eat(b'?' as u16) {
            if let Some(if_value) = self.until(b':' as u16) {
                if let Some(else_value) = self.until(b'}' as u16) {
                    out.push(FormatPart::Format {
                        index,
                        shorthand: None,
                        if_value: Some(if_value),
                        else_value: Some(else_value),
                    });
                    return true;
                }
            }
        } else if let Some(else_value) = self.until(b'}' as u16) {
            out.push(FormatPart::Format {
                index,
                shorthand: None,
                if_value: None,
                else_value: Some(else_value),
            });
            return true;
        }
        self.pos = save;
        false
    }

    /// `_until(type)`: text up to the terminator (eaten), unescaping
    /// `\$`, `\}` and `\\`.
    fn until(&mut self, terminator: u16) -> Option<Vec<u16>> {
        let mut value = Vec::new();
        loop {
            match self.peek() {
                None => return None,
                Some(c) if c == terminator => {
                    self.pos += 1;
                    return Some(value);
                }
                Some(92) => {
                    // Only \$ \} \\ are valid escapes here.
                    match self.text.get(self.pos + 1) {
                        Some(36) | Some(125) | Some(92) => {
                            value.push(self.text[self.pos + 1]);
                            self.pos += 2;
                        }
                        _ => return None,
                    }
                }
                Some(c) => {
                    self.pos += 1;
                    value.push(c);
                }
            }
        }
    }
}

fn push_text(out: &mut Vec<Marker>, value: Vec<u16>) {
    if value.is_empty() {
        return;
    }
    if let Some(Marker::Text(last)) = out.last_mut() {
        last.extend(value);
    } else {
        out.push(Marker::Text(value));
    }
}

fn push_format_text(out: &mut Vec<FormatPart>, value: Vec<u16>) {
    if let Some(FormatPart::Text(last)) = out.last_mut() {
        last.extend(value);
    } else {
        out.push(FormatPart::Text(value));
    }
}

fn marker_text(marker: &Marker) -> Vec<u16> {
    match marker {
        Marker::Text(value) => value.clone(),
        Marker::Placeholder { children, .. } | Marker::Variable { children, .. } => {
            children.iter().flat_map(marker_text).collect()
        }
        Marker::Choice(options) => options.first().cloned().unwrap_or_default(),
    }
}

/// Fills in placeholder default values, as `parseFragment` does: the first
/// placeholder of an index that has a value defines it for the others.
fn fill_placeholder_defaults(markers: &mut [Marker]) {
    fn collect(
        markers: &[Marker],
        defaults: &mut HashMap<u32, Vec<Marker>>,
        incomplete: &mut Vec<u32>,
    ) {
        for marker in markers {
            match marker {
                Marker::Placeholder {
                    index, children, ..
                } => {
                    if *index == 0 {
                        defaults.insert(0, Vec::new());
                    } else if !defaults.contains_key(index) && !children.is_empty() {
                        defaults.insert(*index, children.clone());
                    } else if !children.is_empty() && defaults.contains_key(index) {
                        // Has its own value; Monaco still records it as
                        // incomplete only when it has no children. Keep.
                    } else {
                        incomplete.push(*index);
                    }
                    collect(children, defaults, incomplete);
                }
                Marker::Variable { children, .. } => collect(children, defaults, incomplete),
                _ => {}
            }
        }
    }
    fn fill(markers: &mut [Marker], defaults: &HashMap<u32, Vec<Marker>>, stack: &mut HashSet<u32>) {
        for marker in markers.iter_mut() {
            match marker {
                Marker::Placeholder {
                    index,
                    children,
                    transform,
                } => {
                    if children.is_empty() && transform.is_none() {
                        if let Some(default) = defaults.get(index) {
                            if !default.is_empty() {
                                *children = default.clone();
                            }
                        }
                    }
                    if stack.insert(*index) {
                        fill(children, defaults, stack);
                        stack.remove(index);
                    }
                }
                Marker::Variable { children, .. } => fill(children, defaults, stack),
                _ => {}
            }
        }
    }
    let mut defaults = HashMap::new();
    let mut incomplete = Vec::new();
    collect(markers, &mut defaults, &mut incomplete);
    let _ = incomplete;
    fill(markers, &defaults, &mut HashSet::new());
}

/// `FormatString.resolve`.
fn resolve_format(
    shorthand: &Option<String>,
    if_value: &Option<Vec<u16>>,
    else_value: &Option<Vec<u16>>,
    value: &[u16],
) -> Vec<u16> {
    let text = String::from_utf16_lossy(value);
    match shorthand.as_deref() {
        Some("upcase") => return units(&text.to_uppercase()),
        Some("downcase") => return units(&text.to_lowercase()),
        Some("capitalize") => {
            if text.is_empty() {
                return Vec::new();
            }
            let mut chars = text.chars();
            let first = chars.next().unwrap().to_uppercase().collect::<String>();
            return units(&format!("{first}{}", chars.collect::<String>()));
        }
        Some("pascalcase") => {
            let words = word_parts(&text);
            if words.is_empty() {
                return value.to_vec();
            }
            let mut out = String::new();
            for word in words {
                let mut chars = word.chars();
                if let Some(first) = chars.next() {
                    out.extend(first.to_uppercase());
                    out.push_str(chars.as_str());
                }
            }
            return units(&out);
        }
        Some("camelcase") => {
            let words = word_parts(&text);
            if words.is_empty() {
                return value.to_vec();
            }
            let mut out = String::new();
            for (i, word) in words.into_iter().enumerate() {
                let mut chars = word.chars();
                if let Some(first) = chars.next() {
                    if i == 0 {
                        out.extend(first.to_lowercase());
                    } else {
                        out.extend(first.to_uppercase());
                    }
                    out.push_str(chars.as_str());
                }
            }
            return units(&out);
        }
        Some("kebabcase") => return units(&to_kebab_case(&text)),
        Some("snakecase") => {
            let mut out = String::new();
            let mut prev_lower = false;
            for ch in text.chars() {
                if prev_lower && ch.is_uppercase() {
                    out.push('_');
                }
                prev_lower = ch.is_lowercase();
                if ch.is_whitespace() || ch == '-' {
                    if !out.ends_with('_') {
                        out.push('_');
                    }
                } else {
                    out.push(ch);
                }
            }
            return units(&out.to_lowercase());
        }
        _ => {}
    }
    if !value.is_empty() {
        if let Some(if_value) = if_value {
            return if_value.clone();
        }
    } else if let Some(else_value) = else_value {
        return else_value.clone();
    }
    value.to_vec()
}

/// The `[\p{L}0-9]+` word parts of a value.
fn word_parts(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphabetic() || ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn to_kebab_case(value: &str) -> String {
    // Monaco's `_toKebabCase`, with its word-splitting regex approximated
    // by splitting on case boundaries and separators.
    if word_parts(value).is_empty() {
        return value
            .trim()
            .to_lowercase()
            .trim_matches('_')
            .split(|c: char| c.is_whitespace() || c == '_')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join("-");
    }
    let cleaned = value.trim().trim_matches('_');
    let mut words: Vec<String> = Vec::new();
    for part in cleaned.split(|c: char| c.is_whitespace() || c == '_' || c == '-') {
        if part.is_empty() {
            continue;
        }
        // Split camel humps, keeping acronym runs together.
        let chars: Vec<char> = part.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let boundary = (chars[i].is_uppercase() && chars[i - 1].is_lowercase())
                || (chars[i].is_uppercase()
                    && chars[i - 1].is_uppercase()
                    && chars.get(i + 1).is_some_and(|c| c.is_lowercase()))
                || (chars[i].is_ascii_digit() != chars[i - 1].is_ascii_digit()
                    && chars[i - 1].is_alphabetic());
            if boundary {
                words.push(chars[start..i].iter().collect::<String>().to_lowercase());
                start = i;
            }
        }
        words.push(chars[start..].iter().collect::<String>().to_lowercase());
    }
    words.join("-")
}

/// `Transform.resolve(value)`.
fn resolve_transform(transform: &Transform, value: &[u16]) -> Vec<u16> {
    let Ok(regexp) = Regex::new(&transform.regexp, &transform.options) else {
        return value.to_vec();
    };
    let global = transform.options.contains('g');
    let mut out: Vec<u16> = Vec::new();
    let mut last = 0usize;
    let mut did_match = false;
    loop {
        let Some(m) = regexp.exec(value, last) else {
            break;
        };
        did_match = true;
        out.extend_from_slice(&value[last..m.start]);
        out.extend(replace_format(transform, value, &m));
        last = m.end;
        if !global {
            break;
        }
        if m.end == m.start {
            // JavaScript advances past an empty match.
            if last >= value.len() {
                break;
            }
            out.push(value[last]);
            last += 1;
        }
    }
    if !did_match
        && transform.format.iter().any(|part| {
            matches!(part, FormatPart::Format { else_value: Some(_), .. })
        })
    {
        return replace_format(transform, value, &crate::js_regex::Match {
            start: 0,
            end: 0,
            groups: Vec::new(),
        });
    }
    out.extend_from_slice(&value[last..]);
    out
}

fn replace_format(
    transform: &Transform,
    value: &[u16],
    m: &crate::js_regex::Match,
) -> Vec<u16> {
    let mut out = Vec::new();
    for part in &transform.format {
        match part {
            FormatPart::Text(text) => out.extend(text),
            FormatPart::Format {
                index,
                shorthand,
                if_value,
                else_value,
            } => {
                let group: Vec<u16> = if *index == 0 {
                    value[m.start..m.end].to_vec()
                } else {
                    match m.groups.get(*index as usize - 1) {
                        Some(Some((start, end))) => value[*start..*end].to_vec(),
                        _ => Vec::new(),
                    }
                };
                out.extend(resolve_format(shorthand, if_value, else_value, &group));
            }
        }
    }
    out
}

/// One placeholder of an expanded snippet: its index, the ranges it covers
/// in the expanded text (UTF-16 offsets), and its choice options when it
/// is a choice.
#[derive(Clone, Debug, PartialEq)]
pub struct SnippetPlaceholder {
    pub index: u32,
    pub ranges: Vec<(usize, usize)>,
    pub choice: Option<Vec<Vec<u16>>>,
}

/// An expanded snippet: the text to insert and its placeholders, in
/// document order.
#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedSnippet {
    pub text: Vec<u16>,
    pub placeholders: Vec<SnippetPlaceholder>,
}

/// Parses and expands a snippet template. `variables` resolves variable
/// names to values; an unresolved variable keeps its default children, or
/// becomes a placeholder-like empty text when it has none (Monaco turns it
/// into a placeholder named by the variable in the session; here it is
/// reported as a placeholder with index `u32::MAX` only when
/// `unknown_variables_as_placeholders` — the shell does not use that, it
/// records the gap). A final tabstop is appended when the snippet has
/// placeholders and no `$0`, as `parse(template, true, false)` does.
pub fn expand_snippet(
    template: &[u16],
    variables: &HashMap<String, Vec<u16>>,
) -> ExpandedSnippet {
    let mut parser = Parser {
        text: template,
        pos: 0,
    };
    let mut markers = Vec::new();
    while parser.parse_one(&mut markers) {}
    // Any remainder (an unmatched `}`) is text.
    if parser.pos < template.len() {
        push_text(&mut markers, template[parser.pos..].to_vec());
    }
    fill_placeholder_defaults(&mut markers);
    // Resolve variables.
    fn resolve(markers: &mut [Marker], variables: &HashMap<String, Vec<u16>>) {
        for marker in markers.iter_mut() {
            match marker {
                Marker::Variable {
                    name,
                    children,
                    transform,
                } => {
                    resolve(children, variables);
                    if let Some(value) = variables.get(name) {
                        let value = match transform {
                            Some(transform) => resolve_transform(transform, value),
                            None => value.clone(),
                        };
                        *marker = Marker::Text(value);
                    } else if let Some(transform) = transform {
                        let value = resolve_transform(transform, &[]);
                        *marker = Marker::Text(value);
                    }
                    // Unresolved with children: the children stay. Without:
                    // empty text.
                }
                Marker::Placeholder { children, .. } => resolve(children, variables),
                _ => {}
            }
        }
    }
    resolve(&mut markers, variables);
    // Placeholder transforms apply to the placeholder's default value
    // (the value of the first placeholder with that index), as the
    // session's initial text does.
    fn defaults(markers: &[Marker], out: &mut HashMap<u32, Vec<u16>>) {
        for marker in markers {
            match marker {
                Marker::Placeholder {
                    index, children, ..
                } => {
                    let text: Vec<u16> = children.iter().flat_map(marker_text).collect();
                    if !text.is_empty() {
                        out.entry(*index).or_insert(text);
                    }
                    defaults(children, out);
                }
                Marker::Variable { children, .. } => defaults(children, out),
                _ => {}
            }
        }
    }
    let mut default_values = HashMap::new();
    defaults(&markers, &mut default_values);
    fn apply_transforms(markers: &mut [Marker], defaults: &HashMap<u32, Vec<u16>>) {
        for marker in markers.iter_mut() {
            if let Marker::Placeholder {
                index,
                children,
                transform: Some(transform),
            } = marker
            {
                let value = defaults.get(index).cloned().unwrap_or_default();
                let text = resolve_transform(transform, &value);
                *children = vec![Marker::Text(text)];
            }
            match marker {
                Marker::Placeholder { children, .. } | Marker::Variable { children, .. } => {
                    apply_transforms(children, defaults)
                }
                _ => {}
            }
        }
    }
    apply_transforms(&mut markers, &default_values);
    // Ensure a final tabstop when there are placeholders.
    fn has_placeholder(markers: &[Marker]) -> bool {
        markers.iter().any(|m| match m {
            Marker::Placeholder { .. } => true,
            Marker::Variable { children, .. } => has_placeholder(children),
            _ => false,
        })
    }
    fn has_final(markers: &[Marker]) -> bool {
        markers.iter().any(|m| match m {
            Marker::Placeholder { index: 0, .. } => true,
            Marker::Placeholder { children, .. } | Marker::Variable { children, .. } => {
                has_final(children)
            }
            _ => false,
        })
    }
    if has_placeholder(&markers) && !has_final(&markers) {
        markers.push(Marker::Placeholder {
            index: 0,
            children: Vec::new(),
            transform: None,
        });
    }
    // Flatten to text, recording placeholder ranges.
    let mut text: Vec<u16> = Vec::new();
    let mut placeholders: Vec<SnippetPlaceholder> = Vec::new();
    fn flatten(
        markers: &[Marker],
        text: &mut Vec<u16>,
        placeholders: &mut Vec<SnippetPlaceholder>,
    ) {
        for marker in markers {
            match marker {
                Marker::Text(value) => text.extend(value),
                Marker::Choice(options) => {
                    if let Some(first) = options.first() {
                        text.extend(first);
                    }
                }
                Marker::Variable { children, .. } => flatten(children, text, placeholders),
                Marker::Placeholder {
                    index, children, ..
                } => {
                    let start = text.len();
                    let choice = if children.len() == 1 {
                        match &children[0] {
                            Marker::Choice(options) => Some(options.clone()),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    flatten(children, text, placeholders);
                    let end = text.len();
                    // Insert in document order of the placeholder start:
                    // nested placeholders were recorded first, so place
                    // this one before any recorded inside it.
                    let pos = placeholders
                        .iter()
                        .position(|p| p.ranges[0].0 >= start)
                        .unwrap_or(placeholders.len());
                    // Merge with an existing entry of the same index only
                    // when the shell groups them; keep occurrences apart
                    // here by index+range, grouped by the caller. Instead
                    // record one entry per occurrence.
                    placeholders.insert(
                        pos,
                        SnippetPlaceholder {
                            index: *index,
                            ranges: vec![(start, end)],
                            choice,
                        },
                    );
                }
            }
        }
    }
    flatten(&markers, &mut text, &mut placeholders);
    ExpandedSnippet { text, placeholders }
}

/// `SnippetParser.escape`.
pub fn escape_snippet(value: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    for &ch in value {
        if matches!(ch, 36 | 125 | 92) {
            out.push(92);
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(pattern: &str, word: &str) -> Option<(i32, Vec<(usize, usize)>)> {
        let p = units(pattern);
        let w = units(word);
        fuzzy_score(&p, &lower(&p), 0, &w, &lower(&w), 0, false, true)
            .map(|s| (s.score, s.matches()))
    }

    #[test]
    fn fuzzy_prefix_scores() {
        // Exact prefix, exact case: each char 7 (+1 contiguous after the
        // first), last char gap penalty, full-match boost when equal.
        let (s, m) = score("al", "alpha").unwrap();
        assert_eq!(m, vec![(0, 2)]);
        assert!(s > 0);
        assert!(score("zz", "alpha").is_none());
        // Weak first match is rejected when matchOnWordStartOnly.
        assert!(score("lpha", "alpha").is_none());
        // Camel-case hit is strong.
        assert!(score("fb", "fooBar").is_some());
        assert!(score("fB", "fooBar").is_some());
    }

    #[test]
    fn graceful_permutation() {
        let p = units("cnsole");
        let w = units("console");
        let s = fuzzy_score_graceful_aggressive(&p, &lower(&p), 0, &w, &lower(&w), 0, false, true);
        assert!(s.is_some());
    }

    #[test]
    fn filter_orders_by_score_then_initial() {
        let item = |label: &str, kind: i32| CompletionItemInfo {
            label: units(label),
            filter_text: None,
            sort_text: Some(units(label)),
            kind,
            edit_start_column: 1,
            position_column: 3,
            invalid: false,
            distance: 0,
        };
        let items = vec![item("alphabet", 18), item("alpha", 1), item("beta", 4)];
        let order = initial_sort(&items, 1);
        assert_eq!(order, vec![1, 0, 2]);
        let sorted: Vec<_> = order.iter().map(|&i| items[i].clone()).collect();
        let filtered = filter_items(&sorted, &units("al"), 0, 3, true, true, "inline");
        let labels: Vec<String> = filtered
            .iter()
            .map(|f| String::from_utf16_lossy(&sorted[f.index].label))
            .collect();
        assert_eq!(labels, vec!["alpha", "alphabet"]);
    }

    #[test]
    fn snippet_expansion() {
        let vars = HashMap::new();
        let e = expand_snippet(&units("foo($1, ${2:bar})$0"), &vars);
        assert_eq!(String::from_utf16_lossy(&e.text), "foo(, bar)");
        assert_eq!(e.placeholders.len(), 3);
        assert_eq!(e.placeholders[0].index, 1);
        assert_eq!(e.placeholders[1].ranges, vec![(6, 9)]);
        assert_eq!(e.placeholders[2].index, 0);
        // Mirrored default fills the bare tabstop.
        let e = expand_snippet(&units("${1:name} = $1"), &vars);
        assert_eq!(String::from_utf16_lossy(&e.text), "name = name");
        // Choice takes the first option and reports the options.
        let e = expand_snippet(&units("${1|one,two|}"), &vars);
        assert_eq!(String::from_utf16_lossy(&e.text), "one");
        assert_eq!(e.placeholders[0].choice.as_ref().unwrap().len(), 2);
        // Escapes and variables.
        let mut vars = HashMap::new();
        vars.insert("TM_SELECTED_TEXT".to_string(), units("sel"));
        let e = expand_snippet(&units("\\$x $TM_SELECTED_TEXT ${UNKNOWN:def}"), &vars);
        assert_eq!(String::from_utf16_lossy(&e.text), "$x sel def");
        // Transform with upcase.
        let e = expand_snippet(&units("${1:abc} ${1/(.*)/${1:/upcase}/}"), &vars);
        assert_eq!(String::from_utf16_lossy(&e.text), "abc ABC");
    }

    #[test]
    fn word_based() {
        let words = word_based_words(
            vec![vec![units("alpha"), units("beta"), units("alpha"), units("123"), units("al")]],
            Some(&units("al")),
        );
        let labels: Vec<String> = words.iter().map(|w| String::from_utf16_lossy(w)).collect();
        assert_eq!(labels, vec!["alpha", "beta"]);
    }
}
