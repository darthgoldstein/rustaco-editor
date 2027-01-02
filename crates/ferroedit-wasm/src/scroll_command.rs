//! `editorScroll` and `revealLine` for JavaScript, which scrolls the view.

use ferroedit_core::scroll_command as sc;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::{hn_json, json_to_js};

/// What `args` asks of a view `height` pixels high: `undefined` when it asks nothing. `kind` is
/// `lines` (of the view, by `by`), `fromTopLine` (model lines from the first in view), `top`,
/// `bottom` (the view line `by` above the line count) or `columns`.
#[wasm_bindgen(js_name = editorScrollPlan)]
pub fn editor_scroll_plan(args: &JsValue, height: f64, line_height: f64) -> JsValue {
    let page = sc::page_size(height, line_height);
    let Some(plan) = sc::editor_scroll(&hn_json(args), page) else { return JsValue::UNDEFINED };
    let (kind, by) = match plan.scroll {
        sc::Scroll::Lines(by) => ("lines", by),
        sc::Scroll::FromTopLine(by) => ("fromTopLine", by),
        sc::Scroll::Top => ("top", 0),
        sc::Scroll::Bottom => ("bottom", page),
        sc::Scroll::Columns(by) => ("columns", by),
    };
    json_to_js(&json!({ "kind": kind, "by": by, "revealCursor": plan.reveal_cursor, "select": plan.select }))
}

/// `[line, revealType]` for `revealLine`.
#[wasm_bindgen(js_name = revealLineTarget)]
pub fn reveal_line_target(args: &JsValue, line_count: u32) -> Vec<u32> {
    let (line, at) = sc::reveal_line(&hn_json(args), i64::from(line_count));
    vec![line as u32, u32::from(at)]
}

/// Where a cursor on view line `line` goes to stay in the view lines `first..=last`; 0 to stay.
#[wasm_bindgen(js_name = cursorIntoView)]
pub fn cursor_into_view(line: u32, first: u32, last: u32, surrounding: u32) -> u32 {
    sc::cursor_into_view(line.into(), first.into(), last.into(), surrounding.into()).map_or(0, |to| to as u32)
}
