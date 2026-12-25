//! The go-to widget DOM (`editor/contrib/gotoSymbol/browser/peek/
//! referencesWidget.js` over `editor/contrib/peekView` and
//! `editor/contrib/zoneWidget`, the standalone quick-input widget
//! the quick outline opens in, and the message controller's inline
//! message): the `.zone-widget` peek view with its head, split view,
//! preview pane and reference tree, the `.quick-input-widget` of
//! `editor.action.quickOutline`, and the `.monaco-editor-
//! overlaymessage`, in Rust via `web-sys` like the rest of the view.
//!
//! The shell owns the controller state (providers, the references
//! model, focus, the preview editor it creates inside `.preview`);
//! this module builds Monaco's DOM structure and classes, syncs it
//! from the state the shell passes, and reports semantic events
//! (`gotoPeekClose`, `gotoPeekTitle`, `gotoPeekRow`, `gotoPeekKey`,
//! `gotoPeekSash`, `quickInputInput`, `quickInputKey`,
//! `quickInputRow`, `quickInputHover`, `quickInputBlur`,
//! `quickInputButton`, `quickInputItemButton`) through
//! the view's event callback. Codicon glyphs are not drawn (the
//! font is milestone 8), the classes match. The peek widget is an
//! overlay below its anchor line, not a true view zone: the lines
//! below are not pushed down (recorded in the port plan).

use std::cell::Cell;
use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, HtmlInputElement, KeyboardEvent, MouseEvent};

