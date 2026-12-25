//! The find widget DOM (`editor/contrib/find/browser/findWidget.js` and
//! `findOptionsWidget.js`, with `base/browser/ui/findinput`,
//! `inputbox` and `toggle`), in Rust via `web-sys` like the rest of the
//! view. The shell owns the state (the core's `FindState`), focus policy,
//! history and timers; this module builds Monaco's DOM structure and
//! classes, syncs it from the state the shell passes, and reports semantic
//! events (`findInput`, `findToggle`, `findButton`, `findKey`, `findFocus`)
//! through the view's event callback.

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, HtmlTextAreaElement, KeyboardEvent, MouseEvent};

use crate::view::{document, el, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = std::rc::Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct FindSync {
    pub search_string: String,
    pub display_search_string: Option<String>,
    pub replace_string: String,
    pub is_revealed: bool,
    pub is_replace_revealed: bool,
    pub is_regex: bool,
    pub whole_word: bool,
    pub match_case: bool,
    pub preserve_case: bool,
    pub search_scope: bool,
    pub matches_position: usize,
    pub matches_count: usize,
    pub can_navigate_back: bool,
    pub can_navigate_forward: bool,
    pub read_only: bool,
    pub selection_non_empty: bool,
    pub editor_width: f64,
    pub minimap_width: f64,
    pub right_offset: f64,
    pub validation_error: String,
    pub find_placeholder: String,
    pub replace_placeholder: String,
    pub labels: std::collections::HashMap<String, String>,
}

impl FindSync {
    fn label(&self, key: &str, fallback: &str) -> String {
        self.labels
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }
}

pub struct FindWidgetDom {
    pub root: HtmlElement,
    pub options_root: HtmlElement,
    toggle_replace: HtmlElement,
    find_input_wrap: HtmlElement,
    find_box: HtmlElement,
    find_input: HtmlTextAreaElement,
    find_mirror: HtmlElement,
    case_toggle: HtmlElement,
    word_toggle: HtmlElement,
    regex_toggle: HtmlElement,
    matches_count: HtmlElement,
    prev_btn: HtmlElement,
    next_btn: HtmlElement,
    scope_toggle: HtmlElement,
    close_btn: HtmlElement,
    replace_input_wrap: HtmlElement,
    replace_box: HtmlElement,
    replace_input: HtmlTextAreaElement,
    replace_mirror: HtmlElement,
    preserve_toggle: HtmlElement,
    replace_btn: HtmlElement,
    replace_all_btn: HtmlElement,
    message: HtmlElement,
    opt_case: HtmlElement,
    opt_word: HtmlElement,
    opt_regex: HtmlElement,
    pub visible: bool,
    replace_visible: bool,
    highlight: u8,
    resized_width: Option<f64>,
    max_matches_width: f64,
    tabindex_stale: bool,
    last_search: String,
}

fn button(class: &str, label: &str) -> HtmlElement {
    let node = el("div", class);
    node.set_tab_index(0);
    let _ = node.set_attribute("role", "button");
    let _ = node.set_attribute("aria-label", label);
    node
}

fn toggle(icon: &str, label: &str) -> HtmlElement {
    let node = el("div", &format!("monaco-custom-toggle codicon {icon}"));
    node.set_tab_index(0);
    let _ = node.set_attribute("role", "checkbox");
    let _ = node.set_attribute("aria-checked", "false");
    let _ = node.set_attribute("aria-label", label);
    set_style(&node, "color: inherit;");
    node
}

fn set_toggle(node: &HtmlElement, checked: bool, enabled: bool) {
    let _ = node.set_attribute("aria-checked", if checked { "true" } else { "false" });
    let _ = node.class_list().toggle_with_force("checked", checked);
    let _ = node.class_list().toggle_with_force("disabled", !enabled);
    let _ = node.set_attribute("aria-disabled", if enabled { "false" } else { "true" });
    node.set_tab_index(if enabled { 0 } else { -1 });
    if checked {
        set_style(
            node,
            "color: var(--vscode-inputOption-activeForeground);background-color: var(--vscode-inputOption-activeBackground);--monaco-custom-toggle-border-color: var(--vscode-inputOption-activeBorder);",
        );
    } else {
        set_style(node, "color: inherit;");
    }
}

fn set_button(node: &HtmlElement, enabled: bool) {
    let _ = node.class_list().toggle_with_force("disabled", !enabled);
    let _ = node.set_attribute("aria-disabled", if enabled { "false" } else { "true" });
    node.set_tab_index(if enabled { 0 } else { -1 });
}

/// One `HistoryInputBox`: scrollable element, input box, textarea, mirror,
/// scrollbars and shadows, as Monaco builds them.
fn input_box(
    label: &str,
    placeholder: &str,
    context: &str,
) -> (HtmlElement, HtmlElement, HtmlTextAreaElement, HtmlElement) {
    let wrap = el("div", "monaco-findInput");
    let scrollable = el("div", "monaco-scrollable-element");
    let _ = scrollable.set_attribute("role", "presentation");
    set_style(&scrollable, "position: relative; overflow: hidden;");
    let box_el = el("div", "monaco-inputbox idle");
    let _ = box_el.set_attribute("data-keybinding-context", context);
    set_style(
        &box_el,
        "overflow: hidden; background-color: var(--vscode-input-background); color: var(--vscode-input-foreground); border: 1px solid var(--vscode-input-border, transparent);",
    );
    let ibwrapper = el("div", "ibwrapper");
    let input: HtmlTextAreaElement = el("textarea", "input empty").dyn_into().unwrap();
    let _ = input.set_attribute("autocorrect", "off");
    let _ = input.set_attribute("autocapitalize", "off");
    let _ = input.set_attribute("spellcheck", "false");
    let _ = input.set_attribute("wrap", "off");
    let _ = input.set_attribute("aria-label", label);
    let _ = input.set_attribute("placeholder", placeholder);
    set_style(
        &input,
        "background-color: inherit; color: var(--vscode-input-foreground);",
    );
    let mirror = el("div", "mirror");
    set_style(&mirror, "white-space: pre; overflow-wrap: initial;");
    mirror.set_inner_html("&nbsp;");
    let _ = ibwrapper.append_child(&input);
    let _ = ibwrapper.append_child(&mirror);
    let _ = box_el.append_child(&ibwrapper);
    let _ = scrollable.append_child(&box_el);
    for (kind, style) in [
        ("horizontal", "position: absolute; height: 10px; left: 0px; bottom: 0px;"),
        ("vertical", "position: absolute; width: 10px; right: 0px; top: 0px;"),
    ] {
        let bar = el("div", &format!("invisible scrollbar {kind}"));
        let _ = bar.set_attribute("role", "presentation");
        let _ = bar.set_attribute("aria-hidden", "true");
        set_style(&bar, style);
        let slider = el("div", "slider");
        set_style(
            &slider,
            "position: absolute; top: 0px; left: 0px; height: 10px; transform: translate3d(0px, 0px, 0px); contain: strict;",
        );
        let _ = bar.append_child(&slider);
        let _ = scrollable.append_child(&bar);
    }
    for _ in 0..3 {
        let _ = scrollable.append_child(&el("div", "shadow"));
    }
    let _ = wrap.append_child(&scrollable);
    (wrap, box_el, input, mirror)
}

impl FindWidgetDom {
    pub fn new(overlay: &HtmlElement, emit: Emit, closures: &mut Closures) -> Self {
        let root = el("div", "editor-widget find-widget");
        let _ = root.set_attribute("aria-hidden", "true");
        let _ = root.set_attribute("aria-label", "Find / Replace");
        let _ = root.set_attribute("role", "dialog");
        let _ = root.set_attribute("widgetid", "editor.contrib.findWidget");
        set_style(&root, "width: 419px; position: absolute; top: 0px; right: 28px;");

        let toggle_replace = button(
            "button toggle left codicon-find-collapsed codicon",
            "Toggle Replace",
        );
        let _ = toggle_replace.set_attribute("aria-expanded", "false");

        let (find_input_wrap, find_box, find_input, find_mirror) =
            input_box("Find", "Find", "3");
        let controls = el("div", "controls");
        let case_toggle = toggle("codicon-case-sensitive", "Match Case (Alt+C)");
        let word_toggle = toggle("codicon-whole-word", "Match Whole Word (Alt+W)");
        let regex_toggle = toggle("codicon-regex", "Use Regular Expression (Alt+R)");
        let _ = controls.append_child(&case_toggle);
        let _ = controls.append_child(&word_toggle);
        let _ = controls.append_child(&regex_toggle);
        let _ = find_input_wrap.append_child(&controls);

        let matches_count = el("div", "matchesCount");
        let _ = matches_count.set_attribute("title", "");
        set_style(&matches_count, "min-width: 69px;");
        matches_count.set_text_content(Some("No results"));
        let prev_btn = button(
            "button codicon codicon-find-previous-match",
            "Previous Match (Shift+Enter)",
        );
        let next_btn = button(
            "button codicon codicon-find-next-match",
            "Next Match (Enter)",
        );
        let scope_toggle = toggle("codicon-find-selection", "Find in Selection (Alt+L)");

        let find_part = el("div", "find-part");
        let _ = find_part.append_child(&find_input_wrap);
        let actions = el("div", "find-actions");
        let _ = actions.append_child(&matches_count);
        let _ = actions.append_child(&prev_btn);
        let _ = actions.append_child(&next_btn);
        let _ = actions.append_child(&scope_toggle);
        let _ = find_part.append_child(&actions);

        let close_btn = button("button codicon codicon-widget-close", "Close (Escape)");

        let (replace_input_wrap, replace_box, replace_input, replace_mirror) =
            input_box("Replace", "Replace", "4");
        let replace_controls = el("div", "controls");
        set_style(&replace_controls, "display: block;");
        let preserve_toggle = toggle("codicon-preserve-case", "Preserve Case (Alt+P)");
        let _ = replace_controls.append_child(&preserve_toggle);
        let _ = replace_input_wrap.append_child(&replace_controls);
        let replace_btn = button("button codicon codicon-find-replace", "Replace (Enter)");
        let replace_all_btn = button(
            "button codicon codicon-find-replace-all",
            "Replace All (Ctrl+Alt+Enter)",
        );
        let replace_part = el("div", "replace-part");
        let _ = replace_part.append_child(&replace_input_wrap);
        let replace_actions = el("div", "replace-actions");
        let _ = replace_actions.append_child(&replace_btn);
        let _ = replace_actions.append_child(&replace_all_btn);
        let _ = replace_part.append_child(&replace_actions);

        let message = el("div", "monaco-inputbox-container");
        set_style(&message, "display: none;");

        let _ = root.append_child(&toggle_replace);
        let _ = root.append_child(&find_part);
        let _ = root.append_child(&close_btn);
        let _ = root.append_child(&replace_part);
        let _ = root.append_child(&message);
        let sash = el("div", "monaco-sash vertical");
        set_style(&sash, "width: 2px; left: -1px;");
        let _ = root.append_child(&sash);
        let _ = overlay.append_child(&root);

        // The find options widget, shown briefly when a toggle changes
        // while the find widget is hidden.
        let options_root = el("div", "findOptionsWidget");
        set_style(
            &options_root,
            "display: none; top: 10px; z-index: 12; position: absolute; right: 28px;",
        );
        let _ = options_root.set_attribute("role", "presentation");
        let _ = options_root.set_attribute("aria-hidden", "true");
        let _ = options_root.set_attribute("widgetid", "editor.contrib.findOptionsWidget");
        let opt_case = toggle("codicon-case-sensitive", "Match Case (Alt+C)");
        let opt_word = toggle("codicon-whole-word", "Match Whole Word (Alt+W)");
        let opt_regex = toggle("codicon-regex", "Use Regular Expression (Alt+R)");
        let _ = options_root.append_child(&opt_case);
        let _ = options_root.append_child(&opt_word);
        let _ = options_root.append_child(&opt_regex);
        let _ = overlay.append_child(&options_root);

        let dom = Self {
            root,
            options_root,
            toggle_replace,
            find_input_wrap,
            find_box,
            find_input,
            find_mirror,
            case_toggle,
            word_toggle,
            regex_toggle,
            matches_count,
            prev_btn,
            next_btn,
            scope_toggle,
            close_btn,
            replace_input_wrap,
            replace_box,
            replace_input,
            replace_mirror,
            preserve_toggle,
            replace_btn,
            replace_all_btn,
            message,
            opt_case,
            opt_word,
            opt_regex,
            visible: false,
            replace_visible: false,
            highlight: 0,
            resized_width: None,
            max_matches_width: 69.0,
            tabindex_stale: false,
            last_search: String::new(),
        };
        dom.bind(&emit, closures);
        dom
    }

    fn bind(&self, emit: &Emit, closures: &mut Closures) {
        let mut add = |target: &HtmlElement,
                       kind: &str,
                       handler: Box<dyn FnMut(Event)>| {
            let closure = Closure::wrap(handler);
            let _ = target
                .add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            closures.push((
                target.clone().into(),
                kind.to_string(),
                closure,
            ));
        };
        // Inputs: value changes, keys, focus.
        for (input, name) in [
            (&self.find_input, "find"),
            (&self.replace_input, "replace"),
        ] {
            let emit2 = emit.clone();
            let input2 = input.clone();
            add(
                input.as_ref(),
                "input",
                Box::new(move |_| {
                    emit2(&obj(&[
                        ("type", s("findInput")),
                        ("target", s(name)),
                        ("value", s(&input2.value())),
                    ]));
                }),
            );
            let emit2 = emit.clone();
            let input2 = input.clone();
            add(
                input.as_ref(),
                "keydown",
                Box::new(move |e| {
                    let e: KeyboardEvent = e.dyn_into().unwrap();
                    let handled = emit2(&obj(&[
                        ("type", s("findKey")),
                        ("target", s(name)),
                        ("key", s(&e.key())),
                        ("code", s(&e.code())),
                        ("ctrl", crate::view::b(e.ctrl_key())),
                        ("meta", crate::view::b(e.meta_key())),
                        ("shift", crate::view::b(e.shift_key())),
                        ("alt", crate::view::b(e.alt_key())),
                        ("selStart", crate::view::n(input2.selection_start().ok().flatten().unwrap_or(0) as f64)),
                        ("selEnd", crate::view::n(input2.selection_end().ok().flatten().unwrap_or(0) as f64)),
                    ]));
                    if handled.as_bool() == Some(true) {
                        e.prevent_default();
                        e.stop_propagation();
                    }
                }),
            );
            let emit2 = emit.clone();
            add(
                input.as_ref(),
                "focus",
                Box::new(move |_| {
                    emit2(&obj(&[("type", s("findFocus")), ("target", s(name))]));
                }),
            );
            let emit2 = emit.clone();
            add(
                input.as_ref(),
                "blur",
                Box::new(move |_| {
                    emit2(&obj(&[("type", s("findBlur")), ("target", s(name))]));
                }),
            );
        }
        // Focus anywhere in the widget (context key findWidgetFocused).
        for (kind, name) in [("focusin", "findWidgetFocus"), ("focusout", "findWidgetBlur")] {
            let emit2 = emit.clone();
            add(
                &self.root,
                kind,
                Box::new(move |e| {
                    let related = e
                        .dyn_ref::<web_sys::FocusEvent>()
                        .and_then(|e| e.related_target());
                    emit2(&obj(&[
                        ("type", s(name)),
                        (
                            "inside",
                            crate::view::b(
                                related
                                    .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                                    .map(|n| {
                                        // The root is not reachable here; the
                                        // shell checks the active element.
                                        let _ = n;
                                        false
                                    })
                                    .unwrap_or(false),
                            ),
                        ),
                    ]));
                }),
            );
        }
        // Toggles.
        for (node, name) in [
            (&self.case_toggle, "matchCase"),
            (&self.word_toggle, "wholeWord"),
            (&self.regex_toggle, "isRegex"),
            (&self.preserve_toggle, "preserveCase"),
            (&self.scope_toggle, "searchScope"),
            (&self.opt_case, "options:matchCase"),
            (&self.opt_word, "options:wholeWord"),
            (&self.opt_regex, "options:isRegex"),
        ] {
            let emit2 = emit.clone();
            let node2 = node.clone();
            add(
                node,
                "click",
                Box::new(move |e| {
                    if node2.get_attribute("aria-disabled").as_deref() == Some("true") {
                        return;
                    }
                    e.prevent_default();
                    e.stop_propagation();
                    let checked =
                        node2.get_attribute("aria-checked").as_deref() != Some("true");
                    emit2(&obj(&[
                        ("type", s("findToggle")),
                        ("name", s(name)),
                        ("checked", crate::view::b(checked)),
                        ("viaKeyboard", crate::view::b(false)),
                    ]));
                }),
            );
            let emit2 = emit.clone();
            let node2 = node.clone();
            add(
                node,
                "keydown",
                Box::new(move |e| {
                    let e: KeyboardEvent = e.dyn_into().unwrap();
                    if node2.get_attribute("aria-disabled").as_deref() == Some("true") {
                        return;
                    }
                    if e.key() == " " || e.key() == "Enter" {
                        e.prevent_default();
                        e.stop_propagation();
                        let checked =
                            node2.get_attribute("aria-checked").as_deref() != Some("true");
                        emit2(&obj(&[
                            ("type", s("findToggle")),
                            ("name", s(name)),
                            ("checked", crate::view::b(checked)),
                            ("viaKeyboard", crate::view::b(true)),
                        ]));
                        return;
                    }
                    let handled = emit2(&obj(&[
                        ("type", s("findKey")),
                        ("target", s(name)),
                        ("key", s(&e.key())),
                        ("code", s(&e.code())),
                        ("ctrl", crate::view::b(e.ctrl_key())),
                        ("meta", crate::view::b(e.meta_key())),
                        ("shift", crate::view::b(e.shift_key())),
                        ("alt", crate::view::b(e.alt_key())),
                    ]));
                    if handled.as_bool() == Some(true) {
                        e.prevent_default();
                        e.stop_propagation();
                    }
                }),
            );
        }
        // Buttons.
        for (node, name) in [
            (&self.toggle_replace, "toggleReplace"),
            (&self.prev_btn, "previous"),
            (&self.next_btn, "next"),
            (&self.close_btn, "close"),
            (&self.replace_btn, "replace"),
            (&self.replace_all_btn, "replaceAll"),
        ] {
            let emit2 = emit.clone();
            let node2 = node.clone();
            add(
                node,
                "click",
                Box::new(move |e| {
                    if node2.get_attribute("aria-disabled").as_deref() == Some("true") {
                        return;
                    }
                    e.prevent_default();
                    emit2(&obj(&[("type", s("findButton")), ("name", s(name))]));
                }),
            );
            let emit2 = emit.clone();
            let node2 = node.clone();
            add(
                node,
                "keydown",
                Box::new(move |e| {
                    let e: KeyboardEvent = e.dyn_into().unwrap();
                    if (e.key() == " " || e.key() == "Enter")
                        && node2.get_attribute("aria-disabled").as_deref() != Some("true")
                    {
                        e.prevent_default();
                        emit2(&obj(&[("type", s("findButton")), ("name", s(name))]));
                        return;
                    }
                    let handled = emit2(&obj(&[
                        ("type", s("findKey")),
                        ("target", s(name)),
                        ("key", s(&e.key())),
                        ("code", s(&e.code())),
                        ("ctrl", crate::view::b(e.ctrl_key())),
                        ("meta", crate::view::b(e.meta_key())),
                        ("shift", crate::view::b(e.shift_key())),
                        ("alt", crate::view::b(e.alt_key())),
                    ]));
                    if handled.as_bool() == Some(true) {
                        e.prevent_default();
                        e.stop_propagation();
                    }
                }),
            );
        }
        // The sash: drag to resize, double-click to reset/maximize.
        let root = self.root.clone();
        let emit2 = emit.clone();
        add(
            &self.root,
            "mousedown",
            Box::new(move |e| {
                let e: MouseEvent = e.dyn_into().unwrap();
                let target: Option<HtmlElement> =
                    e.target().and_then(|t| t.dyn_into().ok());
                if target
                    .as_ref()
                    .is_some_and(|t| t.class_list().contains("monaco-sash"))
                {
                    emit2(&obj(&[
                        ("type", s("findSash")),
                        ("x", crate::view::n(e.client_x() as f64)),
                        ("width", crate::view::n(root.get_bounding_client_rect().width())),
                    ]));
                    e.prevent_default();
                }
            }),
        );
        let emit2 = emit.clone();
        add(
            &self.root,
            "dblclick",
            Box::new(move |e| {
                let target: Option<HtmlElement> =
                    e.target().and_then(|t| t.dyn_into().ok());
                if target
                    .as_ref()
                    .is_some_and(|t| t.class_list().contains("monaco-sash"))
                {
                    emit2(&obj(&[("type", s("findSashReset"))]));
                }
            }),
        );
        for (kind, name) in [
            ("mouseover", "findOptionsHover"),
            ("mouseleave", "findOptionsLeave"),
        ] {
            let emit2 = emit.clone();
            add(
                &self.options_root,
                kind,
                Box::new(move |_| {
                    emit2(&obj(&[("type", s(name))]));
                }),
            );
        }
    }

    pub fn set_width(&mut self, width: Option<f64>) {
        self.resized_width = width;
    }

    pub fn highlight_options(&mut self) {
        let _ = self
            .find_input_wrap
            .class_list()
            .remove_1(&format!("highlight-{}", self.highlight));
        self.highlight = 1 - self.highlight;
        let _ = self
            .find_input_wrap
            .class_list()
            .add_1(&format!("highlight-{}", self.highlight));
    }

    pub fn show_options_widget(&self, show: bool) {
        let style = if show {
            "display: block; top: 10px; z-index: 12; position: absolute; right: 28px;"
        } else {
            "display: none; top: 10px; z-index: 12; position: absolute; right: 28px;"
        };
        set_style(&self.options_root, style);
    }

    pub fn input_element(&self, which: &str) -> HtmlTextAreaElement {
        if which == "replace" {
            self.replace_input.clone()
        } else {
            self.find_input.clone()
        }
    }

    pub fn element(&self, which: &str) -> Option<HtmlElement> {
        let node = match which {
            "matchCase" => &self.case_toggle,
            "wholeWord" => &self.word_toggle,
            "isRegex" => &self.regex_toggle,
            "preserveCase" => &self.preserve_toggle,
            "previous" => &self.prev_btn,
            "next" => &self.next_btn,
            "searchScope" => &self.scope_toggle,
            "close" => &self.close_btn,
            "replace" => &self.replace_btn,
            "replaceAll" => &self.replace_all_btn,
            "toggleReplace" => &self.toggle_replace,
            _ => return None,
        };
        Some(node.clone())
    }

    /// Syncs the DOM from the state (`FindWidget._onStateChanged` and
    /// `_updateButtons`).
    pub fn sync(&mut self, sync: &FindSync) {
        let was_visible = self.visible;
        self.visible = sync.is_revealed;
        // Monaco leaves the controls' tabindex at -1 after a hide/show
        // cycle until the search changes (its _updateButtons runs before
        // _reveal on the reopening state change).
        if was_visible && !self.visible {
            self.tabindex_stale = true;
        }
        if self.visible && sync.search_string != self.last_search && was_visible {
            self.tabindex_stale = false;
        }
        self.last_search = sync.search_string.clone();
        self.replace_visible = sync.is_replace_revealed && !sync.read_only;
        // Class order as Monaco adds them: replaceToggled and no-results
        // before visible (added in a timeout on reveal).
        let mut classes = String::from("editor-widget find-widget");
        if self.replace_visible {
            classes.push_str(" replaceToggled");
        }
        if self.visible {
            classes.push_str(" visible");
        }
        if !sync.search_string.is_empty() && sync.matches_count == 0 {
            classes.push_str(" no-results");
        }
        self.root.set_class_name(&classes);
        let _ = self.root.set_attribute(
            "aria-hidden",
            if self.visible { "false" } else { "true" },
        );

        // Width classes (`_tryUpdateWidgetWidth`).
        let editor_width = sync.editor_width;
        let minimap = sync.minimap_width;
        let reduced = 419.0 + 28.0 + minimap >= editor_width && editor_width > 0.0;
        let narrow =
            419.0 + 28.0 + minimap - self.max_matches_width >= editor_width && editor_width > 0.0;
        let collapsed = 419.0 + 28.0 + minimap - self.max_matches_width >= editor_width + 50.0
            && editor_width > 0.0;
        for (class, on) in [
            ("collapsed-find-widget", collapsed),
            ("narrow-find-widget", narrow),
            ("reduced-find-widget", reduced),
        ] {
            let _ = self.root.class_list().toggle_with_force(class, on);
        }
        let width = self.resized_width.unwrap_or(419.0);
        let max_width = (editor_width - 28.0 - minimap - 15.0).max(0.0);
        let find_lines = sync.search_string.matches('\n').count() + 1;
        let replace_lines = sync.replace_string.matches('\n').count() + 1;
        let find_height = 23.0 + 19.0 * (find_lines.min(5) - 1) as f64;
        let replace_height = 23.0 + 19.0 * (replace_lines.min(5) - 1) as f64;
        let height = 4.0
            + find_height
            + 2.0
            + if self.replace_visible {
                4.0 + replace_height + 2.0
            } else {
                0.0
            }
            + 4.0;
        set_style(
            &self.root,
            &format!(
                "width: {}px; height: {}px; position: absolute; max-width: {}px; top: 0px; right: {}px; pointer-events: auto;",
                width, height, max_width, sync.right_offset
            ),
        );
        set_style(
            &self.options_root,
            &format!(
                "display: {}; top: 10px; z-index: 12; position: absolute; right: {}px; pointer-events: auto;",
                if self.options_root.style().get_property_value("display").ok().as_deref()
                    == Some("block")
                {
                    "block"
                } else {
                    "none"
                },
                sync.right_offset
            ),
        );

        // Inputs.
        sync_input(
            &self.find_input_wrap,
            &self.find_box,
            &self.find_input,
            &self.find_mirror,
            sync.display_search_string.as_deref().unwrap_or(&sync.search_string),
            self.visible,
            66.0,
            find_height,
        );
        sync_input(
            &self.replace_input_wrap,
            &self.replace_box,
            &self.replace_input,
            &self.replace_mirror,
            &sync.replace_string,
            self.visible && self.replace_visible,
            22.0,
            if self.replace_visible {
                replace_height
            } else {
                0.0
            },
        );
        let _ = self.find_input.set_attribute(
            "placeholder",
            if sync.find_placeholder.is_empty() {
                "Find"
            } else {
                &sync.find_placeholder
            },
        );
        let _ = self.replace_input.set_attribute(
            "placeholder",
            if sync.replace_placeholder.is_empty() {
                "Replace"
            } else {
                &sync.replace_placeholder
            },
        );
        // Synthetic focus ring on the focused input box.
        let active = document().active_element();
        for (box_el, input) in [
            (&self.find_box, &self.find_input),
            (&self.replace_box, &self.replace_input),
        ] {
            let focused = active
                .as_ref()
                .is_some_and(|a| a == input.as_ref() as &web_sys::Element);
            let _ = box_el
                .class_list()
                .toggle_with_force("synthetic-focus", focused);
        }
        // Validation.
        if sync.validation_error.is_empty() {
            let _ = self.find_input.remove_attribute("aria-invalid");
            let _ = self.find_box.class_list().remove_1("error");
            let _ = self.find_box.class_list().add_1("idle");
            set_style(&self.message, "display: none;");
        } else {
            let _ = self.find_input.set_attribute("aria-invalid", "true");
            let _ = self.find_box.class_list().remove_1("idle");
            let _ = self.find_box.class_list().add_1("error");
            self.message.set_inner_html("");
            let span = el("span", "monaco-inputbox-message error");
            span.set_text_content(Some(&sync.validation_error));
            set_style(
                &span,
                "background-color: var(--vscode-inputValidation-errorBackground); color: var(--vscode-inputValidation-errorForeground); border: 1px solid var(--vscode-inputValidation-errorBorder);",
            );
            let _ = self.message.append_child(&span);
            set_style(
                &self.message,
                &format!(
                    "display: block; position: absolute; top: {}px; left: 17px; width: {}px; z-index: 1;",
                    height,
                    width - 100.0
                ),
            );
        }

        // Toggles and buttons (`_updateButtons`).
        set_toggle(&self.case_toggle, sync.match_case, self.visible);
        set_toggle(&self.word_toggle, sync.whole_word, self.visible);
        set_toggle(&self.regex_toggle, sync.is_regex, self.visible);
        set_toggle(
            &self.preserve_toggle,
            sync.preserve_case,
            self.visible && self.replace_visible,
        );
        set_toggle(&self.opt_case, sync.match_case, true);
        set_toggle(&self.opt_word, sync.whole_word, true);
        set_toggle(&self.opt_regex, sync.is_regex, true);
        // The options widget toggles are never disabled, and Monaco's
        // Toggle only writes aria-disabled when disabling.
        for node in [&self.opt_case, &self.opt_word, &self.opt_regex] {
            let _ = node.remove_attribute("aria-disabled");
        }
        let scope_enabled = self.visible && (sync.search_scope || sync.selection_non_empty);
        set_toggle(&self.scope_toggle, sync.search_scope, scope_enabled);
        set_button(&self.close_btn, self.visible);
        let non_empty = !sync.search_string.is_empty();
        let has_matches = sync.matches_count > 0;
        set_button(
            &self.prev_btn,
            self.visible && non_empty && has_matches && sync.can_navigate_back,
        );
        set_button(
            &self.next_btn,
            self.visible && non_empty && has_matches && sync.can_navigate_forward,
        );
        set_button(
            &self.replace_btn,
            self.visible && self.replace_visible && non_empty,
        );
        set_button(
            &self.replace_all_btn,
            self.visible && self.replace_visible && non_empty,
        );
        set_button(&self.toggle_replace, self.visible && !sync.read_only);
        let _ = self.toggle_replace.set_attribute(
            "aria-expanded",
            if self.replace_visible { "true" } else { "false" },
        );
        self.toggle_replace.set_class_name(&format!(
            "button toggle left {} codicon{}",
            if self.replace_visible {
                "codicon-find-expanded"
            } else {
                "codicon-find-collapsed"
            },
            if self.visible && !sync.read_only { "" } else { " disabled" }
        ));

        // Labels (keybinding suffixes come from the shell).
        for (node, key, fallback) in [
            (&self.case_toggle, "matchCase", "Match Case (Alt+C)"),
            (&self.word_toggle, "wholeWord", "Match Whole Word (Alt+W)"),
            (&self.regex_toggle, "isRegex", "Use Regular Expression (Alt+R)"),
            (&self.preserve_toggle, "preserveCase", "Preserve Case (Alt+P)"),
            (&self.scope_toggle, "searchScope", "Find in Selection (Alt+L)"),
            (&self.prev_btn, "previous", "Previous Match (Shift+Enter)"),
            (&self.next_btn, "next", "Next Match (Enter)"),
            (&self.close_btn, "close", "Close (Escape)"),
            (&self.replace_btn, "replace", "Replace (Enter)"),
            (
                &self.replace_all_btn,
                "replaceAll",
                "Replace All (Ctrl+Alt+Enter)",
            ),
            (&self.toggle_replace, "toggleReplace", "Toggle Replace"),
            (&self.opt_case, "matchCase", "Match Case (Alt+C)"),
            (&self.opt_word, "wholeWord", "Match Whole Word (Alt+W)"),
            (&self.opt_regex, "isRegex", "Use Regular Expression (Alt+R)"),
        ] {
            let _ = node.set_attribute("aria-label", &sync.label(key, fallback));
        }

        if self.tabindex_stale && self.visible {
            for node in [
                &self.case_toggle,
                &self.word_toggle,
                &self.regex_toggle,
                &self.scope_toggle,
                &self.toggle_replace,
                &self.prev_btn,
                &self.next_btn,
                &self.close_btn,
            ] {
                node.set_tab_index(-1);
            }
        }
        // Matches count.
        self.max_matches_width = self
            .max_matches_width
            .max(self.matches_count.client_width() as f64);
        set_style(
            &self.matches_count,
            &format!("min-width: {}px;", self.max_matches_width),
        );
        let _ = self.matches_count.set_attribute(
            "title",
            if sync.matches_count >= 19999 {
                "Only the first 19999 results are highlighted, but all find operations work on the entire text."
            } else {
                ""
            },
        );
        let label = if sync.matches_count > 0 {
            let count = if sync.matches_count >= 19999 {
                format!("{}+", sync.matches_count)
            } else {
                sync.matches_count.to_string()
            };
            let position = if sync.matches_position == 0 {
                "?".to_string()
            } else {
                sync.matches_position.to_string()
            };
            format!("{position} of {count}")
        } else {
            "No results".to_string()
        };
        self.matches_count.set_text_content(Some(&label));
        let _ = was_visible;
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_input(
    wrap: &HtmlElement,
    box_el: &HtmlElement,
    input: &HtmlTextAreaElement,
    mirror: &HtmlElement,
    value: &str,
    enabled: bool,
    padding_right: f64,
    height: f64,
) {
    let _ = wrap.class_list().toggle_with_force("disabled", !enabled);
    if input.value() != value {
        input.set_value(value);
    }
    input.set_disabled(!enabled);
    let _ = input
        .class_list()
        .toggle_with_force("empty", value.is_empty());
    set_style(
        input,
        &format!(
            "background-color: inherit; color: var(--vscode-input-foreground); width: calc(100% - {}px); height: {}px;",
            padding_right, height
        ),
    );
    set_style(
        mirror,
        &format!(
            "white-space: pre; overflow-wrap: initial; padding-right: {}px;",
            padding_right
        ),
    );
    if value.is_empty() {
        mirror.set_inner_html("&nbsp;");
    } else {
        mirror.set_text_content(Some(value));
    }
    let _ = box_el;
}
