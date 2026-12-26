// The bundled language-service defaults (`languages.css`, `html`,
// `json`, `typescript` in the standalone bundle): the defaults
// objects Monaco's `languages/features/*/register.js` create before
// any worker loads, with their options, mode configuration and
// change events. The workers behind them are the pinned Monaco
// language workers (milestone 8, web/workers.js); `getWorker` and
// friends answer them with models synced, as Monaco's worker
// managers do. Mode setup on language encounter (diagnostics and
// provider registration from the worker) is recorded in
// docs/PORT_PLAN.md.

import { Emitter } from './events.js';
import { onLanguage } from './languages.js';

// -- CSS (`languages/features/css/register.js`) ------------------------------

class CssDefaults {
  constructor(languageId, options, modeConfiguration) {
    this._onDidChange = new Emitter();
    this._languageId = languageId;
    this.setOptions(options);
    this.setModeConfiguration(modeConfiguration);
  }

  get onDidChange() { return this._onDidChange.event; }
  get languageId() { return this._languageId; }
  get modeConfiguration() { return this._modeConfiguration; }
  get diagnosticsOptions() { return this.options; }
  get options() { return this._options; }

  setOptions(options) {
    this._options = options || Object.create(null);
    this._onDidChange.fire(this);
  }

  setDiagnosticsOptions(options) {
    this.setOptions(options);
  }

  setModeConfiguration(modeConfiguration) {
    this._modeConfiguration = modeConfiguration || Object.create(null);
    this._onDidChange.fire(this);
  }
}

const cssOptionsDefault = {
  validate: true,
  lint: {
    compatibleVendorPrefixes: 'ignore',
    vendorPrefix: 'warning',
    duplicateProperties: 'warning',
    emptyRules: 'warning',
    importStatement: 'ignore',
    boxModel: 'ignore',
    universalSelector: 'ignore',
    zeroUnits: 'ignore',
    fontFaceProperties: 'warning',
    hexColorLength: 'error',
    argumentsInColorFunction: 'error',
    unknownProperties: 'warning',
    ieHack: 'ignore',
    unknownVendorSpecificProperties: 'ignore',
    propertyIgnoredDueToDisplay: 'warning',
    important: 'ignore',
    float: 'ignore',
    idSelector: 'ignore',
  },
  data: { useDefaultDataProvider: true },
  format: {
    newlineBetweenSelectors: true,
    newlineBetweenRules: true,
    spaceAroundSelectorSeparator: false,
    braceStyle: 'collapse',
    maxPreserveNewLines: undefined,
    preserveNewLines: true,
  },
};

const cssModeConfigurationDefault = {
  completionItems: true,
  hovers: true,
  documentSymbols: true,
  definitions: true,
  references: true,
  documentHighlights: true,
  rename: true,
  colors: true,
  foldingRanges: true,
  diagnostics: true,
  selectionRanges: true,
  documentFormattingEdits: true,
  documentRangeFormattingEdits: true,
};

export const css = {
  cssDefaults: new CssDefaults('css', cssOptionsDefault, cssModeConfigurationDefault),
  lessDefaults: new CssDefaults('less', cssOptionsDefault, cssModeConfigurationDefault),
  scssDefaults: new CssDefaults('scss', cssOptionsDefault, cssModeConfigurationDefault),
};

// -- HTML (`languages/features/html/register.js`) ----------------------------

class HtmlDefaults {
  constructor(languageId, options, modeConfiguration) {
    this._onDidChange = new Emitter();
    this._languageId = languageId;
    this.setOptions(options);
    this.setModeConfiguration(modeConfiguration);
  }

  get onDidChange() { return this._onDidChange.event; }
  get languageId() { return this._languageId; }
  get options() { return this._options; }
  get modeConfiguration() { return this._modeConfiguration; }

  setOptions(options) {
    this._options = options || Object.create(null);
    this._onDidChange.fire(this);
  }

  setModeConfiguration(modeConfiguration) {
    this._modeConfiguration = modeConfiguration || Object.create(null);
    this._onDidChange.fire(this);
  }
}

const htmlOptionsDefault = {
  format: {
    tabSize: 4,
    insertSpaces: false,
    wrapLineLength: 120,
    unformatted: 'default": "a, abbr, acronym, b, bdo, big, br, button, cite, code, dfn, em, i, img, input, kbd, label, map, object, q, samp, select, small, span, strong, sub, sup, textarea, tt, var',
    contentUnformatted: 'pre',
    indentInnerHtml: false,
    preserveNewLines: true,
    maxPreserveNewLines: undefined,
    indentHandlebars: false,
    endWithNewline: false,
    extraLiners: 'head, body, /html',
    wrapAttributes: 'auto',
  },
  suggest: {},
  data: { useDefaultDataProvider: true },
};

