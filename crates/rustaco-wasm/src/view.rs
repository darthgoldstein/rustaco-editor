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

#[path = "find_widget.rs"]
mod find_widget;
#[path = "suggest_widget.rs"]
mod suggest_widget;
#[path = "hover_widget.rs"]
mod hover_widget;
#[path = "code_action_widget.rs"]
mod code_action_widget;
#[path = "rename_widget.rs"]
mod rename_widget;
#[path = "goto_widget.rs"]
mod goto_widget;
#[path = "hints_widget.rs"]
mod hints_widget;
#[path = "color_widget.rs"]
mod color_widget;
#[path = "inline_widget.rs"]
mod inline_widget;

const MONACO_CSS: &str = include_str!("../css/monaco-editor.css");

pub(crate) fn document() -> Document {
    web_sys::window().unwrap().document().unwrap()
}

pub(crate) fn el(tag: &str, class: &str) -> HtmlElement {
    let e = document().create_element(tag).unwrap();
    e.set_class_name(class);
    e.dyn_into::<HtmlElement>().unwrap()
}

pub(crate) fn set_style(e: &HtmlElement, css: &str) {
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
    /// Overlay decoration boxes: [startOffset, endOffset, className]
    overlays: Vec<(u32, u32, String)>,
    current: bool,
    continuation: bool,
    glyph_classes: Vec<String>,
    lines_decorations_classes: Vec<String>,
    lines_decorations_tooltip: String,
    indent: u32,
    /// Injected text (inlay hints and `before`/`after` decorations).
    injected: Vec<InjectedSpan>,
    /// Extra height above this line within the window (view zones,
    /// as code lens reserves), in pixels.
    top_offset: f64,
}

/// One injected-text span of a line: text that is not in the model,
/// rendered at a model offset. `key` identifies an inlay hint part
/// for mouse events (empty for other injected text); `column` is the
/// model column a click on it maps to.
#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
struct InjectedSpan {
    offset: u32,
    text: String,
    class_name: String,
    style: String,
    key: String,
    column: u32,
}

/// One sticky-scroll line as the shell computes it from the core's
/// sticky state: the rendered line (spans and all), its line-number
/// label, and its folding icon when the line starts a folding region.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct StickyLineData {
    n: u32,
    label: String,
    /// `Some(collapsed)` when a folding icon shows.
    folding: Option<bool>,
    folding_visible: bool,
    line: RenderLine,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct StickyData {
    height: f64,
    last_relative: f64,
    scrollable_width: f64,
    scroll_with_editor: bool,
    peek: bool,
    lines: Vec<StickyLineData>,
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
    sticky: Option<StickyData>,
    context_menu: bool,
    glyph_lanes: u32,
    folding: bool,
    /// View-zone height above the rendered window, in pixels.
    zone_before: f64,
}

struct Inner {
    root: HtmlElement,
    overflow_guard: HtmlElement,
    margin: HtmlElement,
    margin_zones: HtmlElement,
    margin_overlays: HtmlElement,
    lines_content: HtmlElement,
    view_zones: HtmlElement,
    view_overlays: HtmlElement,
    view_lines: HtmlElement,
    cursors: HtmlElement,
    minimap: HtmlElement,
    sticky: HtmlElement,
    middle_dot: Option<HtmlElement>,
    floating_menu: Option<HtmlElement>,
    inline_progress: Option<HtmlElement>,
    zone_widgets: std::collections::HashMap<String, HtmlElement>,
    overlay_widgets: HtmlElement,
    find: Option<find_widget::FindWidgetDom>,
    suggest: Option<suggest_widget::SuggestWidgetDom>,
    hover: Option<hover_widget::HoverWidgetDom>,
    code_actions: Option<code_action_widget::CodeActionWidgetDom>,
    rename: Option<rename_widget::RenameWidgetDom>,
    goto: Option<goto_widget::GotoWidgetDom>,
    parameter_hints: Option<hints_widget::ParameterHintsDom>,
    code_lens: Option<hints_widget::CodeLensDom>,
    inline: Option<inline_widget::InlineDom>,
    /// The standalone color picker: its body node and widget.
    standalone_color: Option<(
        HtmlElement,
        std::rc::Rc<std::cell::RefCell<color_widget::ColorPickerDom>>,
        bool,
    )>,
    /// The injected-text spans of the last render, with their inlay
    /// hint key (empty for other injected text) and model column, so
    /// hit-testing can tell them from model text without marking the
    /// DOM.
    injected_els: Vec<(HtmlElement, String, u32)>,
    overflowing_content_widgets: HtmlElement,
    glyph_width: f64,
    line_numbers_width: f64,
    vslider: HtmlElement,
    hslider: HtmlElement,
    input: HtmlTextAreaElement,
    on_event: Function,
    line_els: Vec<HtmlElement>,
    first_line: u32,
    scroll_top: f64,
    margin_width: f64,
    decorations_left: f64,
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
    injected_els: Vec<(HtmlElement, String, u32)>,
}
impl Handles {
    fn emit_obj(&self, obj: &Object) -> JsValue {
        self.on_event.call1(&JsValue::NULL, obj).unwrap_or(JsValue::UNDEFINED)
    }
}

