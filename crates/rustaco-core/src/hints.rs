//! Parameter hints, inlay hints and code lens
//! (`editor/contrib/parameterHints`, `editor/contrib/inlayHints`,
//! `editor/contrib/codelens`): the computation Monaco puts in
//! `parameterHintsModel.js` / `parameterHintsWidget.js`,
//! `inlayHints.js` / `inlayHintsController.js` / `inlayHintsHover.js`,
//! `codelens.js` / `codelensController.js` / `codelensWidget.js`, plus
//! the `EditorParameterHints` / `EditorInlayHints` option validation of
//! `editorOptions.js`.
//!
//! The widget DOM is the wasm view's (`hints_widget.rs`); provider
//! collection, timers and applying commands/edits are the shell's glue,
//! as with hover and goto. Strings crossing this boundary are measured
//! in UTF-16 code units, as JavaScript measures them.

use serde_json::{json, Value};

fn boolean(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(default)
}

fn clamped_int(value: Option<&Value>, default: i64, min: i64, max: i64) -> i64 {
    // `EditorIntOption.clampedInt`.
    match value.and_then(Value::as_f64) {
        Some(n) if n.is_finite() => (n as i64).clamp(min, max),
        _ => default,
    }
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn from_utf16(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// The `parameterHints` editor option (`EditorParameterHints.validate`).
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterHintsOptions {
    pub enabled: bool,
    pub cycle: bool,
}

impl Default for ParameterHintsOptions {
    fn default() -> Self {
        ParameterHintsOptions { enabled: true, cycle: true }
    }
}

impl ParameterHintsOptions {
    pub fn validate(input: Option<&Value>) -> ParameterHintsOptions {
        let defaults = ParameterHintsOptions::default();
        let Some(input) = input.filter(|v| v.is_object()) else {
            return defaults;
        };
        ParameterHintsOptions {
            enabled: boolean(input.get("enabled"), defaults.enabled),
            cycle: boolean(input.get("cycle"), defaults.cycle),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "enabled": self.enabled, "cycle": self.cycle })
    }
}

/// The `inlayHints` editor option (`EditorInlayHints.validate`). The
/// boolean form of `enabled` is rewritten in place by Monaco; here it
/// is only read.
#[derive(Clone, Debug, PartialEq)]
pub struct InlayHintsOptions {
    pub enabled: String, // on | off | offUnlessPressed | onUnlessPressed
    pub font_size: i64,
    pub font_family: String,
    pub padding: bool,
    pub maximum_length: i64,
}

impl Default for InlayHintsOptions {
    fn default() -> Self {
        InlayHintsOptions {
            enabled: "on".into(),
            font_size: 0,
            font_family: String::new(),
            padding: false,
            maximum_length: 43,
        }
    }
}

impl InlayHintsOptions {
    pub fn validate(input: Option<&Value>) -> InlayHintsOptions {
        let defaults = InlayHintsOptions::default();
        let Some(input) = input.filter(|v| v.is_object()) else {
            return defaults;
        };
        let enabled = match input.get("enabled") {
            Some(Value::Bool(true)) => "on".to_string(),
            Some(Value::Bool(false)) => "off".to_string(),
            Some(Value::String(e))
                if ["on", "off", "offUnlessPressed", "onUnlessPressed"].contains(&e.as_str()) =>
            {
                e.clone()
            }
            _ => defaults.enabled.clone(),
        };
        InlayHintsOptions {
            enabled,
            font_size: clamped_int(input.get("fontSize"), defaults.font_size, 0, 100),
            font_family: input
                .get("fontFamily")
                .and_then(Value::as_str)
                .unwrap_or(&defaults.font_family)
                .to_string(),
            padding: boolean(input.get("padding"), defaults.padding),
            maximum_length: clamped_int(
                input.get("maximumLength"),
                defaults.maximum_length,
                0,
                i64::MAX,
            ),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "fontSize": self.font_size,
            "fontFamily": self.font_family,
            "padding": self.padding,
            "maximumLength": self.maximum_length,
        })
    }
}

// ---------------------------------------------------------------------------
// Parameter hints (`parameterHintsModel.js`, `parameterHintsWidget.js`)
// ---------------------------------------------------------------------------

/// `SignatureHelpTriggerKind`.
pub mod trigger_kind {
    pub const INVOKE: i64 = 1;
    pub const TRIGGER_CHARACTER: i64 = 2;
    pub const CONTENT_CHANGE: i64 = 3;
}

/// `mergeTriggerContexts`: the index of the context that wins when
/// `current` is merged onto `previous`.
pub fn merge_trigger_context(previous: i64, current: i64) -> bool {
    // Returns true when `current` wins.
    match current {
        trigger_kind::INVOKE => true,
        trigger_kind::CONTENT_CHANGE => false,
        _ => {
            let _ = previous;
            true
        }
    }
}