use crate::view::{b, el, n, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

thread_local! {
    /// Monaco numbers every list it creates (`list_id_N`); the other
    /// widgets have their own counters, so the numbers are
    /// approximate.
    static LIST_COUNTER: Cell<u32> = const { Cell::new(10) };
}

fn next_list_id() -> String {
    LIST_COUNTER.with(|counter| {
        counter.set(counter.get() + 1);
        format!("list_id_{}", counter.get())
    })
}

/// The list focus/selection colours Monaco generates per list.
fn list_style(list_id: &str) -> HtmlElement {
    let style = el("style", "");
    let _ = style.set_attribute("type", "text/css");
    let _ = style.set_attribute("media", "screen");
    style.set_text_content(Some(&format!(
        ".monaco-list.{list_id}:focus .monaco-list-row.focused {{ background-color: var(--vscode-list-focusBackground); }}\n\
         .monaco-list.{list_id}:focus .monaco-list-row.focused:is(:hover, .hovered) {{ background-color: var(--vscode-list-focusBackground); }}\n\
         .monaco-list.{list_id}:focus .monaco-list-row.focused {{ color: var(--vscode-list-focusForeground); }}\n\
         .monaco-list.{list_id}:focus .monaco-list-row.selected {{ background-color: var(--vscode-list-activeSelectionBackground); }}\n\
         .monaco-list.{list_id}:focus .monaco-list-row.selected:is(:hover, .hovered) {{ background-color: var(--vscode-list-activeSelectionBackground); }}\n\
         .monaco-list.{list_id}:focus .monaco-list-row.selected {{ color: var(--vscode-list-activeSelectionForeground); }}"
    )));
    style
}

/// A `monaco-list` with its scrollable element, rows and scrollbars,
/// as `base/browser/ui/list/listWidget.js` builds it.
fn monaco_list(
    list_id: &str,
    role: &str,
    aria_label: Option<&str>,
) -> (HtmlElement, HtmlElement) {
    let list = el(
        "div",
        &format!("monaco-list {list_id} mouse-support selection-single"),
    );
    list.set_tab_index(0);
    let _ = list.set_attribute("role", role);
    if let Some(label) = aria_label {
        let _ = list.set_attribute("aria-label", label);
    }
    let scrollable = el("div", "monaco-scrollable-element ");
    let _ = scrollable.set_attribute("role", "presentation");
    set_style(&scrollable, "position:relative;overflow:hidden;");
    let rows = el("div", "monaco-list-rows");
    set_style(
        &rows,
        "transform:translate3d(0px, 0px, 0px);overflow:hidden;contain:strict;",
    );
    let _ = scrollable.append_child(&rows);
    for vertical in [false, true] {
        let bar = el(
            "div",
            if vertical {
                "invisible scrollbar vertical"
            } else {
                "invisible scrollbar horizontal"
            },
        );
        let _ = bar.set_attribute("role", "presentation");
        let _ = bar.set_attribute("aria-hidden", "true");
        set_style(&bar, "position:absolute;");
        let slider = el("div", "slider");
        set_style(
            &slider,
            if vertical {
                "position:absolute;top:0px;left:0px;width:10px;transform:translate3d(0px, 0px, 0px);contain:strict;"
            } else {
                "position:absolute;top:0px;left:0px;height:10px;transform:translate3d(0px, 0px, 0px);contain:strict;"
            },
        );
        let _ = bar.append_child(&slider);
        let _ = scrollable.append_child(&bar);
    }
    for _ in 0..3 {
        let shadow = el("div", "shadow");
        let _ = scrollable.append_child(&shadow);
    }
    let _ = list.append_child(&scrollable);
    let _ = list.append_child(&list_style(list_id));
    (list, rows)
}

fn listen(
    closures: &mut Closures,
    target: &HtmlElement,
    kind: &str,
    handler: impl FnMut(Event) + 'static,
) {
    let closure = Closure::wrap(Box::new(handler) as Box<dyn FnMut(Event)>);
    let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
    closures.push((target.clone().into(), kind.to_string(), closure));
}

fn key_event(emit: &Emit, name: &str, event: &Event) {
    let event: KeyboardEvent = event.clone().dyn_into().unwrap();
    let handled = emit(&obj(&[
        ("type", s(name)),
        ("key", s(&event.key())),
        ("code", s(&event.code())),
        ("ctrl", b(event.ctrl_key())),
        ("meta", b(event.meta_key())),
        ("shift", b(event.shift_key())),
        ("alt", b(event.alt_key())),
    ]));
    if handled.as_bool() == Some(true) {
        event.prevent_default();
        event.stop_propagation();
    }
}

// -- peek --------------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PeekRowSync {
    /// `file` or `reference`.
    pub kind: String,
    pub aria_label: String,
    pub level: i64,
    /// File rows: whether the group is expanded.
    pub expanded: bool,
    pub selected: bool,
    pub focused: bool,
    /// File rows: the icon-label name, description and count badge.
    pub name: String,
    pub description: String,
    pub count: i64,
    /// Reference rows: the preview text around the highlight.
    pub before: String,
    pub highlight: String,
    pub after: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PeekSync {
    pub visible: bool,
    /// The model resolved (`results-loaded` on the container).
    pub results_loaded: bool,
    /// The empty model: the messages pane shows `No results`.
    pub empty: bool,
    pub filename: String,
    pub dirname: String,
    pub meta: String,
    /// The zone geometry, relative to the editor root.
    pub top: f64,
    pub left: f64,
    pub width: f64,
    pub height: f64,
    /// The container's offset in the zone (the arrow frame) and size.
    pub container_top: f64,
    pub container_height: f64,
    /// The horizontal resize sash's top in the zone.
    pub sash_top: f64,
    pub preview_width: f64,
    pub tree_width: f64,
    pub head_height: f64,
    pub rows: Vec<PeekRowSync>,
    /// The tree holds keyboard focus (`element-focused`).
    pub tree_focused: bool,
    pub font_family: String,
    pub font_size: f64,
    /// Theme colours, as CSS values (empty when the theme has none).
    pub border: String,
    pub head_background: String,
    pub head_foreground: String,
    pub body_background: String,
    pub arrow_color: String,
}

// -- quick input -------------------------------------------------------------
//
// The standalone quick-input widget (`platform/quickinput/browser/
// quickInputController.js` + `quickInputList.js`): title bar,
// header with the filter input, counts, message and buttons,
// progress bar, and the list. The shell owns the provider state;
// this sync carries everything the DOM shows.

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlinePartSync {
    pub text: String,
    pub highlight: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickInputButtonSync {
    /// The codicon class, e.g. `codicon-close`.
    pub icon: String,
    pub tooltip: String,
    /// A toggle button and its checked state.
    pub toggle: bool,
    pub checked: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlineRowSync {
    pub aria_label: String,
    /// `data-quick-input-id` (the command id for palette rows).
    pub id: String,
    /// The codicon class of the row icon, e.g.
    /// `codicon-symbol-function`, empty for none.
    pub icon: String,
    pub label: Vec<OutlinePartSync>,
    pub description: Vec<OutlinePartSync>,
    pub detail: Vec<OutlinePartSync>,
    /// Keybinding chords of key parts, and their aria label.
    pub keybinding: Vec<Vec<String>>,
    pub keybinding_aria: String,
    pub deprecated: bool,
    /// The entry tooltip (`title`), empty for none.
    pub tooltip: String,
    /// The separator label attached to this row, when it has one.
    pub separator: String,
    pub active: bool,
    pub selected: bool,
    pub buttons: Vec<QuickInputButtonSync>,
    /// Row height: 22, or 44 with a detail line.
    pub height: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct OutlineSync {
    pub visible: bool,
    /// Goes up for each open; the input value and selection are
    /// applied when it changes, not while typing.
    pub session: u32,
    pub value: String,
    pub selection_start: i64,
    pub selection_end: i64,
    pub placeholder: String,
    pub aria_label: String,
    /// The list's aria label (the input box's list says
    /// `Quick Input`).
    pub list_aria_label: String,
    pub title: String,
    /// The validation/prompt message under the input.
    pub message: String,
    /// `ignore`, `info`, `warning` or `error`.
    pub severity: String,
    pub visible_count_text: String,
    pub count_text: String,
    pub show_count: bool,
    pub show_check_all: bool,
    pub show_ok: bool,
    pub busy: bool,
    /// The list shows (quick pick) or not (input box).
    pub list_visible: bool,
    /// Whether the input carries `aria-activedescendant` (Monaco
    /// clears it on Ctrl+A, background accept and the like, while
    /// the row stays focused).
    pub show_active_descendant: bool,
    pub rows: Vec<OutlineRowSync>,
    /// Buttons inside the input (right side), and in the title
    /// bar / header inline bar.
    pub input_buttons: Vec<QuickInputButtonSync>,
    pub left_buttons: Vec<QuickInputButtonSync>,
    pub right_buttons: Vec<QuickInputButtonSync>,
    pub inline_buttons: Vec<QuickInputButtonSync>,
    pub left: f64,
    pub width: f64,
    pub list_height: f64,
    /// The list scroll offset (rows are windowed by the shell
    /// only through this; all rows render, Monaco virtualises).
    pub scroll_top: f64,
    pub background: String,
    pub foreground: String,
    pub border: String,
    pub input_background: String,
    pub input_foreground: String,
    pub input_border: String,
}

// -- inline message ----------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MessageSync {
    pub visible: bool,
    pub text: String,
    pub top: f64,
    pub left: f64,
    pub background: String,
    pub border: String,
    pub foreground: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MarkerRelatedSync {
    pub label: String,
    pub title: String,
    pub message: String,
}

/// The marker navigation widget (`MarkerNavigationWidget`).
#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MarkerSync {
    pub visible: bool,
    pub stale: bool,
    pub title: String,
    pub detail: String,
    pub severity: String,
    pub icon_class: String,
    pub header_background: String,
    pub background: String,
    pub message: String,
    pub aria_label: String,
    pub source: String,
    pub code_value: String,
    pub code_href: String,
    pub related: Vec<MarkerRelatedSync>,
    pub top: f64,
    pub left: f64,
    pub width: f64,
    pub height: f64,
    pub container_top: f64,
    pub container_height: f64,
    pub line_height: f64,
    pub font_size: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct GotoSync {
    pub peek: PeekSync,
    pub outline: OutlineSync,
    pub message: MessageSync,
    pub marker: MarkerSync,
}

/// A `monaco-toolbar` with its action bar, as the quick-input
/// title/header bars are built.
fn toolbar_bar(class: &str) -> HtmlElement {
    let toolbar = el("div", &format!("monaco-toolbar {class}"));
    let bar = el("div", "monaco-action-bar");
    let container = el("ul", "actions-container");
    let _ = container.set_attribute("role", "toolbar");
    let _ = bar.append_child(&container);
    let _ = toolbar.append_child(&bar);
    toolbar
}

/// The actions container inside a toolbar built by `action_bar`.
fn actions_container(toolbar: &HtmlElement) -> Option<HtmlElement> {
    toolbar
        .query_selector(".actions-container")
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into().ok())
}

pub struct GotoWidgetDom {
    // peek
    zone: HtmlElement,
    container: HtmlElement,
    head: HtmlElement,
    title: HtmlElement,
    filename: HtmlElement,
    dirname: HtmlElement,
    meta: HtmlElement,
    body: HtmlElement,
    messages: HtmlElement,
    split: HtmlElement,
    preview_view: HtmlElement,
    sash: HtmlElement,
    resize_sash: HtmlElement,
    tree_view: HtmlElement,
    tree: HtmlElement,
    tree_list: HtmlElement,
    tree_rows: HtmlElement,
    // quick input
    outline_widget: HtmlElement,
    outline_titlebar: HtmlElement,
    outline_title: HtmlElement,
    outline_left_bar: HtmlElement,
    outline_right_bar: HtmlElement,
    outline_check_all: HtmlElement,
    outline_input: HtmlInputElement,
    outline_inputbox: HtmlElement,
    outline_controls: HtmlElement,
    outline_visible_count: HtmlElement,
    outline_count: HtmlElement,
    outline_message: HtmlElement,
    outline_inline_bar: HtmlElement,
    outline_ok: HtmlElement,
    outline_custom: HtmlElement,
    outline_progress: HtmlElement,
    outline_list_container: HtmlElement,
    outline_list: HtmlElement,
    outline_rows: HtmlElement,
    outline_session: u32,
    // inline message
    message_widget: HtmlElement,
    message_text: HtmlElement,
    message_anchor_top: HtmlElement,
    message_anchor_below: HtmlElement,
    marker_root: HtmlElement,
}

impl GotoWidgetDom {
    pub fn new(
        root: &HtmlElement,
        overlay: &HtmlElement,
        emit: Emit,
        closures: &mut Closures,
    ) -> GotoWidgetDom {
        // ---- peek zone widget ----
        let zone = el("div", "zone-widget");
        set_style(&zone, "position:absolute;display:none;z-index:10;pointer-events:auto;");
        let container = el(
            "div",
            "zone-widget-container peekview-widget reference-zone-widget",
        );
        let _ = container.set_attribute("tabindex", "-1");
        set_style(&container, "position:relative;");
        let _ = zone.append_child(&container);
        // The generic ZoneWidget's horizontal resize sash.
        let resize_sash_container = el("div", "monaco-sash-container");
        let resize_sash = el("div", "monaco-sash horizontal");
        let _ = resize_sash_container.append_child(&resize_sash);
        let _ = zone.append_child(&resize_sash_container);
        let _ = overlay.append_child(&zone);

        let head = el("div", "head");
        let _ = head.set_attribute("role", "presentation");
        let title = el("div", "peekview-title");
        let filename = el("span", "filename");
        let dirname = el("span", "dirname");
        let meta = el("span", "meta");
        let _ = title.append_child(&filename);
        let _ = title.append_child(&dirname);
        let _ = title.append_child(&meta);
        let _ = head.append_child(&title);
        let actions = el("div", "peekview-actions");
        let action_bar = el("div", "monaco-action-bar");
        let actions_container = el("ul", "actions-container");
        let _ = actions_container.set_attribute("role", "toolbar");
        let action_item = el("li", "action-item");
        let _ = action_item.set_attribute("role", "presentation");
        let close = el("a", "action-label codicon codicon-close");
        let _ = close.set_attribute("role", "button");
        let _ = close.set_attribute("aria-label", "Close");
        let _ = close.set_attribute("tabindex", "0");
        let _ = action_item.append_child(&close);
        let _ = actions_container.append_child(&action_item);
        let _ = action_bar.append_child(&actions_container);
        let _ = actions.append_child(&action_bar);
        let _ = head.append_child(&actions);
        let _ = container.append_child(&head);

        let body = el("div", "body");
        let messages = el("div", "messages");
        set_style(&messages, "display:none;");
        let _ = body.append_child(&messages);
        let split = el("div", "monaco-split-view2 horizontal");
        set_style(&split, "position:relative;width:100%;height:100%;");
        let split_container = el("div", "monaco-split-view2-container");
        set_style(
            &split_container,
            "position:absolute;width:100%;height:100%;white-space:normal;",
        );
        let preview_view = el("div", "monaco-scrollable-element split-view-view visible");
        set_style(&preview_view, "position:absolute;top:0px;left:0px;");
        let preview = el("div", "preview inline");
        set_style(&preview, "height:100%;width:100%;");
        let _ = preview_view.append_child(&preview);
        let tree_view = el("div", "monaco-scrollable-element split-view-view visible");
        set_style(&tree_view, "position:absolute;top:0px;");
        let tree = el("div", "ref-tree inline");
        set_style(&tree, "height:100%;width:100%;");
        let (tree_list, tree_rows) = monaco_list(&next_list_id(), "tree", Some("References"));
        set_style(&tree_list, "height:100%;");
        let _ = tree.append_child(&tree_list);
        let _ = tree_view.append_child(&tree);
        let _ = split_container.append_child(&preview_view);
        let _ = split_container.append_child(&tree_view);
        let _ = split.append_child(&split_container);
        let sash_container = el("div", "monaco-sash-container");
        let sash = el("div", "monaco-sash vertical");
        let _ = sash_container.append_child(&sash);
        let _ = split.append_child(&sash_container);
        let _ = body.append_child(&split);
        let _ = container.append_child(&body);

        // ---- quick input ----
        let outline_widget = el("div", "quick-input-widget show-file-icons");
        outline_widget.set_tab_index(-1);
        set_style(&outline_widget, "display:none;");
        // The generated separator/keybinding colours Monaco
        // writes into the widget.
        let qi_style = el("style", "");
        let _ = qi_style.set_attribute("type", "text/css");
        let _ = qi_style.set_attribute("media", "screen");
        qi_style.set_text_content(Some(
            ".quick-input-list .quick-input-list-entry { border-top-color:  var(--vscode-pickerGroup-border); }\n\
             .quick-input-list .quick-input-list-separator { color:  var(--vscode-pickerGroup-foreground); }\n\
             .quick-input-list .quick-input-list-separator-as-item { color: var(--vscode-descriptionForeground); }\n\
             .quick-input-list .monaco-keybinding > .monaco-keybinding-key {\n\
             background-color: var(--vscode-keybindingLabel-background);\n\
             border-color: var(--vscode-keybindingLabel-border);\n\
             border-bottom-color: var(--vscode-keybindingLabel-bottomBorder);\n\
             box-shadow: inset 0 -1px 0 var(--vscode-widget-shadow);\n\
             color: var(--vscode-keybindingLabel-foreground);\n}",
        ));
        let _ = outline_widget.append_child(&qi_style);
        let outline_titlebar = el("div", "quick-input-titlebar");
        let outline_left_bar = toolbar_bar("quick-input-left-action-bar");
        let outline_title = el("div", "quick-input-title");
        outline_title.set_text_content(Some("\u{a0}"));
        let outline_right_bar = toolbar_bar("quick-input-right-action-bar");
        let _ = outline_titlebar.append_child(&outline_left_bar);
        let _ = outline_titlebar.append_child(&outline_title);
        let _ = outline_titlebar.append_child(&outline_right_bar);
        let _ = outline_widget.append_child(&outline_titlebar);

        let outline_header = el("div", "quick-input-header");
        let outline_check_all = el("div", "monaco-custom-toggle monaco-checkbox");
        outline_check_all.set_tab_index(0);
        let _ = outline_check_all.set_attribute("role", "checkbox");
        let _ = outline_check_all.set_attribute("aria-checked", "false");
        let _ = outline_check_all.set_attribute("aria-label", "Toggle all checkboxes");
        set_style(&outline_check_all, "display:none;");
        let _ = outline_header.append_child(&outline_check_all);
        let header_description = el("div", "quick-input-description");
        set_style(&header_description, "display:none;");
        let _ = outline_header.append_child(&header_description);
        let and_message = el("div", "quick-input-and-message");
        let outline_filter = el("div", "quick-input-filter");
        let outline_box = el("div", "quick-input-box");
        let find_input = el("div", "monaco-findInput");
        let outline_inputbox = el("div", "monaco-inputbox idle synthetic-focus");
        let ibwrapper = el("div", "ibwrapper");
        let outline_input: HtmlInputElement = el("input", "input").dyn_into().unwrap();
        outline_input.set_type("text");
        let _ = outline_input.set_attribute("autocorrect", "off");
        let _ = outline_input.set_attribute("autocapitalize", "off");
        let _ = outline_input.set_attribute("spellcheck", "false");
        let _ = outline_input.set_attribute("wrap", "off");
        let _ = outline_input.set_attribute("aria-label", "Type to narrow down results.");
        let _ = outline_input.set_attribute("aria-describedby", "quickInput_message");
        let _ = outline_input.set_attribute("aria-controls", "quickInput_list");
        let _ = outline_input.set_attribute("aria-haspopup", "listbox");
        let _ = outline_input.set_attribute("aria-autocomplete", "list");
        let _ = ibwrapper.append_child(&outline_input);
        let _ = outline_inputbox.append_child(&ibwrapper);
        let _ = find_input.append_child(&outline_inputbox);
        let outline_controls = el("div", "controls");
        let _ = find_input.append_child(&outline_controls);
        let _ = outline_box.append_child(&find_input);
        let _ = outline_filter.append_child(&outline_box);
        let outline_visible_count = el("div", "quick-input-visible-count");
        let _ = outline_visible_count.set_attribute("aria-live", "polite");
        let _ = outline_visible_count.set_attribute("aria-atomic", "true");
        let _ = outline_filter.append_child(&outline_visible_count);
        let outline_count = el("div", "quick-input-count");
        let _ = outline_count.set_attribute("aria-live", "polite");
        set_style(&outline_count, "display:none;");
        let _ = outline_filter.append_child(&outline_count);
        let _ = and_message.append_child(&outline_filter);
        let outline_message = el("div", "quick-input-message");
        let _ = outline_message.set_attribute("id", "quickInput_message");
        set_style(&outline_message, "display:none;");
        let _ = and_message.append_child(&outline_message);
        let _ = outline_header.append_child(&and_message);
        let outline_inline_bar = toolbar_bar("quick-input-inline-action-bar");
        let _ = outline_header.append_child(&outline_inline_bar);
        let outline_ok = el("div", "quick-input-action");
        set_style(&outline_ok, "display:none;");
        let ok_button = el("a", "monaco-button monaco-text-button");
        ok_button.set_tab_index(0);
        let _ = ok_button.set_attribute("role", "button");
        let _ = ok_button.set_attribute("aria-disabled", "false");
        ok_button.set_text_content(Some("OK"));
        let _ = outline_ok.append_child(&ok_button);
        let _ = outline_header.append_child(&outline_ok);
        let outline_custom = el("div", "quick-input-action");
        set_style(&outline_custom, "display:none;");
        let custom_button = el("a", "monaco-button monaco-text-button");
        custom_button.set_tab_index(0);
        let _ = custom_button.set_attribute("role", "button");
        let _ = custom_button.set_attribute("aria-disabled", "false");
        let _ = custom_button.set_attribute("title", "");
        let _ = outline_custom.append_child(&custom_button);
        let _ = outline_header.append_child(&outline_custom);
        let _ = outline_widget.append_child(&outline_header);

        let outline_progress = el("div", "monaco-progress-container quick-input-progress done");
        let _ = outline_progress.set_attribute("role", "progressbar");
        let _ = outline_progress.set_attribute("aria-valuemin", "0");
        let _ = outline_progress.set_attribute("aria-label", "Progress");
        let _ = outline_progress.set_attribute("aria-hidden", "true");
        let progress_bit = el("div", "progress-bit");
        let _ = outline_progress.append_child(&progress_bit);
        let _ = outline_widget.append_child(&outline_progress);
        let html_widget = el("div", "quick-input-html-widget");
        html_widget.set_tab_index(-1);
        let _ = outline_widget.append_child(&html_widget);
        let description1 = el("div", "quick-input-description");
        set_style(&description1, "display:none;");
        let _ = outline_widget.append_child(&description1);
        let outline_list_container = el("div", "quick-input-list");
        let (outline_list, outline_rows) = monaco_list("quickInput_list", "listbox", None);
        let _ = outline_list.set_attribute("id", "quickInput_list");
        let _ = outline_list_container.append_child(&outline_list);
        let _ = outline_widget.append_child(&outline_list_container);
        let _ = root.append_child(&outline_widget);

        // ---- inline message ----
        let message_widget = el("div", "monaco-editor-overlaymessage");
        set_style(&message_widget, "position:absolute;display:none;z-index:10;pointer-events:auto;");
        let message_anchor_top = el("div", "anchor top");
        let message_text = el("div", "message");
        let message_anchor_below = el("div", "anchor below");
        let _ = message_widget.append_child(&message_anchor_top);
        let _ = message_widget.append_child(&message_text);
        let _ = message_widget.append_child(&message_anchor_below);
        let _ = overlay.append_child(&message_widget);

        // ---- marker navigation widget ----
        let marker_root = el("div", "zone-widget");
        set_style(&marker_root, "position:absolute;display:none;z-index:10;pointer-events:auto;");
        let _ = overlay.append_child(&marker_root);
        {
            let emit = emit.clone();
            listen(closures, &marker_root, "click", move |event| {
                let target = event.target();
                let Some(element) = target
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                else { return };
                let link = element.closest("a.filename").ok().flatten();
                if let Some(link) = link {
                    if let Some(index) = link.get_attribute("data-index") {
                        event.prevent_default();
                        emit(&obj(&[
                            ("type", s("markerRelated")),
                            ("row", n(index.parse::<f64>().unwrap_or(0.0))),
                        ]));
                    }
                }
            });
        }

        // ---- events ----
        {
            let emit = emit.clone();
            listen(closures, &close, "click", move |event| {
                event.prevent_default();
                emit(&obj(&[("type", s("gotoPeekClose"))]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &title, "click", move |event| {
                let event: MouseEvent = event.dyn_into().unwrap();
                emit(&obj(&[
                    ("type", s("gotoPeekTitle")),
                    ("ctrl", b(event.ctrl_key())),
                    ("meta", b(event.meta_key())),
                    ("alt", b(event.alt_key())),
                ]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &tree_list, "keydown", move |event| {
                key_event(&emit, "gotoPeekKey", &event);
            });
        }
        {
            let emit = emit.clone();
            let rows = tree_rows.clone();
            listen(closures, &tree_rows, "mousedown", move |event| {
                let mouse: MouseEvent = event.clone().dyn_into().unwrap();
                let Some(row) = row_index(&event, &rows) else {
                    return;
                };
                emit(&obj(&[
                    ("type", s("gotoPeekRow")),
                    ("row", n(row as f64)),
                    ("detail", n(mouse.detail() as f64)),
                    ("button", n(mouse.button() as f64)),
                    ("ctrl", b(mouse.ctrl_key())),
                    ("meta", b(mouse.meta_key())),
                    ("alt", b(mouse.alt_key())),
                ]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &sash, "mousedown", move |event| {
                let mouse: MouseEvent = event.dyn_into().unwrap();
                emit(&obj(&[
                    ("type", s("gotoPeekSash")),
                    ("phase", s("start")),
                    ("x", n(mouse.client_x() as f64)),
                ]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &resize_sash, "mousedown", move |event| {
                let mouse: MouseEvent = event.dyn_into().unwrap();
                emit(&obj(&[
                    ("type", s("gotoPeekResizeSash")),
                    ("y", n(mouse.client_y() as f64)),
                ]));
            });
        }
        {
            let emit = emit.clone();
            let input = outline_input.clone();
            listen(closures, &outline_input, "input", move |_event| {
                emit(&obj(&[
                    ("type", s("quickInputInput")),
                    ("value", s(&input.value())),
                ]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &outline_input, "keydown", move |event| {
                key_event(&emit, "quickInputKey", &event);
            });
        }
        {
            // Enter/Space on the input-box toggle activates it.
            let emit = emit.clone();
            listen(closures, &outline_widget, "keydown", move |event: Event| {
                let key_event: KeyboardEvent = event.clone().dyn_into().unwrap();
                if key_event.key() != "Enter" && key_event.key() != " " {
                    return;
                }
                let target = event
                    .target()
                    .and_then(|target| target.dyn_into::<web_sys::Element>().ok());
                let Some(element) = target.and_then(|target| {
                    target.closest(".monaco-custom-toggle").ok().flatten()
                }) else {
                    return;
                };
                if element.closest("[data-qi-button]").ok().flatten().is_none() {
                    return;
                }
                event.prevent_default();
                emit(&obj(&[
                    ("type", s("quickInputButton")),
                    ("group", s("input")),
                    ("button", n(0.0)),
                ]));
            });
        }
        {
            let emit = emit.clone();
            listen(closures, &outline_input, "blur", move |_event| {
                emit(&obj(&[("type", s("quickInputBlur"))]));
            });
        }
        {
            // Row and button gestures, delegated: rows and their
            // buttons are rebuilt on every sync.
            let emit = emit.clone();
            let rows = outline_rows.clone();
            listen(closures, &outline_rows, "mousedown", move |event| {
                let mouse: MouseEvent = event.clone().dyn_into().unwrap();
                if let Some(button) = closest_data(&event, "data-qi-item-button") {
                    event.prevent_default();
                    event.stop_propagation();
                    emit(&obj(&[
                        ("type", s("quickInputItemButton")),
                        ("row", n(button.0 as f64)),
                        ("button", n(button.1 as f64)),
                        ("ctrl", b(mouse.ctrl_key())),
                        ("meta", b(mouse.meta_key())),
                        ("alt", b(mouse.alt_key())),
                        ("shift", b(mouse.shift_key())),
                    ]));
                    return;
                }
                let Some(row) = row_index(&event, &rows) else {
                    return;
                };
                event.prevent_default();
                emit(&obj(&[
                    ("type", s("quickInputRow")),
                    ("row", n(row as f64)),
                    ("detail", n(mouse.detail() as f64)),
                    ("button", n(mouse.button() as f64)),
                    ("ctrl", b(mouse.ctrl_key())),
                    ("meta", b(mouse.meta_key())),
                    ("alt", b(mouse.alt_key())),
                    ("shift", b(mouse.shift_key())),
                ]));
            });
        }
        {
            let emit = emit.clone();
            let rows = outline_rows.clone();
            listen(closures, &outline_rows, "mousemove", move |event| {
                let Some(row) = row_index(&event, &rows) else {
                    return;
                };
                emit(&obj(&[
                    ("type", s("quickInputHover")),
                    ("row", n(row as f64)),
                ]));
            });
        }
        {
            // Header/title/input buttons and the OK button.
            let emit = emit.clone();
            let widget = outline_widget.clone();
            listen(closures, &outline_widget, "mousedown", move |event| {
                let mouse: MouseEvent = event.clone().dyn_into().unwrap();
                if let Some((group, index)) = closest_group(&event) {
                    event.prevent_default();
                    emit(&obj(&[
                        ("type", s("quickInputButton")),
                        ("group", s(&group)),
                        ("button", n(index as f64)),
                        ("ctrl", b(mouse.ctrl_key())),
                        ("meta", b(mouse.meta_key())),
                        ("alt", b(mouse.alt_key())),
                        ("shift", b(mouse.shift_key())),
                    ]));
                    return;
                }
                let _ = &widget;
            });
        }

        GotoWidgetDom {
            zone,
            container,
            head,
            title,
            filename,
            dirname,
            meta,
            body,
            messages,
            split,
            preview_view,
            sash,
            resize_sash,
            tree_view,
            tree,
            tree_list,
            tree_rows,
            outline_widget,
            outline_titlebar,
            outline_title,
            outline_left_bar,
            outline_right_bar,
            outline_check_all,
            outline_input,
            outline_inputbox,
            outline_controls,
            outline_visible_count,
            outline_count,
            outline_message,
            outline_inline_bar,
            outline_ok,
            outline_custom,
            outline_progress,
            outline_list_container,
            outline_list,
            outline_rows,
            outline_session: 0,
            message_widget,
            message_text,
            message_anchor_top,
            message_anchor_below,
            marker_root,
        }
    }

    pub fn focus_peek_tree(&self) {
        let _ = self.tree_list.focus();
    }

    pub fn focus_outline_input(&self) {
        let _ = self.outline_input.focus();
    }

    /// Focus the input-box toggle button (the go-to-offset
    /// zero-based toggle keeps focus after a click, as Monaco's
    /// custom toggle does).
    pub fn focus_quick_input_button(&self) {
        if let Some(button) = self
            .outline_inputbox
            .query_selector(".monaco-custom-toggle")
            .ok()
            .flatten()
            .and_then(|el| el.dyn_into::<HtmlElement>().ok())
        {
            let _ = button.focus();
        }
    }

    pub fn sync(&mut self, sync: &GotoSync) {
        self.sync_peek(&sync.peek);
        self.sync_outline(&sync.outline);
        self.sync_message(&sync.message);
        self.sync_marker(&sync.marker);
    }

    fn sync_marker(&mut self, marker: &MarkerSync) {
        if !marker.visible {
            set_style(
                &self.marker_root,
                "position:absolute;display:none;z-index:10;pointer-events:auto;",
            );
            self.marker_root.set_inner_html("");
            return;
        }
        set_style(
            &self.marker_root,
            &format!(
                "position:absolute;z-index:10;pointer-events:auto;top:{}px;left:{}px;width:{}px;height:{}px;",
                marker.top, marker.left, marker.width, marker.height
            ),
        );
        self.marker_root.set_inner_html("");
        let container = el(
            "div",
            if marker.stale {
                "zone-widget-container peekview-widget marker-widget-container stale"
            } else {
                "zone-widget-container peekview-widget marker-widget-container"
            },
        );
        set_style(
            &container,
            &format!(
                "position:relative;top:{}px;height:{}px;border-top:1px solid {};border-bottom:1px solid {};",
                marker.container_top, marker.container_height,
                marker.header_background, marker.header_background
            ),
        );
        // Peek head: severity icon, filename, "N of M problems".
        let head = el("div", "head");
        set_style(
            &head,
            &format!(
                "background:{};height:22px;display:flex;align-items:center;",
                marker.header_background
            ),
        );
        let icon = el("span", &marker.icon_class);
        let _ = head.append_child(&icon);
        let title = el("div", "peekview-title");
        let filename = el("span", "filename");
        filename.set_text_content(Some(&marker.title));
        let detail = el("span", "meta");
        detail.set_text_content(Some(&marker.detail));
        let _ = title.append_child(&filename);
        let _ = title.append_child(&detail);
        let _ = head.append_child(&title);
        let _ = container.append_child(&head);
        // Body.
        let body = el("div", "body");
        set_style(
            &body,
            &format!(
                "background:{};height:{}px;",
                marker.background,
                (marker.container_height - 22.0).max(0.0)
            ),
        );
        let widget = el(
            "div",
            if marker.stale { "marker-widget stale" } else { "marker-widget" },
        );
        let _ = widget.set_attribute("tabindex", "0");
        let _ = widget.set_attribute("role", "tooltip");
        let widget_container = el("div", "container");
        let description = el("div", "descriptioncontainer");
        let message = el("div", "message");
        let _ = message.set_attribute("aria-live", "assertive");
        let _ = message.set_attribute("role", "alert");
        let _ = message.set_attribute("aria-label", &marker.aria_label);
        set_style(
            &message,
            &format!(
                "font-size:{}px;line-height:{}px;",
                marker.font_size, marker.line_height
            ),
        );
        for line in marker.message.split('\n') {
            let line_element = el("div", "");
            line_element.set_text_content(Some(line));
            let _ = message.append_child(&line_element);
        }
        if !marker.source.is_empty() || !marker.code_value.is_empty() {
            let details = el("div", "details");
            if !marker.source.is_empty() {
                let source = el("span", "source");
                source.set_text_content(Some(&marker.source));
                let _ = details.append_child(&source);
            }
            if !marker.code_value.is_empty() {
                if marker.code_href.is_empty() {
                    let code = el("span", "code");
                    code.set_text_content(Some(&format!("({})", marker.code_value)));
                    let _ = details.append_child(&code);
                } else {
                    let code = el("a", "code-link");
                    let _ = code.set_attribute("href", &marker.code_href);
                    code.set_text_content(Some(&format!("({})", marker.code_value)));
                    let _ = details.append_child(&code);
                }
            }
            let _ = message.append_child(&details);
        }
        let _ = description.append_child(&message);
        if !marker.related.is_empty() {
            let related_block = el("div", "related-info");
            set_style(
                &related_block,
                &format!(
                    "padding-top:{}px;",
                    (marker.line_height * 0.66).floor()
                ),
            );
            for (index, related) in marker.related.iter().enumerate() {
                let row = el("div", "");
                let link = el("a", "filename");
                let _ = link.set_attribute("title", &related.title);
                let _ = link.set_attribute("data-index", &index.to_string());
                set_style(&link, "cursor:pointer;");
                link.set_text_content(Some(&related.label));
                let text = el("span", "");
                text.set_text_content(Some(&related.message));
                let _ = row.append_child(&link);
                let _ = row.append_child(&text);
                let _ = related_block.append_child(&row);
            }
            let _ = description.append_child(&related_block);
        }
        let _ = widget_container.append_child(&description);
        let _ = widget.append_child(&widget_container);
        let _ = body.append_child(&widget);
        let _ = container.append_child(&body);
        let _ = self.marker_root.append_child(&container);
    }

    fn sync_peek(&mut self, peek: &PeekSync) {
        if !peek.visible {
            set_style(&self.zone, "position:absolute;display:none;z-index:10;pointer-events:auto;");
            return;
        }
        set_style(
            &self.zone,
            &format!(
                "position:absolute;z-index:10;pointer-events:auto;top:{}px;left:{}px;width:{}px;height:{}px;",
                peek.top, peek.left, peek.width, peek.height
            ),
        );
        let mut container_class =
            "zone-widget-container peekview-widget reference-zone-widget".to_string();
        if peek.results_loaded {
            container_class.push_str(" results-loaded");
        }
        self.container.set_class_name(&container_class);
        let border = if peek.border.is_empty() {
            String::new()
        } else {
            format!("border-color:{};", peek.border)
        };
        set_style(
            &self.container,
            &format!(
                "position:relative;top:{}px;height:{}px;{border}",
                peek.container_top, peek.container_height
            ),
        );
        set_style(
            &self.resize_sash,
            &format!("top:{}px;width:{}px;", peek.sash_top, peek.width),
        );
        set_style(
            &self.head,
            &format!(
                "height:{}px;background:{};color:{};",
                peek.head_height, peek.head_background, peek.head_foreground
            ),
        );
        let _ = self
            .title
            .class_list()
            .toggle_with_force("clickable", !peek.filename.is_empty());
        self.filename.set_text_content(Some(&peek.filename));
        let _ = self.filename.set_attribute("title", &peek.filename);
        self.dirname.set_text_content(Some(&peek.dirname));
        self.meta.set_text_content(Some(&peek.meta));
        let body_height = (peek.container_height - peek.head_height).max(0.0);
        set_style(
            &self.body,
            &format!(
                "height:{}px;background:{};border-top-color:{};",
                body_height, peek.body_background, peek.border
            ),
        );
        if peek.empty {
            set_style(&self.messages, "");
            self.messages.set_text_content(Some("No results"));
            set_style(&self.split, "display:none;");
        } else {
            set_style(&self.messages, "display:none;");
            set_style(
                &self.split,
                "position:relative;width:100%;height:100%;",
            );
        }
        set_style(
            &self.preview_view,
            &format!(
                "position:absolute;top:0px;left:0px;width:{}px;height:{}px;",
                peek.preview_width, body_height
            ),
        );
        set_style(
            &self.tree_view,
            &format!(
                "position:absolute;top:0px;left:{}px;width:{}px;height:{}px;",
                peek.preview_width, peek.tree_width, body_height
            ),
        );
        set_style(
            &self.sash,
            &format!(
                "left:{}px;height:{}px;",
                peek.preview_width - 2.0,
                body_height
            ),
        );
        let _ = self
            .tree_list
            .class_list()
            .toggle_with_force("element-focused", peek.tree_focused);
        let _ = self
            .tree_list
            .class_list()
            .toggle_with_force("last-focused", peek.tree_focused);
        set_style(
            &self.tree,
            &format!(
                "height:100%;width:100%;font-family:{};font-size:{}px;",
                peek.font_family, peek.font_size
            ),
        );

        // Rows, rebuilt each sync (the tree is small; Monaco
        // virtualises, recorded as a gap).
        self.tree_rows.set_inner_html("");
        for (index, row) in peek.rows.iter().enumerate() {
            let element = self.peek_row(row);
            set_style(
                &element,
                &format!(
                    "top:{}px;height:23px;line-height:23px;",
                    index as f64 * 23.0
                ),
            );
            let _ = self.tree_rows.append_child(&element);
        }
        set_style(
            &self.tree_rows,
            &format!(
                "transform:translate3d(0px, 0px, 0px);overflow:hidden;contain:strict;height:{}px;",
                peek.rows.len() as f64 * 23.0
            ),
        );
    }

    fn peek_row(&self, row: &PeekRowSync) -> HtmlElement {
        let mut class = "monaco-list-row".to_string();
        if row.selected {
            class.push_str(" selected");
        }
        if row.focused {
            class.push_str(" focused");
        }
        let element = el("div", &class);
        let _ = element.set_attribute("role", "treeitem");
        let _ = element.set_attribute("aria-label", &row.aria_label);
        let _ = element.set_attribute("aria-level", &row.level.to_string());
        let _ = element.set_attribute(
            "aria-selected",
            if row.selected { "true" } else { "false" },
        );
        let tl_row = el("div", "monaco-tl-row");
        let indent = el("div", "monaco-tl-indent");
        if row.level > 1 {
            let guide = el("div", "indent-guide");
            set_style(&guide, "width:16px;");
            let _ = indent.append_child(&guide);
        }
        let twistie = el(
            "div",
            if row.kind == "file" {
                if row.expanded {
                    "monaco-tl-twistie codicon codicon-tree-item-expanded collapsible"
                } else {
                    "monaco-tl-twistie codicon codicon-tree-item-expanded"
                }
            } else {
                "monaco-tl-twistie"
            },
        );
        set_style(&twistie, "padding-left:8px;");
        let contents = el("div", "monaco-tl-contents");
        if row.kind == "file" {
            let _ = element.set_attribute(
                "aria-expanded",
                if row.expanded { "true" } else { "false" },
            );
            let file = el("div", "reference-file");
            let icon_label = el("div", "monaco-icon-label");
            let label_container = el("div", "monaco-icon-label-container");
            let name = el("span", "monaco-icon-name-container");
            let name_link = el("a", "label-name");
            name_link.set_text_content(Some(&row.name));
            let _ = name.append_child(&name_link);
            let description = el("span", "monaco-icon-description-container");
            let description_link = el("a", "label-description");
            description_link.set_text_content(Some(&row.description));
            let _ = description.append_child(&description_link);
            let _ = label_container.append_child(&name);
            let _ = label_container.append_child(&description);
            let _ = icon_label.append_child(&label_container);
            let _ = file.append_child(&icon_label);
            let count = el("div", "count badge");
            count.set_text_content(Some(&row.count.to_string()));
            let _ = file.append_child(&count);
            let _ = contents.append_child(&file);
        } else {
            let reference = el("div", "reference");
            let match_span = el("span", "referenceMatch");
            match_span.set_text_content(Some(&row.before));
            let highlight = el("span", "highlight");
            highlight.set_text_content(Some(&row.highlight));
            let _ = match_span.append_child(&highlight);
            let after = crate::view::document().create_text_node(&row.after);
            let _ = match_span.append_child(&after);
            let _ = reference.append_child(&match_span);
            let _ = contents.append_child(&reference);
        }
        let _ = tl_row.append_child(&indent);
        let _ = tl_row.append_child(&twistie);
        let _ = tl_row.append_child(&contents);
        let _ = element.append_child(&tl_row);
        element
    }

    fn sync_outline(&mut self, outline: &OutlineSync) {
        if !outline.visible {
            set_style(&self.outline_widget, "display:none;");
            return;
        }
        set_style(
            &self.outline_widget,
            &format!(
                "position:absolute;top:0px;left:{}px;width:{}px;z-index:2550;background:{};color:{};border:1px solid {};",
                outline.left, outline.width, outline.background, outline.foreground,
                outline.border
            ),
        );
        // Title bar.
        let show_title = !outline.title.is_empty()
            || !outline.left_buttons.is_empty()
            || !outline.right_buttons.is_empty();
        set_style(
            &self.outline_titlebar,
            if show_title { "" } else { "display:none;" },
        );
        self.outline_title.set_text_content(Some(
            if outline.title.is_empty() {
                "\u{a0}"
            } else {
                &outline.title
            },
        ));
        sync_buttons(&self.outline_left_bar, "left", &outline.left_buttons);
        sync_buttons(&self.outline_right_bar, "right", &outline.right_buttons);
        sync_buttons(&self.outline_inline_bar, "inline", &outline.inline_buttons);
        set_style(
            &self.outline_check_all,
            if outline.show_check_all {
                ""
            } else {
                "display:none;"
            },
        );
        // Input.
        if outline.session != self.outline_session {
            self.outline_session = outline.session;
            self.outline_input.set_value(&outline.value);
            let _ = self.outline_input.set_selection_range(
                outline.selection_start.max(0) as u32,
                outline.selection_end.max(0) as u32,
            );
        } else if self.outline_input.value() != outline.value {
            // A programmatic value change (prefix switch, help
            // accept): apply it with the selection the shell set.
            self.outline_input.set_value(&outline.value);
            let _ = self.outline_input.set_selection_range(
                outline.selection_start.max(0) as u32,
                outline.selection_end.max(0) as u32,
            );
        }
        let _ = self
            .outline_input
            .set_attribute("placeholder", &outline.placeholder);
        let aria = if outline.aria_label.is_empty() {
            "Type to narrow down results."
        } else {
            &outline.aria_label
        };
        let _ = self.outline_input.set_attribute("aria-label", aria);
        let list_aria = if outline.list_aria_label.is_empty() {
            aria
        } else {
            &outline.list_aria_label
        };
        let _ = self.outline_list.set_attribute("aria-label", list_aria);
        let severity_class = match outline.severity.as_str() {
            "info" => " info",
            "warning" => " warning",
            "error" => " error",
            _ => "",
        };
        self.outline_inputbox
            .set_class_name(&format!("monaco-inputbox idle synthetic-focus{severity_class}"));
        set_style(
            &self.outline_inputbox,
            &format!(
                "background:{};color:{};border:1px solid {};",
                outline.input_background, outline.input_foreground, outline.input_border
            ),
        );
        // Input buttons (the offset toggle) in the input box's
        // action bar, as Monaco's find input renders them.
        self.outline_controls.set_inner_html("");
        if let Some(old) = self
            .outline_inputbox
            .query_selector(".monaco-action-bar")
            .ok()
            .flatten()
        {
            old.remove();
        }
        if !outline.input_buttons.is_empty() {
            let bar = el("div", "monaco-action-bar");
            let container = el("ul", "actions-container");
            let _ = container.set_attribute("role", "toolbar");
            for (index, button) in outline.input_buttons.iter().enumerate() {
                let _ = container.append_child(&button_item("input", index, button));
            }
            let _ = bar.append_child(&container);
            let _ = self.outline_inputbox.append_child(&bar);
        }
        // Counts.
        set_style(
            &self.outline_visible_count,
            if outline.visible_count_text.is_empty() {
                "display:none;"
            } else {
                ""
            },
        );
        set_count(&self.outline_visible_count, &outline.visible_count_text);
        set_style(
            &self.outline_count,
            if outline.show_count {
                ""
            } else {
                "display:none;"
            },
        );
        set_count(&self.outline_count, &outline.count_text);
        // Message.
        if outline.message.is_empty() {
            set_style(&self.outline_message, "display:none;");
            self.outline_message.set_text_content(Some(""));
        } else {
            let (color, background, border) = match outline.severity.as_str() {
                "error" => (
                    "var(--vscode-inputValidation-errorForeground)",
                    "var(--vscode-inputValidation-errorBackground)",
                    "var(--vscode-inputValidation-errorBorder)",
                ),
                "warning" => (
                    "var(--vscode-inputValidation-warningForeground)",
                    "var(--vscode-inputValidation-warningBackground)",
                    "var(--vscode-inputValidation-warningBorder)",
                ),
                "info" => (
                    "var(--vscode-inputValidation-infoForeground)",
                    "var(--vscode-inputValidation-infoBackground)",
                    "var(--vscode-inputValidation-infoBorder)",
                ),
                _ => ("", "", ""),
            };
            if color.is_empty() {
                set_style(&self.outline_message, "");
            } else {
                set_style(
                    &self.outline_message,
                    &format!(
                        "color:{color};background-color:{background};border:1px solid {border};margin-bottom:-2px;"
                    ),
                );
            }
            self.outline_message
                .set_text_content(Some(&outline.message));
        }
        set_style(
            &self.outline_ok,
            if outline.show_ok { "" } else { "display:none;" },
        );
        set_style(&self.outline_custom, "display:none;");
        // Progress.
        self.outline_progress.set_class_name(if outline.busy {
            "monaco-progress-container quick-input-progress infinite"
        } else {
            "monaco-progress-container quick-input-progress done"
        });
        if outline.busy {
            let _ = self.outline_progress.remove_attribute("aria-hidden");
        } else {
            let _ = self
                .outline_progress
                .set_attribute("aria-hidden", "true");
        }
        // List.
        set_style(
            &self.outline_list_container,
            if outline.list_visible {
                ""
            } else {
                "display:none;"
            },
        );
        set_style(
            &self.outline_list,
            &format!("height:{}px;", outline.list_height),
        );
        let _ = self.outline_list.class_list().toggle_with_force(
            "element-focused",
            outline.rows.iter().any(|row| row.active),
        );
        self.outline_rows.set_inner_html("");
        let mut active_id = String::new();
        let mut top = -outline.scroll_top;
        for (index, row) in outline.rows.iter().enumerate() {
            let element = self.outline_row(row, index, outline.rows.len());
            if row.active {
                active_id = format!("quickInput_list_{index}");
            }
            let height = if row.height > 0.0 { row.height } else { 22.0 };
            set_style(
                &element,
                &format!("top:{top}px;height:{height}px;line-height:22px;"),
            );
            top += height;
            let _ = self.outline_rows.append_child(&element);
        }
        if active_id.is_empty() {
            let _ = self.outline_input.remove_attribute("aria-activedescendant");
            let _ = self.outline_list.remove_attribute("aria-activedescendant");
        } else {
            if outline.show_active_descendant {
                let _ = self
                    .outline_input
                    .set_attribute("aria-activedescendant", &active_id);
            } else {
                let _ = self.outline_input.remove_attribute("aria-activedescendant");
            }
            let _ = self
                .outline_list
                .set_attribute("aria-activedescendant", &active_id);
        }
        set_style(
            &self.outline_rows,
            &format!(
                "transform:translate3d(0px, 0px, 0px);overflow:hidden;contain:strict;height:{}px;",
                top + outline.scroll_top
            ),
        );
    }

    fn outline_row(&self, row: &OutlineRowSync, index: usize, total: usize) -> HtmlElement {
        let mut class = "monaco-list-row".to_string();
        if row.selected {
            class.push_str(" selected");
        }
        if row.active {
            class.push_str(" focused");
        }
        let element = el("div", &class);
        let _ = element.set_attribute("role", "option");
        let _ = element.set_attribute("data-index", &index.to_string());
        let _ = element.set_attribute(
            "data-last-element",
            if index + 1 == total { "true" } else { "false" },
        );
        let _ = element.set_attribute(
            "data-parity",
            if index % 2 == 0 { "even" } else { "odd" },
        );
        let _ = element.set_attribute("id", &format!("quickInput_list_{index}"));
        let aria = if row.separator.is_empty() {
            row.aria_label.clone()
        } else {
            format!("{}, {}", row.aria_label, row.separator)
        };
        let _ = element.set_attribute("aria-label", &aria);
        let _ = element.set_attribute("aria-level", "1");
        let _ = element.set_attribute("aria-setsize", &total.to_string());
        let _ = element.set_attribute("aria-posinset", &(index + 1).to_string());
        let _ = element.set_attribute("draggable", "false");
        let tl_row = el("div", "monaco-tl-row");
        let indent = el("div", "monaco-tl-indent");
        set_style(&indent, "width:0px;");
        let twistie = el("div", "monaco-tl-twistie");
        set_style(&twistie, "padding-left:8px;");
        let contents = el("div", "monaco-tl-contents");
        let entry = el("div", "quick-input-list-entry");
        if !row.id.is_empty() {
            let _ = entry.set_attribute("data-quick-input-id", &row.id);
        }
        if !row.tooltip.is_empty() {
            let _ = entry.set_attribute("title", &row.tooltip);
        }
        if !row.separator.is_empty() {
            let _ = entry
                .class_list()
                .add_1("quick-input-list-separator-border");
        }
        let label = el("label", "quick-input-list-label");
        let rows = el("div", "quick-input-list-rows");
        let row1 = el("div", "quick-input-list-row");
        let mut icon_class = "monaco-icon-label".to_string();
        if row.deprecated {
            icon_class.push_str(" strikethrough");
        }
        let icon_label = el("div", &icon_class);
        let _ = icon_label.set_attribute("aria-label", "");
        let icon_slot = el("div", "");
        let _ = icon_label.append_child(&icon_slot);
        let container = el("div", "monaco-icon-label-container");
        let name = el("span", "monaco-icon-name-container");
        let link = el("a", "label-name");
        let highlighted = el("span", "monaco-highlighted-label");
        if !row.icon.is_empty() {
            let icon = el(
                "span",
                &format!("codicon {} codicon-colored", row.icon),
            );
            let _ = highlighted.append_child(&icon);
            let _ = highlighted.append_child(
                &web_sys::window()
                    .unwrap()
                    .document()
                    .unwrap()
                    .create_text_node(" "),
            );
        }
        append_parts(&highlighted, &row.label);
        let _ = link.append_child(&highlighted);
        let _ = name.append_child(&link);
        let _ = container.append_child(&name);
        if !row.description.is_empty() {
            let description = el("span", "monaco-icon-description-container");
            let description_link = el("a", "label-description");
            let highlighted = el("span", "monaco-highlighted-label");
            append_parts(&highlighted, &row.description);
            let _ = description_link.append_child(&highlighted);
            let _ = description.append_child(&description_link);
            let _ = container.append_child(&description);
        }
        let _ = icon_label.append_child(&container);
        let _ = row1.append_child(&icon_label);
        // Keybinding chips.
        let keybinding_container = el("div", "quick-input-list-entry-keybinding");
        {
            let keybinding = el("div", "monaco-keybinding");
            let _ = keybinding.set_attribute("custom-hover", "true");
            let _ = keybinding.set_attribute("aria-label", &row.keybinding_aria);
            for (chord_index, chord) in row.keybinding.iter().enumerate() {
                if chord_index > 0 {
                    let separator = el("span", "monaco-keybinding-key-separator");
                    separator.set_text_content(Some(" "));
                    let _ = keybinding.append_child(&separator);
                }
                for (part_index, part) in chord.iter().enumerate() {
                    if part_index > 0 {
                        let separator = el("span", "monaco-keybinding-key-separator");
                        separator.set_text_content(Some("+"));
                        let _ = keybinding.append_child(&separator);
                    }
                    let key = el("span", "monaco-keybinding-key");
                    key.set_text_content(Some(part));
                    let _ = keybinding.append_child(&key);
                }
            }
            let _ = keybinding_container.append_child(&keybinding);
        }
        let _ = row1.append_child(&keybinding_container);
        let _ = rows.append_child(&row1);
        // Detail row.
        let row2 = el("div", "quick-input-list-row");
        let meta = el("div", "quick-input-list-label-meta");
        let detail_label = el("div", "monaco-icon-label");
        if row.detail.is_empty() {
            set_style(&detail_label, "display:none;");
        }
        let detail_container = el("div", "monaco-icon-label-container");
        let detail_name = el("span", "monaco-icon-name-container");
        if !row.detail.is_empty() {
            let detail_link = el("a", "label-name");
            let highlighted = el("span", "monaco-highlighted-label");
            append_parts(&highlighted, &row.detail);
            let _ = detail_link.append_child(&highlighted);
            let _ = detail_name.append_child(&detail_link);
        }
        let _ = detail_container.append_child(&detail_name);
        let _ = detail_label.append_child(&detail_container);
        let _ = meta.append_child(&detail_label);
        let _ = row2.append_child(&meta);
        let _ = rows.append_child(&row2);
        let _ = label.append_child(&rows);
        let _ = entry.append_child(&label);
        let separator = el("div", "quick-input-list-separator");
        if row.separator.is_empty() {
            set_style(&separator, "display:none;");
        } else {
            separator.set_text_content(Some(&row.separator));
        }
        let _ = entry.append_child(&separator);
        // Item buttons.
        let toolbar = toolbar_bar("quick-input-list-entry-action-bar");
        if !row.buttons.is_empty() {
            if let Some(container) = actions_container(&toolbar) {
                for (button_index, button) in row.buttons.iter().enumerate() {
                    let item = button_item("item", button_index, button);
                    let _ = item.set_attribute(
                        "data-qi-item-button",
                        &format!("{index}:{button_index}"),
                    );
                    let _ = container.append_child(&item);
                }
            }
        }
        let _ = entry.append_child(&toolbar);
        let _ = contents.append_child(&entry);
        let _ = tl_row.append_child(&indent);
        let _ = tl_row.append_child(&twistie);
        let _ = tl_row.append_child(&contents);
        let _ = element.append_child(&tl_row);
        element
    }

    fn sync_message(&mut self, message: &MessageSync) {
        if !message.visible {
            set_style(&self.message_widget, "position:absolute;display:none;z-index:10;pointer-events:auto;");
            return;
        }
        set_style(
            &self.message_widget,
            &format!(
                "position:absolute;z-index:10;pointer-events:auto;top:{}px;left:{}px;",
                message.top, message.left
            ),
        );
        let anchor_style = format!("border-bottom-color:{};", message.border);
        set_style(&self.message_anchor_top, &anchor_style);
        set_style(
            &self.message_anchor_below,
            &format!("border-top-color:{};", message.border),
        );
        set_style(
            &self.message_text,
            &format!(
                "background:{};border:1px solid {};color:{};",
                message.background, message.border, message.foreground
            ),
        );
        self.message_text.set_text_content(Some(&message.text));
    }
}

fn append_parts(parent: &HtmlElement, parts: &[OutlinePartSync]) {
    for part in parts {
        if part.highlight {
            let span = el("span", "highlight");
            span.set_text_content(Some(&part.text));
            let _ = parent.append_child(&span);
        } else {
            let text = crate::view::document().create_text_node(&part.text);
            let _ = parent.append_child(&text);
        }
    }
}

/// The index of the `.monaco-list-row` a mouse event landed in.
fn row_index(event: &Event, rows: &HtmlElement) -> Option<usize> {
    let target = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())?;
    let row = target.closest(".monaco-list-row").ok().flatten()?;
    let children = rows.children();
    for index in 0..children.length() {
        if children.item(index).as_ref() == Some(&row) {
            return Some(index as usize);
        }
    }
    None
}

/// A count badge's text (`{0} Results` / `{0} Selected`).
fn set_count(container: &HtmlElement, text: &str) {
    container.set_inner_html("");
    let badge = el("div", "monaco-count-badge");
    badge.set_text_content(Some(text));
    let _ = container.append_child(&badge);
}

/// One action-bar button item for a quick-input button.
fn button_item(group: &str, index: usize, button: &QuickInputButtonSync) -> HtmlElement {
    let item = el("li", "action-item");
    let _ = item.set_attribute("role", "presentation");
    let _ = item.set_attribute("data-qi-button", &format!("{group}:{index}"));
    let class = if button.toggle {
        format!(
            "monaco-custom-toggle codicon {}{}",
            button.icon,
            if button.checked { " checked" } else { "" }
        )
    } else {
        format!("action-label codicon {}", button.icon)
    };
    let label = el(if button.toggle { "div" } else { "a" }, &class);
    let _ = label.set_attribute(
        "role",
        if button.toggle { "checkbox" } else { "button" },
    );
    if button.toggle {
        let _ = label.set_attribute("aria-disabled", "false");
    }
    if button.toggle {
        let _ = label.set_attribute("aria-checked", if button.checked { "true" } else { "false" });
    }
    let _ = label.set_attribute("aria-label", &button.tooltip);
    let _ = label.set_attribute("title", &button.tooltip);
    label.set_tab_index(0);
    let _ = item.append_child(&label);
    item
}

/// Fill a title/header toolbar with buttons.
fn sync_buttons(toolbar: &HtmlElement, group: &str, buttons: &[QuickInputButtonSync]) {
    if let Some(container) = actions_container(toolbar) {
        container.set_inner_html("");
        for (index, button) in buttons.iter().enumerate() {
            let _ = container.append_child(&button_item(group, index, button));
        }
    }
}

/// The `row:button` of the closest item-button ancestor.
fn closest_data(event: &Event, attribute: &str) -> Option<(usize, usize)> {
    let target = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())?;
    let element = target
        .closest(&format!("[{attribute}]"))
        .ok()
        .flatten()?;
    let value = element.get_attribute(attribute)?;
    let (row, button) = value.split_once(':')?;
    Some((row.parse().ok()?, button.parse().ok()?))
}

/// The `group:index` of the closest header-button ancestor.
fn closest_group(event: &Event) -> Option<(String, usize)> {
    let target = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())?;
    let element = target.closest("[data-qi-button]").ok().flatten()?;
    let value = element.get_attribute("data-qi-button")?;
    let (group, index) = value.split_once(':')?;
    Some((group.to_string(), index.parse().ok()?))
}
