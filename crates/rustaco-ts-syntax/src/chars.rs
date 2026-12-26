//! Character classes and trivia of the TypeScript scanner, over UTF-16 code units.
//! A code unit or code point of -1 is "past the end", which is in no class.

use crate::generated::unicode::*;

pub const fn u(c: u8) -> i32 {
    c as i32
}

/// `text.charCodeAt(pos)`, with -1 in place of `NaN`.
pub fn at(text: &[u16], pos: usize) -> i32 {
    text.get(pos).map_or(-1, |&c| i32::from(c))
}

/// `text.codePointAt(pos)`.
pub fn code_point_at(text: &[u16], pos: usize) -> i32 {
    let first = at(text, pos);
    if (0xd800..=0xdbff).contains(&first) {
        let second = at(text, pos + 1);
        if (0xdc00..=0xdfff).contains(&second) {
            return (first - 0xd800) * 0x400 + (second - 0xdc00) + 0x10000;
        }
    }
    first
}

pub fn char_size(ch: i32) -> usize {
    if ch >= 0x10000 {
        2
    } else if ch == -1 {
        0
    } else {
        1
    }
}

pub fn push_code_point(out: &mut Vec<u16>, ch: u32) {
    if ch <= 0xffff {
        out.push(ch as u16);
    } else {
        out.push(((ch - 0x10000) / 0x400 + 0xd800) as u16);
        out.push(((ch - 0x10000) % 0x400 + 0xdc00) as u16);
    }
}

pub fn is_white_space_single_line(ch: i32) -> bool {
    matches!(ch, 32 | 9 | 11 | 12 | 160 | 133 | 5760 | 8192..=8203 | 8239 | 8287 | 12288 | 65279)
}

pub fn is_line_break(ch: i32) -> bool {
    matches!(ch, 10 | 13 | 8232 | 8233)
}

pub fn is_white_space_like(ch: i32) -> bool {
    is_white_space_single_line(ch) || is_line_break(ch)
}

/// The `\s` of a JavaScript regular expression.
pub fn is_regex_space(ch: i32) -> bool {
    matches!(ch, 9..=13 | 32 | 160 | 5760 | 8192..=8202 | 8232 | 8233 | 8239 | 8287 | 12288 | 65279)
}

pub fn is_digit(ch: i32) -> bool {
    (u(b'0')..=u(b'9')).contains(&ch)
}

pub fn is_hex_digit(ch: i32) -> bool {
    is_digit(ch) || (u(b'A')..=u(b'F')).contains(&ch) || (u(b'a')..=u(b'f')).contains(&ch)
}

pub fn is_ascii_letter(ch: i32) -> bool {
    (u(b'A')..=u(b'Z')).contains(&ch) || (u(b'a')..=u(b'z')).contains(&ch)
}

pub fn is_word_character(ch: i32) -> bool {
    is_ascii_letter(ch) || is_digit(ch) || ch == u(b'_')
}

pub fn is_octal_digit(ch: i32) -> bool {
    (u(b'0')..=u(b'7')).contains(&ch)
}

fn lookup_in_unicode_map(code: u32, map: &[u32]) -> bool {
    if code < map[0] {
        return false;
    }
    let mut lo = 0;
    let mut hi = map.len();
    while lo + 1 < hi {
        let mut mid = lo + (hi - lo) / 2;
        mid -= mid % 2;
        if map[mid] <= code && code <= map[mid + 1] {
            return true;
        }
        if code < map[mid] {
            hi = mid;
        } else {
            lo = mid + 2;
        }
    }
    false
}

/// `languageVersion` is the `ScriptTarget` number; ES2015 (2) and later use the newer tables.
pub fn is_identifier_start(ch: i32, language_version: u32) -> bool {
    is_ascii_letter(ch)
        || ch == u(b'$')
        || ch == u(b'_')
        || (ch > 127
            && lookup_in_unicode_map(
                ch as u32,
                if language_version >= 2 { &UNICODE_ES_NEXT_IDENTIFIER_START[..] } else { &UNICODE_ES5_IDENTIFIER_START[..] },
            ))
}

pub fn is_identifier_part(ch: i32, language_version: u32) -> bool {
    is_word_character(ch)
        || ch == u(b'$')
        || (ch > 127
            && lookup_in_unicode_map(
                ch as u32,
                if language_version >= 2 { &UNICODE_ES_NEXT_IDENTIFIER_PART[..] } else { &UNICODE_ES5_IDENTIFIER_PART[..] },
            ))
}

pub fn is_identifier_text(name: &[u16], language_version: u32) -> bool {
    let mut ch = code_point_at(name, 0);
    if !is_identifier_start(ch, language_version) {
        return false;
    }
    let mut i = char_size(ch);
    while i < name.len() {
        ch = code_point_at(name, i);
        if !is_identifier_part(ch, language_version) {
            return false;
        }
        i += char_size(ch);
    }
    true
}

const CONFLICT_MARKER_LENGTH: usize = 7;

pub fn is_conflict_marker_trivia(text: &[u16], pos: usize) -> bool {
    if pos == 0 || is_line_break(at(text, pos - 1)) {
        let ch = at(text, pos);
        if pos + CONFLICT_MARKER_LENGTH < text.len() {
            for i in 0..CONFLICT_MARKER_LENGTH {
                if at(text, pos + i) != ch {
                    return false;
                }
            }
            return ch == u(b'=') || at(text, pos + CONFLICT_MARKER_LENGTH) == u(b' ');
        }
    }
    false
}

