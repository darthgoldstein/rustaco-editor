//! The language registration and configuration API (`languages.*`):
//! the registry itself is the core's (`monarch::Registry`); this layer
//! converts values, including `RegExp`s, and adapts a JavaScript
//! tokens provider to the core's `CustomTokenizer`.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, Function, JsString, Object, Reflect, RegExp};
use rustaco_core::monarch::{CustomTokenizer, LanguageEvent};
use serde_json::{Map, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::{json_to_js, to_js_string, MONARCH};

/// A JavaScript value as the core's JSON, with a `RegExp` kept as
/// `{"$re": source, "flags": flags}` (the shape the bundled language
/// data uses) and a function as `{"$function": true}`, which the
/// Monarch compiler refuses: a function-valued Monarch action is a
/// recorded gap.
pub(crate) fn js_value_to_json(value: &JsValue) -> Value {
    if value.is_undefined() || value.is_null() {
        return Value::Null;
    }
    if let Some(text) = value.as_string() {
        return Value::String(text);
    }
    if let Some(number) = value.as_f64() {
        if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
            return Value::Number((number as i64).into());
        }
        return serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number);
    }
    if let Some(boolean) = value.as_bool() {
        return Value::Bool(boolean);
    }
    if value.is_function() {
        let mut map = Map::new();
        map.insert("$function".to_string(), Value::Bool(true));
        return Value::Object(map);
    }
    if let Some(regexp) = value.dyn_ref::<RegExp>() {
        let mut map = Map::new();
        map.insert(
            "$re".to_string(),
            Value::String(String::from(regexp.source())),
        );
        map.insert(
            "flags".to_string(),
            Value::String(String::from(regexp.flags())),
        );
        return Value::Object(map);
    }
    if value.is_array() {
        return Value::Array(
            Array::from(value)
                .iter()
                .map(|entry| js_value_to_json(&entry))
                .collect(),
        );
    }
    if value.is_object() {
        let mut map = Map::new();
        for key in Object::keys(&Object::from(value.clone())).iter() {
            if let Some(key) = key.as_string() {
                let entry = Reflect::get(value, &key.clone().into()).unwrap_or(JsValue::UNDEFINED);
                if !entry.is_undefined() {
                    map.insert(key, js_value_to_json(&entry));
                }
            }
        }
        return Value::Object(map);
    }
    Value::Null
}

fn error_text(error: JsValue) -> String {
    if let Ok(message) = Reflect::get(&error, &"message".into()) {
        if let Some(message) = message.as_string() {
            return message;
        }
    }
    String::from(JsString::from(error))
}

/// A JavaScript `TokensProvider` or `EncodedTokensProvider`. Its
/// states are interned by the provider's own `equals`, so the core
/// compares them by id.
struct JsTokensProvider {
    provider: JsValue,
    encoded: bool,
    states: RefCell<Vec<JsValue>>,
}

impl JsTokensProvider {
    fn new(provider: JsValue, encoded: bool) -> JsTokensProvider {
        JsTokensProvider {
            provider,
            encoded,
            states: RefCell::new(Vec::new()),
        }
    }

    fn method(&self, name: &str) -> Option<Function> {
        Reflect::get(&self.provider, &name.into())
            .ok()
            .and_then(|value| value.dyn_into::<Function>().ok())
    }

    fn intern(&self, state: JsValue) -> Result<u64, String> {
        let mut states = self.states.borrow_mut();
        for (index, known) in states.iter().enumerate() {
            let equal = if state.is_object() || state.is_function() {
                match Reflect::get(&state, &"equals".into())
                    .ok()
                    .and_then(|value| value.dyn_into::<Function>().ok())
                {
                    Some(equals) => equals
                        .call1(&state, known)
                        .map(|value| value.is_truthy())
                        .map_err(error_text)?,
                    None => state == *known,
                }
            } else {
                state == *known
            };
            if equal {
                return Ok(index as u64);
            }
        }
        states.push(state);
        Ok(states.len() as u64 - 1)
    }

