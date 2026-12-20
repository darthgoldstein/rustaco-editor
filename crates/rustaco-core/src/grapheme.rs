//! Monaco's grapheme cluster boundaries, from `base/common/strings.js`: `GraphemeBreakTree`,
//! `breakBetweenGraphemeBreakType`, `GraphemeIterator`, `nextCharLength` and `prevCharLength`.
//!
//! The break data is `GRAPHEME_BREAK_TABLE`, generated from Monaco's own source by
//! `scripts/generate-grapheme-table.cjs`. Text is UTF-16 code units, as in the rest of the core.

use crate::grapheme_table::GRAPHEME_BREAK_TABLE;

/// Monaco's `GraphemeBreakType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BreakType {
    Other = 0,
    Prepend = 1,
    Cr = 2,
    Lf = 3,
    Control = 4,
    Extend = 5,
    RegionalIndicator = 6,
    SpacingMark = 7,
    L = 8,
    V = 9,
    T = 10,
    Lv = 11,
    Lvt = 12,
    Zwj = 13,
    ExtendedPictographic = 14,
}

impl BreakType {
    fn from_table(value: u32) -> Self {
        match value {
            1 => Self::Prepend,
            2 => Self::Cr,
            3 => Self::Lf,
            4 => Self::Control,
            5 => Self::Extend,
            6 => Self::RegionalIndicator,
            7 => Self::SpacingMark,
            8 => Self::L,
            9 => Self::V,
            10 => Self::T,
            11 => Self::Lv,
            12 => Self::Lvt,
            13 => Self::Zwj,
            14 => Self::ExtendedPictographic,
            _ => Self::Other,
        }
    }
}

/// `GraphemeBreakTree.getGraphemeBreakType`: ASCII is classified directly, and everything else is looked
/// up in the range table, which is searched as an implicit binary tree from node 1.
fn break_type(code_point: u32) -> BreakType {
    if code_point < 32 {
        return match code_point {
            10 => BreakType::Lf,
            13 => BreakType::Cr,
            _ => BreakType::Control,
        };
    }
    if code_point < 127 {
        return BreakType::Other;
    }
    let node_count = GRAPHEME_BREAK_TABLE.len() / 3;
    let mut node = 1;
    while node <= node_count {
        // Monaco reads past the last range here as `undefined`. Every break rule treats that the same as
        // `Other`, so the lookup returns `Other`.
        if 3 * node + 2 >= GRAPHEME_BREAK_TABLE.len() {
            return BreakType::Other;
        }
        let first = GRAPHEME_BREAK_TABLE[3 * node];
        let last = GRAPHEME_BREAK_TABLE[3 * node + 1];
        if code_point < first {
            node *= 2;
        } else if code_point > last {
            node = 2 * node + 1;
        } else {
            return BreakType::from_table(GRAPHEME_BREAK_TABLE[3 * node + 2]);
        }
    }
    BreakType::Other
}

/// `breakBetweenGraphemeBreakType`: whether a grapheme boundary lies between two adjacent code points, by the
/// rules of UAX #29 as Monaco states them. Rules GB12 and GB13 are applied in their simplified form, as
/// Monaco does: two regional indicators never break here.
fn break_between(a: BreakType, b: BreakType) -> bool {
    use BreakType as T;
    if a == T::Other {
        return b != T::Extend && b != T::SpacingMark;
    }
    // GB3: CR × LF. GB4 and GB5: break before and after controls, CR and LF.
    if a == T::Cr && b == T::Lf {
        return false;
    }
    if matches!(a, T::Control | T::Cr | T::Lf) {
        return true;
    }
    if matches!(b, T::Control | T::Cr | T::Lf) {
        return true;
    }
    // GB6 to GB8: Hangul syllables.
    if a == T::L && matches!(b, T::L | T::V | T::Lv | T::Lvt) {
        return false;
    }
    if matches!(a, T::Lv | T::V) && matches!(b, T::V | T::T) {
        return false;
    }
    if matches!(a, T::Lvt | T::T) && b == T::T {
        return false;
    }
    // GB9: × (Extend | ZWJ). GB9a: × SpacingMark. GB9b: Prepend ×.
    if matches!(b, T::Extend | T::Zwj) {
        return false;
    }
    if b == T::SpacingMark {
        return false;
    }
    if a == T::Prepend {
        return false;
    }
    // GB11: ZWJ × Extended_Pictographic.
    if a == T::Zwj && b == T::ExtendedPictographic {
        return false;
    }
    // GB12 and GB13, simplified.
    if a == T::RegionalIndicator && b == T::RegionalIndicator {
        return false;
    }
    // GB999: break everywhere else.
    true
}