/// The end of the conflict marker trivia that starts at `pos`; the caller reports the error.
pub fn scan_conflict_marker_trivia(text: &[u16], mut pos: usize) -> usize {
    let ch = at(text, pos);
    let len = text.len();
    if ch == u(b'<') || ch == u(b'>') {
        while pos < len && !is_line_break(at(text, pos)) {
            pos += 1;
        }
    } else {
        while pos < len {
            let current = at(text, pos);
            if (current == u(b'=') || current == u(b'>')) && current != ch && is_conflict_marker_trivia(text, pos) {
                break;
            }
            pos += 1;
        }
    }
    pos
}

/// The end of a `#!` line at the start of the text.
pub fn shebang_end(text: &[u16]) -> Option<usize> {
    if at(text, 0) == u(b'#') && at(text, 1) == u(b'!') {
        let mut pos = 2;
        while pos < text.len() && !is_line_break(at(text, pos)) {
            pos += 1;
        }
        Some(pos)
    } else {
        None
    }
}

/// `skipTrivia` with its defaults, and `inJSDoc`.
pub fn skip_trivia_ex(text: &[u16], mut pos: usize, stop_after_line_break: bool, stop_at_comments: bool, in_js_doc: bool) -> usize {
    let mut can_consume_star = false;
    loop {
        let ch = at(text, pos);
        match ch {
            13 | 10 => {
                if ch == 13 && at(text, pos + 1) == 10 {
                    pos += 1;
                }
                pos += 1;
                if stop_after_line_break {
                    return pos;
                }
                can_consume_star = in_js_doc;
                continue;
            }
            9 | 11 | 12 | 32 => {
                pos += 1;
                continue;
            }
            47 => {
                if !stop_at_comments {
                    if at(text, pos + 1) == 47 {
                        pos += 2;
                        while pos < text.len() && !is_line_break(at(text, pos)) {
                            pos += 1;
                        }
                        can_consume_star = false;
                        continue;
                    }
                    if at(text, pos + 1) == 42 {
                        pos += 2;
                        while pos < text.len() {
                            if at(text, pos) == 42 && at(text, pos + 1) == 47 {
                                pos += 2;
                                break;
                            }
                            pos += 1;
                        }
                        can_consume_star = false;
                        continue;
                    }
                }
            }
            60 | 124 | 61 | 62 => {
                if is_conflict_marker_trivia(text, pos) {
                    pos = scan_conflict_marker_trivia(text, pos);
                    can_consume_star = false;
                    continue;
                }
            }
            35 => {
                if pos == 0 {
                    if let Some(end) = shebang_end(text) {
                        pos = end;
                        can_consume_star = false;
                        continue;
                    }
                }
            }
            42 => {
                if can_consume_star {
                    pos += 1;
                    can_consume_star = false;
                    continue;
                }
            }
            _ => {
                if ch > 127 && is_white_space_like(ch) {
                    pos += 1;
                    continue;
                }
            }
        }
        return pos;
    }
}

pub fn skip_trivia(text: &[u16], pos: usize) -> usize {
    skip_trivia_ex(text, pos, false, false, false)
}

#[derive(Clone, Copy, Debug)]
pub struct CommentRange {
    pub pos: usize,
    pub end: usize,
    /// `SingleLineCommentTrivia` or `MultiLineCommentTrivia`.
    pub kind: u16,
}

/// `iterateCommentRanges`.
fn comment_ranges(text: &[u16], mut pos: usize, trailing: bool) -> Vec<CommentRange> {
    let mut result = Vec::new();
    let mut pending: Option<CommentRange> = None;
    let mut collecting = trailing;
    if pos == 0 {
        collecting = true;
        if let Some(end) = shebang_end(text) {
            pos = end;
        }
    }
    'scan: while pos < text.len() {
        let ch = at(text, pos);
        match ch {
            13 | 10 => {
                if ch == 13 && at(text, pos + 1) == 10 {
                    pos += 1;
                }
                pos += 1;
                if trailing {
                    break 'scan;
                }
                collecting = true;
                continue;
            }
            9 | 11 | 12 | 32 => {
                pos += 1;
                continue;
            }
            47 => {
                let next = at(text, pos + 1);
                if next == 47 || next == 42 {
                    let kind = if next == 47 {
                        crate::kind::SINGLE_LINE_COMMENT_TRIVIA
                    } else {
                        crate::kind::MULTI_LINE_COMMENT_TRIVIA
                    };
                    let start = pos;
                    pos += 2;
                    if next == 47 {
                        while pos < text.len() && !is_line_break(at(text, pos)) {
                            pos += 1;
                        }
                    } else {
                        while pos < text.len() {
                            if at(text, pos) == 42 && at(text, pos + 1) == 47 {
                                pos += 2;
                                break;
                            }
                            pos += 1;
                        }
                    }
                    if collecting {
                        if let Some(range) = pending.take() {
                            result.push(range);
                        }
                        pending = Some(CommentRange { pos: start, end: pos, kind });
                    }
                    continue;
                }
                break 'scan;
            }
            _ => {
                if ch > 127 && is_white_space_like(ch) {
                    pos += 1;
                    continue;
                }
                break 'scan;
            }
        }
    }
    if let Some(range) = pending {
        result.push(range);
    }
    result
}

pub fn leading_comment_ranges(text: &[u16], pos: usize) -> Vec<CommentRange> {
    comment_ranges(text, pos, false)
}

pub fn trailing_comment_ranges(text: &[u16], pos: usize) -> Vec<CommentRange> {
    comment_ranges(text, pos, true)
}

/// `String.prototype.trimEnd`.
pub fn trim_end(text: &[u16]) -> &[u16] {
    let mut end = text.len();
    while end > 0 && is_regex_space(i32::from(text[end - 1])) {
        end -= 1;
    }
    &text[..end]
}

pub fn trim_start(text: &[u16]) -> &[u16] {
    let mut start = 0;
    while start < text.len() && is_regex_space(i32::from(text[start])) {
        start += 1;
    }
    &text[start..]
}