    fn state(&self, id: u64) -> JsValue {
        self.states
            .borrow()
            .get(id as usize)
            .cloned()
            .unwrap_or(JsValue::UNDEFINED)
    }

    fn call(&self, name: &str, line: &[u16], state: u64) -> Result<JsValue, String> {
        let method = self
            .method(name)
            .ok_or_else(|| format!("{name} is not a function"))?;
        method
            .call2(
                &self.provider,
                &to_js_string(line).into(),
                &self.state(state),
            )
            .map_err(error_text)
    }

    fn end_state(&self, result: &JsValue) -> Result<u64, String> {
        let state = Reflect::get(result, &"endState".into()).unwrap_or(JsValue::UNDEFINED);
        self.intern(state)
    }
}

impl CustomTokenizer for JsTokensProvider {
    fn is_encoded(&self) -> bool {
        self.encoded
    }

    fn has_classic(&self) -> bool {
        self.method("tokenize").is_some()
    }

    fn initial_state(&self) -> Result<u64, String> {
        let method = self
            .method("getInitialState")
            .ok_or_else(|| "getInitialState is not a function".to_string())?;
        let state = method.call0(&self.provider).map_err(error_text)?;
        self.intern(state)
    }

    fn tokenize_classic(
        &self,
        line: &[u16],
        state: u64,
    ) -> Result<(Vec<(usize, String)>, u64), String> {
        let result = self.call("tokenize", line, state)?;
        let tokens = Reflect::get(&result, &"tokens".into()).unwrap_or(JsValue::UNDEFINED);
        let mut out = Vec::new();
        if tokens.is_array() {
            for token in Array::from(&tokens).iter() {
                let start = Reflect::get(&token, &"startIndex".into())
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let scopes = Reflect::get(&token, &"scopes".into())
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default();
                out.push((start.max(0.0) as usize, scopes));
            }
        }
        Ok((out, self.end_state(&result)?))
    }

    fn tokenize_encoded(&self, line: &[u16], state: u64) -> Result<(Vec<u32>, u64), String> {
        let result = self.call("tokenizeEncoded", line, state)?;
        let tokens = Reflect::get(&result, &"tokens".into()).unwrap_or(JsValue::UNDEFINED);
        let mut out = Vec::new();
        for value in Array::from(&tokens).iter() {
            // `>>> 0`, as a `Uint32Array` entry already is.
            let number = value.as_f64().unwrap_or(0.0).trunc();
            out.push(((number % 4294967296.0 + 4294967296.0) % 4294967296.0) as u32);
        }
        Ok((out, self.end_state(&result)?))
    }
}

/// `languages.register`: the extension point, as given.
#[wasm_bindgen(js_name = registerLanguage)]
pub fn register_language(point: JsValue) {
    let point = js_value_to_json(&point);
    MONARCH.with(|reg| reg.register_language(point));
}

/// `languages.getLanguages`.
#[wasm_bindgen(js_name = getLanguages)]
pub fn get_languages() -> JsValue {
    MONARCH.with(|reg| json_to_js(&Value::Array(reg.languages())))
}

/// The language configuration's `wordPattern` as
/// `[source, flags]`, or null (the shell applies Monaco's
/// `ensureValidWordDefinition` and default).
#[wasm_bindgen(js_name = wordPattern)]
pub fn word_pattern(language_id: &str) -> JsValue {
    MONARCH.with(|reg| match reg.word_pattern(language_id) {
        Some((source, flags)) => {
            let array = Array::new();
            array.push(&JsValue::from_str(&source));
            array.push(&JsValue::from_str(&flags));
            array.into()
        }
        None => JsValue::NULL,
    })
}