/// What `ParameterHintsModel.next` / `previous` do: the new active
/// signature, or `None` to cancel (at the end without cycling).
pub fn next_active_signature(active: i64, length: i64, cycle: bool, forward: bool) -> Option<i64> {
    if length <= 0 {
        return None;
    }
    if forward {
        let last = (active % length) == (length - 1);
        if (length < 2 || last) && !cycle {
            return None;
        }
        Some(if last && cycle { 0 } else { active + 1 })
    } else {
        let first = active == 0;
        if (length < 2 || first) && !cycle {
            return None;
        }
        Some(if first && cycle { length - 1 } else { active - 1 })
    }
}

fn is_word_unit(unit: u16) -> bool {
    // JavaScript `\w` without the unicode flag.
    (unit as u8).is_ascii_alphanumeric() && unit < 128 || unit == b'_' as u16
}

/// `ParameterHintsWidget.getParameterLabelOffsets` for a string label:
/// the first match of `(\W|^)label(?=\W|$)` in the signature label, as
/// UTF-16 offsets. A label given as `[start, end]` never reaches here.
pub fn parameter_label_offsets(signature_label: &str, parameter_label: &str) -> (i64, i64) {
    let label = utf16(signature_label);
    let param = utf16(parameter_label);
    if param.is_empty() || param.len() > label.len() {
        return (0, 0);
    }
    // The regex engine tries each start position; the `(\W|^)` group
    // consumes one non-word unit (or nothing at the start), then the
    // literal label, then a lookahead for `\W` or the end.
    for start in 0..=(label.len() - param.len()) {
        if label[start..start + param.len()] != param[..] {
            continue;
        }
        // `(\W|^)` before: either at the very start, or the unit before
        // is a non-word unit (consumed by the group).
        if start > 0 && is_word_unit(label[start - 1]) {
            continue;
        }
        let end = start + param.len();
        if end < label.len() && is_word_unit(label[end]) {
            continue;
        }
        return (start as i64, end as i64);
    }
    (0, 0)
}

fn documentation_text(value: Option<&Value>) -> Option<String> {
    // A string, or a markdown string's `value`.
    match value {
        Some(Value::String(text)) => Some(text.clone()),
        Some(object) if object.is_object() => {
            object.get("value").and_then(Value::as_str).map(str::to_string)
        }
        _ => None,
    }
}

