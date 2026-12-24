//! The editor view: DOM rendering and input, in Rust via `web-sys`.
//!
//! Owner ruling (2026-12-24): the experiment is whether a fully ported Rust
//! Monaco is performant, so the view is Rust, not JavaScript. JavaScript
//! (`web/rustaco.js`) is the shell: it loads the WASM module, exposes the
//! Monaco-shaped API, owns model/event orchestration, and executes the
//! commands this view reports. Everything that touches the DOM — skeleton,
//! lines, margin, selections, cursors, scrollbars, textarea, event
//! listeners, hit-testing, caret geometry — is here.
//!
//! DOM structure and class names follow Monaco 0.58.0 `editor/browser/view.js`
//! and its view parts; CSS is Monaco's, copied verbatim (see `css/`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use js_sys::{Array, Function, JsString, Object, Reflect};
use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    ClipboardEvent, CompositionEvent, Document, Element, Event, HtmlElement, HtmlTextAreaElement,
    KeyboardEvent, MouseEvent, Node, Range, WheelEvent,
};

const MONACO_CSS: &str = include_str!("../css/monaco-editor.css");

fn document() -> Document {
    web_sys::window().unwrap().document().unwrap()
}

fn el(tag: &str, class: &str) -> HtmlElement {
    let e = document().create_element(tag).unwrap();
    e.set_class_name(class);
    e.dyn_into::<HtmlElement>().unwrap()
}

fn set_style(e: &HtmlElement, css: &str) {
    e.style().set_css_text(css);
}

