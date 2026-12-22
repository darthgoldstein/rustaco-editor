//! Monaco's model registry (`modelService.js`): the models by URI, in creation order, with the events
//! `onDidCreateModel` and `onWillDisposeModel`.

use crate::model::{units, TextModel};
use crate::model_options::{ModelDefaults, ModelSettings};

/// A registry event, in the order it fired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryEvent {
    /// `onDidCreateModel`.
    Created(String),
    /// `onWillDisposeModel`, before the model is removed.
    WillDispose(String),
    /// `onDidChangeModelLanguage`: the URI, and the old and new language ids.
    LanguageChanged {
        uri: String,
        old: String,
        new: String,
    },
}

/// Monaco's `ModelService.createModel` refuses a URI that already has a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateModel;

#[derive(Default)]
pub struct ModelRegistry {
    models: Vec<(String, TextModel)>,
    events: Vec<RegistryEvent>,
    defaults: ModelDefaults,
}

impl ModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Monaco's `createModel(value, language, uri)`: the model is created and `Created` fires.
    pub fn create(&mut self, uri: &str, text: &str) -> Result<(), DuplicateModel> {
        self.create_with_language(uri, text, None)
    }

    /// `createModel(value, language, uri)` with the language id; `None` is `plaintext`.
    pub fn create_with_language(
        &mut self,
        uri: &str,
        text: &str,
        language: Option<&str>,
    ) -> Result<(), DuplicateModel> {
        if self.models.iter().any(|(u, _)| u == uri) {
            return Err(DuplicateModel);
        }
        let options = self
            .defaults
            .creation_options(language.unwrap_or("plaintext"), uri);
        let mut model = TextModel::with_creation_options(&units(text), options);
        if let Some(language) = language {
            model.set_language_id(language);
        }
        self.models.push((uri.to_string(), model));
        self.events.push(RegistryEvent::Created(uri.to_string()));
        Ok(())
    }

    /// Monaco's `getModel(uri)`, for changes to the model.
    pub fn get_mut(&mut self, uri: &str) -> Option<&mut TextModel> {
        self.models
            .iter_mut()
            .find(|(u, _)| u == uri)
            .map(|(_, m)| m)
    }

    /// Monaco's `setModelLanguage`: fires `LanguageChanged` when the language changes. Returns false when there
    /// is no such model.
    pub fn set_language(&mut self, uri: &str, language: &str) -> bool {
        let Some((_, model)) = self.models.iter_mut().find(|(u, _)| u == uri) else {
            return false;
        };
        if let Some(old) = model.set_language_id(language) {
            self.defaults.language_changed(model, uri, &old);
            self.events.push(RegistryEvent::LanguageChanged {
                uri: uri.to_string(),
                old,
                new: language.to_string(),
            });
        }
        true
    }

    /// The options of an editor have changed the settings of all models. `changed` names the settings that have a new
    /// value.
    pub fn configure(&mut self, settings: ModelSettings, changed: &[String]) {
        let models = self.models.iter_mut().map(|(u, m)| (u.as_str(), m));
        self.defaults.configure(settings, changed, models);
    }

    /// Monaco's `getModel(uri)`.
    pub fn get(&self, uri: &str) -> Option<&TextModel> {
        self.models.iter().find(|(u, _)| u == uri).map(|(_, m)| m)
    }

    /// Monaco's `getModels()`: the URIs in creation order.
    pub fn uris(&self) -> Vec<String> {
        self.models.iter().map(|(u, _)| u.clone()).collect()
    }

    /// Monaco's `model.dispose()` through the registry: `WillDispose` fires, then the model is removed.
    /// Returns whether a model was removed.
    pub fn dispose(&mut self, uri: &str) -> bool {
        let Some(index) = self.models.iter().position(|(u, _)| u == uri) else {
            return false;
        };
        self.events
            .push(RegistryEvent::WillDispose(uri.to_string()));
        self.models.remove(index);
        true
    }

    /// The events since the last call, in the order they fired.
    pub fn take_events(&mut self) -> Vec<RegistryEvent> {
        std::mem::take(&mut self.events)
    }
}
