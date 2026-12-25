//! The color picker widget DOM (`editor/contrib/colorPicker/browser/
//! colorPickerWidget.js` and `colorPickerParts/`), in Rust via
//! `web-sys` like the rest of the view. The shell owns the picker
//! model (color, presentations, provider); this module builds
//! Monaco's DOM structure and classes, paints the saturation box,
//! syncs header/strip/selection from the shell's state, and reports
//! semantic events (`colorPicker` with the session id and an action:
//! `presentation`, `original`, `close`, `insert`, `saturation`,
//! `opacity`, `hue`, `flush`) through the view's event callback.
//!
//! One instance serves one picker session: the hover participant
//! reuses it across hover syncs so a drag is never rebuilt under the
//! pointer, and the standalone picker owns its own.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, Event, HtmlCanvasElement, HtmlElement, PointerEvent};

use super::{el, inject_lazy_codicons, n, obj, s};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorSync {
    pub session: String,
    pub standalone: bool,
    /// The current presentation label.
    pub label: String,
    /// `Color.Format.CSS.format` of the current/original color.
    pub picked_css: String,
    pub original_css: String,
    /// The header's `light` class.
    pub light: bool,
    pub hsva: [f64; 4],
    pub rgba: [f64; 4],
    /// Standalone insert button text (`Insert` / `Replace`).
    pub insert_label: String,
}

struct Strip {
    dom: HtmlElement,
    overlay: HtmlElement,
    slider: HtmlElement,
}

pub struct ColorPickerDom {
    pub root: HtmlElement,
    header: HtmlElement,
    picked: HtmlElement,
    presentation: HtmlElement,
    original: HtmlElement,
    body: HtmlElement,
    saturation_wrap: HtmlElement,
    canvas: HtmlCanvasElement,
    selection: HtmlElement,
    opacity: Strip,
    hue: Strip,
    insert: Option<HtmlElement>,
    session: String,
    standalone: bool,
    hsva: [f64; 4],
    rgba: [f64; 4],
    /// While the saturation box is being dragged Monaco does not
    /// repaint it from color changes.
    saturation_dragging: Rc<RefCell<bool>>,
    /// The unrounded drag position/value Monaco paints while
    /// dragging (`paintSelection`/`updateSliderPosition`).
    drag_saturation: Rc<RefCell<Option<(f64, f64)>>>,
    drag_strip: Rc<RefCell<Option<(&'static str, f64)>>>,
    drag_closures: Vec<Rc<RefCell<Option<Closure<dyn FnMut(Event)>>>>>,
}

fn strip(container: &HtmlElement, standalone: bool, kind: &str) -> Strip {
    let dom = el(
        "div",
        &format!(
            "{} {}",
            if standalone { "standalone-strip" } else { "strip" },
            kind
        ),
    );
    let overlay = el(
        "div",
        if standalone { "standalone-overlay" } else { "overlay" },
    );
    let _ = dom.append_child(&overlay);
    let slider = el("div", "slider");
    let _ = slider.style().set_property("top", "0px");
    let _ = dom.append_child(&slider);
    let _ = container.append_child(&dom);
    Strip { dom, overlay, slider }
}

impl ColorPickerDom {
    pub fn new(
        emit: &Emit,
        sync: &ColorSync,
        closures: &mut Closures,
    ) -> Rc<RefCell<ColorPickerDom>> {
        let root = el("div", "colorpicker-widget");
        let header = el(
            "div",
            if sync.standalone {
                "colorpicker-header standalone-colorpicker"
            } else {
                "colorpicker-header"
            },
        );
        let _ = root.append_child(&header);
        let picked = el("div", "picked-color");
        let _ = picked.set_attribute("title", "Click to toggle color options (rgb/hsl/hex)");
        let _ = picked.append_child(&el("span", "codicon codicon-color-mode"));
        let presentation = el("span", "picked-color-presentation");
        let _ = picked.append_child(&presentation);
        let _ = header.append_child(&picked);
        let original = el("div", "original-color");
        let _ = header.append_child(&original);
        if sync.standalone {
            inject_lazy_codicons();
            let close = el("div", "close-button");
            let inner = el("div", "close-button-inner-div");
            let _ = inner.append_child(&el(
                "div",
                "button codicon codicon-color-picker-close close-icon",
            ));
            let _ = close.append_child(&inner);
            let _ = header.append_child(&close);
            Self::click(&close, emit, &sync.session, "close", closures);
        }
        let body = el(
            "div",
            if sync.standalone {
                "colorpicker-body standalone-colorpicker"
            } else {
                "colorpicker-body"
            },
        );
        let _ = root.append_child(&body);
        let saturation_wrap = el("div", "saturation-wrap");
        let canvas: HtmlCanvasElement = super::document()
            .create_element("canvas")
            .unwrap()
            .dyn_into()
            .unwrap();
        canvas.set_class_name("saturation-box");
        let _ = saturation_wrap.append_child(&canvas);
        let selection = el("div", "saturation-selection");
        let _ = saturation_wrap.append_child(&selection);
        let _ = body.append_child(&saturation_wrap);
        let opacity = strip(&body, sync.standalone, "opacity-strip");
        let hue = strip(&body, sync.standalone, "hue-strip");
        let insert = if sync.standalone {
            let button = el("button", "insert-button");
            button.set_text_content(Some("Insert"));
            let _ = body.append_child(&button);
            Self::click(&button, emit, &sync.session, "insert", closures);
            Some(button)
        } else {
            None
        };
        Self::click(&picked, emit, &sync.session, "presentation", closures);
        Self::click(&original, emit, &sync.session, "original", closures);

        let dom = Rc::new(RefCell::new(ColorPickerDom {
            root,
            header,
            picked,
            presentation,
            original,
            body,
            saturation_wrap,
            canvas,
            selection,
            opacity,
            hue,
            insert,
            session: sync.session.clone(),
            standalone: sync.standalone,
            hsva: sync.hsva,
            rgba: sync.rgba,
            saturation_dragging: Rc::new(RefCell::new(false)),
            drag_saturation: Rc::new(RefCell::new(None)),
            drag_strip: Rc::new(RefCell::new(None)),
            drag_closures: Vec::new(),
        }));
        Self::pointer(&dom, emit, closures);
        dom.borrow_mut().update(sync);
        dom
    }

