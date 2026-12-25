//! The colorizer (`editor/standalone/browser/colorizer.js`) and the line renderer it uses
//! (`editor/common/viewLayout/viewLineRenderer.js`, with the input the colorizer builds: no decorations, no
//! whitespace or control-character rendering, no truncation).
//!
//! HTML is built as UTF-16 code units, so a lone surrogate in the text comes out as it went in.

use std::rc::Rc;

use crate::line_tokens::LineTokens;
use crate::monarch::{MonarchError, Registry};
use crate::token_theme::{TokenTheme, DEFAULT_METADATA};

/// `isBasicASCII`.
pub fn is_basic_ascii(line: &[u16]) -> bool {
    line.iter()
        .all(|&c| matches!(c, 0x09 | 0x0a | 0x0d | 0x20..=0x7e))
}

/// `containsRTL`: a character classified R or AL, by the ranges of Monaco's generated expression.
pub fn contains_rtl(line: &[u16]) -> bool {
    const RANGES: &[(u16, u16)] = &[
        (0x05be, 0x05be),
        (0x05c0, 0x05c0),
        (0x05c3, 0x05c3),
        (0x05c6, 0x05c6),
        (0x05d0, 0x05f4),
        (0x0608, 0x0608),
        (0x060b, 0x060b),
        (0x060d, 0x060d),
        (0x061b, 0x064a),
        (0x066d, 0x066f),
        (0x0671, 0x06d5),
        (0x06e5, 0x06e6),
        (0x06ee, 0x06ef),
        (0x06fa, 0x0710),
        (0x0712, 0x072f),
        (0x074d, 0x07a5),
        (0x07b1, 0x07ea),
        (0x07f4, 0x07f5),
        (0x07fa, 0x07fa),
        (0x07fe, 0x0815),
        (0x081a, 0x081a),
        (0x0824, 0x0824),
        (0x0828, 0x0828),
        (0x0830, 0x0858),
        (0x085e, 0x088e),
        (0x08a0, 0x08c9),
        (0x200f, 0x200f),
        (0xfb1d, 0xfb1d),
        (0xfb1f, 0xfb28),
        (0xfb2a, 0xfd3d),
        (0xfd50, 0xfdc7),
        (0xfdf0, 0xfdfc),
        (0xfe70, 0xfefc),
    ];
    // Astral ranges, as high surrogate and the low surrogates that follow it.
    const ASTRAL: &[(u16, &[(u16, u16)])] = &[
        (
            0xd802,
            &[
                (0xdc00, 0xdd1b),
                (0xdd20, 0xde00),
                (0xde10, 0xde35),
                (0xde40, 0xdee4),
                (0xdeeb, 0xdf35),
                (0xdf40, 0xdfff),
            ],
        ),
        (
            0xd803,
            &[
                (0xdc00, 0xdd23),
                (0xde80, 0xdea9),
                (0xdead, 0xdf45),
                (0xdf51, 0xdf81),
                (0xdf86, 0xdff6),
            ],
        ),
        (
            0xd83a,
            &[(0xdc00, 0xdccf), (0xdd00, 0xdd43), (0xdd4b, 0xdfff)],
        ),
        (0xd83b, &[(0xdc00, 0xdebb)]),
    ];
    line.iter().enumerate().any(|(i, &c)| {
        RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
            || ASTRAL.iter().any(|&(high, lows)| {
                c == high
                    && line
                        .get(i + 1)
                        .is_some_and(|next| lows.iter().any(|&(lo, hi)| (lo..=hi).contains(next)))
            })
    })
}

/// `isFullWidthCharacter`.
fn is_full_width(c: u16) -> bool {
    (0x2e80..=0xd7af).contains(&c)
        || (0xf900..=0xfaff).contains(&c)
        || (0xff01..=0xff5e).contains(&c)
        || (0xffe0..=0xffe6).contains(&c)
}

