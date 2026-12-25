//! Hover (`editor/contrib/hover`): the computation Monaco puts in
//! `contentHoverComputer.js`, `glyphHoverComputer.js`, `hoverUtils.js`,
//! `hoverOperation.js`, `markdownHoverParticipant.js`,
//! `markerHoverParticipant.js`, `contentHoverRendered.js` and
//! `resizableContentWidget.js`, plus the `EditorHover` option validation
//! of `editorOptions.js`.
//!
//! The markdown rendering is the subset that does not need the pinned
//! markdown renderer (milestone 8): paragraphs, headings, lists, rules,
//! fenced code blocks and the inline forms (code, emphasis, links,
//! theme icons, allowlisted raw HTML when `supportHtml` is set). The
//! widget DOM is the wasm view's (`hover_widget.rs`); provider
//! collection and the controller timers are the shell's glue, as with
//! suggest.

use serde_json::{json, Value};

/// The `hover` editor option (`EditorHover.validate`).
#[derive(Clone, Debug, PartialEq)]
pub struct HoverOptions {
    pub enabled: String, // on | off | onKeyboardModifier
    pub delay: i64,
    pub hiding_delay: i64,
    pub sticky: bool,
    pub above: bool,
    pub show_long_line_warning: bool,
}

impl Default for HoverOptions {
    fn default() -> Self {
        HoverOptions {
            enabled: "on".into(),
            delay: 300,
            hiding_delay: 300,
            sticky: true,
            above: true,
            show_long_line_warning: true,
        }
    }
}

fn clamped_int(value: Option<&Value>, default: i64, min: i64, max: i64) -> i64 {
    // `EditorIntOption.clampedInt`: a number is truncated and clamped,
    // anything else is the default.
    match value.and_then(Value::as_f64) {
        Some(n) if n.is_finite() => (n as i64).clamp(min, max),
        _ => default,
    }
}

fn boolean(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(default)
}

impl HoverOptions {
    pub fn validate(input: Option<&Value>) -> HoverOptions {
        let defaults = HoverOptions::default();
        let Some(input) = input.filter(|v| v.is_object()) else {
            return defaults;
        };
        let enabled = match input.get("enabled").and_then(Value::as_str) {
            Some(e @ ("on" | "off" | "onKeyboardModifier")) => e.to_string(),
            _ => defaults.enabled.clone(),
        };
        HoverOptions {
            enabled,
            delay: clamped_int(input.get("delay"), defaults.delay, 0, 10000),
            hiding_delay: clamped_int(input.get("hidingDelay"), defaults.hiding_delay, 0, 600000),
            sticky: boolean(input.get("sticky"), defaults.sticky),
            above: boolean(input.get("above"), defaults.above),
            show_long_line_warning: boolean(
                input.get("showLongLineWarning"),
                defaults.show_long_line_warning,
            ),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "delay": self.delay,
            "hidingDelay": self.hiding_delay,
            "sticky": self.sticky,
            "above": self.above,
            "showLongLineWarning": self.show_long_line_warning,
        })
    }
}

/// `isTriggerModifierPressed`: the opposite modifier of the multi-cursor
/// modifier. `multi_cursor_modifier` is Monaco's validated value
/// (`altKey` by default, else `ctrlKey`/`metaKey`).
pub fn is_trigger_modifier_pressed(
    multi_cursor_modifier: &str,
    ctrl: bool,
    meta: bool,
    alt: bool,
) -> bool {
    if multi_cursor_modifier == "altKey" {
        ctrl || meta
    } else {
        alt
    }
}

/// `shouldShowHover`.
pub fn should_show_hover(
    enabled: &str,
    multi_cursor_modifier: &str,
    ctrl: bool,
    meta: bool,
    alt: bool,
) -> bool {
    match enabled {
        "on" => true,
        "off" => false,
        _ => is_trigger_modifier_pressed(multi_cursor_modifier, ctrl, meta, alt),
    }
}

/// One line decoration as the hover computer reads it.
#[derive(Clone, Copy, Debug)]
pub struct LineDecoration {
    pub start_line: i64,
    pub start_column: i64,
    pub end_line: i64,
    pub end_column: i64,
    pub is_whole_line: bool,
    pub show_if_collapsed: bool,
}

