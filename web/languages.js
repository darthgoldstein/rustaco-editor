// Monaco's language registration and configuration API (`languages.*`
// in `standaloneLanguages.js` of monaco-editor 0.58.0), over the core
// registry. The core holds the languages, configurations and
// tokenizers and queues what the host must hear: a language
// encountered (`onLanguageEncountered`), a model in a language
// (`onLanguage`), and a tokens provider factory to resolve. This
// module drains that queue, owns the factory objects and callbacks,
// and resets the models a change affects.
//
// It also holds `LanguageFeatureRegistry`, the provider registry
// every language feature uses: providers are ordered by selector
// score (the core's `language_selector`), built-in selectors are
// deprioritized, later registrations win ties, and an exclusive
// selector that matches zeroes the rest.

import { drainLanguageEvents, modelService, setLanguageEventDrainer } from './model.js';
import {
  getEncodedLanguageId as coreGetEncodedLanguageId,
  getLanguages as coreGetLanguages,
  isRegisteredLanguage,
  languageScore,
  queueTokensProviderFactory,
  registerLanguage,
  registerTokensProviderFactory as coreRegisterTokensProviderFactory,
  removeLanguageConfiguration,
  removeTokensProvider,
  removeTokensProviderFactory,
  resolveMonarchTokensProviderFactory,
  resolveTokensProviderFactory,
  selectorOrderEntries,
  wordPattern as coreWordPattern,
  setLanguageConfiguration as coreSetLanguageConfiguration,
  setMonarchTokensProvider as coreSetMonarchTokensProvider,
  setTokensProvider as coreSetTokensProvider,
  takeLanguageEvents,
  tokensProviderFactoryToResolve,
} from './pkg/rustaco_wasm.js';
import { setColorMap as themeSetColorMap } from './theme.js';

const basicListeners = new Map();
const richListeners = new Map();
const factories = new Map();
let draining = false;

function listen(map, languageId, callback) {
  let listeners = map.get(languageId);
  if (!listeners) {
    listeners = new Set();
    map.set(languageId, listeners);
  }
  const entry = { callback };
  listeners.add(entry);
  return { dispose: () => listeners.delete(entry) };
}

function fire(map, languageId) {
  const listeners = map.get(languageId);
  if (!listeners) return;
  map.delete(languageId);
  for (const entry of [...listeners]) entry.callback();
}

function resetModels(languageId) {
  for (const model of modelService.getModels()) model.tokenizerChanged(languageId);
}

const isThenable = (value) => Boolean(value) && typeof value.then === 'function';
const isTokensProvider = (value) => typeof value?.getInitialState === 'function';
const isEncodedTokensProvider = (value) => 'tokenizeEncoded' in Object(value);

/** A factory resolved: install what it made, or nothing. */
function installFactoryResult(languageId, factoryId, result) {
  let installed = false;
  if (!result) {
    installed = resolveTokensProviderFactory(languageId, factoryId, undefined, false);
  } else if (isTokensProvider(result)) {
    installed = resolveTokensProviderFactory(
      languageId, factoryId, result, isEncodedTokensProvider(result),
    );
  } else {
    installed = resolveMonarchTokensProviderFactory(languageId, factoryId, result);
  }
  if (installed) resetModels(languageId);
}

/**
 * `TokenizationRegistry.getOrCreate` for a language whose factory has
 * not resolved: `create` is called now, as Monaco calls it, and what
 * it answers is installed when the promise settles. Answers a promise
 * for that, for `editor.colorize`, which waits.
 */
function resolveFactory(languageId) {
  const factoryId = tokensProviderFactoryToResolve(languageId);
  if (!factoryId) return Promise.resolve();
  const factory = factories.get(languageId);
  if (!factory || factory.id !== factoryId) return Promise.resolve();
  let result;
  try {
    result = factory.create();
  } catch (error) {
    return Promise.reject(error);
  }
  return Promise.resolve(result).then((value) => {
    installFactoryResult(languageId, factoryId, value);
    drainLanguageEvents();
  });
}

/** Drains the core's language events, in order. */
function drain() {
  if (draining) return;
  draining = true;
  try {
    for (;;) {
      const events = takeLanguageEvents();
      if (!events.length) break;
      for (const event of events) {
        if (event.kind === 'basic') fire(basicListeners, event.languageId);
        else if (event.kind === 'rich') fire(richListeners, event.languageId);
        else if (event.kind === 'factory') {
          // Monaco does not wait for the factory here; a rejection is
          // an unhandled rejection there too.
          resolveFactory(event.languageId);
        }
      }
    }
  } finally {
    draining = false;
  }
}
setLanguageEventDrainer(drain);