    fn click(
        target: &HtmlElement,
        emit: &Emit,
        session: &str,
        action: &'static str,
        closures: &mut Closures,
    ) {
        let emit = emit.clone();
        let session = session.to_string();
        let closure = Closure::wrap(Box::new(move |_event: Event| {
            emit(&obj(&[
                ("type", s("colorPicker")),
                ("session", s(&session)),
                ("action", s(action)),
            ]));
        }) as Box<dyn FnMut(Event)>);
        let _ = target
            .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
        closures.push((target.clone().into(), "click".to_string(), closure));
    }

    /// Pointer down/move/up on the saturation box and the strips,
    /// Monaco's `GlobalPointerMoveMonitor` shape: a down off the
    /// selection/slider jumps, dragging reports, up flushes.
    fn pointer(dom: &Rc<RefCell<ColorPickerDom>>, emit: &Emit, closures: &mut Closures) {
        for kind in ["saturation", "opacity", "hue"] {
            let target = {
                let borrowed = dom.borrow();
                match kind {
                    "saturation" => borrowed.saturation_wrap.clone(),
                    "opacity" => borrowed.opacity.dom.clone(),
                    _ => borrowed.hue.dom.clone(),
                }
            };
            let dom = dom.clone();
            let emit = emit.clone();
            let closure = Closure::wrap(Box::new(move |event: Event| {
                let event: PointerEvent = match event.dyn_into() {
                    Ok(event) => event,
                    Err(_) => return,
                };
                let (session, rect, is_selection) = {
                    let borrowed = dom.borrow();
                    let (node, marker) = match kind {
                        "saturation" => (&borrowed.saturation_wrap, &borrowed.selection),
                        "opacity" => (&borrowed.opacity.dom, &borrowed.opacity.slider),
                        _ => (&borrowed.hue.dom, &borrowed.hue.slider),
                    };
                    let target = event.target();
                    let is_selection = target
                        .as_ref()
                        .and_then(|t| t.dyn_ref::<web_sys::Node>())
                        .is_some_and(|node| marker.contains(Some(node)));
                    (
                        borrowed.session.clone(),
                        node.get_bounding_client_rect(),
                        is_selection,
                    )
                };
                {
                    let borrowed = dom.borrow();
                    if kind != "saturation" {
                        *borrowed.drag_saturation.borrow_mut() = None;
                    }
                    *borrowed.drag_strip.borrow_mut() = None;
                }
                if kind == "saturation" {
                    *dom.borrow().saturation_dragging.borrow_mut() = true;
                } else {
                    let borrowed = dom.borrow();
                    let strip = if kind == "opacity" {
                        &borrowed.opacity
                    } else {
                        &borrowed.hue
                    };
                    let _ = strip.dom.class_list().add_1("grabbing");
                }
                let report: Rc<dyn Fn(f64, f64)> = {
                    let emit = emit.clone();
                    let session = session.clone();
                    let drag_saturation = dom.borrow().drag_saturation.clone();
                    let drag_strip = dom.borrow().drag_strip.clone();
                    Rc::new(move |x: f64, y: f64| {
                        let left = x - rect.left();
                        let top = y - rect.top();
                        if kind == "saturation" {
                            let s_value = (left / rect.width()).clamp(0.0, 1.0);
                            let v_value = (1.0 - top / rect.height()).clamp(0.0, 1.0);
                            *drag_saturation.borrow_mut() = Some((s_value, v_value));
                            emit(&obj(&[
                                ("type", s("colorPicker")),
                                ("session", s(&session)),
                                ("action", s("saturation")),
                                ("s", n(s_value)),
                                ("v", n(v_value)),
                            ]));
                        } else {
                            // The strip's value space excludes the slider.
                            let height = rect.height() - 4.0;
                            let value = (1.0 - top / height).clamp(0.0, 1.0);
                            *drag_strip.borrow_mut() = Some((kind, value));
                            emit(&obj(&[
                                ("type", s("colorPicker")),
                                ("session", s(&session)),
                                ("action", s(kind)),
                                ("value", n(value)),
                            ]));
                        }
                    })
                };
                if !is_selection {
                    report(event.client_x() as f64, event.client_y() as f64);
                }
                let document = super::document();
                let move_report = report.clone();
                let move_closure: Rc<RefCell<Option<Closure<dyn FnMut(Event)>>>> =
                    Rc::new(RefCell::new(Some(Closure::wrap(Box::new(
                        move |event: Event| {
                            if let Ok(event) = event.dyn_into::<PointerEvent>() {
                                move_report(
                                    event.client_x() as f64,
                                    event.client_y() as f64,
                                );
                            }
                        },
                    ) as Box<dyn FnMut(Event)>))));
                let _ = document.add_event_listener_with_callback(
                    "pointermove",
                    move_closure
                        .borrow()
                        .as_ref()
                        .unwrap()
                        .as_ref()
                        .unchecked_ref(),
                );
                let up_dom = dom.clone();
                let up_emit = emit.clone();
                let up_session = session.clone();
                let up_move = move_closure.clone();
                let up_self: Rc<RefCell<Option<Closure<dyn FnMut(Event)>>>> =
                    Rc::new(RefCell::new(None));
                let up_self_inner = up_self.clone();
                let up_closure = Closure::wrap(Box::new(move |_event: Event| {
                    let document = super::document();
                    if let Some(closure) = up_move.borrow().as_ref() {
                        let _ = document.remove_event_listener_with_callback(
                            "pointermove",
                            closure.as_ref().unchecked_ref(),
                        );
                    }
                    if let Some(closure) = up_self_inner.borrow().as_ref() {
                        let _ = document
                            .remove_event_listener_with_callback_and_bool(
                                "pointerup",
                                closure.as_ref().unchecked_ref(),
                                true,
                            );
                    }
                    {
                        let borrowed = up_dom.borrow();
                        *borrowed.saturation_dragging.borrow_mut() = false;
                        let _ = borrowed.opacity.dom.class_list().remove_1("grabbing");
                        let _ = borrowed.hue.dom.class_list().remove_1("grabbing");
                    }
                    up_emit(&obj(&[
                        ("type", s("colorPicker")),
                        ("session", s(&up_session)),
                        ("action", s("flush")),
                    ]));
                }) as Box<dyn FnMut(Event)>);
                let _ = document.add_event_listener_with_callback_and_bool(
                    "pointerup",
                    up_closure.as_ref().unchecked_ref(),
                    true,
                );
                *up_self.borrow_mut() = Some(up_closure);
                let mut borrowed = dom.borrow_mut();
                borrowed.drag_closures.push(move_closure);
                borrowed.drag_closures.push(up_self);
            }) as Box<dyn FnMut(Event)>);
            let _ = target
                .add_event_listener_with_callback("pointerdown", closure.as_ref().unchecked_ref());
            closures.push((target.into(), "pointerdown".to_string(), closure));
        }
    }