/// `ContentHoverComputer._getLineDecorations`: the decorations of the
/// anchor's line that contain the anchor range (whole-line decorations
/// always, `showIfCollapsed` ones with a character of slack).
pub fn filter_line_decorations(
    anchor_start_column: i64,
    anchor_end_column: i64,
    line_number: i64,
    max_column: i64,
    decorations: &[LineDecoration],
) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, d) in decorations.iter().enumerate() {
        if d.is_whole_line {
            out.push(i);
            continue;
        }
        let start_column = if d.start_line == line_number { d.start_column } else { 1 };
        let end_column = if d.end_line == line_number { d.end_column } else { max_column };
        if d.show_if_collapsed {
            if start_column > anchor_start_column + 1 || anchor_end_column - 1 > end_column {
                continue;
            }
        } else if start_column > anchor_start_column || anchor_end_column > end_column {
            continue;
        }
        out.push(i);
    }
    out
}

/// `isEmptyMarkdownString` over the values of one-or-many markdown
/// strings: empty when there are none or every value is empty.
pub fn is_empty_markdown(values: &[&str]) -> bool {
    values.iter().all(|v| v.is_empty())
}

/// The glyph-hover computer's choice for one decoration: whether its
/// message shows for `lane_or_line` (`None` is the line-number hover).
/// `lane` is the decoration's glyph margin lane (Center = 2 by default).
pub fn glyph_message_shows(lane_or_line: Option<i64>, lane: i64) -> bool {
    match lane_or_line {
        None => true,
        Some(wanted) => lane == wanted,
    }
}

/// `MarkerSeverity.compare`: errors first, then warnings, info, hints.
pub fn marker_severity_order(severities: &[i64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..severities.len()).collect();
    order.sort_by_key(|&i| -severities[i]);
    order
}

/// `getSeverityLabel` / `MarkerSeverity.toString`.
pub fn severity_label(severity: i64) -> &'static str {
    match severity {
        1 => "Hint",
        2 => "Info",
        4 => "Warning",
        8 => "Error",
        _ => "",
    }
}

/// The codicon class of a severity (`SeverityIcon.className`).
pub fn severity_icon_class(severity: i64) -> &'static str {
    match severity {
        8 => "codicon codicon-error",
        4 => "codicon codicon-warning",
        2 => "codicon codicon-info",
        _ => "codicon codicon-lightbulb",
    }
}

/// `RenderedContentHover.computeHoverPositions`: where the widget is
/// anchored and the secondary (leftmost part start) position.
/// `parts` are the hover part ranges; `start_column_boundary` is the
/// first model column of the anchor's view line.
pub fn compute_hover_positions(
    anchor: (i64, i64, i64, i64),
    parts: &[(i64, i64, i64, i64)],
    force_show_at: Option<(i64, i64, i64, i64)>,
    start_column_boundary: i64,
) -> ((i64, i64), (i64, i64)) {
    let anchor_line = anchor.0;
    let mut secondary_column = anchor.1;
    for part in parts {
        if part.0 == anchor_line && part.2 == anchor_line {
            let min_secondary = secondary_column.min(part.1);
            secondary_column = min_secondary.max(start_column_boundary);
        }
    }
    if let Some(force) = force_show_at {
        ((force.0, force.1), (force.0, force.1))
    } else {
        ((anchor.0, anchor.1), (anchor_line, secondary_column))
    }
}

/// `ResizableContentWidget._findPositionPreference`: 1 = above, 2 =
/// below. The spaces are the available heights above and below the
/// anchor line (Monaco subtracts its top/bottom heights first).
pub fn position_preference(above: bool, widget_height: f64, space_above: f64, space_below: f64) -> i64 {
    let max_below = space_below.min(widget_height);
    let max_above = space_above.min(widget_height);
    let max_height = max_above.max(max_below).min(widget_height);
    let height = widget_height.min(max_height);
    if above {
        if height <= max_above { 1 } else { 2 }
    } else if height <= max_below {
        2
    } else {
        1
    }
}

/// `computeDistanceFromPointToRectangle` (the sticky hover's
/// mouse-getting-closer test, which measures to the widget centre).
pub fn distance_to_rectangle(px: f64, py: f64, left: f64, top: f64, width: f64, height: f64) -> f64 {
    let x = left + width / 2.0;
    let y = top + height / 2.0;
    let dx = ((px - x).abs() - width / 2.0).max(0.0);
    let dy = ((py - y).abs() - height / 2.0).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

/// The hover operation's timing (`HoverOperation`): the async
/// computation starts after half the delay, the sync computation at
/// the full delay, and the loading message at three times the delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverOperationState {
    Idle,
    FirstWait,
    SecondWait,
    WaitingForAsync,
    WaitingForAsyncShowingLoading,
}