function htmlConfigurationDefault(languageId) {
  return {
    completionItems: true,
    hovers: true,
    documentSymbols: true,
    links: true,
    documentHighlights: true,
    rename: true,
    colors: true,
    foldingRanges: true,
    selectionRanges: true,
    diagnostics: languageId === 'html',
    documentFormattingEdits: languageId === 'html',
    documentRangeFormattingEdits: languageId === 'html',
  };
}

let htmlServiceHook = null;
/** Called for each HTML language service, existing and future. */
export function setHtmlServiceHook(hook) {
  htmlServiceHook = hook;
}

function registerHTMLLanguageService(
  languageId,
  options = htmlOptionsDefault,
  modeConfiguration = htmlConfigurationDefault(languageId),
) {
  const defaults = new HtmlDefaults(languageId, options, modeConfiguration);
  const service = {
    defaults,
    _setup: null, // set by web/language-providers.js
    _mode: null,
    dispose() {
      onLanguageListener.dispose();
      service._mode?.dispose();
      service._mode = null;
    },
  };
  // Monaco sets the mode (and its worker) up on first encounter.
  const onLanguageListener = onLanguage(languageId, () => {
    service._mode = service._setup?.();
  });
  htmlServiceHook?.(service);
  return service;
}

const htmlLanguageService = registerHTMLLanguageService('html');
const handlebarLanguageService = registerHTMLLanguageService('handlebars');
const razorLanguageService = registerHTMLLanguageService('razor');

export const html = {
  htmlDefaults: htmlLanguageService.defaults,
  handlebarDefaults: handlebarLanguageService.defaults,
  razorDefaults: razorLanguageService.defaults,
  htmlLanguageService,
  handlebarLanguageService,
  razorLanguageService,
  registerHTMLLanguageService,
};

// -- JSON (`languages/features/json/register.js`) ----------------------------

class JsonDefaults {
  constructor(languageId, diagnosticsOptions, modeConfiguration) {
    this._onDidChange = new Emitter();
    this._languageId = languageId;
    this.setDiagnosticsOptions(diagnosticsOptions);
    this.setModeConfiguration(modeConfiguration);
  }

  get onDidChange() { return this._onDidChange.event; }
  get languageId() { return this._languageId; }
  get modeConfiguration() { return this._modeConfiguration; }
  get diagnosticsOptions() { return this._diagnosticsOptions; }

  setDiagnosticsOptions(options) {
    this._diagnosticsOptions = options || Object.create(null);
    this._onDidChange.fire(this);
  }

  setModeConfiguration(modeConfiguration) {
    this._modeConfiguration = modeConfiguration || Object.create(null);
    this._onDidChange.fire(this);
  }
}

export const json = {
  jsonDefaults: new JsonDefaults('json', {
    validate: true,
    allowComments: true,
    schemas: [],
    enableSchemaRequest: false,
    schemaRequest: 'warning',
    schemaValidation: 'warning',
    comments: 'error',
    trailingCommas: 'error',
  }, {
    documentFormattingEdits: true,
    documentRangeFormattingEdits: true,
    completionItems: true,
    hovers: true,
    documentSymbols: true,
    tokens: true,
    colors: true,
    foldingRanges: true,
    diagnostics: true,
    selectionRanges: true,
  }),
  getWorker: null, // wired below, once jsonDefaults exists
};

// -- TypeScript (`languages/features/typescript/register.js`) ----------------

function enumObject(entries) {
  const out = {};
  for (const [name, value] of entries) {
    out[out[name] = value] = name;
  }
  return out;
}

class TypeScriptDefaults {
  constructor(
    compilerOptions, diagnosticsOptions, workerOptions,
    inlayHintsOptions, modeConfiguration,
  ) {
    this._onDidChange = new Emitter();
    this._onDidExtraLibsChange = new Emitter();
    this._extraLibs = Object.create(null);
    this._removedExtraLibs = Object.create(null);
    this._eagerModelSync = false;
    this.setCompilerOptions(compilerOptions);
    this.setDiagnosticsOptions(diagnosticsOptions);
    this.setWorkerOptions(workerOptions);
    this.setInlayHintsOptions(inlayHintsOptions);
    this.setModeConfiguration(modeConfiguration);
    this._onDidExtraLibsChangeTimeout = -1;
  }

  get onDidChange() { return this._onDidChange.event; }
  get onDidExtraLibsChange() { return this._onDidExtraLibsChange.event; }
  get modeConfiguration() { return this._modeConfiguration; }
  get workerOptions() { return this._workerOptions; }
  get inlayHintsOptions() { return this._inlayHintsOptions; }

  getExtraLibs() {
    return this._extraLibs;
  }