/// `getNextCodePoint(str, len, offset)`: the code point that starts at `offset`, and how many code units it
/// spans (`CodePointIterator.nextCodePoint` advances by 2 for a supplementary code point, otherwise 1).
fn next_code_point(text: &[u16], offset: usize) -> (u32, usize) {
    let unit = text[offset] as u32;
    if (0xD800..=0xDBFF).contains(&unit) && offset + 1 < text.len() {
        let next = text[offset + 1] as u32;
        if (0xDC00..=0xDFFF).contains(&next) {
            let cp = ((unit - 0xD800) << 10) + (next - 0xDC00) + 0x10000;
            return (cp, 2);
        }
    }
    (unit, 1)
}

/// `getPrevCodePoint(str, offset)`: the code point that ends just before `offset`, and how many code units
/// it spans.
fn prev_code_point(text: &[u16], offset: usize) -> (u32, usize) {
    let unit = text[offset - 1] as u32;
    if (0xDC00..=0xDFFF).contains(&unit) && offset > 1 {
        let prev = text[offset - 2] as u32;
        if (0xD800..=0xDBFF).contains(&prev) {
            let cp = ((prev - 0xD800) << 10) + (unit - 0xDC00) + 0x10000;
            return (cp, 2);
        }
    }
    (unit, 1)
}

/// `GraphemeIterator.nextGraphemeLength` from `offset`: the length in code units of the cluster that starts
/// there.
///
/// Monaco reads one code point past the end of the text, which is `NaN`. That reads as the break type of
/// the first range, and it moves the iterator one unit beyond the end. The result of 1 comes from that, and
/// the callers never ask for it on a real cluster.
pub(crate) fn next_grapheme_length(text: &[u16], offset: usize) -> usize {
    if offset >= text.len() {
        return 1;
    }
    let mut position = offset;
    let (cp, advance) = next_code_point(text, position);
    position += advance;
    let mut current = break_type(cp);
    while position < text.len() {
        let before = position;
        let (cp, advance) = next_code_point(text, position);
        position += advance;
        let next = break_type(cp);
        if break_between(current, next) {
            position = before;
            break;
        }
        current = next;
    }
    position - offset
}

/// `GraphemeIterator.prevGraphemeLength` from `offset`: the length in code units of the cluster that ends
/// there. At offset 0, Monaco reads `NaN` before the text, and the result is 1, as for
/// [`next_grapheme_length`].
pub(crate) fn prev_grapheme_length(text: &[u16], offset: usize) -> usize {
    if offset == 0 {
        return 1;
    }
    let mut position = offset;
    let (cp, advance) = prev_code_point(text, position);
    position -= advance;
    let mut current = break_type(cp);
    while position > 0 {
        let before = position;
        let (cp, advance) = prev_code_point(text, position);
        position -= advance;
        let previous = break_type(cp);
        if break_between(previous, current) {
            position = before;
            break;
        }
        current = previous;
    }
    offset - position
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn combining_marks_stay_with_their_base() {
        // "e" followed by U+0301 COMBINING ACUTE ACCENT is one cluster of two units.
        let text = units("e\u{0301}x");
        assert_eq!(next_grapheme_length(&text, 0), 2);
        assert_eq!(prev_grapheme_length(&text, 2), 2);
    }

    #[test]
    fn crlf_is_one_cluster() {
        let text = units("\r\nx");
        assert_eq!(next_grapheme_length(&text, 0), 2);
        assert_eq!(prev_grapheme_length(&text, 2), 2);
    }

    #[test]
    fn zwj_sequences_and_flags_are_one_cluster() {
        // Man, ZWJ, woman, ZWJ, girl: one cluster of 8 units.
        let family = units("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}");
        assert_eq!(next_grapheme_length(&family, 0), family.len());
        assert_eq!(prev_grapheme_length(&family, family.len()), family.len());
        // Monaco never breaks between two regional indicators (its simplified GB12 and GB13), so three in a
        // row are one cluster here, unlike the full UAX #29 rule that pairs them.
        let flags = units("\u{1F1FA}\u{1F1F8}\u{1F1EB}");
        assert_eq!(next_grapheme_length(&flags, 0), 6);
    }

    #[test]
    fn hangul_jamo_form_one_syllable() {
        // Leading consonant, vowel, trailing consonant: one syllable.
        let text = units("\u{1100}\u{1161}\u{11A8}");
        assert_eq!(next_grapheme_length(&text, 0), 3);
    }

    #[test]
    fn plain_text_is_one_unit_per_cluster() {
        let text = units("abc");
        assert_eq!(next_grapheme_length(&text, 0), 1);
        assert_eq!(prev_grapheme_length(&text, 3), 1);
    }
}
