//! The remaining milestone 7 contrib computations: `sectionHeaders`
//! (`editor/contrib/sectionHeaders` over `editor/common/services/
//! findSectionHeaders.js`), sticky scroll (`editor/contrib/stickyScroll`:
//! the model providers, the candidate walk and the widget state),
//! `middleScroll` (the threshold/scale arithmetic of
//! `middleScrollController.js` over `Point.withThreshold`),
//! `unusualLineTerminators` (the detector's decision), the generic
//! `zoneWidget` layout arithmetic, and `symbolIcons`' registered colours.
//! The controller glue and widget DOM are in `web/rustaco.js` and
//! `crates/rustaco-wasm`; positions are 1-based and columns count UTF-16
//! units, as everywhere in the core.

use serde_json::{json, Value};

use crate::js_regex::Regex;
use crate::monarch::bundled_registry;

fn num(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn fnum(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn from_units(u: &[u16]) -> String {
    String::from_utf16_lossy(u)
}

// ---------------------------------------------------------------------------------------------------------------
// Section headers (`findSectionHeaders.js`)
// ---------------------------------------------------------------------------------------------------------------

struct Header {
    range: [i64; 4],
    text: String,
    has_separator_line: bool,
    should_be_in_comments: bool,
}

impl Header {
    fn to_json(&self) -> Value {
        json!({
            "range": {
                "startLineNumber": self.range[0], "startColumn": self.range[1],
                "endLineNumber": self.range[2], "endColumn": self.range[3],
            },
            "text": self.text,
            "hasSeparatorLine": self.has_separator_line,
            "shouldBeInComments": self.should_be_in_comments,
        })
    }
}

/// `getHeaderText`: trim, a leading dash is the separator line, and all
/// leading/trailing dashes go.
fn header_text(text: &str) -> (String, bool) {
    let text = text.trim();
    let has_separator_line = text.starts_with('-');
    (
        text.trim_start_matches('-').trim_end_matches('-').to_string(),
        has_separator_line,
    )
}

/// `isMultilineRegexSource` of `textModelSearch.js`.
fn is_multiline_regex_source(source: &str) -> bool {
    let chars: Vec<char> = source.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\n' => return true,
            '\\' => {
                i += 1;
                if i >= chars.len() {
                    break;
                }
                if matches!(chars[i], 'n' | 'r' | 'W') {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// `regExpLeadsToEndlessLoop`: the pattern matches the empty string
/// without advancing (the four special sources aside).
fn leads_to_endless_loop(regex: &Regex, source: &str) -> bool {
    if matches!(source, "^" | "^$" | "$" | "^\\s*$") {
        return false;
    }
    regex.exec(&[], 0).is_some()
}

/// Whether `line_prefix` leaves a block comment open
/// (`isInsideBlockComment`).
fn is_inside_block_comment(line_prefix: &[u16], start: &[u16], end: &[u16]) -> bool {
    let mut is_open = false;
    let mut offset = 0;
    while offset < line_prefix.len() {
        let token = if is_open { end } else { start };
        if token.is_empty() {
            break;
        }
        let found = line_prefix[offset..]
            .windows(token.len())
            .position(|w| w == token);
        let Some(index) = found else { break };
        is_open = !is_open;
        offset += index + token.len();
    }
    is_open
}

/// `stripBlockCommentEnd`.
fn strip_block_comment_end(
    label: &str,
    separator: &str,
    end_token: &str,
    captures_are_contiguous: bool,
) -> (String, String) {
    let trimmed = label.trim_end();
    if let Some(stripped) = trimmed.strip_suffix(end_token) {
        return (stripped.trim_end().to_string(), separator.to_string());
    }
    let combined = format!("{separator}{trimmed}");
    if captures_are_contiguous
        && trimmed.encode_utf16().count() < end_token.encode_utf16().count()
        && combined.ends_with(end_token)
    {
        let remaining = &combined[..combined.len() - end_token.len()];
        return (
            String::new(),
            if remaining.trim().is_empty() {
                String::new()
            } else {
                remaining.to_string()
            },
        );
    }
    (label.to_string(), separator.to_string())
}

/// The section-header computation. Input: `text`, `languageId`,
/// `markSectionHeaderRegex`, `findMarkSectionHeaders`,
/// `findRegionSectionHeaders`. Answers `{ hasOptions, headers }`:
/// `hasOptions` is false when the language has neither comments nor
/// folding markers, which is when Monaco's detector has no options and
/// never computes.
pub fn section_headers(input: &Value) -> Value {
    let text = input.get("text").and_then(Value::as_str).unwrap_or("");
    let language_id = input
        .get("languageId")
        .and_then(Value::as_str)
        .unwrap_or("");
    bundled_registry().request_basic_language(language_id);
    let conf = bundled_registry().conf(language_id);
    let comments = conf
        .as_ref()
        .and_then(|c| c.get("comments"))
        .filter(|c| !c.is_null());
    let markers = conf
        .as_ref()
        .and_then(|c| c.get("folding"))
        .and_then(|f| f.get("markers"))
        .filter(|m| !m.is_null());
    if comments.is_none() && markers.is_none() {
        return json!({ "hasOptions": false, "headers": [] });
    }
    let find_region = input
        .get("findRegionSectionHeaders")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let find_mark = input
        .get("findMarkSectionHeaders")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Prefilters: the usual marker pattern cannot match a text
    // without the word `region` in it, and the mark pattern cannot
    // match one without `MARK`; when both prefilter away, the line
    // split below never happens.
    let want_region = find_region
        && markers.is_some_and(|markers| {
            let source = markers
                .get("start")
                .and_then(|start| start.get("$re"))
                .and_then(Value::as_str)
                .unwrap_or("");
            !source.contains("region") || text.contains("region")
        });
    let want_mark = find_mark
        && (!input
            .get("markSectionHeaderRegex")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("MARK")
            || text.contains("MARK"));
    let lines: Vec<&str> = if want_region || want_mark {
        text.split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect()
    } else {
        Vec::new()
    };
    let mut headers: Vec<Header> = Vec::new();
    if want_region {
        if let Some(markers) = markers {
            headers.extend(collect_region_headers(&lines, markers));
        }
    }
    if want_mark {
        let block = comments.and_then(|c| c.get("blockComment")).and_then(|b| {
            Some((
                b.get(0)?.as_str()?.to_string(),
                b.get(1)?.as_str()?.to_string(),
            ))
        });
        let pattern = input
            .get("markSectionHeaderRegex")
            .and_then(Value::as_str)
            .unwrap_or("");
        headers.extend(collect_mark_headers(&lines, pattern, block.as_ref()));
    }
    json!({
        "hasOptions": true,
        "headers": headers.iter().map(Header::to_json).collect::<Vec<_>>(),
    })
}

impl crate::editor::Editor {
    /// Section headers of the editor's model, computed in the core so
    /// the shell does not copy the whole text across for a scan that
    /// usually prefilters away. Input as `section_headers` without
    /// `text`/`languageId`.
    pub fn section_headers(&self, options: &Value) -> Value {
        let mut input = options.clone();
        // Prefilter on the model's lines before copying the whole
        // text into a string: when neither needle the patterns
        // need is present, the computation answers with no headers
        // (and its `hasOptions` from the language alone).
        let find_region = options
            .get("findRegionSectionHeaders")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let find_mark = options
            .get("findMarkSectionHeaders")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mark_pattern = options
            .get("markSectionHeaderRegex")
            .and_then(Value::as_str)
            .unwrap_or("");
        let conf = bundled_registry().conf(self.model.language_id());
        let marker_source = conf
            .as_ref()
            .and_then(|c| c.get("folding"))
            .and_then(|f| f.get("markers"))
            .and_then(|m| m.get("start"))
            .and_then(|start| start.get("$re"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let region_possible = find_region && !marker_source.contains("region");
        let mark_possible = find_mark && !mark_pattern.contains("MARK");
        let mut text = String::new();
        if region_possible || mark_possible || find_region || find_mark {
            let need_region = find_region && marker_source.contains("region");
            let need_mark = find_mark && mark_pattern.contains("MARK");
            let found = (need_region || need_mark)
                && self.model_contains_needles(need_region, need_mark);
            if region_possible || mark_possible || found {
                text = self.model.value();
            }
        }
        if let Some(object) = input.as_object_mut() {
            object.insert("text".to_string(), json!(text));
            object.insert(
                "languageId".to_string(),
                json!(self.model.language_id()),
            );
        }
        section_headers(&input)
    }

    /// Whether any line contains `region` (when `region`) or
    /// `MARK` (when `mark`), scanning the units in place.
    fn model_contains_needles(&self, region: bool, mark: bool) -> bool {
        let mut line: Vec<u16> = Vec::new();
        for number in 1..=self.model.line_count() {
            self.model.line_content_units_into(number, &mut line);
            let has = |needle: &[u8]| {
                line.iter().enumerate().any(|(i, &unit)| {
                    unit == needle[0] as u16
                        && line.len() - i >= needle.len()
                        && line[i..i + needle.len()]
                            .iter()
                            .zip(needle)
                            .all(|(&unit, &byte)| unit == byte as u16)
                })
            };
            if (region && has(b"region")) || (mark && has(b"MARK")) {
                return true;
            }
        }
        false
    }
}

fn collect_region_headers(lines: &[&str], markers: &Value) -> Vec<Header> {
    let mut out = Vec::new();
    let Some(start) = markers.get("start") else {
        return out;
    };
    let Some(source) = start.get("$re").and_then(Value::as_str) else {
        return out;
    };
    let flags: String = start
        .get("flags")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !matches!(c, 'd' | 'g' | 'y'))
        .collect();
    let Ok(regex) = Regex::new(&units(source), &flags) else {
        return out;
    };
    let label_group = regex
        .group_names()
        .iter()
        .find(|(name, _)| name == "label")
        .map(|(_, index)| *index);
    // Prefilter: a marker pattern that mentions "region" and has no
    // alternation cannot match a line without the word.
    let region_only = source.to_lowercase().contains("region") && !source.contains('|');
    for (index, line) in lines.iter().enumerate() {
        if region_only && !line.to_lowercase().contains("region") {
            continue;
        }
        let line_units = units(line);
        let Some(m) = regex.exec(&line_units, 0) else {
            continue;
        };
        let (label_start, label_end) = label_group
            .and_then(|group| m.groups.get(group - 1).copied().flatten())
            .unwrap_or((m.end, line_units.len()));
        let range = [
            index as i64 + 1,
            label_start as i64 + 1,
            index as i64 + 1,
            label_end as i64 + 1,
        ];
        if range[3] > range[1] {
            let (text, has_separator_line) =
                header_text(&from_units(&line_units[label_start..label_end]));
            if !text.is_empty() || has_separator_line {
                out.push(Header {
                    range,
                    text,
                    has_separator_line,
                    should_be_in_comments: false,
                });
            }
        }
    }
    out
}

fn collect_mark_headers(
    lines: &[&str],
    pattern: &str,
    block: Option<&(String, String)>,
) -> Vec<Header> {
    let mut out: Vec<Header> = Vec::new();
    if pattern.trim().is_empty() {
        return out;
    }
    // Prefilter: the default pattern (and any pattern with a literal
    // MARK) cannot match a document without the word.
    if pattern.contains("MARK") && !lines.iter().any(|line| line.contains("MARK")) {
        return out;
    }
    let flags = if is_multiline_regex_source(pattern) {
        "gms"
    } else {
        "gm"
    };
    let Ok(regex) = Regex::new(&units(pattern), flags) else {
        return out;
    };
    if leads_to_endless_loop(&regex, pattern) {
        return out;
    }
    let group_of = |name: &str| {
        regex
            .group_names()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, index)| *index)
    };
    let label_group = group_of("label");
    let separator_group = group_of("separator");
    const CHUNK_SIZE: usize = 100;
    const MAX_SECTION_LINES: usize = 5;
    let mut start_line = 1usize;
    while start_line <= lines.len() {
        let end_line = (start_line + CHUNK_SIZE - 1).min(lines.len());
        let text = lines[start_line - 1..end_line].join("\n");
        let text_units = units(&text);
        let mut last_index = 0usize;
        while let Some(m) = regex.exec(&text_units, last_index) {
            let preceding = &text_units[..m.start];
            let line_offset = preceding.iter().filter(|&&u| u == b'\n' as u16).count();
            let line_number = start_line + line_offset;
            let match_units = &text_units[m.start..m.end];
            let match_height = match_units.iter().filter(|&&u| u == b'\n' as u16).count() + 1;
            let match_end_line = line_number + match_height - 1;
            let line_start = preceding
                .iter()
                .rposition(|&u| u == b'\n' as u16)
                .map(|i| i + 1)
                .unwrap_or(0);
            let start_column = m.start - line_start + 1;
            let end_column = if match_height == 1 {
                start_column + (m.end - m.start)
            } else {
                let last_line_len = match_units
                    .iter()
                    .rposition(|&u| u == b'\n' as u16)
                    .map(|i| match_units.len() - i - 1)
                    .unwrap_or(match_units.len());
                last_line_len + 1
            };
            let group_text = |group: Option<usize>| -> (String, Option<(usize, usize)>) {
                let range = group.and_then(|g| m.groups.get(g - 1).copied().flatten());
                (
                    range
                        .map(|(s, e)| from_units(&text_units[s..e]))
                        .unwrap_or_default(),
                    range,
                )
            };
            let (mut label, label_indices) = group_text(label_group);
            let (mut separator, separator_indices) = group_text(separator_group);
            if let Some((start_token, end_token)) = block {
                let captures_start = [
                    separator_indices.map(|(s, _)| s),
                    label_indices.map(|(s, _)| s),
                    Some(m.end),
                ]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(m.end);
                let captures_line_start = if captures_start == 0 {
                    0
                } else {
                    text_units[..captures_start]
                        .iter()
                        .rposition(|&u| u == b'\n' as u16)
                        .map(|i| i + 1)
                        .unwrap_or(0)
                };
                if is_inside_block_comment(
                    &text_units[captures_line_start..captures_start],
                    &units(start_token),
                    &units(end_token),
                ) {
                    let contiguous = match (separator_indices, label_indices) {
                        (Some((_, se)), Some((ls, _))) => se == ls,
                        _ => false,
                    };
                    (label, separator) =
                        strip_block_comment_end(&label, &separator, end_token, contiguous);
                }
            }
            let has_separator_line = !separator.is_empty();
            if !label.is_empty() || has_separator_line {
                if out
                    .last()
                    .is_none_or(|last| last.range[2] < line_number as i64)
                {
                    out.push(Header {
                        range: [
                            line_number as i64,
                            start_column as i64,
                            match_end_line as i64,
                            end_column as i64,
                        ],
                        text: label,
                        has_separator_line,
                        should_be_in_comments: true,
                    });
                }
            }
            last_index = m.end;
            if m.end == m.start {
                // Monaco sets lastIndex to the match end; a zero-length
                // match the endless-loop check let through would spin,
                // so step one unit as `exec` with `g` does in the
                // chunk loop's next search.
                last_index += 1;
            }
        }
        start_line += CHUNK_SIZE - MAX_SECTION_LINES;
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Sticky scroll (`stickyScrollModelProvider.js`, `stickyScrollProvider.js`,
// `stickyScrollController.js` `findScrollWidgetState`)
// ---------------------------------------------------------------------------------------------------------------

/// One `StickyElement`: a range (absent at the root) and its children.
#[derive(Clone, Debug)]
struct StickyElement {
    range: Option<(i64, i64)>,
    children: Vec<StickyElement>,
}

fn comparator(a: (i64, i64), b: (i64, i64)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(b.1.cmp(&a.1))
}

/// A symbol as the shell sends it: either the outline object or the
/// compact `[selectionStartLine, rangeEndLine, children]` row, so a
/// scroll frame does not re-serialize whole symbol objects.
fn symbol_start_end(symbol: &Value) -> (i64, i64) {
    if let Some(row) = symbol.as_array() {
        return (
            row.first().and_then(Value::as_i64).unwrap_or(0),
            row.get(1).and_then(Value::as_i64).unwrap_or(0),
        );
    }
    let range = symbol.get("range").cloned().unwrap_or(Value::Null);
    let selection = symbol
        .get("selectionRange")
        .cloned()
        .unwrap_or(Value::Null);
    (
        num(&selection, "startLineNumber"),
        num(&range, "endLineNumber"),
    )
}

fn symbol_children(symbol: &Value) -> &[Value] {
    if let Some(row) = symbol.as_array() {
        return row
            .get(2)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
    }
    symbol
        .get("children")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// `_stickyModelFromOutlineElement`: the element's range is its
/// selection range's start to its range's end; a child on the same
/// start line as its parent is replaced by its own children, and a
/// child whose selection starts on its range's end line is dropped.
fn sticky_from_outline_element(symbol: &Value, previous_start: i64) -> StickyElement {
    let (start, end) = symbol_start_end(symbol);
    let mut children = Vec::new();
    for child in symbol_children(symbol) {
        let (child_start, child_end) = symbol_start_end(child);
        if child_start != child_end {
            if child_start != previous_start {
                children.push(sticky_from_outline_element(child, child_start));
            } else {
                for subchild in symbol_children(child) {
                    children.push(sticky_from_outline_element(subchild, child_start));
                }
            }
        }
    }
    children.sort_by(|a, b| {
        comparator(
            a.range.unwrap_or((0, 0)),
            b.range.unwrap_or((0, 0)),
        )
    });
    StickyElement {
        range: Some((start, end)),
        children,
    }
}

/// The outline sticky model (`_stickyModelFromOutlineModel` for one
/// provider's symbols; the shell picks the provider group as Monaco
/// does, by the largest sum of ranges).
fn sticky_from_outline(symbols: &[Value]) -> StickyElement {
    let mut sorted: Vec<&Value> = symbols.iter().collect();
    sorted.sort_by(|a, b| comparator(symbol_start_end(a), symbol_start_end(b)));
    StickyElement {
        range: None,
        children: sorted
            .into_iter()
            .map(|symbol| {
                sticky_from_outline_element(symbol, symbol_start_end(symbol).0)
            })
            .collect(),
    }
}

/// `_fromFoldingRegions`: regions are `[start, end]` rows in folding
/// order; a region's parent is the nearest earlier region containing
/// it, and its sticky range ends one line past the region's end.
fn sticky_from_folding(regions: &[(i64, i64)]) -> StickyElement {
    fn insert(
        element: &mut StickyElement,
        path: &[usize],
        child: StickyElement,
    ) -> Vec<usize> {
        let mut node = element;
        for &index in path {
            node = &mut node.children[index];
        }
        node.children.push(child);
        let mut next = path.to_vec();
        next.push(node.children.len() - 1);
        next
    }
    let mut root = StickyElement {
        range: None,
        children: Vec::new(),
    };
    // Folding regions are sorted and properly nested, so the parent
    // (`getParentIndex`) is found with a stack in one pass rather
    // than a scan of every earlier region.
    let mut stack: Vec<((i64, i64), Vec<usize>)> = Vec::new();
    for &(start, end) in regions {
        while let Some(&((parent_start, parent_end), _)) = stack.last() {
            if parent_start <= start
                && end <= parent_end
                && (parent_start, parent_end) != (start, end)
            {
                break;
            }
            stack.pop();
        }
        let path = stack
            .last()
            .map(|(_, path)| path.clone())
            .unwrap_or_default();
        let child = StickyElement {
            range: Some((start, end + 1)),
            children: Vec::new(),
        };
        let child_path = insert(&mut root, &path, child);
        stack.push(((start, end), child_path));
    }
    root
}

struct Candidate {
    start: i64,
    end: i64,
    top: f64,
    height: f64,
}

/// `getCandidateStickyLinesIntersectingFromStickyModel`.
#[allow(clippy::too_many_arguments)]
fn candidates_from(
    element: &StickyElement,
    range: (i64, i64),
    line_height: f64,
    line_count: i64,
    result: &mut Vec<Candidate>,
    top: f64,
    last_start: i64,
) {
    if element.children.is_empty() {
        return;
    }
    let starts: Vec<i64> = element
        .children
        .iter()
        .filter_map(|child| child.range.map(|r| r.0))
        .collect();
    // Monaco's `binarySearch` answers `-(insertion) - 1` for a miss,
    // and `updateIndex` maps that to `insertion - 1`, floored at 0.
    let update_index = |index: Result<usize, usize>| -> i64 {
        match index {
            Ok(i) => i as i64,
            Err(i) => (i as i64 - 1).max(0),
        }
    };
    let lower = update_index(starts.binary_search(&range.0));
    let upper = update_index(starts.binary_search(&range.1));
    let mut last_line = last_start;
    let mut i = lower;
    while i <= upper {
        if i >= 0 {
            if let Some(child) = element.children.get(i as usize) {
                if let Some((start, end)) = child.range {
                    if end > start + 1
                        && range.0 <= end + 1
                        && start - 1 <= range.1
                        && start != last_line
                        && start >= 1
                        && end <= line_count + 1
                    {
                        last_line = start;
                        result.push(Candidate {
                            start,
                            end: end - 1,
                            top,
                            height: line_height,
                        });
                        candidates_from(
                            child,
                            range,
                            line_height,
                            line_count,
                            result,
                            top + line_height,
                            start,
                        );
                    }
                }
            }
        }
        i += 1;
    }
}

/// The outline root, choosing the provider group as Monaco does:
/// the previous provider when it still answers, else the group with
/// the largest sum of symbol ranges. Input `symbols` (one group's
/// symbols) or `symbolGroups` (`[providerId, symbols]` rows) with
/// `previousProviderId`.
fn sticky_outline_root(input: &Value) -> Option<StickyElement> {
    if let Some(symbols) = input.get("symbols").and_then(Value::as_array) {
        if !symbols.is_empty() {
            return Some(sticky_from_outline(symbols));
        }
    }
    let groups = input.get("symbolGroups").and_then(Value::as_array)?;
    let previous = input
        .get("previousProviderId")
        .and_then(Value::as_str)
        .unwrap_or("");
    fn sum(symbols: &[Value]) -> i64 {
        symbols
            .iter()
            .map(|symbol| {
                let (start, end) = symbol_start_end(symbol);
                end - start + sum(symbol_children(symbol))
            })
            .sum()
    }
    let mut best: Option<(&[Value], i64)> = None;
    for group in groups {
        let Some(symbols) = group.get(1).and_then(Value::as_array) else {
            continue;
        };
        if symbols.is_empty() {
            continue;
        }
        if !previous.is_empty()
            && group.get(0).and_then(Value::as_str) == Some(previous)
        {
            return Some(sticky_from_outline(symbols));
        }
        let score = sum(symbols);
        if best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((symbols, score));
        }
    }
    best.map(|(symbols, _)| sticky_from_outline(symbols))
}

/// The sticky widget state for one scroll position. Input:
/// `model` (`outlineModel` | `foldingProviderModel` |
/// `indentationModel`), `symbols`/`symbolGroups` (for the outline
/// model), `regions` (`[start, end]` folding rows),
/// `visibleStart`/`visibleEnd`, `scrollTop`, `lineHeight`,
/// `maxLineCount`, `editorHeight`, `lineCount`, `hiddenRanges`
/// (`[start, end]` rows), and `zones` (`[keyLine, height]` reserved
/// heights, for line tops). Answers
/// `{ startLineNumbers, endLineNumbers, lastLineRelativePosition }`,
/// the `StickyScrollWidgetState` (without `showEndForLine`).
pub fn sticky_state(input: &Value) -> Value {
    let empty = json!({
        "startLineNumbers": [], "endLineNumbers": [], "lastLineRelativePosition": 0,
    });
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("outlineModel");
    let root = if model == "outlineModel" {
        match sticky_outline_root(input) {
            Some(root) => root,
            None => return empty,
        }
    } else {
        let regions: Vec<(i64, i64)> = input
            .get("regions")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        Some((row.get(0)?.as_i64()?, row.get(1)?.as_i64()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if regions.is_empty() {
            return empty;
        }
        sticky_from_folding(&regions)
    };
    let line_height = fnum(input, "lineHeight");
    let line_count = num(input, "lineCount");
    let visible = (num(input, "visibleStart"), num(input, "visibleEnd"));
    if visible.0 > visible.1 || line_height <= 0.0 {
        return empty;
    }
    let mut candidates = Vec::new();
    candidates_from(
        &root,
        visible,
        line_height,
        line_count,
        &mut candidates,
        0.0,
        -1,
    );
    // `filterHiddenRanges`.
    let hidden: Vec<(i64, i64)> = input
        .get("hiddenRanges")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| Some((row.get(0)?.as_i64()?, row.get(1)?.as_i64()?)))
                .collect()
        })
        .unwrap_or_default();
    candidates.retain(|candidate| {
        !hidden.iter().any(|&(hs, he)| {
            candidate.start >= hs && candidate.end <= he + 1
        })
    });
    // `findScrollWidgetState`: at most a quarter of the editor height
    // in lines, and at most `maxLineCount`.
    let theoretical = fnum(input, "editorHeight") / line_height;
    let max_sticky = (theoretical * 0.25).round() as i64;
    let max_lines = max_sticky.min(num(input, "maxLineCount"));
    let scroll_top = fnum(input, "scrollTop");
    // Line tops from the view layout: hidden lines take no room and
    // view zones reserve theirs. Both lists are binary-searched, so
    // a scroll frame does no whole-document work.
    let mut zones: Vec<(i64, f64)> = input
        .get("zones")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some((row.get(0)?.as_i64()?, row.get(1)?.as_f64()?))
                })
                .collect()
        })
        .unwrap_or_default();
    zones.sort_by_key(|&(key, _)| key);
    let mut zone_prefix: Vec<f64> = Vec::with_capacity(zones.len());
    let mut accumulated = 0.0;
    for &(_, height) in &zones {
        accumulated += height;
        zone_prefix.push(accumulated);
    }
    let tops = input.get("lineTops").cloned().unwrap_or(Value::Null);
    let top_of = |line: i64| -> f64 {
        if let Some(top) = tops.get(line.to_string()).and_then(Value::as_f64) {
            return top;
        }
        let mut view = line;
        for &(hs, he) in &hidden {
            if he < line {
                view -= he - hs + 1;
            } else if hs <= line {
                view -= line - hs + 1;
            } else {
                break;
            }
        }
        let zone_index = zones.partition_point(|&(key, _)| key <= line);
        let zone_height = if zone_index == 0 {
            0.0
        } else {
            zone_prefix[zone_index - 1]
        };
        (view.max(1) - 1) as f64 * line_height + zone_height
    };
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut last_relative = 0.0;
    for candidate in &candidates {
        let top_of_element = candidate.top;
        let bottom_of_element = top_of_element + candidate.height;
        let top_of_beginning = top_of(candidate.start) - scroll_top;
        let bottom_of_end = top_of(candidate.end) + line_height - scroll_top;
        if top_of_element > top_of_beginning && top_of_element <= bottom_of_end {
            starts.push(candidate.start);
            ends.push(candidate.end + 1);
            if bottom_of_element > bottom_of_end {
                last_relative = bottom_of_end - bottom_of_element;
            }
        }
        if starts.len() as i64 == max_lines {
            break;
        }
    }
    json!({
        "startLineNumbers": starts,
        "endLineNumbers": ends,
        "lastLineRelativePosition": last_relative,
    })
}

/// The candidate start/end lines a sticky computation may ask the
/// shell for tops of, so the shell does not compute tops for the
/// whole document: every scope start and end in the model. Input as
/// `sticky_state` without the scroll fields; answers the sorted
/// unique lines.
pub fn sticky_candidate_lines(input: &Value) -> Value {
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("outlineModel");
    let root = if model == "outlineModel" {
        match sticky_outline_root(input) {
            Some(root) => root,
            None => return json!([]),
        }
    } else {
        let regions: Vec<(i64, i64)> = input
            .get("regions")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        Some((row.get(0)?.as_i64()?, row.get(1)?.as_i64()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        sticky_from_folding(&regions)
    };
    fn collect(element: &StickyElement, out: &mut Vec<i64>) {
        if let Some((start, end)) = element.range {
            out.push(start);
            out.push(end - 1);
        }
        for child in &element.children {
            collect(child, out);
        }
    }
    let mut lines = Vec::new();
    collect(&root, &mut lines);
    lines.sort_unstable();
    lines.dedup();
    json!(lines)
}

// ---------------------------------------------------------------------------------------------------------------
// Middle scroll (`middleScrollController.js`)
// ---------------------------------------------------------------------------------------------------------------

/// One animation frame of a middle-scroll session: the mouse delta
/// past the 5px threshold, scaled by the frame duration over 32ms,
/// the direction attribute, and whether it scrolled. Input:
/// `dx`, `dy` (mouse minus initial), `frameMs`.
pub fn middle_scroll_frame(input: &Value) -> Value {
    let threshold = |value: f64| {
        if value > 5.0 {
            value - 5.0
        } else if value < -5.0 {
            value + 5.0
        } else {
            0.0
        }
    };
    let dx = threshold(fnum(input, "dx"));
    let dy = threshold(fnum(input, "dy"));
    let factor = fnum(input, "frameMs") / 32.0;
    let scroll_dx = dx * factor;
    let scroll_dy = dy * factor;
    let mut direction = String::new();
    if dy < 0.0 {
        direction.push('n');
    } else if dy > 0.0 {
        direction.push('s');
    }
    if dx < 0.0 {
        direction.push('w');
    } else if dx > 0.0 {
        direction.push('e');
    }
    json!({
        "scrollDx": scroll_dx,
        "scrollDy": scroll_dy,
        "direction": direction,
        "didScroll": scroll_dx != 0.0 || scroll_dy != 0.0,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Unusual line terminators (`unusualLineTerminators.js`)
// ---------------------------------------------------------------------------------------------------------------

/// The detector's decision for one check. Input: `config`
/// (`off` | `auto` | `prompt`), `hasModel`, `mightContain`, `ignored`,
/// `readOnly`, `presenting`. Answers `none` | `remove` | `prompt`.
pub fn unusual_line_terminators_decision(input: &Value) -> Value {
    let flag = |key: &str| input.get(key).and_then(Value::as_bool).unwrap_or(false);
    let config = input.get("config").and_then(Value::as_str).unwrap_or("");
    let decision = if config == "off"
        || !flag("hasModel")
        || !flag("mightContain")
        || flag("ignored")
        || flag("readOnly")
    {
        "none"
    } else if config == "auto" {
        "remove"
    } else if flag("presenting") {
        "none"
    } else {
        "prompt"
    };
    json!(decision)
}

/// Whether text contains a line or paragraph separator
/// (`containsUnusualLineTerminators`). The shell's model flag is the
/// buffer's `mightContainUnusualLineTerminators`, which only ever
/// turns on (on build and on insert) and off on removal.
pub fn contains_unusual_line_terminators(text: &str) -> bool {
    text.contains('\u{2028}') || text.contains('\u{2029}')
}

// ---------------------------------------------------------------------------------------------------------------
// Zone widget (`zoneWidget.js`)
// ---------------------------------------------------------------------------------------------------------------

/// The generic zone widget's layout arithmetic. Input: `lineHeight`,
/// `editorHeight`, `heightInLines`, `showArrow`, `showFrame`,
/// `frameWidth` (optional). Answers the clamped height in lines, the
/// arrow height, the frame thickness, the decorating height and the
/// container height in pixels.
pub fn zone_widget_layout(input: &Value) -> Value {
    let line_height = fnum(input, "lineHeight");
    let editor_height = fnum(input, "editorHeight");
    let max_height = (12.0f64).max(editor_height / line_height * 0.8);
    let height_in_lines = fnum(input, "heightInLines").min(max_height);
    let show_arrow = input
        .get("showArrow")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let show_frame = input
        .get("showFrame")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let arrow_height = if show_arrow {
        (line_height / 3.0).round()
    } else {
        0.0
    };
    let frame_thickness = if show_frame {
        input
            .get("frameWidth")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| (line_height / 9.0).round())
    } else {
        0.0
    };
    let decorating = (if show_arrow { 2.0 * arrow_height } else { 0.0 })
        + (if show_frame {
            2.0 * input
                .get("frameWidth")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| (line_height / 9.0).round())
        } else {
            0.0
        });
    json!({
        "heightInLines": height_in_lines,
        "maxHeightInLines": max_height,
        "arrowHeight": arrow_height,
        "frameThickness": frame_thickness,
        "decoratingHeight": decorating,
        "containerHeight": height_in_lines * line_height - decorating,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Symbol icons (`symbolIcons.js`)
// ---------------------------------------------------------------------------------------------------------------

/// The registered `symbolIcon.*Foreground` colours for a colour
/// scheme (`dark` | `light` | `hcDark` | `hcLight`), with the
/// `foreground` reference resolved against `foreground` (the theme's
/// own foreground colour, when it defines one).
pub fn symbol_icon_colors(scheme: &str, foreground: Option<&str>) -> Vec<(String, String)> {
    let foreground_default = match scheme {
        "light" => "#616161",
        "hcDark" => "#FFFFFF",
        "hcLight" => "#292929",
        _ => "#CCCCCC",
    };
    let foreground = foreground.unwrap_or(foreground_default).to_string();
    let pick = |dark: &str, light: &str| -> String {
        match scheme {
            "light" | "hcLight" => light.to_string(),
            _ => dark.to_string(),
        }
    };
    let orange = || pick("#EE9D28", "#D67E00");
    let purple = || pick("#B180D7", "#652D90");
    let blue = || pick("#75BEFF", "#007ACC");
    let fg = || foreground.clone();
    [
        ("array", fg()),
        ("boolean", fg()),
        ("class", orange()),
        ("color", fg()),
        ("constant", fg()),
        ("constructor", purple()),
        ("enumerator", orange()),
        ("enumeratorMember", blue()),
        ("event", orange()),
        ("field", blue()),
        ("file", fg()),
        ("folder", fg()),
        ("function", purple()),
        ("interface", blue()),
        ("key", fg()),
        ("keyword", fg()),
        ("method", purple()),
        ("module", fg()),
        ("namespace", fg()),
        ("null", fg()),
        ("number", fg()),
        ("object", fg()),
        ("operator", fg()),
        ("package", fg()),
        ("property", fg()),
        ("reference", fg()),
        ("snippet", fg()),
        ("string", fg()),
        ("struct", fg()),
        ("text", fg()),
        ("typeParameter", fg()),
        ("unit", fg()),
        ("variable", blue()),
    ]
    .into_iter()
    .map(|(kind, color)| (format!("symbolIcon.{kind}Foreground"), color))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_headers_mark_and_region() {
        let result = section_headers(&json!({
            "text": "// MARK: - First Section\nconst a = 1;\n// #region Second Region\nconst b = 2;\n// #endregion\n/* MARK: Block Head */\nconst s = \"MARK: Not Comment\";",
            "languageId": "javascript",
            "markSectionHeaderRegex": "\\bMARK:\\s*(?<separator>-?)\\s*(?<label>.*)$",
            "findMarkSectionHeaders": true,
            "findRegionSectionHeaders": true,
        }));
        assert_eq!(result["hasOptions"], json!(true));
        let headers = result["headers"].as_array().unwrap();
        let texts: Vec<&str> = headers
            .iter()
            .map(|h| h["text"].as_str().unwrap())
            .collect();
        // The string-literal MARK is computed here and filtered out by
        // the detector's token check, as in Monaco.
        assert_eq!(
            texts,
            ["Second Region", "First Section", "Block Head", "Not Comment\";"]
        );
        assert_eq!(headers[3]["shouldBeInComments"], json!(true));
        assert_eq!(headers[1]["hasSeparatorLine"], json!(true));
        assert_eq!(headers[1]["range"]["startColumn"], json!(4));
        assert_eq!(headers[0]["shouldBeInComments"], json!(false));
    }

    #[test]
    fn sticky_indentation_state() {
        // function outer (1-7) > if (2-5), scrolled so line 4 is first.
        let result = sticky_state(&json!({
            "model": "indentationModel",
            "regions": [[1, 7], [2, 5]],
            "visibleStart": 4, "visibleEnd": 28,
            "scrollTop": 60, "lineHeight": 20,
            "maxLineCount": 5, "editorHeight": 500, "lineCount": 38,
            "hiddenRanges": [], "lineTops": {},
        }));
        assert_eq!(result["startLineNumbers"], json!([1, 2]));
        assert_eq!(result["endLineNumbers"], json!([8, 6]));
    }

    #[test]
    fn middle_scroll_threshold() {
        let frame = middle_scroll_frame(&json!({ "dx": 3, "dy": 37, "frameMs": 32 }));
        assert_eq!(frame["scrollDx"], json!(0.0));
        assert_eq!(frame["scrollDy"], json!(32.0));
        assert_eq!(frame["direction"], json!("s"));
        assert_eq!(frame["didScroll"], json!(true));
    }

    #[test]
    fn zone_widget_layout_clamps() {
        let layout = zone_widget_layout(&json!({
            "lineHeight": 20, "editorHeight": 500, "heightInLines": 18,
            "showArrow": true, "showFrame": true,
        }));
        assert_eq!(layout["heightInLines"], json!(18.0));
        assert_eq!(layout["arrowHeight"], json!(7.0));
        assert_eq!(layout["frameThickness"], json!(2.0));
        assert_eq!(layout["containerHeight"], json!(342.0));
    }
}
