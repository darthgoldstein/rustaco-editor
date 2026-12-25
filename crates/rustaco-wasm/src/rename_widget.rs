//! The rename input widget DOM (`editor/contrib/rename/browser/
//! renameWidget.js`): the `.rename-box` content widget with the
//! input-with-button, the candidate list and the preview label, in
//! Rust via `web-sys` like the rest of the view.
//!
//! The shell owns the controller state (providers, candidates,
//! focus, timers); this module builds Monaco's DOM structure and
//! classes, syncs it from the state the shell passes, positions it
//! as Monaco's content-widget layout does for an overflowing
//! widget, and reports semantic events (`renameInput`, `renameKey`,
//! `renameButton`, `renameCandidateClick`, `renameCandidateHover`,
//! `renameBlur`) through the view's event callback. Codicon glyphs
//! are not drawn (the font is milestone 8), the classes match.

use std::cell::Cell;
use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, HtmlInputElement, KeyboardEvent};

use crate::view::{b, el, n, obj, s, set_style};

/// Monaco only sets a widget/input border when the theme defines
/// the colour; a colour the theme does not define has no
/// `--vscode-…` variable (vs-dark defines neither `widget.border`
/// nor `input.border`).
fn var_defined(element: &web_sys::Element, name: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.get_computed_style(element).ok().flatten())
        .and_then(|style| style.get_property_value(name).ok())
        .is_some_and(|value| !value.trim().is_empty())
}

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