fn prop(obj: &JsValue, key: &str) -> JsValue {
    Reflect::get(obj, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}
fn prop_f64(obj: &JsValue, key: &str, default: f64) -> f64 {
    prop(obj, key).as_f64().unwrap_or(default)
}
fn prop_str(obj: &JsValue, key: &str) -> String {
    prop(obj, key).as_string().unwrap_or_default()
}

/// Creates a text node from a JS string without lossy UTF-16 conversion
/// (lone surrogates survive, as in the model).
fn text_node(s: &JsString) -> Node {
    let doc = document();
    let f: Function = Reflect::get(&doc, &JsValue::from_str("createTextNode"))
        .unwrap()
        .dyn_into()
        .unwrap();
    f.call1(&doc, s).unwrap().dyn_into::<Node>().unwrap()
}

fn js_slice(s: &JsString, start: u32, end: u32) -> JsString {
    s.slice(start, end)
}

fn inject_css() {
    let doc = document();
    if doc.get_element_by_id("rustaco-monaco-css").is_some() {
        return;
    }
    let style = el("style", "");
    style.set_id("rustaco-monaco-css");
    style.set_text_content(Some(&format!("{}\n.rustaco-scroller{{scrollbar-width:none;}}.rustaco-scroller::-webkit-scrollbar{{display:none;}}", MONACO_CSS)));
    if let Some(head) = doc.head() {
        let _ = head.append_child(&style);
    }
}

/// Font measurement result (Monaco `FontInfo` subset).
#[derive(Clone, Copy, Default)]
struct FontMetrics {
    char_width: f64,
    digit_width: f64,
    space_width: f64,
    is_monospace: bool,
}

fn measure_font(font_family: &str, font_size: f64, letter_spacing: f64) -> FontMetrics {
    // Monaco measures with a canvas / DOM probe (`fontMeasurements` in
    // base/browser/fonts.js): width of 'W' vs 'i' decides monospace, digit
    // width from '0'..'9' max. Here: hidden span probe, same idea.
    let doc = document();
    let probe = el("span", "");
    set_style(
        &probe,
        &format!(
            "position:absolute;visibility:hidden;white-space:pre;font-family:{};font-size:{}px;letter-spacing:{}px;",
            font_family, font_size, letter_spacing
        ),
    );
    let body = doc.body().unwrap();
    let _ = body.append_child(&probe);
    let width_of = |text: &str| -> f64 {
        probe.set_text_content(Some(text));
        probe.get_bounding_client_rect().width()
    };
    let char_width = width_of("mmmmmmmmmm") / 10.0;
    let narrow = width_of("iiiiiiiiii") / 10.0;
    let digit_width = (0..10)
        .map(|d| width_of(&d.to_string()))
        .fold(0.0f64, f64::max);
    let space_width = width_of("          ") / 10.0;
    let _ = body.remove_child(&probe);
    FontMetrics {
        char_width,
        digit_width,
        space_width,
        is_monospace: (char_width - narrow).abs() < 0.01,
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RenderLine {
    n: u32,
    /// Token spans: [endColumnOffset, className, backgroundOrEmpty]
    spans: Vec<(u32, String, String)>,
    /// Whole-line decoration classes.
    line_classes: Vec<String>,
    /// Margin (glyph/lines decorations) classes.
    margin_classes: Vec<String>,
    /// Inline decoration spans: [startOffset, endOffset, className]
    inline: Vec<(u32, u32, String)>,
    current: bool,
    continuation: bool,
    glyph_classes: Vec<String>,
    lines_decorations_classes: Vec<String>,
    indent: u32,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct RenderData {
    lines: Vec<RenderLine>,
    first_line: u32,
    line_count: u32,
    line_height: f64,
    content_height: f64,
    content_width: f64,
    scroll_top: f64,
    scroll_left: f64,
    /// [startLine, startCol, endLine, endCol, positionLine, positionCol]
    selections: Vec<[u32; 6]>,
    focused: bool,
    line_numbers: String,
    glyph_margin: bool,
    minimap: bool,
    render_whitespace: String,
    cursor_style: String,
    cursor_blinking: String,
    theme_base: String,
    background: String,
    foreground: String,
    font_family: String,
    font_size: f64,
    letter_spacing: f64,
    tab_size: u32,
    aria_label: String,
    read_only: bool,
    dom_read_only: bool,
    sticky_lines: Vec<u32>,
    context_menu: bool,
    glyph_lanes: u32,
    folding: bool,
}

struct Inner {
    root: HtmlElement,
    overflow_guard: HtmlElement,
    margin: HtmlElement,
    margin_overlays: HtmlElement,
    lines_content: HtmlElement,
    view_overlays: HtmlElement,
    view_lines: HtmlElement,
    cursors: HtmlElement,
    minimap: HtmlElement,
    sticky: HtmlElement,
    vslider: HtmlElement,
    hslider: HtmlElement,
    input: HtmlTextAreaElement,
    on_event: Function,
    line_els: Vec<HtmlElement>,
    first_line: u32,
    line_height: f64,
    font: FontMetrics,
    font_key: String,
    disposed: bool,
    composing: Rc<Cell<bool>>,
    closures: Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>,
    resize_observer: Option<web_sys::ResizeObserver>,
    resize_closure: Option<Closure<dyn FnMut(Array)>>,
}

/// Cloned handles handed to event handlers so no RefCell borrow is held
/// while the shell runs (it may synchronously re-render).
struct Handles {
    root: HtmlElement,
    input: HtmlTextAreaElement,
    on_event: Function,
    composing: Rc<Cell<bool>>,
}
impl Handles {
    fn emit_obj(&self, obj: &Object) -> JsValue {
        self.on_event.call1(&JsValue::NULL, obj).unwrap_or(JsValue::UNDEFINED)
    }
}

fn obj(pairs: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (k, v) in pairs {
        let _ = Reflect::set(&o, &JsValue::from_str(k), v);
    }
    o
}
fn s(v: &str) -> JsValue { JsValue::from_str(v) }
fn n(v: f64) -> JsValue { JsValue::from(v) }
fn b(v: bool) -> JsValue { JsValue::from(v) }

/// The Rust DOM view of one editor.
#[wasm_bindgen]
pub struct RustacoView {
    inner: Rc<RefCell<Inner>>,
}

#[wasm_bindgen]
impl RustacoView {
    #[wasm_bindgen(constructor)]
    pub fn new(container: HtmlElement, on_event: Function) -> RustacoView {
        std::panic::set_hook(Box::new(|info| {
            let msg = format!("rustaco panic: {info}");
            if let Ok(console) = Reflect::get(&js_sys::global(), &JsValue::from_str("console")) {
                if let Ok(error) = Reflect::get(&console, &JsValue::from_str("error")) {
                    if let Ok(f) = error.dyn_into::<Function>() {
                        let _ = f.call1(&console, &JsValue::from_str(&msg));
                    }
                }
            }
        }));
        inject_css();
        // Monaco view.js skeleton:
        // .monaco-editor > .overflow-guard > (.margin, .monaco-scrollable-element
        //   > .lines-content > (.view-overlays, .view-lines, .cursors-layer),
        //   .minimap, textarea.inputarea)
        let root = el("div", "monaco-editor no-user-select showUnused showDeprecated");
        root.set_attribute("role", "code").unwrap();
        set_style(&root, "position:relative;width:100%;height:100%;");
        let overflow_guard = el("div", "overflow-guard");
        set_style(&overflow_guard, "position:relative;overflow:hidden;width:100%;height:100%;");

        let margin = el("div", "margin");
        let _ = margin.set_attribute("role", "presentation");
        let _ = margin.set_attribute("aria-hidden", "true");
        set_style(&margin, "position:absolute;top:0;left:0;height:100%;");
        let glyph_margin = el("div", "glyph-margin");
        set_style(&glyph_margin, "position:absolute;left:0;top:0;");
        let margin_zones = el("div", "margin-view-zones");
        set_style(&margin_zones, "position:absolute;");
        let margin_overlays = el("div", "margin-view-overlays");
        let _ = margin_overlays.set_attribute("role", "presentation");
        let _ = margin_overlays.set_attribute("aria-hidden", "true");
        set_style(&margin_overlays, "position:absolute;top:0;width:100%;");
        let glyph_widgets = el("div", "glyph-margin-widgets");
        set_style(&glyph_widgets, "position:absolute;top:0;");
        let _ = margin.append_child(&glyph_margin);
        let _ = margin.append_child(&margin_zones);
        let _ = margin.append_child(&margin_overlays);
        let _ = margin.append_child(&glyph_widgets);

        let scroller = el("div", "monaco-scrollable-element editor-scrollable vs-dark rustaco-scroller");
        scroller.set_attribute("role", "presentation").unwrap();
        set_style(&scroller, "position:absolute;top:0;overflow:auto;");
        scroller.set_id("rustaco-scroller");

        let lines_content = el("div", "lines-content monaco-editor-background");
        set_style(&lines_content, "position:relative;min-width:100%;");
        let view_overlays = el("div", "view-overlays");
        set_style(&view_overlays, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        let view_lines = el("div", "view-lines monaco-mouse-cursor-text");
        set_style(&view_lines, "position:absolute;top:0;left:0;width:100%;white-space:pre;");
        view_lines.set_attribute("aria-hidden", "true").unwrap();
        let cursors = el("div", "cursors-layer");
        set_style(&cursors, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        lines_content.append_child(&view_overlays).unwrap();
        lines_content.append_child(&view_lines).unwrap();
        lines_content.append_child(&cursors).unwrap();
        scroller.append_child(&lines_content).unwrap();
        let hbar = el("div", "invisible scrollbar horizontal");
        let _ = hbar.set_attribute("role", "presentation");
        let _ = hbar.set_attribute("aria-hidden", "true");
        set_style(&hbar, "position:absolute;left:0;bottom:0;height:12px;width:100%;");
        let hslider = el("div", "slider");
        set_style(&hslider, "position:absolute;top:0;left:0;height:12px;");
        let _ = hbar.append_child(&hslider);
        let ruler = el("canvas", "decorationsOverviewRuler");
        let _ = ruler.set_attribute("aria-hidden", "true");
        set_style(&ruler, "position:absolute;top:0;right:0;width:14px;");
        let vbar = el("div", "invisible scrollbar vertical");
        let _ = vbar.set_attribute("role", "presentation");
        let _ = vbar.set_attribute("aria-hidden", "true");
        set_style(&vbar, "position:absolute;right:0;top:0;width:14px;height:100%;");
        let vslider = el("div", "slider");
        set_style(&vslider, "position:absolute;top:0;left:0;width:14px;");
        let _ = vbar.append_child(&vslider);
        let _ = scroller.append_child(&hbar);
        let _ = scroller.append_child(&ruler);
        let _ = scroller.append_child(&vbar);

        let minimap = el("div", "minimap");
        set_style(&minimap, "position:absolute;top:0;display:none;");
        let sticky = el("div", "sticky-widget");
        set_style(&sticky, "position:absolute;top:0;display:none;z-index:5;");

        let input: HtmlTextAreaElement = el("textarea", "inputarea monaco-mouse-cursor-text").dyn_into().unwrap();
        input.set_attribute("autocapitalize", "off").unwrap();
        input.set_attribute("autocomplete", "off").unwrap();
        input.set_attribute("autocorrect", "off").unwrap();
        input.set_attribute("spellcheck", "false").unwrap();
        input.set_attribute("aria-label", "Editor content").unwrap();
        input.set_attribute("aria-multiline", "true").unwrap();
        let _ = input.set_attribute("wrap", "off");
        let _ = input.set_attribute("tabindex", "0");
        let _ = input.set_attribute("aria-required", "false");
        let _ = input.set_attribute("aria-roledescription", "editor");
        let _ = input.set_attribute("aria-autocomplete", "both");
        input.set_attribute("role", "textbox").unwrap();
        set_style(&input, "position:absolute;top:0;left:0;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;outline:none;overflow:hidden;z-index:-1;");

        let cover = el("div", "monaco-editor-background textAreaCover line-numbers");
        set_style(&cover, "position:absolute;top:0;left:0;width:0;height:0;");
        let overlay_widgets = el("div", "overlayWidgets");
        set_style(&overlay_widgets, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        let _ = overlay_widgets.append_child(&sticky);
        overflow_guard.append_child(&input).unwrap();
        overflow_guard.append_child(&cover).unwrap();
        overflow_guard.append_child(&margin).unwrap();
        overflow_guard.append_child(&scroller).unwrap();
        overflow_guard.append_child(&minimap).unwrap();
        overflow_guard.append_child(&overlay_widgets).unwrap();
        root.append_child(&overflow_guard).unwrap();
        container.append_child(&root).unwrap();

        let inner = Rc::new(RefCell::new(Inner {
            root,
            overflow_guard,
            margin,
            margin_overlays,
            lines_content,
            view_overlays,
            view_lines,
            cursors,
            minimap,
            sticky,
            vslider,
            hslider,
            input,
            on_event,
            line_els: Vec::new(),
            first_line: 1,
            line_height: 21.0,
            font: FontMetrics::default(),
            font_key: String::new(),
            disposed: false,
            composing: Rc::new(Cell::new(false)),
            closures: Vec::new(),
            resize_observer: None,
            resize_closure: None,
        }));
        let view = RustacoView { inner };
        view.bind_events(&scroller);
        view
    }

    fn bind_events(&self, scroller: &HtmlElement) {
        let inner = self.inner.clone();
        let add = |target: &web_sys::EventTarget, kind: &str, mut handler: Box<dyn FnMut(&Handles, Event)>| {
            let inner2 = inner.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                let handles = {
                    let Ok(borrowed) = inner2.try_borrow() else { return };
                    if borrowed.disposed { return; }
                    Handles {
                        root: borrowed.root.clone(),
                        input: borrowed.input.clone(),
                        on_event: borrowed.on_event.clone(),
                        composing: borrowed.composing.clone(),
                    }
                };
                handler(&handles, e);
            }) as Box<dyn FnMut(Event)>);
            let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            inner.borrow_mut().closures.push((target.clone(), kind.to_string(), closure));
        };

        let input_target: web_sys::EventTarget = inner.borrow().input.clone().into();
        let root_target: web_sys::EventTarget = inner.borrow().root.clone().into();
        let content_target: web_sys::EventTarget = inner.borrow().lines_content.clone().into();
        let scroller_target: web_sys::EventTarget = scroller.clone().into();
        let window_target: web_sys::EventTarget = web_sys::window().unwrap().into();

        add(&input_target, "focus", Box::new(|i, _| {
            i.root.class_list().add_1("focused").unwrap();
            i.emit_obj(&obj(&[("type", s("focus"))]));
        }));
        add(&input_target, "blur", Box::new(|i, _| {
            i.root.class_list().remove_1("focused").unwrap();
            i.emit_obj(&obj(&[("type", s("blur"))]));
        }));
        add(&input_target, "keydown", Box::new(|i, e| {
            let e: KeyboardEvent = e.dyn_into().unwrap();
            let handled = i.emit_obj(&obj(&[
                ("type", s("keydown")), ("key", s(&e.key())), ("code", s(&e.code())),
                ("ctrl", b(e.ctrl_key())), ("meta", b(e.meta_key())),
                ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
                ("repeat", b(e.repeat())), ("composing", b(e.is_composing())),
            ]));
            if handled.as_bool() == Some(true) { e.prevent_default(); }
        }));
        add(&input_target, "input", Box::new(|i, e| {
            // During composition the textarea holds the composing text;
            // clearing it would restart the composition (Monaco/old shell
            // return early here).
            if i.composing.get() { return; }
            let value = i.input.value();
            i.input.set_value("");
            if !value.is_empty() {
                i.emit_obj(&obj(&[("type", s("input")), ("text", s(&value))]));
            }
            let _ = e;
        }));
        for (kind, name) in [("compositionstart", "compositionStart"), ("compositionupdate", "compositionUpdate"), ("compositionend", "compositionEnd")] {
            add(&input_target, kind, Box::new(move |i, e| {
                let e: CompositionEvent = e.dyn_into().unwrap();
                if name == "compositionStart" { i.composing.set(true); }
                i.emit_obj(&obj(&[("type", s(name)), ("data", s(&e.data().unwrap_or_default()))]));
                if name == "compositionEnd" {
                    i.composing.set(false);
                    i.input.set_value("");
                }
            }));
        }
        add(&input_target, "copy", Box::new(|i, e| clipboard(i, e, "copy")));
        add(&input_target, "cut", Box::new(|i, e| clipboard(i, e, "cut")));
        add(&input_target, "paste", Box::new(|i, e| {
            let e: ClipboardEvent = e.dyn_into().unwrap();
            e.prevent_default();
            if let Some(data) = e.clipboard_data() {
                let text = data.get_data("text/plain").unwrap_or_default();
                let metadata = data.get_data("vscode-editor-data").unwrap_or_default();
                i.emit_obj(&obj(&[("type", s("paste")), ("text", s(&text)), ("metadata", s(&metadata))]));
            }
        }));

        let mouse = |name: &'static str| {
            Box::new(move |i: &Handles, e: Event| {
                let e: MouseEvent = e.dyn_into().unwrap();
                let handled = i.emit_obj(&obj(&[
                    ("type", s(name)), ("x", n(e.client_x() as f64)), ("y", n(e.client_y() as f64)),
                    ("button", n(e.button() as f64)), ("buttons", n(e.buttons() as f64)),
                    ("detail", n(e.detail() as f64)),
                    ("ctrl", b(e.ctrl_key())), ("meta", b(e.meta_key())),
                    ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
                ]));
                if handled.as_bool() == Some(true) { e.prevent_default(); }
            }) as Box<dyn FnMut(&Handles, Event)>
        };
        add(&content_target, "mousedown", mouse("mousedown"));
        add(&window_target, "mousemove", mouse("mousemove"));
        add(&window_target, "mouseup", mouse("mouseup"));
        add(&root_target, "contextmenu", mouse("contextmenu"));
        add(&root_target, "wheel", Box::new(|i, e| {
            let e: WheelEvent = e.dyn_into().unwrap();
            i.emit_obj(&obj(&[
                ("type", s("wheel")), ("deltaX", n(e.delta_x())), ("deltaY", n(e.delta_y())),
                ("deltaMode", n(e.delta_mode() as f64)),
                ("ctrl", b(e.ctrl_key())), ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
            ]));
        }));
        add(&scroller_target, "scroll", Box::new(|i, e| {
            let t: HtmlElement = e.target().unwrap().dyn_into().unwrap();
            i.emit_obj(&obj(&[
                ("type", s("scroll")), ("scrollTop", n(t.scroll_top() as f64)),
                ("scrollLeft", n(t.scroll_left() as f64)),
            ]));
        }));
        for (kind, name) in [("dragstart", "dragstart"), ("dragover", "dragover"), ("drop", "drop"), ("dragend", "dragend")] {
            add(&root_target, kind, Box::new(move |i, e| {
                e.prevent_default();
                let mut text = String::new();
                let mut files = 0.0;
                if let Ok(de) = e.clone().dyn_into::<web_sys::DragEvent>() {
                    if let Some(dt) = de.data_transfer() {
                        text = dt.get_data("text/plain").unwrap_or_default();
                        files = prop_f64(&prop(&dt, "files"), "length", 0.0);
                    }
                    i.emit_obj(&obj(&[
                        ("type", s(name)), ("text", s(&text)), ("files", n(files)),
                        ("x", n(de.client_x() as f64)), ("y", n(de.client_y() as f64)),
                    ]));
                }
            }));
        }

        // ResizeObserver -> layout event.
        let inner2 = inner.clone();
        let closure = Closure::wrap(Box::new(move |_entries: Array| {
            let handles = {
                let Ok(borrowed) = inner2.try_borrow() else { return };
                if borrowed.disposed { return; }
                Handles {
                    root: borrowed.root.clone(),
                    input: borrowed.input.clone(),
                    on_event: borrowed.on_event.clone(),
                    composing: borrowed.composing.clone(),
                }
            };
            let r = handles.root.get_bounding_client_rect();
            handles.emit_obj(&obj(&[("type", s("resize")), ("width", n(r.width())), ("height", n(r.height()))]));
        }) as Box<dyn FnMut(Array)>);
        if let Ok(observer) = web_sys::ResizeObserver::new(closure.as_ref().unchecked_ref()) {
            observer.observe(&inner.borrow().root);
            let mut b = inner.borrow_mut();
            b.resize_observer = Some(observer);
            b.resize_closure = Some(closure);
        }
    }

    /// Renders one frame. `meta` is a JSON string (RenderData), `texts` the
    /// line texts as JS strings in the same order as meta.lines.
    #[wasm_bindgen(js_name = render)]
    pub fn render(&self, meta: &str, texts: Array) {
        let data: RenderData = serde_json::from_str(meta).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.disposed { return; }
        inner.first_line = data.first_line.max(1);
        inner.line_height = data.line_height.max(1.0);
        let lh = inner.line_height;

        // Font measurement (remeasureFonts path): remeasure when font changes.
        let font_key = format!("{}|{}|{}", data.font_family, data.font_size, data.letter_spacing);
        if font_key != inner.font_key {
            inner.font = measure_font(&data.font_family, data.font_size, data.letter_spacing);
            inner.font_key = font_key;
        }
        let char_w = if inner.font.char_width > 0.0 { inner.font.char_width } else { data.font_size * 0.6 };
        let digit_w = if inner.font.digit_width > 0.0 { inner.font.digit_width } else { char_w };

        // Layout (core view_model arithmetic, mirrored for DOM placement).
        let root_rect = inner.root.get_bounding_client_rect();
        let width = root_rect.width();
        let height = root_rect.height();
        let glyph_w = if data.glyph_margin { lh * data.glyph_lanes as f64 } else { 0.0 };
        let digits = format!("{}", data.line_count.max(1)).len() as f64;
        let numbers_w = if data.line_numbers == "off" { 0.0 } else { (digits.max(5.0) * digit_w).round() };
        // Monaco: lineDecorationsWidth default 10, +16 for folding controls.
        let decorations_w = 10.0 + if data.folding { 16.0 } else { 0.0 };
        let margin_w = glyph_w + numbers_w + decorations_w;
        let minimap_w = if data.minimap { 80.0 } else { 0.0 };
        let content_w = (width - margin_w - minimap_w).max(0.0);

        for base in ["vs", "vs-dark", "hc-black", "hc-light"] {
            let _ = inner.root.class_list().toggle_with_force(base, base == data.theme_base);
        }
        let _ = inner.root.class_list().toggle_with_force("focused", data.focused);
        let font_family = if data.font_family.trim() == "monospace" {
            "monospace, \"Droid Sans Mono\", monospace".to_string()
        } else { data.font_family.clone() };
        set_style(&inner.root, &format!(
            "position:relative;width:100%;height:100%;font-family:{};font-size:{}px;line-height:{}px;letter-spacing:{}px;tab-size:{};font-feature-settings:\"liga\" 0, \"calt\" 0;background:{};color:{};",
            font_family, data.font_size, lh, data.letter_spacing, data.tab_size, data.background, data.foreground));
        let _ = inner.input.set_attribute("aria-label", &data.aria_label);
        inner.input.set_read_only(data.read_only && data.dom_read_only);

        set_style(&inner.margin, &format!("position:absolute;top:0;left:0;width:{}px;height:{}px;", margin_w, height + lh));
        set_style(&inner.margin_overlays, &format!("position:absolute;top:0;width:{}px;height:{}px;", margin_w, height + lh));
        set_style(&inner.input, &format!("position:absolute;top:0;left:{}px;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;outline:none;overflow:hidden;z-index:-1;", margin_w));
        let scroller = inner.overflow_guard.children().item(3).unwrap().dyn_into::<HtmlElement>().unwrap();
        set_style(&scroller, &format!("position:absolute;top:0;left:{}px;width:{}px;height:100%;overflow:auto;", margin_w, content_w + minimap_w));
        set_style(&inner.lines_content, &format!("position:relative;min-width:{}px;height:{}px;", data.content_width.max(content_w), data.content_height));
        set_style(&inner.view_lines, &format!("position:absolute;top:{}px;left:0;width:100%;height:{}px;white-space:pre;", (data.first_line.saturating_sub(1)) as f64 * lh, data.lines.len() as f64 * lh));
        set_style(&inner.view_overlays, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        set_style(&inner.cursors, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        if data.minimap {
            set_style(&inner.minimap, &format!("position:absolute;top:0;left:{}px;width:{}px;height:100%;", margin_w + content_w, minimap_w));
        } else {
            set_style(&inner.minimap, "display:none;");
        }
        if (scroller.scroll_top() as f64 - data.scroll_top).abs() > 0.5 {
            scroller.set_scroll_top(data.scroll_top as i32);
        }
        if (scroller.scroll_left() as f64 - data.scroll_left).abs() > 0.5 {
            scroller.set_scroll_left(data.scroll_left as i32);
        }
        let _ = height;

        // Lines.
        let doc = document();
        let frag = doc.create_document_fragment();
        let margin_frag = doc.create_document_fragment();
        inner.line_els.clear();
        for (idx, line) in data.lines.iter().enumerate() {
            let text: JsString = texts.get(idx as u32).dyn_into().unwrap_or_else(|_| JsString::from(""));
            let mut classes = String::from("view-line");
            for c in &line.line_classes { classes.push(' '); classes.push_str(c); }
            if line.current && data.focused { classes.push_str(" current-line"); }
            let line_el = el("div", &classes);
            let _ = line_el.set_attribute("data-line", &line.n.to_string());
            set_style(&line_el, &format!("top:{}px;height:{}px;line-height:{}px;", idx as f64 * lh, lh, lh));
            let outer = el("span", "");
            append_spans(&outer, &text, line, &data.render_whitespace);
            let _ = line_el.append_child(&outer);
            frag.append_child(&line_el).ok();
            inner.line_els.push(line_el);

            // Margin overlay: line number + glyph/lines decorations.
            let m = el("div", "");
            set_style(&m, &format!("position:absolute;top:{}px;width:100%;height:{}px;", (data.first_line.saturating_sub(1) as f64 + idx as f64) * lh - data.scroll_top, lh));
            if line.current && data.focused {
                let cur = el("div", "current-line current-line-margin-both");
                set_style(&cur, &format!("width:{}px;height:{}px;", margin_w, lh));
                let _ = m.append_child(&cur);
            }
            if data.line_numbers != "off" && !line.continuation {
                let label = match data.line_numbers.as_str() {
                    "relative" => {
                        let cur = data.selections.first().map(|s| s[4]).unwrap_or(1);
                        if line.n == cur { line.n.to_string() } else { (line.n as i64 - cur as i64).unsigned_abs().to_string() }
                    }
                    "interval" => if line.n % 10 == 0 { line.n.to_string() } else { String::new() },
                    _ => line.n.to_string(),
                };
                let parity = if line.n % 2 == 0 { "lh-even" } else { "lh-odd" };
                let num = el("div", &format!("line-numbers {}{}", parity, if line.current { " active-line-number" } else { "" }));
                set_style(&num, &format!("position:absolute;left:{}px;width:{}px;text-align:right;", glyph_w, numbers_w));
                num.set_text_content(Some(&label));
                let _ = m.append_child(&num);
            }
            for c in line.margin_classes.iter().chain(line.glyph_classes.iter()) {
                let d = el("div", c);
                set_style(&d, &format!("position:absolute;left:0;width:{}px;height:{}px;", glyph_w.max(lh), lh));
                let _ = m.append_child(&d);
            }
            for c in &line.lines_decorations_classes {
                let d = el("div", c);
                set_style(&d, &format!("position:absolute;left:{}px;width:{}px;height:{}px;", glyph_w + numbers_w, decorations_w, lh));
                let _ = m.append_child(&d);
            }
            let _ = margin_frag.append_child(&m);
        }
        inner.view_lines.replace_children_with_node_1(&frag);
        inner.margin_overlays.replace_children_with_node_1(&margin_frag);

        // Sticky scroll widget (line numbers of enclosing scopes).
        if data.sticky_lines.is_empty() {
            set_style(&inner.sticky, "display:none;");
        } else {
            set_style(&inner.sticky, &format!("position:absolute;top:0;left:{}px;width:{}px;z-index:5;", margin_w, content_w));
            let sfrag = doc.create_document_fragment();
            for &n in &data.sticky_lines {
                let d = el("div", "sticky-line");
                set_style(&d, &format!("height:{}px;line-height:{}px;", lh, lh));
                d.set_text_content(Some(&n.to_string()));
                let _ = sfrag.append_child(&d);
            }
            inner.sticky.replace_children_with_node_1(&sfrag);
        }

        // View overlays: current line + indent guides, then selections.
        let overlay_frag = doc.create_document_fragment();
        for (idx, line) in data.lines.iter().enumerate() {
            let top = (data.first_line.saturating_sub(1) as f64 + idx as f64) * lh;
            if line.current && data.focused {
                let wrap = el("div", "");
                set_style(&wrap, &format!("position:absolute;top:{}px;height:{}px;line-height:{}px;width:100%;", top, lh, lh));
                let cur = el("div", "current-line current-line-exact");
                set_style(&cur, &format!("width:{}px;height:{}px;", content_w, lh));
                let _ = wrap.append_child(&cur);
                let _ = overlay_frag.append_child(&wrap);
            }
            let tab = data.tab_size.max(1);
            let levels = line.indent / tab;
            for level in 0..levels {
                let wrap = el("div", "");
                set_style(&wrap, &format!("position:absolute;top:{}px;height:{}px;line-height:{}px;", top, lh, lh));
                let guide = el("div", &format!("core-guide core-guide-indent lvl-{} vertical", level));
                set_style(&guide, &format!("left:{}px;width:{}px;height:{}px;", level as f64 * tab as f64 * char_w, char_w, lh));
                let _ = wrap.append_child(&guide);
                let _ = overlay_frag.append_child(&wrap);
            }
        }
        render_selections(&inner, &data, lh, overlay_frag);
        // Custom scrollbar sliders (native bar hidden).
        let vtrack = height;
        let vsize = if data.content_height > 0.0 { (vtrack * vtrack / data.content_height).min(vtrack) } else { vtrack };
        let vmax = (data.content_height - height).max(1.0);
        let vtop = (vtrack - vsize) * (data.scroll_top / vmax).clamp(0.0, 1.0);
        set_style(&inner.vslider, &format!("position:absolute;top:{}px;left:0;width:14px;height:{}px;background:var(--vscode-scrollbarSlider-background, rgba(121,121,121,0.4));", vtop, vsize));
        let htrack = content_w;
        let hsize = if data.content_width > htrack && data.content_width > 0.0 { htrack * htrack / data.content_width } else { htrack };
        set_style(&inner.hslider, &format!("position:absolute;top:0;left:{}px;height:12px;width:{}px;background:var(--vscode-scrollbarSlider-background, rgba(121,121,121,0.4));", data.scroll_left.min((htrack - hsize).max(0.0)), hsize));
    }

    #[wasm_bindgen(js_name = focus)]
    pub fn focus(&self) {
        let _ = self.inner.borrow().input.focus();
    }
    #[wasm_bindgen(js_name = hasTextFocus)]
    pub fn has_text_focus(&self) -> bool {
        let inner = self.inner.borrow();
        document().active_element().map(|a| a == *inner.input.as_ref()).unwrap_or(false)
    }
    #[wasm_bindgen(js_name = getDomNode)]
    pub fn get_dom_node(&self) -> HtmlElement {
        self.inner.borrow().root.clone()
    }
    #[wasm_bindgen(js_name = getInputNode)]
    pub fn get_input_node(&self) -> HtmlTextAreaElement {
        self.inner.borrow().input.clone()
    }
    /// Font metrics as JSON (FontInfo subset); forces remeasurement.
    #[wasm_bindgen(js_name = remeasureFonts)]
    pub fn remeasure_fonts(&self, font_family: &str, font_size: f64, letter_spacing: f64) -> String {
        let mut inner = self.inner.borrow_mut();
        inner.font = measure_font(font_family, font_size, letter_spacing);
        inner.font_key = format!("{}|{}|{}", font_family, font_size, letter_spacing);
        format!(
            "{{\"charWidth\":{},\"digitWidth\":{},\"spaceWidth\":{},\"isMonospace\":{}}}",
            inner.font.char_width, inner.font.digit_width, inner.font.space_width, inner.font.is_monospace
        )
    }
    /// Caret box for a position, JSON {left,top,height} relative to the
    /// lines-content origin, or null when the line is not rendered.
    #[wasm_bindgen(js_name = caretBox)]
    pub fn caret_box(&self, line: u32, column: u32) -> JsValue {
        let inner = self.inner.borrow();
        match caret_box(&inner, line, column) {
            Some((left, top)) => obj(&[("left", n(left)), ("top", n(top)), ("height", n(inner.line_height))]).into(),
            None => JsValue::NULL,
        }
    }
    /// Position at a viewport point as JSON {lineNumber,column,target},
    /// target: contentText|contentEmpty|margin|textarea|outside.
    #[wasm_bindgen(js_name = positionFromPoint)]
    pub fn position_from_point(&self, x: f64, y: f64) -> JsValue {
        let inner = self.inner.borrow();
        position_from_point(&inner, x, y)
    }
    #[wasm_bindgen(js_name = setInputPosition)]
    pub fn set_input_position(&self, left: f64, top: f64) {
        let inner = self.inner.borrow();
        set_style(&inner.input, &format!(
            "position:absolute;top:{}px;left:{}px;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;outline:none;overflow:hidden;z-index:-1;",
            top, left));
    }
    #[wasm_bindgen(js_name = dispose)]
    pub fn dispose(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.disposed = true;
        if let Some(o) = inner.resize_observer.take() { o.disconnect(); }
        for (target, kind, closure) in inner.closures.drain(..) {
            let _ = target.remove_event_listener_with_callback(&kind, closure.as_ref().unchecked_ref());
        }
        inner.root.remove();
        inner.resize_closure = None;
    }
}

fn clipboard(inner: &Handles, e: Event, kind: &str) {
    let e: ClipboardEvent = e.dyn_into().unwrap();
    e.prevent_default();
    // The shell returns {text, html, metadata} synchronously.
    let result = inner.emit_obj(&obj(&[("type", s(kind))]));
    if let Some(data) = e.clipboard_data() {
        let text = prop_str(&result, "text");
        let html = prop_str(&result, "html");
        let metadata = prop_str(&result, "metadata");
        let _ = data.set_data("text/plain", &text);
        if !html.is_empty() {
            let _ = data.set_data("text/html", &html);
        }
        if !metadata.is_empty() {
            let _ = data.set_data("vscode-editor-data", &metadata);
        }
    }
}

fn append_spans(line_el: &HtmlElement, text: &JsString, line: &RenderLine, render_whitespace: &str) {
    let len = text.length();
    if len == 0 {
        // Monaco renders an empty line with a <br> via span; keep height via CSS.
        let span = el("span", "");
        span.set_text_content(Some(""));
        let _ = line_el.append_child(&span);
        return;
    }
    if line.spans.is_empty() && line.inline.is_empty() {
        let _ = line_el.append_child(&text_node(text));
        return;
    }
    // Merge token spans with inline decoration spans by segmenting at all
    // boundaries.
    let mut bounds: Vec<u32> = vec![0, len];
    for (end, _, _) in &line.spans { bounds.push((*end).min(len)); }
    for (a, b, _) in &line.inline { bounds.push((*a).min(len)); bounds.push((*b).min(len)); }
    bounds.sort_unstable();
    bounds.dedup();
    for w in bounds.windows(2) {
        let (start, end) = (w[0], w[1]);
        if start >= end { continue; }
        let mut class = String::new();
        let mut bg = String::new();
        for (span_end, cls, background) in &line.spans {
            if start < *span_end {
                class = cls.clone();
                bg = background.clone();
                break;
            }
        }
        for (a, b, cls) in &line.inline {
            if start >= *a && start < *b {
                if !class.is_empty() { class.push(' '); }
                class.push_str(cls);
            }
        }
        let span = el("span", &class);
        if !bg.is_empty() {
            set_style(&span, &format!("background-color:{};", bg));
        }
        let slice = js_slice(text, start, end);
        if render_whitespace == "all" || render_whitespace == "boundary" || render_whitespace == "trailing" {
            // Whitespace rendering: spaces/tabs get Monaco's classes via a
            // nested span per run. Simplified: mark the segment.
            let text_str = String::from(&slice);
            if text_str.chars().all(|c| c == ' ' || c == '\t') && !text_str.is_empty() {
                let _ = span.class_list().add_1("mtkw");
            }
        }
        let _ = span.append_child(&text_node(&slice));
        let _ = line_el.append_child(&span);
    }
}

fn line_el(inner: &Inner, line: u32) -> Option<&HtmlElement> {
    if line >= inner.first_line {
        inner.line_els.get((line - inner.first_line) as usize)
    } else {
        None
    }
}

/// Text node + offset for a 1-based column in a rendered line.
fn text_position(el: &HtmlElement, column: u32) -> Option<(Node, u32)> {
    let mut remaining = column.saturating_sub(1);
    let walker = document().create_tree_walker(el).ok()?;
    // TreeWalker default shows all nodes; filter to text (nodeType 3).
    let mut last: Option<Node> = None;
    while let Ok(Some(node)) = walker.next_node() {
        if node.node_type() != 3 { continue; }
        let len = node.text_content().map(|t| t.encode_utf16().count() as u32).unwrap_or(0);
        last = Some(node.clone());
        if remaining <= len {
            return Some((node, remaining));
        }
        remaining -= len;
    }
    last.map(|node| {
        let len = node.text_content().map(|t| t.encode_utf16().count() as u32).unwrap_or(0);
        (node, len)
    })
}

fn caret_box(inner: &Inner, line: u32, column: u32) -> Option<(f64, f64)> {
    let el = line_el(inner, line)?;
    let base = inner.lines_content.get_bounding_client_rect();
    let line_rect = el.get_bounding_client_rect();
    let mut left = line_rect.left();
    if let Some((node, offset)) = text_position(el, column) {
        if let Ok(range) = document().create_range() {
            let _ = range.set_start(&node, offset);
            let _ = range.collapse_with_to_start(true);
            if let Some(rects) = range.get_client_rects() {
                if rects.length() > 0 { left = rects.item(0).unwrap().left(); }
            }
        }
    }
    Some((left - base.left(), line_rect.top() - base.top()))
}

fn selection_boxes(inner: &Inner, line: u32, from: u32, to: u32, continues: bool, lh: f64) -> Vec<(f64, f64, f64)> {
    let Some(el) = line_el(inner, line) else { return Vec::new() };
    let base = inner.lines_content.get_bounding_client_rect();
    let line_rect = el.get_bounding_client_rect();
    let top = line_rect.top() - base.top();
    let Some((from_node, from_off)) = text_position(el, from) else {
        return vec![(line_rect.left() - base.left(), top, 6.0)];
    };
    let (to_node, to_off) = text_position(el, to.max(from)).unwrap_or((from_node.clone(), from_off));
    let mut boxes = Vec::new();
    if let Ok(range) = document().create_range() {
        let _ = range.set_start(&from_node, from_off);
        let _ = range.set_end(&to_node, to_off);
        if let Some(rects) = range.get_client_rects() {
            for i in 0..rects.length() {
                let r = rects.item(i).unwrap();
                if r.width() > 0.0 {
                    boxes.push((r.left() - base.left(), top, r.width()));
                }
            }
        }
    }
    if continues {
        let end_left = boxes.last().map(|(l, _, w)| l + w).unwrap_or(line_rect.left() - base.left());
        boxes.push((end_left, top, 6.0));
    }
    let _ = lh;
    boxes
}

fn render_selections(inner: &Inner, data: &RenderData, lh: f64, overlay_frag: web_sys::DocumentFragment) {
    let doc = document();
    let cursor_frag = doc.create_document_fragment();
    for sel in &data.selections {
        let [sl, sc, el_line, ec, pl, pc] = *sel;
        if !(sl == el_line && sc == ec) {
            for ln in sl..=el_line {
                let from = if ln == sl { sc } else { 1 };
                // End column for full lines is resolved by geometry: use a
                // large column, text_position clamps to line end.
                let to = if ln == el_line { ec } else { u32::MAX / 2 };
                for (left, top, width) in selection_boxes(inner, ln, from, to, ln < el_line, lh) {
                    let d = el("div", "selected-text");
                    set_style(&d, &format!(
                        "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;background:var(--vscode-editor-selectionBackground, rgba(38,79,120,.55));",
                        left, top, width, lh));
                    let _ = overlay_frag.append_child(&d);
                }
            }
        }
        if data.focused {
            if let Some((left, top)) = caret_box(inner, pl, pc) {
                let (class, width) = match data.cursor_style.as_str() {
                    "block" => ("cursor cursor-block", inner.font.char_width.max(2.0)),
                    "underline" => ("cursor cursor-underline", inner.font.char_width.max(2.0)),
                    "line-thin" => ("cursor", 1.0),
                    _ => ("cursor", 2.0),
                };
                let blink = match data.cursor_blinking.as_str() {
                    "solid" => "",
                    "smooth" => "cursor-smooth-caret-animation",
                    "phase" => "cursor-phase",
                    "expand" => "cursor-expand",
                    _ => "cursor-blink",
                };
                let d = el("div", &format!("{} monaco-mouse-cursor-text {}", class, blink));
                let height = if data.cursor_style == "underline" { 2.0 } else { lh };
                let top = if data.cursor_style == "underline" { top + lh - 2.0 } else { top };
                set_style(&d, &format!(
                    "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;background:var(--vscode-editorCursor-foreground, #aeafad);",
                    left, top, width, height));
                let _ = cursor_frag.append_child(&d);
            }
        }
    }
    inner.view_overlays.replace_children_with_node_1(&overlay_frag);
    inner.cursors.replace_children_with_node_1(&cursor_frag);
}

fn position_from_point(inner: &Inner, x: f64, y: f64) -> JsValue {
    let doc = document();
    // Margin?
    let margin_rect = inner.margin.get_bounding_client_rect();
    let in_margin = x >= margin_rect.left() && x < margin_rect.right()
        && y >= margin_rect.top() && y <= margin_rect.bottom();
    // Browser caret hit-testing.
    let mut node: Option<Node> = None;
    let mut offset: u32 = 0;
    if let Ok(f) = Reflect::get(&doc, &JsValue::from_str("caretPositionFromPoint")) {
        if let Ok(f) = f.dyn_into::<Function>() {
            if let Ok(cp) = f.call2(&doc, &JsValue::from(x), &JsValue::from(y)) {
                if !cp.is_null() && !cp.is_undefined() {
                    node = prop(&cp, "offsetNode").dyn_into::<Node>().ok();
                    offset = prop_f64(&cp, "offset", 0.0) as u32;
                }
            }
        }
    }
    if node.is_none() {
        if let Ok(f) = Reflect::get(&doc, &JsValue::from_str("caretRangeFromPoint")) {
            if let Ok(f) = f.dyn_into::<Function>() {
                if let Ok(r) = f.call2(&doc, &JsValue::from(x), &JsValue::from(y)) {
                    if let Ok(range) = r.dyn_into::<Range>() {
                        node = range.start_container().ok();
                        offset = range.start_offset().unwrap_or(0);
                    }
                }
            }
        }
    }
    if let Some(node) = node {
        let element: Option<Element> = if node.node_type() == 3 {
            node.parent_element()
        } else {
            node.clone().dyn_into::<Element>().ok()
        };
        if let Some(element) = element {
            if let Ok(Some(line_el)) = element.closest(".view-line") {
                if inner.view_lines.contains(Some(&line_el)) {
                    let line_number: u32 = line_el.get_attribute("data-line")
                        .and_then(|v| v.parse().ok()).unwrap_or(1);
                    let mut column = offset + 1;
                    if node.node_type() == 3 {
                        if let Ok(walker) = doc.create_tree_walker(&line_el) {
                            while let Ok(Some(text)) = walker.next_node() {
                                if text.node_type() != 3 { continue; }
                                if text == node { break; }
                                column += text.text_content().map(|t| t.encode_utf16().count() as u32).unwrap_or(0);
                            }
                        }
                    } else if offset == 0 {
                        column = 1;
                    } else {
                        column = u32::MAX / 2; // shell clamps to line max
                    }
                    return obj(&[
                        ("lineNumber", n(line_number as f64)), ("column", n(column as f64)),
                        ("target", s(if in_margin { "margin" } else { "contentText" })),
                    ]).into();
                }
            }
        }
    }
    // Outside rendered lines: line from y.
    let base = inner.lines_content.get_bounding_client_rect();
    let line = (((y - base.top()) / inner.line_height).floor() as i64 + 1).max(1) as u32;
    obj(&[
        ("lineNumber", n(line as f64)), ("column", n(1.0)),
        ("target", s(if in_margin { "margin" } else { "contentEmpty" })),
    ]).into()
}

/// Monaco CSS bundle, for tests that assert verbatim pinning.
#[wasm_bindgen(js_name = monacoCss)]
pub fn monaco_css() -> String {
    MONACO_CSS.to_string()
}
