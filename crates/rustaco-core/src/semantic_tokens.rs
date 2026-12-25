//! Semantic tokens: Monaco's `semanticTokensProviderStyling.js`
//! (`toMultilineTokens2` and the styling metadata), the sparse-token
//! merge of `sparseTokensStore.js`, and the document edits validation
//! of `documentSemanticTokens.js`.

use crate::line_tokens::LineTokens;
use crate::position::Range;
use crate::token_theme::{metadata_font_style, metadata_foreground, TokenTheme};

/// `SemanticTokensProviderStylingConstants.NO_STYLING`.
pub const NO_STYLING: u32 = 2147483647;

/// One decoded semantic token: 1-based line, 0-based character offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub metadata: u32,
}

/// The styling metadata for one legend entry, as the standalone theme's
/// `getTokenStyleMetadata` plus `SemanticTokensProviderStyling.
/// getMetadata`: the token type and modifiers joined with `.` are
/// matched against the token theme, and every style field is used.
pub fn styling_metadata(
    theme: &TokenTheme,
    token_types: &[String],
    token_modifiers: &[String],
    token_type_index: u32,
    token_modifier_set: u32,
) -> u32 {
    let Some(token_type) = token_types.get(token_type_index as usize) else {
        return NO_STYLING;
    };
    let mut name = token_type.clone();
    let mut modifier_set = token_modifier_set;
    let mut modifier_index = 0;
    while modifier_set > 0 && modifier_index < token_modifiers.len() {
        if modifier_set & 1 != 0 {
            name.push('.');
            name.push_str(&token_modifiers[modifier_index]);
        }
        modifier_set >>= 1;
        modifier_index += 1;
    }
    let matched = theme.match_metadata(&name);
    let foreground = metadata_foreground(matched);
    let font_style = metadata_font_style(matched);
    let mut metadata = 0u32;
    // Italic, bold, underline, strikethrough: the use bit and the
    // font-style bit at offset 11.
    for (use_bit, style_bit) in [(1u32, 1u32), (2, 2), (4, 4), (8, 8)] {
        if font_style & style_bit != 0 {
            metadata |= style_bit << 11;
        }
        metadata |= use_bit;
    }
    if foreground != 0 {
        metadata |= (foreground << 15) | 16;
    }
    if metadata == 0 {
        NO_STYLING
    } else {
        metadata
    }
}

/// `toMultilineTokens2`, flattened: decode the delta-encoded data,
/// skipping invalid-length, overlapping and unstyled tokens. The
/// previous accepted token alone decides overlap.
pub fn decode(
    data: &[u32],
    token_types: &[String],
    token_modifiers: &[String],
    theme: &TokenTheme,
) -> Vec<SemanticSpan> {
    let token_count = data.len() / 5;
    let mut result = Vec::new();
    let mut last_line_number: i32 = 1;
    let mut last_start_character: i32 = 0;
    let mut prev_line_number: i32 = 0;
    let mut prev_end_character: i32 = 0;
    for token_index in 0..token_count {
        let src = 5 * token_index;
        let delta_line = data[src];
        let delta_character = data[src + 1];
        let line_number = last_line_number.wrapping_add(delta_line as i32);
        let start_character = if delta_line == 0 {
            last_start_character.wrapping_add(delta_character as i32)
        } else {
            delta_character as i32
        };
        let length = data[src + 2];
        let end_character = start_character.wrapping_add(length as i32);
        if end_character <= start_character {
            // Invalid length.
        } else if prev_line_number == line_number && prev_end_character > start_character {
            // Overlaps the previous token.
        } else {
            let metadata = styling_metadata(
                theme,
                token_types,
                token_modifiers,
                data[src + 3],
                data[src + 4],
            );
            if metadata != NO_STYLING && line_number >= 1 && start_character >= 0 {
                result.push(SemanticSpan {
                    line: line_number as usize,
                    start: start_character as usize,
                    end: end_character as usize,
                    metadata,
                });
                prev_line_number = line_number;
                prev_end_character = end_character;
            }
        }
        last_line_number = line_number;
        last_start_character = start_character;
    }
    result
}