/// The parameter hints widget's render plan for one `SignatureHelp`
/// (`ParameterHintsWidget.render`): the signature split around the
/// active parameter, the documentation rows, the overloads counter,
/// the `has-docs` / `empty` / `multiple` classes and the label to
/// announce. Documentation markdown is carried through as
/// `{markdown: {...}}` for the shell's markdown subset (milestone 8
/// owns the pinned renderer, as with hover).
pub fn parameter_hints_render(hints: &Value) -> Value {
    let signatures = hints
        .get("signatures")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let active_signature = hints.get("activeSignature").and_then(Value::as_i64).unwrap_or(0);
    let multiple = signatures.len() > 1;
    let overloads = format!(
        "{:0width$}/{}",
        active_signature + 1,
        signatures.len(),
        width = signatures.len().to_string().len()
    );
    let Some(signature) = signatures.get(active_signature.max(0) as usize) else {
        return json!({
            "multiple": multiple, "overloads": overloads, "signature": null,
        });
    };
    let label = signature.get("label").and_then(Value::as_str).unwrap_or("");
    let parameters = signature
        .get("parameters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let active_parameter_index = signature
        .get("activeParameter")
        .and_then(Value::as_i64)
        .or_else(|| hints.get("activeParameter").and_then(Value::as_i64))
        .unwrap_or(0);
    let label_units = utf16(label);
    let (before, active, after) = if parameters.is_empty() {
        (label.to_string(), String::new(), String::new())
    } else {
        let param = parameters.get(active_parameter_index.max(0) as usize);
        let (start, end) = match param.and_then(|p| p.get("label")) {
            Some(Value::Array(pair)) if pair.len() == 2 => (
                pair[0].as_i64().unwrap_or(0),
                pair[1].as_i64().unwrap_or(0),
            ),
            Some(Value::String(text)) => parameter_label_offsets(label, text),
            _ => (0, 0),
        };
        let start = (start.max(0) as usize).min(label_units.len());
        let end = (end.max(0) as usize).min(label_units.len()).max(start);
        (
            from_utf16(&label_units[..start]),
            from_utf16(&label_units[start..end]),
            from_utf16(&label_units[end..]),
        )
    };
    let active_parameter = parameters.get(active_parameter_index.max(0) as usize);
    // Docs: the active parameter's documentation in a `p >
    // span.documentation`, then the signature's (a `p` for a string,
    // the markdown element itself otherwise).
    let mut docs: Vec<Value> = Vec::new();
    let param_doc = active_parameter.and_then(|p| p.get("documentation"));
    if let Some(doc) = param_doc {
        if !doc.is_null() {
            docs.push(json!({ "kind": "parameter", "documentation": doc }));
        }
    }
    let signature_doc = signature.get("documentation");
    if let Some(doc) = signature_doc {
        if !doc.is_null() {
            docs.push(json!({ "kind": "signature", "documentation": doc }));
        }
    }
    let has_docs = [param_doc, signature_doc].iter().any(|doc| {
        documentation_text(*doc).is_some_and(|text| !text.is_empty())
    });
    // The aria announcement, only when there is an active parameter.
    let announce = active_parameter.map(|param| {
        let mut text = match param.get("label") {
            Some(Value::Array(pair)) if pair.len() == 2 => {
                let start = (pair[0].as_i64().unwrap_or(0).max(0) as usize).min(label_units.len());
                let end = (pair[1].as_i64().unwrap_or(0).max(0) as usize).min(label_units.len());
                from_utf16(&label_units[start..end.max(start)])
            }
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        if let Some(doc) = documentation_text(param.get("documentation")) {
            text.push_str(", ");
            text.push_str(&doc);
        }
        if let Some(doc) = documentation_text(signature_doc) {
            text.push_str(", ");
            text.push_str(&doc);
        }
        format!("{text}, hint")
    });
    json!({
        "multiple": multiple,
        "overloads": overloads,
        "signature": {
            "before": before,
            "active": active,
            "after": after,
            "hasParameters": !parameters.is_empty(),
            "hasDocs": has_docs,
            "docs": docs,
        },
        "announce": announce,
    })
}

// ---------------------------------------------------------------------------
// Inlay hints (`inlayHints.js`, `inlayHintsController.js`)
// ---------------------------------------------------------------------------

/// `InlayHintsFragments` anchor computation: given the hint position
/// (1-based column), the word range at it (1-based columns, if any) and
/// the line's token ranges (0-based offsets), the anchor range
/// (1-based columns) and direction (`before` / `after`).
pub fn inlay_anchor(
    column: i64,
    word: Option<(i64, i64)>,
    tokens: &[(i64, i64)],
) -> (i64, i64, &'static str) {
    let (start_column, end_column) = match word {
        Some((start, end)) => (start, end),
        None => {
            // `_getRangeAtPosition` over the line tokens.
            let offset = column - 1;
            let mut idx = tokens.len().saturating_sub(1);
            for (i, (start, _)) in tokens.iter().enumerate() {
                if *start <= offset {
                    idx = i;
                }
            }
            let (mut start, mut end) = tokens.get(idx).copied().unwrap_or((0, 0));
            if end - start == 1 {
                if start == offset && idx > 1 {
                    let prev = tokens[idx - 1];
                    start = prev.0;
                    end = prev.1;
                } else if end == offset && idx + 1 < tokens.len() {
                    let next = tokens[idx + 1];
                    start = next.0;
                    end = next.1;
                }
            }
            (start + 1, end + 1)
        }
    };
    if start_column < column {
        (start_column, column, "after")
    } else {
        (column, end_column, "before")
    }
}

/// `_getHintsRanges`: visible ranges extended by 30 lines each way,
/// clamped to the model and merged when intersecting or touching.
/// Ranges are `[startLine, startColumn, endLine, endColumn]`.
pub fn inlay_hints_ranges(
    visible: &[(i64, i64, i64, i64)],
    line_count: i64,
    line_max_columns: &[i64],
) -> Vec<(i64, i64, i64, i64)> {
    let extra = 30;
    let mut sorted: Vec<_> = visible.to_vec();
    sorted.sort();
    let mut result: Vec<(i64, i64, i64, i64)> = Vec::new();
    for (sl, sc, el, ec) in sorted {
        // `model.validateRange`: lines clamp to the model, columns to
        // the line's max column.
        let start_line = (sl - extra).clamp(1, line_count.max(1));
        let end_line = (el + extra).clamp(1, line_count.max(1));
        let max_col = |line: i64| {
            line_max_columns
                .get((line - 1).max(0) as usize)
                .copied()
                .unwrap_or(1)
        };
        let extended = (
            start_line,
            sc.clamp(1, max_col(start_line)),
            end_line,
            ec.clamp(1, max_col(end_line)),
        );
        match result.last_mut() {
            Some(last)
                if !(extended.0 > last.2 || (extended.0 == last.2 && extended.1 > last.3)) =>
            {
                // Intersecting or touching: `Range.plusRange`.
                if (extended.2, extended.3) > (last.2, last.3) {
                    last.2 = extended.2;
                    last.3 = extended.3;
                }
            }
            _ => result.push(extended),
        }
    }
    result
}

/// `_getLayoutInfo` of the inlay hints controller.
pub fn inlay_layout_info(
    options: &InlayHintsOptions,
    editor_font_size: f64,
    editor_font_family: &str,
) -> (f64, String, bool, bool) {
    // (fontSize, fontFamily, padding, isUniform)
    let mut font_size = options.font_size as f64;
    if font_size == 0.0 || font_size < 5.0 || font_size > editor_font_size {
        font_size = editor_font_size;
    }
    let font_family = if options.font_family.is_empty() {
        editor_font_family.to_string()
    } else {
        options.font_family.clone()
    };
    let is_uniform =
        !options.padding && font_family == editor_font_family && font_size == editor_font_size;
    (font_size, font_family, options.padding, is_uniform)
}

/// The theme colours `_fillInColors` picks by `InlayHintKind`, as the
/// CSS variables the dynamic rule holds (`asCssVariable`).
pub fn inlay_colors(kind: Option<i64>) -> (&'static str, &'static str) {
    // (backgroundColor, color); Parameter = 2, Type = 1.
    match kind {
        Some(2) => (
            "var(--vscode-editorInlayHint-parameterBackground)",
            "var(--vscode-editorInlayHint-parameterForeground)",
        ),
        Some(1) => (
            "var(--vscode-editorInlayHint-typeBackground)",
            "var(--vscode-editorInlayHint-typeForeground)",
        ),
        _ => (
            "var(--vscode-editorInlayHint-background)",
            "var(--vscode-editorInlayHint-foreground)",
        ),
    }
}

/// `fixSpace`: spaces and tabs become no-break spaces so the view does
/// not render them as visible whitespace.
pub fn fix_space(text: &str) -> String {
    text.replace([' ', '\t'], "\u{a0}")
}

/// The fixed lengths `_updateHintsDecorators` keeps while typing: the
/// old per-item lengths on the cursor line are matched up with the new
/// eligible items in order; an item without an old length gets 0, and
/// leftover old lengths are dropped (Monaco computes the sum for the
/// last item but never stores it).
pub fn inlay_fixed_lengths(old_lengths: &[i64], eligible: usize) -> Vec<i64> {
    (0..eligible)
        .map(|i| old_lengths.get(i).copied().unwrap_or(0))
        .collect()
}

/// One injected-text decoration of the inlay plan.
fn injected(
    item: usize,
    part: Option<usize>,
    whitespace: bool,
    content: &str,
    css: Value,
    cursor_stops: i64,
    width_in_em: Option<f64>,
) -> Value {
    json!({
        "item": item,
        "part": part,
        "whitespace": whitespace,
        "content": content,
        "css": css,
        "cursorStops": cursor_stops,
        // InjectedTextCursorStops: Both 0, Right 1, Left 2, None 3.
        "widthInEm": width_in_em,
    })
}

/// `_updateHintsDecorators`' decoration plan (without the decoration
/// ids, which the shell owns): for each item, the injected texts in
/// order — leading whitespace, label parts with truncation at
/// `maximumLength` per line and at a fixed length while typing,
/// fixed-length padding, trailing whitespace — each with its dynamic
/// CSS properties and cursor stops. Stops after 1500 decorations
/// (`_MAX_DECORATORS`), as Monaco does.
///
/// Input items: `{line, kind, paddingLeft, paddingRight, textEdits,
/// label: string | [{label, command?, location?}], fixedLength?}`.
/// `active` is `{item, index, hasTriggerModifier}` or null.
#[allow(clippy::too_many_arguments)]
pub fn inlay_decorations_plan(
    items: &[Value],
    maximum_length: i64,
    font_size: f64,
    editor_font_size: f64,
    padding: bool,
    is_uniform: bool,
    active: Option<&Value>,
) -> Vec<Value> {
    let mut plan: Vec<Value> = Vec::new();
    let mut current_line = 0i64;
    let mut total_len = 0i64;
    let whitespace = |plan: &mut Vec<Value>, item: usize, is_last: bool| {
        let width_in_pixels = (font_size / 3.0) as i64;
        let width_in_em = width_in_pixels as f64 / editor_font_size;
        plan.push(injected(
            item,
            None,
            true,
            "",
            json!({ "width": format!("{width_in_pixels}px"), "display": "inline-block" }),
            if is_last { 1 } else { 3 },
            Some(width_in_em),
        ));
    };
    for (item_index, item) in items.iter().enumerate() {
        let line = item.get("line").and_then(Value::as_i64).unwrap_or(0);
        if current_line != line {
            current_line = line;
            total_len = 0;
        }
        if maximum_length != 0 && total_len > maximum_length {
            continue;
        }
        if item.get("paddingLeft").and_then(Value::as_bool) == Some(true) {
            whitespace(&mut plan, item_index, false);
        }
        let parts: Vec<Value> = match item.get("label") {
            Some(Value::String(text)) => vec![json!({ "label": text })],
            Some(Value::Array(parts)) => parts.clone(),
            _ => Vec::new(),
        };
        let fixed_length = item.get("fixedLength").and_then(Value::as_i64);
        let mut actual_length = 0i64;
        for (part_index, part) in parts.iter().enumerate() {
            let is_first = part_index == 0;
            let is_last = part_index + 1 == parts.len();
            let (background, color) = inlay_colors(item.get("kind").and_then(Value::as_i64));
            let mut css = json!({
                "fontSize": format!("{}px", trim_number(font_size)),
                "fontFamily": "var(--code-editorInlayHintsFontFamily), \"Droid Sans Mono\", monospace",
                "verticalAlign": if is_uniform { "baseline" } else { "middle" },
                "unicodeBidi": "isolate",
                "backgroundColor": background,
                "color": color,
            });
            if item
                .get("textEdits")
                .and_then(Value::as_array)
                .is_some_and(|edits| !edits.is_empty())
            {
                css["cursor"] = json!("default");
            }
            let is_active = active.is_some_and(|a| {
                a.get("item").and_then(Value::as_u64) == Some(item_index as u64)
                    && a.get("index").and_then(Value::as_u64) == Some(part_index as u64)
            });
            if (part.get("command").is_some_and(|c| !c.is_null())
                || part.get("location").is_some_and(|l| !l.is_null()))
                && is_active
            {
                css["textDecoration"] = json!("underline");
                if active
                    .and_then(|a| a.get("hasTriggerModifier"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    css["color"] = json!("var(--vscode-editorActiveLink-foreground)");
                    css["cursor"] = json!("pointer");
                }
            }
            let text_label = part.get("label").and_then(Value::as_str).unwrap_or("");
            let mut units = utf16(text_label);
            total_len += units.len() as i64;
            let mut too_long = false;
            let over = if maximum_length != 0 {
                total_len - maximum_length
            } else {
                0
            };
            if over > 0 {
                // `textlabel.slice(0, -over) + '…'`
                let keep = (units.len() as i64 - over).max(0) as usize;
                units.truncate(keep);
                units.push(0x2026);
                too_long = true;
            }
            actual_length += units.len() as i64;
            if let Some(fixed) = fixed_length {
                let over_fixed = actual_length - fixed;
                if over_fixed >= 0 {
                    actual_length -= over_fixed;
                    let keep = (units.len() as i64 - (1 + over_fixed)).max(0) as usize;
                    units.truncate(keep);
                    units.push(0x2026);
                    too_long = true;
                }
            }
            if padding {
                let pad = ((font_size / 4.0) as i64).max(1);
                let radius = (font_size / 4.0) as i64;
                let (padding_css, radius_css) = if is_first && (is_last || too_long) {
                    (
                        format!("1px {pad}px"),
                        Some(format!("{radius}px")),
                    )
                } else if is_first {
                    (
                        format!("1px 0 1px {pad}px"),
                        Some(format!("{radius}px 0 0 {radius}px")),
                    )
                } else if is_last || too_long {
                    (
                        format!("1px {pad}px 1px 0"),
                        Some(format!("0 {radius}px {radius}px 0")),
                    )
                } else {
                    ("1px 0 1px 0".to_string(), None)
                };
                css["padding"] = json!(padding_css);
                if let Some(radius_css) = radius_css {
                    css["borderRadius"] = json!(radius_css);
                }
            }
            let cursor_stops = if is_last
                && item.get("paddingRight").and_then(Value::as_bool) != Some(true)
            {
                1 // Right
            } else {
                3 // None
            };
            plan.push(injected(
                item_index,
                Some(part_index),
                false,
                &fix_space(&from_utf16(&units)),
                css,
                cursor_stops,
                None,
            ));
            if too_long {
                break;
            }
        }
        if let Some(fixed) = fixed_length {
            if actual_length < fixed {
                let pad = (fixed - actual_length).max(0) as usize;
                plan.push(injected(
                    item_index,
                    None,
                    false,
                    &"\u{200a}".repeat(pad),
                    json!({}),
                    3,
                    None,
                ));
            }
        }
        if item.get("paddingRight").and_then(Value::as_bool) == Some(true) {
            whitespace(&mut plan, item_index, true);
        }
        if plan.len() > 1500 {
            break;
        }
    }
    plan
}

/// A JavaScript number as it stringifies in a template (`14`, `12.5`).
fn trim_number(value: f64) -> String {
    if value == value.trunc() && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The inlay hint hover's parts (`InlayHintsHover.computeAsync`), as
/// markdown contents with their ordinals: the hint tooltip (0), the
/// double-click hint (10001), the part tooltip (1) and the link hint
/// (10000). The location's hover contents (2 + provider ordinal) are
/// the shell's, as they need the hover providers. A string tooltip
/// becomes a markdown string of its escaped text (`appendText`).
pub fn inlay_hover_parts(
    hint_tooltip: Option<&Value>,
    has_text_edits: bool,
    part_tooltip: Option<&Value>,
    part_has_location: bool,
    part_command: Option<&Value>,
    multi_cursor_modifier: &str,
    is_mac: bool,
) -> Vec<Value> {
    let mut parts: Vec<Value> = Vec::new();
    let tooltip_part = |tooltip: &Value, ordinal: i64| -> Option<Value> {
        match tooltip {
            Value::String(text) => Some(json!({
                "ordinal": ordinal,
                "contents": [{ "value": escape_markdown_text(text) }],
            })),
            object if object.is_object() => Some(json!({
                "ordinal": ordinal,
                "contents": [object],
            })),
            _ => None,
        }
    };
    if let Some(tooltip) = hint_tooltip.filter(|t| !t.is_null()) {
        if let Some(part) = tooltip_part(tooltip, 0) {
            parts.push(part);
        }
    }
    if has_text_edits {
        parts.push(json!({
            "ordinal": 10001,
            "contents": [{ "value": escape_markdown_text("Double-click to insert") }],
        }));
    }
    if let Some(tooltip) = part_tooltip.filter(|t| !t.is_null()) {
        if let Some(part) = tooltip_part(tooltip, 1) {
            parts.push(part);
        }
    }
    if part_has_location || part_command.is_some() {
        let use_meta_key = multi_cursor_modifier == "altKey";
        let kb = if use_meta_key {
            if is_mac { "cmd + click" } else { "ctrl + click" }
        } else if is_mac {
            "option + click"
        } else {
            "alt + click"
        };
        let contents = if part_has_location && part_command.is_some() {
            json!([{ "value": escape_markdown_text(&format!(
                "Go to Definition ({kb}), right click for more"
            )) }])
        } else if part_has_location {
            json!([{ "value": escape_markdown_text(&format!("Go to Definition ({kb})")) }])
        } else {
            let command = part_command.unwrap();
            let id = command.get("id").and_then(Value::as_str).unwrap_or("");
            let title = command.get("title").and_then(Value::as_str).unwrap_or("");
            let args = command
                .get("arguments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            json!([{
                "value": format!(
                    "[Execute Command]({} \"{}\") ({kb})",
                    command_uri(id, &args),
                    title
                ),
                "isTrusted": true,
            }])
        };
        parts.push(json!({ "ordinal": 10000, "contents": contents }));
    }
    parts
}

/// `MarkdownString.appendText` (paragraph newline style): escapes
/// markdown syntax tokens, keeps runs of spaces as `&nbsp;`, and
/// doubles newlines into paragraph breaks.
pub fn escape_markdown_text(text: &str) -> String {
    let mut escaped = String::new();
    let mut chars = text.chars().peekable();
    let mut line_start = true;
    while let Some(ch) = chars.next() {
        if "\\`*_{}[]()#+!~".contains(ch) {
            escaped.push('\\');
            escaped.push(ch);
            line_start = false;
        } else if ch == '-' && line_start {
            escaped.push_str("\\-");
            line_start = false;
        } else {
            escaped.push(ch);
            if ch == '\n' {
                line_start = true;
            } else if ch != ' ' && ch != '\t' {
                line_start = false;
            }
        }
    }
    // Runs of spaces/tabs become `&nbsp;` each, `>` is escaped, and a
    // newline becomes a paragraph break.
    let mut out = String::new();
    for ch in escaped.chars() {
        match ch {
            ' ' | '\t' => out.push_str("&nbsp;"),
            '>' => out.push_str("\\>"),
            '\n' => out.push_str("\n\n"),
            _ => out.push(ch),
        }
    }
    out
}

/// `createCommandUri`: `command:<id>?<encoded arguments JSON>`.
pub fn command_uri(id: &str, arguments: &[Value]) -> String {
    if arguments.is_empty() {
        return format!("command:{id}");
    }
    let encoded = percent_encode(&Value::Array(arguments.to_vec()).to_string());
    format!("command:{id}?{encoded}")
}

fn percent_encode(text: &str) -> String {
    // `encodeURIComponent`.
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*'
            | b'\'' | b'(' | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Code lens (`codelens.js`, `codelensController.js`, `codelensWidget.js`)
// ---------------------------------------------------------------------------

/// `getCodeLensModel`'s sort: by line, provider rank, then column.
/// Input entries are `[line, column, providerRank]`; the result is the
/// order of indices. The sort is stable, as JavaScript's is.
pub fn code_lens_sort(entries: &[(i64, i64, i64)]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| {
        let (line, column, rank) = entries[i];
        (line, rank, column)
    });
    order
}

/// `_renderCodeLensSymbols`' grouping: consecutive lenses (already
/// sorted) on the same line form a group; lenses outside the model
/// are dropped. Input is the sorted lines; the result is groups of
/// indices into it.
pub fn code_lens_groups(lines: &[i64], line_count: i64) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, &line) in lines.iter().enumerate() {
        if line < 1 || line > line_count {
            continue;
        }
        match groups.last_mut() {
            Some(group) if lines[*group.last().unwrap()] == line => group.push(index),
            _ => groups.push(vec![index]),
        }
    }
    groups
}