/// One part of a rendered line (`LinePart`): where it ends, its class, and whether it contains RTL text.
struct Part {
    end: usize,
    class: String,
    rtl: bool,
}

/// `transformAndRemoveOverflowing`, without a faux indent and without truncation.
fn parts_of(line: &[u16], line_rtl: bool, tokens: &LineTokens) -> Vec<Part> {
    let len = line.len();
    let mut result = Vec::new();
    let mut start = 0;
    for i in 0..tokens.count() {
        let end = tokens.end_offset(i);
        let class = tokens.class_name(i);
        if end >= len {
            result.push(Part {
                end: len,
                class,
                rtl: line_rtl && contains_rtl(&line[start..len]),
            });
            break;
        }
        result.push(Part {
            end,
            class,
            rtl: line_rtl && contains_rtl(&line[start..end]),
        });
        start = end;
    }
    result
}

/// `splitLargeTokens`: parts longer than 50 are cut, at spaces only when the line is not basic ASCII.
fn split_large(line: &[u16], parts: Vec<Part>, only_at_spaces: bool) -> Vec<Part> {
    const LONG: usize = 50;
    let mut result = Vec::new();
    let mut last_end = 0;
    for part in parts {
        let part_end = part.end;
        if only_at_spaces {
            if last_end + LONG < part.end {
                let mut last_space: Option<usize> = None;
                let mut curr_start = last_end;
                for j in last_end..part.end {
                    if line[j] == 0x20 {
                        last_space = Some(j);
                    }
                    if let Some(space) = last_space {
                        if j - curr_start >= LONG {
                            result.push(Part {
                                end: space + 1,
                                class: part.class.clone(),
                                rtl: part.rtl,
                            });
                            curr_start = space + 1;
                            last_space = None;
                        }
                    }
                }
                if curr_start != part.end {
                    result.push(part);
                }
            } else {
                result.push(part);
            }
        } else {
            let diff = part.end - last_end;
            if diff > LONG {
                let pieces = diff.div_ceil(LONG);
                for j in 1..pieces {
                    result.push(Part {
                        end: last_end + j * LONG,
                        class: part.class.clone(),
                        rtl: part.rtl,
                    });
                }
            }
            result.push(part);
        }
        last_end = part_end;
    }
    result
}

/// `splitLeadingWhitespaceFromRTL`.
fn split_leading_whitespace(line: &[u16], parts: Vec<Part>) -> Vec<Part> {
    let Some(first) = parts.first() else {
        return parts;
    };
    if !first.rtl {
        return parts;
    }
    let mut first_non_whitespace = 0;
    for i in 0..first.end {
        if line[i] != 0x20 && line[i] != 0x09 {
            first_non_whitespace = i;
            break;
        }
    }
    if first_non_whitespace == 0 {
        return parts;
    }
    let mut result = vec![
        Part {
            end: first_non_whitespace,
            class: first.class.clone(),
            rtl: false,
        },
        Part {
            end: first.end,
            class: first.class.clone(),
            rtl: true,
        },
    ];
    result.extend(parts.into_iter().skip(1));
    result
}

