//! The wasm face of `ferroedit_core::goto_session`: one open references
//! peek and the go-to keys. The shell keeps the providers, the zone
//! widget and the preview editor.

use ferroedit_core::goto;
use ferroedit_core::goto_session::{
    Act, Frame, Open, Peek, Preview, Reference,
};
use js_sys::{Function, Reflect};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{js_to_json, json_to_js};

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn list(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap_or(0) as usize
}

fn how(name: &str) -> Open {
    match name {
        "side" => Open::Side,
        "show" => Open::Show,
        _ => Open::Open,
    }
}

/// `{do, reference}`.
fn act(act: Act) -> JsValue {
    let (name, reference) = match act {
        Act::Nothing => ("nothing", None),
        Act::Show(r) => ("show", Some(r)),
        Act::Keep(r) => ("keep", Some(r)),
        Act::Jump(r) => ("jump", Some(r)),
        Act::Side(r) => ("side", Some(r)),
        Act::Next => ("next", None),
        Act::Previous => ("previous", None),
        Act::Close => ("close", None),
    };
    json_to_js(&json!({ "do": name, "reference": reference }))
}

#[wasm_bindgen]
pub struct PeekSession {
    peek: Peek,
}

#[wasm_bindgen]
impl PeekSession {
    /// `model` is `{references: [{uri, path, authority, fsPath, range,
    /// group}], groups: [[index]], first, title}`.
    #[wasm_bindgen(constructor)]
    pub fn new(
        model: JsValue,
        line: u32,
        column: u32,
        peek_mode: bool,
        current_uri: &str,
        tree_focused: bool,
    ) -> PeekSession {
        let model = js_to_json(&model).unwrap_or(Value::Null);
        let references = list(model.get("references"))
            .iter()
            .map(|r| Reference {
                uri: text(r, "uri"),
                path: text(r, "path"),
                authority: text(r, "authority"),
                fs_path: text(r, "fsPath"),
                range: goto::range4(r.get("range").unwrap_or(&Value::Null)),
                group: r.get("group").map_or(0, index),
            })
            .collect();
        let groups = list(model.get("groups"))
            .iter()
            .map(|g| list(Some(g)).iter().map(index).collect())
            .collect();
        PeekSession {
            peek: Peek::new(
                references,
                groups,
                model.get("first").and_then(Value::as_u64).map(|first| first as usize),
                text(&model, "title"),
                (i64::from(line), i64::from(column)),
                peek_mode,
                current_uri,
                tree_focused,
            ),
        }
    }

    #[wasm_bindgen(getter, js_name = anchorLine)]
    pub fn anchor_line(&self) -> u32 {
        self.peek.anchor.0 as u32
    }

    #[wasm_bindgen(getter, js_name = anchorColumn)]
    pub fn anchor_column(&self) -> u32 {
        self.peek.anchor.1 as u32
    }

    #[wasm_bindgen(js_name = setAnchor)]
    pub fn set_anchor(&mut self, line: u32, column: u32) {
        self.peek.anchor = (i64::from(line), i64::from(column));
    }

    #[wasm_bindgen(getter)]
    pub fn selected(&self) -> u32 {
        self.peek.selected as u32
    }

    #[wasm_bindgen(getter, js_name = treeFocused)]
    pub fn tree_focused(&self) -> bool {
        self.peek.tree_focused
    }

    pub fn show(&mut self, reference: u32) {
        self.peek.show(reference as usize);
    }

    pub fn open(&self, reference: u32, kind: &str) -> JsValue {
        act(self.peek.open(reference as usize, how(kind)))
    }

    #[wasm_bindgen(js_name = openFocused)]
    pub fn open_focused(&mut self, kind: &str) -> JsValue {
        act(self.peek.open_focused(how(kind)))
    }

    pub fn click(&mut self, row: u32, detail: u32, modifier: bool) -> JsValue {
        act(self.peek.click(row as usize, detail, modifier))
    }

    /// Nothing when the tree does not take the key.
    pub fn key(&mut self, key: &str, modifier: bool, shift: bool, stable: bool) -> Option<JsValue> {
        self.peek.key(key, modifier, shift, stable).map(act)
    }

    pub fn next(&self, forward: bool) -> Option<u32> {
        self.peek.next(forward).map(|reference| reference as u32)
    }

    #[wasm_bindgen(js_name = moveTo)]
    pub fn move_to(&mut self, reference: u32) {
        self.peek.move_to(reference as usize);
    }

    #[wasm_bindgen(js_name = toggleFocus)]
    pub fn toggle_focus(&mut self) -> bool {
        self.peek.toggle_focus()
    }

    /// The widget's input as JSON. `frame` is `{lineHeight,
    /// editorWidth, anchorBottom, ratio, defaultLines, zone: [height,
    /// containerTop, decoratingHeight, containerHeight], zoneTop,
    /// fontFamily, fontSize}`; `preview(reference)` answers `{value,
    /// before, highlight, after}` or null.
    pub fn view(&self, frame: JsValue, preview: &Function) -> String {
        let frame = js_to_json(&frame).unwrap_or(Value::Null);
        let number = |key: &str| frame.get(key).and_then(Value::as_f64);
        let frame = Frame {
            line_height: number("lineHeight").unwrap_or(0.0),
            editor_width: number("editorWidth").unwrap_or(0.0),
            anchor_bottom: number("anchorBottom"),
            ratio: number("ratio").unwrap_or(0.0),
            default_lines: number("defaultLines").unwrap_or(0.0),
            zone: frame.get("zone").and_then(Value::as_array).map(|zone| {
                let at = |i: usize| zone.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                (at(0), at(1), at(2), at(3))
            }),
            zone_top: number("zoneTop"),
            font_family: frame.get("fontFamily").and_then(Value::as_str).map(str::to_string),
            font_size: number("fontSize").unwrap_or(0.0),
        };
        let line = |reference: usize| {
            let value = preview.call1(&JsValue::NULL, &JsValue::from_f64(reference as f64)).ok()?;
            if !value.is_object() {
                return None;
            }
            let part = |key: &str| {
                Reflect::get(&value, &JsValue::from_str(key))
                    .ok()
                    .and_then(|part| part.as_string())
                    .unwrap_or_default()
            };
            Some(Preview {
                value: part("value"),
                before: part("before"),
                highlight: part("highlight"),
                after: part("after"),
            })
        };
        self.peek.view(&frame, &line).to_string()
    }
}