thread_local! {
    /// Monaco numbers every list it creates (`list_id_N`); the other
    /// widgets have their own counters, so the numbers are
    /// approximate.
    static LIST_COUNTER: Cell<u32> = const { Cell::new(1) };
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct CandidateSync {
    pub name: String,
    pub ai: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct RenameSync {
    pub visible: bool,
    /// Goes up for each `getInput`; the input value, selection and
    /// size are applied when it changes, not while typing.
    pub session: u32,
    pub value: String,
    pub selection_start: i64,
    pub selection_end: i64,
    pub size: f64,
    /// The preview class and label (never in the standalone editor,
    /// which has no bulk-edit preview handler).
    pub preview: bool,
    pub label: String,
    pub label_font_size: f64,
    pub font_family: String,
    pub font_size: f64,
    pub line_height: f64,
    pub letter_spacing: f64,
    /// hidden | sparkle | stop
    pub button: String,
    pub candidates: Vec<CandidateSync>,
    /// The focused candidate index, or -1.
    pub focused_candidate: i64,
    /// The candidate list container size, as `setCandidates` picked
    /// it; `None` before any candidates (no style).
    pub list_height: Option<f64>,
    pub list_width: Option<f64>,
    /// The anchor (rename range start) relative to the editor root.
    pub anchor_left: f64,
    pub anchor_top: f64,
    /// ContentWidgetPositionPreference order: ABOVE = 1, BELOW = 2.
    pub preference: Vec<i64>,
    /// The editor root's page position and the window size, for
    /// Monaco's overflowing-widget placement in the page.
    pub root_page_left: f64,
    pub root_page_top: f64,
    pub root_width: f64,
    pub window_width: f64,
    pub window_height: f64,
    /// Theme colours, as CSS values (empty when the theme has none).
    pub background: String,
    pub shadow: String,
    pub border: String,
    pub foreground: String,
    pub input_background: String,
    pub input_border: String,
}

pub struct RenameWidgetDom {
    emit: Emit,
    dom_node: HtmlElement,
    input_with_button: HtmlElement,
    input: HtmlInputElement,
    button: HtmlElement,
    list_container: HtmlElement,
    list: HtmlElement,
    rows: HtmlElement,
    label: HtmlElement,
    session: u32,
    visible: bool,
}

impl RenameWidgetDom {
    pub fn new(
        container: &HtmlElement,
        emit: Emit,
        closures: &mut Closures,
    ) -> RenameWidgetDom {
        let dom_node = el("div", "monaco-editor rename-box");
        let _ = dom_node.set_attribute("widgetid", "__renameInputWidget");
        set_style(
            &dom_node,
            "position:absolute;display:none;visibility:hidden;",
        );
        let _ = container.append_child(&dom_node);

        // InputWithButton.
        let input_with_button = el("div", "rename-input-with-button");
        set_style(
            &input_with_button,
            "display:flex;flex-direction:row;align-items:center;",
        );
        let input: HtmlInputElement = el("input", "rename-input").dyn_into().unwrap();
        input.set_type("text");
        set_style(&input, "border:none;");
        let _ = input.set_attribute(
            "aria-label",
            "Rename input. Type new name and press Enter to commit.",
        );
        let _ = input_with_button.append_child(&input);
        let button = el("div", "rename-suggestions-button");
        let _ = button.set_attribute("tabindex", "0");
        set_style(&button, "display:none;");
        let _ = input_with_button.append_child(&button);
        let _ = dom_node.append_child(&input_with_button);

        // RenameCandidateListView: a monaco list in its container.
        let list_container = el("div", "rename-box rename-candidate-list-container");
        let list_id = LIST_COUNTER.with(|counter| {
            counter.set(counter.get() + 1);
            format!("list_id_{}", counter.get())
        });
        let list = el("div", &format!("monaco-list {list_id} mouse-support"));
        list.set_tab_index(0);
        let _ = list.set_attribute("role", "list");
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
        let _ = list.append_child(&style);
        let _ = list_container.append_child(&list);
        let _ = dom_node.append_child(&list_container);

        let label = el("div", "rename-label");
        let _ = dom_node.append_child(&label);

        let widget = RenameWidgetDom {
            emit,
            dom_node,
            input_with_button,
            input,
            button,
            list_container,
            list,
            rows,
            label,
            session: 0,
            visible: false,
        };
        widget.bind_events(closures);
        widget
    }

    fn bind_events(&self, closures: &mut Closures) {
        let add = |target: &HtmlElement,
                   kind: &str,
                   mut handler: Box<dyn FnMut(&Emit, Event)>,
                   closures: &mut Closures| {
            let emit = self.emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                handler(&emit, e);
            }) as Box<dyn FnMut(Event)>);
            let target: web_sys::EventTarget = target.clone().into();
            let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            closures.push((target, kind.to_string(), closure));
        };
        let input_el: HtmlElement = self.input.clone().into();
        add(
            &input_el,
            "input",
            Box::new(|emit, e| {
                let input: HtmlInputElement = e.target().unwrap().dyn_into().unwrap();
                emit(&obj(&[("type", s("renameInput")), ("value", s(&input.value()))]));
            }),
            closures,
        );
        add(
            &input_el,
            "keydown",
            Box::new(|emit, e| {
                let e: KeyboardEvent = e.dyn_into().unwrap();
                let handled = emit(&obj(&[
                    ("type", s("renameKey")),
                    ("key", s(&e.key())),
                    ("code", s(&e.code())),
                    ("ctrl", b(e.ctrl_key())),
                    ("meta", b(e.meta_key())),
                    ("shift", b(e.shift_key())),
                    ("alt", b(e.alt_key())),
                ]));
                if handled.as_bool() == Some(true) {
                    e.prevent_default();
                    e.stop_propagation();
                }
            }),
            closures,
        );
        add(
            &input_el,
            "click",
            Box::new(|emit, _| {
                emit(&obj(&[("type", s("renameInputClick"))]));
            }),
            closures,
        );
        // The container takes the focus outline, as Monaco's does.
        let container = self.input_with_button.clone();
        add(
            &input_el,
            "focus",
            Box::new(move |emit, _| {
                let style = container.style();
                let _ = style.set_property("outline-width", "1px");
                let _ = style.set_property("outline-style", "solid");
                let _ = style.set_property("outline-offset", "-1px");
                let _ = style.set_property("outline-color", "var(--vscode-focusBorder)");
                emit(&obj(&[("type", s("renameFocus"))]));
            }),
            closures,
        );
        let container = self.input_with_button.clone();
        add(
            &input_el,
            "blur",
            Box::new(move |emit, _| {
                let _ = container.style().set_property("outline", "none");
                emit(&obj(&[("type", s("renameBlur"))]));
            }),
            closures,
        );
        add(
            &self.button,
            "click",
            Box::new(|emit, _| {
                emit(&obj(&[("type", s("renameButton"))]));
            }),
            closures,
        );
        add(
            &self.button,
            "keydown",
            Box::new(|emit, e| {
                let e: KeyboardEvent = e.dyn_into().unwrap();
                if e.key() == "Enter" || e.key() == " " {
                    e.stop_propagation();
                    e.prevent_default();
                    emit(&obj(&[("type", s("renameButton"))]));
                }
            }),
            closures,
        );
        // Candidate rows: mouse focus and selection, as the list's.
        add(
            &self.rows,
            "mousedown",
            Box::new(|emit, e| {
                if let Some(index) = row_index(&e) {
                    emit(&obj(&[
                        ("type", s("renameCandidateClick")),
                        ("index", n(index as f64)),
                    ]));
                }
            }),
            closures,
        );
        add(
            &self.rows,
            "mouseover",
            Box::new(|emit, e| {
                if let Some(index) = row_index(&e) {
                    emit(&obj(&[
                        ("type", s("renameCandidateHover")),
                        ("index", n(index as f64)),
                    ]));
                }
            }),
            closures,
        );
    }

    /// Focuses the input and selects the given part, as Monaco's
    /// delayed focus in `_show` does.
    pub fn focus_input(&self, selection_start: i64, selection_end: i64) {
        let _ = self.input.focus();
        let _ = self
            .input
            .set_selection_range(selection_start.max(0) as u32, selection_end.max(0) as u32);
    }

    /// Syncs the DOM from the shell's state; answers the placement
    /// (`{position, width, height, inputHeight, labelHeight}`), the
    /// `afterRender` half of Monaco's layout.
    pub fn sync(&mut self, sync: &RenameSync) -> String {
        if !sync.visible {
            if self.visible {
                self.visible = false;
                let style = self.dom_node.style();
                let _ = style.set_property("display", "none");
                let _ = style.set_property("visibility", "hidden");
                let _ = self.dom_node.remove_attribute("monaco-visible-content-widget");
            }
            return "{}".to_string();
        }
        // Styles (`_updateStyles`, `_updateFont`, `beforeRender`).
        let style = self.dom_node.style();
        let _ = style.set_property("background-color", &sync.background);
        let _ = style.set_property(
            "box-shadow",
            &if sync.shadow.is_empty() {
                String::new()
            } else {
                format!("0 0 8px 2px {}", sync.shadow)
            },
        );
        let _ = style.set_property(
            "border",
            &if sync.border.is_empty() || !var_defined(&self.dom_node, "--vscode-widget-border") {
                String::new()
            } else {
                format!("1px solid {}", sync.border)
            },
        );
        let _ = style.set_property("color", &sync.foreground);
        let _ = style.set_property("min-width", "200px");
        let _ = style.set_property("max-width", &format!("{}px", sync.window_width));
        let _ = self
            .dom_node
            .class_list()
            .toggle_with_force("preview", sync.preview);
        let input_border_defined = var_defined(&self.dom_node, "--vscode-input-border");
        let container_style = self.input_with_button.style();
        let _ = container_style.set_property("background-color", &sync.input_background);
        let _ = container_style.set_property(
            "border-width",
            if sync.input_border.is_empty() || !input_border_defined { "0px" } else { "1px" },
        );
        let _ = container_style.set_property(
            "border-style",
            if sync.input_border.is_empty() || !input_border_defined { "none" } else { "solid" },
        );
        let _ = container_style.set_property(
            "border-color",
            if sync.input_border.is_empty() || !input_border_defined {
                ""
            } else {
                &sync.input_border
            },
        );
        let input_style = self.input.style();
        let _ = input_style.set_property("background-color", &sync.input_background);
        let _ = input_style.set_property("font-family", &sync.font_family);
        let _ = input_style.set_property("font-size", &format!("{}px", sync.font_size));
        let _ = input_style.set_property("line-height", &format!("{}px", sync.line_height));
        let _ = input_style.set_property("letter-spacing", &format!("{}px", sync.letter_spacing));
        self.label.set_text_content(Some(&sync.label));
        let _ = self
            .label
            .style()
            .set_property("font-size", &format!("{}px", sync.label_font_size));

        if sync.session != self.session {
            self.session = sync.session;
            self.input.set_value(&sync.value);
            let _ = self
                .input
                .set_attribute("selectionStart", &sync.selection_start.to_string());
            let _ = self
                .input
                .set_attribute("selectionEnd", &sync.selection_end.to_string());
            self.input.set_size(sync.size.max(1.0) as u32);
        }

        // The suggestions button (`setSparkleButton`/`setStopButton`,
        // hidden without name providers).
        match sync.button.as_str() {
            "sparkle" | "stop" => {
                let _ = self.button.style().set_property("display", "flex");
                let icon_class = if sync.button == "stop" {
                    "codicon codicon-stop-circle"
                } else {
                    "codicon codicon-sparkle"
                };
                if self.button.first_element_child().map(|child| child.class_name())
                    != Some(icon_class.to_string())
                {
                    self.button.set_inner_html("");
                    let icon = el("span", icon_class);
                    let _ = self.button.append_child(&icon);
                }
                let _ = self.button.set_attribute(
                    "aria-label",
                    if sync.button == "stop" {
                        "Cancel generating new name suggestions"
                    } else {
                        "Generating new name suggestions"
                    },
                );
            }
            _ => {
                let _ = self.button.style().set_property("display", "none");
            }
        }

        // The candidate list. Monaco's list renders only the rows
        // that fit its height; with the height `setCandidates`
        // picked before the first layout that is none of them.
        let list_height = sync.list_height.unwrap_or(0.0);
        match (sync.list_height, sync.list_width) {
            (Some(height), Some(width)) => {
                let _ = self
                    .list_container
                    .style()
                    .set_property("height", &format!("{height}px"));
                let _ = self
                    .list_container
                    .style()
                    .set_property("width", &format!("{width}px"));
            }
            _ => {
                let _ = self.list_container.style().remove_property("height");
                let _ = self.list_container.style().remove_property("width");
            }
        }
        let row_height = sync.line_height + 4.0;
        let rows_height = row_height * sync.candidates.len() as f64;
        let _ = self
            .rows
            .style()
            .set_property("height", &format!("{rows_height}px"));
        let _ = self.rows.style().set_property("left", "0px");
        let _ = self.rows.style().set_property("top", "0px");
        let visible_rows = if list_height > 0.0 && row_height > 0.0 {
            ((list_height / row_height).ceil() as usize).min(sync.candidates.len())
        } else {
            0
        };
        self.rows.set_inner_html("");
        for (index, candidate) in sync.candidates.iter().take(visible_rows).enumerate() {
            let focused = index as i64 == sync.focused_candidate;
            let row = el(
                "div",
                if focused {
                    "monaco-list-row focused"
                } else {
                    "monaco-list-row"
                },
            );
            let _ = row.set_attribute("role", "listitem");
            let _ = row.set_attribute("data-index", &index.to_string());
            let _ = row.set_attribute(
                "data-parity",
                if index % 2 == 0 { "even" } else { "odd" },
            );
            if index + 1 == sync.candidates.len() {
                let _ = row.set_attribute("data-last-element", "true");
            }
            let _ = row.set_attribute("aria-setsize", &sync.candidates.len().to_string());
            let _ = row.set_attribute("aria-posinset", &(index + 1).to_string());
            let row_style = row.style();
            let _ = row_style.set_property("top", &format!("{}px", row_height * index as f64));
            let _ = row_style.set_property("height", &format!("{row_height}px"));
            // RenameCandidateView.
            let view = el("div", "rename-box rename-candidate");
            let view_style = view.style();
            let _ = view_style.set_property("display", "flex");
            let _ = view_style.set_property("column-gap", "5px");
            let _ = view_style.set_property("align-items", "center");
            let _ = view_style.set_property("height", &format!("{}px", sync.line_height));
            let _ = view_style.set_property("padding", "2px");
            let icon_container = el("div", "");
            let icon_style = icon_container.style();
            let _ = icon_style.set_property("display", "flex");
            let _ = icon_style.set_property("align-items", "center");
            let icon_size = format!("{}px", sync.line_height * 0.8);
            let _ = icon_style.set_property("width", &icon_size);
            let _ = icon_style.set_property("height", &icon_size);
            let icon = el("span", "codicon codicon-sparkle");
            let _ = icon.style().set_property(
                "display",
                if candidate.ai { "inherit" } else { "none" },
            );
            let _ = icon_container.append_child(&icon);
            let _ = view.append_child(&icon_container);
            let candidate_label = el("div", "");
            let label_style = candidate_label.style();
            let _ = label_style.set_property("font-family", &sync.font_family);
            let _ = label_style.set_property("font-size", &format!("{}px", sync.font_size));
            let _ = label_style.set_property("line-height", &format!("{}px", sync.line_height));
            candidate_label.set_text_content(Some(&candidate.name));
            let _ = view.append_child(&candidate_label);
            let _ = row.append_child(&view);
            let _ = self.rows.append_child(&row);
        }
        let list_classes = self.list.class_name();
        let base = list_classes
            .split_whitespace()
            .filter(|class| {
                !matches!(
                    *class,
                    "selection-none" | "selection-single" | "element-focused"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut classes = base;
        if !sync.candidates.is_empty() {
            classes.push_str(" selection-none");
        }
        if sync.focused_candidate >= 0 {
            classes.push_str(" element-focused");
        }
        self.list.set_class_name(&classes);

        // Placement (`_layoutBoxInPage` for an overflowing widget):
        // measure, then two passes over the preference, perfect fit
        // first. Coordinates are relative to the editor root.
        let _ = style.set_property("display", "block");
        let rect = self.dom_node.get_bounding_client_rect();
        let width = rect.width().round();
        let height = rect.height().round();
        let above_top = sync.anchor_top - height;
        let below_top = sync.anchor_top + sync.line_height;
        let absolute_above_top = sync.root_page_top + above_top;
        let absolute_below_top = sync.root_page_top + below_top;
        let fits_above = absolute_above_top >= 22.0;
        let fits_below = absolute_below_top + height <= sync.window_height - 22.0;
        // Horizontal: leave 15px clearance in the page.
        let min_limit = 15.0f64.max(sync.root_page_left - width);
        let max_limit = (sync.root_page_left + sync.root_width + width)
            .min(sync.window_width - 15.0);
        let mut left = sync.anchor_left;
        let mut absolute_left = sync.root_page_left + left;
        if absolute_left + width > max_limit {
            let delta = absolute_left - (max_limit - width);
            absolute_left -= delta;
            left -= delta;
        }
        if absolute_left < min_limit {
            let delta = absolute_left - min_limit;
            absolute_left -= delta;
            left -= delta;
        }
        let _ = absolute_left;
        let mut position = 2i64;
        let mut top = below_top;
        'passes: for pass in 1..=2 {
            for preference in &sync.preference {
                match preference {
                    1 if pass == 2 || fits_above => {
                        position = 1;
                        top = above_top;
                        break 'passes;
                    }
                    2 if pass == 2 || fits_below => {
                        position = 2;
                        top = below_top;
                        break 'passes;
                    }
                    _ => {}
                }
            }
        }
        let _ = style.set_property("top", &format!("{top}px"));
        let _ = style.set_property("left", &format!("{left}px"));
        let _ = style.set_property("visibility", "inherit");
        let _ = self
            .dom_node
            .set_attribute("monaco-visible-content-widget", "true");
        self.visible = true;
        let input_height = self.input_with_button.offset_height() as f64;
        let label_height = self.label.offset_height() as f64;
        format!(
            "{{\"position\":{position},\"width\":{width},\"height\":{height},\"inputHeight\":{input_height},\"labelHeight\":{label_height},\"inputWidth\":{}}}",
            self.input_with_button.offset_width()
        )
    }
}

fn row_index(event: &Event) -> Option<usize> {
    let target = event.target()?.dyn_into::<web_sys::Element>().ok()?;
    let row = target.closest(".monaco-list-row").ok().flatten()?;
    row.get_attribute("data-index")?.parse().ok()
}