/// `renderViewLine2` with the colorizer's input, as HTML code units. `tab_size` is Monaco's number, which is
/// not validated: a tab expands to `tab_size - (visible_column % tab_size)` non-breaking spaces.
pub fn render_line_html(line: &[u16], tokens: &LineTokens, tab_size: f64) -> Vec<u16> {
    if line.is_empty() {
        return "<span><span></span></span>".encode_utf16().collect();
    }
    let basic_ascii = is_basic_ascii(line);
    let rtl = !basic_ascii && contains_rtl(line);
    let parts = parts_of(line, rtl, tokens);
    let parts = if rtl {
        split_leading_whitespace(line, parts)
    } else {
        split_large(line, parts, !basic_ascii)
    };
    let mut out: Vec<u16> = Vec::new();
    let push = |out: &mut Vec<u16>, text: &str| out.extend(text.encode_utf16());
    push(&mut out, "<span>");
    let mut char_index = 0usize;
    let mut visible_column = 0f64;
    for part in &parts {
        push(&mut out, "<span ");
        if part.rtl {
            push(&mut out, "style=\"unicode-bidi:isolate\" ");
        }
        push(&mut out, "class=\"");
        push(&mut out, &part.class);
        push(&mut out, "\">");
        while char_index < part.end {
            let c = line[char_index];
            let mut char_width = 1f64;
            match c {
                0x09 => {
                    let produced = tab_size - (visible_column % tab_size);
                    char_width = produced;
                    let mut space = 1f64;
                    while space <= produced {
                        out.push(0xa0);
                        space += 1.0;
                    }
                }
                0x20 => out.push(0xa0),
                0x3c => push(&mut out, "&lt;"),
                0x3e => push(&mut out, "&gt;"),
                0x26 => push(&mut out, "&amp;"),
                0x00 => push(&mut out, "&#00;"),
                0xfeff | 0x2028 | 0x2029 | 0x0085 => out.push(0xfffd),
                _ => {
                    if is_full_width(c) {
                        char_width += 1.0;
                    }
                    out.push(c);
                }
            }
            visible_column += char_width;
            char_index += 1;
        }
        push(&mut out, "</span>");
    }
    push(&mut out, "</span>");
    out
}

