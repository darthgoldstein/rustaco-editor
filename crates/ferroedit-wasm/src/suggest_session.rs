//! The suggest session of one editor as the shell drives it: the state and rules are
//! `ferroedit_core::suggest_session`, and the widget is drawn from them here. The shell calls
//! the providers, keeps their completion objects in the order `setItems` answers, runs the
//! timers and applies the edits.

use std::cell::RefCell;

use ferroedit_core::suggest_session as core;
use js_sys::{Array, Function, Object, Reflect, Uint32Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use super::suggest_widget::{SuggestDetailsSync, SuggestItemSync, SuggestStatusSync, SuggestSync};
use super::FerroeditView;

thread_local! {
    // `suggestMemory` and the widget's stored state are the page's, not one editor's.
    static MEMORY: RefCell<core::Memory> = RefCell::new(core::Memory::default());
    static STORAGE: RefCell<core::Storage> = RefCell::new(core::Storage::default());
}

const KIND_ICONS: [&str; 29] = [
    "method", "function", "constructor", "field", "variable", "class", "struct", "interface",
    "module", "property", "event", "operator", "unit", "value", "constant", "enum", "enum-member",
    "keyword", "text", "color", "file", "reference", "custom-color", "folder", "type-parameter",
    "account", "issues", "tools", "snippet",
];
const KIND_LABELS: [&str; 29] = [
    "Method", "Function", "Constructor", "Field", "Variable", "Class", "Struct", "Interface",
    "Module", "Property", "Event", "Operator", "Unit", "Value", "Constant", "Enum", "Enum Member",
    "Keyword", "Text", "Color", "File", "Reference", "Custom Color", "Folder", "Type Parameter",
    "User", "Issue", "Tool", "Snippet",
];

/// The kinds of `createSuggestFilter`, by the option that shows them.
const KIND_OPTIONS: [(&str, &[u32]); 28] = [
    ("showMethods", &[0]), ("showFunctions", &[1]), ("showConstructors", &[2]), ("showFields", &[3]),
    ("showVariables", &[4]), ("showClasses", &[5]), ("showStructs", &[6]), ("showInterfaces", &[7]),
    ("showModules", &[8]), ("showProperties", &[9]), ("showEvents", &[10]), ("showOperators", &[11]),
    ("showUnits", &[12]), ("showValues", &[13]), ("showConstants", &[14]), ("showEnums", &[15]),
    ("showEnumMembers", &[16]), ("showKeywords", &[17]), ("showWords", &[18]), ("showColors", &[19, 22]),
    ("showFiles", &[20]), ("showReferences", &[21]), ("showFolders", &[23]),
    ("showTypeParameters", &[24]), ("showSnippets", &[28]), ("showUsers", &[25]), ("showIssues", &[26]),
    ("showDeprecated", &[]),
];

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

fn missing(value: &JsValue) -> bool {
    value.is_undefined() || value.is_null()
}

fn units(value: &JsValue) -> Option<Vec<u16>> {
    (!missing(value)).then(|| crate::js_text_units(value))
}

fn number(object: &JsValue, name: &str) -> f64 {
    field(object, name).as_f64().unwrap_or(0.0)
}

fn flag(object: &JsValue, name: &str) -> bool {
    field(object, name).is_truthy()
}

fn string(object: &JsValue, name: &str) -> String {
    field(object, name).as_string().unwrap_or_default()
}

fn set(object: &Object, name: &str, value: impl Into<JsValue>) {
    let _ = Reflect::set(object, &JsValue::from_str(name), &value.into());
}

fn cursor_from(value: &JsValue) -> core::Cursor {
    let word_at = field(value, "wordAt");
    core::Cursor {
        line: number(value, "line") as u32,
        column: number(value, "column") as usize,
        leading: units(&field(value, "leading")).unwrap_or_default(),
        word_start: number(value, "wordStart") as usize,
        word: units(&field(value, "word")).unwrap_or_default(),
        word_at: (!missing(&word_at)).then(|| {
            (
                number(&word_at, "startColumn") as usize,
                number(&word_at, "endColumn") as usize,
                units(&field(&word_at, "word")).unwrap_or_default(),
            )
        }),
    }
}

fn range_from(value: &JsValue) -> core::ItemRange {
    core::ItemRange {
        start_line: number(value, "startLineNumber") as u32,
        start_column: number(value, "startColumn") as usize,
        end_line: number(value, "endLineNumber") as u32,
        end_column: number(value, "endColumn") as usize,
    }
}

/// What the session reads of a `CompletionItem`.
fn read_completion(item: &mut core::Item, completion: &JsValue) {
    let label = field(completion, "label");
    item.string_label = label.is_string();
    item.has_label = label.is_truthy();
    if item.string_label {
        item.label = units(&label).unwrap_or_default();
    } else if !missing(&label) {
        item.label = units(&field(&label, "label")).unwrap_or_default();
        item.signature = units(&field(&label, "detail")).unwrap_or_default();
        item.description = units(&field(&label, "description")).unwrap_or_default();
    }
    item.filter_text = units(&field(completion, "filterText"));
    item.sort_text = units(&field(completion, "sortText"));
    item.kind = field(completion, "kind").as_f64().map(|k| k as i32);
    item.detail = units(&field(completion, "detail"));
    let documentation = field(completion, "documentation");
    item.documentation_is_markdown = documentation.is_object();
    item.documentation = if documentation.is_object() {
        Some(units(&field(&documentation, "value")).unwrap_or_default())
    } else {
        units(&documentation)
    };
    let tags = field(completion, "tags");
    item.deprecated = tags.dyn_ref::<Array>().is_some_and(|t| t.iter().any(|v| v.as_f64() == Some(1.0)));
    item.preselect = flag(completion, "preselect");
    item.insert_text = units(&field(completion, "insertText")).unwrap_or_default();
    item.insert_text_rules = number(completion, "insertTextRules") as u32;
    item.commit_characters = field(completion, "commitCharacters")
        .dyn_ref::<Array>()
        .map(|characters| {
            characters.iter().filter_map(|c| units(&c).and_then(|u| u.first().copied())).collect()
        })
        .unwrap_or_default();
    item.has_additional_edits = field(completion, "additionalTextEdits")
        .dyn_ref::<Array>()
        .is_some_and(|edits| edits.length() > 0);
    let range = field(completion, "range");
    if !missing(&range) {
        let part = |name: &str| {
            let part = field(&range, name);
            range_from(if missing(&part) { &range } else { &part })
        };
        item.insert = Some(part("insert"));
        item.replace = Some(part("replace"));
    }
}

/// A color written in the label, the detail or the documentation of a color item.
fn color_in(text: &[u16]) -> Option<String> {
    let text = String::from_utf16_lossy(text);
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for start in 0..bytes.len() {
        if bytes[start] == b'#' {
            let run = bytes[start + 1..].iter().take_while(|&&b| word(b)).count();
            if (3..=8).contains(&run) && bytes[start + 1..start + 1 + run].iter().all(u8::is_ascii_hexdigit) {
                return Some(text[start..start + 1 + run].to_string());
            }
        }
        for name in ["rgb(", "rgba(", "hsl(", "hsla("] {
            if bytes[start..].starts_with(name.as_bytes()) {
                if let Some(close) = bytes[start + name.len()..].iter().position(|&b| b == b')') {
                    return Some(text[start..start + name.len() + close + 1].to_string());
                }
            }
        }
    }
    None
}

fn lossy(text: &Option<Vec<u16>>) -> String {
    text.as_deref().map_or_else(String::new, String::from_utf16_lossy)
}

fn item_sync(item: &core::Item, explain: bool, aria_details: bool) -> SuggestItemSync {
    let label = String::from_utf16_lossy(&item.label);
    let signature = String::from_utf16_lossy(&item.signature);
    let description = String::from_utf16_lossy(&item.description);
    let details_label = if item.string_label {
        lossy(&item.detail).replace("\r\n", "").replace(['\r', '\n'], "")
    } else {
        description.clone()
    };
    let kind = item.kind.and_then(|k| usize::try_from(k).ok()).filter(|&k| k < KIND_LABELS.len());
    let kind_label = kind.map_or("", |k| KIND_LABELS[k]);
    let mut aria_label = if !item.string_label && (!signature.is_empty() || !description.is_empty()) {
        let mut parts = vec![if signature.is_empty() { label.clone() } else { format!("{label} {signature}") }];
        if !description.is_empty() {
            parts.push(description.clone());
        }
        parts.push(kind_label.to_string());
        parts.join(", ")
    } else {
        format!("{label}, {kind_label}")
    };
    if item.resolved && aria_details {
        aria_label = format!("{aria_label}, docs: {}{}", lossy(&item.detail), lossy(&item.documentation));
    }
    let color = matches!(item.kind, Some(19 | 22))
        .then(|| {
            color_in(&item.label)
                .or_else(|| item.detail.as_deref().and_then(color_in))
                .or_else(|| item.documentation.as_deref().and_then(color_in))
        })
        .flatten();
    SuggestItemSync {
        label,
        icon_class: match kind {
            Some(k @ 25..=27) => format!("codicon-{}", KIND_ICONS[k]),
            Some(k) => format!("codicon-symbol-{}", KIND_ICONS[k]),
            None => "codicon-symbol-property".to_string(),
        },
        deprecated: item.deprecated,
        string_label: item.string_label,
        signature: if item.string_label { String::new() } else { signature },
        details_label,
        can_expand: item.can_expand(explain),
        highlights: if item.deprecated { Vec::new() } else { item.matches.clone() },
        aria_label,
        color,
    }
}

fn status(title: String, aria_label: String, action: &str) -> SuggestStatusSync {
    SuggestStatusSync { title, aria_label, action: action.to_string() }
}

/// The accept actions of the status bar for the focused item.
fn status_left(session: &core::Session) -> Vec<SuggestStatusSync> {
    let Some(item) = session.focused_item() else {
        return vec![status("Select (DownArrow)".into(), "Select (DownArrow)".into(), "select")];
    };
    let replace = session.options.replace_mode;
    let primary = if replace { "Replace" } else { "Insert" };
    let enter_off = session.options.accept_on_enter == "off";
    let mut actions = vec![status(
        if enter_off { format!("{primary} (Tab)") } else { format!("{primary} (⏎)") },
        if enter_off { format!("{primary} (Tab)") } else { format!("{primary} (Enter)") },
        "accept",
    )];
    if item.insert_end_column != item.replace_end_column {
        let other = if replace { "Insert" } else { "Replace" };
        actions.push(status(format!("{other} (Shift+⏎)"), format!("{other} (Shift+Enter)"), "acceptAlternative"));
    }
    actions
}

/// "Show More" or "Show Less", when the item may have details.
fn status_right(session: &core::Session, mac: bool) -> Vec<SuggestStatusSync> {
    let Some(item) = session.focused_item() else { return Vec::new() };
    // A provider that resolves, documentation, or a detail that is not the label (an object
    // label never equals the detail).
    let documented =
        item.documentation_is_markdown || item.documentation.as_ref().is_some_and(|d| !d.is_empty());
    if !(item.has_resolve || documented || !item.string_label || item.detail.as_ref() != Some(&item.label)) {
        return Vec::new();
    }
    let (key, name) = if mac { ("⌘", "Command") } else { ("Ctrl+", "Ctrl") };
    let what = if session.details_ctx_visible { "Show Less" } else { "Show More" };
    vec![status(format!("{what} ({key}Space)"), format!("{what} ({name}+Space)"), "toggleDetails")]
}

/// The details pane of the focused item; `html` renders its markdown by item id.
fn details_sync(
    session: &core::Session,
    widget: core::Placement,
    geometry: &JsValue,
    html: &Function,
) -> Option<SuggestDetailsSync> {
    let item = session.focused_item()?;
    if !session.details_visible || !item.can_expand(session.explain) {
        return None;
    }
    let mut detail = lossy(&item.detail);
    let mut documentation = lossy(&item.documentation);
    if session.explain {
        let commit: Vec<String> =
            item.commit_characters.iter().map(|&c| String::from_utf16_lossy(&[c])).collect();
        documentation = format!(
            "score: {}\nword: {}\nsortText: {}\ncommitCharacters: {}",
            item.score,
            String::from_utf16_lossy(&item.word),
            lossy(&item.sort_text),
            commit.join(" ")
        );
        detail = "Provider: completion".to_string();
    }
    let root = (number(geometry, "rootLeft"), number(geometry, "rootTop"));
    let body = (number(geometry, "bodyWidth"), number(geometry, "bodyHeight"));
    let place = core::place_details(session, &detail, &documentation, widget, root, body);
    let documentation_html = if !session.explain && item.documentation_is_markdown {
        let id = session.focused_id().unwrap_or(0);
        html.call1(&JsValue::NULL, &JsValue::from_f64(id as f64))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    Some(SuggestDetailsSync {
        detail,
        documentation,
        documentation_is_markdown: item.documentation_is_markdown,
        documentation_html,
        loading: session.details_loading,
        left: place.left,
        top: place.top,
        width: place.width,
        height: place.height,
    })
}

#[wasm_bindgen]
pub struct SuggestSession {
    inner: core::Session,
}

fn id_value(id: Option<usize>) -> i32 {
    id.map_or(-1, |id| id as i32)
}

fn filtered_object(outcome: core::Filtered) -> Object {
    let out = Object::new();
    let (result, focused, timer) = match outcome {
        core::Filtered::Cancelled => ("cancelled", None, false),
        core::Filtered::Empty { visible_timer } => ("empty", None, visible_timer),
        core::Filtered::Shown { focused, visible_timer } => ("shown", focused, visible_timer),
    };
    set(&out, "result", result);
    set(&out, "focused", id_value(focused));
    set(&out, "visibleTimer", timer);
    out
}

#[wasm_bindgen]
impl SuggestSession {
    #[allow(clippy::new_without_default)]
    #[wasm_bindgen(constructor)]
    pub fn new() -> SuggestSession {
        SuggestSession { inner: STORAGE.with_borrow(core::Session::new) }
    }

    /// `options` is the validated `suggest` option, with the editor's own options it reads.
    #[wasm_bindgen(js_name = setOptions)]
    pub fn set_options(&mut self, options: &JsValue) {
        self.inner.options = core::SessionOptions {
            filter_graceful: flag(options, "filterGraceful"),
            match_on_word_start_only: flag(options, "matchOnWordStartOnly"),
            snippet_suggestions: string(options, "snippetSuggestions"),
            selection_mode: string(options, "selectionMode"),
            suggest_selection: string(options, "suggestSelection"),
            replace_mode: string(options, "insertMode") == "replace",
            accept_on_commit_character: flag(options, "acceptSuggestionOnCommitCharacter"),
            accept_on_enter: string(options, "acceptSuggestionOnEnter"),
            show_icons: flag(options, "showIcons"),
            show_status_bar: flag(options, "showStatusBar"),
            show_inline_details: flag(options, "showInlineDetails"),
            fit_width_to_details: flag(options, "fitWidthToDetails"),
            item_height: number(options, "itemHeight"),
        };
    }

    /// The completion kinds the `suggest.show*` options and `snippetSuggestions` hide.
    #[wasm_bindgen(js_name = hiddenKinds)]
    pub fn hidden_kinds(options: &JsValue) -> Uint32Array {
        let mut hidden: Vec<u32> = KIND_OPTIONS
            .iter()
            .filter(|(name, _)| !flag(options, name))
            .flat_map(|(_, kinds)| kinds.iter().copied())
            .collect();
        if string(options, "snippetSuggestions") == "none" {
            hidden.push(28);
        }
        Uint32Array::from(&hidden[..])
    }

    // -- State --

    /// 0 idle, 1 asked for, 2 automatic.
    #[wasm_bindgen(getter)]
    pub fn state(&self) -> u32 {
        match self.inner.state {
            core::State::Idle => 0,
            core::State::Manual => 1,
            core::State::Auto => 2,
        }
    }

    #[wasm_bindgen(getter)]
    pub fn auto(&self) -> bool {
        self.inner.auto
    }

    #[wasm_bindgen(getter, js_name = widgetState)]
    pub fn widget_state(&self) -> String {
        self.inner.widget.name().to_string()
    }

    #[wasm_bindgen(getter, js_name = listVisible)]
    pub fn list_visible(&self) -> bool {
        self.inner.list_visible()
    }

    #[wasm_bindgen(getter)]
    pub fn visible(&self) -> bool {
        self.inner.visible()
    }

    /// The id of the focused item, or -1.
    #[wasm_bindgen(getter, js_name = focusedId)]
    pub fn focused_id(&self) -> i32 {
        id_value(self.inner.focused_id())
    }

    /// The focused row of the list, or -1.
    #[wasm_bindgen(getter, js_name = focusedIndex)]
    pub fn focused_index(&self) -> i32 {
        id_value(self.inner.focused)
    }

    #[wasm_bindgen(getter, js_name = filteredCount)]
    pub fn filtered_count(&self) -> u32 {
        self.inner.filtered.len() as u32
    }

    #[wasm_bindgen(getter, js_name = detailsVisible)]
    pub fn details_visible(&self) -> bool {
        self.inner.details_visible
    }

    #[wasm_bindgen(getter, js_name = detailsFocused)]
    pub fn details_focused(&self) -> bool {
        self.inner.details_focused
    }

    /// The ids of the listed items, best first.
    #[wasm_bindgen(js_name = filteredIds)]
    pub fn filtered_ids(&self) -> Uint32Array {
        let ids: Vec<u32> = self.inner.filtered.iter().map(|&id| id as u32).collect();
        Uint32Array::from(&ids[..])
    }

    /// `[invalid, editStartColumn, insertEndColumn, replaceEndColumn]` of an item.
    #[wasm_bindgen(js_name = itemColumns)]
    pub fn item_columns(&self, id: usize) -> Uint32Array {
        let columns = self.inner.item(id).map_or([1, 1, 1, 1], |i| {
            [i.invalid as u32, i.edit_start_column as u32, i.insert_end_column as u32, i.replace_end_column as u32]
        });
        Uint32Array::from(&columns[..])
    }

    // -- Starting and ending --

    pub fn begin(
        &mut self,
        auto: bool,
        shy: bool,
        retrigger: bool,
        kind: u32,
        quick: bool,
        cursor: &JsValue,
    ) -> u32 {
        self.inner.begin(core::Trigger { auto, shy, retrigger, kind, quick }, &cursor_from(cursor))
    }

    #[wasm_bindgen(js_name = isCurrent)]
    pub fn is_current(&self, request: u32) -> bool {
        self.inner.is_current(request)
    }

    #[wasm_bindgen(js_name = loadingElapsed)]
    pub fn loading_elapsed(&mut self, request: u32) -> bool {
        self.inner.loading_elapsed(request)
    }

    pub fn cancel(&mut self, retrigger: bool) {
        self.inner.cancel(retrigger);
    }

    pub fn clear(&mut self) {
        self.inner.clear();
    }

    #[wasm_bindgen(js_name = showVisibleClass)]
    pub fn show_visible_class(&mut self) {
        self.inner.visible_class = true;
    }

    /// `entries` are `[completion, line, column, hasResolve, resolved, distance]`. Answers the
    /// order the items are to be kept in.
    #[wasm_bindgen(js_name = setItems)]
    pub fn set_items(&mut self, entries: &Array, incomplete: bool, cursor: &JsValue) -> Uint32Array {
        let items = entries
            .iter()
            .map(|entry| {
                let entry = Array::from(&entry);
                let mut item = core::Item {
                    line: entry.get(1).as_f64().unwrap_or(0.0) as u32,
                    position_column: entry.get(2).as_f64().unwrap_or(1.0) as usize,
                    has_resolve: entry.get(3).is_truthy(),
                    resolved: entry.get(4).is_truthy(),
                    distance: entry.get(5).as_f64().unwrap_or(0.0) as i64,
                    ..core::Item::default()
                };
                read_completion(&mut item, &entry.get(0));
                item
            })
            .collect();
        let order: Vec<u32> = self
            .inner
            .set_items(items, incomplete, &cursor_from(cursor))
            .into_iter()
            .map(|i| i as u32)
            .collect();
        Uint32Array::from(&order[..])
    }

    /// A resolved item brings its detail, documentation and edits.
    #[wasm_bindgen(js_name = updateItem)]
    pub fn update_item(&mut self, id: usize, completion: &JsValue) {
        if let Some(item) = self.inner.item_mut(id) {
            read_completion(item, completion);
            item.resolved = true;
        }
    }

    /// Filters every item against the line context; `reason` is "manual" or "auto".
    pub fn refilter(&mut self, auto: bool, cursor: &JsValue, language: &str) -> Object {
        let reason = if auto { core::Reason::Auto } else { core::Reason::Manual };
        let cursor = cursor_from(cursor);
        let outcome = MEMORY.with_borrow(|memory| {
            STORAGE.with_borrow(|storage| {
                self.inner.refilter(reason, None, &cursor, language, memory, storage)
            })
        });
        filtered_object(outcome)
    }

    #[wasm_bindgen(js_name = newContext)]
    pub fn new_context(&mut self, cursor: &JsValue, language: &str) -> Object {
        let cursor = cursor_from(cursor);
        let found = MEMORY.with_borrow(|memory| {
            STORAGE.with_borrow(|storage| self.inner.new_context(&cursor, language, memory, storage))
        });
        let out = Object::new();
        match found {
            core::Context::Nothing => set(&out, "kind", "nothing"),
            core::Context::Cancel => set(&out, "kind", "cancel"),
            core::Context::Retrigger { auto, kind, reuse } => {
                set(&out, "kind", "retrigger");
                set(&out, "auto", auto);
                set(&out, "triggerKind", kind);
                set(&out, "reuse", match reuse {
                    core::Reuse::None => "none",
                    core::Reuse::All => "all",
                    core::Reuse::Complete => "complete",
                });
            }
            core::Context::Changed { focused, visible_timer } => {
                set(&out, "kind", "changed");
                set(&out, "focused", id_value(focused));
                set(&out, "visibleTimer", visible_timer);
            }
        }
        out
    }

    #[wasm_bindgen(js_name = commitsOn)]
    pub fn commits_on(&self, unit: u16) -> bool {
        self.inner.commits_on(unit)
    }

    // -- Focus and navigation: each answers the id of the item that took the focus, or -1 --

    #[wasm_bindgen(js_name = focusIndex)]
    pub fn focus_index(&mut self, index: usize, reveal: bool) -> i32 {
        id_value(STORAGE.with_borrow(|storage| self.inner.focus_index(index, reveal, storage)))
    }

    /// A click on a row accepts it: it takes the focus without the list moving.
    #[wasm_bindgen(js_name = setFocusedIndex)]
    pub fn set_focused_index(&mut self, index: usize) {
        self.inner.focused = (index < self.inner.filtered.len()).then_some(index);
    }

    pub fn select(&mut self, delta: i32) -> i32 {
        id_value(STORAGE.with_borrow(|storage| self.inner.select(delta, storage)))
    }

    #[wasm_bindgen(js_name = selectPage)]
    pub fn select_page(&mut self, delta: i32) -> i32 {
        id_value(STORAGE.with_borrow(|storage| self.inner.select_page(delta, storage)))
    }

    #[wasm_bindgen(js_name = focusRemembered)]
    pub fn focus_remembered(&mut self, language: &str) -> i32 {
        let id = MEMORY.with_borrow(|memory| {
            STORAGE.with_borrow(|storage| self.inner.focus_remembered(language, memory, storage))
        });
        id_value(id)
    }

    /// Records an accepted label in the selection memory.
    pub fn memorize(&self, language: &str, label: &str) {
        MEMORY.with_borrow_mut(|memory| memory.memorize(language, label, &self.inner.word_until()));
    }

    #[wasm_bindgen(js_name = toggleDetails)]
    pub fn toggle_details(&mut self) {
        STORAGE.with_borrow_mut(|storage| self.inner.toggle_details(storage));
    }

    #[wasm_bindgen(js_name = toggleFocus)]
    pub fn toggle_focus(&mut self) -> bool {
        STORAGE.with_borrow_mut(|storage| self.inner.toggle_focus(storage))
    }

    /// Ctrl+/: scores in the details pane.
    #[wasm_bindgen(js_name = toggleExplain)]
    pub fn toggle_explain(&mut self) {
        self.inner.explain = !self.inner.explain;
    }

    #[wasm_bindgen(getter)]
    pub fn explain(&self) -> bool {
        self.inner.explain
    }

    #[wasm_bindgen(js_name = resetSize)]
    pub fn reset_size(&mut self) {
        STORAGE.with_borrow_mut(|storage| self.inner.reset_size(storage));
    }

    pub fn resize(&mut self, details: bool, width: f64, height: f64, done: bool) {
        STORAGE.with_borrow_mut(|storage| self.inner.resize(details, width, height, done, storage));
    }

    pub fn wheel(&mut self, delta: f64, lines: bool) {
        self.inner.wheel(delta, lines);
    }

    /// Whether Enter on `line` at `column` takes the focused item.
    #[wasm_bindgen(js_name = enterAccepts)]
    pub fn enter_accepts(&self, line: &js_sys::JsString, column: u32) -> bool {
        let line: Vec<u16> = line.iter().collect();
        self.inner.enter_accepts(&line, column as usize)
    }

    #[wasm_bindgen(js_name = setDetailsLoading)]
    pub fn set_details_loading(&mut self, loading: bool) {
        self.inner.details_loading = loading;
    }

    /// `makesTextEdit` of the focused item.
    #[wasm_bindgen(js_name = makesTextEdit)]
    pub fn makes_text_edit(&self, line: &JsValue, column: usize) -> bool {
        let line = units(line).unwrap_or_default();
        self.inner.focused_item().is_some_and(|item| item.makes_text_edit(&line, column))
    }

    /// Draws the widget. `geometry` holds the editor's place and size, the caret's place in it,
    /// the page's size, the line height, the font and `mac`; `html` renders the markdown
    /// documentation of an item.
    pub fn render(&self, view: &FerroeditView, geometry: &JsValue, html: &Function) {
        let session = &self.inner;
        if session.widget == core::Widget::Hidden || flag(geometry, "hidden") {
            view.sync_suggest(&SuggestSync { state: "hidden".to_string(), ..SuggestSync::default() });
            return;
        }
        let place = core::place_widget(
            session,
            (number(geometry, "caretLeft"), number(geometry, "caretTop")),
            number(geometry, "lineHeight"),
            (number(geometry, "rootWidth"), number(geometry, "rootHeight")),
        );
        let details = details_sync(session, place, geometry, html);
        let details_sashes = details.as_ref().map(|_| {
            let detail = lossy(&session.focused_item().and_then(|i| i.detail.clone()));
            let documentation =
                lossy(&session.focused_item().and_then(|i| i.documentation.clone()));
            core::place_details(
                session,
                &detail,
                &documentation,
                place,
                (number(geometry, "rootLeft"), number(geometry, "rootTop")),
                (number(geometry, "bodyWidth"), number(geometry, "bodyHeight")),
            )
            .sashes
        });
        let items = session
            .filtered
            .iter()
            .filter_map(|&id| session.item(id))
            .map(|item| item_sync(item, session.explain, session.aria_details_visible))
            .collect();
        view.sync_suggest(&SuggestSync {
            state: session.widget.name().to_string(),
            visible_class: session.visible_class,
            message: if session.widget == core::Widget::Loading { "Loading..." } else { "No suggestions." }
                .to_string(),
            items,
            focused_index: session.focused.map_or(-1, |i| i as i64),
            show_icons: session.options.show_icons,
            show_status_bar: session.options.show_status_bar,
            show_inline_details: session.options.show_inline_details,
            fit_width_to_details: session.options.fit_width_to_details,
            details_visible: session.details_visible,
            left: place.left,
            top: place.top,
            width: place.width,
            height: place.height,
            item_height: session.options.item_height,
            font_size: number(geometry, "fontSize"),
            font_family: string(geometry, "fontFamily"),
            font_weight: string(geometry, "fontWeight"),
            letter_spacing: number(geometry, "letterSpacing"),
            scroll_top: session.scroll_top,
            max_width: number(geometry, "bodyWidth"),
            status_left: status_left(session),
            status_right: status_right(session, flag(geometry, "mac")),
            details,
            sashes: [place.above, true, !place.above, false],
            details_sashes: details_sashes.unwrap_or([false, true, false, true]),
        });
    }
}

/// Whether typing at the cursor opens suggestions by itself.
#[wasm_bindgen(js_name = suggestShouldAutoTrigger)]
pub fn suggest_should_auto_trigger(cursor: &JsValue) -> bool {
    cursor_from(cursor).should_auto_trigger()
}

/// `suggestController`'s overwrite counts for accepting an item.
#[wasm_bindgen(js_name = suggestAcceptOverwrites)]
#[allow(clippy::too_many_arguments)]
pub fn suggest_accept_overwrites(
    edit_start_column: usize,
    insert_end_column: usize,
    replace_end_column: usize,
    item_column: usize,
    column: usize,
    alternative: bool,
    replace_mode: bool,
    suffix_delta: i32,
) -> Array {
    let item = core::Item {
        position_column: item_column,
        edit_start_column,
        insert_end_column,
        replace_end_column,
        ..core::Item::default()
    };
    let (before, after) = core::accept_overwrites(&item, alternative, replace_mode, column, suffix_delta as i64);
    Array::of2(&JsValue::from_f64(before as f64), &JsValue::from_f64(after as f64))
}
