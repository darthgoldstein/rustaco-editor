//! The wasm face of `ferroedit_core::hints_session`: one editor's
//! parameter hints controller and the inlay hints decisions. The shell
//! keeps the providers, their results, timers and decorations.

use ferroedit_core::hints_session::{self as core, Change, Earlier, Gesture, Shown};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{js_to_json, json_to_js};

#[wasm_bindgen]
pub struct ParameterHintsSession {
    session: core::ParameterHints,
}

#[wasm_bindgen]
impl ParameterHintsSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ParameterHintsSession {
        ParameterHintsSession { session: core::ParameterHints::new() }
    }

    /// The providers' trigger and retrigger characters as code units.
    #[wasm_bindgen(js_name = setCharacters)]
    pub fn set_characters(&mut self, trigger: Vec<u16>, retrigger: Vec<u16>) {
        self.session.set_characters(trigger, retrigger);
    }

    #[wasm_bindgen(setter, js_name = triggerOnType)]
    pub fn set_trigger_on_type(&mut self, on: bool) {
        self.session.trigger_on_type = on;
    }

    #[wasm_bindgen(getter, js_name = isTriggered)]
    pub fn is_triggered(&self) -> bool {
        self.session.is_triggered()
    }

    #[wasm_bindgen(getter)]
    pub fn active(&self) -> bool {
        self.session.state == core::State::Active
    }

    #[wasm_bindgen(getter)]
    pub fn visible(&self) -> bool {
        self.session.visible
    }

    /// Faded in.
    #[wasm_bindgen(getter, js_name = showClass)]
    pub fn show_class(&self) -> bool {
        self.session.show_class
    }

    #[wasm_bindgen(js_name = fadeIn)]
    pub fn fade_in(&mut self) {
        self.session.show_class = true;
    }

    pub fn trigger(&mut self, kind: u32) -> u32 {
        self.session.trigger(i64::from(kind))
    }

    /// `{context, retrigger, earlier: "active"|"previous"|null}`, or
    /// nothing when nothing is queued.
    pub fn request(&mut self) -> Option<JsValue> {
        self.session.request().map(|request| {
            let earlier = match request.earlier {
                Earlier::None => None,
                Earlier::Active => Some("active"),
                Earlier::Previous => Some("previous"),
            };
            json_to_js(&json!({
                "context": request.context,
                "retrigger": request.retrigger,
                "earlier": earlier,
            }))
        })
    }

    #[wasm_bindgen(js_name = isCurrent)]
    pub fn is_current(&self, request: u32) -> bool {
        self.session.is_current(request)
    }

    pub fn failed(&mut self, request: u32) {
        self.session.failed(request);
    }

    pub fn activate(&mut self) {
        self.session.activate();
    }

    pub fn cancel(&mut self) {
        self.session.cancel();
    }

    /// `show`, `redraw`, `hide` or nothing.
    pub fn changed(&mut self, has_hints: bool) -> Option<String> {
        match self.session.changed(has_hints) {
            Change::Nothing => None,
            Change::Show => Some("show".to_string()),
            Change::Redraw => Some("redraw".to_string()),
            Change::Hide => Some("hide".to_string()),
        }
    }

    pub fn announces(&mut self, label: &str) -> bool {
        self.session.announces(label)
    }

    pub fn typed(&self, last: u16) -> bool {
        self.session.typed(last)
    }

}

impl Default for ParameterHintsSession {
    fn default() -> Self {
        ParameterHintsSession::new()
    }
}

fn number(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0) as i64
}

fn list(value: &JsValue) -> Vec<Value> {
    js_to_json(value).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// The lengths the hints before the cursor keep while typing, as
/// `[item, length]`. `shown` holds `{item, startColumn, whitespace,
/// length}` of the line's hints, `items` the new `{line, endColumn}`.
#[wasm_bindgen(js_name = inlayKeptLengths)]
pub fn kept_lengths(line: u32, column: u32, shown: JsValue, items: JsValue) -> JsValue {
    let shown: Vec<Shown> = list(&shown)
        .iter()
        .map(|part| Shown {
            item: number(part, "item") as usize,
            start_column: number(part, "startColumn"),
            whitespace: part.get("whitespace").and_then(Value::as_bool).unwrap_or(false),
            length: number(part, "length"),
        })
        .collect();
    let items: Vec<(i64, i64)> = list(&items)
        .iter()
        .map(|item| (number(item, "line"), number(item, "endColumn")))
        .collect();
    let kept = core::kept_lengths(i64::from(line), i64::from(column), &shown, &items);
    json_to_js(&json!(kept))
}

#[wasm_bindgen(js_name = inlayHintsVisible)]
pub fn visible(enabled: &str, alt: bool, ctrl: bool, shift: bool, meta: bool) -> bool {
    core::visible_mode(enabled, alt, ctrl, shift, meta)
}

/// `location`, `command`, `edits` or nothing.
#[wasm_bindgen(js_name = inlayHintsGesture)]
pub fn gesture(detail: u32, link: bool, has_location: bool, has_command: bool) -> Option<String> {
    match core::gesture(detail, link, has_location, has_command) {
        Gesture::Nothing => None,
        Gesture::Location => Some("location".to_string()),
        Gesture::Command => Some("command".to_string()),
        Gesture::Edits => Some("edits".to_string()),
    }
}

/// The part menu's `[label, command, kind, peek]` rows.
#[wasm_bindgen(js_name = inlayHintsMenu)]
pub fn menu() -> JsValue {
    json_to_js(&json!(core::MENU))
}
