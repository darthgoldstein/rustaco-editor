//! Monaco's `TextModelResolvedOptions` and the model option updates (`textModel.js`: `resolveOptions`,
//! `updateOptions`, `detectIndentation`).

use std::collections::HashMap;

use crate::indentation::guess_indentation;
use crate::model::{Eol, TextModel};

/// `EDITOR_MODEL_DEFAULTS.bracketPairColorizationOptions` and the shape of the resolved option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BracketPairColorizationOptions {
    pub enabled: bool,
    pub independent_color_pool_per_bracket_type: bool,
}

impl Default for BracketPairColorizationOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            independent_color_pool_per_bracket_type: false,
        }
    }
}

/// Monaco's `indentSize`, which may be the string `'tabSize'` to follow `tabSize`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentSize {
    TabSize,
    Size(i64),
}

/// Monaco's `TextModelResolvedOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelOptions {
    pub tab_size: i64,
    /// The numeric indent size, equal to `tab_size` when the size follows `tabSize`.
    pub indent_size: i64,
    indent_size_is_tab_size: bool,
    pub insert_spaces: bool,
    pub default_eol: i64,
    pub trim_auto_whitespace: bool,
    pub bracket_pair_colorization: BracketPairColorizationOptions,
}

/// Monaco's `TextModelResolvedOptions.createChangeEvent` result: which of the four fields changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptionsChange {
    pub tab_size: bool,
    pub indent_size: bool,
    pub insert_spaces: bool,
    pub trim_auto_whitespace: bool,
}

impl ModelOptions {
    /// Monaco's `new TextModelResolvedOptions(src)`: clamps sizes to at least 1 and truncates to integers.
    pub fn resolve(
        tab_size: i64,
        indent_size: IndentSize,
        insert_spaces: bool,
        default_eol: i64,
        trim_auto_whitespace: bool,
        bracket_pair_colorization: BracketPairColorizationOptions,
    ) -> Self {
        let tab_size = tab_size.max(1);
        let (indent_size, indent_size_is_tab_size) = match indent_size {
            IndentSize::TabSize => (tab_size, true),
            IndentSize::Size(n) => (n.max(1), false),
        };
        Self {
            tab_size,
            indent_size,
            indent_size_is_tab_size,
            insert_spaces,
            default_eol,
            trim_auto_whitespace,
            bracket_pair_colorization,
        }
    }

    /// Monaco's `originalIndentSize`: `'tabSize'` when the size follows `tabSize`.
    pub fn original_indent_size(&self) -> IndentSize {
        if self.indent_size_is_tab_size {
            IndentSize::TabSize
        } else {
            IndentSize::Size(self.indent_size)
        }
    }

    /// Monaco's `createChangeEvent(newOpts)`.
    pub fn change_to(&self, new: &ModelOptions) -> OptionsChange {
        OptionsChange {
            tab_size: self.tab_size != new.tab_size,
            indent_size: self.indent_size != new.indent_size,
            insert_spaces: self.insert_spaces != new.insert_spaces,
            trim_auto_whitespace: self.trim_auto_whitespace != new.trim_auto_whitespace,
        }
    }
}

/// Monaco's `TextModel.DEFAULT_CREATION_OPTIONS` as the standalone `createModel` applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreationOptions {
    pub tab_size: i64,
    pub indent_size: IndentSize,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub default_eol: i64,
    pub trim_auto_whitespace: bool,
    pub bracket_pair_colorization: BracketPairColorizationOptions,
}

impl Default for CreationOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            indent_size: IndentSize::Size(4),
            insert_spaces: true,
            detect_indentation: true,
            default_eol: 1,
            trim_auto_whitespace: true,
            bracket_pair_colorization: BracketPairColorizationOptions::default(),
        }
    }
}

/// The settings that new models take their options from: the `editor.*` values of Monaco's configuration service,
/// which the options of `editor.create` and `editor.updateOptions` change for every model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelSettings {
    pub tab_size: i64,
    pub indent_size: IndentSize,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub trim_auto_whitespace: bool,
    pub bracket_pair_colorization: BracketPairColorizationOptions,
    /// The line ending of a text without one, which depends on the operating system: 1 for LF, 2 for CRLF.
    pub default_eol: i64,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            tab_size: 4,
            indent_size: IndentSize::TabSize,
            insert_spaces: true,
            detect_indentation: true,
            trim_auto_whitespace: true,
            bracket_pair_colorization: BracketPairColorizationOptions::default(),
            default_eol: 1,
        }
    }
}