/// `languages.getEncodedLanguageId`.
#[wasm_bindgen(js_name = getEncodedLanguageId)]
pub fn get_encoded_language_id(language_id: &str) -> u32 {
    MONARCH.with(|reg| reg.encode_language_id(language_id))
}

struct Candidate {
    scheme: String,
    fs_path: String,
    language: String,
    synchronized: bool,
}

fn candidate(value: &JsValue) -> Candidate {
    let value = js_value_to_json(value);
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Candidate {
        scheme: text("scheme"),
        fs_path: text("fsPath"),
        language: text("language"),
        synchronized: value
            .get("synchronized")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

/// `languages.score` over a candidate `{scheme, fsPath, language, synchronized}`.
#[wasm_bindgen(js_name = languageScore)]
pub fn language_score(selector: JsValue, candidate_value: JsValue) -> i32 {
    let candidate = candidate(&candidate_value);
    rustaco_core::language_selector::selector_score(
        &js_value_to_json(&selector),
        &candidate.scheme,
        &candidate.fs_path,
        &candidate.language,
        candidate.synchronized,
        true,
    ) as i32
}

/// The provider registry order and scores for entries
/// `{selector, time, isBuiltin?}` and a candidate: Monaco's
/// `LanguageFeatureRegistry._orderedForModel`.
#[wasm_bindgen(js_name = selectorOrderEntries)]
pub fn selector_order_entries(entries: JsValue, candidate_value: JsValue) -> JsValue {
    let entries = match js_value_to_json(&entries) {
        Value::Array(entries) => entries,
        _ => Vec::new(),
    };
    let candidate = candidate(&candidate_value);
    let (order, scores) = rustaco_core::language_selector::order_entries(
        &entries,
        &candidate.scheme,
        &candidate.fs_path,
        &candidate.language,
        candidate.synchronized,
        true,
    );
    json_to_js(&serde_json::json!({ "order": order, "scores": scores }))
}

/// The language events the core queued: `[{kind, languageId}]` with
/// kind `basic`, `rich` or `factory`.
#[wasm_bindgen(js_name = takeLanguageEvents)]
pub fn take_language_events() -> JsValue {
    MONARCH.with(|reg| {
        let events: Vec<Value> = reg
            .take_language_events()
            .into_iter()
            .map(|event| {
                let (kind, language_id) = match event {
                    LanguageEvent::Basic(id) => ("basic", id),
                    LanguageEvent::Rich(id) => ("rich", id),
                    LanguageEvent::Factory(id) => ("factory", id),
                };
                serde_json::json!({ "kind": kind, "languageId": language_id })
            })
            .collect();
        json_to_js(&Value::Array(events))
    })
}

/// `requestBasicLanguageFeatures`.
#[wasm_bindgen(js_name = requestBasicLanguage)]
pub fn request_basic_language(language_id: &str) {
    MONARCH.with(|reg| reg.request_basic_language(language_id));
}

/// `requestRichLanguageFeatures`.
#[wasm_bindgen(js_name = requestRichLanguage)]
pub fn request_rich_language(language_id: &str) {
    MONARCH.with(|reg| reg.request_rich_language(language_id));
}

/// `TokenizationRegistry.getOrCreate`, without waiting: queues the
/// factory resolution when there is no tokenizer yet.
#[wasm_bindgen(js_name = queueTokensProviderFactory)]
pub fn queue_tokens_provider_factory(language_id: &str) {
    MONARCH.with(|reg| reg.queue_factory(language_id));
}

/// `languages.setLanguageConfiguration`: answers the registration id.
#[wasm_bindgen(js_name = setLanguageConfiguration)]
pub fn set_language_configuration(language_id: &str, configuration: JsValue) -> f64 {
    let configuration = js_value_to_json(&configuration);
    MONARCH.with(|reg| reg.set_language_configuration(language_id, configuration) as f64)
}

/// Disposing a `setLanguageConfiguration` registration.
#[wasm_bindgen(js_name = removeLanguageConfiguration)]
pub fn remove_language_configuration(language_id: &str, entry_id: f64) {
    MONARCH.with(|reg| reg.remove_language_configuration(language_id, entry_id as u64));
}

/// `languages.setTokensProvider`: answers the install id. `encoded`
/// is whether the provider has `tokenizeEncoded`.
#[wasm_bindgen(js_name = setTokensProvider)]
pub fn set_tokens_provider(language_id: &str, provider: JsValue, encoded: bool) -> f64 {
    MONARCH.with(|reg| {
        reg.set_tokenizer(language_id, Rc::new(JsTokensProvider::new(provider, encoded)))
            as f64
    })
}

/// `languages.setMonarchTokensProvider`: answers the install id, and
/// throws the Monarch definition error as Monaco's compile does.
#[wasm_bindgen(js_name = setMonarchTokensProvider)]
pub fn set_monarch_tokens_provider(
    language_id: &str,
    definition: JsValue,
) -> Result<f64, JsValue> {
    let definition = js_value_to_json(&definition);
    MONARCH
        .with(|reg| reg.set_monarch_tokenizer(language_id, &definition))
        .map(|id| id as f64)
        .map_err(|e| JsValue::from(js_sys::Error::new(&e.to_string())))
}

/// Disposing a tokens provider registration.
#[wasm_bindgen(js_name = removeTokensProvider)]
pub fn remove_tokens_provider(language_id: &str, support_id: f64) -> bool {
    MONARCH.with(|reg| reg.remove_tokenizer(language_id, support_id as u64))
}

/// `languages.registerTokensProviderFactory`: answers the factory id.
#[wasm_bindgen(js_name = registerTokensProviderFactory)]
pub fn register_tokens_provider_factory(language_id: &str) -> f64 {
    MONARCH.with(|reg| reg.register_tokenizer_factory(language_id) as f64)
}

/// Disposing a tokens provider factory registration.
#[wasm_bindgen(js_name = removeTokensProviderFactory)]
pub fn remove_tokens_provider_factory(language_id: &str, factory_id: f64) {
    MONARCH.with(|reg| reg.remove_tokenizer_factory(language_id, factory_id as u64));
}

/// The factory to resolve for a language, when it still needs it:
/// its id, or 0. Marks it resolving, so `create` is called once.
#[wasm_bindgen(js_name = tokensProviderFactoryToResolve)]
pub fn tokens_provider_factory_to_resolve(language_id: &str) -> f64 {
    MONARCH.with(|reg| reg.factory_to_resolve(language_id).unwrap_or(0) as f64)
}

/// A factory resolved with a tokens provider, or with nothing
/// (`provider` undefined).
#[wasm_bindgen(js_name = resolveTokensProviderFactory)]
pub fn resolve_tokens_provider_factory(
    language_id: &str,
    factory_id: f64,
    provider: JsValue,
    encoded: bool,
) -> bool {
    let support = if provider.is_undefined() || provider.is_null() {
        None
    } else {
        Some(Rc::new(JsTokensProvider::new(provider, encoded)) as Rc<dyn CustomTokenizer>)
    };
    MONARCH.with(|reg| reg.resolve_factory_custom(language_id, factory_id as u64, support))
}

/// A factory resolved with a Monarch definition, or with nothing
/// (`definition` undefined).
#[wasm_bindgen(js_name = resolveMonarchTokensProviderFactory)]
pub fn resolve_monarch_tokens_provider_factory(
    language_id: &str,
    factory_id: f64,
    definition: JsValue,
) -> Result<bool, JsValue> {
    let definition = if definition.is_undefined() || definition.is_null() {
        None
    } else {
        Some(js_value_to_json(&definition))
    };
    MONARCH
        .with(|reg| {
            reg.resolve_factory_monarch(language_id, factory_id as u64, definition.as_ref())
        })
        .map_err(|e| JsValue::from(js_sys::Error::new(&e.to_string())))
}
