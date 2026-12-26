//! The small contrib features (`comment`, `bracketMatching`, `smartSelect`,
//! `gotoError`, `unicodeHighlighter`): the computations behind their actions,
//! ported from the pinned Monaco 0.58.0 ESM. The controller glue is in
//! `web/rustaco.js`; positions are 1-based and columns count UTF-16 units.

use serde_json::{json, Value};

use crate::monarch::bundled_registry;

fn num(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn lines_of(input: &Value) -> Vec<String> {
    // The shell sends the model text as one string (`text`); an
    // array of lines is still accepted for tests.
    if let Some(text) = input.get("text").and_then(Value::as_str) {
        return text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
            .collect();
    }
    input
        .get("lines")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|l| l.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn conf(input: &Value) -> Option<Value> {
    let id = input.get("languageId").and_then(Value::as_str)?;
    // The actions run on a model in this language, which Monaco has
    // already encountered; asking here keeps that true for a caller
    // that only names the language.
    bundled_registry().request_basic_language(id);
    bundled_registry().conf(id)
}

fn u16len(s: &str) -> i64 {
    s.encode_utf16().count() as i64
}

/// Byte index in `s` of UTF-16 column `col` (1-based), clamped.
fn byte_at_col(s: &str, col: i64) -> usize {
    let mut units = 0i64;
    for (i, c) in s.char_indices() {
        if units >= col - 1 {
            return i;
        }
        units += c.len_utf16() as i64;
    }
    s.len()
}

fn first_non_ws(s: &str) -> Option<i64> {
    let mut units = 0i64;
    for c in s.chars() {
        if c != ' ' && c != '\t' {
            return Some(units);
        }
        units += c.len_utf16() as i64;
    }
    None
}

fn edit(sl: i64, sc: i64, el: i64, ec: i64, text: &str) -> Value {
    json!({
        "startLineNumber": sl, "startColumn": sc,
        "endLineNumber": el, "endColumn": ec, "text": text,
    })
}

fn sel_json(s: &Sel) -> Value {
    json!({
        "selectionStartLineNumber": s.anchor_line,
        "selectionStartColumn": s.anchor_col,
        "positionLineNumber": s.pos_line,
        "positionColumn": s.pos_col,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sel {
    anchor_line: i64,
    anchor_col: i64,
    pos_line: i64,
    pos_col: i64,
}

impl Sel {
    fn start(&self) -> (i64, i64) {
        (self.anchor_line, self.anchor_col).min((self.pos_line, self.pos_col))
    }
    fn end(&self) -> (i64, i64) {
        (self.anchor_line, self.anchor_col).max((self.pos_line, self.pos_col))
    }
    fn is_empty(&self) -> bool {
        self.anchor_line == self.pos_line && self.anchor_col == self.pos_col
    }
}

fn sels_of(input: &Value) -> Vec<Sel> {
    input
        .get("selections")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|s| Sel {
                    anchor_line: num(s, "selectionStartLineNumber"),
                    anchor_col: num(s, "selectionStartColumn"),
                    pos_line: num(s, "positionLineNumber"),
                    pos_col: num(s, "positionColumn"),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn has_needle_at(haystack: &str, needle: &str, offset: i64) -> bool {
    if offset < 0 {
        return false;
    }
    let start = byte_at_col(haystack, offset + 1);
    let rest = &haystack[start..];
    // `_haystackHasNeedleAtOffset`: ASCII case-insensitive.
    let h: Vec<char> = rest.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    if h.len() < n.len() {
        return false;
    }
    h[..n.len()]
        .iter()
        .zip(&n)
        .all(|(a, b)| a == b || a.to_ascii_lowercase() == b.to_ascii_lowercase())
}

// -- comment -----------------------------------------------------------------

struct LineData {
    ignore: bool,
    offset: i64,
    length: i64,
}

fn block_ops_remove(sl: i64, sc: i64, el: i64, ec: i64, start: &str, end: &str) -> Vec<Value> {
    // `_createRemoveBlockCommentOperations` over the range between the tokens.
    if (sl, sc) != (el, ec) {
        vec![
            edit(sl, sc - u16len(start), sl, sc, ""),
            edit(el, ec, el, ec + u16len(end), ""),
        ]
    } else {
        vec![edit(sl, sc - u16len(start), el, ec + u16len(end), "")]
    }
}

fn block_ops_add(
    sl: i64,
    sc: i64,
    el: i64,
    ec: i64,
    start: &str,
    end: &str,
    insert_space: bool,
) -> Vec<Value> {
    if (sl, sc) != (el, ec) {
        vec![
            edit(
                sl,
                sc,
                sl,
                sc,
                &format!("{start}{}", if insert_space { " " } else { "" }),
            ),
            edit(
                el,
                ec,
                el,
                ec,
                &format!("{}{end}", if insert_space { " " } else { "" }),
            ),
        ]
    } else {
        vec![edit(sl, sc, el, ec, &format!("{start}  {end}"))]
    }
}

/// One selection of `LineCommentCommand`: returns (edits, delta_column,
/// move_end_down).
fn line_comment_one(
    lines: &[String],
    sel: &Sel,
    ignore_first: bool,
    kind: i64,
    insert_space: bool,
    ignore_empty: bool,
    indent_size: i64,
    conf: &Option<Value>,
) -> (Vec<Value>, i64, bool) {
    let (mut sl, _sc) = sel.start();
    let (mut el, mut ec) = sel.end();
    let mut move_end_down = false;
    if sl == el && ignore_first {
        let max_col = u16len(&lines[(sl - 1) as usize]) + 1;
        let text = if sl as usize == lines.len() { "" } else { "\n" };
        return (vec![edit(sl, max_col, sl + 1, 1, text)], 0, false);
    }
    if sl < el && ec == 1 {
        move_end_down = true;
        el -= 1;
        ec = u16len(&lines[(el - 1) as usize]) + 1;
    }
    let _ = ec;
    let comments = conf.as_ref().and_then(|c| c.get("comments"));
    let line_token = comments
        .and_then(|c| c.get("lineComment"))
        .and_then(Value::as_str);
    let Some(token) = line_token else {
        return block_comment_fallback(lines, sel, sl, el, insert_space, conf);
    };
    let no_indent = comments
        .and_then(|c| c.get("lineCommentNoIndent"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut data: Vec<LineData> = (sl..=el)
        .map(|_| LineData {
            ignore: false,
            offset: 0,
            length: u16len(token),
        })
        .collect();
    let mut only_ws = true;
    let mut should_remove = kind != 1;
    for (i, line_no) in (sl..=el).enumerate() {
        let content = &lines[(line_no - 1) as usize];
        if line_no == sl && ignore_first {
            data[i].ignore = true;
            continue;
        }
        let Some(start_offset) = first_non_ws(content) else {
            data[i].ignore = ignore_empty;
            data[i].offset = if no_indent { 0 } else { u16len(content) };
            continue;
        };
        only_ws = false;
        let offset = if no_indent { 0 } else { start_offset };
        data[i].offset = offset;
        if should_remove && !has_needle_at(content, token, offset) {
            if kind == 0 {
                should_remove = false;
            } else if kind == 2 {
                data[i].ignore = true;
            }
        }
        if should_remove && insert_space {
            let end_offset = start_offset + data[i].length;
            let byte = byte_at_col(content, end_offset + 1);
            if content[byte..].starts_with(' ') {
                data[i].length += 1;
            }
        }
    }
    if kind == 0 && only_ws {
        should_remove = false;
        for d in &mut data {
            d.ignore = false;
        }
    }
    let mut ops = Vec::new();
    let mut delta = 0i64;
    if should_remove {
        for (i, d) in data.iter().enumerate() {
            if d.ignore {
                continue;
            }
            let line_no = sl + i as i64;
            ops.push(edit(
                line_no,
                d.offset + 1,
                line_no,
                d.offset + d.length + 1,
                "",
            ));
        }
    } else {
        normalize_insertion(lines, &mut data, sl, indent_size);
        let after = if insert_space { " " } else { "" };
        for (i, d) in data.iter().enumerate() {
            if d.ignore {
                continue;
            }
            let line_no = sl + i as i64;
            let text = format!("{token}{after}");
            if line_no == sel.pos_line
                && d.offset + 1 == sel.pos_col
                && u16len(&lines[(line_no - 1) as usize]) + 1 == sel.pos_col
            {
                delta = u16len(&text);
            }
            ops.push(edit(line_no, d.offset + 1, line_no, d.offset + 1, &text));
        }
    }
    let _ = &mut sl;
    (ops, delta, move_end_down)
}

fn next_visible(current: i64, indent_size: i64, is_tab: bool) -> i64 {
    if is_tab {
        current + (indent_size - (current % indent_size))
    } else {
        current + 1
    }
}

fn normalize_insertion(lines: &[String], data: &mut [LineData], sl: i64, indent_size: i64) {
    let indent_size = indent_size.max(1);
    let mut min_visible = i64::MAX;
    for (i, d) in data.iter().enumerate() {
        if d.ignore {
            continue;
        }
        let content = &lines[(sl + i as i64 - 1) as usize];
        let mut visible = 0i64;
        let mut units = 0i64;
        for c in content.chars() {
            if units >= d.offset || visible >= min_visible {
                break;
            }
            visible = next_visible(visible, indent_size, c == '\t');
            units += c.len_utf16() as i64;
        }
        min_visible = min_visible.min(visible);
    }
    if min_visible == i64::MAX {
        return;
    }
    min_visible = (min_visible / indent_size) * indent_size;
    for (i, d) in data.iter_mut().enumerate() {
        if d.ignore {
            continue;
        }
        let content = &lines[(sl + i as i64 - 1) as usize];
        let mut visible = 0i64;
        let mut units = 0i64;
        for c in content.chars() {
            if units >= d.offset || visible >= min_visible {
                break;
            }
            visible = next_visible(visible, indent_size, c == '\t');
            units += c.len_utf16() as i64;
        }
        d.offset = if visible > min_visible {
            units - 1
        } else {
            units
        };
    }
}

/// `_executeBlockComment`, the line-comment fallback.
fn block_comment_fallback(
    lines: &[String],
    sel: &Sel,
    sl: i64,
    el: i64,
    insert_space: bool,
    conf: &Option<Value>,
) -> (Vec<Value>, i64, bool) {
    let comments = conf.as_ref().and_then(|c| c.get("comments"));
    let start = comments
        .and_then(|c| c.get("blockComment"))
        .and_then(|b| b.get(0))
        .and_then(Value::as_str);
    let end = comments
        .and_then(|c| c.get("blockComment"))
        .and_then(|b| b.get(1))
        .and_then(Value::as_str);
    let (Some(start), Some(end)) = (start, end) else {
        return (Vec::new(), 0, false);
    };
    if let Some(ops) = attempt_remove_block(lines, sel, start, end) {
        return (ops, 0, false);
    }
    let (ops, delta) = if sel.is_empty() {
        let content = &lines[(sl - 1) as usize];
        let first = first_non_ws(content).unwrap_or_else(|| u16len(content));
        let ops = block_ops_add(
            sl,
            first + 1,
            sl,
            u16len(content) + 1,
            start,
            end,
            insert_space,
        );
        let delta = if ops.len() == 1 { u16len(start) + 1 } else { 0 };
        (ops, delta)
    } else {
        let first = first_non_ws(&lines[(sl - 1) as usize]).map_or(1, |o| o + 1);
        let ops = block_ops_add(
            sl,
            first,
            el,
            u16len(&lines[(el - 1) as usize]) + 1,
            start,
            end,
            insert_space,
        );
        (ops, 0)
    };
    (ops, delta, false)
}

fn attempt_remove_block(
    lines: &[String],
    sel: &Sel,
    start_token: &str,
    end_token: &str,
) -> Option<Vec<Value>> {
    let (sl0, sc) = sel.start();
    let (el0, ec) = sel.end();
    let (mut sl, mut el) = (sl0, el0);
    let start_line = &lines[(sl - 1) as usize];
    let end_line = &lines[(el - 1) as usize];
    let first_col = first_non_ws(start_line).map_or(0, |o| o + 1);
    let allowed_before = u16len(end_token) + first_col.max(sc);
    let mut start_idx = rfind_before(start_line, start_token, allowed_before - 1);
    let mut end_idx = find_from(end_line, end_token, ec - 1 - u16len(start_token));
    if start_idx.is_some() && end_idx.is_none() {
        end_idx = find_from(start_line, end_token, start_idx.unwrap() + u16len(start_token));
        el = sl;
    }
    if start_idx.is_none() && end_idx.is_some() {
        start_idx = rfind_before(end_line, start_token, end_idx.unwrap());
        sl = el;
    }
    if sel.is_empty() && (start_idx.is_none() || end_idx.is_none()) {
        start_idx = find_from(start_line, start_token, 0);
        if let Some(si) = start_idx {
            end_idx = find_from(start_line, end_token, si + u16len(start_token));
            sl = sl0;
            el = sl0;
        }
    }
    let (mut si, mut ei) = (start_idx?, end_idx?);
    let mut start = start_token.to_string();
    let mut end = end_token.to_string();
    let sline = &lines[(sl - 1) as usize];
    let byte = byte_at_col(sline, si + u16len(&start) + 1);
    if sline[byte..].starts_with(' ') {
        start.push(' ');
    }
    let eline = &lines[(el - 1) as usize];
    if ei > 0 {
        let byte = byte_at_col(eline, ei);
        if eline[byte..].starts_with(' ') {
            end = format!(" {end}");
            ei -= 1;
        }
    }
    let _ = &mut si;
    Some(block_ops_remove(
        sl,
        si + u16len(&start) + 1,
        el,
        ei + 1,
        &start,
        &end,
    ))
}

/// UTF-16 index of the last `needle` starting at or before unit `before`.
fn rfind_before(haystack: &str, needle: &str, before: i64) -> Option<i64> {
    let mut found = None;
    let mut units = 0i64;
    for (i, c) in haystack.char_indices() {
        if units > before {
            break;
        }
        if haystack[i..].starts_with(needle) {
            found = Some(units);
        }
        units += c.len_utf16() as i64;
    }
    found
}

/// UTF-16 index of the first `needle` starting at or after unit `from`.
fn find_from(haystack: &str, needle: &str, from: i64) -> Option<i64> {
    let mut units = 0i64;
    for (i, c) in haystack.char_indices() {
        if units >= from && haystack[i..].starts_with(needle) {
            return Some(units);
        }
        units += c.len_utf16() as i64;
    }
    None
}

/// Apply edits to selections the way tracked selections move: an edit before
/// a position shifts it, an edit at a position leaves it (Monaco's tracked
/// selection with default stickiness), a deletion covering it clamps it.
fn track_positions(edits: &[Value], sels: &[Sel]) -> Vec<Sel> {
    let mut parsed: Vec<(i64, i64, i64, i64, String)> = edits
        .iter()
        .map(|e| {
            (
                num(e, "startLineNumber"),
                num(e, "startColumn"),
                num(e, "endLineNumber"),
                num(e, "endColumn"),
                e.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
            )
        })
        .collect();
    parsed.sort_by_key(|e| (e.0, e.1));
    let track = |line: i64, col: i64| -> (i64, i64) {
        let (mut l, mut c) = (line, col);
        for (sl, sc, el, ec, text) in &parsed {
            if (*el, *ec) <= (l, c) {
                let new_lines: Vec<&str> = text.split('\n').collect();
                let added_lines = new_lines.len() as i64 - 1;
                if l == *el {
                    let tail = u16len(new_lines[new_lines.len() - 1]);
                    c = if added_lines > 0 {
                        tail + 1 + (c - ec)
                    } else {
                        c - (ec - sc) + u16len(text)
                    };
                }
                l += added_lines - (el - sl);
            } else if (*sl, *sc) < (l, c) && (l, c) < (*el, *ec) {
                l = *sl;
                c = *sc;
            }
        }
        (l, c)
    };
    sels.iter()
        .map(|s| {
            let (al, ac) = track(s.anchor_line, s.anchor_col);
            let (pl, pc) = track(s.pos_line, s.pos_col);
            Sel {
                anchor_line: al,
                anchor_col: ac,
                pos_line: pl,
                pos_col: pc,
            }
        })
        .collect()
}

/// `editor.action.commentLine` / `addCommentLine` / `removeCommentLine`.
pub fn comment_line(input: &Value) -> Value {
    let lines = lines_of(input);
    let sels = sels_of(input);
    let kind = num(input, "type");
    let insert_space = input
        .get("insertSpace")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let ignore_empty = input
        .get("ignoreEmptyLines")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let indent_size = num(input, "indentSize").max(1);
    let conf = conf(input);
    // Selections sorted by start, with the same-line dedupe of `comment.js`.
    let mut order: Vec<(usize, Sel, bool)> =
        sels.iter().enumerate().map(|(i, s)| (i, *s, false)).collect();
    order.sort_by_key(|(_, s, _)| s.start());
    let mut prev = 0usize;
    for i in 1..order.len() {
        if order[prev].1.end().0 == order[i].1.start().0 {
            if order[prev].0 < order[i].0 {
                order[i].2 = true;
            } else {
                order[prev].2 = true;
                prev = i;
            }
        }
    }
    let mut edits = Vec::new();
    let mut deltas = vec![0i64; sels.len()];
    let mut move_down = vec![false; sels.len()];
    for (index, sel, ignore_first) in &order {
        let (ops, delta, down) = line_comment_one(
            &lines,
            sel,
            *ignore_first,
            kind,
            insert_space,
            ignore_empty,
            indent_size,
            &conf,
        );
        edits.extend(ops);
        deltas[*index] = delta;
        move_down[*index] = down;
    }
    let mut track_sels = sels.clone();
    for (i, s) in track_sels.iter_mut().enumerate() {
        if move_down[i] {
            // The command tracks the selection with its end moved to the
            // end of the previous line, then moves it back down.
            let end_line = s.end().0 - 1;
            let max_col = u16len(&lines[(end_line - 1) as usize]) + 1;
            if (s.anchor_line, s.anchor_col) >= (s.pos_line, s.pos_col) {
                s.anchor_line = end_line;
                s.anchor_col = max_col;
            } else {
                s.pos_line = end_line;
                s.pos_col = max_col;
            }
        }
    }
    let mut tracked = track_positions(&edits, &track_sels);
    for (i, s) in tracked.iter_mut().enumerate() {
        if move_down[i] {
            // `setEndPosition(endLine + 1, 1)` on the tracked selection.
            if (s.anchor_line, s.anchor_col) >= (s.pos_line, s.pos_col) {
                s.anchor_line += 1;
                s.anchor_col = 1;
            } else {
                s.pos_line += 1;
                s.pos_col = 1;
            }
        }
        s.anchor_col += deltas[i];
        s.pos_col += deltas[i];
    }
    json!({
        "edits": edits,
        "selections": tracked.iter().map(sel_json).collect::<Vec<_>>(),
    })
}

/// `editor.action.blockComment`.
pub fn block_comment(input: &Value) -> Value {
    let lines = lines_of(input);
    let sels = sels_of(input);
    let insert_space = input
        .get("insertSpace")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let conf = conf(input);
    let comments = conf.as_ref().and_then(|c| c.get("comments"));
    let start = comments
        .and_then(|c| c.get("blockComment"))
        .and_then(|b| b.get(0))
        .and_then(Value::as_str);
    let end = comments
        .and_then(|c| c.get("blockComment"))
        .and_then(|b| b.get(1))
        .and_then(Value::as_str);
    let (Some(start), Some(end)) = (start, end) else {
        return json!({ "edits": [], "selections": sels.iter().map(sel_json).collect::<Vec<_>>() });
    };
    let mut edits = Vec::new();
    let mut new_sels = Vec::new();
    for sel in &sels {
        let (sl, sc) = sel.start();
        let (el, ec) = sel.end();
        let start_line = &lines[(sl - 1) as usize];
        let end_line = &lines[(el - 1) as usize];
        let mut start_idx = rfind_before(start_line, start, sc - 1 + u16len(start));
        let mut end_idx = find_from(end_line, end, ec - 1 - u16len(end));
        if let (Some(si), Some(ei)) = (start_idx, end_idx) {
            let force_add = if sl == el {
                let between = &start_line[byte_at_col(start_line, si + u16len(start) + 1)
                    ..byte_at_col(start_line, ei + 1)];
                between.contains(end)
            } else {
                let after = &start_line[byte_at_col(start_line, si + u16len(start) + 1)..];
                let before = &end_line[..byte_at_col(end_line, ei + 1)];
                after.contains(end) || before.contains(end)
            };
            if force_add {
                start_idx = None;
                end_idx = None;
            }
        }
        let (ops, new_sel) = if let (Some(si), Some(mut ei)) = (start_idx, end_idx) {
            let mut start_tok = start.to_string();
            let mut end_tok = end.to_string();
            if insert_space {
                let byte = byte_at_col(start_line, si + u16len(start) + 1);
                if start_line[byte..].starts_with(' ') {
                    start_tok.push(' ');
                }
                if ei > 0 {
                    let byte = byte_at_col(end_line, ei);
                    if end_line[byte..].starts_with(' ') {
                        end_tok = format!(" {end_tok}");
                        ei -= 1;
                    }
                }
            }
            let inner_sl = sl;
            let inner_sc = si + u16len(&start_tok) + 1;
            let inner_el = el;
            let inner_ec = ei + 1;
            let ops = block_ops_remove(inner_sl, inner_sc, inner_el, inner_ec, &start_tok, &end_tok);
            // `computeCursorState`: inverse edits of a removal are the
            // re-insertions; two of them select the inner range shifted by
            // the start token, one selects its end.
            let new_sel = if ops.len() == 2 {
                Sel {
                    anchor_line: inner_sl,
                    anchor_col: inner_sc - u16len(&start_tok),
                    pos_line: inner_el,
                    pos_col: inner_ec - if sl == el { u16len(&start_tok) } else { 0 },
                }
            } else {
                let col = inner_ec - u16len(&start_tok) - u16len(&end_tok);
                Sel {
                    anchor_line: inner_el,
                    anchor_col: col,
                    pos_line: inner_el,
                    pos_col: col,
                }
            };
            (ops, new_sel)
        } else {
            let ops = block_ops_add(sl, sc, el, ec, start, end, insert_space);
            let new_sel = if ops.len() == 2 {
                Sel {
                    anchor_line: sl,
                    anchor_col: sc + u16len(start) + if insert_space { 1 } else { 0 },
                    pos_line: el,
                    pos_col: ec + if sl == el {
                        u16len(start) + if insert_space { 1 } else { 0 }
                    } else {
                        0
                    },
                }
            } else {
                let col = sc + u16len(start) + 1;
                Sel {
                    anchor_line: sl,
                    anchor_col: col,
                    pos_line: sl,
                    pos_col: col,
                }
            };
            (ops, new_sel)
        };
        edits.extend(ops);
        new_sels.push(new_sel);
    }
    json!({
        "edits": edits,
        "selections": new_sels.iter().map(sel_json).collect::<Vec<_>>(),
    })
}

// -- bracket matching ----------------------------------------------------------

fn bracket_pairs(input: &Value) -> Vec<(String, String)> {
    bracket_pairs_of(conf(input))
}

fn bracket_pairs_of(conf: Option<Value>) -> Vec<(String, String)> {
    conf
        .as_ref()
        .and_then(|c| c.get("brackets"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some((
                        p.get(0)?.as_str()?.to_string(),
                        p.get(1)?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
struct Bracket {
    line: i64,
    col: i64,
    len: i64,
    open: bool,
    pair: usize,
}

/// Comment/string token ranges to skip (`skipRanges`:
/// `[line, startColumn, endColumn]`), so brackets inside strings
/// and comments do not pair, as in Monaco's bracket tree.
fn skip_ranges(input: &Value) -> std::collections::HashMap<i64, Vec<(i64, i64)>> {
    let mut map: std::collections::HashMap<i64, Vec<(i64, i64)>> = Default::default();
    if let Some(ranges) = input["skipRanges"].as_array() {
        for range in ranges {
            if let Some(parts) = range.as_array() {
                let line = parts.first().and_then(Value::as_i64).unwrap_or(0);
                let start = parts.get(1).and_then(Value::as_i64).unwrap_or(0);
                let end = parts.get(2).and_then(Value::as_i64).unwrap_or(0);
                map.entry(line).or_default().push((start, end));
            }
        }
    }
    map
}

fn scan_brackets<S: AsRef<str>>(
    lines: &[S],
    pairs: &[(String, String)],
    skipped: &dyn Fn(i64, i64) -> bool,
) -> Vec<Bracket> {
    // Fast path: every bracket is a single ASCII byte (the bundled
    // configurations), so one table lookup per byte replaces the
    // per-character `starts_with` over every pair. This runs over
    // the whole model on each bracket-match update.
    let ascii = pairs.iter().all(|(open, close)| {
        open.len() == 1 && close.len() == 1 && open.is_ascii() && close.is_ascii()
    });
    if ascii && !pairs.is_empty() {
        // byte -> (pair, open); a later pair wins a shared byte, and
        // within a pair the close wins, matching the longest-match
        // scan below (all lengths equal, last checked wins ties only
        // when strictly longer, so the first of equal length wins:
        // open before close, earlier pair before later).
        let mut table: [Option<(usize, bool)>; 128] = [None; 128];
        for (pi, (open, close)) in pairs.iter().enumerate() {
            for (text, is_open) in [(open, true), (close, false)] {
                let byte = text.as_bytes()[0] as usize;
                if table[byte].is_none() {
                    table[byte] = Some((pi, is_open));
                }
            }
        }
        let mut out = Vec::new();
        for (li, line) in lines.iter().enumerate() {
            let mut units = 0i64;
            for &byte in line.as_ref().as_bytes() {
                if byte < 128 {
                    if let Some((pi, open)) = table[byte as usize] {
                        if skipped(li as i64 + 1, units + 1) {
                            units += 1;
                            continue;
                        }
                        out.push(Bracket {
                            line: li as i64 + 1,
                            col: units + 1,
                            len: 1,
                            open,
                            pair: pi,
                        });
                    }
                    units += 1;
                } else if byte & 0xC0 != 0x80 {
                    // Leading byte of a multi-byte character: one
                    // UTF-16 unit, two for a surrogate pair.
                    units += if byte >= 0xF0 { 2 } else { 1 };
                }
            }
        }
        return out;
    }
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        let mut units = 0i64;
        let mut rest = line.as_ref();
        while !rest.is_empty() {
            let mut matched: Option<(usize, bool, usize)> = None;
            for (pi, (open, close)) in pairs.iter().enumerate() {
                if rest.starts_with(open.as_str()) {
                    let l = open.len();
                    if matched.map_or(true, |(_, _, ml)| l > ml) {
                        matched = Some((pi, true, l));
                    }
                }
                if rest.starts_with(close.as_str()) {
                    let l = close.len();
                    if matched.map_or(true, |(_, _, ml)| l > ml) {
                        matched = Some((pi, false, l));
                    }
                }
            }
            let c = rest.chars().next().unwrap();
            if let Some((pi, open, byte_len)) = matched {
                if skipped(li as i64 + 1, units + 1) {
                    units += u16len(&rest[..byte_len]);
                    rest = &rest[byte_len..];
                    continue;
                }
                let text = &rest[..byte_len];
                out.push(Bracket {
                    line: li as i64 + 1,
                    col: units + 1,
                    len: u16len(text),
                    open,
                    pair: pi,
                });
                units += u16len(text);
                rest = &rest[byte_len..];
            } else {
                units += c.len_utf16() as i64;
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// Matching bracket index for each bracket, by stack over pair kinds. A
/// closing bracket that does not match the innermost open is unmatched, as
/// in Monaco's bracket tree for well-formed code.
fn matches(brackets: &[Bracket]) -> Vec<Option<usize>> {
    let mut result = vec![None; brackets.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, b) in brackets.iter().enumerate() {
        if b.open {
            stack.push(i);
        } else if let Some(&top) = stack.last() {
            if brackets[top].pair == b.pair {
                stack.pop();
                result[top] = Some(i);
                result[i] = Some(top);
            }
        }
    }
    result
}

fn bracket_range(b: &Bracket) -> Value {
    json!({
        "startLineNumber": b.line, "startColumn": b.col,
        "endLineNumber": b.line, "endColumn": b.col + b.len,
    })
}

/// `matchBracket` / `findEnclosingBrackets` / `findNextBracket` for a
/// position: `{match, enclosing, next}` of `[open, close]` ranges.
pub fn bracket_info(input: &Value) -> Value {
    let lines = lines_of(input);
    let pairs = bracket_pairs(input);
    let skip = skip_ranges(input);
    bracket_info_scan(
        &lines,
        &pairs,
        &|line, col| {
            skip.get(&line).map_or(false, |ranges| {
                ranges.iter().any(|(start, end)| col >= *start && col < *end)
            })
        },
        num(input, "lineNumber"),
        num(input, "column"),
    )
}

/// Bracket scan over UTF-16 line slices for single-ASCII-byte pairs,
/// the bundled configurations: the model's text as units, with no
/// decode to `String`. Columns are unit indices, as in `scan_brackets`.
fn scan_brackets_units(
    lines: &[&[u16]],
    pairs: &[(String, String)],
    skipped: &dyn Fn(i64, i64) -> bool,
) -> Vec<Bracket> {
    let mut table: [Option<(usize, bool)>; 128] = [None; 128];
    for (pi, (open, close)) in pairs.iter().enumerate() {
        for (text, is_open) in [(open, true), (close, false)] {
            let byte = text.as_bytes()[0] as usize;
            if table[byte].is_none() {
                table[byte] = Some((pi, is_open));
            }
        }
    }
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        for (index, &unit) in line.iter().enumerate() {
            if unit < 128 {
                if let Some((pi, open)) = table[unit as usize] {
                    let col = index as i64 + 1;
                    if !skipped(li as i64 + 1, col) {
                        out.push(Bracket {
                            line: li as i64 + 1,
                            col,
                            len: 1,
                            open,
                            pair: pi,
                        });
                    }
                }
            }
        }
    }
    out
}

/// `bracket_info` on a model in place: the lines and the comment/string
/// token ranges come from the model, so a bracket-match update on a
/// large file does not send the whole text and every skip range
/// through JSON from the shell. The skip ranges are the shell's:
/// lines containing a bracket character, tokens whose standard type
/// is comment (1) or string (2) in the current encoded tokens.
pub fn bracket_info_model(
    model: &mut crate::TextModel,
    reg: &crate::monarch::Registry,
    pos_line: i64,
    pos_col: i64,
) -> Value {
    let language = model.language_id().to_string();
    bundled_registry().request_basic_language(&language);
    let pairs = bracket_pairs_of(bundled_registry().conf(&language));
    let units = model.value_units();
    let lines: Vec<&[u16]> = units
        .split(|&unit| unit == u16::from(b'\n'))
        .map(|line| line.strip_suffix(&[u16::from(b'\r')]).unwrap_or(line))
        .collect();
    let mut skip: Vec<Vec<(i64, i64)>> = vec![Vec::new(); lines.len() + 1];
    let semantic = model.has_some_semantic_tokens();
    let mut kinds: std::collections::HashMap<String, u32> = Default::default();
    let theme = crate::token_theme::current_token_theme();
    for (index, text) in lines.iter().enumerate() {
        if !text.iter().any(|&u| matches!(u, 0x28 | 0x29 | 0x5b | 0x5d | 0x7b | 0x7d | 0x3c | 0x3e)) {
            continue;
        }
        let line = index + 1;
        let mut ranges = Vec::new();
        if semantic {
            let raw = model.current_encoded_line_tokens(reg, line, &theme);
            let mut start = 0i64;
            for pair in raw.raw().chunks_exact(2) {
                let end = pair[0] as i64;
                let kind = (pair[1] >> 8) & 3;
                if kind == 1 || kind == 2 {
                    ranges.push((start + 1, end + 1));
                }
                start = end;
            }
        } else if let Some(list) = model.current_token_list(line) {
            for (i, token) in list.tokens.iter().enumerate() {
                // The standard type only: `token.meta()` would match
                // the theme for every token of the file. Distinct
                // token types are few, so cache by type.
                let kind = match token.metadata {
                    Some(metadata) => (metadata >> 8) & 3,
                    None => match kinds.get(&token.token_type) {
                        Some(kind) => *kind,
                        None => {
                            let kind = u32::from(crate::token_theme::standard_token_type(
                                &token.token_type,
                            ));
                            kinds.insert(token.token_type.clone(), kind);
                            kind
                        }
                    },
                };
                if kind == 1 || kind == 2 {
                    let end = list
                        .tokens
                        .get(i + 1)
                        .map_or(list.len, |next| next.offset);
                    ranges.push((token.offset as i64 + 1, end as i64 + 1));
                }
            }
        }
        skip[line] = ranges;
    }
    let skipped = |line: i64, col: i64| {
        skip.get(line as usize).map_or(false, |ranges| {
            ranges.iter().any(|(start, end)| col >= *start && col < *end)
        })
    };
    let ascii = !pairs.is_empty()
        && pairs.iter().all(|(open, close)| {
            open.len() == 1 && close.len() == 1 && open.is_ascii() && close.is_ascii()
        });
    if ascii {
        bracket_info_brackets(scan_brackets_units(&lines, &pairs, &skipped), pos_line, pos_col)
    } else {
        // A language whose brackets are not single ASCII bytes: the
        // string scan, on the decoded lines.
        let text = model.value();
        let lines: Vec<&str> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect();
        bracket_info_scan(&lines, &pairs, &skipped, pos_line, pos_col)
    }
}

fn bracket_info_scan<S: AsRef<str>>(
    lines: &[S],
    pairs: &[(String, String)],
    skipped: &dyn Fn(i64, i64) -> bool,
    pos_line: i64,
    pos_col: i64,
) -> Value {
    bracket_info_brackets(scan_brackets(lines, pairs, skipped), pos_line, pos_col)
}

fn bracket_info_brackets(brackets: Vec<Bracket>, pos_line: i64, pos_col: i64) -> Value {
    let matched = matches(&brackets);
    let pair_json = |a: usize, b: usize| {
        let (open, close) = if brackets[a].open { (a, b) } else { (b, a) };
        json!([bracket_range(&brackets[open]), bracket_range(&brackets[close])])
    };
    // matchBracket: the bracket at the position, or ending at it.
    let mut match_pair = Value::Null;
    for (i, b) in brackets.iter().enumerate() {
        if b.line == pos_line && (b.col == pos_col || b.col + b.len == pos_col) {
            if let Some(m) = matched[i] {
                match_pair = pair_json(i, m);
                break;
            }
        }
    }
    // findEnclosingBrackets: innermost matched pair containing the position
    // strictly inside the brackets.
    let mut enclosing = Value::Null;
    let mut best: Option<(usize, usize)> = None;
    for (i, b) in brackets.iter().enumerate() {
        if !b.open {
            continue;
        }
        if let Some(m) = matched[i] {
            let close = &brackets[m];
            let after_open = (pos_line, pos_col) > (b.line, b.col);
            let before_close = (pos_line, pos_col) <= (close.line, close.col);
            if after_open && before_close {
                let span = (close.line - b.line, close.col);
                if best.map_or(true, |(bi, bm)| {
                    span < (brackets[bm].line - brackets[bi].line, brackets[bm].col)
                }) {
                    best = Some((i, m));
                }
            }
        }
    }
    if let Some((a, b)) = best {
        enclosing = pair_json(a, b);
    }
    let next = brackets
        .iter()
        .find(|b| (b.line, b.col) >= (pos_line, pos_col))
        .map(bracket_range)
        .unwrap_or(Value::Null);
    json!({ "match": match_pair, "enclosing": enclosing, "next": next })
}

// -- smart select --------------------------------------------------------------

fn word_at(line: &str, col: i64) -> Option<(String, i64, i64)> {
    // Monaco's default word definition.
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut units = 0i64;
    let chars: Vec<(i64, char)> = line
        .chars()
        .map(|c| {
            let u = units;
            units += c.len_utf16() as i64;
            (u, c)
        })
        .collect();
    let idx = chars.iter().position(|(u, c)| {
        is_word(*c) && *u < col && col <= *u + c.len_utf16() as i64
    })?;
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1].1) {
        start -= 1;
    }
    let mut end = idx;
    while end + 1 < chars.len() && is_word(chars[end + 1].1) {
        end += 1;
    }
    let word: String = chars[start..=end].iter().map(|(_, c)| c).collect();
    Some((
        word,
        chars[start].0 + 1,
        chars[end].0 + chars[end].1.len_utf16() as i64 + 1,
    ))
}

fn range_json(sl: i64, sc: i64, el: i64, ec: i64) -> Value {
    json!({
        "startLineNumber": sl, "startColumn": sc,
        "endLineNumber": el, "endColumn": ec,
    })
}

type Rng = (i64, i64, i64, i64);

fn rng_contains(r: Rng, line: i64, col: i64) -> bool {
    (r.0, r.1) <= (line, col) && (line, col) <= (r.2, r.3)
}

fn rng_contains_rng(a: Rng, b: Rng) -> bool {
    (a.0, a.1) <= (b.0, b.1) && (b.2, b.3) <= (a.2, a.3)
}

/// `BracketSelectionRangeProvider.provideSelectionRanges` for one
/// position: enclosing pairs, inner then outer, innermost first,
/// with bracket-leading ranges.
fn bracket_selection_ranges(
    lines: &[String],
    brackets: &[Bracket],
    matched: &[Option<usize>],
    line: i64,
    col: i64,
) -> Vec<Rng> {
    let mut enclosing: Vec<(usize, usize)> = Vec::new();
    for (i, b) in brackets.iter().enumerate() {
        if b.open {
            if let Some(m) = matched[i] {
                let close = &brackets[m];
                if (b.line, b.col) < (line, col) && (line, col) <= (close.line, close.col + close.len)
                {
                    enclosing.push((i, m));
                }
            }
        }
    }
    enclosing.sort_by_key(|(a, _)| std::cmp::Reverse((brackets[*a].line, brackets[*a].col)));
    let mut raw = Vec::new();
    for (a, b) in enclosing {
        let open = &brackets[a];
        let close = &brackets[b];
        raw.push((open.line, open.col + open.len, close.line, close.col));
        raw.push((open.line, open.col, close.line, close.col + close.len));
        if open.line != close.line {
            let first = first_non_ws(&lines[(open.line - 1) as usize]);
            if let Some(f) = first {
                if f + 1 != open.col {
                    raw.push((open.line, f + 1, close.line, close.col + close.len));
                    raw.push((open.line, 1, close.line, close.col + close.len));
                }
            }
            let above = open.line - 1;
            if above > 0 {
                let aline = &lines[(above - 1) as usize];
                if let Some(f) = first_non_ws(aline) {
                    let last = aline
                        .chars()
                        .rev()
                        .find(|c| *c != ' ' && *c != '\t')
                        .map(|_| u16len(aline.trim_end()));
                    if f + 1 == open.col && last != Some(f + 1) {
                        raw.push((above, f + 1, close.line, close.col + close.len));
                        raw.push((above, 1, close.line, close.col + close.len));
                    }
                }
            }
        }
    }
    raw
}

/// The suggest locality bonus (`WordDistance.create` plus the
/// worker's `$computeWordRanges`): for each item, how many bracket
/// blocks separate its nearest occurrence inside the innermost
/// enclosing block from the cursor, or `2 << 20` for keywords and
/// words that do not occur there. No enclosing bracket means
/// `WordDistance.None` (all zero). Words are scanned with the
/// default word definition, as `word_at` does.
pub fn word_distances(input: &Value) -> Value {
    let lines = lines_of(input);
    let line = num(input, "lineNumber");
    let col = num(input, "column");
    let items: Vec<(String, i64)> = input
        .get("items")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|item| {
                    (
                        item.get("label")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        num(item, "kind"),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let pairs = bracket_pairs(input);
    let skip = skip_ranges(input);
    let brackets = scan_brackets(&lines, &pairs, &|line, col| {
        skip.get(&line).map_or(false, |ranges| {
            ranges.iter().any(|(start, end)| col >= *start && col < *end)
        })
    });
    let matched = matches(&brackets);
    let ranges = bracket_selection_ranges(&lines, &brackets, &matched, line, col);
    if ranges.is_empty() {
        return json!(vec![0i64; items.len()]);
    }
    // `$computeWordRanges` over the innermost range, its last line
    // excluded, numeric words skipped.
    let inner = ranges[0];
    let mut word_ranges: std::collections::HashMap<String, Vec<Rng>> =
        std::collections::HashMap::new();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    for ln in inner.0..inner.2 {
        let Some(text) = lines.get((ln - 1) as usize) else {
            continue;
        };
        let mut units = 0i64;
        let mut start: Option<(i64, usize)> = None;
        for (byte, c) in text.char_indices() {
            if is_word(c) {
                if start.is_none() {
                    start = Some((units + 1, byte));
                }
            } else if let Some((start_col, start_byte)) = start.take() {
                let word = &text[start_byte..byte];
                if !crate::suggest::is_number_word(&word.encode_utf16().collect::<Vec<_>>()) {
                    word_ranges
                        .entry(word.to_string())
                        .or_default()
                        .push((ln, start_col, ln, units + 1));
                }
            }
            units += c.len_utf16() as i64;
        }
        if let Some((start_col, start_byte)) = start {
            let word = &text[start_byte..];
            if !crate::suggest::is_number_word(&word.encode_utf16().collect::<Vec<_>>()) {
                word_ranges
                    .entry(word.to_string())
                    .or_default()
                    .push((ln, start_col, ln, units + 1));
            }
        }
    }
    if let Some(word_until) = input.get("wordUntil").and_then(Value::as_str) {
        word_ranges.remove(word_until);
    }
    let far = 2i64 << 20;
    let distances: Vec<i64> = items
        .iter()
        .map(|(label, kind)| {
            if *kind == 17 {
                return far;
            }
            let Some(word_lines) = word_ranges.get(label) else {
                return far;
            };
            if word_lines.is_empty() {
                return far;
            }
            // binarySearch by range start against the anchor.
            let idx = word_lines.binary_search_by(|r| (r.0, r.1).cmp(&(line, col)));
            let best = match idx {
                Ok(i) => word_lines[i],
                Err(i) => word_lines[i.saturating_sub(1)],
            };
            let mut block_distance = ranges.len() as i64;
            for range in &ranges {
                if !rng_contains_rng(*range, best) {
                    break;
                }
                block_distance -= 1;
            }
            block_distance
        })
        .collect();
    json!(distances)
}

/// `provideSelectionRanges`: builtin word/bracket providers (bracket only
/// when no custom provider, as in Monaco) merged with the custom ranges the
/// glue collected, sorted and trivia-expanded.
pub fn selection_ranges(input: &Value) -> Value {
    let lines = lines_of(input);
    let positions: Vec<(i64, i64)> = input
        .get("positions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| (num(p, "lineNumber"), num(p, "column")))
                .collect()
        })
        .unwrap_or_default();
    let select_subwords = input
        .get("selectSubwords")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let select_trivia = input
        .get("selectLeadingAndTrailingWhitespace")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let custom: Vec<Vec<Rng>> = input
        .get("customRanges")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|bucket| {
                    bucket
                        .as_array()
                        .map(|rs| {
                            rs.iter()
                                .map(|r| {
                                    (
                                        num(r, "startLineNumber"),
                                        num(r, "startColumn"),
                                        num(r, "endLineNumber"),
                                        num(r, "endColumn"),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let has_custom = input
        .get("hasCustomProvider")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pairs = bracket_pairs(input);
    let skip = skip_ranges(input);
    let brackets = scan_brackets(&lines, &pairs, &|line, col| {
        skip.get(&line).map_or(false, |ranges| {
            ranges.iter().any(|(start, end)| col >= *start && col < *end)
        })
    });
    let matched = matches(&brackets);
    let full: Rng = (
        1,
        1,
        lines.len().max(1) as i64,
        lines.last().map_or(1, |l| u16len(l) + 1),
    );
    let mut out = Vec::new();
    for (pi, (line, col)) in positions.iter().enumerate() {
        let mut raw: Vec<Rng> = Vec::new();
        if let Some(bucket) = custom.get(pi) {
            raw.extend(bucket.iter().copied());
        }
        if !has_custom {
            raw.extend(bracket_selection_ranges(&lines, &brackets, &matched, *line, *col));
        }
        // WordSelectionRangeProvider.
        let line_text = lines.get((line - 1) as usize).cloned().unwrap_or_default();
        if select_subwords {
            if let Some((word, start_col, _)) = word_at(&line_text, *col) {
                let offset = col - start_col;
                let chars: Vec<char> = word.chars().collect();
                let mut start = offset;
                let mut last = '\0';
                while start >= 0 {
                    let ch = chars.get(start as usize).copied().unwrap_or('\0');
                    if start != offset && (ch == '_' || ch == '-') {
                        break;
                    } else if ch.is_ascii_lowercase() && last.is_ascii_uppercase() {
                        break;
                    }
                    last = ch;
                    start -= 1;
                }
                start += 1;
                let mut end = offset;
                last = '\0';
                while (end as usize) < chars.len() {
                    let ch = chars[end as usize];
                    if ch.is_ascii_uppercase() && last.is_ascii_lowercase() {
                        break;
                    } else if ch == '_' || ch == '-' {
                        break;
                    }
                    last = ch;
                    end += 1;
                }
                if start < end {
                    raw.push((*line, start_col + start, *line, start_col + end));
                }
            }
        }
        if let Some((_, sc, ec)) = word_at(&line_text, *col) {
            raw.push((*line, sc, *line, ec));
        }
        if !line_text.is_empty() && first_non_ws(&line_text).is_none() {
            raw.push((*line, 1, *line, u16len(&line_text) + 1));
        }
        raw.push(full);
        raw.retain(|r| rng_contains(*r, *line, *col));
        raw.sort_by(|a, b| {
            (b.0, b.1)
                .cmp(&(a.0, a.1))
                .then((a.2, a.3).cmp(&(b.2, b.3)))
        });
        let mut ranges: Vec<Rng> = Vec::new();
        for r in raw {
            match ranges.last() {
                None => ranges.push(r),
                Some(last) => {
                    if rng_contains_rng(r, *last) && r != *last {
                        ranges.push(r);
                    }
                }
            }
        }
        if select_trivia && !ranges.is_empty() {
            let mut with_trivia = vec![ranges[0]];
            for i in 1..ranges.len() {
                let prev = ranges[i - 1];
                let cur = ranges[i];
                if cur.0 != prev.0 || cur.2 != prev.2 {
                    let first = first_non_ws(&lines[(prev.0 - 1) as usize]).map_or(0, |f| f + 1);
                    let last_line = &lines[(prev.2 - 1) as usize];
                    let last = u16len(last_line.trim_end()) + 1;
                    let no_ws: Rng = (prev.0, first, prev.2, last);
                    if rng_contains_rng(no_ws, prev)
                        && no_ws != prev
                        && rng_contains_rng(cur, no_ws)
                        && cur != no_ws
                    {
                        with_trivia.push(no_ws);
                    }
                    let full_line: Rng = (
                        prev.0,
                        1,
                        prev.2,
                        u16len(&lines[(prev.2 - 1) as usize]) + 1,
                    );
                    if rng_contains_rng(full_line, prev)
                        && full_line != no_ws
                        && rng_contains_rng(cur, full_line)
                        && cur != full_line
                    {
                        with_trivia.push(full_line);
                    }
                }
                with_trivia.push(cur);
            }
            ranges = with_trivia;
        }
        out.push(
            ranges
                .iter()
                .map(|r| range_json(r.0, r.1, r.2, r.3))
                .collect::<Vec<_>>(),
        );
    }
    json!(out)
}

// -- goto error ----------------------------------------------------------------

/// `MarkerList.move`: markers are pre-sorted by the glue (severity, then
/// position, for one resource); returns the new index or -1.
pub fn marker_move(input: &Value) -> Value {
    let markers = input
        .get("markers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if markers.is_empty() {
        return json!({ "index": -1, "total": 0 });
    }
    let fwd = input.get("fwd").and_then(Value::as_bool).unwrap_or(true);
    let mut idx = num(input, "nextIdx");
    if idx == -1 {
        let pos = (num(input, "lineNumber"), num(input, "column"));
        let lines = lines_of(input);
        let mut found = false;
        let mut went_past = false;
        for (i, m) in markers.iter().enumerate() {
            let mut range: Rng = (
                num(m, "startLineNumber"),
                num(m, "startColumn"),
                num(m, "endLineNumber"),
                num(m, "endColumn"),
            );
            if range.0 == range.2 && range.1 == range.3 {
                if let Some(line) = lines.get((range.0 - 1) as usize) {
                    if let Some((_, sc, ec)) = word_at(line, range.1) {
                        range.1 = sc;
                        range.3 = ec;
                    }
                }
            }
            if rng_contains(range, pos.0, pos.1) || pos <= (range.0, range.1) {
                idx = i as i64;
                found = true;
                went_past = !rng_contains(range, pos.0, pos.1);
                break;
            }
        }
        if !found {
            idx = if fwd { 0 } else { markers.len() as i64 - 1 };
        } else if went_past && !fwd {
            idx -= 1;
        }
        if idx < 0 {
            idx = markers.len() as i64 - 1;
        }
    } else if fwd {
        idx = (idx + 1) % markers.len() as i64;
    } else {
        idx = (idx - 1 + markers.len() as i64) % markers.len() as i64;
    }
    json!({ "index": idx, "total": markers.len() })
}

// -- unicode highlighter ---------------------------------------------------------

/// The ambiguous-character map for the allowed locales
/// (`AmbiguousCharacters.getInstance`): the common pairs merged
/// with the intersection of the matching locales' pairs, or the
/// `_default` pairs when no allowed locale is in the table.
fn ambiguous_map(allowed_locales: &[String]) -> std::collections::HashMap<u32, u32> {
    let to_map = |locale: &str| -> std::collections::HashMap<u32, u32> {
        crate::unicode_table::ambiguous_pairs(locale)
            .chunks_exact(2)
            .map(|pair| (pair[0], pair[1]))
            .collect()
    };
    let mut filtered: Vec<&str> = allowed_locales
        .iter()
        .map(String::as_str)
        .filter(|locale| {
            !locale.starts_with('_')
                && crate::unicode_table::AMBIGUOUS_LOCALES.contains(locale)
        })
        .collect();
    if filtered.is_empty() {
        filtered = vec!["_default"];
    }
    let mut language_map: Option<std::collections::HashMap<u32, u32>> = None;
    for locale in filtered {
        let map = to_map(locale);
        language_map = Some(match language_map {
            None => map,
            Some(previous) => previous
                .into_iter()
                .filter(|(key, _)| map.contains_key(key))
                .collect(),
        });
    }
    let mut map = to_map("_common");
    if let Some(language_map) = language_map {
        map.extend(language_map);
    }
    map
}

fn is_invisible_code_point(code_point: u32) -> bool {
    crate::unicode_table::INVISIBLE_CODE_POINTS
        .binary_search(&code_point)
        .is_ok()
}

/// `UnicodeTextModelHighlighter.computeUnicodeHighlights` with
/// `CodePointHighlighter.shouldHighlightNonBasicASCII`: the
/// ranges, the per-kind counts, and `hasMore` once 1000 ranges
/// are collected (the banner case). The word-context rule keeps
/// a confusable unhighlighted when its word has no basic ASCII
/// but has an obviously non-ASCII character. Comment/string
/// hiding is the decoration's token flags, applied by the view.
pub fn unicode_highlights(input: &Value) -> Value {
    let lines = lines_of(input);
    let opts = input.get("options").cloned().unwrap_or(json!({}));
    let invisible = opts
        .get("invisibleCharacters")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let ambiguous = opts
        .get("ambiguousCharacters")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let non_basic = opts
        .get("nonBasicASCII")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let allowed: std::collections::HashSet<u32> = opts
        .get("allowedCharacters")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter(|(_, v)| v.as_bool().unwrap_or(false))
                .filter_map(|(k, _)| k.chars().next().map(|c| c as u32))
                .collect()
        })
        .unwrap_or_default();
    let allowed_locales: Vec<String> = opts
        .get("allowedLocales")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let ambiguous_chars = ambiguous_map(&allowed_locales);
    let is_basic_ascii = |c: char| ('\u{20}'..='\u{7e}').contains(&c) || c == '\t';
    let mut ranges = Vec::new();
    let (mut ambiguous_count, mut invisible_count, mut non_basic_count) = (0i64, 0i64, 0i64);
    let mut has_more = false;
    'outer: for (li, line) in lines.iter().enumerate() {
        if line.is_ascii() {
            continue;
        }
        // The word at each offset, for the word-context rule:
        // Monaco reads the default word regexp's word containing
        // the character.
        let chars: Vec<(i64, char)> = {
            let mut units = 0i64;
            line.chars()
                .map(|c| {
                    let at = units;
                    units += c.len_utf16() as i64;
                    (at, c)
                })
                .collect()
        };
        for (index, (units, c)) in chars.iter().enumerate() {
            let code_point = *c as u32;
            if allowed.contains(&code_point) {
                continue;
            }
            // Candidates only: non-basic ASCII, or the invisible /
            // ambiguous sets (space, newline and tab are allowed
            // invisibles, and none is in the table as a candidate
            // Monaco highlights).
            let candidate = if non_basic {
                !is_basic_ascii(*c) && *c != '\r'
            } else {
                (invisible && is_invisible_code_point(code_point))
                    || (ambiguous && ambiguous_chars.contains_key(&code_point))
            };
            if !candidate {
                continue;
            }
            let kind = if non_basic {
                Some("nonBasicAscii")
            } else {
                // The word context: the maximal word-char run
                // containing this character, when it includes it.
                let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
                let word: Option<Vec<char>> = if is_word(*c) {
                    let mut start = index;
                    while start > 0 && is_word(chars[start - 1].1) {
                        start -= 1;
                    }
                    let mut end = index;
                    while end + 1 < chars.len() && is_word(chars[end + 1].1) {
                        end += 1;
                    }
                    Some(chars[start..=end].iter().map(|(_, ch)| *ch).collect())
                } else {
                    None
                };
                let mut has_basic = false;
                let mut has_non_confusable = false;
                if let Some(word) = &word {
                    for ch in word {
                        let basic = is_basic_ascii(*ch);
                        has_basic = has_basic || basic;
                        if !basic
                            && !ambiguous_chars.contains_key(&(*ch as u32))
                            && !is_invisible_code_point(*ch as u32)
                        {
                            has_non_confusable = true;
                        }
                    }
                }
                if !has_basic && has_non_confusable {
                    None
                } else if invisible && is_invisible_code_point(code_point) {
                    Some("invisible")
                } else if ambiguous && ambiguous_chars.contains_key(&code_point) {
                    Some("ambiguous")
                } else {
                    None
                }
            };
            let Some(kind) = kind else { continue };
            match kind {
                "ambiguous" => ambiguous_count += 1,
                "invisible" => invisible_count += 1,
                _ => non_basic_count += 1,
            }
            if ranges.len() >= 1000 {
                has_more = true;
                break 'outer;
            }
            let confusable = ambiguous_chars
                .get(&code_point)
                .and_then(|cp| char::from_u32(*cp))
                .map(|ch| ch.to_string());
            // Locales in which the character is not ambiguous
            // (`notAmbiguousInLocales`), for the exclude options.
            let not_ambiguous_in: Vec<&str> = if kind == "ambiguous" {
                crate::unicode_table::AMBIGUOUS_LOCALES
                    .iter()
                    .filter(|locale| !locale.starts_with('_'))
                    .filter(|locale| {
                        let mut locales = allowed_locales.clone();
                        locales.push(locale.to_string());
                        !ambiguous_map(&locales).contains_key(&code_point)
                    })
                    .copied()
                    .collect()
            } else {
                Vec::new()
            };
            ranges.push(json!({
                "range": range_json(
                    li as i64 + 1, units + 1, li as i64 + 1,
                    units + 1 + c.len_utf16() as i64),
                "kind": kind,
                "character": c.to_string(),
                "confusableWith": confusable,
                "notAmbiguousInLocales": not_ambiguous_in,
            }));
        }
    }
    json!({
        "ranges": ranges,
        "hasMore": has_more,
        "ambiguousCharacterCount": ambiguous_count,
        "invisibleCharacterCount": invisible_count,
        "nonBasicAsciiCharacterCount": non_basic_count,
    })
}

/// `BasicInplaceReplace.navigateValueSet`
/// (`inplaceReplaceSupport.js`): numbers step by their last
/// one (never below zero going down), and the default
/// keyword value sets cycle. The CSS value sets live in the CSS
/// language worker (milestone 8); the editor worker standalone
/// uses this basic support for every language.
pub fn navigate_value_set(input: &Value) -> Value {
    let up = input.get("up").and_then(Value::as_bool).unwrap_or(true);
    let text1 = input.get("text1").and_then(Value::as_str).unwrap_or("");
    let text2 = input.get("text2").and_then(Value::as_str).unwrap_or("");
    if !text1.is_empty() {
        if let Some(value) = do_navigate_value_set(text1, up) {
            return json!({ "which": 1, "value": value });
        }
    }
    if !text2.is_empty() {
        if let Some(value) = do_navigate_value_set(text2, up) {
            return json!({ "which": 2, "value": value });
        }
    }
    Value::Null
}

fn do_navigate_value_set(text: &str, up: bool) -> Option<String> {
    number_replace(text, up).or_else(|| text_replace(text, up))
}

fn number_replace(value: &str, up: bool) -> Option<String> {
    let precision = 10f64.powi(
        value.len() as i32 - (value.rfind('.').map_or(0, |i| i as i32) + 1),
    );
    let n1 = js_number(value);
    let n2 = js_parse_float(value);
    if let (Some(mut n1), Some(n2)) = (n1, n2) {
        if n1 == n2 {
            if n1 == 0.0 && !up {
                return None;
            }
            n1 = (n1 * precision).floor();
            n1 += if up { precision } else { -precision };
            return Some(js_number_to_string(n1 / precision));
        }
    }
    None
}

/// JavaScript `Number(value)` for the shapes a word or selection
/// can hold; `None` is NaN.
fn js_number(value: &str) -> Option<f64> {
    let text = value.trim();
    if text.is_empty() {
        return Some(0.0);
    }
    if crate::suggest::is_number_word(&text.encode_utf16().collect::<Vec<_>>()) {
        // Hex/octal/binary forms Number() reads.
        let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
        for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
            if let Some(rest) = unsigned.strip_prefix(prefix) {
                let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
                return i64::from_str_radix(rest, radix).ok().map(|n| sign * n as f64);
            }
        }
        return text.parse::<f64>().ok();
    }
    None
}

/// JavaScript `parseFloat(value)`: the longest numeric prefix.
fn js_parse_float(value: &str) -> Option<f64> {
    let text = value.trim_start();
    let bytes = text.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    if text[i..].starts_with("Infinity") {
        return Some(if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    text[..i].parse::<f64>().ok()
}

/// JavaScript `String(number)` for the finite values number
/// replacement produces (integers and short decimals).
fn js_number_to_string(value: f64) -> String {
    if value == value.trunc() && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        let text = format!("{value}");
        text
    }
}

fn text_replace(value: &str, up: bool) -> Option<String> {
    const SETS: &[&[&str]] = &[
        &["true", "false"],
        &["True", "False"],
        &[
            "Private", "Public", "Friend", "ReadOnly", "Partial", "Protected", "WriteOnly",
        ],
        &["public", "protected", "private"],
    ];
    for set in SETS {
        if let Some(idx) = set.iter().position(|entry| *entry == value) {
            let idx = if up {
                (idx + 1) % set.len()
            } else if idx == 0 {
                set.len() - 1
            } else {
                idx - 1
            };
            return Some(set[idx].to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(v: Value) -> Value {
        v
    }

    #[test]
    fn comment_toggle() {
        let out = comment_line(&js(json!({
            "languageId": "javascript",
            "lines": ["const a = 1;", "  const b = 2;"],
            "selections": [{
                "selectionStartLineNumber": 1, "selectionStartColumn": 1,
                "positionLineNumber": 2, "positionColumn": 3,
            }],
            "type": 0, "insertSpace": true, "ignoreEmptyLines": true, "indentSize": 4,
        })));
        assert_eq!(out["edits"].as_array().unwrap().len(), 2);
        assert_eq!(out["edits"][0]["text"], "// ");
        let out = comment_line(&js(json!({
            "languageId": "javascript",
            "lines": ["// const a = 1;"],
            "selections": [{
                "selectionStartLineNumber": 1, "selectionStartColumn": 1,
                "positionLineNumber": 1, "positionColumn": 1,
            }],
            "type": 0, "insertSpace": true, "ignoreEmptyLines": true, "indentSize": 4,
        })));
        assert_eq!(out["edits"][0]["endColumn"], 4);
    }

    #[test]
    fn bracket_match_and_enclosing() {
        let out = bracket_info(&js(json!({
            "languageId": "javascript",
            "lines": ["f(a, [b])"],
            "lineNumber": 1, "column": 6,
        })));
        assert_eq!(out["match"][0]["startColumn"], 6);
        assert_eq!(out["match"][1]["startColumn"], 8);
        let out = bracket_info(&js(json!({
            "languageId": "javascript",
            "lines": ["f(a, [b])"],
            "lineNumber": 1, "column": 3,
        })));
        assert_eq!(out["enclosing"][0]["startColumn"], 2);
    }

    #[test]
    fn smart_select_word_and_brackets() {
        let out = selection_ranges(&js(json!({
            "languageId": "javascript",
            "lines": ["foo(barBaz)"],
            "positions": [{ "lineNumber": 1, "column": 8 }],
            "selectSubwords": true,
            "selectLeadingAndTrailingWhitespace": true,
            "customRanges": [[]],
            "hasCustomProvider": false,
        })));
        let ranges = out[0].as_array().unwrap();
        assert_eq!(ranges[0]["startColumn"], 8);
        assert_eq!(ranges[0]["endColumn"], 11);
        assert!(ranges.iter().any(|r| r["startColumn"] == 1 && r["endColumn"] == 12));
    }

    #[test]
    fn marker_navigation_wraps() {
        let out = marker_move(&js(json!({
            "markers": [
                { "startLineNumber": 1, "startColumn": 1, "endLineNumber": 1, "endColumn": 2 },
                { "startLineNumber": 3, "startColumn": 1, "endLineNumber": 3, "endColumn": 2 },
            ],
            "lines": ["a", "b", "c"],
            "lineNumber": 2, "column": 1, "fwd": true, "nextIdx": -1,
        })));
        assert_eq!(out["index"], 1);
    }

    #[test]
    fn word_distances_locality() {
        // `alpha` occurs in the innermost block, `beta` only in
        // the outer one (outside the innermost range the word
        // scan covers), `gamma` nowhere, keywords always far.
        let out = word_distances(&js(json!({
            "lines": ["function f() {", "  beta();", "  if (x) {", "    alpha();", "    al", "  }", "}"],
            "languageId": "javascript",
            "lineNumber": 5, "column": 7,
            "wordUntil": "al",
            "items": [
                { "label": "alpha", "kind": 1 },
                { "label": "beta", "kind": 1 },
                { "label": "gamma", "kind": 1 },
                { "label": "alpha", "kind": 17 },
            ],
        })));
        let far = 2i64 << 20;
        assert_eq!(out, json!([0, far, far, far]));
        // No enclosing bracket: WordDistance.None.
        let out = word_distances(&js(json!({
            "lines": ["alpha al"],
            "languageId": "javascript",
            "lineNumber": 1, "column": 9,
            "wordUntil": "al",
            "items": [{ "label": "alpha", "kind": 1 }],
        })));
        assert_eq!(out, json!([0]));
    }

    #[test]
    fn navigate_value_set_basic() {
        let nav = |text1: &str, text2: &str, up: bool| {
            navigate_value_set(&js(json!({ "text1": text1, "text2": text2, "up": up })))
        };
        assert_eq!(nav("41", "41", true)["value"], "42");
        // The precision arithmetic steps by one, keeping decimals.
        assert_eq!(nav("1.25", "", true)["value"], "2.25");
        assert_eq!(nav("0", "", false), Value::Null);
        assert_eq!(nav("true", "", true)["value"], "false");
        assert_eq!(nav("false", "", true)["value"], "true");
        assert_eq!(nav("public", "", false)["value"], "private");
        assert_eq!(nav("x", "protected", true)["which"], 2);
        assert_eq!(nav("x", "protected", true)["value"], "private");
    }

    #[test]
    fn unicode_invisible() {
        let out = unicode_highlights(&js(json!({
            "lines": ["a\u{200b}b"],
            "options": { "invisibleCharacters": true, "ambiguousCharacters": true, "nonBasicASCII": false },
        })));
        assert_eq!(out["ranges"].as_array().unwrap().len(), 1);
        assert_eq!(out["ranges"][0]["kind"], "invisible");
    }
}
