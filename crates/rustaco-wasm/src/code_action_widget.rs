//! The code-action widget DOM: the lightbulb content widget
//! (`editor/contrib/codeAction/browser/lightBulbWidget.js`), the code
//! action menu (the platform action widget,
//! `platform/actionWidget/browser/actionWidget.js` and
//! `actionList.js`, inside a context view) and the overlay message
//! (`editor/contrib/message/browser/messageController.js`), in Rust
//! via `web-sys` like the rest of the view.
//!
//! The shell owns the controller state (providers, the action set,
//! focus, timers); this module builds Monaco's DOM structure and
//! classes, syncs it from the state the shell passes, measures and
//! positions it, and reports semantic events
//! (`codeActionLightbulbClick`, `codeActionMenuKey`,
//! `codeActionMenuHover`, `codeActionMenuClick`,
//! `codeActionMenuBar`, `codeActionMenuMouseDown`,
//! `codeActionMenuBlur`, `codeActionMenuWheel`) through the view's
//! event callback. Codicon glyphs are not drawn (the font is
//! milestone 8), the classes match.

use std::cell::Cell;
use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, KeyboardEvent, MouseEvent, WheelEvent};

use crate::view::{b, el, n, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

thread_local! {
    /// Monaco numbers every list it creates (`list_id_N`); the suggest
    /// widget has its own counter, so the numbers are approximate.
    static LIST_COUNTER: Cell<u32> = const { Cell::new(1) };
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct LightBulbSync {
    pub icon_class: String,
    pub title: String,
    /// Position relative to the editor root.
    pub left: f64,
    pub top: f64,
    pub editor_width: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuItemSync {
    /// header | action
    pub kind: String,
    pub label: String,
    pub aria_label: Option<String>,
    pub title: String,
    pub icon_class: Option<String>,
    pub icon_color: Option<String>,
    pub description: Option<String>,
    pub disabled: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuBarSync {
    pub label: String,
    pub aria_label: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuSync {
    pub items: Vec<MenuItemSync>,
    /// The focused row index, or -1.
    pub focused_index: i64,
    pub keyboard_navigation: bool,
    pub mouse_navigation: bool,
    pub scroll_top: f64,
    /// The anchor in page coordinates.
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub anchor_width: f64,
    pub anchor_height: f64,
    pub body_width: f64,
    pub body_height: f64,
    pub action_bar: Vec<MenuBarSync>,
    /// Focus the list (on show, not on every sync).
    pub focus: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MessageSync {
    pub text: String,
    /// Position relative to the editor root.
    pub left: f64,
    pub top: f64,
    pub editor_width: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct CodeActionSync {
    pub lightbulb: Option<LightBulbSync>,
    pub menu: Option<MenuSync>,
    pub message: Option<MessageSync>,
}

fn scrollbar(vertical: bool) -> (HtmlElement, HtmlElement) {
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
    let slider = el("div", "slider");
    let _ = bar.append_child(&slider);
    (bar, slider)
}

pub struct CodeActionWidgetDom {
    emit: Emit,
    lightbulb: HtmlElement,
    context_view: HtmlElement,
    menu_widget: HtmlElement,
    action_list: HtmlElement,
    list: HtmlElement,
    rows: HtmlElement,
    vscroll: HtmlElement,
    vslider: HtmlElement,
    action_bar: HtmlElement,
    message: HtmlElement,
    message_text: HtmlElement,
    list_id: String,
    menu_visible: bool,
}

impl CodeActionWidgetDom {
    pub fn new(
        root: &HtmlElement,
        overlay: &HtmlElement,
        emit: Emit,
        closures: &mut Closures,
    ) -> CodeActionWidgetDom {
        // The lightbulb content widget. Monaco puts it in
        // `.contentWidgets` inside the lines content; the overlay
        // layer is the same place relative to the editor root.
        let lightbulb = el("div", "lightBulbWidget");
        let _ = lightbulb.set_attribute("role", "listbox");
        let _ = lightbulb.set_attribute("widgetid", "LightBulbWidget");
        set_style(
            &lightbulb,
            "position:absolute;display:none;visibility:hidden;pointer-events:auto;",
        );
        let _ = overlay.append_child(&lightbulb);

        // The overlay message (a content widget that may overflow).
        let message = el("div", "monaco-editor-overlaymessage fadeIn below");
        let _ = message.set_attribute("widgetid", "messageoverlay");
        let _ = message.set_attribute("monaco-visible-content-widget", "true");
        set_style(
            &message,
            "position:absolute;display:none;pointer-events:auto;             font-family:-apple-system, BlinkMacSystemFont, \"Segoe WPC\", \"Segoe UI\",              HelveticaNeue-Light, system-ui, Ubuntu, \"Droid Sans\", sans-serif;             font-size:16px;line-height:22px;",
        );
        let anchor_top = el("div", "anchor top");
        let message_text = el("div", "message");
        let anchor_below = el("div", "anchor below");
        let _ = message.append_child(&anchor_top);
        let _ = message.append_child(&message_text);
        let _ = message.append_child(&anchor_below);
        let _ = overlay.append_child(&message);

        // The menu: a context view holding the action widget.
        let list_id = LIST_COUNTER.with(|counter| {
            counter.set(counter.get() + 1);
            format!("list_id_{}", counter.get())
        });
        let context_view = el("div", "context-view monaco-component fixed bottom left");
        set_style(&context_view, "display:none;");
        let _ = context_view.set_attribute("aria-hidden", "true");
        let menu_widget = el("div", "action-widget action-widget-animated");
        let action_list = el("div", "actionList");
        let submenu = el("div", "action-list-submenu-panel action-widget");
        submenu.set_tab_index(-1);
        set_style(&submenu, "display:none;");
        let _ = action_list.append_child(&submenu);
        let list = el(
            "div",
            &format!("monaco-list {list_id} mouse-support selection-none"),
        );
        list.set_tab_index(0);
        let _ = list.set_attribute("role", "listbox");
        let _ = list.set_attribute("aria-label", "Action Widget");
        let _ = list.set_attribute("aria-multiselectable", "true");
        let scrollable = el("div", "monaco-scrollable-element ");
        let _ = scrollable.set_attribute("role", "presentation");
        set_style(&scrollable, "position:relative;overflow:hidden;");
        let rows = el("div", "monaco-list-rows");
        set_style(
            &rows,
            "transform:translate3d(0px, 0px, 0px);overflow:hidden;contain:strict;left:0px;top:0px;",
        );
        let _ = scrollable.append_child(&rows);
        let (hbar, _hslider) = scrollbar(false);
        set_style(
            &hbar,
            "position:absolute;width:0px;height:10px;left:0px;bottom:0px;",
        );
        let _ = scrollable.append_child(&hbar);
        let (vscroll, vslider) = scrollbar(true);
        set_style(
            &vscroll,
            "position:absolute;width:10px;height:0px;right:0px;top:0px;",
        );
        set_style(
            &vslider,
            "position:absolute;top:0px;left:0px;width:10px;transform:translate3d(0px, 0px, 0px);contain:strict;height:0px;",
        );
        let _ = scrollable.append_child(&vscroll);
        let _ = list.append_child(&scrollable);
        let _ = action_list.append_child(&list);
        let _ = menu_widget.append_child(&action_list);
        let action_bar = el("div", "action-widget-action-bar");
        let _ = menu_widget.append_child(&action_bar);
        let _ = context_view.append_child(&menu_widget);
        let block = el("div", "context-view-block");
        let _ = context_view.append_child(&block);
        let _ = root.append_child(&context_view);

        let dom = CodeActionWidgetDom {
            emit,
            lightbulb,
            context_view,
            menu_widget,
            action_list,
            list,
            rows,
            vscroll,
            vslider,
            action_bar,
            message,
            message_text,
            list_id,
            menu_visible: false,
        };
        dom.bind(closures);
        dom
    }

    fn bind(&self, closures: &mut Closures) {
        // Lightbulb mouse down: open the menu without losing focus.
        let target: web_sys::EventTarget = self.lightbulb.clone().into();
        let emit = self.emit.clone();
        let lightbulb = self.lightbulb.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let mouse: MouseEvent = e.clone().dyn_into().unwrap();
            e.prevent_default();
            e.stop_propagation();
            let rect = lightbulb.get_bounding_client_rect();
            let window = web_sys::window().unwrap();
            emit(&obj(&[
                ("type", s("codeActionLightbulbClick")),
                ("x", n(mouse.client_x() as f64 + window.scroll_x().unwrap_or(0.0))),
                ("y", n(rect.top() + window.scroll_y().unwrap_or(0.0))),
                ("height", n(rect.height())),
            ]));
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
        closures.push((target, "mousedown".to_string(), closure));

        // Menu keys go to the shell, which owns focus and selection.
        let target: web_sys::EventTarget = self.context_view.clone().into();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let key: KeyboardEvent = e.clone().dyn_into().unwrap();
            let handled = emit(&obj(&[
                ("type", s("codeActionMenuKey")),
                ("key", s(&key.key())),
                ("code", s(&key.code())),
                ("ctrl", b(key.ctrl_key())),
                ("meta", b(key.meta_key())),
                ("shift", b(key.shift_key())),
                ("alt", b(key.alt_key())),
            ]));
            if handled.as_bool() == Some(true) {
                e.prevent_default();
                e.stop_propagation();
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
        closures.push((target, "keydown".to_string(), closure));

        // Row hover and click, by delegation on the rows.
        for (kind, event_type) in [
            ("mousemove", "codeActionMenuHover"),
            ("click", "codeActionMenuClick"),
        ] {
            let target: web_sys::EventTarget = self.rows.clone().into();
            let emit = self.emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let mouse: MouseEvent = e.clone().dyn_into().unwrap();
                let index = e
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                    .and_then(|element| element.closest(".monaco-list-row").ok().flatten())
                    .and_then(|row| row.get_attribute("data-index"))
                    .and_then(|value| value.parse::<f64>().ok());
                if let Some(index) = index {
                    emit(&obj(&[
                        ("type", s(event_type)),
                        ("index", n(index)),
                        ("movementX", n(mouse.movement_x() as f64)),
                        ("movementY", n(mouse.movement_y() as f64)),
                    ]));
                }
            }) as Box<dyn FnMut(Event)>);
            let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            closures.push((target, kind.to_string(), closure));
        }

        // Mouse down in the menu does not move focus off the list.
        for element in [&self.rows, &self.action_bar] {
            let target: web_sys::EventTarget = element.clone().into();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                e.prevent_default();
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
            closures.push((target, "mousedown".to_string(), closure));
        }

        // Action-bar clicks, by delegation.
        let target: web_sys::EventTarget = self.action_bar.clone().into();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let index = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                .and_then(|element| element.closest(".action-label").ok().flatten())
                .and_then(|label| label.get_attribute("data-bar-index"))
                .and_then(|value| value.parse::<f64>().ok());
            if let Some(index) = index {
                e.prevent_default();
                e.stop_propagation();
                emit(&obj(&[
                    ("type", s("codeActionMenuBar")),
                    ("index", n(index)),
                ]));
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
        closures.push((target, "click".to_string(), closure));

        // Mouse down inside the widget suppresses the blur hide; a
        // blur out of the widget asks the shell to hide it.
        let target: web_sys::EventTarget = self.menu_widget.clone().into();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |_e: Event| {
            emit(&obj(&[("type", s("codeActionMenuMouseDown"))]));
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
        closures.push((target, "mousedown".to_string(), closure));

        let target: web_sys::EventTarget = self.context_view.clone().into();
        let emit = self.emit.clone();
        let context_view = self.context_view.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let related = e
                .dyn_into::<web_sys::FocusEvent>()
                .ok()
                .and_then(|focus| focus.related_target())
                .and_then(|t| t.dyn_into::<web_sys::Node>().ok());
            let inside = related
                .map(|node| context_view.contains(Some(&node)))
                .unwrap_or(false);
            if !inside {
                emit(&obj(&[("type", s("codeActionMenuBlur"))]));
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("focusout", closure.as_ref().unchecked_ref());
        closures.push((target, "focusout".to_string(), closure));

        // Wheel over the list scrolls it (the shell keeps the offset).
        let target: web_sys::EventTarget = self.list.clone().into();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let wheel: WheelEvent = e.clone().dyn_into().unwrap();
            e.prevent_default();
            emit(&obj(&[
                ("type", s("codeActionMenuWheel")),
                ("deltaY", n(wheel.delta_y())),
            ]));
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("wheel", closure.as_ref().unchecked_ref());
        closures.push((target, "wheel".to_string(), closure));
    }

    /// Syncs the three widgets; returns the menu placement as JSON
    /// (`{left, top, width, height}` in page coordinates, or `{}`).
    pub fn sync(&mut self, sync: &CodeActionSync) -> String {
        self.sync_lightbulb(sync.lightbulb.as_ref());
        self.sync_message(sync.message.as_ref());
        match &sync.menu {
            Some(menu) => self.sync_menu(menu),
            None => {
                if self.menu_visible {
                    self.menu_visible = false;
                    set_style(&self.context_view, "display:none;");
                    let _ = self.context_view.set_attribute("aria-hidden", "true");
                    self.rows.set_inner_html("");
                    self.action_bar.set_inner_html("");
                }
                "{}".to_string()
            }
        }
    }

    fn sync_lightbulb(&self, lightbulb: Option<&LightBulbSync>) {
        match lightbulb {
            Some(lightbulb) => {
                self.lightbulb
                    .set_class_name(&format!("lightBulbWidget {}", lightbulb.icon_class));
                self.lightbulb.set_title(&lightbulb.title);
                let _ = self
                    .lightbulb
                    .set_attribute("monaco-visible-content-widget", "true");
                // Monaco's content-widget layout: absolute, at most the
                // editor width less the margin the widget sits in.
                set_style(
                    &self.lightbulb,
                    &format!(
                        "position:absolute;display:block;visibility:inherit;pointer-events:auto;\
                         max-width:{}px;top:{}px;left:{}px;",
                        (lightbulb.editor_width - 68.0).max(0.0),
                        lightbulb.top,
                        lightbulb.left
                    ),
                );
            }
            None => {
                self.lightbulb.set_class_name("lightBulbWidget");
                self.lightbulb.remove_attribute("title").ok();
                self.lightbulb
                    .remove_attribute("monaco-visible-content-widget")
                    .ok();
                set_style(
                    &self.lightbulb,
                    "position:absolute;display:none;visibility:hidden;pointer-events:auto;",
                );
            }
        }
    }

    fn sync_message(&self, message: Option<&MessageSync>) {
        match message {
            Some(message) => {
                self.message.set_class_name("monaco-editor-overlaymessage fadeIn below");
                self.message_text.set_text_content(Some(&message.text));
                set_style(
                    &self.message,
                    &format!(
                        "margin-left:-6px;position:absolute;display:block;visibility:inherit;\
                         pointer-events:auto;font-family:-apple-system, BlinkMacSystemFont, \
                         \"Segoe WPC\", \"Segoe UI\", HelveticaNeue-Light, system-ui, Ubuntu, \
                         \"Droid Sans\", sans-serif;font-size:16px;line-height:22px;\
                         max-width:{}px;top:{}px;left:{}px;",
                        message.editor_width, message.top, message.left
                    ),
                );
            }
            None => {
                set_style(&self.message, "position:absolute;display:none;pointer-events:auto;");
            }
        }
    }

    fn sync_menu(&mut self, menu: &MenuSync) -> String {
        let showing = !self.menu_visible;
        self.menu_visible = true;
        // A fresh list id for each showing, as Monaco creates a list.
        if showing {
            self.list_id = LIST_COUNTER.with(|counter| {
                counter.set(counter.get() + 1);
                format!("list_id_{}", counter.get())
            });
        }
        let action_count = menu.items.iter().filter(|item| item.kind == "action").count();
        self.rows.set_inner_html("");
        let mut pos_in_set = 0usize;
        for (index, item) in menu.items.iter().enumerate() {
            let focused = index as i64 == menu.focused_index;
            let parity = if index % 2 == 0 { "even" } else { "odd" };
            let last = index + 1 == menu.items.len();
            let row = if item.kind == "header" {
                let row = el("div", "monaco-list-row group-header");
                let _ = row.set_attribute("role", "separator");
                let text = el("span", "");
                text.set_text_content(Some(&item.label));
                let _ = row.append_child(&text);
                row
            } else {
                pos_in_set += 1;
                let mut class = "monaco-list-row action".to_string();
                if focused {
                    class.push_str(" focused");
                }
                if item.disabled {
                    class.push_str(" option-disabled");
                }
                let row = el("div", &class);
                let _ = row.set_attribute("role", "option");
                if let Some(aria_label) = &item.aria_label {
                    let _ = row.set_attribute("aria-label", aria_label);
                }
                if item.disabled {
                    let _ = row.set_attribute("aria-disabled", "true");
                }
                row.set_title(&item.title);
                let icon = el(
                    "div",
                    item.icon_class
                        .as_deref()
                        .unwrap_or("codicon codicon-light-bulb"),
                );
                let _ = icon.set_attribute("aria-hidden", "true");
                if let Some(color) = &item.icon_color {
                    set_style(&icon, &format!("color:{color};"));
                }
                let _ = row.append_child(&icon);
                let label_icon = el("span", "action-list-label-icon");
                let _ = label_icon.set_attribute("aria-hidden", "true");
                set_style(&label_icon, "display:none;");
                let _ = row.append_child(&label_icon);
                let text = el("span", "title");
                text.set_text_content(Some(&item.label.replace(['\r', '\n'], " ")));
                let _ = row.append_child(&text);
                for class in ["action-item-badge", "action-item-additional-badges"] {
                    let badge = el("span", class);
                    let _ = badge.set_attribute("aria-hidden", "true");
                    set_style(&badge, "display:none;");
                    let _ = row.append_child(&badge);
                }
                let description = el("span", "description");
                match &item.description {
                    Some(description_text) => {
                        description.set_text_content(Some(description_text));
                        set_style(&description, "display:inline;letter-spacing:0.5px;");
                    }
                    None => set_style(&description, "display:none;"),
                }
                let _ = row.append_child(&description);
                for class in ["group-title", "detail"] {
                    let span = el("span", class);
                    set_style(&span, "display:none;");
                    let _ = row.append_child(&span);
                }
                let keybinding = el("div", "monaco-keybinding");
                let _ = keybinding.set_attribute("custom-hover", "true");
                let _ = row.append_child(&keybinding);
                let toolbar = el("div", "action-list-item-toolbar");
                let _ = row.append_child(&toolbar);
                let indicator = el("div", "action-list-submenu-indicator");
                let _ = indicator.set_attribute("aria-hidden", "true");
                set_style(&indicator, "display:none;");
                let _ = row.append_child(&indicator);
                let toggle = el("div", "action-list-item-inline-toggle");
                set_style(&toggle, "display:none;");
                let _ = row.append_child(&toggle);
                row
            };
            let _ = row.set_attribute("data-index", &index.to_string());
            let _ = row.set_attribute("data-last-element", if last { "true" } else { "false" });
            let _ = row.set_attribute("data-parity", parity);
            let _ = row.set_attribute("aria-setsize", &action_count.to_string());
            let _ = row.set_attribute(
                "aria-posinset",
                &pos_in_set.max(1).to_string(),
            );
            row.set_id(&format!("{}_{}", self.list_id, index));
            let _ = row.set_attribute("draggable", "false");
            set_style(
                &row,
                &format!(
                    "top:{}px;height:24px;line-height:24px;",
                    index * 24
                ),
            );
            let _ = self.rows.append_child(&row);
        }
        // The list element: focus and keyboard-navigation classes.
        let mut list_class = format!(
            "monaco-list {} mouse-support selection-none",
            self.list_id
        );
        if menu.focused_index >= 0 {
            list_class.push_str(" element-focused");
        }
        if menu.keyboard_navigation {
            list_class.push_str(" keyboard-navigation");
        }
        if menu.mouse_navigation {
            list_class.push_str(" mouse-navigation");
        }
        self.list.set_class_name(&list_class);
        if menu.focused_index >= 0 {
            let _ = self.list.set_attribute(
                "aria-activedescendant",
                &format!("{}_{}", self.list_id, menu.focused_index),
            );
        } else {
            self.list.remove_attribute("aria-activedescendant").ok();
        }
        // The action bar (documentation and show/hide disabled).
        self.action_bar.set_inner_html("");
        set_style(
            &self.action_bar,
            if menu.action_bar.is_empty() { "display:none;" } else { "" },
        );
        if !menu.action_bar.is_empty() {
            let bar = el("div", "monaco-action-bar");
            let container = el("ul", "actions-container");
            let _ = container.set_attribute("role", "toolbar");
            for (index, action) in menu.action_bar.iter().enumerate() {
                let item = el("li", "action-item");
                let _ = item.set_attribute("role", "presentation");
                let _ = item.set_attribute("custom-hover", "true");
                let label = el("a", "action-label");
                let _ = label.set_attribute("role", "button");
                let _ = label.set_attribute("aria-label", &action.aria_label);
                label.set_tab_index(0);
                let _ = label.set_attribute("data-bar-index", &index.to_string());
                label.set_text_content(Some(&action.label));
                let _ = item.append_child(&label);
                let _ = container.append_child(&item);
            }
            let _ = bar.append_child(&container);
            let _ = self.action_bar.append_child(&bar);
        }
        // Layout: the list height is the rows' height, capped as
        // `ActionList.computeHeight` caps it; the width is the widest
        // row, at least the action bar's.
        let rows_height = menu.items.len() as f64 * 24.0;
        self.context_view
            .set_class_name("context-view monaco-component fixed bottom left");
        self.context_view.remove_attribute("aria-hidden").ok();
        set_style(
            &self.context_view,
            &format!(
                "top:{}px;left:{}px;z-index:2575;position:fixed;width:initial;",
                menu.anchor_y, menu.anchor_x
            ),
        );
        set_style(&self.action_list, &format!("height:{rows_height}px;"));
        set_style(
            &self.rows,
            &format!(
                "transform:translate3d(0px, {}px, 0px);overflow:hidden;contain:strict;\
                 height:{rows_height}px;left:0px;top:0px;",
                -menu.scroll_top
            ),
        );
        let available = menu.body_height - menu.anchor_y - 10.0;
        let max_height = available
            .max(72.0)
            .min((menu.body_height * 0.6).floor());
        let list_height = rows_height.min(max_height);
        set_style(&self.action_list, &format!("height:{list_height}px;"));
        // Measure the rows at their natural width.
        let mut width = 0.0f64;
        let children = self.rows.children();
        for index in 0..children.length() {
            if let Some(row) = children.item(index) {
                if let Ok(row) = row.dyn_into::<HtmlElement>() {
                    row.style().set_property("width", "auto").ok();
                    width = width.max(row.get_bounding_client_rect().width());
                    row.style().remove_property("width").ok();
                }
            }
        }
        // Monaco takes the action bar's `offsetWidth` as the minimum.
        self.menu_widget.style().remove_property("width").ok();
        let bar_width = if menu.action_bar.is_empty() {
            0.0
        } else {
            self.action_bar.offset_width() as f64
        };
        width = width.max(bar_width);
        set_style(&self.menu_widget, &format!("width:{width}px;"));
        // The vertical scrollbar, when the list scrolls.
        if rows_height > list_height && list_height > 0.0 {
            self.vscroll.set_class_name("scrollbar vertical");
            set_style(
                &self.vscroll,
                &format!(
                    "position:absolute;width:10px;height:{list_height}px;right:0px;top:0px;"
                ),
            );
            let slider_height = (list_height * list_height / rows_height).max(20.0);
            let slider_top = menu.scroll_top / rows_height * list_height;
            set_style(
                &self.vslider,
                &format!(
                    "position:absolute;top:0px;left:0px;width:10px;\
                     transform:translate3d(0px, {slider_top}px, 0px);contain:strict;\
                     height:{slider_height}px;"
                ),
            );
        } else {
            self.vscroll.set_class_name("invisible scrollbar vertical");
            set_style(
                &self.vscroll,
                "position:absolute;width:10px;height:0px;right:0px;top:0px;",
            );
        }
        // Flip above the anchor when it does not fit below and there
        // is more room above (the context view's layout).
        let widget_rect = self.menu_widget.get_bounding_client_rect();
        // A point anchor is treated as a 2px tall block.
        let anchor_height = if menu.anchor_height == 0.0 { 2.0 } else { menu.anchor_height };
        let mut top = menu.anchor_y + anchor_height;
        let mut left = menu.anchor_x;
        let mut vertical = "bottom";
        if top + widget_rect.height() > menu.body_height
            && menu.anchor_y > menu.body_height - top
        {
            top = (menu.anchor_y - widget_rect.height()).max(0.0);
            vertical = "top";
        }
        let mut horizontal = "left";
        if left + widget_rect.width() > menu.body_width {
            left = (menu.anchor_x + menu.anchor_width - widget_rect.width()).max(0.0);
            horizontal = "right";
        }
        self.context_view.set_class_name(&format!(
            "context-view monaco-component fixed {vertical} {horizontal}"
        ));
        set_style(
            &self.context_view,
            &format!(
                "top:{top}px;left:{left}px;z-index:2575;position:fixed;width:initial;"
            ),
        );
        if menu.focus {
            let _ = self.list.focus();
        }
        let rect = self.menu_widget.get_bounding_client_rect();
        let window = web_sys::window().unwrap();
        serde_json::json!({
            "left": rect.left() + window.scroll_x().unwrap_or(0.0),
            "top": rect.top() + window.scroll_y().unwrap_or(0.0),
            "width": rect.width(),
            "height": rect.height(),
            "listHeight": list_height,
        })
        .to_string()
    }

}