/// `_getLayoutInfo` of the code lens contribution: (fontSize,
/// codeLensHeight).
pub fn code_lens_layout(
    code_lens_font_size: f64,
    editor_font_size: f64,
    line_height: f64,
) -> (i64, i64) {
    let line_height_factor = (line_height / editor_font_size).max(1.3);
    let mut font_size = code_lens_font_size as i64;
    if font_size == 0 || font_size < 5 {
        font_size = (editor_font_size * 0.9) as i64;
    }
    let height = (font_size as f64 * line_height_factor) as i64;
    (font_size, height)
}

/// `CodeLensContentWidget.withCommands`' children plan: for each lens
/// with a command, a link (with an id) or a span (empty id), the
/// trimmed title split around `$(icon)` codicons
/// (`renderLabelWithIcons`), and ` | ` separators between lenses. When
/// no lens has a symbol at all, the single `no commands` span.
///
/// Input lenses: `[{command: {id, title, tooltip?} | null} | null]`.
/// `id_pool` is the widget's shared counter; the result carries the
/// next value.
pub fn code_lens_children(lenses: &[Value], id_pool: i64) -> Value {
    let mut children: Vec<Value> = Vec::new();
    let mut has_symbol = false;
    let mut pool = id_pool;
    for (index, lens) in lenses.iter().enumerate() {
        if lens.is_null() {
            continue;
        }
        has_symbol = true;
        let Some(command) = lens.get("command").filter(|c| !c.is_null()) else {
            continue;
        };
        let title = command.get("title").and_then(Value::as_str).unwrap_or("");
        let parts = label_with_icons(title.trim());
        let id = command.get("id").and_then(Value::as_str).unwrap_or("");
        let tooltip = command.get("tooltip").cloned().unwrap_or(Value::Null);
        if !id.is_empty() {
            let link_id = format!("c{pool}");
            pool += 1;
            children.push(json!({
                "kind": "link", "id": link_id, "title": tooltip,
                "role": "button", "parts": parts, "lens": index,
            }));
        } else {
            children.push(json!({
                "kind": "span", "title": tooltip, "parts": parts, "lens": index,
            }));
        }
        if index + 1 < lenses.len() {
            children.push(json!({ "kind": "separator", "text": "\u{a0}|\u{a0}" }));
        }
    }
    if !has_symbol {
        children = vec![json!({ "kind": "span", "text": "no commands" })];
    }
    json!({ "children": children, "idPool": pool, "hasSymbol": has_symbol })
}