#[derive(Clone, Copy, Debug)]
pub struct HoverOperationTiming {
    pub delay: i64,
}

impl HoverOperationTiming {
    pub fn first_wait(&self) -> i64 {
        self.delay / 2
    }
    pub fn second_wait(&self) -> i64 {
        self.delay - self.first_wait()
    }
    pub fn loading_message_time(&self) -> i64 {
        3 * self.delay
    }
    /// Results are not sent out before the hover time.
    pub fn sends_results(state: HoverOperationState) -> bool {
        !matches!(state, HoverOperationState::FirstWait | HoverOperationState::SecondWait)
    }
    pub fn is_complete(state: HoverOperationState) -> bool {
        state == HoverOperationState::Idle
    }
    pub fn has_loading_message(state: HoverOperationState) -> bool {
        state == HoverOperationState::WaitingForAsyncShowingLoading
    }
}

// ---------------------------------------------------------------------
// Markdown subset rendering.
//
// The output is a JSON tree the widget DOM builds from:
//   blocks: {type: paragraph|heading|code|hr|list, level, lang, code,
//            ordered, items: [inlines], inlines: [inline]}
//   inline: {type: text|code|strong|em|del|link|icon|break|html,
//            text, href, title, command, tag, children: [inline]}
// `command` is set for a trusted `command:` link; an untrusted one
// renders as its label text only, as Monaco's
// sanitizer leaves it.

#[derive(Clone, Copy, Default)]
pub struct MarkdownFlags {
    pub support_html: bool,
    pub support_theme_icons: bool,
    /// `isTrusted`: true, or the list of enabled command ids.
    pub trusted_all: bool,
}

pub struct MarkdownTrust {
    pub all: bool,
    pub commands: Vec<String>,
}

impl MarkdownTrust {
    pub fn allows(&self, command: &str) -> bool {
        self.all || self.commands.iter().any(|c| c == command)
    }
}

fn text_node(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn push_text(out: &mut Vec<Value>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last["type"] == "text" {
            let merged = format!("{}{}", last["text"].as_str().unwrap_or(""), text);
            last["text"] = json!(merged);
            return;
        }
    }
    out.push(text_node(text));
}

/// Whether a link destination may keep its href (the sanitizer's
/// scheme allowlist, reduced to what hover links use).
fn href_allowed(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    if lower.starts_with('#') || lower.starts_with('/') || lower.starts_with("./")
        || lower.starts_with("../")
    {
        return true;
    }
    match lower.split(':').next() {
        Some(scheme) if lower.contains(':') => {
            matches!(scheme, "http" | "https" | "mailto" | "file" | "vscode" | "vscode-insiders")
        }
        _ => true, // relative
    }
}

const HTML_TAGS: &[&str] = &[
    "b", "strong", "i", "em", "code", "br", "span", "a", "sub", "sup", "s", "del", "u", "kbd",
    "small",
];

