//! The hover widget DOM (`editor/contrib/hover/browser/
//! contentHoverWidget.js`, `glyphHoverWidget.js`,
//! `markdownHoverParticipant.js`, `markerHoverParticipant.js`,
//! `contentHoverStatusBar.js`, `hoverCopyButton.js` and the base
//! `hoverWidget.js`), in Rust via `web-sys` like the rest of the view.
//! The shell owns the controller state (providers, timers, parts);
//! this module builds Monaco's DOM structure and classes, syncs it
//! from the state the shell passes, measures and positions it, and
//! reports semantic events (`hoverKey`, `hoverCopy`, `hoverStatus`,
//! `hoverLink`, `hoverVerbosity`, `hoverFocus`, `hoverMouseLeave`,
//! `hoverResize`) through the view's event callback.
//!
//! Markdown blocks/inlines arrive parsed by the core (`hover.rs`);
//! codicon glyphs are not drawn (the font is milestone 8), the
//! classes match.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement, KeyboardEvent, MouseEvent};

use crate::view::{b, el, n, obj, s, set_style};
use super::color_widget::{ColorPickerDom, ColorSync};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct MarkdownContentSync {
    /// Pinned marked+DOMPurify HTML (milestone 8); empty only for the
    /// pre-`ready()` core-subset fallback in `blocks`.
    pub html: String,
    pub blocks: Vec<Value>,
    pub has_code: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct RelatedSync {
    pub label: String,
    pub message: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct RowSync {
    /// markdown | marker
    pub kind: String,
    pub contents: Vec<MarkdownContentSync>,
    pub can_increase_verbosity: Option<bool>,
    pub can_decrease_verbosity: Option<bool>,
    pub severity_label: String,
    pub icon_class: String,
    pub message: String,
    pub source: String,
    pub code_value: String,
    pub code_href: String,
    pub related: Vec<RelatedSync>,
    /// The color picker participant's row (kind `color`).
    pub color: Option<ColorSync>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct StatusActionSync {
    pub label: String,
    pub command_id: String,
    pub icon_class: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct StatusSync {
    pub actions: Vec<StatusActionSync>,
    /// The quick-fix placeholder text, when the placeholder shows.
    pub placeholder: Option<String>,
    pub placeholder_hidden: bool,
    /// Actions before the placeholder (the View Problem action).
    pub placeholder_after: usize,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct HoverSync {
    pub visible: bool,
    pub rows: Vec<RowSync>,
    pub status: Option<StatusSync>,
    /// Anchor geometry relative to the editor root.
    pub anchor_left: f64,
    pub secondary_left: f64,
    pub anchor_top: f64,
    pub line_height: f64,
    pub editor_width: f64,
    pub editor_height: f64,
    pub editor_page_top: f64,
    pub editor_page_left: f64,
    pub body_height: f64,
    pub body_width: f64,
    pub above: bool,
    pub font_size: f64,
    pub font_family: String,
    pub focus: bool,
    pub focus_part: Option<i64>,
    /// A size the user resized to, kept across shows.
    pub resized_width: f64,
    pub resized_height: f64,
    /// Participant minimum dimensions (the color picker's 302x
    /// lineHeight+8).
    pub min_width: f64,
    pub min_height: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct GlyphHoverSync {
    pub visible: bool,
    pub contents: Vec<MarkdownContentSync>,
    pub left: f64,
    pub top: f64,
    pub font_size: f64,
    pub font_family: String,
    pub line_height: f64,
}

fn scrollbar(vertical: bool) -> HtmlElement {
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
    bar
}

/// The base `HoverWidget`: container, scrollable element and contents.
struct HoverDom {
    container: HtmlElement,
    scrollable: HtmlElement,
    contents: HtmlElement,
}

fn hover_dom() -> HoverDom {
    let container = el("div", "monaco-hover fade-in hidden");
    container.set_tab_index(0);
    let _ = container.set_attribute("role", "tooltip");
    let scrollable = el("div", "monaco-scrollable-element");
    let _ = scrollable.set_attribute("role", "presentation");
    set_style(&scrollable, "position:relative;overflow:hidden;");
    let contents = el("div", "monaco-hover-content");
    set_style(&contents, "overflow:auto;scrollbar-width:none;");
    let _ = scrollable.append_child(&contents);
    let _ = scrollable.append_child(&scrollbar(false));
    let _ = scrollable.append_child(&scrollbar(true));
    let _ = container.append_child(&scrollable);
    HoverDom { container, scrollable, contents }
}

fn sash(class: &str, orthogonal: bool) -> HtmlElement {
    let node = el("div", class);
    if orthogonal {
        let handle = el("div", "orthogonal-drag-handle end");
        let _ = node.append_child(&handle);
    }
    node
}

fn inline_dom(node: &Value, emit: &Emit) -> Option<HtmlElement> {
    let kind = node["type"].as_str().unwrap_or("text");
    let children = |parent: &HtmlElement| {
        if let Some(nodes) = node["children"].as_array() {
            for child in nodes {
                if child["type"].as_str() == Some("text") {
                    if let Some(text) = child["text"].as_str() {
                        if let Some(doc) = parent.owner_document() {
                            let _ = parent.append_child(&doc.create_text_node(text));
                        }
                    }
                } else if let Some(child_el) = inline_dom(child, emit) {
                    let _ = parent.append_child(&child_el);
                }
            }
        }
    };
    match kind {
        "text" => {
            let span = el("span", "");
            span.set_text_content(node["text"].as_str());
            // A bare text node keeps the rendered structure Monaco's:
            // the span is unwrapped by the caller when it has no class.
            Some(span)
        }
        "code" => {
            let code = el("code", "");
            code.set_text_content(node["text"].as_str());
            Some(code)
        }
        "strong" | "em" | "del" => {
            let element = el(kind, "");
            children(&element);
            Some(element)
        }
        "break" => Some(el("br", "")),
        "icon" => {
            let name = node["text"].as_str().unwrap_or("");
            Some(el("span", &format!("codicon codicon-{name}")))
        }
        "link" => {
            let link = el("a", "");
            let href = node["href"].as_str().unwrap_or("");
            let _ = link.set_attribute("href", href);
            if let Some(title) = node["title"].as_str() {
                link.set_title(title);
            }
            children(&link);
            let emit = emit.clone();
            let href = href.to_string();
            let command = node["command"].as_str().unwrap_or("").to_string();
            let command_args = node["commandArgs"].as_str().unwrap_or("").to_string();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                e.prevent_default();
                e.stop_propagation();
                emit(&obj(&[
                    ("type", s("hoverLink")),
                    ("href", s(&href)),
                    ("command", s(&command)),
                    ("commandArgs", s(&command_args)),
                ]));
            }) as Box<dyn FnMut(Event)>);
            let _ = link
                .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
            closure.forget();
            Some(link)
        }
        "html" => {
            let tag = node["tag"].as_str().unwrap_or("span");
            let element = el(tag, "");
            if tag == "a" {
                if let Some(href) = node["href"].as_str() {
                    let _ = element.set_attribute("href", href);
                }
            }
            children(&element);
            Some(element)
        }
        _ => None,
    }
}

fn append_inlines(parent: &HtmlElement, inlines: &Value, emit: &Emit) {
    if let Some(nodes) = inlines.as_array() {
        for node in nodes {
            if node["type"] == "text" {
                let text = node["text"].as_str().unwrap_or("");
                if !text.is_empty() {
                    let _ = parent.append_child(
                        &crate::view::document().create_text_node(text),
                    );
                }
                continue;
            }
            if let Some(element) = inline_dom(node, emit) {
                let _ = parent.append_child(&element);
            }
        }
    }
}

/// The rendered markdown of one markdown string
/// (`div.rendered-markdown` with its blocks). Pinned HTML is set
/// directly; link clicks are reported as `hoverLink` for the shell's
/// opener/command routing, and code blocks take the editor font.
pub(crate) fn rendered_markdown(content: &MarkdownContentSync, emit: &Emit, font_family: &str, font_size: f64) -> HtmlElement {
    let root = el("div", "rendered-markdown");
    if !content.html.is_empty() {
        root.set_inner_html(&content.html);
        if let Ok(codes) = root.query_selector_all("div.code") {
            for i in 0..codes.length() {
                if let Some(code) = codes.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok()) {
                    set_style(
                        &code,
                        &format!("font-family:{font_family};font-size:{font_size}px;"),
                    );
                }
            }
        }
        if let Ok(links) = root.query_selector_all("a[data-href]") {
            for i in 0..links.length() {
                let Some(link) = links.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok())
                else {
                    continue;
                };
                let href = link.get_attribute("data-href").unwrap_or_default();
                let emit = emit.clone();
                let closure = Closure::wrap(Box::new(move |e: Event| {
                    e.prevent_default();
                    e.stop_propagation();
                    // `command:<id>?<args>` links route as commands,
                    // as the core subset reported them.
                    let (command, command_args) = match href.strip_prefix("command:") {
                        Some(rest) => match rest.split_once('?') {
                            Some((id, args)) => (id.to_string(), args.to_string()),
                            None => (rest.to_string(), String::new()),
                        },
                        None => (String::new(), String::new()),
                    };
                    emit(&obj(&[
                        ("type", s("hoverLink")),
                        ("href", s(&href)),
                        ("command", s(&command)),
                        ("commandArgs", s(&command_args)),
                    ]));
                }) as Box<dyn FnMut(Event)>);
                let _ = link
                    .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
                closure.forget();
            }
        }
        return root;
    }
    let blocks = &content.blocks;
    for block in blocks {
        match block["type"].as_str() {
            Some("code") => {
                let code = el("div", "code");
                set_style(
                    &code,
                    &format!("font-family:{font_family};font-size:{font_size}px;"),
                );
                let span = el("span", "");
                let source = el("div", "monaco-tokenized-source");
                source.set_text_content(block["code"].as_str());
                let _ = span.append_child(&source);
                let _ = code.append_child(&span);
                let _ = root.append_child(&code);
            }
            Some("heading") => {
                let level = block["level"].as_u64().unwrap_or(1).clamp(1, 6);
                let heading = el(&format!("h{level}"), "");
                append_inlines(&heading, &block["inlines"], emit);
                let _ = root.append_child(&heading);
            }
            Some("hr") => {
                let _ = root.append_child(&el("hr", ""));
            }
            Some("list") => {
                let list = el(if block["ordered"].as_bool() == Some(true) { "ol" } else { "ul" }, "");
                if let Some(items) = block["items"].as_array() {
                    for item in items {
                        let li = el("li", "");
                        append_inlines(&li, item, emit);
                        let _ = list.append_child(&li);
                    }
                }
                let _ = root.append_child(&list);
            }
            _ => {
                let paragraph = el("p", "");
                append_inlines(&paragraph, &block["inlines"], emit);
                let _ = root.append_child(&paragraph);
            }
        }
    }
    root
}

fn copy_button(index: usize, emit: &Emit, closures: &mut Closures) -> HtmlElement {
    let button = el("div", "button hover-copy-button codicon codicon-copy");
    button.set_tab_index(0);
    let _ = button.set_attribute("role", "button");
    let _ = button.set_attribute("aria-label", "Copy");
    button.set_title("Copy");
    let target: web_sys::EventTarget = button.clone().into();
    let emit2 = emit.clone();
    let closure = Closure::wrap(Box::new(move |e: Event| {
        if let Ok(key) = e.clone().dyn_into::<KeyboardEvent>() {
            if key.key() != "Enter" && key.key() != " " {
                return;
            }
        }
        e.prevent_default();
        e.stop_propagation();
        emit2(&obj(&[("type", s("hoverCopy")), ("index", n(index as f64))]));
    }) as Box<dyn FnMut(Event)>);
    for kind in ["click", "keydown"] {
        let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
    }
    closures.push((target, "click".to_string(), closure));
    button
}

pub struct HoverWidgetDom {
    root: HtmlElement,
    sashes: [HtmlElement; 4], // east, west, north, south
    hover: HoverDom,
    glyph: HoverDom,
    emit: Emit,
    resize: Rc<RefCell<Option<ResizeDrag>>>,
    last_width: f64,
    last_height: f64,
    /// Live color picker widgets by session, reused across syncs.
    color_pickers: std::collections::HashMap<String, Rc<RefCell<ColorPickerDom>>>,
}

struct ResizeDrag {
    east: bool,
    north: bool,
    south: bool,
    start_x: f64,
    start_y: f64,
    width: f64,
    height: f64,
}

impl HoverWidgetDom {
    pub fn new(overlay: &HtmlElement, emit: Emit, closures: &mut Closures) -> HoverWidgetDom {
        // The resizable content widget node.
        let root = el("div", "monaco-resizable-hover");
        let _ = root.set_attribute("widgetid", "editor.contrib.resizableContentHoverWidget");
        let _ = root.set_attribute("monaco-visible-content-widget", "true");
        set_style(&root, "position:absolute;z-index:50;display:none;pointer-events:auto;");
        let sashes = [
            sash("monaco-sash vertical", false),
            sash("monaco-sash vertical disabled", false),
            sash("monaco-sash orthogonal-edge-north horizontal disabled", true),
            sash("monaco-sash orthogonal-edge-south horizontal", true),
        ];
        for node in &sashes {
            let _ = root.append_child(node);
        }
        let hover = hover_dom();
        let _ = root.append_child(&hover.container);
        let _ = overlay.append_child(&root);

        // The glyph margin hover (an overlay widget).
        let glyph = hover_dom();
        set_style(&glyph.container, "position:absolute;z-index:11;pointer-events:auto;");
        let _ = overlay.append_child(&glyph.container);

        let dom = HoverWidgetDom {
            root,
            sashes,
            hover,
            glyph,
            emit,
            resize: Rc::new(RefCell::new(None)),
            last_width: 0.0,
            last_height: 0.0,
            color_pickers: std::collections::HashMap::new(),
        };
        dom.bind(closures);
        dom
    }

    fn bind(&self, closures: &mut Closures) {
        // Keydown and mouseleave on both hover containers; focus
        // tracking on the content hover.
        for (container, which) in [
            (self.hover.container.clone(), "content"),
            (self.glyph.container.clone(), "glyph"),
        ] {
            let target: web_sys::EventTarget = container.clone().into();
            let emit = self.emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let key: KeyboardEvent = e.clone().dyn_into().unwrap();
                let handled = emit(&obj(&[
                    ("type", s("hoverKey")),
                    ("which", s(which)),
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
            let _ = target
                .add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
            closures.push((target, "keydown".to_string(), closure));

            let target: web_sys::EventTarget = container.into();
            let emit = self.emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let mouse: MouseEvent = e.dyn_into().unwrap();
                emit(&obj(&[
                    ("type", s("hoverMouseLeave")),
                    ("which", s(which)),
                    ("x", n(mouse.client_x() as f64)),
                    ("y", n(mouse.client_y() as f64)),
                ]));
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("mouseleave", closure.as_ref().unchecked_ref());
            closures.push((target, "mouseleave".to_string(), closure));
        }
        // Focus within the content hover: which part holds it.
        let target: web_sys::EventTarget = self.hover.container.clone().into();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let index = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                .and_then(|el| el.closest(".hover-row").ok().flatten())
                .and_then(|row| row.get_attribute("data-hover-part"))
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(-1.0);
            emit(&obj(&[("type", s("hoverFocus")), ("index", n(index))]));
        }) as Box<dyn FnMut(Event)>);
        let _ = target.add_event_listener_with_callback("focusin", closure.as_ref().unchecked_ref());
        closures.push((target, "focusin".to_string(), closure));

        // Sash drags resize the content hover.
        for (index, node) in self.sashes.iter().enumerate() {
            let target: web_sys::EventTarget = node.clone().into();
            let resize = self.resize.clone();
            let container = self.hover.container.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let mouse: MouseEvent = e.clone().dyn_into().unwrap();
                *resize.borrow_mut() = Some(ResizeDrag {
                    east: index == 0,
                    north: index == 2,
                    south: index == 3,
                    start_x: mouse.client_x() as f64,
                    start_y: mouse.client_y() as f64,
                    width: container.client_width() as f64,
                    height: container.client_height() as f64,
                });
                e.prevent_default();
                e.stop_propagation();
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("mousedown", closure.as_ref().unchecked_ref());
            closures.push((target, "mousedown".to_string(), closure));
        }
        let window: web_sys::EventTarget = web_sys::window().unwrap().into();
        let resize = self.resize.clone();
        let root = self.root.clone();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |e: Event| {
            let mouse: MouseEvent = e.dyn_into().unwrap();
            let mut drag = resize.borrow_mut();
            if let Some(drag) = drag.as_mut() {
                let mut width = drag.width;
                let mut height = drag.height;
                if drag.east {
                    width = (drag.width + mouse.client_x() as f64 - drag.start_x).max(150.0);
                }
                if drag.south {
                    height = (drag.height + mouse.client_y() as f64 - drag.start_y).max(28.0);
                }
                if drag.north {
                    height = (drag.height - (mouse.client_y() as f64 - drag.start_y)).max(28.0);
                }
                set_style(
                    &root,
                    &format!(
                        "position:absolute;z-index:50;display:block;pointer-events:auto;\
                         width:{width}px;height:{height}px;left:{}px;top:{}px;",
                        root.offset_left(),
                        if drag.north {
                            root.offset_top() as f64 - (height - drag.height)
                        } else {
                            root.offset_top() as f64
                        }
                    ),
                );
                emit(&obj(&[
                    ("type", s("hoverResize")),
                    ("width", n(width)),
                    ("height", n(height)),
                    ("done", b(false)),
                ]));
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = window.add_event_listener_with_callback("mousemove", closure.as_ref().unchecked_ref());
        closures.push((window.clone(), "mousemove".to_string(), closure));
        let resize = self.resize.clone();
        let emit = self.emit.clone();
        let closure = Closure::wrap(Box::new(move |_e: Event| {
            if resize.borrow_mut().take().is_some() {
                emit(&obj(&[("type", s("hoverResize")), ("done", b(true))]));
            }
        }) as Box<dyn FnMut(Event)>);
        let _ = window.add_event_listener_with_callback("mouseup", closure.as_ref().unchecked_ref());
        closures.push((window, "mouseup".to_string(), closure));
    }

    fn markdown_row(&self, row: &RowSync, index: usize, sync: &HoverSync, closures: &mut Closures) -> HtmlElement {
        let element = el("div", "hover-row hover-row-with-copy");
        element.set_tab_index(0);
        let _ = element.set_attribute("data-hover-part", &index.to_string());
        if row.can_increase_verbosity.is_some() || row.can_decrease_verbosity.is_some() {
            let actions = el("div", "verbosity-actions");
            let inner = el("div", "verbosity-actions-inner");
            for (increase, enabled) in [
                (true, row.can_increase_verbosity.unwrap_or(false)),
                (false, row.can_decrease_verbosity.unwrap_or(false)),
            ] {
                let icon = el(
                    "div",
                    &format!(
                        "codicon {} {}",
                        if increase {
                            "codicon-hover-increase-verbosity"
                        } else {
                            "codicon-hover-decrease-verbosity"
                        },
                        if enabled { "enabled" } else { "disabled" }
                    ),
                );
                icon.set_tab_index(0);
                icon.set_title(if increase {
                    "Increase Hover Verbosity"
                } else {
                    "Decrease Hover Verbosity"
                });
                if enabled {
                    let target: web_sys::EventTarget = icon.clone().into();
                    let emit = self.emit.clone();
                    let closure = Closure::wrap(Box::new(move |e: Event| {
                        if let Ok(key) = e.clone().dyn_into::<KeyboardEvent>() {
                            if key.key() != "Enter" && key.key() != " " {
                                return;
                            }
                        }
                        e.prevent_default();
                        e.stop_propagation();
                        emit(&obj(&[
                            ("type", s("hoverVerbosity")),
                            ("index", n(index as f64)),
                            ("increase", b(increase)),
                        ]));
                    }) as Box<dyn FnMut(Event)>);
                    for kind in ["click", "keydown"] {
                        let _ = target.add_event_listener_with_callback(
                            kind,
                            closure.as_ref().unchecked_ref(),
                        );
                    }
                    closures.push((target, "click".to_string(), closure));
                }
                let _ = inner.append_child(&icon);
            }
            let _ = actions.append_child(&inner);
            let _ = element.append_child(&actions);
        }
        let contents = el("div", "hover-row-contents");
        for content in &row.contents {
            let markdown_hover = el("div", "markdown-hover");
            let hover_contents = el(
                "div",
                if content.has_code {
                    "hover-contents code-hover-contents"
                } else {
                    "hover-contents"
                },
            );
            let _ = hover_contents.append_child(&rendered_markdown(
                content,
                &self.emit,
                &sync.font_family,
                sync.font_size,
            ));
            let _ = markdown_hover.append_child(&hover_contents);
            let _ = contents.append_child(&markdown_hover);
        }
        let _ = element.append_child(&contents);
        let _ = element.append_child(&copy_button(index, &self.emit, closures));
        element
    }

    fn marker_row(&self, row: &RowSync, index: usize, sync: &HoverSync, closures: &mut Closures) -> HtmlElement {
        let element = el("div", "hover-row hover-row-with-copy");
        element.set_tab_index(0);
        let _ = element.set_attribute("data-hover-part", &index.to_string());
        let container = el("div", "marker hover-contents");
        set_style(
            &container,
            &format!(
                "font-family:{};font-size:{}px;line-height:{}px;",
                sync.font_family, sync.font_size, sync.line_height
            ),
        );
        let severity = el("span", &format!("marker-severity {}", row.icon_class));
        let _ = severity.set_attribute("role", "img");
        let _ = severity.set_attribute("aria-label", &row.severity_label);
        let _ = container.append_child(&severity);
        let marker_element = el("div", "marker-message");
        let message = el("span", "");
        set_style(&message, "white-space:pre-wrap;");
        message.set_text_content(Some(&row.message));
        let _ = marker_element.append_child(&message);
        if !row.source.is_empty() || !row.code_value.is_empty() {
            if !row.code_href.is_empty() {
                let details = el("span", "");
                if !row.source.is_empty() {
                    let source = el("span", "");
                    source.set_text_content(Some(&row.source));
                    let _ = details.append_child(&source);
                }
                let link = el("a", "code-link");
                let _ = link.set_attribute("href", &row.code_href);
                let code = el("span", "");
                code.set_text_content(Some(&row.code_value));
                let _ = link.append_child(&code);
                let emit = self.emit.clone();
                let href = row.code_href.clone();
                let closure = Closure::wrap(Box::new(move |e: Event| {
                    e.prevent_default();
                    e.stop_propagation();
                    emit(&obj(&[
                        ("type", s("hoverLink")),
                        ("href", s(&href)),
                        ("command", s("")),
                        ("commandArgs", s("")),
                    ]));
                }) as Box<dyn FnMut(Event)>);
                let _ = link
                    .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
                closure.forget();
                let _ = details.append_child(&link);
                set_style(&details, "opacity:0.6;padding-left:6px;");
                let _ = marker_element.append_child(&details);
            } else {
                let details = el("span", "");
                set_style(&details, "opacity:0.6;padding-left:6px;");
                let text = if !row.source.is_empty() && !row.code_value.is_empty() {
                    format!("{}({})", row.source, row.code_value)
                } else if !row.source.is_empty() {
                    row.source.clone()
                } else {
                    format!("({})", row.code_value)
                };
                details.set_text_content(Some(&text));
                let _ = marker_element.append_child(&details);
            }
        }
        for (related_index, related) in row.related.iter().enumerate() {
            let related_container = el("div", "");
            set_style(&related_container, "margin-top:8px;");
            let link = el("a", "");
            link.set_text_content(Some(&related.label));
            set_style(&link, "cursor:pointer;");
            let emit = self.emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                e.prevent_default();
                e.stop_propagation();
                emit(&obj(&[
                    ("type", s("hoverRelated")),
                    ("index", n(index as f64)),
                    ("relatedIndex", n(related_index as f64)),
                ]));
            }) as Box<dyn FnMut(Event)>);
            let _ = link
                .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
            closures.push((link.clone().into(), "click".to_string(), closure));
            let _ = related_container.append_child(&link);
            let message = el("span", "");
            message.set_text_content(Some(&related.message));
            set_style(
                &message,
                &format!(
                    "font-family:{};font-size:{}px;line-height:{}px;",
                    sync.font_family, sync.font_size, sync.line_height
                ),
            );
            let _ = related_container.append_child(&message);
            let _ = marker_element.append_child(&related_container);
        }
        let _ = container.append_child(&marker_element);
        let _ = element.append_child(&container);
        let _ = element.append_child(&copy_button(index, &self.emit, closures));
        element
    }

    fn status_row(&self, status: &StatusSync, index: usize, closures: &mut Closures) -> HtmlElement {
        let element = el("div", "hover-row status-bar");
        element.set_tab_index(0);
        let _ = element.set_attribute("data-hover-part", &index.to_string());
        let actions = el("div", "actions");
        let placeholder = status.placeholder.as_ref().map(|text| {
            let node = el("div", "");
            node.set_text_content(Some(text));
            if status.placeholder_hidden {
                set_style(&node, "display:none;");
            }
            node
        });
        for (action_index, action) in status.actions.iter().enumerate() {
            if action_index == status.placeholder_after {
                if let Some(node) = &placeholder {
                    let _ = actions.append_child(node);
                }
            }
            let container = el("div", "action-container");
            let _ = container.set_attribute("tabindex", "0");
            let link = el("a", "action");
            let _ = link.set_attribute("role", "button");
            if let Some(icon_class) = &action.icon_class {
                let icon = el("span", &format!("icon {icon_class}"));
                let _ = link.append_child(&icon);
            }
            let label = el("span", "");
            label.set_text_content(Some(&action.label));
            let _ = link.append_child(&label);
            let _ = container.append_child(&link);
            let target: web_sys::EventTarget = container.clone().into();
            let emit = self.emit.clone();
            let container_for_rect = container.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                if let Ok(key) = e.clone().dyn_into::<KeyboardEvent>() {
                    if key.key() != "Enter" && key.key() != " " {
                        return;
                    }
                }
                e.prevent_default();
                e.stop_propagation();
                let rect = container_for_rect.get_bounding_client_rect();
                let window = web_sys::window().unwrap();
                emit(&obj(&[
                    ("type", s("hoverStatus")),
                    ("index", n(action_index as f64)),
                    ("x", n(rect.left() + window.scroll_x().unwrap_or(0.0))),
                    ("y", n(rect.top() + window.scroll_y().unwrap_or(0.0))),
                    ("width", n(rect.width())),
                    ("height", n(rect.height())),
                ]));
            }) as Box<dyn FnMut(Event)>);
            for kind in ["click", "keydown"] {
                let _ = target
                    .add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            }
            closures.push((target, "click".to_string(), closure));
            let _ = actions.append_child(&container);
        }
        if status.placeholder_after >= status.actions.len() {
            if let Some(node) = &placeholder {
                let _ = actions.append_child(node);
            }
        }
        let _ = element.append_child(&actions);
        element
    }

    /// Syncs the content hover; returns its placement as JSON
    /// (`{width,height,left,top,above}` relative to the editor root).
    pub fn sync(&mut self, sync: &HoverSync, closures: &mut Closures) -> String {
        if !sync.visible || (sync.rows.is_empty() && sync.status.is_none()) {
            let _ = self.hover.container.class_list().add_1("hidden");
            set_style(&self.root, "position:absolute;z-index:50;display:none;pointer-events:auto;");
            return "{}".to_string();
        }
        let fragment = crate::view::document().create_document_fragment();
        let mut live_sessions = Vec::new();
        for (index, row) in sync.rows.iter().enumerate() {
            if row.kind == "color" {
                if let Some(color) = &row.color {
                    live_sessions.push(color.session.clone());
                    let picker = match self.color_pickers.get(&color.session) {
                        Some(existing) => {
                            existing.borrow_mut().update(color);
                            existing.clone()
                        }
                        None => {
                            let created = ColorPickerDom::new(&self.emit, color, closures);
                            self.color_pickers
                                .insert(color.session.clone(), created.clone());
                            created
                        }
                    };
                    let root = picker.borrow().root.clone();
                    let _ = fragment.append_child(&root);
                    // Layout after insertion: the saturation box
                    // measures its laid-out size.
                    picker.borrow_mut().layout();
                }
                continue;
            }
            let element = if row.kind == "inlineHints" {
                let hints = el("div", "inlineSuggestionsHints");
                let _ = hints.set_attribute(
                    "aria-label", "There are inline completions here");
                let accept = el("span", "codicon codicon-check");
                let _ = hints.append_child(&accept);
                let label = el("span", "");
                label.set_text_content(Some(&row.message));
                let _ = hints.append_child(&label);
                hints
            } else if row.kind == "marker" {
                self.marker_row(row, index, sync, closures)
            } else {
                self.markdown_row(row, index, sync, closures)
            };
            let _ = fragment.append_child(&element);
        }
        self.color_pickers
            .retain(|session, _| live_sessions.contains(session));
        if let Some(status) = &sync.status {
            let _ = fragment.append_child(&self.status_row(status, sync.rows.len(), closures));
        }
        self.hover.contents.replace_children_with_node_1(&fragment);
        set_style(
            &self.hover.contents,
            &format!(
                "overflow:auto;scrollbar-width:none;font-size:{}px;line-height:{};\
                 font-family:-apple-system, BlinkMacSystemFont, \"Segoe WPC\", \"Segoe UI\", \
                 \"HelveticaNeue-Light\", system-ui, \"Ubuntu\", \"Droid Sans\", sans-serif;",
                sync.font_size,
                if sync.font_size > 0.0 {
                    sync.line_height / sync.font_size
                } else {
                    1.5
                }
            ),
        );
        let _ = self.hover.container.class_list().remove_1("hidden");

        // `_updateMaxDimensions` + `handleContentsChanged`: measure the
        // natural size under the maximum dimensions, then fix it.
        let max_width = (sync.editor_width * 0.66).max(750.0).max(self.last_width);
        let max_height = (sync.editor_height / 4.0).max(250.0).max(self.last_height);
        for node in [&self.hover.container, &self.hover.scrollable, &self.hover.contents] {
            let style = node.style();
            let _ = style.set_property("max-width", &format!("{max_width}px"));
            let _ = style.set_property("max-height", &format!("{max_height}px"));
            let _ = style.set_property("width", "auto");
            let _ = style.set_property("height", "auto");
        }
        // The container is absolutely positioned inside the resizable
        // node, so measure the contents at their natural width.
        let _ = self
            .hover
            .contents
            .style()
            .set_property("width", "max-content");
        let _ = self.hover.container.style().set_property(
            "--vscode-hover-maxWidth",
            &format!("{max_width}px"),
        );
        set_style(
            &self.root,
            "position:absolute;z-index:50;display:block;visibility:hidden;pointer-events:auto;left:0px;top:0px;",
        );
        let mut width = self.hover.contents.scroll_width() as f64 + 2.0;
        let mut height = self.hover.container.get_bounding_client_rect().height();
        if sync.resized_width > 0.0 {
            width = sync.resized_width;
        }
        if sync.resized_height > 0.0 {
            height = sync.resized_height;
        }
        width = width.max(sync.min_width).min(max_width);
        height = height.max(sync.min_height).min(max_height);
        for node in [&self.hover.container, &self.hover.scrollable, &self.hover.contents] {
            let style = node.style();
            let _ = style.set_property("width", &format!("{width}px"));
            let _ = style.set_property("height", &format!("{height}px"));
        }
        // Re-measure: wrapping at the fixed width may change the height.
        if sync.resized_height <= 0.0 {
            let natural = self.hover.contents.scroll_height() as f64;
            if natural > 0.0 && (natural - height).abs() > 1.0 {
                height = natural.min(max_height);
                for node in [&self.hover.container, &self.hover.scrollable, &self.hover.contents] {
                    let _ = node.style().set_property("height", &format!("{height}px"));
                }
            }
        }
        self.last_width = width;
        self.last_height = height;
        for picker in self.color_pickers.values() {
            picker.borrow_mut().layout();
        }

        // `_findPositionPreference` over the page space.
        let space_above = sync.editor_page_top + sync.anchor_top - 30.0;
        let space_below =
            sync.body_height - (sync.editor_page_top + sync.anchor_top + sync.line_height) - 24.0;
        let preference = rustaco_core::hover::position_preference(
            sync.above,
            height + 2.0,
            space_above,
            space_below,
        );
        let above = preference == 1;
        // Sashes: above enables north+east, below east+south.
        let enabled = [true, false, above, !above];
        for (sash, on) in self.sashes.iter().zip(enabled) {
            let _ = sash.class_list().toggle_with_force("disabled", !on);
        }
        // Left: the secondary anchor, kept touching the primary, then
        // clamped into the page with Monaco's 15px clearance.
        let fullwidth = sync.font_size * 1.2;
        let mut left = sync.secondary_left;
        if left < sync.anchor_left {
            left = left.max(sync.anchor_left - width + fullwidth);
        } else {
            left = left.min(sync.anchor_left + width - fullwidth);
        }
        let page_left = sync.editor_page_left + left;
        let min_limit = 15.0f64.max(sync.editor_page_left - width);
        let max_limit =
            (sync.editor_page_left + sync.editor_width + width).min(sync.body_width - 15.0);
        if page_left + width > max_limit {
            left -= page_left - (max_limit - width);
        }
        if sync.editor_page_left + left < min_limit {
            left += min_limit - (sync.editor_page_left + left);
        }
        let top = if above {
            sync.anchor_top - height - 2.0
        } else {
            sync.anchor_top + sync.line_height
        };
        set_style(
            &self.root,
            &format!(
                "position:absolute;z-index:50;display:block;pointer-events:auto;\
                 left:{left}px;top:{top}px;width:{width}px;height:{height}px;"
            ),
        );
        if sync.focus {
            let _ = self.hover.container.focus();
        } else if let Some(part) = sync.focus_part {
            if let Ok(Some(row)) = self
                .hover
                .contents
                .query_selector(&format!("[data-hover-part=\"{part}\"]"))
            {
                if let Ok(row) = row.dyn_into::<HtmlElement>() {
                    let _ = row.focus();
                }
            }
        }
        format!(
            "{{\"width\":{width},\"height\":{height},\"left\":{left},\"top\":{top},\"above\":{above}}}"
        )
    }

    /// Updates a live color picker in place (dragging must not
    /// rebuild the hover DOM under the pointer).
    pub fn update_color(&mut self, sync: &ColorSync) -> bool {
        match self.color_pickers.get(&sync.session) {
            Some(picker) => {
                picker.borrow_mut().update(sync);
                true
            }
            None => false,
        }
    }

    pub fn sync_glyph(&mut self, sync: &GlyphHoverSync) {
        if !sync.visible || sync.contents.is_empty() {
            let _ = self.glyph.container.class_list().add_1("hidden");
            return;
        }
        let fragment = crate::view::document().create_document_fragment();
        for content in &sync.contents {
            let row = el("div", "hover-row markdown-hover");
            let hover_contents = el("div", "hover-contents");
            let _ = hover_contents.append_child(&rendered_markdown(
                content,
                &self.emit,
                &sync.font_family,
                sync.font_size,
            ));
            let _ = row.append_child(&hover_contents);
            let _ = fragment.append_child(&row);
        }
        self.glyph.contents.replace_children_with_node_1(&fragment);
        set_style(
            &self.glyph.contents,
            "overflow:auto;scrollbar-width:none;\
             font-family:-apple-system, BlinkMacSystemFont, \"Segoe WPC\", \"Segoe UI\", \
             \"HelveticaNeue-Light\", system-ui, \"Ubuntu\", \"Droid Sans\", sans-serif;",
        );
        let _ = self.glyph.container.class_list().remove_1("hidden");
        set_style(
            &self.glyph.container,
            &format!(
                "position:absolute;z-index:11;pointer-events:auto;left:{}px;top:{}px;\
                 font-size:initial;line-height:1.5em;",
                sync.left, sync.top
            ),
        );
    }

    pub fn focus(&self) {
        let _ = self.hover.container.focus();
    }

    pub fn focus_part(&self, index: i64) {
        if let Ok(Some(row)) = self
            .hover
            .contents
            .query_selector(&format!("[data-hover-part=\"{index}\"]"))
        {
            if let Ok(row) = row.dyn_into::<HtmlElement>() {
                let _ = row.focus();
            }
        }
    }

    pub fn scroll_by(&self, dx: f64, dy: f64) {
        self.hover.contents.set_scroll_top(self.hover.contents.scroll_top() + dy as i32);
        self.hover.contents.set_scroll_left(self.hover.contents.scroll_left() + dx as i32);
    }

    pub fn scroll_page(&self, direction: f64) {
        let height = self.hover.contents.client_height() as f64;
        self.scroll_by(0.0, direction * height);
    }

    pub fn scroll_to(&self, bottom: bool) {
        let top = if bottom {
            self.hover.contents.scroll_height()
        } else {
            0
        };
        self.hover.contents.set_scroll_top(top);
    }
}
