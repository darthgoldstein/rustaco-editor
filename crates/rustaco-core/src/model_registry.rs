//! Monaco's model registry (`modelService.js`): the models by URI, in creation order, with the events
//! `onDidCreateModel` and `onWillDisposeModel`.

use crate::model::{units, TextModel};

/// A registry event, in the order it fired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryEvent {
    /// `onDidCreateModel`.
    Created(String),
    /// `onWillDisposeModel`, before the model is removed.
    WillDispose(String),
}

/// Monaco's `ModelService.createModel` refuses a URI that already has a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateModel;

#[derive(Default)]
pub struct ModelRegistry {
    models: Vec<(String, TextModel)>,
    events: Vec<RegistryEvent>,
}

impl ModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Monaco's `createModel(value, language, uri)`: the model is created and `Created` fires.
    pub fn create(&mut self, uri: &str, text: &str) -> Result<(), DuplicateModel> {
        if self.models.iter().any(|(u, _)| u == uri) {
            return Err(DuplicateModel);
        }
        self.models
            .push((uri.to_string(), TextModel::new_units(&units(text))));
        self.events.push(RegistryEvent::Created(uri.to_string()));
        Ok(())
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