    pub fn update(&mut self, sync: &ColorSync) {
        self.session = sync.session.clone();
        self.hsva = sync.hsva;
        self.rgba = sync.rgba;
        let _ = self
            .picked
            .style()
            .set_property("background-color", &sync.picked_css);
        let _ = self
            .picked
            .class_list()
            .toggle_with_force("light", sync.light);
        self.presentation.set_text_content(Some(&sync.label));
        let _ = self
            .original
            .style()
            .set_property("background-color", &sync.original_css);
        if let Some(insert) = &self.insert {
            if !sync.insert_label.is_empty() {
                insert.set_text_content(Some(&sync.insert_label));
            }
        }
        // Opacity overlay: opaque at the top, transparent below.
        let (r, g, b) = (
            self.rgba[0] as i32,
            self.rgba[1] as i32,
            self.rgba[2] as i32,
        );
        let opaque = rustaco_core::color_picker::Color::from_rgba(
            rustaco_core::color_picker::Rgba::new(r as f64, g as f64, b as f64, 1.0),
        )
        .format_css();
        let transparent = rustaco_core::color_picker::Color::from_rgba(
            rustaco_core::color_picker::Rgba::new(r as f64, g as f64, b as f64, 0.0),
        )
        .format_css();
        let _ = self.opacity.overlay.style().set_property(
            "background",
            &format!("linear-gradient(to bottom, {opaque} 0%, {transparent} 100%)"),
        );
        self.layout();
    }

