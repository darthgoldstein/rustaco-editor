//! The parameter hints and code lens widget DOM
//! (`editor/contrib/parameterHints/browser/parameterHintsWidget.js`,
//! `editor/contrib/codelens/browser/codelensWidget.js`), in Rust via
//! `web-sys` like the rest of the view. The shell owns the controller
//! state (providers, timers, commands); this module builds Monaco's
//! DOM structure and classes, syncs it from the state the shell
//! passes, measures and positions it, and reports semantic events
//! (`parameterHintsPrev`, `parameterHintsNext`, `codeLensClick`)
//! through the view's event callback.
//!
//! The parameter hints widget is Monaco's overflowing content widget
//! above the cursor (below when there is no room above); the code
//! lens widgets are its content widgets in the view zone above each
//! lens line, which the view reserves in `view.rs`. Markdown
//! documentation arrives parsed by the core (`hover.rs`), as with
//! hover; codicon glyphs are not drawn (the font is milestone 8),
//! the classes match.

use std::rc::Rc;

use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement};

use super::hover_widget::{rendered_markdown, MarkdownContentSync};
use super::{el, n, obj, s, set_style};

type Closures = Vec<(web_sys::EventTarget, String, Closure<dyn FnMut(Event)>)>;
type Emit = Rc<dyn Fn(&js_sys::Object) -> JsValue>;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct DocSync {
    /// parameter | signature
    pub kind: String,
    /// A plain-text documentation string.
    pub text: Option<String>,
    /// A markdown documentation string, core-parsed.
    pub markdown: Option<MarkdownContentSync>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ParameterHintsSync {
    pub visible: bool,
    /// The `visible` class, which Monaco adds 100ms after showing.
    pub show_class: bool,
    pub multiple: bool,
    pub overloads: String,
    pub before: String,
    pub active: String,
    pub after: String,
    pub has_parameters: bool,
    pub has_docs: bool,
    pub docs: Vec<DocSync>,
    /// Anchor geometry relative to the editor root.
    pub anchor_left: f64,
    pub anchor_top: f64,
    pub line_height: f64,
    pub editor_width: f64,
    pub editor_height: f64,
    pub font_size: f64,
    pub font_family: String,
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

pub struct ParameterHintsDom {
    element: HtmlElement,
    wrapper: HtmlElement,
    overloads: HtmlElement,
    signature: HtmlElement,
    docs: HtmlElement,
    body: HtmlElement,
    emit: Emit,
}

impl ParameterHintsDom {
    pub fn new(
        container: &HtmlElement,
        emit: Emit,
        closures: &mut Closures,
    ) -> ParameterHintsDom {
        // `createParameterHintDOMNodes`.
        let element = el("div", "editor-widget parameter-hints-widget");
        let wrapper = el("div", "phwrapper");
        wrapper.set_tab_index(-1);
        let controls = el("div", "controls");
        let previous = el("div", "button codicon codicon-parameter-hints-previous");
        let overloads = el("div", "overloads");
        let next = el("div", "button codicon codicon-parameter-hints-next");
        let _ = controls.append_child(&previous);
        let _ = controls.append_child(&overloads);
        let _ = controls.append_child(&next);
        let _ = wrapper.append_child(&controls);
        for (button, kind) in [
            (previous, "parameterHintsPrev"),
            (next, "parameterHintsNext"),
        ] {
            let emit2 = emit.clone();
            let closure = Closure::wrap(Box::new(move |e: Event| {
                e.prevent_default();
                e.stop_propagation();
                emit2(&obj(&[("type", s(kind))]));
            }) as Box<dyn FnMut(Event)>);
            let target: web_sys::EventTarget = button.into();
            let _ =
                target.add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
            closures.push((target, "click".to_string(), closure));
        }
        let body = el("div", "body");
        let scrollable = el("div", "monaco-scrollable-element");
        let _ = scrollable.set_attribute("role", "presentation");
        set_style(&scrollable, "position:relative;overflow:hidden;");
        set_style(&body, "overflow:auto;scrollbar-width:none;");
        let _ = scrollable.append_child(&body);
        let _ = scrollable.append_child(&scrollbar(false));
        let _ = scrollable.append_child(&scrollbar(true));
        let _ = wrapper.append_child(&scrollable);
        let signature = el("div", "signature");
        let docs = el("div", "docs");
        let _ = body.append_child(&signature);
        let _ = body.append_child(&docs);
        let _ = element.append_child(&wrapper);
        let _ = element.style().set_property("user-select", "text");
        set_style(&element, "position:absolute;visibility:hidden;");
        let _ = container.append_child(&element);
        ParameterHintsDom {
            element,
            wrapper,
            overloads,
            signature,
            docs,
            body,
            emit,
        }
    }

    /// Syncs from the shell's state; returns the placement as JSON
    /// (`{left, top, width, height}`), or `{}` when hidden.
    pub fn sync(&mut self, sync: &ParameterHintsSync) -> String {
        if !sync.visible {
            let _ = self.element.class_list().remove_1("visible");
            set_style(&self.element, "position:absolute;visibility:hidden;");
            return "{}".to_string();
        }
        let _ = self
            .element
            .class_list()
            .toggle_with_force("multiple", sync.multiple);
        let _ = self
            .element
            .class_list()
            .toggle_with_force("visible", sync.show_class);
        self.overloads.set_text_content(Some(&sync.overloads));
        // `render`: the signature code split around the active
        // parameter, then the documentation rows.
        self.signature.set_inner_html("");
        let code = el("div", "code");
        if !sync.has_parameters {
            let label = el("span", "");
            label.set_text_content(Some(&sync.before));
            let _ = code.append_child(&label);
        } else {
            let before = el("span", "");
            before.set_text_content(Some(&sync.before));
            let active = el("span", "parameter active");
            active.set_text_content(Some(&sync.active));
            let after = el("span", "");
            after.set_text_content(Some(&sync.after));
            let _ = code.append_child(&before);
            let _ = code.append_child(&active);
            let _ = code.append_child(&after);
        }
        let _ = self.signature.append_child(&code);
        let _ = self
            .signature
            .class_list()
            .toggle_with_force("has-docs", sync.has_docs);
        self.docs.set_inner_html("");
        for doc in &sync.docs {
            if doc.kind == "parameter" {
                let paragraph = el("p", "");
                let documentation = el("span", "documentation");
                if let Some(text) = &doc.text {
                    documentation.set_text_content(Some(text));
                } else if let Some(markdown) = &doc.markdown {
                    let rendered = rendered_markdown(
                        &markdown.blocks,
                        &self.emit,
                        &sync.font_family,
                        sync.font_size,
                    );
                    let _ = rendered.class_list().add_1("markdown-docs");
                    let _ = documentation.append_child(&rendered);
                }
                let _ = paragraph.append_child(&documentation);
                let _ = self.docs.append_child(&paragraph);
            } else if let Some(text) = &doc.text {
                let paragraph = el("p", "");
                paragraph.set_text_content(Some(text));
                let _ = self.docs.append_child(&paragraph);
            } else if let Some(markdown) = &doc.markdown {
                let rendered = rendered_markdown(
                    &markdown.blocks,
                    &self.emit,
                    &sync.font_family,
                    sync.font_size,
                );
                let _ = rendered.class_list().add_1("markdown-docs");
                let _ = self.docs.append_child(&rendered);
            }
        }
        let _ = self
            .docs
            .class_list()
            .toggle_with_force("empty", !sync.has_docs);
        // `updateFont` and `updateMaxHeight`.
        let line_height_ratio = if sync.font_size > 0.0 {
            sync.line_height / sync.font_size
        } else {
            1.5
        };
        let max_height = (sync.editor_height / 4.0).max(250.0);
        let _ = self
            .element
            .style()
            .set_property("font-size", &format!("{}px", sync.font_size));
        let _ = self
            .element
            .style()
            .set_property("line-height", &format!("{line_height_ratio}"));
        let _ = self.element.style().set_property(
            "--vscode-parameterHintsWidget-editorFontFamily",
            &sync.font_family,
        );
        let _ = self.element.style().set_property(
            "--vscode-parameterHintsWidget-editorFontFamilyDefault",
            "\"Droid Sans Mono\", monospace",
        );
        let _ = self
            .element
            .style()
            .set_property("max-height", &format!("{max_height}px"));
        let _ = self
            .wrapper
            .style()
            .set_property("max-height", &format!("{max_height}px"));
        // Measure, then place above the cursor, below when there is
        // no room above (the content widget preferences), clamped
        // horizontally to the editor.
        set_style(
            &self.element,
            &format!(
                "position:absolute;visibility:hidden;left:0px;top:0px;font-size:{}px;line-height:{};max-height:{}px;user-select:text;",
                sync.font_size, line_height_ratio, max_height
            ),
        );
        let width = self.element.offset_width() as f64;
        let height = self.element.offset_height() as f64;
        let left = sync
            .anchor_left
            .min((sync.editor_width - width).max(0.0))
            .max(0.0);
        let mut top = sync.anchor_top - height;
        if top < 0.0 {
            top = sync.anchor_top + sync.line_height;
        }
        set_style(
            &self.element,
            &format!(
                "position:absolute;left:{}px;top:{}px;font-size:{}px;line-height:{};max-height:{}px;user-select:text;z-index:39;",
                left, top, sync.font_size, line_height_ratio, max_height
            ),
        );
        let _ = self.body.scroll_top();
        serde_json::json!({
            "left": left, "top": top, "width": width, "height": height,
        })
        .to_string()
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct CodeLensGroupSync {
    pub line: i64,
    /// The content widget's position relative to the editor root:
    /// the zone above the line, at its first non-whitespace column.
    pub left: f64,
    pub top: f64,
    pub height: f64,
    pub fade_in: bool,
    /// The children plan of the core (`code_lens_children`).
    pub children: Vec<Value>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct CodeLensSync {
    pub groups: Vec<CodeLensGroupSync>,
    pub font_size: f64,
    pub font_family: String,
    pub line_height: f64,
}

pub struct CodeLensDom {
    container: HtmlElement,
    emit: Emit,
    closures: Closures,
}

impl CodeLensDom {
    pub fn new(container: &HtmlElement, emit: Emit) -> CodeLensDom {
        CodeLensDom {
            container: container.clone(),
            emit,
            closures: Vec::new(),
        }
    }

    /// Rebuilds the lens content widgets from the shell's state. The
    /// widgets are Monaco's `span.codelens-decoration` with link /
    /// span / separator children; a mousedown on a link reports
    /// `codeLensClick` with the group line and lens index, as
    /// Monaco's controller executes the command on mouse down.
    pub fn sync(&mut self, sync: &CodeLensSync) {
        // Drop the old widgets (and their listeners).
        for child in self
            .container
            .query_selector_all(":scope > .codelens-decoration")
            .map(|list| {
                (0..list.length())
                    .filter_map(|i| list.item(i))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        {
            if let Ok(element) = child.dyn_into::<HtmlElement>() {
                element.remove();
            }
        }
        self.closures.clear();
        for group in &sync.groups {
            let node = el("span", "codelens-decoration");
            if group.fade_in {
                let _ = node.class_list().add_1("fadein");
            }
            set_style(
                &node,
                &format!(
                    "position:absolute;left:{}px;top:{}px;height:{}px;pointer-events:auto;font-family:var(--vscode-editorCodeLens-fontFamily, -apple-system, BlinkMacSystemFont, \"Segoe WPC\", \"Segoe UI\", system-ui, Ubuntu, \"Droid Sans\", sans-serif);",
                    group.left, group.top, group.height
                ),
            );
            for child in &group.children {
                match child["kind"].as_str() {
                    Some("link") => {
                        let link = el("a", "");
                        if let Some(id) = child["id"].as_str() {
                            link.set_id(id);
                        }
                        if let Some(title) = child["title"].as_str() {
                            link.set_title(title);
                        }
                        let _ = link.set_attribute("role", "button");
                        append_label_parts(&link, &child["parts"]);
                        let emit = self.emit.clone();
                        let line = group.line;
                        let lens = child["lens"].as_i64().unwrap_or(0);
                        let closure = Closure::wrap(Box::new(move |e: Event| {
                            e.prevent_default();
                            e.stop_propagation();
                            emit(&obj(&[
                                ("type", s("codeLensClick")),
                                ("line", n(line as f64)),
                                ("lens", n(lens as f64)),
                            ]));
                        }) as Box<dyn FnMut(Event)>);
                        let target: web_sys::EventTarget = link.clone().into();
                        let _ = target.add_event_listener_with_callback(
                            "mousedown",
                            closure.as_ref().unchecked_ref(),
                        );
                        self.closures
                            .push((target, "mousedown".to_string(), closure));
                        let _ = node.append_child(&link);
                    }
                    Some("separator") => {
                        let span = el("span", "");
                        span.set_text_content(child["text"].as_str());
                        let _ = node.append_child(&span);
                    }
                    _ => {
                        let span = el("span", "");
                        if let Some(title) = child["title"].as_str() {
                            span.set_title(title);
                        }
                        if let Some(text) = child["text"].as_str() {
                            span.set_text_content(Some(text));
                        } else {
                            append_label_parts(&span, &child["parts"]);
                        }
                        let _ = node.append_child(&span);
                    }
                }
            }
            let _ = self.container.append_child(&node);
        }
    }
}

/// The label parts of a code lens command (`renderLabelWithIcons`):
/// text nodes and codicon spans.
fn append_label_parts(parent: &HtmlElement, parts: &Value) {
    if let Some(parts) = parts.as_array() {
        for part in parts {
            if let Some(text) = part["text"].as_str() {
                if !text.is_empty() {
                    let _ = parent
                        .append_child(&crate::view::document().create_text_node(text));
                }
            } else if let Some(class) = part["iconClass"].as_str() {
                let _ = parent.append_child(&el("span", class));
            }
        }
    }
}