/// Parses the inline forms of one markdown text run.
fn parse_inline(
    text: &str,
    flags: &MarkdownFlags,
    trust: &MarkdownTrust,
) -> Vec<Value> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Value> = Vec::new();
    let mut i = 0;
    let mut plain = String::new();
    let flush = |out: &mut Vec<Value>, plain: &mut String| {
        if !plain.is_empty() {
            push_text(out, &decode_entities(plain));
            plain.clear();
        }
    };
    while i < chars.len() {
        let c = chars[i];
        let rest: String = chars[i..].iter().collect();
        // Backslash escape of ASCII punctuation.
        if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            if chars[i + 1] == '\n' {
                flush(&mut out, &mut plain);
                out.push(json!({ "type": "break" }));
            } else {
                plain.push(chars[i + 1]);
            }
            i += 2;
            continue;
        }
        // Theme icon $(name) / $(name~modifier).
        if flags.support_theme_icons && rest.starts_with("$(") {
            if let Some(end) = rest.find(')') {
                let name = &rest[2..end];
                if !name.is_empty()
                    && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '~')
                {
                    flush(&mut out, &mut plain);
                    let icon = name.split('~').next().unwrap_or(name);
                    out.push(json!({ "type": "icon", "text": icon }));
                    i += end + 1;
                    continue;
                }
            }
        }
        // Code span: a run of backticks closed by the same run.
        if c == '`' {
            let run = chars[i..].iter().take_while(|&&ch| ch == '`').count();
            let fence: String = "`".repeat(run);
            if let Some(end) = rest[run..].find(&fence) {
                flush(&mut out, &mut plain);
                let mut code = rest[run..run + end].replace('\n', " ");
                if code.len() > 1 && code.starts_with(' ') && code.ends_with(' ')
                    && code.trim() != ""
                {
                    code = code[1..code.len() - 1].to_string();
                }
                out.push(json!({ "type": "code", "text": code }));
                // `end` is a byte offset; advance by characters.
                i += run + rest[run..run + end].chars().count() + run;
                continue;
            }
        }
        // Image: rendered as its alt text (media is milestone 8).
        if rest.starts_with("![") {
            if let Some((label, _, consumed)) = parse_link(&rest[1..]) {
                plain.push_str(&label);
                i += 1 + consumed;
                continue;
            }
        }
        // Link [label](destination "title").
        if c == '[' {
            if let Some((label, dest, consumed)) = parse_link(&rest) {
                flush(&mut out, &mut plain);
                let (href, title) = split_destination(&dest);
                let children = parse_inline(&label, flags, trust);
                if let Some(command) = href.strip_prefix("command:") {
                    let (id, args) = match command.split_once('?') {
                        Some((id, query)) => (id.to_string(), query.to_string()),
                        None => (command.to_string(), String::new()),
                    };
                    if trust.allows(&id) {
                        let mut node = json!({
                            "type": "link", "href": "", "children": children,
                            "command": id, "commandArgs": args,
                        });
                        if let Some(title) = title {
                            node["title"] = json!(title);
                        }
                        out.push(node);
                    } else {
                        // An untrusted command link renders as its
                        // label text only, with no anchor element.
                        out.extend(children);
                    }
                } else {
                    let mut node = json!({
                        "type": "link",
                        "href": if href_allowed(&href) { href } else { String::new() },
                        "children": children,
                    });
                    if let Some(title) = title {
                        node["title"] = json!(title);
                    }
                    out.push(node);
                }
                i += consumed;
                continue;
            }
        }
        // Autolink <https://…> / <mail@example.com>.
        if c == '<' {
            if let Some(end) = rest.find('>') {
                let inner = &rest[1..end];
                if (inner.contains("://") || inner.starts_with("mailto:"))
                    && !inner.contains(char::is_whitespace)
                {
                    flush(&mut out, &mut plain);
                    out.push(json!({
                        "type": "link", "href": inner,
                        "children": [text_node(inner)],
                    }));
                    i += end + 1;
                    continue;
                }
                // Raw HTML: an allowlisted tag becomes an element when
                // supportHtml is set; otherwise the tag is dropped and
                // its text content stays (the renderer's behaviour).
                if let Some((tag, closing, attrs, consumed)) = parse_html_tag(&rest) {
                    if flags.support_html && HTML_TAGS.contains(&tag.as_str()) {
                        flush(&mut out, &mut plain);
                        if tag == "br" {
                            out.push(json!({ "type": "break" }));
                        } else if closing {
                            out.push(json!({ "type": "htmlClose", "tag": tag }));
                        } else {
                            let mut node = json!({ "type": "htmlOpen", "tag": tag });
                            if tag == "a" {
                                if let Some(href) = attr_value(&attrs, "href") {
                                    node["href"] =
                                        json!(if href_allowed(&href) { href } else { String::new() });
                                }
                            }
                            out.push(node);
                        }
                    }
                    i += consumed;
                    continue;
                }
            }
        }
        // Emphasis: **strong**, __strong__, *em*, _em_, ~~del~~.
        let emphasis: &[(&str, &str)] = &[
            ("**", "strong"), ("__", "strong"), ("~~", "del"), ("*", "em"), ("_", "em"),
        ];
        let mut matched = false;
        for (marker, kind) in emphasis {
            if rest.starts_with(marker) && rest.len() > marker.len() * 2 {
                // `_` does not open emphasis inside a word.
                if *marker == "_" && i > 0 && chars[i - 1].is_alphanumeric() {
                    continue;
                }
                if let Some(end) = find_emphasis_close(&rest[marker.len()..], marker) {
                    let inner = &rest[marker.len()..marker.len() + end];
                    if !inner.trim().is_empty() {
                        flush(&mut out, &mut plain);
                        out.push(json!({
                            "type": kind,
                            "children": parse_inline(inner, flags, trust),
                        }));
                        i += marker.len() + end + marker.len();
                        matched = true;
                        break;
                    }
                }
            }
        }
        if matched {
            continue;
        }
        plain.push(c);
        i += 1;
    }
    flush(&mut out, &mut plain);
    nest_html(out)
}

