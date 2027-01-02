//! The wasm face of `ferroedit_core::code_action_session`: one editor's
//! code action controller and menu. The shell keeps the providers and
//! their actions, runs the timers and draws through the view.

use ferroedit_core::code_action::{ActionMeta, MenuAction};
use ferroedit_core::code_action_session::{self as core, Bar, BulbInput, Invoked, Key};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{js_to_json, json_to_js};

fn parsed(value: &JsValue) -> Value {
    js_to_json(value).unwrap_or(Value::Null)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn number(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0) as i64
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// `{title, kind, isPreferred, isAI, diagnostics, disabled}`.
fn titled(value: &Value) -> (String, ActionMeta) {
    (text(value, "title").unwrap_or_default().to_string(), ActionMeta::from_json(value))
}

fn key_result(key: &Key) -> JsValue {
    json_to_js(&json!({
        "handled": key.handled,
        "sync": key.sync,
        "focused": key.focused,
        "accept": key.accept,
        "hide": key.hide,
        "typed": key.typed,
    }))
}

#[wasm_bindgen]
pub struct CodeActionSession {
    session: core::Session,
    mac: bool,
}

#[wasm_bindgen]
impl CodeActionSession {
    #[wasm_bindgen(constructor)]
    pub fn new(mac: bool) -> CodeActionSession {
        CodeActionSession { session: core::Session::new(), mac }
    }

    pub fn activate(&mut self) -> bool {
        self.session.activate()
    }

    #[wasm_bindgen(getter)]
    pub fn activated(&self) -> bool {
        self.session.activated
    }

    pub fn cancel(&mut self) {
        self.session.cancel();
    }

    pub fn waits(&self, trigger: i32) -> bool {
        self.session.waits(i64::from(trigger))
    }

    #[wasm_bindgen(js_name = setTrigger)]
    pub fn set_trigger(&mut self, trigger: i32) {
        self.session.set(i64::from(trigger));
    }

    /// `supportedCodeAction`: the kinds the providers name.
    #[wasm_bindgen(getter)]
    pub fn supported(&self) -> String {
        self.session.supported.clone()
    }

    #[wasm_bindgen(setter)]
    pub fn set_supported(&mut self, kinds: String) {
        self.session.supported = kinds;
    }

    pub fn supports(&self, kind: &str) -> bool {
        ferroedit_core::code_action::supported_contains(&self.session.supported, kind)
    }

    /// `{message, triggerAction, filter, autoApply}` of a command, or
    /// null when it does nothing.
    pub fn command(&self, id: &str, args: JsValue, has_provider: bool) -> JsValue {
        let args = js_to_json(&args);
        match core::command(id, args.as_ref(), &self.session.supported, has_provider) {
            Some(manual) => {
                let mut out = json!({
                    "message": manual.message,
                    "triggerAction": manual.trigger_action,
                });
                if let Some(filter) = manual.filter {
                    out["filter"] = filter;
                }
                if let Some(auto_apply) = manual.auto_apply {
                    out["autoApply"] = Value::String(auto_apply);
                }
                json_to_js(&out)
            }
            None => JsValue::NULL,
        }
    }

    /// `apply`, `disabled`, `unavailable`, `list` or `listAll` (with
    /// the disabled actions).
    #[allow(clippy::too_many_arguments)]
    pub fn invoked(
        &self,
        include_given: bool,
        auto_apply: Option<String>,
        valid: u32,
        all: u32,
        has_disabled: bool,
        has_context: bool,
    ) -> String {
        let next = core::invoked(
            include_given,
            auto_apply.as_deref(),
            valid as usize,
            all as usize,
            has_disabled,
            has_context,
        );
        match next {
            Invoked::Apply => "apply",
            Invoked::Disabled => "disabled",
            Invoked::Unavailable => "unavailable",
            Invoked::List { include_disabled: false } => "list",
            Invoked::List { include_disabled: true } => "listAll",
        }
        .to_string()
    }

    /// Places the bulb and returns `hidden`, `gutter` or `content`.
    #[wasm_bindgen(js_name = updateBulb)]
    pub fn update_bulb(&mut self, input: JsValue) -> String {
        let input = parsed(&input);
        let glyphs: Vec<String> = input
            .get("glyphs")
            .map(|glyphs| list(glyphs).iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        self.session
            .update_bulb(&BulbInput {
                has_text_focus: flag(&input, "hasTextFocus"),
                enabled: text(&input, "enabled").unwrap_or("onCode"),
                valid_count: number(&input, "validCount") as usize,
                has_auto_fix: flag(&input, "hasAutoFix"),
                has_ai_fix: flag(&input, "hasAIFix"),
                all_ai_fixes: flag(&input, "allAIFixes"),
                first_title: text(&input, "firstTitle").unwrap_or_default(),
                line: number(&input, "lineNumber"),
                column: number(&input, "column"),
                position_line: number(&input, "positionLine"),
                line_count: number(&input, "lineCount"),
                tab_size: number(&input, "tabSize"),
                space_width: input.get("spaceWidth").and_then(Value::as_f64).unwrap_or(0.0),
                previous_line: text(&input, "previousLine"),
                current_line: text(&input, "currentLine").unwrap_or_default(),
                next_line: text(&input, "nextLine"),
                previous_folded: flag(&input, "previousFolded"),
                next_folded: flag(&input, "nextFolded"),
                glyphs: &glyphs,
                mac: self.mac,
            })
            .to_string()
    }

    #[wasm_bindgen(js_name = hideBulb)]
    pub fn hide_bulb(&mut self) {
        self.session.hide_bulb();
    }

    /// Empty when no bulb was placed yet.
    #[wasm_bindgen(getter, js_name = bulbPlacement)]
    pub fn bulb_placement(&self) -> String {
        self.session.bulb_placement().to_string()
    }

    #[wasm_bindgen(getter, js_name = bulbIcon)]
    pub fn bulb_icon(&self) -> String {
        self.session.bulb.as_ref().map(|bulb| bulb.icon.clone()).unwrap_or_default()
    }

    /// `[line, column]` of a bulb in the text.
    #[wasm_bindgen(js_name = bulbAt)]
    pub fn bulb_at(&self) -> Option<Vec<u32>> {
        let bulb = self.session.bulb.as_ref().filter(|bulb| bulb.placement == "content")?;
        Some(vec![bulb.line as u32, bulb.column as u32])
    }

    #[wasm_bindgen(js_name = gutterHit)]
    pub fn gutter_hit(&self, button: i32, glyph_margin: bool, line: u32) -> bool {
        self.session.gutter_hit(button, glyph_margin, i64::from(line))
    }

    #[wasm_bindgen(js_name = menuOffset)]
    pub fn menu_offset(&self, line_height: f64) -> f64 {
        self.session.menu_offset(line_height)
    }

    #[wasm_bindgen(js_name = showsAll)]
    pub fn shows_all(&self, include_disabled: bool, valid: u32) -> bool {
        self.session.shows_all(include_disabled, valid as usize)
    }

    /// Opens the menu; false when there is nothing to list.
    #[wasm_bindgen(js_name = openMenu)]
    #[allow(clippy::too_many_arguments)]
    pub fn open_menu(
        &mut self,
        actions: JsValue,
        documentation: JsValue,
        include_disabled: bool,
        from_lightbulb: bool,
        valid: u32,
        all: u32,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        let actions: Vec<(MenuAction, bool)> = list(&parsed(&actions))
            .iter()
            .map(|entry| {
                let action = MenuAction {
                    title: text(entry, "title").unwrap_or_default().to_string(),
                    kind: text(entry, "kind").map(str::to_string),
                    disabled: text(entry, "disabled")
                        .filter(|reason| !reason.is_empty())
                        .map(str::to_string),
                    is_ai: flag(entry, "isAI"),
                    edit_count: number(entry, "editCount") as usize,
                };
                (action, flag(entry, "isPreferred"))
            })
            .collect();
        let documentation: Vec<(String, String)> = list(&parsed(&documentation))
            .iter()
            .map(|entry| {
                (
                    text(entry, "title").unwrap_or_default().to_string(),
                    text(entry, "tooltip").unwrap_or_default().to_string(),
                )
            })
            .collect();
        self.session.open_menu(
            &actions,
            &documentation,
            include_disabled,
            from_lightbulb,
            valid as usize,
            all as usize,
            (x, y, width, height),
            self.mac,
        )
    }

    #[wasm_bindgen(js_name = hideMenu)]
    pub fn hide_menu(&mut self) -> bool {
        self.session.hide_menu()
    }

    #[wasm_bindgen(getter, js_name = hasMenu)]
    pub fn has_menu(&self) -> bool {
        self.session.menu.is_some()
    }

    #[wasm_bindgen(js_name = focusedAction)]
    pub fn focused_action(&self) -> Option<u32> {
        self.session.focused_action().map(|index| index as u32)
    }

    /// `{handled, sync, focused, accept, hide, typed}`.
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: &str,
        code: &str,
        alt: bool,
        shift: bool,
        ctrl: bool,
        meta: bool,
    ) -> JsValue {
        key_result(&self.session.key(key, code, alt, shift, ctrl, meta, self.mac))
    }

    #[wasm_bindgen(js_name = clearTyped)]
    pub fn clear_typed(&mut self) {
        self.session.clear_typed();
    }

    pub fn hover(&mut self, index: i32) -> JsValue {
        key_result(&self.session.hover(i64::from(index)))
    }

    pub fn click(&mut self, index: i32) -> bool {
        self.session.click(i64::from(index))
    }

    /// A click on the action bar: the documentation command's place,
    /// -1 for the disabled switch, or nothing.
    pub fn bar(&mut self, index: u32) -> Option<i32> {
        self.session.bar(index as usize).map(|bar| match bar {
            Bar::Command(command) => command as i32,
            Bar::ToggleDisabled => -1,
        })
    }

    #[wasm_bindgen(js_name = mouseDown)]
    pub fn mouse_down(&mut self, now: f64) {
        self.session.mouse_down(now);
    }

    #[wasm_bindgen(getter, js_name = menuSerial)]
    pub fn menu_serial(&self) -> Option<u32> {
        self.session.menu_serial()
    }

    #[wasm_bindgen(js_name = blurCloses)]
    pub fn blur_closes(&self, serial: u32, now: f64) -> bool {
        self.session.blur_closes(serial, now)
    }

    pub fn wheel(&mut self, delta: f64) -> bool {
        self.session.wheel(delta)
    }

    #[wasm_bindgen(js_name = setListHeight)]
    pub fn set_list_height(&mut self, height: f64) {
        self.session.set_list_height(height);
    }

    #[wasm_bindgen(js_name = showMessage)]
    pub fn show_message(&mut self, text: String, line: u32, column: u32) {
        self.session.message = Some((text, i64::from(line), i64::from(column)));
    }

    /// True when there was a message.
    #[wasm_bindgen(js_name = closeMessage)]
    pub fn close_message(&mut self) -> bool {
        self.session.message.take().is_some()
    }

    #[wasm_bindgen(getter, js_name = hasMessage)]
    pub fn has_message(&self) -> bool {
        self.session.message.is_some()
    }

    /// `[line, column]` of the message.
    #[wasm_bindgen(js_name = messageAt)]
    pub fn message_at(&self) -> Option<Vec<u32>> {
        self.session.message.as_ref().map(|(_, line, column)| vec![*line as u32, *column as u32])
    }

    pub fn detach(&mut self) {
        self.session.detach();
    }

    #[wasm_bindgen(getter, js_name = widgetCreated)]
    pub fn widget_created(&self) -> bool {
        self.session.widget_created()
    }

    /// The widget's input, as JSON, or nothing to draw. The places are
    /// relative to the editor.
    #[allow(clippy::too_many_arguments)]
    pub fn view(
        &mut self,
        bulb_left: Option<f64>,
        bulb_top: Option<f64>,
        message_left: Option<f64>,
        message_top: Option<f64>,
        editor_width: f64,
        body_width: f64,
        body_height: f64,
        focus: bool,
    ) -> Option<String> {
        let view = self.session.view(
            bulb_left.zip(bulb_top),
            message_left.zip(message_top),
            editor_width,
            (body_width, body_height),
            focus,
            self.mac,
        );
        view.map(|view| view.to_string())
    }
}

/// Whether a collection also asks at the line's other markers.
#[wasm_bindgen(js_name = codeActionNearbyWanted)]
pub fn nearby_wanted(trigger: i32, trigger_action: &str, include: Option<String>) -> bool {
    core::nearby_wanted(i64::from(trigger), trigger_action, include.as_deref())
}

#[wasm_bindgen(js_name = codeActionHasQuickFix)]
pub fn has_quick_fix(valid: JsValue) -> bool {
    let valid: Vec<ActionMeta> = list(&parsed(&valid)).iter().map(ActionMeta::from_json).collect();
    core::has_quick_fix(&valid)
}

/// The merged quick fixes as `[set, index]` pairs: `found` is set 0 and
/// `markers[n]`, `{endColumn, actions}`, is set `n + 1`.
#[wasm_bindgen(js_name = codeActionNearbyMerge)]
pub fn nearby_merge(column: u32, found: JsValue, markers: JsValue) -> JsValue {
    let found: Vec<(String, ActionMeta)> = list(&parsed(&found)).iter().map(titled).collect();
    let markers: Vec<(i64, Vec<(String, ActionMeta)>)> = list(&parsed(&markers))
        .iter()
        .map(|marker| {
            let actions = marker.get("actions").map_or(&[][..], list);
            (number(marker, "endColumn"), actions.iter().map(titled).collect())
        })
        .collect();
    let order = core::nearby_merge(i64::from(column), &found, &markers);
    json_to_js(&json!(order))
}