/// `renderLabelWithIcons`: splits a label around `$(name)` /
/// `$(name~modifier)` into text and codicon parts. An unknown icon
/// name still renders its codicon class in Monaco (the registry
/// falls back), so every well-formed `$(...)` is an icon here.
pub fn label_with_icons(label: &str) -> Vec<Value> {
    // `labelWithIconsRegex`: `(\\|\\$)?\$\((name)(~modifier)?\)` — a
    // leading backslash escapes the icon into literal text.
    let mut parts: Vec<Value> = Vec::new();
    let bytes = label.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' && bytes[i + 1] == b'(' {
            if let Some(close) = label[i + 2..].find(')') {
                let name = &label[i + 2..i + 2 + close];
                let (icon, modifier) = match name.split_once('~') {
                    Some((icon, modifier)) => (icon, Some(modifier)),
                    None => (name, None),
                };
                let valid = !icon.is_empty()
                    && icon.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    && modifier.is_none_or(|m| {
                        !m.is_empty() && m.chars().all(|c| c.is_ascii_alphabetic())
                    });
                if valid {
                    let escaped = i > 0 && bytes[i - 1] == b'\\';
                    if escaped {
                        if start < i - 1 {
                            parts.push(json!({ "text": &label[start..i - 1] }));
                        }
                        parts.push(json!({ "text": &label[i..i + 2 + close + 1] }));
                    } else {
                        if start < i {
                            parts.push(json!({ "text": &label[start..i] }));
                        }
                        let mut class = format!("codicon codicon-{icon}");
                        if let Some(modifier) = modifier {
                            class.push_str(&format!(" codicon-modifier-{modifier}"));
                        }
                        parts.push(json!({ "iconClass": class }));
                    }
                    i = i + 2 + close + 1;
                    start = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    if start < label.len() {
        parts.push(json!({ "text": &label[start..] }));
    }
    if parts.is_empty() {
        parts.push(json!({ "text": "" }));
    }
    parts
}

/// Which lenses `_resolveCodeLensesInViewport` asks to resolve: those
/// without a command whose provider has `resolveCodeLens`.
pub fn code_lens_needs_resolve(has_command: bool, has_resolve: bool) -> bool {
    !has_command && has_resolve
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_options_validate() {
        assert_eq!(
            ParameterHintsOptions::validate(None),
            ParameterHintsOptions::default()
        );
        let options = ParameterHintsOptions::validate(Some(&json!({ "enabled": false })));
        assert!(!options.enabled && options.cycle);
        let options = ParameterHintsOptions::validate(Some(&json!({ "cycle": "yes" })));
        assert!(options.cycle);
    }

    #[test]
    fn inlay_options_validate() {
        let options = InlayHintsOptions::validate(Some(&json!({ "enabled": false })));
        assert_eq!(options.enabled, "off");
        let options = InlayHintsOptions::validate(Some(
            &json!({ "enabled": "sometimes", "fontSize": 250.7, "maximumLength": -1 }),
        ));
        assert_eq!(options.enabled, "on");
        assert_eq!(options.font_size, 100);
        assert_eq!(options.maximum_length, 0);
    }

    #[test]
    fn merge_and_cycle() {
        assert!(merge_trigger_context(2, 1)); // invoke wins
        assert!(!merge_trigger_context(2, 3)); // content change ignored
        assert!(merge_trigger_context(3, 2));
        assert_eq!(next_active_signature(0, 2, true, true), Some(1));
        assert_eq!(next_active_signature(1, 2, true, true), Some(0));
        assert_eq!(next_active_signature(1, 2, false, true), None);
        assert_eq!(next_active_signature(0, 2, true, false), Some(1));
        assert_eq!(next_active_signature(0, 1, false, true), None);
        assert_eq!(next_active_signature(0, 1, true, true), Some(0));
    }

    #[test]
    fn parameter_offsets() {
        assert_eq!(parameter_label_offsets("foo(a: number, b: string)", "a"), (4, 5));
        assert_eq!(parameter_label_offsets("foo(ab, a)", "a"), (8, 9));
        assert_eq!(parameter_label_offsets("foo(a)", "missing"), (0, 0));
        assert_eq!(parameter_label_offsets("foo(...args)", "...args"), (4, 11));
    }

    #[test]
    fn parameter_render() {
        let hints = json!({
            "signatures": [
                { "label": "foo(a, b)", "documentation": "Does foo.",
                  "parameters": [
                    { "label": "a", "documentation": "The a." },
                    { "label": [7, 8] },
                  ] },
                { "label": "foo()", "parameters": [] },
            ],
            "activeSignature": 0,
            "activeParameter": 1,
        });
        let plan = parameter_hints_render(&hints);
        assert_eq!(plan["multiple"], json!(true));
        assert_eq!(plan["overloads"], json!("1/2"));
        assert_eq!(plan["signature"]["before"], json!("foo(a, "));
        assert_eq!(plan["signature"]["active"], json!("b"));
        assert_eq!(plan["signature"]["after"], json!(")"));
        assert_eq!(plan["signature"]["hasDocs"], json!(true));
        assert_eq!(plan["announce"], json!("b, Does foo., hint"));
    }

    #[test]
    fn inlay_anchor_directions() {
        // Inside a word: after the word start.
        assert_eq!(inlay_anchor(5, Some((3, 8)), &[]), (3, 5, "after"));
        // At a word start: before the word.
        assert_eq!(inlay_anchor(3, Some((3, 8)), &[]), (3, 8, "before"));
        // No word: the token at the offset.
        assert_eq!(
            inlay_anchor(6, None, &[(0, 3), (3, 5), (5, 9)]),
            (6, 10, "before")
        );
        // Single-character token at its end: the trailing token.
        assert_eq!(
            inlay_anchor(5, None, &[(0, 3), (3, 4), (4, 9)]),
            (5, 10, "before")
        );
    }

    #[test]
    fn inlay_ranges_merge() {
        let ranges = inlay_hints_ranges(&[(40, 1, 50, 5)], 100, &[10; 100]);
        assert_eq!(ranges, vec![(10, 1, 80, 5)]);
        let ranges = inlay_hints_ranges(&[(1, 1, 2, 1), (90, 1, 95, 1)], 100, &[10; 100]);
        assert_eq!(ranges.len(), 2);
        let ranges = inlay_hints_ranges(&[(1, 1, 2, 1), (60, 1, 95, 1)], 100, &[10; 100]);
        assert_eq!(ranges.len(), 1);
    }

    #[test]
    fn inlay_plan_truncates() {
        let items = vec![
            json!({ "line": 1, "kind": 2, "paddingLeft": true,
                    "label": [{ "label": "first:" }] }),
            json!({ "line": 1, "label": "second parameter name" }),
            json!({ "line": 1, "label": "third" }),
        ];
        let plan = inlay_decorations_plan(&items, 20, 14.0, 14.0, false, true, None);
        // whitespace, "first:", truncated second, then third is skipped
        // (total already over the maximum).
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0]["whitespace"], json!(true));
        assert_eq!(plan[1]["content"], json!("first:"));
        assert_eq!(plan[2]["content"], json!("second\u{a0}paramet…"));
    }

    #[test]
    fn code_lens_sort_group_layout() {
        let order = code_lens_sort(&[(2, 1, 0), (1, 5, 1), (1, 1, 0), (1, 9, 0)]);
        assert_eq!(order, vec![2, 3, 1, 0]);
        assert_eq!(
            code_lens_groups(&[1, 1, 3, 99], 10),
            vec![vec![0, 1], vec![2]]
        );
        assert_eq!(code_lens_layout(0.0, 14.0, 20.0), (12, 17));
        assert_eq!(code_lens_layout(10.0, 14.0, 20.0), (10, 14));
    }

    #[test]
    fn code_lens_children_plan() {
        let lenses = vec![
            json!({ "command": { "id": "a.b", "title": " $(play) Run ", "tooltip": "Run it" } }),
            json!({ "command": { "id": "", "title": "3 references" } }),
            json!({}),
        ];
        let plan = code_lens_children(&lenses, 5);
        let children = plan["children"].as_array().unwrap();
        assert_eq!(children[0]["kind"], json!("link"));
        assert_eq!(children[0]["id"], json!("c5"));
        assert_eq!(children[1]["text"], json!("\u{a0}|\u{a0}"));
        assert_eq!(children[2]["kind"], json!("span"));
        assert_eq!(plan["idPool"], json!(6));
        let empty = code_lens_children(&[Value::Null], 0);
        assert_eq!(empty["children"][0]["text"], json!("no commands"));
    }
}