/**
 * Asks for a language's tokenizer factory to resolve, without
 * waiting: what `editor.tokenize` does. The events it queues are
 * drained now, so `create` runs before tokenizing, as Monaco's does.
 */
export function queueFactory(languageId) {
  queueTokensProviderFactory(languageId);
  drain();
}

/** The same, waiting for the factory: what `editor.colorize` does. */
export async function awaitFactory(languageId) {
  queueTokensProviderFactory(languageId);
  const events = takeLanguageEvents();
  const waits = [];
  for (const event of events) {
    if (event.kind === 'factory') waits.push(resolveFactory(event.languageId));
    else if (event.kind === 'basic') fire(basicListeners, event.languageId);
    else if (event.kind === 'rich') fire(richListeners, event.languageId);
  }
  await Promise.all(waits);
  drain();
}

/** Monaco's `languages.register`. */
export function register(language) {
  registerLanguage(language);
  // A model's language selection re-evaluates against the new
  // registry, as Monaco's does.
  for (const model of modelService.getModels()) model.reevaluateLanguageSelection();
  drain();
}

/** Monaco's `languages.getLanguages`. */
export function getLanguages() {
  return coreGetLanguages();
}

/** Monaco's `languages.getEncodedLanguageId`. */
export function getEncodedLanguageId(languageId) {
  return coreGetEncodedLanguageId(String(languageId));
}

/** Monaco's `languages.score`. */
export function score(selector, candidateUri, candidateLanguage) {
  return languageScore(selector ?? null, {
    scheme: candidateUri.scheme,
    fsPath: candidateUri.fsPath,
    language: candidateLanguage ?? '',
    synchronized: true,
  });
}

/** Monaco's `languages.onLanguage`: the first model in the language. */
export function onLanguage(languageId, callback) {
  return listen(richListeners, languageId, callback);
}

/** Monaco's `languages.onLanguageEncountered`: the first encounter, embedded or as a model. */
export function onLanguageEncountered(languageId, callback) {
  return listen(basicListeners, languageId, callback);
}

/** Monaco's `languages.setLanguageConfiguration`. */
export function setLanguageConfiguration(languageId, configuration) {
  if (!isRegisteredLanguage(languageId)) {
    throw new Error(`Cannot set configuration for unknown language ${languageId}`);
  }
  const entryId = coreSetLanguageConfiguration(languageId, configuration);
  for (const model of modelService.getModels()) model.languageConfigurationChanged(languageId);
  drain();
  let disposed = false;
  return {
    dispose() {
      if (disposed) return;
      disposed = true;
      removeLanguageConfiguration(languageId, entryId);
      for (const model of modelService.getModels()) model.languageConfigurationChanged(languageId);
      drain();
    },
  };
}

/** Monaco's `languages.setColorMap`. */
export function setColorMap(colorMap) {
  themeSetColorMap(colorMap || null);
}

/** Monaco's `languages.registerTokensProviderFactory`. */
export function registerTokensProviderFactory(languageId, factory) {
  const factoryId = coreRegisterTokensProviderFactory(languageId);
  // Replacing a factory disposes the old one, which removes the
  // tokenizer it installed.
  factories.set(languageId, { id: factoryId, create: () => factory.create() });
  resetModels(languageId);
  let disposed = false;
  return {
    dispose() {
      if (disposed) return;
      disposed = true;
      if (factories.get(languageId)?.id === factoryId) factories.delete(languageId);
      removeTokensProviderFactory(languageId, factoryId);
      resetModels(languageId);
    },
  };
}

function tokensProviderDisposable(languageId, supportId) {
  resetModels(languageId);
  let disposed = false;
  return {
    dispose() {
      if (disposed) return;
      disposed = true;
      if (removeTokensProvider(languageId, supportId)) resetModels(languageId);
    },
  };
}

/** Monaco's `languages.setTokensProvider`. */
export function setTokensProvider(languageId, provider) {
  if (!isRegisteredLanguage(languageId)) {
    throw new Error(`Cannot set tokens provider for unknown language ${languageId}`);
  }
  if (isThenable(provider)) {
    return registerTokensProviderFactory(languageId, { create: () => provider });
  }
  const supportId = coreSetTokensProvider(languageId, provider, isEncodedTokensProvider(provider));
  return tokensProviderDisposable(languageId, supportId);
}

/** Monaco's `languages.setMonarchTokensProvider`. */
export function setMonarchTokensProvider(languageId, languageDef) {
  if (isThenable(languageDef)) {
    return registerTokensProviderFactory(languageId, { create: () => languageDef });
  }
  const supportId = coreSetMonarchTokensProvider(languageId, languageDef);
  return tokensProviderDisposable(languageId, supportId);
}