/// Folds the flat htmlOpen/htmlClose markers into nested nodes.
fn nest_html(flat: Vec<Value>) -> Vec<Value> {
    fn fold(nodes: &[Value], pos: &mut usize, closing: Option<&str>) -> Vec<Value> {
        let mut out = Vec::new();
        while *pos < nodes.len() {
            let node = &nodes[*pos];
            match node["type"].as_str() {
                Some("htmlClose") => {
                    *pos += 1;
                    if closing == node["tag"].as_str() {
                        return out;
                    }
                }
                Some("htmlOpen") => {
                    let tag = node["tag"].as_str().unwrap_or("span").to_string();
                    let href = node.get("href").cloned();
                    *pos += 1;
                    let children = fold(nodes, pos, Some(&tag));
                    let mut element = json!({ "type": "html", "tag": tag, "children": children });
                    if let Some(href) = href {
                        element["href"] = href;
                    }
                    out.push(element);
                }
                _ => {
                    out.push(node.clone());
                    *pos += 1;
                }
            }
        }
        out
    }
    let mut pos = 0;
    fold(&flat, &mut pos, None)
}

fn find_emphasis_close(text: &str, marker: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(found) = text[search..].find(marker) {
        let at = search + found;
        // A single `*` does not close on half of a `**`.
        if marker.len() == 1 && text[at..].starts_with(&marker.repeat(2)) {
            search = at + 2;
            continue;
        }
        if at > 0 {
            return Some(at);
        }
        search = at + marker.len();
    }
    None
}