pub(crate) fn obj(pairs: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (k, v) in pairs {
        let _ = Reflect::set(&o, &JsValue::from_str(k), v);
    }
    o
}
pub(crate) fn s(v: &str) -> JsValue { JsValue::from_str(v) }
pub(crate) fn n(v: f64) -> JsValue { JsValue::from(v) }
pub(crate) fn b(v: bool) -> JsValue { JsValue::from(v) }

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
        let _ = margin_zones.set_attribute("role", "presentation");
        let _ = margin_zones.set_attribute("aria-hidden", "true");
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
        let view_zones = el("div", "view-zones");
        let _ = view_zones.set_attribute("role", "presentation");
        let _ = view_zones.set_attribute("aria-hidden", "true");
        set_style(&view_zones, "position:absolute;");
        let view_lines = el("div", "view-lines monaco-mouse-cursor-text");
        set_style(&view_lines, "position:absolute;top:0;left:0;width:100%;white-space:pre;");
        view_lines.set_attribute("aria-hidden", "true").unwrap();
        let cursors = el("div", "cursors-layer");
        set_style(&cursors, "position:absolute;top:0;left:0;width:100%;pointer-events:none;");
        lines_content.append_child(&view_overlays).unwrap();
        lines_content.append_child(&view_zones).unwrap();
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
        let _ = sticky.set_attribute("widgetid", "editor.contrib.stickyScrollWidget");
        set_style(&sticky, "display:none;");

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
        set_style(&overlay_widgets, "position:absolute;top:0;left:0;width:100%;");
        let _ = overlay_widgets.append_child(&sticky);
        overflow_guard.append_child(&input).unwrap();
        overflow_guard.append_child(&cover).unwrap();
        overflow_guard.append_child(&margin).unwrap();
        overflow_guard.append_child(&scroller).unwrap();
        overflow_guard.append_child(&minimap).unwrap();
        overflow_guard.append_child(&overlay_widgets).unwrap();
        root.append_child(&overflow_guard).unwrap();
        // Content widgets that may overflow the editor (rename,
        // hover) live here in Monaco's view.
        let overflowing_content_widgets = el("div", "overflowingContentWidgets");
        root.append_child(&overflowing_content_widgets).unwrap();
        container.append_child(&root).unwrap();

        let inner = Rc::new(RefCell::new(Inner {
            root,
            overflow_guard,
            margin,
            margin_zones,
            margin_overlays,
            lines_content,
            view_zones,
            view_overlays,
            view_lines,
            cursors,
            minimap,
            sticky,
            middle_dot: None,
            floating_menu: None,
            inline_progress: None,
            zone_widgets: std::collections::HashMap::new(),
            overlay_widgets,
            find: None,
            suggest: None,
            hover: None,
            code_actions: None,
            rename: None,
            goto: None,
            parameter_hints: None,
            code_lens: None,
            inline: None,
            standalone_color: None,
            injected_els: Vec::new(),
            overflowing_content_widgets,
            glyph_width: 0.0,
            line_numbers_width: 0.0,
            vslider,
            hslider,
            input,
            on_event,
            line_els: Vec::new(),
            first_line: 1,
            scroll_top: 0.0,
            margin_width: 0.0,
            decorations_left: 0.0,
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
                        injected_els: borrowed.injected_els.clone(),
                    }
                };
                handler(&handles, e);
            }) as Box<dyn FnMut(Event)>);
            let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
            inner.borrow_mut().closures.push((target.clone(), kind.to_string(), closure));
        };

        let input_target: web_sys::EventTarget = inner.borrow().input.clone().into();
        let root_target: web_sys::EventTarget = inner.borrow().root.clone().into();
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
        // A focused sticky line receives the sticky-scroll
        // keybindings (arrows, Enter, Escape).
        add(&root_target, "keydown", Box::new(|i, e| {
            let target_el = e
                .target()
                .and_then(|t| t.dyn_into::<Element>().ok());
            let in_sticky = target_el
                .as_ref()
                .and_then(|el| el.closest(".sticky-widget").ok().flatten())
                .is_some();
            if !in_sticky {
                return;
            }
            let e: KeyboardEvent = e.dyn_into().unwrap();
            let handled = i.emit_obj(&obj(&[
                ("type", s("keydown")), ("key", s(&e.key())), ("code", s(&e.code())),
                ("ctrl", b(e.ctrl_key())), ("meta", b(e.meta_key())),
                ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
                ("repeat", b(e.repeat())), ("composing", b(e.is_composing())),
            ]));
            if handled.as_bool() == Some(true) { e.prevent_default(); }
        }));
        add(&root_target, "keyup", Box::new(|i, e| {
            let e: KeyboardEvent = e.dyn_into().unwrap();
            i.emit_obj(&obj(&[
                ("type", s("keyup")), ("key", s(&e.key())), ("code", s(&e.code())),
                ("ctrl", b(e.ctrl_key())), ("meta", b(e.meta_key())),
                ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
            ]));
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
                let target_el = e.target().and_then(|t| t.dyn_into::<Element>().ok());
                let in_find_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".find-widget").ok().flatten())
                    .is_some();
                let in_suggest_widget = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest(".suggest-widget, .suggest-details-container")
                            .ok()
                            .flatten()
                    })
                    .is_some();
                let in_hover_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".monaco-hover").ok().flatten())
                    .is_some();
                let in_light_bulb = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".lightBulbWidget").ok().flatten())
                    .is_some();
                let in_rename_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".rename-box").ok().flatten())
                    .is_some();
                let in_goto_widget = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest(".zone-widget, .quick-input-widget")
                            .ok()
                            .flatten()
                    })
                    .is_some();
                let in_code_action_widget = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest(".lightBulbWidget, .context-view, .monaco-editor-overlaymessage")
                            .ok()
                            .flatten()
                    })
                    .is_some();
                let in_parameter_hints_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".parameter-hints-widget").ok().flatten())
                    .is_some();
                let in_code_lens_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".codelens-decoration").ok().flatten())
                    .is_some();
                let in_standalone_color_picker = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".standalone-colorpicker-body").ok().flatten())
                    .is_some();
                // The inlay hint part under the pointer, if any.
                let inlay_hint = target_el.as_ref().and_then(|el| {
                    i.injected_els
                        .iter()
                        .find(|(span, key, _)| {
                            !key.is_empty()
                                && !key.starts_with("color:")
                                && span.contains(Some(el))
                        })
                        .map(|(_, key, _)| key.clone())
                });
                let color_decorator = target_el.as_ref().and_then(|el| {
                    i.injected_els
                        .iter()
                        .find(|(span, key, _)| {
                            key.starts_with("color:") && span.contains(Some(el))
                        })
                        .map(|(_, key, _)| key["color:".len()..].to_string())
                });
                // Sticky-scroll widget targets: which sticky line, and
                // whether the point is on its text, its line number,
                // or its folding icon.
                let sticky_el = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest("[data-sticky-line-index]").ok().flatten()
                    });
                let sticky_index = sticky_el
                    .as_ref()
                    .and_then(|el| el.get_attribute("data-sticky-line-index"))
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(-1.0);
                let sticky_is_line = sticky_el
                    .as_ref()
                    .map(|el| el.has_attribute("data-sticky-is-line"))
                    .unwrap_or(false);
                let sticky_is_folding = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest("[data-sticky-is-folding-icon]").ok().flatten()
                    })
                    .is_some();
                let in_sticky_widget = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".sticky-widget").ok().flatten())
                    .is_some();
                // View-zone nodes carry Monaco's `monaco-view-zone` id.
                let zone_el = target_el
                    .as_ref()
                    .and_then(|el| el.closest("[monaco-view-zone]").ok().flatten());
                let view_zone_id = zone_el
                    .as_ref()
                    .and_then(|el| el.get_attribute("monaco-view-zone"));
                let in_margin_zone = zone_el
                    .as_ref()
                    .map(|el| {
                        el.closest(".margin-view-zones")
                            .ok()
                            .flatten()
                            .is_some()
                    })
                    .unwrap_or(false);
                let in_floating_menu = target_el
                    .as_ref()
                    .and_then(|el| {
                        el.closest(".floating-menu-overlay-widget").ok().flatten()
                    })
                    .is_some();
                let in_inline_progress = target_el
                    .as_ref()
                    .and_then(|el| el.closest(".inline-progress-widget").ok().flatten())
                    .is_some();
                let handled = i.emit_obj(&obj(&[
                    ("type", s(name)), ("x", n(e.client_x() as f64)), ("y", n(e.client_y() as f64)),
                    ("inFindWidget", b(in_find_widget)),
                    ("inSuggestWidget", b(in_suggest_widget)),
                    ("inHoverWidget", b(in_hover_widget)),
                    ("inCodeActionWidget", b(in_code_action_widget)),
                    ("inRenameWidget", b(in_rename_widget)),
                    ("inGotoWidget", b(in_goto_widget)),
                    ("inLightBulb", b(in_light_bulb)),
                    ("inParameterHintsWidget", b(in_parameter_hints_widget)),
                    ("inCodeLensWidget", b(in_code_lens_widget)),
                    ("inStandaloneColorPicker", b(in_standalone_color_picker)),
                    ("inlayHint", match &inlay_hint {
                        Some(key) => s(key),
                        None => JsValue::NULL,
                    }),
                    ("colorDecorator", match &color_decorator {
                        Some(key) => s(key),
                        None => JsValue::NULL,
                    }),
                    ("inStickyWidget", b(in_sticky_widget)),
                    ("stickyLineIndex", n(sticky_index)),
                    ("stickyIsLine", b(sticky_is_line)),
                    ("stickyIsFoldingIcon", b(sticky_is_folding)),
                    ("viewZoneId", match &view_zone_id {
                        Some(id) => s(id),
                        None => JsValue::NULL,
                    }),
                    ("inMarginViewZone", b(in_margin_zone)),
                    ("inFloatingMenu", b(in_floating_menu)),
                    ("inInlineProgress", b(in_inline_progress)),
                    ("button", n(e.button() as f64)), ("buttons", n(e.buttons() as f64)),
                    ("detail", n(e.detail() as f64)),
                    ("ctrl", b(e.ctrl_key())), ("meta", b(e.meta_key())),
                    ("shift", b(e.shift_key())), ("alt", b(e.alt_key())),
                ]));
                if handled.as_bool() == Some(true) { e.prevent_default(); }
            }) as Box<dyn FnMut(&Handles, Event)>
        };
        add(&root_target, "mousedown", mouse("mousedown"));
        add(&root_target, "click", mouse("click"));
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
                    injected_els: borrowed.injected_els.clone(),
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
        inner.scroll_top = data.scroll_top;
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
        inner.margin_width = margin_w;
        inner.glyph_width = glyph_w;
        inner.line_numbers_width = numbers_w;
        inner.decorations_left = glyph_w + numbers_w;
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
        set_style(&inner.view_lines, &format!("position:absolute;top:{}px;left:0;width:100%;height:{}px;white-space:pre;", (data.first_line.saturating_sub(1)) as f64 * lh + data.zone_before, data.lines.len() as f64 * lh + data.lines.last().map(|l| l.top_offset).unwrap_or(0.0)));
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
        inner.injected_els.clear();
        for (idx, line) in data.lines.iter().enumerate() {
            let text: JsString = texts.get(idx as u32).dyn_into().unwrap_or_else(|_| JsString::from(""));
            let mut classes = String::from("view-line");
            for c in &line.line_classes { classes.push(' '); classes.push_str(c); }
            if line.current && data.focused { classes.push_str(" current-line"); }
            let line_el = el("div", &classes);
            let _ = line_el.set_attribute("data-line", &line.n.to_string());
            set_style(&line_el, &format!("top:{}px;height:{}px;line-height:{}px;", idx as f64 * lh + line.top_offset, lh, lh));
            let outer = el("span", "");
            let injected = append_spans(&outer, &text, line, &data.render_whitespace);
            inner.injected_els.extend(injected);
            let _ = line_el.append_child(&outer);
            frag.append_child(&line_el).ok();
            inner.line_els.push(line_el);

            // Margin overlay: line number + glyph/lines decorations.
            let m = el("div", "");
            let _ = m.set_attribute("data-line", &line.n.to_string());
            set_style(&m, &format!("position:absolute;top:{}px;width:100%;height:{}px;", (data.first_line.saturating_sub(1) as f64 + idx as f64) * lh + data.zone_before + line.top_offset - data.scroll_top, lh));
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
            for c in line.margin_classes.iter() {
                let d = el("div", c);
                set_style(&d, &format!("position:absolute;left:0;width:{}px;height:{}px;", glyph_w.max(lh), lh));
                let _ = m.append_child(&d);
            }
            for c in if data.glyph_margin { &line.glyph_classes } else { &[][..] } {
                let d = el("div", &format!("cgmr codicon {c}"));
                set_style(&d, &format!("position:absolute;left:0;width:{}px;height:{}px;", glyph_w.max(lh), lh));
                let _ = m.append_child(&d);
            }
            for c in &line.lines_decorations_classes {
                let d = el("div", c);
                if !line.lines_decorations_tooltip.is_empty() {
                    let _ = d.set_attribute("title", &line.lines_decorations_tooltip);
                }
                set_style(&d, &format!("position:absolute;left:{}px;width:{}px;height:{}px;", glyph_w + numbers_w, decorations_w, lh));
                let _ = m.append_child(&d);
            }
            let _ = margin_frag.append_child(&m);
        }
        inner.view_lines.replace_children_with_node_1(&frag);
        inner.margin_overlays.replace_children_with_node_1(&margin_frag);

        // Sticky scroll widget: Monaco's DOM — a line-numbers column
        // and a scrollable column of rendered scope lines, the last
        // pushed up by `lastRelative` as its scope ends.
        match &data.sticky {
            None => set_style(&inner.sticky, "display:none;"),
            Some(sticky) if sticky.lines.is_empty() => {
                set_style(&inner.sticky, "display:none;")
            }
            Some(sticky) => {
                let _ = inner
                    .sticky
                    .class_list()
                    .toggle_with_force("peek", sticky.peek);
                set_style(
                    &inner.sticky,
                    &format!(
                        "display:block;width:{}px;position:absolute;right:50%;top:0px;height:{}px;",
                        (width - 14.0).max(0.0),
                        sticky.height
                    ),
                );
                let numbers = el("div", "sticky-widget-line-numbers");
                let _ = numbers.set_attribute("role", "none");
                set_style(
                    &numbers,
                    &format!(
                        "width:{}px;height:{}px;--vscode-editorStickyScroll-foldingOpacityTransition:opacity 0s;",
                        margin_w, sticky.height
                    ),
                );
                let scrollable = el("div", "sticky-widget-lines-scrollable");
                set_style(
                    &scrollable,
                    &format!(
                        "height:{}px;--vscode-editorStickyScroll-scrollableWidth:{}px;",
                        sticky.height, sticky.scrollable_width
                    ),
                );
                let lines = el("div", "sticky-widget-lines");
                let _ = lines.set_attribute("role", "list");
                set_style(
                    &lines,
                    &format!(
                        "left:{}px;",
                        if sticky.scroll_with_editor {
                            -data.scroll_left
                        } else {
                            0.0
                        }
                    ),
                );
                let count = sticky.lines.len();
                for (index, line) in sticky.lines.iter().enumerate() {
                    let last = index + 1 == count;
                    let z = if last { 0 } else { 1 };
                    let mut top = index as f64 * lh;
                    if last {
                        top += sticky.last_relative;
                        if line.folding == Some(true) {
                            top += 1.0;
                        }
                    }
                    let number = el("span", "sticky-line-number");
                    let _ = number.set_attribute(
                        "data-sticky-line-index",
                        &index.to_string(),
                    );
                    let _ = number.set_attribute("data-sticky-is-line-number", "");
                    set_style(
                        &number,
                        &format!(
                            "width:{}px;line-height:{}px;height:{}px;z-index:{};top:{}px;",
                            margin_w, lh, lh, z, top
                        ),
                    );
                    let inner_number = el("span", "sticky-line-number-inner");
                    set_style(
                        &inner_number,
                        &format!(
                            "width:{}px;padding-left:{}px;",
                            numbers_w, glyph_w
                        ),
                    );
                    inner_number.set_text_content(Some(&line.label));
                    let _ = number.append_child(&inner_number);
                    if let Some(collapsed) = line.folding {
                        let icon = el(
                            "div",
                            if collapsed {
                                "codicon codicon-folding-collapsed"
                            } else {
                                "codicon codicon-folding-expanded"
                            },
                        );
                        let _ =
                            icon.set_attribute("data-sticky-is-folding-icon", "");
                        set_style(
                            &icon,
                            &format!(
                                "width:26px;height:{}px;line-height:{}px;left:{}px;cursor:{};opacity:{};",
                                lh,
                                lh,
                                numbers_w + glyph_w,
                                if line.folding_visible {
                                    "pointer"
                                } else {
                                    "default"
                                },
                                if line.folding_visible { 1 } else { 0 }
                            ),
                        );
                        let _ = number.append_child(&icon);
                    }
                    let _ = numbers.append_child(&number);

                    let content = el(
                        "span",
                        &format!("sticky-line-content stickyLine{}", line.n),
                    );
                    let _ = content.set_attribute(
                        "data-sticky-line-index",
                        &index.to_string(),
                    );
                    let _ = content.set_attribute("data-sticky-is-line", "");
                    let _ = content.set_attribute("role", "listitem");
                    let _ = content.set_attribute("tabindex", "0");
                    set_style(
                        &content,
                        &format!(
                            "line-height:{}px;height:{}px;z-index:{};top:{}px;",
                            lh, lh, z, top
                        ),
                    );
                    let text: JsString = texts
                        .get((data.lines.len() + index) as u32)
                        .dyn_into()
                        .unwrap_or_else(|_| JsString::from(""));
                    // Monaco's rendered line is a plain span wrapping
                    // the token spans.
                    let wrapper = el("span", "");
                    append_spans(&wrapper, &text, &line.line, &data.render_whitespace);
                    let _ = content.append_child(&wrapper);
                    let _ = lines.append_child(&content);
                }
                let _ = scrollable.append_child(&lines);
                let sfrag = doc.create_document_fragment();
                let _ = sfrag.append_child(&numbers);
                let _ = sfrag.append_child(&scrollable);
                inner.sticky.replace_children_with_node_1(&sfrag);
            }
        }

        // View overlays: current line + indent guides, then selections.
        let overlay_frag = doc.create_document_fragment();
        for (idx, line) in data.lines.iter().enumerate() {
            let top = (data.first_line.saturating_sub(1) as f64 + idx as f64) * lh
                + data.zone_before + line.top_offset;
            if line.current && data.focused {
                let wrap = el("div", "");
                set_style(&wrap, &format!("position:absolute;top:{}px;height:{}px;line-height:{}px;width:100%;", top, lh, lh));
                let cur = el("div", "current-line current-line-exact");
                set_style(&cur, &format!("width:{}px;height:{}px;", content_w, lh));
                let _ = wrap.append_child(&cur);
                let _ = overlay_frag.append_child(&wrap);
            }
            // Decoration overlay boxes (bracket match, unicode
            // highlight): positioned over their range, as Monaco's
            // view overlays are, so their borders do not shift text.
            for (start, end, class) in &line.overlays {
                let mut boxes =
                    selection_boxes(&inner, line.n, start + 1, end + 1, false, lh);
                if boxes.is_empty() {
                    // A zero-width range (an invisible character) still
                    // gets its overlay box, as `showIfCollapsed` does.
                    if let Some((left, top)) = caret_box(&inner, line.n, start + 1) {
                        boxes.push((left, top, 0.0));
                    }
                }
                for (left, top, width) in boxes {
                    let d = el("div", class);
                    set_style(&d, &format!(
                        "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;",
                        left, top, width, lh));
                    let _ = overlay_frag.append_child(&d);
                }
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
    /// Places the shell's view-zone nodes: `meta` is JSON
    /// `{containerWidth, marginWidth, zones:[{id, visible, top,
    /// marginTop, height}]}` and the node arrays align with `zones`
    /// (null where a zone has no such node). This is Monaco's
    /// `ViewZones.render` DOM work; the arithmetic is the shell's
    /// (core-backed) layout.
    #[wasm_bindgen(js_name = syncViewZones)]
    pub fn sync_view_zones(&self, meta: &str, content_nodes: Array, margin_nodes: Array) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct ZonePlace {
            id: String,
            visible: bool,
            top: f64,
            margin_top: f64,
            height: f64,
        }
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct ZonesMeta {
            container_width: f64,
            margin_width: f64,
            scroll_top: f64,
            zones: Vec<ZonePlace>,
        }
        let meta: ZonesMeta = serde_json::from_str(meta).unwrap_or_default();
        let inner = self.inner.borrow();
        set_style(
            &inner.view_zones,
            &format!("position:absolute;width:{}px;", meta.container_width),
        );
        // Margin zone nodes carry absolute tops; the container
        // carries the scroll offset, as in Monaco.
        set_style(
            &inner.margin_zones,
            &format!(
                "position:absolute;width:{}px;transform:translateY(-{}px);",
                meta.margin_width, meta.scroll_top
            ),
        );
        for (index, zone) in meta.zones.iter().enumerate() {
            for (nodes, top, is_content) in [
                (&content_nodes, zone.top, true),
                (&margin_nodes, zone.margin_top, false),
            ] {
                let Some(node) = nodes
                    .get(index as u32)
                    .dyn_into::<HtmlElement>()
                    .ok()
                else {
                    continue;
                };
                if zone.visible {
                    set_style(
                        &node,
                        &format!(
                            "position:absolute;width:100%;display:block;top:{}px;height:{}px;",
                            top, zone.height
                        ),
                    );
                    if is_content {
                        let _ =
                            node.set_attribute("monaco-visible-view-zone", "true");
                    }
                } else {
                    set_style(
                        &node,
                        "position:absolute;width:100%;display:none;top:0px;height:0px;",
                    );
                    let _ = node.remove_attribute("monaco-visible-view-zone");
                }
                let container = if is_content {
                    &inner.view_zones
                } else {
                    &inner.margin_zones
                };
                if node.parent_node().as_ref() != Some(container.as_ref()) {
                    let _ = container.append_child(&node);
                }
                let _ = &zone.id;
            }
        }
    }

    /// The middle-scroll dot and editor class, Monaco's
    /// `MiddleScrollController` DOM. `meta` JSON:
    /// `{enabled, active, left, top, direction}`; `direction` null
    /// leaves the attribute as it was (Monaco keeps the last value).
    #[wasm_bindgen(js_name = syncMiddleScroll)]
    pub fn sync_middle_scroll(&self, meta: &str) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct MiddleMeta {
            enabled: bool,
            active: bool,
            left: f64,
            top: f64,
            direction: Option<String>,
        }
        let meta: MiddleMeta = serde_json::from_str(meta).unwrap_or_default();
        let mut inner = self.inner.borrow_mut();
        if !meta.enabled {
            if let Some(dot) = inner.middle_dot.take() {
                dot.remove();
            }
            let _ = inner
                .root
                .class_list()
                .remove_1("scroll-editor-on-middle-click-editor");
            return;
        }
        if inner.middle_dot.is_none() {
            let dot = el("div", "scroll-editor-on-middle-click-dot hidden");
            set_style(&dot, "left:0px;top:0px;");
            let _ = inner.root.append_child(&dot);
            inner.middle_dot = Some(dot);
        }
        let dot = inner.middle_dot.as_ref().unwrap().clone();
        let _ = dot
            .class_list()
            .toggle_with_force("hidden", !meta.active);
        set_style(
            &dot,
            &format!(
                "left:{}px;top:{}px;",
                if meta.active { meta.left } else { 0.0 },
                if meta.active { meta.top } else { 0.0 }
            ),
        );
        let _ = inner.root.class_list().toggle_with_force(
            "scroll-editor-on-middle-click-editor",
            meta.active,
        );
        if let Some(direction) = &meta.direction {
            let _ = inner
                .root
                .set_attribute("data-scroll-direction", direction);
        }
    }

    /// The floating toolbar: Monaco renders it only when the
    /// `EditorContent` menu has actions, which standalone never
    /// registers, so `actions` is empty there and no node exists.
    /// `meta` JSON: `{actions:[{id,label,primary}], height}`.
    #[wasm_bindgen(js_name = syncFloatingMenu)]
    pub fn sync_floating_menu(&self, meta: &str) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct FloatingAction {
            id: String,
            label: String,
            primary: bool,
        }
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct FloatingMeta {
            actions: Vec<FloatingAction>,
        }
        let meta: FloatingMeta = serde_json::from_str(meta).unwrap_or_default();
        let mut inner = self.inner.borrow_mut();
        if meta.actions.is_empty() {
            if let Some(node) = inner.floating_menu.take() {
                node.remove();
            }
            return;
        }
        if inner.floating_menu.is_none() {
            let node = el("div", "floating-menu-overlay-widget");
            let _ = inner.overlay_widgets.append_child(&node);
            inner.floating_menu = Some(node);
        }
        let node = inner.floating_menu.as_ref().unwrap().clone();
        let single = meta.actions.len() == 1;
        let _ = node.class_list().toggle_with_force("single-button", single);
        let height = if single { 28.0 } else { 26.0 };
        set_style(
            &node,
            &format!(
                "position:absolute;right:14px;bottom:0px;height:{}px;pointer-events:auto;",
                height
            ),
        );
        let doc = document();
        let frag = doc.create_document_fragment();
        for action in &meta.actions {
            let item = el(
                "a",
                if action.primary {
                    "action-label primary"
                } else {
                    "action-label"
                },
            );
            let _ = item.set_attribute("role", "button");
            item.set_text_content(Some(&action.label));
            let _ = frag.append_child(&item);
            let _ = &action.id;
        }
        node.replace_children_with_node_1(&frag);
    }

    /// The inline-progress widget node, or its removal. `meta` JSON:
    /// `{visible, title, left, top, width, height}` in root
    /// coordinates (the shell's content-widget placement).
    #[wasm_bindgen(js_name = syncInlineProgress)]
    pub fn sync_inline_progress(&self, meta: &str) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct ProgressMeta {
            visible: bool,
            title: String,
            left: f64,
            top: f64,
            width: f64,
            height: f64,
        }
        let meta: ProgressMeta = serde_json::from_str(meta).unwrap_or_default();
        let mut inner = self.inner.borrow_mut();
        if !meta.visible {
            if let Some(node) = inner.inline_progress.take() {
                node.remove();
            }
            return;
        }
        if inner.inline_progress.is_none() {
            let node = el("div", "inline-progress-widget");
            let _ = node.set_attribute("role", "button");
            let icon = el(
                "span",
                "icon codicon codicon-loading codicon-modifier-spin",
            );
            let _ = node.append_child(&icon);
            let _ = inner.overlay_widgets.append_child(&node);
            inner.inline_progress = Some(node);
        }
        let node = inner.inline_progress.as_ref().unwrap().clone();
        let _ = node.set_attribute("title", &meta.title);
        set_style(
            &node,
            &format!(
                "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;pointer-events:auto;",
                meta.left, meta.top, meta.width, meta.height
            ),
        );
    }

    /// The generic `ZoneWidget` DOM: `.zone-widget` with its
    /// `.zone-widget-container` and horizontal resize sash, as
    /// Monaco's `ZoneWidget.create` builds it. `meta` JSON:
    /// `{id, visible, className, containerClass, top, left, width,
    /// height, containerTop, containerHeight, frameColor,
    /// frameThickness, sashTop, accessible}`. The shell fills the
    /// container (returned by `zoneWidgetContainer`).
    #[wasm_bindgen(js_name = syncZoneWidget)]
    pub fn sync_zone_widget(&self, meta: &str) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct ZoneWidgetMeta {
            id: String,
            visible: bool,
            class_name: String,
            container_class: String,
            top: f64,
            left: f64,
            width: f64,
            height: f64,
            container_top: f64,
            container_height: f64,
            frame_color: String,
            frame_thickness: f64,
            sash_top: f64,
            accessible: bool,
        }
        let meta: ZoneWidgetMeta = serde_json::from_str(meta).unwrap_or_default();
        let mut inner = self.inner.borrow_mut();
        if !meta.visible {
            if let Some(node) = inner.zone_widgets.remove(&meta.id) {
                node.remove();
            }
            return;
        }
        if !inner.zone_widgets.contains_key(&meta.id) {
            let node = el("div", "zone-widget");
            if !meta.accessible {
                let _ = node.set_attribute("aria-hidden", "true");
                let _ = node.set_attribute("role", "presentation");
            }
            let container = el("div", "zone-widget-container");
            let _ = node.append_child(&container);
            let sash_container = el("div", "monaco-sash-container");
            let sash = el("div", "monaco-sash horizontal");
            let _ = sash_container.append_child(&sash);
            let _ = node.append_child(&sash_container);
            let _ = inner.overlay_widgets.append_child(&node);
            inner.zone_widgets.insert(meta.id.clone(), node);
        }
        let node = inner.zone_widgets.get(&meta.id).unwrap().clone();
        node.set_class_name(&format!("zone-widget {}", meta.class_name));
        set_style(
            &node,
            &format!(
                "position:absolute;top:{}px;left:{}px;width:{}px;height:{}px;pointer-events:auto;",
                meta.top, meta.left, meta.width, meta.height
            ),
        );
        if let Some(container) = node
            .query_selector(".zone-widget-container")
            .ok()
            .flatten()
            .and_then(|e| e.dyn_into::<HtmlElement>().ok())
        {
            container.set_class_name(&format!(
                "zone-widget-container {}",
                meta.container_class
            ));
            let frame = if meta.frame_thickness > 0.0 {
                format!(
                    "border-top:{}px solid {};border-bottom:{}px solid {};",
                    meta.frame_thickness, meta.frame_color,
                    meta.frame_thickness, meta.frame_color
                )
            } else {
                String::new()
            };
            set_style(
                &container,
                &format!(
                    "position:relative;top:{}px;height:{}px;{}",
                    meta.container_top, meta.container_height, frame
                ),
            );
        }
        if let Some(sash) = node
            .query_selector(".monaco-sash.horizontal")
            .ok()
            .flatten()
            .and_then(|e| e.dyn_into::<HtmlElement>().ok())
        {
            set_style(
                &sash,
                &format!("top:{}px;width:{}px;", meta.sash_top, meta.width),
            );
        }
    }

    /// The container node of a generic zone widget, for the shell
    /// (or a subclass) to fill.
    #[wasm_bindgen(js_name = zoneWidgetContainer)]
    pub fn zone_widget_container(&self, id: &str) -> Option<HtmlElement> {
        let inner = self.inner.borrow();
        inner.zone_widgets.get(id).and_then(|node| {
            node.query_selector(".zone-widget-container")
                .ok()
                .flatten()
                .and_then(|e| e.dyn_into::<HtmlElement>().ok())
        })
    }

    /// Focuses a sticky line by index (Monaco's sticky focus
    /// commands); returns whether it was there.
    #[wasm_bindgen(js_name = focusStickyLine)]
    pub fn focus_sticky_line(&self, index: u32) -> bool {
        let inner = self.inner.borrow();
        let selector = format!(
            ".sticky-line-content[data-sticky-line-index=\"{}\"]",
            index
        );
        match inner.sticky.query_selector(&selector) {
            Ok(Some(element)) => {
                if let Ok(html) = element.dyn_into::<HtmlElement>() {
                    let _ = html.focus();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// The focused sticky line index, or -1.
    #[wasm_bindgen(js_name = focusedStickyLine)]
    pub fn focused_sticky_line(&self) -> f64 {
        let inner = self.inner.borrow();
        let Some(active) = document().active_element() else {
            return -1.0;
        };
        if !inner.sticky.contains(Some(&active)) {
            return -1.0;
        }
        active
            .get_attribute("data-sticky-line-index")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(-1.0)
    }

    #[wasm_bindgen(js_name = setInputPosition)]
    pub fn set_input_position(&self, left: f64, top: f64) {
        let inner = self.inner.borrow();
        set_style(&inner.input, &format!(
            "position:absolute;top:{}px;left:{}px;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;outline:none;overflow:hidden;z-index:-1;",
            top, left));
    }

    /// Creates (on first call) and syncs the find widget DOM from the
    /// shell's JSON state; returns whether the widget exists.
    #[wasm_bindgen(js_name = updateFindWidget)]
    pub fn update_find_widget(&self, json: &str) {
        let sync: find_widget::FindSync = serde_json::from_str(json).unwrap_or_default();
        // A sync can blur a focused input, whose handler syncs again; the
        // shell re-syncs after, so a re-entrant call may drop.
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.find.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = find_widget::FindWidgetDom::new(&overlay, emit, &mut closures);
            inner.closures.extend(closures);
            inner.find = Some(dom);
        }
        if let Some(find) = inner.find.as_mut() {
            find.sync(&sync);
        }
    }
    #[wasm_bindgen(js_name = hasFindWidget)]
    pub fn has_find_widget(&self) -> bool {
        self.inner.borrow().find.is_some()
    }
    #[wasm_bindgen(js_name = focusFindInput)]
    pub fn focus_find_input(&self, which: &str, select: Option<bool>) {
        let input = self
            .inner
            .borrow()
            .find
            .as_ref()
            .map(|find| find.input_element(which));
        if let Some(input) = input {
            let _ = input.focus();
            if select != Some(false) {
                input.select();
            }
        }
    }
    #[wasm_bindgen(js_name = focusFindElement)]
    pub fn focus_find_element(&self, which: &str) {
        let node = self
            .inner
            .borrow()
            .find
            .as_ref()
            .and_then(|find| find.element(which));
        if let Some(node) = node {
            let _ = node.focus();
        }
    }
    #[wasm_bindgen(js_name = highlightFindOptions)]
    pub fn highlight_find_options(&self) {
        if let Some(find) = self.inner.borrow_mut().find.as_mut() {
            find.highlight_options();
        }
    }
    #[wasm_bindgen(js_name = showFindOptionsWidget)]
    pub fn show_find_options_widget(&self, show: bool) {
        if let Some(find) = self.inner.borrow().find.as_ref() {
            find.show_options_widget(show);
        }
    }
    #[wasm_bindgen(js_name = setFindWidgetWidth)]
    pub fn set_find_widget_width(&self, width: f64) {
        if let Some(find) = self.inner.borrow_mut().find.as_mut() {
            find.set_width(if width > 0.0 { Some(width) } else { None });
        }
    }
    /// Creates (on first call) and syncs the suggest widget DOM from the
    /// shell's JSON state.
    #[wasm_bindgen(js_name = updateSuggestWidget)]
    pub fn update_suggest_widget(&self, json: &str) {
        let sync: suggest_widget::SuggestSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.suggest.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = suggest_widget::SuggestWidgetDom::new(&overlay, emit, &mut closures);
            inner.closures.extend(closures);
            inner.suggest = Some(dom);
        }
        if let Some(suggest) = inner.suggest.as_mut() {
            suggest.sync(&sync);
        }
    }
    #[wasm_bindgen(js_name = hasSuggestWidget)]
    pub fn has_suggest_widget(&self) -> bool {
        self.inner.borrow().suggest.is_some()
    }
    #[wasm_bindgen(js_name = focusSuggestDetails)]
    pub fn focus_suggest_details(&self) {
        if let Some(suggest) = self.inner.borrow().suggest.as_ref() {
            suggest.focus_details();
        }
    }
    #[wasm_bindgen(js_name = scrollSuggestDetails)]
    pub fn scroll_suggest_details(&self, delta: f64) {
        if let Some(suggest) = self.inner.borrow().suggest.as_ref() {
            suggest.scroll_details(delta);
        }
    }
    /// Creates (on first call) and syncs the hover widgets from the
    /// shell's JSON state; returns the content hover placement JSON.
    #[wasm_bindgen(js_name = updateHoverWidget)]
    pub fn update_hover_widget(&self, json: &str) -> String {
        let sync: hover_widget::HoverSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if inner.hover.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = hover_widget::HoverWidgetDom::new(&overlay, emit, &mut closures);
            inner.closures.extend(closures);
            inner.hover = Some(dom);
        }
        let mut closures = Vec::new();
        let placement = match inner.hover.as_mut() {
            Some(hover) => hover.sync(&sync, &mut closures),
            None => "{}".to_string(),
        };
        inner.closures.extend(closures);
        placement
    }
    /// Creates (on first call) and syncs the standalone color
    /// picker content widget; returns its placement JSON.
    #[wasm_bindgen(js_name = updateStandaloneColorPicker)]
    pub fn update_standalone_color_picker(&self, json: &str) -> String {
        #[derive(serde::Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct Sync {
            visible: bool,
            color: Option<color_widget::ColorSync>,
            anchor_left: f64,
            anchor_top: f64,
            line_height: f64,
            editor_width: f64,
            editor_height: f64,
            above: bool,
            focus: bool,
        }
        let sync: Sync = serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if !sync.visible || sync.color.is_none() {
            if let Some((body, _, _)) = inner.standalone_color.take() {
                body.remove();
            }
            return "{}".to_string();
        }
        let color = sync.color.clone().unwrap();
        let mut closures = Vec::new();
        let (body, picker, sized) = match &inner.standalone_color {
            Some((body, picker, sized)) => {
                picker.borrow_mut().update(&color);
                (body.clone(), picker.clone(), *sized)
            }
            None => {
                let on_event = inner.on_event.clone();
                let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> =
                    std::rc::Rc::new(move |o: &Object| {
                        on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
                    });
                let body = el("div", "standalone-colorpicker-body");
                body.set_tab_index(0);
                let picker = color_widget::ColorPickerDom::new(&emit, &color, &mut closures);
                let root = picker.borrow().root.clone();
                let _ = body.append_child(&root);
                let _ = inner.overlay_widgets.append_child(&body);
                inner.standalone_color = Some((body.clone(), picker.clone(), false));
                (body, picker, false)
            }
        };
        inner.closures.extend(closures);
        let max_height = (sync.editor_height / 4.0).max(250.0);
        let max_width = (sync.editor_width * 0.66).max(500.0);
        set_style(
            &body,
            &format!(
                "position:absolute;z-index:50;pointer-events:auto;max-height:{max_height}px;\
                 max-width:{max_width}px;left:0px;top:0px;visibility:hidden;"
            ),
        );
        picker.borrow_mut().layout();
        // Monaco's header sizing after render, once.
        if !sized {
            if let Some((_, _, flag)) = &mut inner.standalone_color {
                *flag = true;
            }
            let _ = picker
                .borrow()
                .root
                .style()
                .set_property("width", "339.6px");
            picker.borrow_mut().layout();
            let borrowed = picker.borrow();
            let saturation_width = borrowed.saturation_width();
            let original_width = borrowed.body_width() - saturation_width - 22.0 - 8.0;
            let _ = borrowed
                .picked()
                .style()
                .set_property("width", &format!("{}px", saturation_width + 8.0));
            let _ = borrowed
                .original()
                .style()
                .set_property("width", &format!("{original_width}px"));
        }
        picker.borrow_mut().layout();
        let rect = body.get_bounding_client_rect();
        let (width, height) = (rect.width(), rect.height());
        let mut left = sync.anchor_left;
        if left + width > sync.editor_width {
            left = (sync.editor_width - width).max(0.0);
        }
        let below_top = sync.anchor_top + sync.line_height;
        let above_top = sync.anchor_top - height;
        let top = if sync.above {
            if above_top >= 0.0 { above_top } else { below_top }
        } else if below_top + height <= sync.editor_height {
            below_top
        } else {
            above_top.max(0.0)
        };
        set_style(
            &body,
            &format!(
                "position:absolute;z-index:50;pointer-events:auto;max-height:{max_height}px;\
                 max-width:{max_width}px;left:{left}px;top:{top}px;"
            ),
        );
        if sync.focus {
            let _ = body.focus();
        }
        format!(
            "{{\"width\":{width},\"height\":{height},\"left\":{left},\"top\":{top}}}"
        )
    }
    /// Updates a live color picker (hover or standalone) in place.
    #[wasm_bindgen(js_name = updateColorPicker)]
    pub fn update_color_picker(&self, json: &str) {
        let sync: color_widget::ColorSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if let Some((_, picker, _)) = &inner.standalone_color {
            if picker.borrow().session() == sync.session {
                picker.borrow_mut().update(&sync);
                return;
            }
        }
        if let Some(hover) = inner.hover.as_mut() {
            hover.update_color(&sync);
        }
    }
    #[wasm_bindgen(js_name = updateGlyphHoverWidget)]
    pub fn update_glyph_hover_widget(&self, json: &str) {
        let sync: hover_widget::GlyphHoverSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.hover.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = hover_widget::HoverWidgetDom::new(&overlay, emit, &mut closures);
            inner.closures.extend(closures);
            inner.hover = Some(dom);
        }
        if let Some(hover) = inner.hover.as_mut() {
            hover.sync_glyph(&sync);
        }
    }
    #[wasm_bindgen(js_name = hasHoverWidget)]
    pub fn has_hover_widget(&self) -> bool {
        self.inner.borrow().hover.is_some()
    }
    /// Creates (on first call) and syncs the code-action widgets
    /// (lightbulb, menu, overlay message) from the shell's JSON
    /// state; returns the menu placement JSON.
    #[wasm_bindgen(js_name = updateCodeActionWidget)]
    pub fn update_code_action_widget(&self, json: &str) -> String {
        let sync: code_action_widget::CodeActionSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if inner.code_actions.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let root = inner.root.clone();
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = code_action_widget::CodeActionWidgetDom::new(
                &root,
                &overlay,
                emit,
                &mut closures,
            );
            inner.closures.extend(closures);
            inner.code_actions = Some(dom);
        }
        match inner.code_actions.as_mut() {
            Some(dom) => dom.sync(&sync),
            None => "{}".to_string(),
        }
    }
    /// Creates (on first call) and syncs the rename input widget
    /// DOM from the shell's JSON state; returns the placement JSON.
    #[wasm_bindgen(js_name = updateRenameWidget)]
    pub fn update_rename_widget(&self, json: &str) -> String {
        let sync: rename_widget::RenameSync = match serde_json::from_str(json) {
            Ok(sync) => sync,
            Err(error) => return serde_json::json!({ "error": error.to_string() }).to_string(),
        };
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if inner.rename.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let container = inner.overflowing_content_widgets.clone();
            let mut closures = Vec::new();
            let dom = rename_widget::RenameWidgetDom::new(&container, emit, &mut closures);
            inner.closures.extend(closures);
            inner.rename = Some(dom);
        }
        match inner.rename.as_mut() {
            Some(dom) => dom.sync(&sync),
            None => "{}".to_string(),
        }
    }
    #[wasm_bindgen(js_name = hasRenameWidget)]
    pub fn has_rename_widget(&self) -> bool {
        self.inner.borrow().rename.is_some()
    }
    /// Creates (on first call) and syncs the go-to widgets (peek
    /// zone, quick outline, inline message) from the shell's JSON
    /// state.
    #[wasm_bindgen(js_name = updateGotoWidget)]
    pub fn update_goto_widget(&self, json: &str) -> String {
        let sync: goto_widget::GotoSync = match serde_json::from_str(json) {
            Ok(sync) => sync,
            Err(error) => return serde_json::json!({ "error": error.to_string() }).to_string(),
        };
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if inner.goto.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let root = inner.root.clone();
            let overlay = inner.overlay_widgets.clone();
            let mut closures = Vec::new();
            let dom = goto_widget::GotoWidgetDom::new(&root, &overlay, emit, &mut closures);
            inner.closures.extend(closures);
            inner.goto = Some(dom);
        }
        if let Some(dom) = inner.goto.as_mut() {
            dom.sync(&sync);
        }
        "{}".to_string()
    }
    #[wasm_bindgen(js_name = hasGotoWidget)]
    pub fn has_goto_widget(&self) -> bool {
        self.inner.borrow().goto.is_some()
    }

    /// Creates (on first call) and syncs the parameter hints widget
    /// DOM from the shell's JSON state; returns the placement JSON.
    #[wasm_bindgen(js_name = updateParameterHintsWidget)]
    pub fn update_parameter_hints_widget(&self, json: &str) -> String {
        let sync: hints_widget::ParameterHintsSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            return "{}".to_string();
        };
        if inner.parameter_hints.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let container = inner.overflowing_content_widgets.clone();
            let mut closures = Vec::new();
            let dom = hints_widget::ParameterHintsDom::new(&container, emit, &mut closures);
            inner.closures.extend(closures);
            inner.parameter_hints = Some(dom);
        }
        match inner.parameter_hints.as_mut() {
            Some(dom) => dom.sync(&sync),
            None => "{}".to_string(),
        }
    }
    #[wasm_bindgen(js_name = hasParameterHintsWidget)]
    pub fn has_parameter_hints_widget(&self) -> bool {
        self.inner.borrow().parameter_hints.is_some()
    }

    /// Creates (on first call) and syncs the code lens content
    /// widgets from the shell's JSON state.
    #[wasm_bindgen(js_name = updateCodeLensWidget)]
    pub fn update_code_lens_widget(&self, json: &str) {
        let sync: hints_widget::CodeLensSync = serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.code_lens.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let overlay = inner.overlay_widgets.clone();
            inner.code_lens = Some(hints_widget::CodeLensDom::new(&overlay, emit));
        }
        if let Some(dom) = inner.code_lens.as_mut() {
            dom.sync(&sync);
        }
    }
    #[wasm_bindgen(js_name = hasCodeLensWidget)]
    pub fn has_code_lens_widget(&self) -> bool {
        self.inner.borrow().code_lens.is_some()
    }
    /// Creates (on first call) and syncs the inline completions
    /// ghost-text additional lines and hints toolbar DOM.
    #[wasm_bindgen(js_name = updateInlineWidget)]
    pub fn update_inline_widget(&self, json: &str) {
        let sync: inline_widget::InlineSync =
            serde_json::from_str(json).unwrap_or_default();
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return };
        if inner.inline.is_none() {
            let on_event = inner.on_event.clone();
            let emit: std::rc::Rc<dyn Fn(&Object) -> JsValue> = std::rc::Rc::new(move |o: &Object| {
                on_event.call1(&JsValue::NULL, o).unwrap_or(JsValue::UNDEFINED)
            });
            let container = inner.overflowing_content_widgets.clone();
            let mut closures = Vec::new();
            let dom = inline_widget::InlineDom::new(&container, emit, &mut closures);
            inner.closures.extend(closures);
            inner.inline = Some(dom);
        }
        if let Some(dom) = inner.inline.as_mut() {
            dom.sync(&sync);
        }
    }
    #[wasm_bindgen(js_name = hasInlineWidget)]
    pub fn has_inline_widget(&self) -> bool {
        self.inner.borrow().inline.is_some()
    }
    #[wasm_bindgen(js_name = focusPeekTree)]
    pub fn focus_peek_tree(&self) {
        if let Some(goto) = self.inner.borrow().goto.as_ref() {
            goto.focus_peek_tree();
        }
    }
    #[wasm_bindgen(js_name = focusOutlineInput)]
    pub fn focus_outline_input(&self) {
        if let Some(goto) = self.inner.borrow().goto.as_ref() {
            goto.focus_outline_input();
        }
    }
    #[wasm_bindgen(js_name = focusQuickInputButton)]
    pub fn focus_quick_input_button(&self) {
        if let Some(goto) = self.inner.borrow().goto.as_ref() {
            goto.focus_quick_input_button();
        }
    }
    #[wasm_bindgen(js_name = focusRenameInput)]
    pub fn focus_rename_input(&self, selection_start: i32, selection_end: i32) {
        if let Some(rename) = self.inner.borrow().rename.as_ref() {
            rename.focus_input(i64::from(selection_start), i64::from(selection_end));
        }
    }
    #[wasm_bindgen(js_name = hasCodeActionWidget)]
    pub fn has_code_action_widget(&self) -> bool {
        self.inner.borrow().code_actions.is_some()
    }
    #[wasm_bindgen(js_name = focusHover)]
    pub fn focus_hover(&self) {
        if let Some(hover) = self.inner.borrow().hover.as_ref() {
            hover.focus();
        }
    }
    #[wasm_bindgen(js_name = focusHoverPart)]
    pub fn focus_hover_part(&self, index: i32) {
        if let Some(hover) = self.inner.borrow().hover.as_ref() {
            hover.focus_part(i64::from(index));
        }
    }
    #[wasm_bindgen(js_name = scrollHover)]
    pub fn scroll_hover(&self, dx: f64, dy: f64) {
        if let Some(hover) = self.inner.borrow().hover.as_ref() {
            hover.scroll_by(dx, dy);
        }
    }
    #[wasm_bindgen(js_name = scrollHoverPage)]
    pub fn scroll_hover_page(&self, direction: f64) {
        if let Some(hover) = self.inner.borrow().hover.as_ref() {
            hover.scroll_page(direction);
        }
    }
    #[wasm_bindgen(js_name = scrollHoverTo)]
    pub fn scroll_hover_to(&self, bottom: bool) {
        if let Some(hover) = self.inner.borrow().hover.as_ref() {
            hover.scroll_to(bottom);
        }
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

fn append_spans(
    line_el: &HtmlElement,
    text: &JsString,
    line: &RenderLine,
    render_whitespace: &str,
) -> Vec<(HtmlElement, String, u32)> {
    // The injected-text spans rendered, for hit-testing.
    let mut injected_els: Vec<(HtmlElement, String, u32)> = Vec::new();
    let append_injected = |parent: &HtmlElement, at: u32, injected_els: &mut Vec<(HtmlElement, String, u32)>| {
        for span in line.injected.iter().filter(|span| span.offset == at) {
            let element = el("span", &span.class_name);
            if !span.style.is_empty() {
                set_style(&element, &span.style);
            }
            if !span.text.is_empty() {
                element.set_text_content(Some(&span.text));
            }
            let _ = parent.append_child(&element);
            injected_els.push((element, span.key.clone(), span.column));
        }
    };
    let len = text.length();
    if len == 0 {
        // Monaco renders an empty line with a <br> via span; keep height via CSS.
        append_injected(line_el, 0, &mut injected_els);
        let span = el("span", "");
        span.set_text_content(Some(""));
        let _ = line_el.append_child(&span);
        for (a, b, cls) in &line.inline {
            if a == b {
                let _ = line_el.append_child(&el("span", cls));
            }
        }
        return injected_els;
    }
    if line.spans.is_empty() && line.inline.is_empty() && line.injected.is_empty() {
        let _ = line_el.append_child(&text_node(text));
        return injected_els;
    }
    // Merge token spans with inline decoration spans by segmenting at all
    // boundaries.
    let mut bounds: Vec<u32> = vec![0, len];
    for (end, _, _) in &line.spans { bounds.push((*end).min(len)); }
    for (a, b, _) in &line.inline { bounds.push((*a).min(len)); bounds.push((*b).min(len)); }
    for span in &line.injected { bounds.push(span.offset.min(len)); }
    bounds.sort_unstable();
    bounds.dedup();
    // Zero-width inline decorations (before/after content classes, such as
    // the folding ellipsis) render as empty spans at their column.
    let zero: Vec<&(u32, u32, String)> = line.inline.iter().filter(|(a, b, _)| a == b).collect();
    for w in bounds.windows(2) {
        for (a, _, cls) in &zero {
            if *a == w[0] {
                let _ = line_el.append_child(&el("span", cls));
            }
        }
        append_injected(line_el, w[0], &mut injected_els);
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
    for (a, _, cls) in &zero {
        if *a >= len {
            let _ = line_el.append_child(&el("span", cls));
        }
    }
    append_injected(line_el, len, &mut injected_els);
    injected_els
}

fn line_el(inner: &Inner, line: u32) -> Option<&HtmlElement> {
    // Rendered lines are the visible model lines, which hidden (folded)
    // lines and wrapped continuations make non-contiguous.
    inner
        .line_els
        .iter()
        .find(|el| el.get_attribute("data-line").and_then(|v| v.parse().ok()) == Some(line))
}

/// Text node + offset for a 1-based column in a rendered line.
/// Injected text (inlay hints) is not model text and is skipped, so
/// a column after a hint still lands on the model character; the
/// caret then sits after the hint, as Monaco's does for a hint
/// anchored before the column.
fn text_position(
    el: &HtmlElement,
    column: u32,
    injected_els: &[(HtmlElement, String, u32)],
) -> Option<(Node, u32)> {
    let mut remaining = column.saturating_sub(1);
    let walker = document().create_tree_walker(el).ok()?;
    // TreeWalker default shows all nodes; filter to text (nodeType 3).
    let mut last: Option<Node> = None;
    while let Ok(Some(node)) = walker.next_node() {
        if node.node_type() != 3 { continue; }
        if injected_els.iter().any(|(span, _, _)| span.contains(Some(&node))) {
            continue;
        }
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
    if let Some((node, offset)) = text_position(el, column, &inner.injected_els) {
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
    let Some((from_node, from_off)) = text_position(el, from, &inner.injected_els) else {
        return vec![(line_rect.left() - base.left(), top, 6.0)];
    };
    let (to_node, to_off) = text_position(el, to.max(from), &inner.injected_els).unwrap_or((from_node.clone(), from_off));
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
    // A view-zone node under the point: Monaco's CONTENT_VIEW_ZONE /
    // GUTTER_VIEW_ZONE targets (the shell fills in the position).
    if let Some(element) = doc.element_from_point(x as f32, y as f32) {
        if let Ok(Some(zone)) = element.closest("[monaco-view-zone]") {
            if inner.view_zones.contains(Some(&zone))
                || inner.margin_zones.contains(Some(&zone))
            {
                let in_margin = inner.margin_zones.contains(Some(&zone));
                return obj(&[
                    ("lineNumber", n(1.0)),
                    ("column", n(1.0)),
                    (
                        "target",
                        s(if in_margin {
                            "gutterViewZone"
                        } else {
                            "contentViewZone"
                        }),
                    ),
                    (
                        "viewZoneId",
                        s(&zone.get_attribute("monaco-view-zone").unwrap_or_default()),
                    ),
                ])
                .into();
            }
        }
    }
    // Margin?
    let margin_rect = inner.margin.get_bounding_client_rect();
    let in_margin = x >= margin_rect.left() && x < margin_rect.right()
        && y >= margin_rect.top() && y <= margin_rect.bottom();
    // Browser caret hit-testing (not in the margin, where the line is
    // whatever rendered line is at this height).
    let mut node: Option<Node> = None;
    let mut offset: u32 = 0;
    if !in_margin {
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
    }
    if !in_margin && node.is_none() {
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
                    // Injected text (inlay hints) is not model text:
                    // a point on it maps to the hint's anchor column,
                    // and it does not count towards other columns.
                    let injected_hit = inner
                        .injected_els
                        .iter()
                        .find(|(span, _, _)| span.contains(Some(&node)));
                    let mut column = offset + 1;
                    if let Some((_, _, anchor_column)) = injected_hit {
                        column = *anchor_column;
                    } else if node.node_type() == 3 {
                        if let Ok(walker) = doc.create_tree_walker(&line_el) {
                            while let Ok(Some(text)) = walker.next_node() {
                                if text.node_type() != 3 { continue; }
                                if text == node { break; }
                                if inner.injected_els.iter().any(|(span, _, _)| {
                                    span.contains(Some(&text))
                                }) {
                                    continue;
                                }
                                column += text.text_content().map(|t| t.encode_utf16().count() as u32).unwrap_or(0);
                            }
                        }
                    } else if offset == 0 {
                        column = 1;
                    } else {
                        column = u32::MAX / 2; // shell clamps to line max
                    }
                    let past_text = node.node_type() != 3 && offset > 0;
                    return obj(&[
                        ("lineNumber", n(line_number as f64)), ("column", n(column as f64)),
                        ("target", s(if past_text { "contentEmpty" } else { "contentText" })),
                    ]).into();
                }
            }
        }
    }
    // The margin: the line is the rendered line at this height, and the
    // decorations strip at its right edge is the folding gutter.
    let root_rect = inner.root.get_bounding_client_rect();
    if in_margin {
        // The rendered line at this height, by its rectangle, so view
        // zones between lines do not shift the answer.
        let mut found: Option<(u32, &HtmlElement)> = None;
        for (idx, el) in inner.line_els.iter().enumerate() {
            let rect = el.get_bounding_client_rect();
            if y < rect.bottom() {
                found = Some((inner.first_line + idx as u32, el));
                break;
            }
        }
        if found.is_none() {
            if let Some(el) = inner.line_els.last() {
                found = Some((
                    inner.first_line + inner.line_els.len().saturating_sub(1) as u32,
                    el,
                ));
            }
        }
        if let Some((view_line, el)) = found {
            let line_number: u32 = el
                .get_attribute("data-line")
                .and_then(|v| v.parse().ok())
                .unwrap_or(view_line);
            let offset_in_decorations = x - root_rect.left() - inner.decorations_left;
            let in_decorations = offset_in_decorations >= 0.0
                && x - root_rect.left() < inner.margin_width;
            let margin_offset = x - root_rect.left();
            let margin_kind = if in_decorations {
                "decorations"
            } else if margin_offset < inner.glyph_width {
                "glyph"
            } else {
                "lineNumbers"
            };
            return obj(&[
                ("lineNumber", n(line_number as f64)),
                ("column", n(1.0)),
                (
                    "target",
                    s(if in_decorations {
                        "gutterLineDecorations"
                    } else {
                        "margin"
                    }),
                ),
                ("offsetX", n(offset_in_decorations)),
                ("viewLine", n(view_line as f64)),
                ("marginKind", s(margin_kind)),
                ("marginOffset", n(margin_offset)),
                ("glyphWidth", n(inner.glyph_width)),
                ("lineNumbersWidth", n(inner.line_numbers_width)),
                ("marginWidth", n(inner.margin_width)),
            ])
            .into();
        }
    }
    // Outside rendered lines: the first rendered line below y (view
    // zones included), else the view line from y; the shell maps it
    // to a model line through the hidden ranges.
    let base = inner.lines_content.get_bounding_client_rect();
    let mut line = (((y - base.top()) / inner.line_height).floor() as i64 + 1).max(1) as u32;
    for (idx, el) in inner.line_els.iter().enumerate() {
        if y < el.get_bounding_client_rect().bottom() {
            line = inner.first_line + idx as u32;
            break;
        }
    }
    obj(&[
        ("lineNumber", n(line as f64)), ("column", n(1.0)),
        ("target", s(if in_margin { "margin" } else { "contentEmpty" })),
        ("viewLine", n(line as f64)),
    ]).into()
}

/// Monaco CSS bundle, for tests that assert verbatim pinning.
#[wasm_bindgen(js_name = monacoCss)]
pub fn monaco_css() -> String {
    MONACO_CSS.to_string()
}