// -- The provider registry ----------------------------------------------------

let registrationTime = 0;

const candidateOf = (model) => ({
  scheme: model.uri.scheme,
  fsPath: model.uri.fsPath,
  language: model.getLanguageId(),
  // `shouldSynchronizeModel`.
  synchronized: !model.isDisposed()
    && model.getValueLength() <= 50 * 1024 * 1024 && !model.isForSimpleWidget,
});

/** Whether a selector matches a model (score above 0). */
export function selectorMatches(selector, model) {
  return languageScore(selector ?? null, candidateOf(model)) > 0;
}

/**
 * Monaco's `LanguageFeatureRegistry`: entries are kept in registry
 * order, which each ordering for a model re-sorts in place by score,
 * built-in deprioritization and later registration first.
 */
export class LanguageFeatureRegistry {
  #entries = [];
  #listeners = new Set();

  constructor(onDidChange) {
    if (onDidChange) this.#listeners.add(onDidChange);
  }

  get onDidChange() {
    return (listener) => {
      this.#listeners.add(listener);
      return { dispose: () => this.#listeners.delete(listener) };
    };
  }

  #changed() {
    for (const listener of [...this.#listeners]) listener();
  }

  /** Registers a provider; `extra` rides along on the entry (metadata and the like). */
  register(selector, provider, extra = undefined) {
    const entry = { ...extra, selector, provider, time: ++registrationTime };
    this.#entries.push(entry);
    this.#changed();
    let disposed = false;
    return {
      entry,
      dispose: () => {
        if (disposed) return;
        disposed = true;
        const index = this.#entries.indexOf(entry);
        if (index >= 0) this.#entries.splice(index, 1);
        this.#changed();
      },
    };
  }

  /** Every entry, in registry order. */
  entries() {
    return [...this.#entries];
  }

  /** Every provider, in registry order (`allNoModel` is the same list). */
  allNoModel() {
    return this.#entries.map((entry) => entry.provider);
  }

  /**
   * The entries for a model with their scores, in registry order
   * after Monaco's in-place sort. Entries that do not match keep a
   * score of 0.
   */
  orderedEntries(model) {
    if (!this.#entries.length) return [];
    const { order, scores } = selectorOrderEntries(
      this.#entries.map((entry) => ({ selector: entry.selector ?? null, time: entry.time })),
      candidateOf(model),
    );
    this.#entries = order.map((index) => this.#entries[index]);
    return order.map((index, position) => ({
      entry: this.#entries[position],
      score: scores[index],
    }));
  }

  /** The providers that match a model, best first (`ordered`). */
  ordered(model) {
    return this.orderedEntries(model)
      .filter(({ score: value }) => value > 0)
      .map(({ entry }) => entry.provider);
  }

  /** The providers that match a model (`all`), in registry order after sorting for the model. */
  all(model) {
    if (!model) return [];
    return this.ordered(model);
  }

  /** The matching entries grouped by equal score, best group first. */
  orderedEntryGroups(model) {
    const groups = [];
    for (const { entry, score: value } of this.orderedEntries(model)) {
      if (value <= 0) continue;
      const last = groups[groups.length - 1];
      if (last && last.score === value) last.entries.push(entry);
      else groups.push({ score: value, entries: [entry] });
    }
    return groups.map((group) => group.entries);
  }

  /** The matching providers grouped by equal score, best group first (`orderedGroups`). */
  orderedGroups(model) {
    return this.orderedEntryGroups(model)
      .map((group) => group.map((entry) => entry.provider));
  }

  /** Whether any provider matches the model (`has`). */
  has(model) {
    return this.orderedEntries(model).some(({ score: value }) => value > 0);
  }
}

const DEFAULT_WORD_REGEXP = (() => {
  let source = '(-?\\d*\\.\\d\\w*)|([^';
  for (const sep of '`~!@#$%^&*()-=+[{]}\\|;:\'",.<>/?') source += '\\' + sep;
  source += '\\s]+)';
  return new RegExp(source, 'g');
})();

/** Monaco's `getWordDefinition`: the configuration's wordPattern
 * made global (`ensureValidWordDefinition`), or the default. */
export function wordDefinition(languageId) {
  const pattern = coreWordPattern(languageId);
  if (!pattern) return DEFAULT_WORD_REGEXP;
  const [source, flags] = pattern;
  if (flags.includes('g')) return new RegExp(source, flags);
  let valid = 'g';
  if (flags.includes('i')) valid += 'i';
  if (flags.includes('m')) valid += 'm';
  if (flags.includes('u')) valid += 'u';
  return new RegExp(source, valid);
}