/// `[label](destination)` at the start of `text`: label, destination
/// and the consumed character count.
fn parse_link(text: &str) -> Option<(String, String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.first() != Some(&'[') {
        return None;
    }
    let mut depth = 0;
    let mut label_end = None;
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\\' => {}
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    label_end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let label_end = label_end?;
    if chars.get(label_end + 1) != Some(&'(') {
        return None;
    }
    let mut depth = 0;
    let mut in_angle = false;
    for (i, &c) in chars.iter().enumerate().skip(label_end + 1) {
        match c {
            '<' => in_angle = true,
            '>' => in_angle = false,
            '(' if !in_angle => depth += 1,
            ')' if !in_angle => {
                depth -= 1;
                if depth == 0 {
                    let label: String = chars[1..label_end].iter().collect();
                    let dest: String = chars[label_end + 2..i].iter().collect();
                    return Some((label, dest, i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a link destination into href and optional title.
fn split_destination(dest: &str) -> (String, Option<String>) {
    let dest = dest.trim();
    let (href, rest) = if let Some(stripped) = dest.strip_prefix('<') {
        match stripped.find('>') {
            Some(end) => (stripped[..end].to_string(), stripped[end + 1..].trim()),
            None => (dest.to_string(), ""),
        }
    } else {
        match dest.find(char::is_whitespace) {
            Some(at) => (dest[..at].to_string(), dest[at..].trim()),
            None => (dest.to_string(), ""),
        }
    };
    let title = if rest.len() >= 2
        && ((rest.starts_with('"') && rest.ends_with('"'))
            || (rest.starts_with('\'') && rest.ends_with('\'')))
    {
        Some(decode_entities(&rest[1..rest.len() - 1]))
    } else {
        None
    };
    (unescape_markdown(&href), title)
}

fn unescape_markdown(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next) if next.is_ascii_punctuation() => out.push(next),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `<tag attrs>`, `</tag>` or `<tag/>` at the start of `text`:
/// tag, closing, attribute text, consumed characters.
fn parse_html_tag(text: &str) -> Option<(String, bool, String, usize)> {
    let inner_end = text.find('>')?;
    let inner = &text[1..inner_end];
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    let inner = inner.strip_suffix('/').unwrap_or(inner);
    let name_len = inner
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .map(char::len_utf8)
        .sum::<usize>();
    if name_len == 0 || !inner.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let tag = inner[..name_len].to_ascii_lowercase();
    let attrs = inner[name_len..].to_string();
    Some((tag, closing, attrs, inner_end + 1))
}

fn attr_value(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let at = lower.find(&format!("{name}="))?;
    let rest = &attrs[at + name.len() + 1..];
    let rest = rest.trim_start();
    if let Some(quoted) = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\'')) {
        let quote = rest.chars().next().unwrap();
        quoted.find(quote).map(|end| quoted[..end].to_string())
    } else {
        Some(rest.split_whitespace().next().unwrap_or("").to_string())
    }
}

/// The character references markdown text carries (`&nbsp;` from
/// `appendText`, `&amp;`, numeric references).
pub fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';').filter(|&e| e <= 12) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parses one markdown string into blocks.
pub fn parse_markdown(value: &str, flags: &MarkdownFlags, trust: &MarkdownTrust) -> Vec<Value> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = value.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        // Fenced code block.
        let fence = fence_run(trimmed);
        if let Some((ticks, lang)) = fence {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                if t.len() >= ticks && t.chars().all(|c| c == '`') {
                    i += 1;
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            blocks.push(json!({
                "type": "code", "lang": lang, "code": code.join("\n"),
            }));
            continue;
        }
        // Heading.
        if let Some((level, text)) = heading(trimmed) {
            blocks.push(json!({
                "type": "heading", "level": level,
                "inlines": parse_inline(text, flags, trust),
            }));
            i += 1;
            continue;
        }
        // Rule.
        if is_rule(trimmed) {
            blocks.push(json!({ "type": "hr" }));
            i += 1;
            continue;
        }
        // List (one level; continuation lines join the item).
        if list_item(trimmed).is_some() {
            let ordered = list_item(trimmed).is_some_and(|(ordered, _)| ordered);
            let mut items = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if t.is_empty() {
                    break;
                }
                match list_item(t) {
                    Some((_, text)) => items.push(text.to_string()),
                    None => {
                        if let Some(last) = items.last_mut() {
                            last.push(' ');
                            last.push_str(t);
                        }
                    }
                }
                i += 1;
            }
            blocks.push(json!({
                "type": "list", "ordered": ordered,
                "items": items.iter()
                    .map(|item| parse_inline(item, flags, trust))
                    .collect::<Vec<_>>(),
            }));
            continue;
        }
        // Blockquote lines render as a paragraph of their text.
        // Paragraph: until a blank line or another block starts.
        let mut paragraph: Vec<String> = Vec::new();
        while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty() {
                break;
            }
            if !paragraph.is_empty()
                && (fence_run(t).is_some() || heading(t).is_some() || is_rule(t)
                    || list_item(t).is_some())
            {
                break;
            }
            paragraph.push(t.strip_prefix('>').map_or(t, |r| r.trim()).to_string());
            i += 1;
        }
        // A setext heading underline turns the paragraph into a heading.
        if i < lines.len() && paragraph.len() == 1 {
            let under = lines[i].trim();
            if !under.is_empty() && under.chars().all(|c| c == '=') {
                blocks.push(json!({
                    "type": "heading", "level": 1,
                    "inlines": parse_inline(&paragraph[0], flags, trust),
                }));
                i += 1;
                continue;
            }
            if under.len() >= 2 && under.chars().all(|c| c == '-') {
                blocks.push(json!({
                    "type": "heading", "level": 2,
                    "inlines": parse_inline(&paragraph[0], flags, trust),
                }));
                i += 1;
                continue;
            }
        }
        blocks.push(json!({
            "type": "paragraph",
            "inlines": parse_inline(&paragraph.join("\n"), flags, trust),
        }));
    }
    blocks
}

fn fence_run(trimmed: &str) -> Option<(usize, String)> {
    let ticks = trimmed.chars().take_while(|&c| c == '`').count();
    if ticks < 3 {
        return None;
    }
    let lang = trimmed[ticks..].trim();
    if lang.contains('`') {
        return None;
    }
    Some((ticks, lang.split_whitespace().next().unwrap_or("").to_string()))
}

fn heading(trimmed: &str) -> Option<(usize, &str)> {
    let level = trimmed.chars().take_while(|&c| c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.starts_with(' ') && !rest.is_empty() {
        return None;
    }
    Some((level, rest.trim().trim_end_matches('#').trim()))
}

fn is_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|c| c == '-')
            || compact.chars().all(|c| c == '*')
            || compact.chars().all(|c| c == '_'))
}