/// The `editor.*` settings that Monaco's `modesRegistry.js` overrides for a language. An override wins over what the
/// user sets for all languages.
fn overridden_settings(language: &str) -> &'static [&'static str] {
    match language {
        "go" | "makefile" => &["insertSpaces"],
        "yaml" => &["insertSpaces", "tabSize"],
        _ => &[],
    }
}

impl ModelSettings {
    /// `ModelService.getCreationOptions(language)`.
    pub fn creation_options(&self, language: &str) -> CreationOptions {
        let mut options = CreationOptions {
            tab_size: self.tab_size,
            indent_size: self.indent_size,
            insert_spaces: self.insert_spaces,
            detect_indentation: self.detect_indentation,
            default_eol: self.default_eol,
            trim_auto_whitespace: self.trim_auto_whitespace,
            bracket_pair_colorization: self.bracket_pair_colorization,
        };
        match language {
            "go" | "makefile" => options.insert_spaces = false,
            "yaml" => {
                options.insert_spaces = true;
                options.tab_size = 2;
            }
            "shellscript" => options.default_eol = 1,
            _ => {}
        }
        options
    }
}

/// The settings with `ModelService._modelCreationOptionsByLanguageAndResource`: the creation options that were last
/// computed for a language and a URI.
#[derive(Clone, Debug, Default)]
pub struct ModelDefaults {
    settings: ModelSettings,
    computed: HashMap<(String, String), CreationOptions>,
}

impl ModelDefaults {
    pub fn new(settings: ModelSettings) -> Self {
        Self {
            settings,
            computed: HashMap::new(),
        }
    }

    /// `getCreationOptions(language, uri)`.
    pub fn creation_options(&mut self, language: &str, uri: &str) -> CreationOptions {
        let settings = self.settings;
        *self
            .computed
            .entry((language.to_string(), uri.to_string()))
            .or_insert_with(|| settings.creation_options(language))
    }

    /// `_onDidChangeLanguage`: gives a model the options of its new language, when they differ from the old ones.
    pub fn language_changed(&mut self, model: &mut TextModel, uri: &str, old: &str) {
        let before = self.creation_options(old, uri);
        let after = self.creation_options(model.language_id(), uri);
        model.apply_creation_options(after, Some(before));
    }

    /// `_onWillDispose`: the options of a disposed model are computed anew when a model
    /// with its URI is created.
    pub fn forget(&mut self, language: &str, uri: &str) {
        self.computed
            .remove(&(language.to_string(), uri.to_string()));
    }

    /// The first half of `_updateModelOptions`, for a host that keeps the models: the settings have changed. The
    /// options that models had until now are returned, for `configure_model`.
    pub fn begin_configure(&mut self, settings: ModelSettings) -> ModelDefaults {
        let old = std::mem::take(&mut self.computed);
        ModelDefaults {
            settings: std::mem::replace(&mut self.settings, settings),
            computed: old,
        }
    }

    /// The second half, for one model. `old` is what `begin_configure` returned.
    pub fn configure_model(
        &mut self,
        old: &mut ModelDefaults,
        changed: &[String],
        uri: &str,
        model: &mut TextModel,
    ) {
        let language = model.language_id().to_string();
        // `affectsConfiguration('editor')`: a setting that the language overrides has not changed for it.
        let overridden = overridden_settings(&language);
        if changed.iter().all(|c| overridden.contains(&c.as_str())) {
            return;
        }
        let after = self.creation_options(&language, uri);
        let before = old.computed.remove(&(language, uri.to_string()));
        model.apply_creation_options(after, before);
    }

    /// `_updateModelOptions`: the settings have changed. `changed` names the `editor.*` settings that have a new value,
    /// which need not be settings of a model.
    pub fn configure<'a>(
        &mut self,
        settings: ModelSettings,
        changed: &[String],
        models: impl Iterator<Item = (&'a str, &'a mut TextModel)>,
    ) {
        if changed.is_empty() {
            return;
        }
        let mut old = self.begin_configure(settings);
        for (uri, model) in models {
            self.configure_model(&mut old, changed, uri, model);
        }
    }
}

