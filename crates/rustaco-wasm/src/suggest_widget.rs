//! The suggest widget DOM (`editor/contrib/suggest/browser/suggestWidget.js`
//! with `suggestWidgetRenderer.js`, `suggestWidgetDetails.js` and
//! `suggestWidgetStatus.js`, over the base list, icon label, action bar,
//! sash and scrollbar), in Rust via `web-sys` like the rest of the view.
//! The shell owns the session state (providers, filtering, selection,
//! layout); this module builds Monaco's DOM structure and classes, syncs
//! it from the state the shell passes, and reports semantic events
//! (`suggestSelect`, `suggestToggleDetails`, `suggestStatus`,
//! `suggestDetailsClose`, `suggestDetailsKey`, `suggestScroll`,
//! `suggestResize`) through the view's event callback.
//!
//! The list renders the visible rows only, as Monaco's list does.
//! Markdown documentation is shown as plain text (the markdown renderer
//! is milestone 8, pinned); codicon glyphs are not drawn (the font is
//! milestone 8), the classes match.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, KeyboardEvent, MouseEvent, WheelEvent};

use crate::view::{b, el, n, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct SuggestItemSync {
    pub label: String,
    pub icon_class: String,
    pub deprecated: bool,
    pub string_label: bool,
    pub signature: String,
    pub details_label: String,
    pub can_expand: bool,
    pub highlights: Vec<(usize, usize)>,
    pub aria_label: String,
    pub color: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct SuggestStatusSync {
    pub title: String,
    pub aria_label: String,
    pub action: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct SuggestDetailsSync {
    pub detail: String,
    pub documentation: String,
    pub documentation_is_markdown: bool,
    /// Pinned markdown HTML for the documentation, when markdown.
    pub documentation_html: String,
    pub loading: bool,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct SuggestSync {
    /// hidden | loading | empty | open | frozen | details
    pub state: String,
    pub visible_class: bool,
    pub message: String,
    pub items: Vec<SuggestItemSync>,
    pub focused_index: i64,
    pub show_icons: bool,
    pub show_status_bar: bool,
    pub show_inline_details: bool,
    pub fit_width_to_details: bool,
    pub details_visible: bool,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub item_height: f64,
    pub font_size: f64,
    pub font_family: String,
    pub font_weight: String,
    pub letter_spacing: f64,
    pub scroll_top: f64,
    pub max_width: f64,
    pub status_left: Vec<SuggestStatusSync>,
    pub status_right: Vec<SuggestStatusSync>,
    pub details: Option<SuggestDetailsSync>,
    /// Sashes enabled: [north, east, south, west].
    pub sashes: [bool; 4],
    pub details_sashes: [bool; 4],
}

thread_local! {
    static LIST_COUNTER: Cell<u32> = const { Cell::new(0) };
}

pub struct SuggestWidgetDom {
    root: HtmlElement,
    sashes: [HtmlElement; 4], // east, west, north, south (Monaco's order)
    message: HtmlElement,
    tree: HtmlElement,
    list: HtmlElement,
    rows: HtmlElement,
    vscroll: HtmlElement,
    vslider: HtmlElement,
    status: HtmlElement,
    status_left: HtmlElement,
    status_right: HtmlElement,
    details_container: HtmlElement,
    details_sashes: [HtmlElement; 4],
    details: HtmlElement,
    details_body: HtmlElement,
    details_type: HtmlElement,
    details_docs: HtmlElement,
    list_id: String,
    emit: Emit,
    resize: Rc<RefCell<Option<ResizeDrag>>>,
}

struct ResizeDrag {
    which: String, // "widget" | "details"
    east: bool,
    west: bool,
    north: bool,
    south: bool,
    start_x: f64,
    start_y: f64,
    width: f64,
    height: f64,
}

fn sash(class: &str, orthogonal: bool) -> HtmlElement {
    let node = el("div", class);
    if orthogonal {
        let handle = el("div", "orthogonal-drag-handle end");
        let _ = node.append_child(&handle);
    }
    node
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

impl SuggestWidgetDom {
    pub fn new(overlay: &HtmlElement, emit: Emit, closures: &mut Closures) -> SuggestWidgetDom {
        let list_id = LIST_COUNTER.with(|counter| {
            counter.set(counter.get() + 1);
            format!("list_id_{}", counter.get())
        });
        // The content widget node.
        let root = el("div", "editor-widget suggest-widget");
        let _ = root.set_attribute("widgetid", "editor.widget.suggestWidget");
        let _ = root.set_attribute("monaco-visible-content-widget", "true");
        set_style(&root, "position:absolute;display:none;");
        let sashes = [
            sash("monaco-sash vertical", false),
            sash("monaco-sash vertical disabled", false),
            sash("monaco-sash orthogonal-edge-north horizontal disabled", true),
            sash("monaco-sash orthogonal-edge-south horizontal", true),
        ];
        for node in &sashes {
            let _ = root.append_child(node);
        }
        let message = el("div", "message");
        let _ = message.set_attribute("aria-hidden", "true");
        set_style(&message, "display:none;");
        let _ = root.append_child(&message);
        let tree = el("div", "tree");
        let list = el("div", &format!("monaco-list {list_id} selection-none"));
        list.set_tab_index(0);
        let _ = list.set_attribute("role", "listbox");
        let _ = list.set_attribute("aria-label", "Suggest");
        let scrollable = el("div", "monaco-scrollable-element");
        let _ = scrollable.set_attribute("role", "presentation");
        set_style(&scrollable, "position:relative;overflow:hidden;");
        let rows = el("div", "monaco-list-rows");
        set_style(
            &rows,
            "transform:translate3d(0px, 0px, 0px);overflow:hidden;contain:strict;left:0px;top:0px;",
        );
        let _ = scrollable.append_child(&rows);
        let (hbar, hslider) = scrollbar(false);
        set_style(
            &hbar,
            "position:absolute;width:0px;height:10px;left:0px;bottom:0px;",
        );
        set_style(
            &hslider,
            "position:absolute;top:0px;left:0px;height:10px;transform:translate3d(0px, 0px, 0px);contain:strict;width:0px;",
        );
        let _ = scrollable.append_child(&hbar);
        let (vscroll, vslider) = scrollbar(true);
        let _ = scrollable.append_child(&vscroll);
        let _ = list.append_child(&scrollable);
        let _ = tree.append_child(&list);
        let _ = root.append_child(&tree);
        // Status bar.
        let status = el("div", "suggest-status-bar");
        let status_left = el("div", "monaco-action-bar left");
        let status_right = el("div", "monaco-action-bar right");
        let _ = status.append_child(&status_left);
        let _ = status.append_child(&status_right);
        let _ = root.append_child(&status);
        let _ = overlay.append_child(&root);

        // The details overlay widget.
        let details_container = el("div", "suggest-details-container");
        let _ = details_container.set_attribute("widgetid", "suggest.details");
        set_style(&details_container, "position:absolute;display:none;");
        let details_sashes = [
            sash("monaco-sash vertical", false),
            sash("monaco-sash vertical disabled", false),
            sash("monaco-sash orthogonal-edge-north horizontal disabled", true),
            sash("monaco-sash orthogonal-edge-south horizontal", true),
        ];
        for node in &details_sashes {
            let _ = details_container.append_child(node);
        }
        let details = el("div", "suggest-details no-docs");
        details.set_tab_index(-1);
        let dscroll = el("div", "monaco-scrollable-element");
        let _ = dscroll.set_attribute("role", "presentation");
        set_style(&dscroll, "position:relative;overflow:hidden;height:100%;");
        let details_body = el("div", "body");
        set_style(
            &details_body,
            "overflow:auto;height:100%;scrollbar-width:none;",
        );
        let header = el("div", "header");
        let close = el("span", "codicon codicon-close");
        close.set_title("Close");
        let _ = close.set_attribute("aria-label", "Close");
        let _ = close.set_attribute("role", "button");
        close.set_tab_index(-1);
        let _ = header.append_child(&close);
        let details_type = el("p", "type");
        let _ = header.append_child(&details_type);
        let _ = details_body.append_child(&header);
        let details_docs = el("p", "docs");
        let _ = details_body.append_child(&details_docs);
        let _ = dscroll.append_child(&details_body);
        let (dhbar, dhslider) = scrollbar(false);
        set_style(&dhbar, "position:absolute;height:10px;left:0px;bottom:0px;");
        set_style(
            &dhslider,
            "position:absolute;top:0px;left:0px;height:10px;transform:translate3d(0px, 0px, 0px);contain:strict;",
        );
        let _ = dscroll.append_child(&dhbar);
        let (dvbar, dvslider) = scrollbar(true);
        set_style(&dvbar, "position:absolute;width:10px;right:0px;top:0px;");
        set_style(
            &dvslider,
            "position:absolute;top:0px;left:0px;width:10px;transform:translate3d(0px, 0px, 0px);contain:strict;",
        );
        let _ = dscroll.append_child(&dvbar);
        for _ in 0..3 {
            let shadow = el("div", "shadow");
            let _ = dscroll.append_child(&shadow);
        }
        let _ = details.append_child(&dscroll);
        let _ = details_container.append_child(&details);
        let _ = overlay.append_child(&details_container);

        let resize: Rc<RefCell<Option<ResizeDrag>>> = Rc::new(RefCell::new(None));
        let dom = SuggestWidgetDom {
            root,
            sashes,
            message,
            tree,
            list,
            rows,
            vscroll,
            vslider,
            status,
            status_left,
            status_right,
            details_container,
            details_sashes,
            details,
            details_body,
            details_type,
            details_docs,
            list_id,
            emit,
            resize,
        };
        dom.bind(close, closures);
        dom
    }

    fn bind(&self, close: HtmlElement, closures: &mut Closures) {
        let emit = self.emit.clone();
        // Row mousedown (select) and read-more click (toggle details),
        // delegated from the rows container.
        let rows_target: web_sys::EventTarget = self.rows.clone().into();
        let emit2 = emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let mouse: MouseEvent = e.clone().dyn_into().unwrap();
            let Some(target) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            if target.closest(".readMore").ok().flatten().is_some() {
                e.prevent_default();
                e.stop_propagation();
                emit2(&obj(&[("type", s("suggestToggleDetails"))]));
                return;
            }
            if let Some(row) = target.closest(".monaco-list-row").ok().flatten() {
                if let Some(index) = row
                    .get_attribute("data-index")
                    .and_then(|v| v.parse::<f64>().ok())
                {
                    e.prevent_default();
                    e.stop_propagation();
                    emit2(&obj(&[
                        ("type", s("suggestSelect")),
                        ("index", n(index)),
                        ("button", n(mouse.button() as f64)),
                    ]));
                }
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = rows_target
            .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
        closures.push((rows_target, "mousedown".to_string(), closure));

        // Wheel over the list scrolls it.
        let tree_target: web_sys::EventTarget = self.tree.clone().into();
        let emit2 = emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            e.prevent_default();
            let wheel: WheelEvent = e.dyn_into().unwrap();
            emit2(&obj(&[
                ("type", s("suggestScroll")),
                ("deltaY", n(wheel.delta_y())),
                ("deltaMode", n(wheel.delta_mode() as f64)),
            ]));
        }) as Box<dyn FnMut(Event)>);
        let _ = tree_target
            .add_event_listener_with_callback("wheel", closure.as_ref().unchecked_ref());
        closures.push((tree_target, "wheel".to_string(), closure));

        // Status bar actions.
        for bar in [&self.status_left, &self.status_right] {
            let target: web_sys::EventTarget = bar.clone().into();
            let emit2 = emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let Some(target) = e
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                else {
                    return;
                };
                if let Some(action) = target
                    .closest("[data-suggest-action]")
                    .ok()
                    .flatten()
                    .and_then(|el| el.get_attribute("data-suggest-action"))
                {
                    e.prevent_default();
                    e.stop_propagation();
                    emit2(&obj(&[
                        ("type", s("suggestStatus")),
                        ("action", s(&action)),
                    ]));
                }
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
            closures.push((target, "mousedown".to_string(), closure));
        }

        // Details close and keydown.
        let close_target: web_sys::EventTarget = close.into();
        let emit2 = emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            e.prevent_default();
            e.stop_propagation();
            emit2(&obj(&[("type", s("suggestDetailsClose"))]));
        }) as Box<dyn FnMut(Event)>);
        let _ = close_target
            .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
        closures.push((close_target, "mousedown".to_string(), closure));

        let details_target: web_sys::EventTarget = self.details.clone().into();
        let emit2 = emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let key: KeyboardEvent = e.clone().dyn_into().unwrap();
            let handled = emit2(&obj(&[
                ("type", s("suggestDetailsKey")),
                ("key", s(&key.key())),
                ("code", s(&key.code())),
                ("ctrl", b(key.ctrl_key())),
                ("meta", b(key.meta_key())),
                ("shift", b(key.shift_key())),
                ("alt", b(key.alt_key())),
            ]));
            if handled.as_bool() == Some(true) {
                e.prevent_default();
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = details_target
            .add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
        closures.push((details_target, "keydown".to_string(), closure));

        // Sash drags (resize), for the widget and the details pane.
        let start_drag = |which: &'static str,
                          east: bool,
                          west: bool,
                          north: bool,
                          south: bool,
                          node: HtmlElement,
                          root: HtmlElement,
                          resize: Rc<RefCell<Option<ResizeDrag>>>,
                          closures: &mut Closures| {
            let target: web_sys::EventTarget = node.clone().into();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let mouse: MouseEvent = e.clone().dyn_into().unwrap();
                if node.class_list().contains("disabled") {
                    return;
                }
                e.prevent_default();
                e.stop_propagation();
                let rect = root.get_bounding_client_rect();
                *resize.borrow_mut() = Some(ResizeDrag {
                    which: which.to_string(),
                    east,
                    west,
                    north,
                    south,
                    start_x: mouse.client_x() as f64,
                    start_y: mouse.client_y() as f64,
                    width: rect.width(),
                    height: rect.height(),
                });
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
            closures.push((target, "mousedown".to_string(), closure));
        };
        // Sash order is east, west, north, south.
        let dirs = [(true, false, false, false), (false, true, false, false), (false, false, true, false), (false, false, false, true)];
        for (i, (east, west, north, south)) in dirs.iter().enumerate() {
            start_drag(
                "widget",
                *east,
                *west,
                *north,
                *south,
                self.sashes[i].clone(),
                self.root.clone(),
                self.resize.clone(),
                closures,
            );
            start_drag(
                "details",
                *east,
                *west,
                *north,
                *south,
                self.details_sashes[i].clone(),
                self.details_container.clone(),
                self.resize.clone(),
                closures,
            );
        }
        let window_target: web_sys::EventTarget = web_sys::window().unwrap().into();
        for (kind, done) in [("mousemove", false), ("mouseup", true)] {
            let resize = self.resize.clone();
            let emit2 = emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let mouse: MouseEvent = e.clone().dyn_into().unwrap();
                let drag = {
                    let borrowed = resize.borrow();
                    match &*borrowed {
                        Some(drag) => (
                            drag.which.clone(),
                            drag.east,
                            drag.west,
                            drag.north,
                            drag.south,
                            drag.start_x,
                            drag.start_y,
                            drag.width,
                            drag.height,
                        ),
                        None => return,
                    }
                };
                let (which, east, west, north, south, start_x, start_y, width, height) = drag;
                let dx = mouse.client_x() as f64 - start_x;
                let dy = mouse.client_y() as f64 - start_y;
                let new_width = if east {
                    width + dx
                } else if west {
                    width - dx
                } else {
                    width
                };
                let new_height = if south {
                    height + dy
                } else if north {
                    height - dy
                } else {
                    height
                };
                emit2(&obj(&[
                    ("type", s("suggestResize")),
                    ("which", s(&which)),
                    ("width", n(new_width)),
                    ("height", n(new_height)),
                    ("done", b(done)),
                    ("east", b(east)),
                    ("west", b(west)),
                    ("north", b(north)),
                    ("south", b(south)),
                ]));
                if done {
                    *resize.borrow_mut() = None;
                }
            }) as Box<dyn FnMut(Event)>);
            let _ = window_target
                .add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            closures.push((window_target.clone(), kind.to_string(), closure));
        }
        let _ = Cell::new(());
    }

    pub fn focus_details(&self) {
        let _ = self.details.focus();
    }


    pub fn scroll_details(&self, delta: f64) {
        self.details_body
            .set_scroll_top(self.details_body.scroll_top() + delta as i32);
    }

    pub fn sync(&mut self, sync: &SuggestSync) {
        let hidden = sync.state == "hidden";
        if hidden {
            set_style(&self.root, "position:absolute;display:none;");
            set_style(&self.details_container, "position:absolute;display:none;");
            self.root.set_class_name("editor-widget suggest-widget");
            return;
        }
        let message_state = sync.state == "loading" || sync.state == "empty";
        let mut classes = vec!["editor-widget", "suggest-widget"];
        if !sync.show_icons {
            classes.push("no-icons");
        }
        if sync.fit_width_to_details {
            classes.push("fit-width-to-details");
        }
        if sync.show_status_bar && !message_state {
            classes.push("with-status-bar");
        }
        if sync.state == "frozen" {
            classes.push("frozen");
        }
        if message_state {
            classes.push("message");
        }
        if sync.details_visible && sync.details.is_some() {
            classes.push("shows-details");
        }
        if sync.visible_class {
            classes.push("visible");
        }
        self.root.set_class_name(&classes.join(" "));
        set_style(
            &self.root,
            &format!(
                "position:absolute;display:block;visibility:inherit;pointer-events:auto;max-width:{}px;height:{}px;width:{}px;top:{}px;left:{}px;",
                sync.max_width, sync.height, sync.width, sync.top, sync.left
            ),
        );
        // Sashes: [north, east, south, west] enabled flags; node order is
        // east, west, north, south.
        let sash_enabled = [sync.sashes[1], sync.sashes[3], sync.sashes[0], sync.sashes[2]];
        for (i, node) in self.sashes.iter().enumerate() {
            let base = match i {
                0 | 1 => "monaco-sash vertical",
                2 => "monaco-sash orthogonal-edge-north horizontal",
                _ => "monaco-sash orthogonal-edge-south horizontal",
            };
            if sash_enabled[i] {
                node.set_class_name(base);
            } else {
                node.set_class_name(&format!("{base} disabled"));
            }
            let style = match i {
                0 => format!("left:{}px;", sync.width - 2.0),
                1 => "left:-2px;".to_string(),
                2 => "top:-2px;".to_string(),
                _ => format!("top:{}px;", sync.height - 2.0),
            };
            set_style(node, &style);
        }
        if message_state {
            self.message.set_text_content(Some(&sync.message));
            set_style(&self.message, "");
            set_style(&self.tree, "display:none;");
            set_style(&self.status, "display:none;");
            self.list
                .set_class_name(&format!("monaco-list {}", self.list_id));
            self.sync_status(&self.status_left.clone(), &sync.status_left);
            self.sync_status(&self.status_right.clone(), &sync.status_right);
        } else {
            set_style(&self.message, "display:none;");
            let status_height = if sync.show_status_bar {
                sync.item_height
            } else {
                0.0
            };
            let list_height = (sync.height - status_height).max(0.0);
            set_style(&self.tree, &format!("height:{}px;", list_height));
            set_style(
                &self.status,
                &format!("height:{}px;", sync.item_height),
            );
            self.sync_status(&self.status_left.clone(), &sync.status_left);
            self.sync_status(&self.status_right.clone(), &sync.status_right);
            self.sync_rows(sync, list_height);
        }
        self.sync_details(sync);
    }

    fn sync_status(&self, bar: &HtmlElement, actions: &[SuggestStatusSync]) {
        bar.set_inner_html("");
        let list = el("ul", "actions-container");
        let _ = list.set_attribute("role", "toolbar");
        for action in actions {
            let item = el("li", "action-item menu-entry text-only");
            let _ = item.set_attribute("role", "presentation");
            let _ = item.set_attribute("custom-hover", "true");
            let link = el("a", "action-label");
            let _ = link.set_attribute("role", "button");
            let _ = link.set_attribute("aria-label", &action.aria_label);
            let _ = link.set_attribute("data-suggest-action", &action.action);
            link.set_tab_index(0);
            link.set_text_content(Some(&action.title));
            let _ = item.append_child(&link);
            let _ = list.append_child(&item);
        }
        let _ = bar.append_child(&list);
    }

    fn sync_rows(&self, sync: &SuggestSync, list_height: f64) {
        let focused = sync.focused_index >= 0;
        self.list.set_class_name(&format!(
            "monaco-list {} selection-none{}",
            self.list_id,
            if focused { " element-focused" } else { "" }
        ));
        if focused {
            let _ = self.list.set_attribute(
                "aria-activedescendant",
                &format!("{}_{}", self.list_id, sync.focused_index),
            );
        } else {
            let _ = self.list.remove_attribute("aria-activedescendant");
        }
        let item_height = sync.item_height.max(1.0);
        let content_height = sync.items.len() as f64 * item_height;
        set_style(
            &self.rows,
            &format!(
                "transform:translate3d(0px, {}px, 0px);overflow:hidden;contain:strict;height:{}px;left:0px;top:0px;",
                -sync.scroll_top, content_height
            ),
        );
        // Visible rows only, as Monaco's list renders them.
        let first = ((sync.scroll_top / item_height).floor() as usize)
            .min(sync.items.len().saturating_sub(1));
        let visible = ((sync.scroll_top + list_height) / item_height).ceil() as usize - first;
        let last = (first + visible).min(sync.items.len());
        self.rows.set_inner_html("");
        for index in first..last {
            let item = &sync.items[index];
            let row = self.render_row(sync, item, index);
            let _ = self.rows.append_child(&row);
        }
        // Vertical scrollbar.
        let slider_height = if content_height > 0.0 {
            (list_height * list_height / content_height).min(list_height)
        } else {
            list_height
        };
        let slider_top = if content_height > list_height {
            sync.scroll_top * (list_height - slider_height) / (content_height - list_height)
        } else {
            0.0
        };
        set_style(
            &self.vscroll,
            &format!(
                "position:absolute;width:10px;height:{}px;right:0px;top:0px;",
                list_height
            ),
        );
        set_style(
            &self.vslider,
            &format!(
                "position:absolute;top:0px;left:0px;width:10px;transform:translate3d(0px, {}px, 0px);contain:strict;height:{}px;",
                slider_top, slider_height
            ),
        );
        let _ = self
            .vscroll
            .class_list()
            .toggle_with_force("invisible", content_height <= list_height);
    }

    fn render_row(&self, sync: &SuggestSync, item: &SuggestItemSync, index: usize) -> HtmlElement {
        let focused = sync.focused_index == index as i64;
        let mut classes = vec!["monaco-list-row", "show-file-icons"];
        if item.string_label {
            classes.push("string-label");
        }
        if focused {
            classes.push("focused");
        }
        let row = el("div", &classes.join(" "));
        let _ = row.set_attribute("role", "option");
        let _ = row.set_attribute("data-index", &index.to_string());
        let _ = row.set_attribute(
            "data-last-element",
            if index + 1 == sync.items.len() {
                "true"
            } else {
                "false"
            },
        );
        let _ = row.set_attribute("data-parity", if index % 2 == 0 { "even" } else { "odd" });
        let _ = row.set_attribute("aria-setsize", &sync.items.len().to_string());
        let _ = row.set_attribute("aria-posinset", &(index + 1).to_string());
        row.set_id(&format!("{}_{}", self.list_id, index));
        let _ = row.set_attribute("aria-label", &item.aria_label);
        let _ = row.set_attribute("draggable", "false");
        set_style(
            &row,
            &format!(
                "top:{}px;height:{}px;line-height:{}px;font-size:{}px;font-weight:{};letter-spacing:{}px;",
                index as f64 * sync.item_height,
                sync.item_height,
                sync.item_height,
                sync.font_size,
                sync.font_weight,
                sync.letter_spacing
            ),
        );
        // Icon / colour span.
        let icon = el(
            "div",
            if item.color.is_some() {
                "icon customcolor"
            } else {
                "icon hide"
            },
        );
        set_style(
            &icon,
            &format!("height:{}px;width:{}px;", sync.item_height, sync.item_height),
        );
        let colorspan = el("span", "colorspan");
        if let Some(color) = &item.color {
            set_style(&colorspan, &format!("background-color:{};", color));
        }
        let _ = icon.append_child(&colorspan);
        let _ = row.append_child(&icon);
        let contents = el("div", "contents");
        let main = el("div", "main");
        set_style(
            &main,
            &format!(
                "font-family:{};font-feature-settings:\"liga\" 0, \"calt\" 0;font-variation-settings:normal;line-height:{}px;",
                sync.font_family, sync.item_height
            ),
        );
        let icon_container = el(
            "div",
            &if item.color.is_some() {
                "icon hide".to_string()
            } else {
                format!("suggest-icon codicon {}", item.icon_class)
            },
        );
        let _ = main.append_child(&icon_container);
        let left = el("span", "left");
        let icon_label = el(
            "div",
            if item.deprecated {
                "monaco-icon-label deprecated"
            } else {
                "monaco-icon-label"
            },
        );
        let _ = icon_label.set_attribute("aria-label", "");
        let container = el("div", "monaco-icon-label-container");
        let name_container = el("span", "monaco-icon-name-container");
        let label_name = el("a", "label-name");
        let highlighted = el("span", "monaco-highlighted-label");
        append_highlighted(&highlighted, &item.label, &item.highlights, item.deprecated);
        let _ = label_name.append_child(&highlighted);
        let _ = name_container.append_child(&label_name);
        let _ = container.append_child(&name_container);
        let _ = icon_label.append_child(&container);
        let _ = left.append_child(&icon_label);
        let signature = el("span", "signature-label");
        signature.set_text_content(Some(&item.signature));
        let _ = left.append_child(&signature);
        let qualifier = el("span", "qualifier-label");
        let _ = left.append_child(&qualifier);
        let _ = main.append_child(&left);
        let right = el(
            "span",
            if item.can_expand {
                "right can-expand-details"
            } else {
                "right"
            },
        );
        let details_label = el("span", "details-label");
        details_label.set_text_content(Some(&item.details_label));
        if !sync.show_inline_details {
            set_style(&details_label, "display:none;");
        }
        let _ = right.append_child(&details_label);
        let read_more = el("span", "readMore codicon codicon-suggest-more-info");
        read_more.set_title("Read More");
        if item.can_expand {
            set_style(
                &read_more,
                &format!("height:{}px;width:{}px;", sync.item_height, sync.item_height),
            );
        } else {
            let _ = read_more.set_attribute("aria-hidden", "true");
            set_style(
                &read_more,
                &format!(
                    "height:{}px;width:{}px;display:none;",
                    sync.item_height, sync.item_height
                ),
            );
        }
        let _ = right.append_child(&read_more);
        let _ = main.append_child(&right);
        let _ = contents.append_child(&main);
        let _ = row.append_child(&contents);
        row
    }

    fn sync_details(&self, sync: &SuggestSync) {
        let Some(details) = &sync.details else {
            set_style(&self.details_container, "position:absolute;display:none;");
            return;
        };
        if !sync.details_visible {
            set_style(&self.details_container, "position:absolute;display:none;");
            return;
        }
        set_style(
            &self.details_container,
            &format!(
                "position:absolute;pointer-events:auto;height:{}px;width:{}px;top:{}px;left:{}px;",
                details.height, details.width, details.top, details.left
            ),
        );
        let sash_enabled = [
            sync.details_sashes[1],
            sync.details_sashes[3],
            sync.details_sashes[0],
            sync.details_sashes[2],
        ];
        for (i, node) in self.details_sashes.iter().enumerate() {
            let base = match i {
                0 | 1 => "monaco-sash vertical",
                2 => "monaco-sash orthogonal-edge-north horizontal",
                _ => "monaco-sash orthogonal-edge-south horizontal",
            };
            if sash_enabled[i] {
                node.set_class_name(base);
            } else {
                node.set_class_name(&format!("{base} disabled"));
            }
            let style = match i {
                0 => format!("left:{}px;", details.width - 2.0),
                1 => "left:-2px;".to_string(),
                2 => "top:-2px;".to_string(),
                _ => format!("top:{}px;", details.height - 2.0),
            };
            set_style(node, &style);
        }
        let mut classes = vec!["suggest-details"];
        if details.loading {
            // renderLoading: type is "Loading...", no docs.
            self.details_type.set_text_content(Some("Loading..."));
            self.details_docs.set_text_content(Some(""));
        } else {
            if !details.detail.is_empty() {
                self.details_type.set_text_content(Some(&details.detail));
                self.details_type.set_title(&details.detail);
                let auto_wrap = !details.detail.contains('\n');
                self.details_type.set_class_name(if auto_wrap {
                    "type auto-wrap"
                } else {
                    "type"
                });
                set_style(&self.details_type, &format!("font-family:{};", sync.font_family));
            } else {
                self.details_type.set_text_content(Some(""));
                self.details_type.set_title("");
                set_style(&self.details_type, "display:none;");
                classes.push("no-type");
            }
            if details.documentation_is_markdown {
                self.details_docs.set_class_name("docs markdown-docs");
            } else {
                self.details_docs.set_class_name("docs");
            }
            if details.documentation_is_markdown && !details.documentation_html.is_empty() {
                // Pinned marked+DOMPurify HTML (milestone 8), wrapped
                // as Monaco's suggest details render it.
                self.details_docs
                    .set_inner_html(&format!(
                        "<div class=\"rendered-markdown\">{}</div>",
                        details.documentation_html
                    ));
            } else {
                self.details_docs
                    .set_text_content(Some(&details.documentation));
            }
            if !details.detail.is_empty() && !details.documentation.is_empty() {
                classes.push("detail-and-doc");
            }
        }
        self.details.set_class_name(&classes.join(" "));
        set_style(
            &self.details,
            &format!(
                "font-size:{}px;line-height:{};font-weight:{};font-feature-settings:\"liga\" 0, \"calt\" 0;user-select:text;width:{}px;height:{}px;",
                sync.font_size,
                sync.item_height / sync.font_size.max(1.0),
                sync.font_weight,
                details.width,
                details.height
            ),
        );
    }
}

fn append_highlighted(
    parent: &HtmlElement,
    label: &str,
    highlights: &[(usize, usize)],
    deprecated: bool,
) {
    // Highlights are UTF-16 offsets into the label.
    let units: Vec<u16> = label.encode_utf16().collect();
    let text_of = |range: std::ops::Range<usize>| -> String {
        let start = range.start.min(units.len());
        let end = range.end.min(units.len()).max(start);
        String::from_utf16_lossy(&units[start..end])
    };
    if deprecated || highlights.is_empty() {
        parent.set_text_content(Some(label));
        return;
    }
    let mut pos = 0usize;
    let mut ranges: Vec<(usize, usize)> = highlights.to_vec();
    ranges.sort();
    for (start, end) in ranges {
        if start > pos {
            let _ = parent.append_child(
                &crate::view::document().create_text_node(&text_of(pos..start)),
            );
        }
        let span = el("span", "highlight");
        span.set_text_content(Some(&text_of(start..end)));
        let _ = parent.append_child(&span);
        pos = end.max(pos);
    }
    if pos < units.len() {
        let _ = parent.append_child(
            &crate::view::document().create_text_node(&text_of(pos..units.len())),
        );
    }
}
