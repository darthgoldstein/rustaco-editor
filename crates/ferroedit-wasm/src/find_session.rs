//! The wasm face of `ferroedit_core::find_session`: one editor's find
//! keys, histories, hints and announcements. The shell runs the actions
//! and draws through the view.

use std::cell::RefCell;

use ferroedit_core::find_session::{self as core, Act, FindUi, Found, Press};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{js_to_json, json_to_js};

// The histories are kept for the workspace, which all editors share.
thread_local! {
    static SEARCHED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static REPLACED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn entries<R>(replace: bool, with: impl FnOnce(&mut Vec<String>) -> R) -> R {
    let history = if replace { &REPLACED } else { &SEARCHED };
    history.with(|history| with(&mut history.borrow_mut()))
}

/// The parts of the core's find state these read.
struct State(Value);

impl State {
    fn new(value: &JsValue) -> State {
        State(js_to_json(value).unwrap_or(Value::Null))
    }

    fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn number(&self, key: &str) -> usize {
        self.0.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
    }

    fn found(&self, read_only: bool) -> Found<'_> {
        Found {
            revealed: self.flag("isRevealed"),
            search: self.text("searchString"),
            replace: self.text("replaceString"),
            matches: self.number("matchesCount"),
            back: self.flag("canNavigateBack"),
            forward: self.flag("canNavigateForward"),
            replace_revealed: self.flag("isReplaceRevealed"),
            read_only,
        }
    }

    fn current(&self) -> Option<[i64; 4]> {
        let current = self.0.get("currentMatch")?.as_array()?;
        let at = |i: usize| current.get(i).and_then(Value::as_i64).unwrap_or(0);
        Some([at(0), at(1), at(2), at(3)])
    }
}

/// The widget's button and toggle labels, with their keys.
fn labels(mac: bool) -> Value {
    let alt = if mac { "⌘⌥" } else { "Alt+" };
    let previous = if mac { "⇧" } else { "Shift+" };
    let replace_all = if mac { "⌘Enter" } else { "Ctrl+Alt+Enter" };
    json!({
        "matchCase": format!("Match Case ({alt}C)"),
        "wholeWord": format!("Match Whole Word ({alt}W)"),
        "isRegex": format!("Use Regular Expression ({alt}R)"),
        "preserveCase": format!("Preserve Case ({alt}P)"),
        "searchScope": format!("Find in Selection ({alt}L)"),
        "previous": format!("Previous Match ({previous}Enter)"),
        "next": "Next Match (Enter)",
        "close": "Close (Escape)",
        "replace": "Replace (Enter)",
        "replaceAll": format!("Replace All ({replace_all})"),
        "toggleReplace": "Toggle Replace",
    })
}

#[wasm_bindgen]
pub struct FindSession {
    ui: FindUi,
    mac: bool,
}

#[wasm_bindgen]
impl FindSession {
    #[wasm_bindgen(constructor)]
    pub fn new(mac: bool) -> FindSession {
        FindSession { ui: FindUi::default(), mac }
    }

    /// An input, `find` or `replace`, got or lost the focus.
    pub fn focus(&mut self, replace: bool, focused: bool) {
        let has = entries(replace, |entries| !entries.is_empty());
        self.ui.focus(replace, focused, has);
    }

    #[wasm_bindgen(js_name = dropFindHint)]
    pub fn drop_find_hint(&mut self) {
        self.ui.drop_find_hint();
    }

    #[wasm_bindgen(js_name = leaveSearchUnshown)]
    pub fn leave_search_unshown(&mut self) {
        self.ui.leave_search_unshown();
    }

    /// What the widget shows beside the state: `{displaySearchString,
    /// findPlaceholder, replacePlaceholder, labels}`. `typing` is false
    /// while the quick input covers the widget.
    pub fn show(&mut self, search: &str, replace: &str, typing: bool) -> JsValue {
        let has = |replace| entries(replace, |entries| !entries.is_empty());
        let shown = self.ui.show(search, replace, typing, has(false), has(true));
        let hint = |hinted: bool| if hinted { " (⇅ for history)" } else { "" };
        json_to_js(&json!({
            "displaySearchString": if shown.hides_search { "" } else { search },
            "findPlaceholder": format!("Find{}", hint(shown.find_hint)),
            "replacePlaceholder": format!("Replace{}", hint(shown.replace_hint)),
            "labels": labels(self.mac),
        }))
    }

    /// `{text, line}` to read out for this state, once.
    pub fn announce(&mut self, state: JsValue) -> Option<JsValue> {
        let state = State::new(&state);
        let (position, current) = (state.number("matchesPosition"), state.current());
        self.ui
            .announce(state.found(false), position, current)
            .map(|said| json_to_js(&json!({ "text": said.text, "line": said.line })))
    }

    pub fn changed(&mut self, search: &str, replace: &str) -> bool {
        self.ui.changed(search, replace)
    }

    /// Puts the strings in the histories the options keep.
    pub fn record(&mut self, search: &str, replace: &str, keep_search: bool, keep_replace: bool) {
        if keep_search {
            entries(false, |entries| self.ui.history.add(entries, search));
        }
        if keep_replace {
            entries(true, |entries| self.ui.replace_history.add(entries, replace));
        }
    }

    /// The history entry before or after `value`; nothing when there is
    /// none earlier.
    #[wasm_bindgen(js_name = historyShow)]
    pub fn history_show(&mut self, replace: bool, value: &str, back: bool) -> Option<String> {
        let history =
            if replace { &mut self.ui.replace_history } else { &mut self.ui.history };
        entries(replace, |entries| history.show(entries, value, back))
    }

    /// What a key of the widget does, as `{act, ...}`, or nothing.
    #[wasm_bindgen(js_name = widgetKey)]
    #[allow(clippy::too_many_arguments)]
    pub fn widget_key(
        &self,
        key: &str,
        code: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        target: &str,
        start: Option<u32>,
        end: Option<u32>,
        state: JsValue,
        read_only: bool,
        pending: bool,
    ) -> Option<JsValue> {
        let press = Press { key, code, ctrl, meta, alt, shift };
        let selection = (start.map(|at| at as usize), end.map(|at| at as usize));
        let state = State::new(&state);
        let found = state.found(read_only);
        let act = core::widget_key(press, target, selection, found, pending, self.mac)?;
        Some(json_to_js(&match act {
            Act::Run(id) => json!({ "act": "run", "id": id }),
            Act::History { replace, back } => {
                json!({ "act": "history", "replace": replace, "back": back })
            }
            Act::Input { replace, select } => {
                json!({ "act": "input", "replace": replace, "select": select })
            }
            Act::Element(name) => json!({ "act": "element", "name": name }),
            Act::Editor => json!({ "act": "editor" }),
            Act::Break { replace, value } => {
                json!({ "act": "break", "replace": replace, "value": value })
            }
            Act::Pending => json!({ "act": "pending" }),
            Act::AddSelection => json!({ "act": "addSelection" }),
        }))
    }
}

/// How tall the widget is for these inputs.
#[wasm_bindgen(js_name = findRevealScrolls)]
pub fn reveal_scrolls(start_top: f64, start_left: f64, end_left: f64, widget_left: f64, multiline: bool) -> bool {
    core::reveal_scrolls(start_top, start_left, end_left, widget_left, multiline)
}

#[wasm_bindgen(js_name = findWidgetHeight)]
pub fn widget_height(search: &str, replace: &str, replacing: bool) -> f64 {
    core::widget_height(search, replace, replacing)
}