fn list_item(trimmed: &str) -> Option<(bool, &str)> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((false, rest.trim()));
        }
    }
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, rest.trim()));
        }
    }
    None
}

/// Whether a markdown string renders a code block (the
/// `code-hover-contents` class Monaco adds after async tokenization).
pub fn markdown_has_code_block(blocks: &[Value]) -> bool {
    blocks.iter().any(|b| b["type"] == "code")
}

/// The plain text of a markdown string, for the copy button and the
/// accessible content (`getAccessibleContent` reads the rendered
/// text; this is the same text without the DOM).
pub fn markdown_plain_text(value: &str, flags: &MarkdownFlags, trust: &MarkdownTrust) -> String {
    let blocks = parse_markdown(value, flags, trust);
    let mut parts: Vec<String> = Vec::new();
    for block in &blocks {
        match block["type"].as_str() {
            Some("code") => parts.push(block["code"].as_str().unwrap_or("").to_string()),
            Some("hr") => {}
            Some("list") => {
                if let Some(items) = block["items"].as_array() {
                    for item in items {
                        parts.push(inline_plain_text(item));
                    }
                }
            }
            _ => parts.push(inline_plain_text(&block["inlines"])),
        }
    }
    parts.join("\n\n")
}

fn inline_plain_text(inlines: &Value) -> String {
    let mut out = String::new();
    if let Some(nodes) = inlines.as_array() {
        for node in nodes {
            match node["type"].as_str() {
                Some("text") | Some("code") => {
                    out.push_str(node["text"].as_str().unwrap_or(""));
                }
                Some("break") => out.push('\n'),
                Some("icon") => {}
                _ => out.push_str(&inline_plain_text(&node["children"])),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trust() -> MarkdownTrust {
        MarkdownTrust { all: false, commands: vec![] }
    }

    #[test]
    fn options_validation() {
        let defaults = HoverOptions::validate(None);
        assert_eq!(defaults.delay, 300);
        assert!(defaults.sticky && defaults.above);
        let parsed = HoverOptions::validate(Some(&json!({
            "enabled": "off", "delay": 99999, "hidingDelay": -5,
            "sticky": false, "above": "yes", "showLongLineWarning": false,
        })));
        assert_eq!(parsed.enabled, "off");
        assert_eq!(parsed.delay, 10000);
        assert_eq!(parsed.hiding_delay, 0);
        assert!(!parsed.sticky);
        assert!(parsed.above);
        assert!(!parsed.show_long_line_warning);
        let bad = HoverOptions::validate(Some(&json!({ "enabled": "sometimes", "delay": "x" })));
        assert_eq!(bad.enabled, "on");
        assert_eq!(bad.delay, 300);
    }

    #[test]
    fn trigger_modifier() {
        assert!(should_show_hover("on", "altKey", false, false, false));
        assert!(!should_show_hover("off", "altKey", true, false, false));
        assert!(should_show_hover("onKeyboardModifier", "altKey", true, false, false));
        assert!(!should_show_hover("onKeyboardModifier", "altKey", false, false, true));
        assert!(should_show_hover("onKeyboardModifier", "ctrlKey", false, false, true));
        assert!(!should_show_hover("onKeyboardModifier", "ctrlKey", true, false, false));
    }

    #[test]
    fn line_decoration_filter() {
        let decorations = vec![
            LineDecoration { start_line: 1, start_column: 1, end_line: 1, end_column: 6,
                is_whole_line: false, show_if_collapsed: false },
            LineDecoration { start_line: 1, start_column: 7, end_line: 1, end_column: 11,
                is_whole_line: false, show_if_collapsed: false },
            LineDecoration { start_line: 1, start_column: 1, end_line: 2, end_column: 3,
                is_whole_line: true, show_if_collapsed: false },
            LineDecoration { start_line: 1, start_column: 3, end_line: 1, end_column: 3,
                is_whole_line: false, show_if_collapsed: true },
        ];
        // Anchor at column 2: the first, the whole-line and the
        // showIfCollapsed (one character of slack) decorations.
        assert_eq!(filter_line_decorations(2, 2, 1, 12, &decorations), vec![0, 2, 3]);
        assert_eq!(filter_line_decorations(8, 8, 1, 12, &decorations), vec![1, 2]);
    }

    #[test]
    fn marker_order_and_labels() {
        assert_eq!(marker_severity_order(&[4, 8, 2, 8]), vec![1, 3, 0, 2]);
        assert_eq!(severity_label(8), "Error");
        assert_eq!(severity_label(1), "Hint");
        assert_eq!(severity_icon_class(4), "codicon codicon-warning");
    }

    #[test]
    fn hover_positions() {
        let (show, secondary) = compute_hover_positions(
            (3, 5, 3, 5),
            &[(3, 2, 3, 9), (3, 4, 3, 12), (4, 1, 4, 3)],
            None,
            1,
        );
        assert_eq!(show, (3, 5));
        assert_eq!(secondary, (3, 2));
        let (show, secondary) =
            compute_hover_positions((3, 5, 3, 5), &[(3, 2, 3, 9)], Some((3, 7, 3, 9)), 1);
        assert_eq!(show, (3, 7));
        assert_eq!(secondary, (3, 7));
    }

    #[test]
    fn preference() {
        // Above preferred and fits above.
        assert_eq!(position_preference(true, 50.0, 100.0, 100.0), 1);
        // Above preferred but no room above.
        assert_eq!(position_preference(true, 50.0, 10.0, 100.0), 2);
        // Below preferred and fits below.
        assert_eq!(position_preference(false, 50.0, 100.0, 100.0), 2);
        assert_eq!(position_preference(false, 50.0, 100.0, 10.0), 1);
    }

    #[test]
    fn markdown_blocks_and_inline() {
        let flags = MarkdownFlags::default();
        let blocks = parse_markdown(
            "Hello **alpha** and `code`\n\n```js\nconst x = 1;\n```\n\n# Title\n\n- one\n- two",
            &flags,
            &trust(),
        );
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[0]["type"], "paragraph");
        assert_eq!(blocks[0]["inlines"][1]["type"], "strong");
        assert_eq!(blocks[1]["type"], "code");
        assert_eq!(blocks[1]["lang"], "js");
        assert_eq!(blocks[1]["code"], "const x = 1;");
        assert_eq!(blocks[2]["type"], "heading");
        assert_eq!(blocks[3]["type"], "list");
        assert!(markdown_has_code_block(&blocks));
    }

    #[test]
    fn markdown_links_and_trust() {
        let flags = MarkdownFlags::default();
        let blocks = parse_markdown(
            "[site](https://example.com) [cmd](command:editor.action.showHover) [bad](javascript:alert(1))",
            &flags,
            &trust(),
        );
        let inlines = blocks[0]["inlines"].as_array().unwrap();
        assert_eq!(inlines[0]["href"], "https://example.com");
        // The untrusted command link is its label text only.
        assert_eq!(inlines[2]["type"], "text");
        assert_eq!(inlines[2]["text"], "cmd ");
        assert_eq!(inlines[3]["href"], "");
        let trusted = MarkdownTrust { all: true, commands: vec![] };
        let blocks = parse_markdown("[cmd](command:editor.action.showHover)", &flags, &trusted);
        assert_eq!(blocks[0]["inlines"][0]["command"], "editor.action.showHover");
    }

    #[test]
    fn markdown_html_flags() {
        let plain = parse_markdown("<b>bold</b> text", &MarkdownFlags::default(), &trust());
        assert_eq!(plain[0]["inlines"][0]["text"], "bold text");
        let flags = MarkdownFlags { support_html: true, ..Default::default() };
        let html = parse_markdown(
            "<b>bold</b> <script>alert(1)</script>done",
            &flags,
            &trust(),
        );
        assert_eq!(html[0]["inlines"][0]["type"], "html");
        assert_eq!(html[0]["inlines"][0]["tag"], "b");
        // The script tag is dropped, its text stays as text.
        let text = markdown_plain_text("<b>bold</b> <script>alert(1)</script>done", &flags, &trust());
        assert_eq!(text, "bold alert(1)done");
    }

    #[test]
    fn plain_text_and_entities() {
        let flags = MarkdownFlags::default();
        assert_eq!(
            markdown_plain_text("Hello **alpha**\n\n```\ncode line\n```", &flags, &trust()),
            "Hello alpha\n\ncode line"
        );
        assert_eq!(decode_entities("a&nbsp;b &amp; &#65; &#x42;"), "a\u{a0}b & A B");
        assert!(is_empty_markdown(&["", ""]));
        assert!(!is_empty_markdown(&["", "x"]));
    }
}
