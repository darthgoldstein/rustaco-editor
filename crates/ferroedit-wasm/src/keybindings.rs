//! The keybinding service for JavaScript, which runs the commands and reads the context keys.

use ferroedit_core::keybindings as kb;
use js_sys::Function;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{hn_json, json_to_js};

#[wasm_bindgen(js_name = Keybindings)]
pub struct Keybindings(kb::Service);

#[wasm_bindgen(js_class = Keybindings)]
impl Keybindings {
    #[wasm_bindgen(constructor)]
    pub fn new(mac: bool, linux: bool) -> Keybindings {
        let os = match (mac, linux) {
            (true, _) => kb::Os::Mac,
            (_, true) => kb::Os::Linux,
            _ => kb::Os::Windows,
        };
        Keybindings(kb::Service::new(os))
    }

    /// Adds a page's rule; returns its id.
    pub fn add(&mut self, keybinding: f64, command: &str, when: Option<String>) -> u32 {
        // A `KeyMod.chord` fills all 32 bits, which reads as negative once JavaScript has
        // done arithmetic on it.
        self.0.add(keybinding as i64 as u32, command, when.as_deref())
    }

    #[wasm_bindgen(js_name = clearAdded)]
    pub fn clear_added(&mut self) {
        self.0.clear_added();
    }

    #[wasm_bindgen(getter, js_name = chordPending)]
    pub fn chord_pending(&self) -> bool {
        self.0.chord_pending()
    }

    pub fn expire(&mut self, now: f64, focused: bool) {
        self.0.expire(now, focused);
    }

    /// What a key press does: `null` when keybindings do not read it. `code` is Monaco's key
    /// code, `modifiers` the chord bits above it, and `get` gives a context key's value.
    pub fn dispatch(&mut self, code: u8, modifiers: u16, now: f64, get: &Function) -> JsValue {
        let Some(chord) = kb::pressed(code, modifiers) else { return JsValue::NULL };
        let value = |key: &str| match get.call1(&JsValue::NULL, &JsValue::from_str(key)) {
            Ok(value) => hn_json(&value),
            Err(_) => Value::Null,
        };
        let found = match self.0.dispatch(chord, now, &value) {
            kb::Outcome::Ignored => return JsValue::NULL,
            kb::Outcome::Unbound { removed } => json!({ "kind": "none", "removed": removed }),
            kb::Outcome::MoreChords => json!({ "kind": "wait" }),
            kb::Outcome::NotACommand => json!({ "kind": "spent" }),
            kb::Outcome::Run { command, args, id, default, paired } => json!({
                "kind": "run",
                "command": command,
                "args": args,
                "id": id,
                "default": default,
                "paired": paired,
            }),
        };
        json_to_js(&found)
    }
}