/// `splitLines`: on `\r\n`, `\r` or `\n`.
fn split_lines(text: &[u16]) -> Vec<&[u16]> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < text.len() {
        if text[i] == 0x0d || text[i] == 0x0a {
            lines.push(&text[start..i]);
            if text[i] == 0x0d && text.get(i + 1) == Some(&0x0a) {
                i += 1;
            }
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(&text[start..]);
    lines
}

/// Monaco's `editor.colorize(text, languageId, options)`, without the promise: a language with no tokenizer
/// is fake-colorized in the default class, and every line is followed by `<br/>`.
pub fn colorize(
    reg: &Registry,
    theme: &Rc<TokenTheme>,
    text: &[u16],
    language_id: &str,
    tab_size: f64,
) -> Result<Vec<u16>, MonarchError> {
    let text = if text.first() == Some(&0xfeff) {
        &text[1..]
    } else {
        text
    };
    let lines = split_lines(text);
    let mut out: Vec<u16> = Vec::new();
    let has_tokenizer = reg.is_registered(language_id) && reg.has_tokenizer(language_id)?;
    if !has_tokenizer {
        for line in lines {
            let tokens = LineTokens::from_end_offsets(vec![line.len() as u32, DEFAULT_METADATA], line.len());
            out.extend(render_line_html(line, &tokens, tab_size));
            out.extend("<br/>".encode_utf16());
        }
        return Ok(out);
    }
    let mut state = reg.initial_state_for(language_id)?;
    for line in lines {
        let (tokens, end) = reg.tokenize_line_encoded(language_id, line, true, &state, theme)?;
        state = end;
        let tokens = LineTokens::from_start_offsets(tokens, line.len());
        out.extend(render_line_html(line, &tokens, tab_size));
        out.extend("<br/>".encode_utf16());
    }
    Ok(out)
}

/// Monaco's `_tokenizeToString` (`textToHtmlTokenizer.js`), used by the
/// markdown code-block renderer: one `.monaco-tokenized-source` div,
/// token spans with only `<`, `>` and `&` escaped, `<br/>` between
/// lines and none after the last.
pub fn tokenize_to_string(
    reg: &Registry,
    theme: &Rc<TokenTheme>,
    text: &[u16],
    language_id: &str,
) -> Result<Vec<u16>, MonarchError> {
    let lines = split_lines(text);
    let mut out: Vec<u16> = Vec::new();
    let push = |out: &mut Vec<u16>, text: &str| out.extend(text.encode_utf16());
    push(&mut out, "<div class=\"monaco-tokenized-source\">");
    let has_tokenizer = reg.is_registered(language_id) && reg.has_tokenizer(language_id)?;
    let mut state = if has_tokenizer {
        Some(reg.initial_state_for(language_id)?)
    } else {
        None
    };
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            push(&mut out, "<br/>");
        }
        let tokens = match &state {
            Some(current) => {
                let (tokens, end) =
                    reg.tokenize_line_encoded(language_id, line, true, current, theme)?;
                state = Some(end);
                LineTokens::from_start_offsets(tokens, line.len())
            }
            None => LineTokens::from_end_offsets(
                vec![line.len() as u32, DEFAULT_METADATA],
                line.len(),
            ),
        };
        let mut start = 0usize;
        for i in 0..tokens.count() {
            let end = tokens.end_offset(i).min(line.len());
            push(&mut out, "<span class=\"");
            push(&mut out, &tokens.class_name(i));
            push(&mut out, "\">");
            for &c in &line[start..end] {
                match c {
                    0x3c => push(&mut out, "&lt;"),
                    0x3e => push(&mut out, "&gt;"),
                    0x26 => push(&mut out, "&amp;"),
                    _ => out.push(c),
                }
            }
            push(&mut out, "</span>");
            start = end;
        }
    }
    push(&mut out, "</div>");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monarch::bundled_registry;
    use crate::token_theme;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn text(units: &[u16]) -> String {
        String::from_utf16_lossy(units)
    }

    #[test]
    fn fake_colorize_and_empty_lines() {
        let reg = bundled_registry();
        let theme = token_theme::current_token_theme();
        let html = colorize(&reg, &theme, &units("a b\n"), "plaintext", 4.0).unwrap();
        assert_eq!(
            text(&html),
            "<span><span class=\"mtk1\">a\u{a0}b</span></span><br/><span><span></span></span><br/>"
        );
        let html = colorize(&reg, &theme, &units(""), "no-such-language", 4.0).unwrap();
        assert_eq!(text(&html), "<span><span></span></span><br/>");
    }

    #[test]
    fn tabs_escapes_and_long_tokens() {
        let tokens = LineTokens::from_end_offsets(vec![100, DEFAULT_METADATA], 100);
        let html = render_line_html(&units(&"x".repeat(60)), &tokens, 4.0);
        assert_eq!(
            text(&html),
            format!(
                "<span><span class=\"mtk1\">{}</span><span class=\"mtk1\">{}</span></span>",
                "x".repeat(50),
                "x".repeat(10)
            )
        );
        let line = units("a\t<c>&\"'");
        let tokens = LineTokens::from_end_offsets(vec![line.len() as u32, DEFAULT_METADATA], line.len());
        assert_eq!(
            text(&render_line_html(&line, &tokens, 4.0)),
            "<span><span class=\"mtk1\">a\u{a0}\u{a0}\u{a0}&lt;c&gt;&amp;\"'</span></span>"
        );
    }

    #[test]
    fn rtl_parts_are_isolated() {
        let line = units("  \u{5d0}\u{5d1}");
        let tokens = LineTokens::from_end_offsets(vec![line.len() as u32, DEFAULT_METADATA], line.len());
        assert_eq!(
            text(&render_line_html(&line, &tokens, 4.0)),
            "<span><span class=\"mtk1\">\u{a0}\u{a0}</span><span style=\"unicode-bidi:isolate\" class=\"mtk1\">\u{5d0}\u{5d1}</span></span>"
        );
    }

    #[test]
    fn javascript_is_colorized_with_the_theme() {
        let reg = bundled_registry();
        let theme = token_theme::current_token_theme();
        let html = colorize(&reg, &theme, &units("const x = 1;"), "javascript", 4.0).unwrap();
        let html = text(&html);
        assert!(html.starts_with("<span><span class=\"mtk"), "{html}");
        assert!(html.ends_with("</span><br/>"), "{html}");
        assert!(html.contains("const"), "{html}");
    }
}