/// Monaco's `updateOptions` argument. An absent field keeps the current value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateOptions {
    pub tab_size: Option<i64>,
    pub indent_size: Option<IndentSize>,
    pub insert_spaces: Option<bool>,
    pub trim_auto_whitespace: Option<bool>,
    pub bracket_pair_colorization: Option<BracketPairColorizationOptions>,
}

impl TextModel {
    /// Monaco's `TextModel.resolveOptions`: with `detectIndentation`, the tab size and insert-spaces come from
    /// the guesser, using the creation values as defaults.
    pub(crate) fn resolve_creation_options(&self, o: CreationOptions) -> ModelOptions {
        if o.detect_indentation {
            let (insert_spaces, tab_size) = guess_indentation(self, o.tab_size, o.insert_spaces);
            return ModelOptions::resolve(
                tab_size,
                IndentSize::TabSize,
                insert_spaces,
                o.default_eol,
                o.trim_auto_whitespace,
                o.bracket_pair_colorization,
            );
        }
        ModelOptions::resolve(
            o.tab_size,
            o.indent_size,
            o.insert_spaces,
            o.default_eol,
            o.trim_auto_whitespace,
            o.bracket_pair_colorization,
        )
    }

    /// `ModelService._setModelOptionsForModel`. Without `current`, the options are applied even if they are the same.
    pub fn apply_creation_options(
        &mut self,
        new: CreationOptions,
        current: Option<CreationOptions>,
    ) {
        if let Some(current) = current {
            if current.default_eol != new.default_eol && self.line_count() == 1 {
                self.set_eol(if new.default_eol == 1 {
                    Eol::Lf
                } else {
                    Eol::CrLf
                });
            }
            let same = CreationOptions {
                default_eol: new.default_eol,
                ..current
            };
            if same == new {
                return;
            }
        }
        if new.detect_indentation {
            self.detect_indentation(new.insert_spaces, new.tab_size);
            self.update_options(UpdateOptions {
                trim_auto_whitespace: Some(new.trim_auto_whitespace),
                bracket_pair_colorization: Some(new.bracket_pair_colorization),
                ..Default::default()
            });
        } else {
            self.update_options(UpdateOptions {
                tab_size: Some(new.tab_size),
                indent_size: Some(new.indent_size),
                insert_spaces: Some(new.insert_spaces),
                trim_auto_whitespace: Some(new.trim_auto_whitespace),
                bracket_pair_colorization: Some(new.bracket_pair_colorization),
            });
        }
    }

    /// Monaco's `getOptions`.
    pub fn options(&self) -> ModelOptions {
        self.options
    }

    /// Monaco's `updateOptions`. Fires `OptionsChanged` only when the resolved options change.
    pub fn update_options(&mut self, update: UpdateOptions) {
        let tab_size = update.tab_size.unwrap_or(self.options.tab_size);
        let indent_size = update
            .indent_size
            .unwrap_or_else(|| self.options.original_indent_size());
        let insert_spaces = update.insert_spaces.unwrap_or(self.options.insert_spaces);
        let trim_auto_whitespace = update
            .trim_auto_whitespace
            .unwrap_or(self.options.trim_auto_whitespace);
        let bracket = update
            .bracket_pair_colorization
            .unwrap_or(self.options.bracket_pair_colorization);
        let new = ModelOptions::resolve(
            tab_size,
            indent_size,
            insert_spaces,
            self.options.default_eol,
            trim_auto_whitespace,
            bracket,
        );
        if new == self.options {
            return;
        }
        let change = self.options.change_to(&new);
        self.options = new;
        self.reset_bracket_tree();
        self.decorations
            .emitter
            .events
            .push(crate::decorations::ModelEvent::OptionsChanged(change));
    }

    /// Monaco's `detectIndentation(defaultInsertSpaces, defaultTabSize)`: re-guesses the indentation from the
    /// text and applies it as an update.
    pub fn detect_indentation(&mut self, default_insert_spaces: bool, default_tab_size: i64) {
        let (insert_spaces, tab_size) =
            guess_indentation(self, default_tab_size, default_insert_spaces);
        self.update_options(UpdateOptions {
            tab_size: Some(tab_size),
            // Monaco's detectIndentation sets the indent size to the guessed tab size as a number.
            indent_size: Some(IndentSize::Size(tab_size)),
            insert_spaces: Some(insert_spaces),
            ..Default::default()
        });
    }
}