    /// `layout()`: size the canvas, repaint, reposition selection
    /// and sliders.
    pub fn layout(&mut self) {
        let width = self.saturation_wrap.client_width() as f64;
        let height = self.saturation_wrap.client_height() as f64;
        if width > 0.0 && height > 0.0 {
            let ratio = web_sys::window()
                .map(|w| w.device_pixel_ratio())
                .unwrap_or(1.0);
            self.canvas.set_width((width * ratio) as u32);
            self.canvas.set_height((height * ratio) as u32);
            if !*self.saturation_dragging.borrow() {
                self.paint();
            }
            let (s_value, v_value) = match *self.drag_saturation.borrow() {
                Some(position) => position,
                _ => (self.hsva[1], self.hsva[2]),
            };
            let selection_width = if self.standalone { width - 1.0 } else { width };
            let _ = self
                .selection
                .style()
                .set_property("left", &format!("{}px", s_value * selection_width));
            let _ = self
                .selection
                .style()
                .set_property("top", &format!("{}px", height - v_value * height));
        }
        for (strip, kind, value) in [
            (&self.opacity, "opacity", self.hsva[3]),
            (&self.hue, "hue", 1.0 - self.hsva[0] / 360.0),
        ] {
            let value = match *self.drag_strip.borrow() {
                Some((drag_kind, drag_value)) if drag_kind == kind => drag_value,
                _ => value,
            };
            let height = (strip.dom.offset_height() - strip.slider.offset_height()) as f64;
            if height > 0.0 {
                let _ = strip
                    .slider
                    .style()
                    .set_property("top", &format!("{}px", (1.0 - value) * height));
            }
        }
    }

    fn paint(&self) {
        let saturated = rustaco_core::color_picker::Color::from_hsva(
            rustaco_core::color_picker::Hsva::new(self.hsva[0], 1.0, 1.0, 1.0),
        )
        .format_css();
        let Ok(Some(ctx)) = self.canvas.get_context("2d") else {
            return;
        };
        let Ok(ctx) = ctx.dyn_into::<CanvasRenderingContext2d>() else {
            return;
        };
        let width = self.canvas.width() as f64;
        let height = self.canvas.height() as f64;
        let white = ctx.create_linear_gradient(0.0, 0.0, width, 0.0);
        let _ = white.add_color_stop(0.0, "rgba(255, 255, 255, 1)");
        let _ = white.add_color_stop(0.5, "rgba(255, 255, 255, 0.5)");
        let _ = white.add_color_stop(1.0, "rgba(255, 255, 255, 0)");
        let black = ctx.create_linear_gradient(0.0, 0.0, 0.0, height);
        let _ = black.add_color_stop(0.0, "rgba(0, 0, 0, 0)");
        let _ = black.add_color_stop(1.0, "rgba(0, 0, 0, 1)");
        ctx.begin_path();
        ctx.rect(0.0, 0.0, width, height);
        ctx.set_fill_style_str(&saturated);
        ctx.fill();
        ctx.set_fill_style_canvas_gradient(&white);
        ctx.fill();
        ctx.set_fill_style_canvas_gradient(&black);
        ctx.fill();
    }

    pub fn header(&self) -> &HtmlElement {
        &self.header
    }
    pub fn body(&self) -> &HtmlElement {
        &self.body
    }
    pub fn picked(&self) -> &HtmlElement {
        &self.picked
    }
    pub fn original(&self) -> &HtmlElement {
        &self.original
    }
    pub fn saturation_width(&self) -> f64 {
        self.saturation_wrap.client_width() as f64
    }
    pub fn body_width(&self) -> f64 {
        self.body.client_width() as f64
    }
    pub fn standalone(&self) -> bool {
        self.standalone
    }
    pub fn session(&self) -> &str {
        &self.session
    }
}