/// Why semantic token edits were rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditsError {
    /// The edits delete more than the previous data contains.
    InvalidDeleteCount,
    /// An edit start is outside the previous data.
    InvalidStart,
}

/// Apply `SemanticTokensEdits` to the previous data, as
/// `ModelSemanticColoring._setDocumentSemanticTokens` does: edits are
/// applied last to first, copying the unchanged spans.
pub fn apply_edits(
    previous: &[u32],
    edits: &[(usize, usize, Option<Vec<u32>>)],
) -> Result<Vec<u32>, EditsError> {
    let mut delta_length: i64 = 0;
    for (_, delete_count, data) in edits {
        delta_length += data.as_ref().map_or(0, |d| d.len()) as i64 - *delete_count as i64;
    }
    let dest_length = previous.len() as i64 + delta_length;
    if dest_length < 0 {
        return Err(EditsError::InvalidDeleteCount);
    }
    let mut dest = vec![0u32; dest_length as usize];
    let copy = |src: &[u32], src_offset: usize, dest: &mut [u32], dest_offset: usize, length: usize| {
        let length = length
            .min(dest.len().saturating_sub(dest_offset))
            .min(src.len().saturating_sub(src_offset));
        dest[dest_offset..dest_offset + length]
            .copy_from_slice(&src[src_offset..src_offset + length]);
    };
    let mut src_last_start = previous.len();
    let mut dest_last_start = dest.len();
    for (start, delete_count, data) in edits.iter().rev() {
        if *start > previous.len() {
            return Err(EditsError::InvalidStart);
        }
        let copy_count = src_last_start as i64 - (*start + *delete_count) as i64;
        if copy_count > 0 {
            let copy_count = copy_count as usize;
            copy(
                previous,
                src_last_start - copy_count,
                &mut dest,
                dest_last_start - copy_count,
                copy_count,
            );
            dest_last_start -= copy_count;
        }
        if let Some(data) = data {
            copy(data, 0, &mut dest, dest_last_start - data.len(), data.len());
            dest_last_start -= data.len();
        }
        src_last_start = *start;
    }
    if src_last_start > 0 {
        copy(previous, 0, &mut dest, 0, src_last_start);
    }
    Ok(dest)
}

/// `SparseTokensStore.addSparseTokens`: merge one line's semantic
/// spans over its classic encoded tokens. Semantic foreground and
/// font style replace the classic fields where the use bits are set.
pub fn merge_line(classic: &LineTokens, spans: &[SemanticSpan]) -> LineTokens {
    if classic.text_len() == 0 || spans.is_empty() {
        return classic.clone();
    }
    let a_len = classic.count();
    let mut a_index = 0usize;
    let mut result: Vec<u32> = Vec::new();
    let mut last_end_offset = 0usize;
    let mut emit = |result: &mut Vec<u32>, end_offset: usize, metadata: u32| {
        if end_offset <= last_end_offset {
            return;
        }
        last_end_offset = end_offset;
        result.push(end_offset as u32);
        result.push(metadata);
    };
    for span in spans {
        let b_start = span.start.min(classic.text_len());
        let b_end = span.end.min(classic.text_len());
        let b_metadata = span.metadata;
        let b_mask = ((if b_metadata & 1 != 0 { 2048 } else { 0 })
            | (if b_metadata & 2 != 0 { 4096 } else { 0 })
            | (if b_metadata & 4 != 0 { 8192 } else { 0 })
            | (if b_metadata & 8 != 0 { 16384 } else { 0 })
            | (if b_metadata & 16 != 0 { 16744448u32 } else { 0 })
            | (if b_metadata & 32 != 0 { 4278190080u32 } else { 0 })) as u32;
        let a_mask = !b_mask;
        while a_index < a_len && classic.end_offset(a_index) <= b_start {
            emit(&mut result, classic.end_offset(a_index), classic.metadata(a_index));
            a_index += 1;
        }
        if a_index < a_len && classic.start_offset(a_index) < b_start {
            emit(&mut result, b_start, classic.metadata(a_index));
        }
        while a_index < a_len && classic.end_offset(a_index) < b_end {
            emit(
                &mut result,
                classic.end_offset(a_index),
                (classic.metadata(a_index) & a_mask) | (b_metadata & b_mask),
            );
            a_index += 1;
        }
        if a_index < a_len {
            emit(
                &mut result,
                b_end,
                (classic.metadata(a_index) & a_mask) | (b_metadata & b_mask),
            );
            if classic.end_offset(a_index) == b_end {
                a_index += 1;
            }
        } else {
            let merge_index = a_index.saturating_sub(1).min(a_len - 1);
            emit(
                &mut result,
                b_end,
                (classic.metadata(merge_index) & a_mask) | (b_metadata & b_mask),
            );
        }
    }
    while a_index < a_len {
        emit(&mut result, classic.end_offset(a_index), classic.metadata(a_index));
        a_index += 1;
    }
    LineTokens::from_end_offsets(result, classic.text_len())
}