  addExtraLib(content, _filePath) {
    const filePath = typeof _filePath === 'undefined'
      ? `ts:extralib-${Math.random().toString(36).substring(2, 15)}`
      : _filePath;
    if (this._extraLibs[filePath]
      && this._extraLibs[filePath].content === content) {
      return { dispose: () => {} };
    }
    let myVersion = 1;
    if (this._removedExtraLibs[filePath]) {
      myVersion = this._removedExtraLibs[filePath] + 1;
    }
    if (this._extraLibs[filePath]) {
      myVersion = this._extraLibs[filePath].version + 1;
    }
    this._extraLibs[filePath] = { content, version: myVersion };
    this._fireOnDidExtraLibsChangeSoon();
    return {
      dispose: () => {
        const extraLib = this._extraLibs[filePath];
        if (!extraLib || extraLib.version !== myVersion) return;
        delete this._extraLibs[filePath];
        this._removedExtraLibs[filePath] = myVersion;
        this._fireOnDidExtraLibsChangeSoon();
      },
    };
  }

  setExtraLibs(libs) {
    for (const filePath in this._extraLibs) {
      this._removedExtraLibs[filePath] = this._extraLibs[filePath].version;
    }
    this._extraLibs = Object.create(null);
    if (libs && libs.length > 0) {
      for (const lib of libs) {
        const filePath = lib.filePath
          || `ts:extralib-${Math.random().toString(36).substring(2, 15)}`;
        let myVersion = 1;
        if (this._removedExtraLibs[filePath]) {
          myVersion = this._removedExtraLibs[filePath] + 1;
        }
        this._extraLibs[filePath] = { content: lib.content, version: myVersion };
      }
    }
    this._fireOnDidExtraLibsChangeSoon();
  }

  _fireOnDidExtraLibsChangeSoon() {
    if (this._onDidExtraLibsChangeTimeout !== -1) return;
    this._onDidExtraLibsChangeTimeout = window.setTimeout(() => {
      this._onDidExtraLibsChangeTimeout = -1;
      this._onDidExtraLibsChange.fire(undefined);
    }, 0);
  }

  getCompilerOptions() {
    return this._compilerOptions;
  }

  setCompilerOptions(options) {
    this._compilerOptions = options || Object.create(null);
    this._onDidChange.fire(undefined);
  }

  getDiagnosticsOptions() {
    return this._diagnosticsOptions;
  }

  setDiagnosticsOptions(options) {
    this._diagnosticsOptions = options || Object.create(null);
    this._onDidChange.fire(undefined);
  }

  setWorkerOptions(options) {
    this._workerOptions = options || Object.create(null);
    this._onDidChange.fire(undefined);
  }

  setInlayHintsOptions(options) {
    this._inlayHintsOptions = options || Object.create(null);
    this._onDidChange.fire(undefined);
  }

  setMaximumWorkerIdleTime() {}

  setEagerModelSync(value) {
    this._eagerModelSync = value;
  }

  getEagerModelSync() {
    return this._eagerModelSync;
  }

  setModeConfiguration(modeConfiguration) {
    this._modeConfiguration = modeConfiguration || Object.create(null);
    this._onDidChange.fire(undefined);
  }
}

const tsModeConfigurationDefault = {
  completionItems: true,
  hovers: true,
  documentSymbols: true,
  definitions: true,
  references: true,
  documentHighlights: true,
  rename: true,
  diagnostics: true,
  documentRangeFormattingEdits: true,
  signatureHelp: true,
  onTypeFormattingEdits: true,
  codeActions: true,
  inlayHints: true,
};

export const typescript = {
  typescriptDefaults: new TypeScriptDefaults(
    { allowNonTsExtensions: true, target: 99 },
    { noSemanticValidation: false, noSyntaxValidation: false, onlyVisible: false },
    {},
    {},
    tsModeConfigurationDefault,
  ),
  javascriptDefaults: new TypeScriptDefaults(
    { allowNonTsExtensions: true, allowJs: true, target: 99 },
    { noSemanticValidation: true, noSyntaxValidation: false, onlyVisible: false },
    {},
    {},
    tsModeConfigurationDefault,
  ),
  getTypeScriptWorker: null, // wired below
  getJavaScriptWorker: null,
  typescriptVersion: '5.9.3',
  ModuleKind: enumObject([
    ['None', 0], ['CommonJS', 1], ['AMD', 2], ['UMD', 3], ['System', 4],
    ['ES2015', 5], ['ESNext', 99],
  ]),
  JsxEmit: enumObject([
    ['None', 0], ['Preserve', 1], ['React', 2], ['ReactNative', 3],
    ['ReactJSX', 4], ['ReactJSXDev', 5],
  ]),
  NewLineKind: enumObject([
    ['CarriageReturnLineFeed', 0], ['LineFeed', 1],
  ]),
  ScriptTarget: enumObject([
    ['ES3', 0], ['ES5', 1], ['ES2015', 2], ['ES2016', 3], ['ES2017', 4],
    ['ES2018', 5], ['ES2019', 6], ['ES2020', 7], ['ESNext', 99],
    ['JSON', 100], ['Latest', 99],
  ]),
  ModuleResolutionKind: enumObject([
    ['Classic', 1], ['NodeJs', 2],
  ]),
};