/// `SparseTokensStore.setPartial`, flattened: remove the existing
/// spans intersecting the (expanded) range, then insert the new ones.
pub fn set_partial(
    spans: &mut Vec<SemanticSpan>,
    range: Range,
    new_spans: Vec<SemanticSpan>,
) {
    let (mut start_line, mut start_char) = (range.start.line, range.start.column - 1);
    let (mut end_line, mut end_char) = (range.end.line, range.end.column - 1);
    if let (Some(first), Some(last)) = (new_spans.first(), new_spans.last()) {
        if (first.line, first.start) < (start_line, start_char) {
            start_line = first.line;
            start_char = first.start;
        }
        if (last.line, last.end) > (end_line, end_char) {
            end_line = last.line;
            end_char = last.end;
        }
    }
    spans.retain(|span| {
        // `SparseMultilineTokensStorage.removeTokens`: a token touching
        // the range boundary is removed too.
        let after_start =
            span.line > start_line || (span.line == start_line && span.end >= start_char);
        let before_end =
            span.line < end_line || (span.line == end_line && span.start <= end_char);
        !(after_start && before_end)
    });
    spans.extend(new_spans);
    spans.sort_by_key(|span| (span.line, span.start));
}

/// Move spans with a content edit, as `SparseMultilineTokens.
/// acceptEdit` does in outline: delete the range, then insert the
/// text. Spans intersecting the deleted range shrink or go; spans
/// after it shift.
pub fn adjust_for_edit(
    spans: &mut Vec<SemanticSpan>,
    range: Range,
    eol_count: usize,
    first_line_length: usize,
    last_line_length: usize,
) {
    let start = (range.start.line, range.start.column - 1);
    let end = (range.end.line, range.end.column - 1);
    if start != end {
        let mut kept = Vec::with_capacity(spans.len());
        for mut span in spans.drain(..) {
            let span_start = (span.line, span.start);
            let span_end = (span.line, span.end);
            if span_end <= start {
                kept.push(span);
            } else if span_start >= end {
                // Shift to the deletion start.
                if span.line == end.0 {
                    span.line = start.0;
                    span.start = start.1 + (span.start - end.1);
                    span.end = start.1 + (span.end - end.1);
                } else {
                    span.line -= end.0 - start.0;
                }
                kept.push(span);
            } else if span_start < start && span_end > end && span.line == start.0 && end.0 == start.0 {
                span.end -= end.1 - start.1;
                kept.push(span);
            } else if span_start < start && span.line == start.0 {
                span.end = start.1;
                if span.end > span.start {
                    kept.push(span);
                }
            } else if span_end > end && span.line == end.0 {
                span.line = start.0;
                span.start = start.1;
                span.end = start.1 + (span.end - end.1);
                kept.push(span);
            }
            // Otherwise the span is inside the deletion.
        }
        *spans = kept;
    }
    if eol_count == 0 && first_line_length == 0 {
        return;
    }
    let insert_end_line = start.0 + eol_count;
    let insert_end_char = if eol_count == 0 {
        start.1 + first_line_length
    } else {
        last_line_length
    };
    for span in spans.iter_mut() {
        if (span.line, span.start) >= start {
            if span.line == start.0 {
                span.line = insert_end_line;
                span.start = insert_end_char + (span.start - start.1);
                span.end = insert_end_char + (span.end - start.1);
            } else {
                span.line += eol_count;
            }
        } else if span.line == start.0 && span.end > start.1 && eol_count == 0 {
            span.end += first_line_length;
        }
    }
    spans.retain(|span| span.end > span.start);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token_theme::TokenThemeRule;

    fn theme() -> TokenTheme {
        let rule = |token: &str, foreground: &str, font_style: &str| TokenThemeRule {
            token: token.to_string(),
            foreground: Some(foreground.to_string()),
            background: None,
            font_style: Some(font_style.to_string()),
        };
        TokenTheme::create(
            &[
                rule("", "d4d4d4", ""),
                rule("variable", "9cdcfe", ""),
                rule("variable.readonly", "4fc1ff", "italic"),
                rule("keyword", "569cd6", "bold"),
            ],
            &[],
        )
        .unwrap()
    }

    #[test]
    fn decode_delta_and_modifiers() {
        let types = vec!["variable".to_string(), "keyword".to_string()];
        let modifiers = vec!["readonly".to_string()];
        // Line 1 chars 0-3 variable.readonly, chars 5-8 keyword,
        // line 3 chars 2-4 variable; overlapping and unknown skipped.
        let data = vec![
            0, 0, 3, 0, 1, //
            0, 5, 3, 1, 0, //
            0, 1, 2, 0, 0, // overlaps keyword
            2, 2, 2, 0, 0, //
            0, 3, 0, 0, 0, // invalid length
            0, 1, 2, 9, 0, // unknown type
        ];
        let spans = decode(&data, &types, &modifiers, &theme());
        assert_eq!(spans.len(), 3);
        assert_eq!((spans[0].line, spans[0].start, spans[0].end), (1, 0, 3));
        assert_eq!((spans[1].line, spans[1].start, spans[1].end), (1, 5, 8));
        assert_eq!((spans[2].line, spans[2].start, spans[2].end), (3, 2, 4));
        // Italic use bit and style bit on the readonly variable.
        assert_ne!(spans[0].metadata & 1, 0);
        assert_ne!(spans[0].metadata & (1 << 11), 0);
        // Bold on the keyword.
        assert_ne!(spans[1].metadata & (2 << 11), 0);
        assert_eq!(spans[1].metadata & (1 << 11), 0);
    }

    #[test]
    fn edits_apply_and_validate() {
        let previous = vec![0, 0, 3, 0, 0, 0, 5, 3, 1, 0];
        let applied = apply_edits(&previous, &[(5, 5, Some(vec![1, 0, 2, 0, 0]))]).unwrap();
        assert_eq!(applied, vec![0, 0, 3, 0, 0, 1, 0, 2, 0, 0]);
        assert_eq!(
            apply_edits(&previous, &[(0, 20, None)]),
            Err(EditsError::InvalidDeleteCount)
        );
        assert_eq!(
            apply_edits(&previous, &[(11, 0, Some(vec![0]))]),
            Err(EditsError::InvalidStart)
        );
    }

    #[test]
    fn merge_overrides_foreground_and_style() {
        let classic = LineTokens::from_end_offsets(vec![5, (1 << 15) | 7, 10, (2 << 15) | 7], 10);
        let span = SemanticSpan {
            line: 1,
            start: 3,
            end: 7,
            metadata: 1 | 2 | 4 | 8 | 16 | (1 << 11) | (9 << 15),
        };
        let merged = merge_line(&classic, &[span]);
        assert_eq!(
            merged.raw(),
            &[
                3,
                (1 << 15) | 7,
                5,
                (9 << 15) | (1 << 11) | 7,
                7,
                (9 << 15) | (1 << 11) | 7,
                10,
                (2 << 15) | 7,
            ]
        );
    }
}
