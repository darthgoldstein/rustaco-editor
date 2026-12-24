// Browser shell for Rustaco. Rust owns the document, cursors, history and
// the DOM view (web-sys, crates/rustaco-wasm/src/view.rs); this module
// exposes the Monaco-shaped API and orchestrates models and events.
// The text models are in `model.js`.
//
// The API is shaped after Monaco's standalone editor (`monaco.editor.create`,
// `getValue`, `onDidChangeModelContent`, and so on). It is a subset. See the
// README for the parity matrix.

import { CancellationTokenSource } from './cancellation.js';
import * as enums from './enums.js';
import { DeliveryQueue, Emitter } from './events.js';
import { KeyCode, KeyMod } from './keys.js';
import { flatSelections, FindMatch, modelApi, modelService, TextModelResolvedOptions, whenIdle } from './model.js';
import { CursorEvent, OutgoingEvent, OutgoingEvents } from './outgoing.js';
import init, { RustacoEditor as Core, RustacoView, languageOfMimeType, monarchTokenize, monacoCss } from './pkg/rustaco_wasm.js';
import { heightBeyondLastLine, RevealType, scrollTopToReveal } from './reveal.js';
import { ApplyUpdateResult, ConfigurationChangedEvent, EditorOption, EditorOptions } from './editor-options.js';
import { applyThemeOptions, colorize, colorizeElement, colorizeModelLine, currentThemeInfo, defineTheme, onDidChangeTheme, registerEditorContainer, setTheme } from './theme.js';
import { Position, Range, Selection, Token, URI } from './types.js';

export { Position, Range, Selection, URI as Uri };

let initPromise = null;

/** Loads the WebAssembly module. Await this before calling `create`. */
export function ready(input) {
  initPromise ??= init(input);
  return initPromise;
}

// Monaco command ids for the keys that move the cursor.
const MOVEMENT_BY_KEY = {
  ArrowLeft: 'cursorLeft',
  ArrowRight: 'cursorRight',
  ArrowUp: 'cursorUp',
  ArrowDown: 'cursorDown',
  Home: 'cursorHome',
  End: 'cursorEnd',
};

// Cursor commands, by Monaco command id. Each `cursorXxx` also has a `cursorXxxSelect` form.
const CURSOR_COMMANDS = new Set([
  'cursorLeft', 'cursorRight', 'cursorUp', 'cursorDown', 'cursorHome', 'cursorLineStart', 'cursorEnd',
  'cursorLineEnd', 'cursorTop', 'cursorBottom', 'editor.action.selectAll', 'cancelSelection',
  'removeSecondaryCursors', 'editor.action.insertCursorAbove', 'editor.action.insertCursorBelow',
]);

// Monaco's options that the core applies by the same names.
const CORE_OPTIONS = [
  'autoIndent', 'autoClosingBrackets', 'autoClosingComments', 'autoClosingQuotes', 'autoClosingDelete',
  'autoClosingOvertype', 'autoSurround', 'useTabStops', 'autoIndentOnPaste', 'autoIndentOnPasteWithinString',
  'wordSeparators', 'wordSegmenterLocales', 'multiCursorPaste', 'emptySelectionClipboard', 'stickyTabStops',
  'trimWhitespaceOnDelete', 'selectedTextMatchMode', 'selectionHighlight', 'occurrencesHighlight', 'selectionHighlightMultiline', 'selectionHighlightMaxLength',
];

const IS_WINDOWS = navigator.userAgent.includes('Windows');
const IS_FIREFOX = navigator.userAgent.includes('Firefox');

/** The last copied text and what is known about it, for clipboards that only keep the text. */
let lastCopy = null;
let commandCount = 0;
let viewZoneCount = 0;
const keybindings = new Map();
const globalCommands = new Map();
const globalActions = [];
const linkOpeners = [];
const editorOpeners = [];
const escapeHtml = (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
function keybindingFor(e) {
  // Monaco keybinding encoding: KeyMod bits | KeyCode. Approximate mapping
  // for the common chords; full keybinding service is recorded in PORT_PLAN.
  const code = e.code || '';
  let keyCode = 0;
  if (/^Key[A-Z]$/.test(code)) keyCode = 31 + (code.charCodeAt(3) - 65);
  else if (/^Digit[0-9]$/.test(code)) keyCode = 21 + Number(code[5]);
  else if (code === 'Slash') keyCode = 85;
  else if (code === 'Enter') keyCode = 3;
  else if (code === 'Escape') keyCode = 9;
  else if (code === 'Tab') keyCode = 2;
  if (!keyCode) return null;
  let binding = keyCode;
  if (e.ctrl || e.meta) binding |= 2048;
  if (e.shift) binding |= 1024;
  if (e.alt) binding |= 512;
  return keybindings.get(binding) ?? null;
}

/** What the editor that copied `text` noted about it, or null. */
function clipboardMetadata(data, text) {
  try {
    const metadata = JSON.parse(data.getData('vscode-editor-data'));
    if (metadata.version === 1) return metadata;
  } catch {
    // The text is not from an editor.
  }
  if (lastCopy?.text !== text) lastCopy = null;
  return lastCopy?.metadata ?? null;
}

// Options of the model or the service, whose change is not a change of the editor's configuration.
const NOT_EDITOR_OPTIONS = new Set([
  'value', 'language', 'model', 'theme', 'tabSize', 'indentSize', 'insertSpaces', 'detectIndentation',
  'trimAutoWhitespace', 'largeFileOptimizations', 'autoDetectHighContrast',
]);

/** The settings for models among the options. The line ending of a text without one depends on the system. */
const modelSettings = (options) => ({ ...options, defaultEOL: IS_WINDOWS ? 2 : 1 });

// ---------------------------------------------------------------------------

const { CursorChangeReason, TrackedRangeStickiness } = enums;

let editorCount = 0;
const editors = new Set();
const editorAdded = new Emitter();

// Commands that hand their source on. The others change the text or the cursors under their own id.
const KEEPS_SOURCE = new Set(['editor.action.insertCursorAbove', 'editor.action.insertCursorBelow']);

export class StandaloneEditor {
  #core;
  #root;
  #scroller;
  #input;
  #rustView = null;
  #themeInfo = null;
  #tabSize = 4;
  #commands = new Map();
  #actions = new Map();
  #contributions = new Map();
  #viewZones = new Map();
  #contentWidgets = new Map();
  #overlayWidgets = new Map();
  #glyphMarginWidgets = new Map();
  #options;
  #id = ++editorCount;
  #model = null;
  // Whether the editor made its model itself, which it then disposes.
  #ownsModel = false;
  // What the editor listens to in its model.
  #modelListeners = [];
  #outgoing = new OutgoingEvents();
  #dragAnchor = null;
  // The animation frame that reads the decorations.
  #frame = 0;
  #visibleTimer = 0;
  #viewportStart = null;
  #tokenizedLines = '';
  /** Whether the last thing that the editor did has changed the text or the cursors. */
  #hasActed = false;
  /** Where the view was scrolled to when that was last looked at. */
  #scrollTop = 0;
  /** Where the view was asked to scroll to, which a short text may not reach (`rawScrollTop`). */
  #wantedScrollTop = 0;
  #contentHeight = 0;
  // As in Monaco, one queue delivers the events of all emitters of the editor.
  #queue = new DeliveryQueue();
  #emitters = Object.fromEntries([
    'content', 'language', 'languageConfiguration', 'options', 'decorations', 'willChangeModel', 'model', 'position',
    'selection', 'attemptReadOnlyEdit', 'compositionStart', 'compositionEnd',
    'focus', 'blur', 'mouseDown', 'mouseMove', 'mouseUp', 'contextMenu', 'scroll', 'paste', 'configuration',
  ].map((name) => [name, new Emitter({ deliveryQueue: this.#queue })]));
  #disposeEmitter = new Emitter();
  // The length of the text that the open composition has typed, or null without a composition.
  #composedLength = null;
  #disposed = false;
  #listenerCleanup = [];
  // Virtualization: only lines #first..#last (1-based, inclusive) are in the DOM.
  #first = 0;
  #last = -1;
  #scrollPending = false;
  #decorationsCache = [];
  #decorationsWindow = "";
  #decorationsDirty = true;
  // Goes up each time the decorations cache is read again, for the render key.
  #decorationsVersion = 0;
  // Whether the scheduled frame must read the decorations before it renders.
  #frameReadsDecorations = false;
  #lastRenderKey = "";
  // Goes up each time the theme changes, for the render key.
  #themeVersion = 0;
  // The token spans of a line by line number, with the encoded tokens they were made from: a line whose tokens
  // did not change keeps its spans across renders.
  #spanCache = new Map();
  #resizeObserver = null;
  #highlightTimer = undefined;
  #themeRegistration = null;
  #themeListener = null;
  #highlights = false;
  static OVERSCAN = 5;
  static SCROLL_MARGIN = 2;

  constructor(container, options = {}) {
    if (!initPromise) {
      throw new Error('Rustaco: call `await ready()` before creating an editor');
    }
    this.#options = {
      readOnly: false,
      fontSize: 14,
      lineHeight: 0,
      fontFamily: "Consolas, 'Courier New', monospace",
      lineNumbers: 'on',
      glyphMargin: true,
      minimap: { enabled: true },
      wordWrap: 'off',
      renderWhitespace: 'selection',
      cursorStyle: 'line',
      cursorBlinking: 'blink',
      contextmenu: true,
      copyWithSyntaxHighlighting: true,
      tabSize: 4,
      // As in Monaco's `editor.api.js`. Elsewhere the default is `full`.
      autoIndent: 'advanced',
      ...options,
    };
    modelService.startMarkerDecorations();
    modelService.updateSettings(options);
    this.#core = new Core('', modelSettings({}));
    this.#core.setOwnerId(this.#id);
    this.#core.highlightLater();
    this.#core.setReadOnly(!!this.#options.readOnly);

    this.#buildDom(container);
    this.#themeRegistration = registerEditorContainer(container);
    applyThemeOptions(options);
    this.#applyTheme(currentThemeInfo());
    this.#themeListener = onDidChangeTheme((info) => {
      this.#themeVersion++;
      this.#applyTheme(info);
      this.#tokenizedLines = '';
      this.#render();
      this.#renderSelections();
      this.#visibleLinesChanged();
    });
    this.#applyOptions();
    this.#bindEvents();
    editors.add(this);
    for (const descriptor of globalActions) this.addAction(descriptor);
    editorAdded.fire(this);

    let { model } = options;
    delete this.#options.model;
    if (model === undefined) {
      const language = languageOfMimeType(String(options.language)) || options.language || 'plaintext';
      model = modelService.createModel(options.value || '', language, undefined);
      this.#ownsModel = true;
    }
    this.#attachModel(model);
    if (model) this.#emitters.model.fire({ oldModelUrl: null, newModelUrl: model.uri });

    // Monaco creates its contributions at the first idle time, or before the first interaction.
    whenIdle(() => {
      if (this.#disposed) return;
      this.#core.contributionsReady();
      this.#model?.flushEvents();
    });
    whenIdle(() => {
      if (this.#disposed) return;
      // The controller of Monaco's inline completions passes on a setting that does not exist. As its default is not
      // `undefined`, this counts as a change, and the models get their options again.
      this.updateOptions({ inlineCompletionsAccessibilityVerbose: undefined });
      this.#startHighlighter();
    });
  }

  getId() {
    return `vs.editor.ICodeEditor:${this.#id}`;
  }

  getEditorType() {
    return 'vs.editor.ICodeEditor';
  }

  // -- Model ------------------------------------------------------------------

  getModel() {
    return this.#model;
  }

  hasModel() {
    return this.#model !== null;
  }

  setModel(model = null) {
    if (this.#model === model) return;
    const event = { oldModelUrl: this.#model?.uri || null, newModelUrl: model?.uri || null };
    this.#emitters.willChangeModel.fire(event);
    const hadFocus = this.hasTextFocus();
    const detached = this.#detachModel();
    this.#attachModel(model);
    if (!model) this.#input.blur();
    else if (hadFocus) this.focus();
    this.#emitters.model.fire(event);
    this.#cleanUpModel(detached);
  }

  #attachModel(model) {
    this.#model = model ?? null;
    // Another model's text, tokens and decorations are not the last render's, whatever its versions say.
    this.#lastRenderKey = "";
    this.#spanCache.clear();
    this.#decorationsDirty = true;
    if (!model) {
      this.#render();
      this.#renderSelections();
      return;
    }
    this.#root.dataset.modeId = model.getLanguageId();
    this.#root.dataset.uri = model.uri.toString();
    this.#outgoing = new OutgoingEvents();
    this.#viewportStart = { id: undefined, delta: 0, isValid: false };
    this.#trackViewportStart(1, 0);
    this.#viewportStart.isValid = false;
    this.#core.setSharedModel(model.core, model.uri.toString());
    if (this.hasTextFocus()) this.#core.textFocused();
    model.addView(this.#view);
    model.flushEvents();

    const listen = (event, name, handle) => {
      this.#modelListeners.push(event((e) => {
        handle?.();
        this.#send(name, e);
      }));
    };
    listen(model.onDidChangeLanguageConfiguration, 'languageConfiguration');
    listen(model.onDidChangeLanguage, 'language', () => {
      this.#core.modelLanguageChanged();
      this.#root.dataset.modeId = model.getLanguageId();
    });
    listen(model.onDidChangeOptions, 'options', () => {
      this.#core.modelOptionsChanged();
      this.#applyTabSize();
      this.#renderSelections();
    });
    listen(model.onDidChangeDecorations, 'decorations', () => { this.#decorationsDirty = true; this.#readDecorations(); });
    this.#modelListeners.push(model.onWillDispose(() => this.setModel(null)));

    this.#applyTabSize();
    this.#scroller.scrollTop = 0;
    this.#scroller.scrollLeft = 0;
    this.#scrollTop = 0;
    this.#wantedScrollTop = 0;
    this.#render();
    this.#renderSelections();
  }

  #detachModel() {
    const model = this.#model;
    if (!model) return null;
    for (const listener of this.#modelListeners.splice(0)) listener.dispose();
    this.#model = null;
    this.#core.leaveSharedModel();
    model.core.setVisibleLines(this.#id);
    model.core.setTrackedRange(this.#viewportStart.id, undefined, TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges);
    clearTimeout(this.#visibleTimer);
    this.#tokenizedLines = '';
    model.removeView(this.#view);
    model.flushEvents();
    // The decorations of the editor go with it, and nobody is told.
    model.removeAllDecorationsWithOwnerId(this.#id);
    delete this.#root.dataset.modeId;
    delete this.#root.dataset.uri;
    return model;
  }

  #cleanUpModel(model) {
    if (model && this.#ownsModel) {
      this.#ownsModel = false;
      model.dispose();
    }
  }

  /** What the model tells the editor before its listeners hear of a change of the text. */
  #view = {
    modelContentChanged: (core, event, acting) => {
      const focused = this.hasTextFocus();
      let reveals = false;
      this.#outgoing.collect((collect) => {
        collect(new OutgoingEvent(() => this.#emitters.content.fire(event)));
        if (acting) return;
        const oldSelections = event.isFlush ? null : this.getSelections();
        const before = this.#core.cursorStates();
        this.#core.modelContentChanged(core, focused);
        let source = 'modelChange';
        let reason = CursorChangeReason.RecoverFromMarkers;
        if (event.isFlush) {
          source = 'model';
          reason = CursorChangeReason.ContentFlush;
        } else if (focused && core.hasSelections) {
          reveals = true;
          reason = event.isUndoing ? CursorChangeReason.Undo : CursorChangeReason.Redo;
        }
        const { versionId } = event;
        // Not an undo that leaves the cursors where they were, as the version is the new one on both sides.
        const changed = this.#collectCursors(collect, before, {
          oldSelections, oldModelVersionId: event.isFlush ? 0 : versionId, modelVersionId: versionId, source, reason,
        });
        reveals &&= changed;
      });
      this.#render();
      this.#recoverViewport(focused);
      this.#renderSelections();
      this.#scheduleHighlights();
      this.#visibleLinesChanged();
      if (reveals) this.#revealCursors('modelChange');
    },
    /** The text that the decorations add to the lines has changed. */
    /** Background tokenization has drawn new tokens. */
    tokensChanged: () => {
      // Background tokenization can fire many times per frame on a large file, and a keystroke also queues a
      // decorations read: both share one animation frame and one render (see #scheduleFrame).
      this.#scheduleFrame();
    },
    injectedTextChanged: () => {
      this.#recoverViewport(this.hasTextFocus());
      this.#visibleLinesChanged();
      this.#readDecorations();
    },
  };

  /**
   * Keeps a decoration at the start of the first visible line, and how far the view is scrolled past its top
   * (`ViewportStart`).
   */
  #trackViewportStart(line, delta) {
    const start = this.#viewportStart;
    start.id = this.#model.core.setTrackedRange(start.id, [line, 1, line, 1], TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges);
    start.delta = delta;
    start.isValid = true;
  }

  #updateViewportStart() {
    if (!this.#model) return;
    const [first] = this.#visibleRange();
    this.#trackViewportStart(first, this.#scroller.scrollTop - (first - 1) * this.#lineHeight());
  }

  /** When somebody else edits the text, an editor without the focus keeps showing the same lines. */
  #recoverViewport(focused) {
    const { id, delta, isValid } = this.#viewportStart;
    this.#viewportStart.isValid = false;
    if (focused || !isValid || this.#model.getAttachedEditorCount() < 2) return;
    const range = this.#model.core.getDecorationRange(id);
    if (range) this.#scrollTo((range[0] - 1) * this.#lineHeight() + delta);
  }

  #scrollTo(top) {
    this.#scroller.scrollTop = top;
    this.#scrolled();
    this.#wantedScrollTop = top;
  }

  /** The browser tells of a scroll one frame later, and Monaco at once. */
  #scrolled() {
    const top = this.#scroller.scrollTop;
    if (top === this.#scrollTop) return;
    this.#scrollTop = top;
    this.#wantedScrollTop = top;
    this.#visibleLinesChanged();
    if (this.#viewportStart) this.#viewportStart.isValid = false;
  }

  #visibleRange() {
    const lineHeight = this.#lineHeight();
    const top = this.#scroller.scrollTop;
    const count = this.#model.getLineCount();
    const first = Math.min(count, Math.floor(top / lineHeight) + 1);
    return [first, Math.max(first, Math.min(count, Math.ceil((top + this.#scroller.clientHeight) / lineHeight)))];
  }

  /** Has the lines tokenized that came into view, once the view has rested for a moment. */
  #visibleLinesChanged() {
    if (!this.#model) return;
    const [first, last] = this.#visibleRange();
    this.#model.core.setVisibleLines(this.#id, first, last);
    clearTimeout(this.#visibleTimer);
    this.#visibleTimer = setTimeout(() => {
      if (!this.#model || this.#tokenizedLines === `${first}-${last}`) return;
      this.#tokenizedLines = `${first}-${last}`;
      this.#model.core.refreshLines(first, last);
      this.#model.flushEvents();
      if (!this.#disposed) {
        this.#render();
        this.#renderSelections();
      }
    }, 50);
  }

  /** Sends an event of the model, after the events that wait. */
  #send(name, event) {
    this.#outgoing.emit(new OutgoingEvent(() => this.#emitters[name].fire(event)));
  }

  /** Collects the event of a change of the cursors, if they are not where they were `before`. */
  /** Whether the text or the cursors have changed (`_emitStateChangedIfNecessary`). */
  #collectCursors(collect, before, change) {
    const after = this.#core.cursorStates();
    const same = after.length === before.length && after.every((n, i) => n === before[i]);
    if (same && change.oldSelections) return change.oldModelVersionId !== change.modelVersionId;
    collect(new CursorEvent({ ...change, selections: this.getSelections() }, (e) => {
      const positions = e.selections.map((selection) => selection.getPosition());
      const { reason, source } = e;
      this.#emitters.position.fire({
        position: positions[0], secondaryPositions: positions.slice(1), reason, source,
      });
      this.#emitters.selection.fire({
        selection: e.selections[0],
        secondarySelections: e.selections.slice(1),
        modelVersionId: e.modelVersionId,
        oldSelections: e.oldSelections,
        oldModelVersionId: e.oldModelVersionId,
        source,
        reason,
      });
    }));
    return true;
  }

  /** Runs something that the editor does to its text or its cursors, and sends the events of it. */
  #act(source, reason, run) {
    const model = this.#model;
    this.#hasActed = false;
    return this.#outgoing.collect((collect) => {
      const before = this.#core.cursorStates();
      const oldSelections = this.getSelections();
      const oldModelVersionId = model.getVersionId();
      const result = run(collect);
      if (this.#model !== model) return result;
      model.flushEdit(this.#view);
      if (this.#model !== model) return result;
      this.#hasActed = this.#collectCursors(collect, before, {
        oldSelections, oldModelVersionId, modelVersionId: model.getVersionId(), source: source || 'keyboard', reason,
      });
      this.#scheduleHighlights();
      return result;
    });
  }

  // -- Document -------------------------------------------------------------

  getValue(options = null) {
    if (!this.#model) return '';
    const eol = { '\n': 1, '\r\n': 2 }[options?.lineEnding] ?? 0;
    return this.#model.getValue(eol, !!options?.preserveBOM);
  }

  setValue(text) {
    this.#model?.setValue(text);
  }

  executeEdits(source, edits, endCursorState) {
    const model = this.#model;
    if (!model || this.#options.readOnly) return false;
    this.#outgoing.collect(() => {
      const computer = typeof endCursorState === 'function' ? endCursorState : () => endCursorState || null;
      // Monaco marks the first edit as tracked, so that the edits are not merged into one.
      const tracked = edits.map((edit, i) => (i ? edit : { ...edit, _isTracked: true }));
      const selections = model.pushEditOperations(this.getSelections(), tracked, computer);
      if (selections && this.#model === model) {
        this.#act(source, CursorChangeReason.NotSet, () => this.#core.setCursors(flatSelections(selections)));
      }
    });
    this.#renderSelections();
    return true;
  }

  pushUndoStop() {
    if (!this.#model || this.#options.readOnly) return false;
    this.#model.pushStackElement();
    return true;
  }

  popUndoStop() {
    if (!this.#model || this.#options.readOnly) return false;
    this.#model.popStackElement();
    return true;
  }

  deltaDecorations(oldIds, decorations) {
    if (!this.#model || (oldIds.length === 0 && decorations.length === 0)) return [];
    const ids = this.#model.deltaDecorations(oldIds, decorations, this.#id);
    this.#decorationsDirty = true;
    this.#readDecorations();
    return ids;
  }

  changeDecorations(callback) {
    return this.#model ? this.#model.changeDecorations(callback, this.#id) : null;
  }

  removeDecorations(ids) {
    if (!this.#model || ids.length === 0) return;
    this.#model.changeDecorations((accessor) => accessor.deltaDecorations(ids, []), this.#id);
  }

  getLineDecorations(lineNumber) {
    return this.#model ? this.#model.getLineDecorations(lineNumber, this.#id) : null;
  }

  getDecorationsInRange(range) {
    return this.#model ? this.#model.getDecorationsInRange(range, this.#id) : null;
  }

  // -- Cursor and selection ---------------------------------------------------

  getPosition() {
    return this.#model ? this.#primary().getPosition() : null;
  }

  setPosition(position, source = 'api') {
    if (!this.#model) return;
    if (!Position.isIPosition(position)) throw new Error('Invalid arguments');
    const { lineNumber, column } = position;
    this.setSelections([new Selection(lineNumber, column, lineNumber, column)], source);
  }

  getSelection() {
    return this.#model ? this.#primary() : null;
  }

  getSelections() {
    return this.#model ? this.#core.getSelections().map((s) => Selection.liftSelection(s)) : null;
  }

  /** Takes a selection, or a range, which selects it with the cursor at its end. */
  setSelection(selection, source = 'api') {
    if (!Selection.isISelection(selection) && !Range.isIRange(selection)) throw new Error('Invalid arguments');
    this.setSelections([Selection.isISelection(selection)
      ? selection
      : new Selection(selection.startLineNumber, selection.startColumn, selection.endLineNumber, selection.endColumn)], source);
  }

  setSelections(selections, source = 'api', reason = CursorChangeReason.NotSet) {
    if (!this.#model) return;
    if (!selections || selections.length === 0 || !selections.every((s) => Selection.isISelection(s))) {
      throw new Error('Invalid arguments');
    }
    this.#act(source, reason, () => this.#core.setCursors(flatSelections(selections)));
    this.#renderSelections();
  }

  getSelectedText() {
    return (this.getSelections() ?? [])
      .filter((s) => !s.isEmpty())
      .map((s) => this.#model.getValueInRange(s))
      .join(this.#model?.getEOL());
  }

  // -- Commands ---------------------------------------------------------------

  /**
   * Runs a command by name. Supports `type`, `deleteLeft`, `deleteRight`, `undo`, `redo`, and the
   * cursor commands by their Monaco ids (`cursorLeft`, `cursorLineEnd`, `cursorTop`, `editor.action.selectAll`,
   * `editor.action.insertCursorAbove`, ...). The `...Select` form of a movement is `trigger` with
   * `payload.select`. Monaco's line, indentation, word deletion, multi-cursor, selection anchor and cursor undo
   * actions run by their ids too (`editor.action.moveLinesDownAction`, `deleteWordLeft`, `cursorUndo`, ...).
   */
  trigger(source, handlerId, payload) {
    this.#trigger(source, handlerId, payload);
  }

  #trigger(source, handlerId, payload) {
    if (!this.#model) return undefined;
    switch (handlerId) {
      case 'type':
        return this.#run(() => (source === 'keyboard' ? this.#core.typeKeyboard(payload?.text ?? '') : this.#core.typeText(payload?.text ?? '')), source);
      case 'deleteLeft':
        return this.#run(() => this.#core.deleteLeft(), 'deleteLeft');
      case 'deleteRight':
        return this.#run(() => this.#core.deleteRight(), 'deleteRight');
      case 'undo':
      case 'redo':
      case 'editor.action.selectAll':
        return this.#runFocused(handlerId);
      case 'paste':
        return payload?.text ? this.#paste(payload, source) : undefined;
      case 'cut':
        return this.#run(() => this.#core.cut(), source);
      case 'compositionStart':
        this.#core.compositionStart();
        this.#emitters.compositionStart.fire();
        return undefined;
      case 'compositionEnd':
        this.#run(() => this.#core.compositionEnd(source === 'keyboard'), source);
        this.#emitters.compositionEnd.fire();
        return undefined;
      case 'replacePreviousChar':
        return this.#compositionType(payload?.text ?? '', payload?.replaceCharCnt ?? 0, 0, 0, source);
      case 'compositionType': {
        const { text = '', replacePrevCharCnt = 0, replaceNextCharCnt = 0, positionDelta = 0 } = payload ?? {};
        return this.#compositionType(text, replacePrevCharCnt, replaceNextCharCnt, positionDelta, source);
      }
      default:
        if (CURSOR_COMMANDS.has(handlerId)) {
          const select = !!payload?.select;
          return this.#move(handlerId, select, source);
        }
        return this.#runAction(handlerId, payload, source);
    }
  }

  /** Runs an action of the core, and answers `undefined` for an id that is not one. */
  #runAction(id, payload, source) {
    this.#core.setScrollPosition(this.#scroller.scrollTop, this.#scroller.scrollLeft);
    const ran = this.#act(KEEPS_SOURCE.has(id) ? source : id, CursorChangeReason.NotSet, () => (
      this.#core.runAction(id, { ...payload, textFocus: this.hasTextFocus() }) !== undefined
    ));
    if (!ran) return undefined;
    this.#renderSelections();
    this.#revealCursors(source);
    const scroll = this.#core.takeScrollRequest();
    if (scroll) {
      this.#scrollTo(scroll[0]);
      this.#scroller.scrollLeft = scroll[1];
    }
    return true;
  }

  #compositionType(text, previous, next, delta, source) {
    return this.#run(() => this.#core.compositionType(text, previous, next, delta), source);
  }

  /** Pastes as the user does: Monaco's `editor.trigger('keyboard', 'paste', payload)`. */
  #paste({ text, pasteOnNewLine, multicursorText, isBlock }, source) {
    const start = this.getSelection();
    const pasted = this.#run(() => this.#core.paste(text, !!pasteOnNewLine, multicursorText ?? null, !!isBlock), source, CursorChangeReason.Paste);
    if (pasted && source === 'keyboard') {
      const end = this.getSelection();
      const range = {
        startLineNumber: start.startLineNumber,
        startColumn: start.startColumn,
        endLineNumber: end.startLineNumber,
        endColumn: end.startColumn,
      };
      this.#run(() => this.#core.indentPasted(range), 'autoIndentOnPaste');
    }
    return pasted;
  }

  /** `new SelectionHighlighter`. */
  #startHighlighter() {
    this.#highlights = true;
    this.#emitters.selection.event(({ reason }) => {
      this.#core.highlightSelection(reason === CursorChangeReason.Explicit);
      this.#model?.flushEvents();
      this.#scheduleHighlights();
    });
    this.#scheduleHighlights(300);
  }

  /** Updates the marks of the other occurrences of the selected text once the core asks for it. */
  #scheduleHighlights(otherwise) {
    const delay = this.#core.takeHighlightTimer() ?? otherwise;
    if (delay === undefined || !this.#highlights) return;
    clearTimeout(this.#highlightTimer);
    this.#highlightTimer = setTimeout(() => {
      if (this.#disposed || !this.#model) return;
      this.#core.updateSelectionHighlights();
      this.#model.flushEvents();
    }, delay);
  }

  /**
   * `EditorOrNativeTextInputCommand`: a command that goes to the editor with the focus, else to another field with the
   * focus, else to this editor, which gets the focus.
   */
  #runFocused(id) {
    const focused = [...editors].find((editor) => editor.hasTextFocus());
    const active = document.activeElement;
    if (!focused && active?.matches('input, textarea, [contenteditable]')) {
      return document.execCommand(id === 'editor.action.selectAll' ? 'selectAll' : id);
    }
    if (!focused) this.focus();
    return (focused ?? this).#runCommand(id);
  }

  #runCommand(id) {
    if (id === 'undo') return this.undo();
    if (id === 'redo') return this.redo();
    return this.#move(id, false, 'keyboard');
  }

  undo() {
    if (this.#options.readOnly || !this.#model?.canUndo()) return false;
    this.#model.undo();
    return true;
  }

  redo() {
    if (this.#options.readOnly || !this.#model?.canRedo()) return false;
    this.#model.redo();
    return true;
  }

  // -- Options, layout, focus -----------------------------------------------

  updateOptions(options) {
    this.#assertAlive();
    const previous = this.#options;
    this.#options = { ...previous, ...options };
    this.#core.setReadOnly(!!this.#options.readOnly);
    const changed = Object.keys(options)
      .filter((name) => JSON.stringify(options[name]) !== JSON.stringify(previous[name]));
    modelService.updateSettings(options);
    applyThemeOptions(options);
    this.#applyOptions();
    if (changed.some((name) => !NOT_EDITOR_OPTIONS.has(name))) this.#core.configurationChanged();
    this.#emitters.configuration.fire(new ConfigurationChangedEvent(
      changed.map((name) => EditorOption[name]).filter((id) => id !== undefined)));
    this.#syncWindow(true);
  }

  getOption(name) {
    if (typeof name === 'number') {
      const optionName = EditorOption[name];
      return optionName ? this.#options[optionName] : undefined;
    }
    return this.#options[name];
  }

  layout() {
    this.#syncWindow(true);
  }

  focus() {
    this.#input.focus({ preventScroll: true });
  }

  hasTextFocus() {
    return document.activeElement === this.#input;
  }

  getDomNode() {
    return this.#root;
  }

  getScrollTop() {
    return this.#model ? this.#scroller.scrollTop : -1;
  }

  setScrollTop(top) {
    if (!this.#model) return;
    if (typeof top !== 'number') throw new Error('Invalid arguments');
    this.#scrollTo(top);
    this.#syncWindow();
  }

  revealPosition(position) {
    this.#revealPosition(position, RevealType.Simple);
  }

  revealPositionInCenter(position) {
    this.#revealPosition(position, RevealType.Center);
  }

  revealPositionInCenterIfOutsideViewport(position) {
    this.#revealPosition(position, RevealType.CenterIfOutsideViewport);
  }

  revealPositionNearTop(position) {
    this.#revealPosition(position, RevealType.NearTop);
  }

  revealLine(lineNumber) {
    this.#revealLines(lineNumber, lineNumber, RevealType.Simple);
  }

  revealLineInCenter(lineNumber) {
    this.#revealLines(lineNumber, lineNumber, RevealType.Center);
  }

  revealLineInCenterIfOutsideViewport(lineNumber) {
    this.#revealLines(lineNumber, lineNumber, RevealType.CenterIfOutsideViewport);
  }

  revealLineNearTop(lineNumber) {
    this.#revealLines(lineNumber, lineNumber, RevealType.NearTop);
  }

  #revealPosition(position, type) {
    this.#assertAlive();
    if (!Position.isIPosition(position)) throw new Error('Invalid arguments');
    const { lineNumber, column } = position;
    this.#revealRange(new Range(lineNumber, column, lineNumber, column), type, true);
  }

  #revealLines(start, end, type) {
    this.#assertAlive();
    if (typeof start !== 'number' || typeof end !== 'number') throw new Error('Invalid arguments');
    this.#revealRange(new Range(start, 1, end, 1), type, false);
  }

  /** `_sendRevealRange`. */
  #revealRange(range, type, revealsColumn) {
    if (!this.#model) return;
    this.#reveal({ ranges: [this.#model.validateRange(range)], type }, revealsColumn);
  }

  /** `revealAllCursors`: several cursors only when all of them fit. */
  #revealCursors(source) {
    const selections = this.getSelections();
    if (!selections) return;
    const [{ positionLineNumber: line, positionColumn: column }] = selections;
    const ranges = selections.length > 1 ? selections : [new Range(line, column, line, column)];
    this.#reveal({ ranges, source }, true);
  }

  /** `onRevealRangeRequest`. */
  #reveal(request, revealsColumn) {
    const scroller = this.#scroller;
    const viewport = { top: scroller.scrollTop, height: scroller.clientHeight };
    const top = scrollTopToReveal(viewport, this.#options, request);
    if (top === -1) return;
    this.#scrollTo(top);
    this.#wantedScrollTop = this.#scrollTop;
    // Bring the window up to date, then correct horizontal scroll from the caret.
    this.#syncWindow();
    if (!revealsColumn) return;
    const [range] = request.ranges;
    const caret = this.#caretBox(
      range.positionLineNumber ?? range.startLineNumber,
      range.positionColumn ?? range.startColumn,
    );
    if (!caret) return;
    const box = scroller.getBoundingClientRect();
    if (caret.left < box.left) scroller.scrollLeft -= box.left - caret.left;
    else if (caret.right > box.right) scroller.scrollLeft += caret.right - box.right;
  }

  // -- Events -----------------------------------------------------------------

  get onDidChangeModelContent() {
    return this.#emitters.content.event;
  }

  get onDidChangeModelLanguage() {
    return this.#emitters.language.event;
  }

  get onDidChangeModelLanguageConfiguration() {
    return this.#emitters.languageConfiguration.event;
  }

  get onDidChangeModelOptions() {
    return this.#emitters.options.event;
  }

  get onDidChangeModelDecorations() {
    return this.#emitters.decorations.event;
  }

  get onWillChangeModel() {
    return this.#emitters.willChangeModel.event;
  }

  get onDidChangeModel() {
    return this.#emitters.model.event;
  }

  get onDidChangeCursorPosition() {
    return this.#emitters.position.event;
  }

  get onDidChangeCursorSelection() {
    return this.#emitters.selection.event;
  }

  get onDidAttemptReadOnlyEdit() {
    return this.#emitters.attemptReadOnlyEdit.event;
  }

  get onDidCompositionStart() {
    return this.#emitters.compositionStart.event;
  }

  get onDidCompositionEnd() {
    return this.#emitters.compositionEnd.event;
  }

  get onDidDispose() {
    return this.#disposeEmitter.event;
  }

  // -- Milestone 6 API surface ------------------------------------------------

  get onDidFocusEditorText() { return this.#emitters.focus.event; }
  get onDidBlurEditorText() { return this.#emitters.blur.event; }
  get onMouseDown() { return this.#emitters.mouseDown.event; }
  get onMouseMove() { return this.#emitters.mouseMove.event; }
  get onMouseUp() { return this.#emitters.mouseUp.event; }
  get onContextMenu() { return this.#emitters.contextMenu.event; }
  get onDidScrollChange() { return this.#emitters.scroll.event; }
  get onDidPaste() { return this.#emitters.paste.event; }
  get onDidChangeConfiguration() { return this.#emitters.configuration.event; }

  getRawOptions() { return { ...this.#options }; }
  getOptions() { return { get: (id) => this.getOption(id) }; }
  getContentHeight() { return this.#contentHeight; }
  getScrollHeight() { return this.#contentHeight; }
  getScrollWidth() { return this.#scroller.scrollWidth; }
  getScrollLeft() { return this.#model ? this.#scroller.scrollLeft : -1; }
  setScrollLeft(left) {
    if (!this.#model) return;
    if (typeof left !== 'number') throw new Error('Invalid arguments');
    this.#scroller.scrollLeft = left;
  }
  setScrollPosition(position) {
    if (position.scrollTop !== undefined) this.setScrollTop(position.scrollTop);
    if (position.scrollLeft !== undefined) this.setScrollLeft(position.scrollLeft);
  }
  getLayoutInfo() {
    const rect = this.#root.getBoundingClientRect();
    const lh = this.#lineHeight();
    const glyphMarginWidth = this.#options.glyphMargin !== false ? lh : 0;
    const lineNumbersWidth = this.#options.lineNumbers === 'off' ? 0 : 5 * (this.#options.fontSize || 14) * 0.6;
    const decorationsWidth = (this.#options.fontSize || 14) * 0.6;
    const minimapWidth = this.#options.minimap?.enabled !== false ? 80 : 0;
    const contentLeft = glyphMarginWidth + lineNumbersWidth + decorationsWidth;
    return {
      width: rect.width, height: rect.height,
      glyphMarginLeft: 0, glyphMarginWidth,
      lineNumbersLeft: glyphMarginWidth, lineNumbersWidth,
      decorationsLeft: glyphMarginWidth + lineNumbersWidth, decorationsWidth,
      contentLeft, contentWidth: Math.max(0, rect.width - contentLeft - minimapWidth - 14),
      minimap: { minimapLeft: rect.width - minimapWidth - 14, minimapWidth, minimapHeightIsEditorHeight: true, minimapIsSampling: false, minimapScale: 1, minimapLineHeight: 1, minimapCanvasInnerWidth: minimapWidth, minimapCanvasInnerHeight: rect.height, minimapCanvasOuterWidth: minimapWidth, minimapCanvasOuterHeight: rect.height },
      verticalScrollbarWidth: 14, horizontalScrollbarHeight: 12,
      overviewRuler: { top: 0, right: 0, width: 14, height: rect.height },
    };
  }
  getVisibleRanges() {
    if (!this.#model) return [];
    const [first, last] = this.#visibleRange();
    return [new Range(first, 1, last, this.#core.getLineMaxColumn(last))];
  }
  getScrolledVisiblePosition(position) {
    const box = this.#caretBox(position.lineNumber, position.column);
    if (!box) return null;
    const root = this.#root.getBoundingClientRect();
    return { top: box.top - root.top, left: box.left - root.left, height: this.#lineHeight() };
  }
  saveViewState() {
    if (!this.#model) return null;
    return {
      cursorState: this.getSelections().map((s) => ({
        inSelectionMode: !(s.startLineNumber === s.endLineNumber && s.startColumn === s.endColumn),
        selectionStart: { lineNumber: s.selectionStartLineNumber, column: s.selectionStartColumn },
        position: { lineNumber: s.positionLineNumber, column: s.positionColumn },
      })),
      viewState: {
        scrollTop: this.#scroller.scrollTop, scrollLeft: this.#scroller.scrollLeft,
        firstPosition: { lineNumber: this.#visibleRange()[0], column: 1 },
        firstPositionDeltaTop: 0,
      },
      contributionsState: {},
    };
  }
  restoreViewState(state) {
    if (!state || !this.#model) return;
    if (state.viewState) {
      this.#scrollTo(state.viewState.scrollTop || 0);
      this.#scroller.scrollLeft = state.viewState.scrollLeft || 0;
    }
    if (state.cursorState?.length) {
      this.setSelections(state.cursorState.map((c) => new Selection(
        c.selectionStart.lineNumber, c.selectionStart.column, c.position.lineNumber, c.position.column)));
    }
    this.#syncWindow(true);
  }
  addCommand(keybinding, handler, context) {
    const id = `rustaco.command.${++commandCount}`;
    this.#commands.set(id, handler);
    if (keybinding) keybindings.set(keybinding, id);
    return id;
  }
  addAction(descriptor) {
    const action = {
      id: descriptor.id, label: descriptor.label, alias: descriptor.alias,
      precondition: descriptor.precondition, keybindings: descriptor.keybindings || [],
      contextMenuGroupId: descriptor.contextMenuGroupId, contextMenuOrder: descriptor.contextMenuOrder,
      run: (editor) => descriptor.run(editor ?? this),
    };
    this.#actions.set(descriptor.id, action);
    for (const kb of action.keybindings) keybindings.set(kb, descriptor.id);
    return { dispose: () => this.#actions.delete(descriptor.id) };
  }
  getAction(id) { return this.#actions.get(id) ?? null; }
  getActions() { return [...this.#actions.values()]; }
  getSupportedActions() { return this.getActions(); }
  getContribution(id) { return this.#contributions.get(id) ?? null; }
  createDecorationsCollection(decorations = []) {
    let ids = this.deltaDecorations([], decorations);
    const editor = this;
    return {
      onDidChange: editor.onDidChangeModelDecorations,
      get length() { return ids.length; },
      getRange(index) { return editor.#model?.getDecorationRange(ids[index]) ?? null; },
      getRanges() { return ids.map((id) => editor.#model?.getDecorationRange(id)).filter(Boolean); },
      has(decoration) { return ids.includes(decoration.id ?? decoration); },
      set(newDecorations) { ids = editor.deltaDecorations(ids, newDecorations); return [...ids]; },
      append(newDecorations) { const added = editor.deltaDecorations([], newDecorations); ids = [...ids, ...added]; return added; },
      clear() { editor.deltaDecorations(ids, []); ids = []; },
    };
  }
  changeViewZones(callback) {
    const accessor = {
      addZone: (zone) => { const id = ++viewZoneCount; this.#viewZones.set(id, zone); return id; },
      removeZone: (id) => this.#viewZones.delete(id),
      layoutZone: () => {},
    };
    callback(accessor);
    this.#render();
  }
  addContentWidget(widget) { this.#contentWidgets.set(widget.getId(), widget); this.#layoutWidget(widget, 'content'); }
  layoutContentWidget(widget) { this.#layoutWidget(widget, 'content'); }
  removeContentWidget(widget) { widget.getDomNode()?.remove(); this.#contentWidgets.delete(widget.getId()); }
  addOverlayWidget(widget) { this.#overlayWidgets.set(widget.getId(), widget); this.#layoutWidget(widget, 'overlay'); }
  layoutOverlayWidget(widget) { this.#layoutWidget(widget, 'overlay'); }
  removeOverlayWidget(widget) { widget.getDomNode()?.remove(); this.#overlayWidgets.delete(widget.getId()); }
  addGlyphMarginWidget(widget) { this.#glyphMarginWidgets.set(widget.getId(), widget); this.#layoutWidget(widget, 'glyph'); }
  layoutGlyphMarginWidget(widget) { this.#layoutWidget(widget, 'glyph'); }
  removeGlyphMarginWidget(widget) { widget.getDomNode()?.remove(); this.#glyphMarginWidgets.delete(widget.getId()); }
  #layoutWidget(widget, kind) {
    const node = widget.getDomNode();
    if (!node) return;
    node.style.position = 'absolute';
    node.style.zIndex = '10';
    const position = widget.getPosition?.();
    if (kind === 'overlay') {
      node.style.top = '0px'; node.style.right = '0px';
    } else if (position?.position) {
      const box = this.#caretBox(position.position.lineNumber, position.position.column);
      const root = this.#root.getBoundingClientRect();
      if (box) {
        node.style.left = `${box.left - root.left}px`;
        node.style.top = `${box.top - root.top + this.#lineHeight()}px`;
      }
    }
    if (!node.parentElement) this.#root.append(node);
  }
  setAriaOptions(options) {
    if (options.ariaLabel) this.updateOptions({ ariaLabel: options.ariaLabel });
  }
  applyFontInfo() { this.#render(); }
  getFontInfo() {
    const metrics = JSON.parse(this.#rustView.remeasureFonts(
      this.#options.fontFamily, this.#options.fontSize || 14, this.#options.letterSpacing || 0));
    return {
      pixelRatio: window.devicePixelRatio || 1,
      fontFamily: this.#options.fontFamily, fontWeight: 'normal',
      fontSize: this.#options.fontSize || 14, fontFeatureSettings: '', fontVariationSettings: '',
      lineHeight: this.#lineHeight(), letterSpacing: this.#options.letterSpacing || 0,
      isMonospace: metrics.isMonospace,
      typicalHalfwidthCharacterWidth: metrics.charWidth,
      typicalFullwidthCharacterWidth: metrics.charWidth * 2,
      canUseHalfwidthRightwardsArrow: false,
      spaceWidth: metrics.spaceWidth, middotWidth: metrics.charWidth,
      wsmiddotWidth: metrics.charWidth, maxDigitWidth: metrics.digitWidth,
      getMassagedFontFamily: () => this.#options.fontFamily,
    };
  }
  writeScreenReaderContent(reason) { return undefined; }
  render(forceRedraw) { this.#render(!!forceRedraw, !!forceRedraw); }
  handleAccessibilityHelp() { return undefined; }
  showAccessibilityHelp() { return undefined; }
  getTargetAtClientPoint(clientX, clientY) {
    const pos = this.#positionFromPoint(clientX, clientY);
    if (!pos) return null;
    return {
      type: pos.target === 'margin' ? enums.MouseTargetType.GUTTER_LINE_NUMBERS : enums.MouseTargetType.CONTENT_TEXT,
      position: pos,
      range: new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column),
    };
  }

  dispose() {
    if (this.#disposed) return;
    editors.delete(this);
    this.#themeListener?.dispose();
    this.#themeRegistration?.dispose();
    this.#cleanUpModel(this.#detachModel());
    this.#disposed = true;
    this.#disposeEmitter.fire();
    for (const cleanup of this.#listenerCleanup) cleanup();
    this.#resizeObserver?.disconnect();
    clearTimeout(this.#highlightTimer);
    cancelAnimationFrame(this.#frame);
    this.#disposeEmitter.dispose();
    for (const emitter of Object.values(this.#emitters)) emitter.dispose();
    this.#rustView?.dispose();
  }

  // -- Internals --------------------------------------------------------------

  #assertAlive() {
    if (this.#disposed) throw new Error('Rustaco: editor has been disposed');
  }

  #primary() {
    return Selection.liftSelection(this.#core.getSelections()[0]);
  }

  #buildDom(container) {
    // The DOM is Rust (web-sys); this shell only receives view events.
    this.#rustView = new RustacoView(container, (event) => this.#onViewEvent(event));
    this.#root = this.#rustView.getDomNode();
    this.#input = this.#rustView.getInputNode();
    this.#scroller = this.#root.querySelector('.monaco-scrollable-element');
  }

  #onViewEvent(event) {
    switch (event.type) {
      case 'focus':
        this.#core.textFocused();
        this.#emitters.focus?.fire?.();
        return undefined;
      case 'blur':
        this.#core.textBlurred();
        this.#emitters.blur?.fire?.();
        if (this.#composedLength !== null) this.#endComposition();
        return undefined;
      case 'keydown':
        this.#core.contributionsReady();
        this.#model?.flushEvents();
        return this.#onKeyDown(event);
      case 'input':
        return this.#onInput(event.text);
      case 'compositionStart':
        return this.#onCompositionStart();
      case 'compositionUpdate':
        return this.#onCompositionUpdate(event);
      case 'compositionEnd':
        return this.#onCompositionEnd(event);
      case 'copy':
        return this.#copyData();
      case 'cut': {
        const data = this.#copyData();
        setTimeout(() => { if (!this.#disposed) this.trigger('keyboard', 'cut'); });
        return data;
      }
      case 'paste':
        return this.#onPaste(event);
      case 'mousedown':
        this.#core.contributionsReady();
        this.#model?.flushEvents();
        this.#emitters.mouseDown?.fire?.(this.#mouseEvent(event));
        return this.#onMouseDown(event);
      case 'mousemove':
        this.#emitters.mouseMove?.fire?.(this.#mouseEvent(event));
        return this.#onMouseMove(event);
      case 'mouseup':
        this.#dragAnchor = null;
        this.#emitters.mouseUp?.fire?.(this.#mouseEvent(event));
        return undefined;
      case 'contextmenu': {
        this.#emitters.contextMenu?.fire?.(this.#mouseEvent(event));
        if (this.#options.contextmenu !== false) this.#showContextMenu(event);
        return true;
      }
      case 'wheel':
        if (event.ctrl) {
          // Ctrl+wheel zoom (Monaco mouseWheelZoom).
          if (this.#options.mouseWheelZoom) {
            const delta = event.deltaY < 0 ? 1 : -1;
            this.updateOptions({ fontSize: Math.min(100, Math.max(6, (this.#options.fontSize || 14) + delta)) });
            return true;
          }
        }
        return undefined;
      case 'scroll':
        this.#scrolled();
        if (!this.#scrollPending) {
          this.#scrollPending = true;
          requestAnimationFrame(() => {
            this.#scrollPending = false;
            this.#syncWindow();
            this.#updateViewportStart();
          });
        }
        this.#emitters.scroll?.fire?.({ scrollTop: event.scrollTop, scrollLeft: event.scrollLeft });
        return undefined;
      case 'resize':
        this.#syncWindow(true);
        return undefined;
      case 'dragover':
        return true;
      case 'drop': {
        const pos = this.#positionFromPoint(event.x, event.y);
        if (pos && event.text) {
          this.#select(pos.lineNumber, pos.column, pos.lineNumber, pos.column);
          this.#paste({ text: event.text, pasteOnNewLine: false, multicursorText: null, isBlock: false }, 'drop');
        }
        return true;
      }
      default:
        return undefined;
    }
  }

  #mouseEvent(event) {
    const pos = this.#positionFromPoint(event.x, event.y);
    return {
      event, target: pos ? { type: pos.target === 'margin' ? 3 : 6, position: pos, range: new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column) } : { type: 0 },
    };
  }

  #showContextMenu(event) {
    document.querySelector('.rustaco-context-menu')?.remove();
    const menu = document.createElement('div');
    menu.className = 'rustaco-context-menu monaco-menu-container';
    menu.style.cssText = `position:fixed;left:${event.x}px;top:${event.y}px;z-index:1000;background:var(--vscode-menu-background,#252526);color:var(--vscode-menu-foreground,#ccc);border:1px solid var(--vscode-menu-border,#454545);padding:4px 0;min-width:180px;font-size:13px;`;
    const items = [
      ['Go to Definition', 'editor.action.revealDefinition'],
      ['Peek Definition', 'editor.action.peekDefinition'],
      ['Find All References', 'editor.action.goToReferences'],
      ['Rename Symbol', 'editor.action.rename'],
      ['Format Document', 'editor.action.formatDocument'],
      ['Cut', 'cut'], ['Copy', 'copy'], ['Paste', 'paste'],
      ['Select All', 'editor.action.selectAll'],
      ['Command Palette', 'editor.action.quickCommand'],
    ];
    for (const [label, id] of items) {
      const item = document.createElement('div');
      item.className = 'monaco-menu-item';
      item.textContent = label;
      item.style.cssText = 'padding:4px 24px;cursor:pointer;';
      item.addEventListener('mouseenter', () => { item.style.background = 'var(--vscode-menu-selectionBackground,#04395e)'; });
      item.addEventListener('mouseleave', () => { item.style.background = ''; });
      item.addEventListener('mousedown', (e) => {
        e.preventDefault();
        menu.remove();
        this.focus();
        if (id === 'cut' || id === 'copy' || id === 'paste') document.execCommand(id);
        else this.trigger('contextmenu', id);
      });
      menu.append(item);
    }
    document.body.append(menu);
    const close = (e) => {
      if (!menu.contains(e.target)) { menu.remove(); document.removeEventListener('mousedown', close, true); }
    };
    document.addEventListener('mousedown', close, true);
  }

  /** The theme on this editor, stored for the next render. */
  #applyTheme(info) {
    this.#themeInfo = info;
  }

  #applyOptions() {
    const o = this.#options;
    for (const name of CORE_OPTIONS) {
      if (o[name] !== undefined) this.#core[`set${name[0].toUpperCase()}${name.slice(1)}`](o[name]);
    }
  }

  #applyTabSize() {
    this.#tabSize = this.#core.getModelOptions().tabSize;
  }

  #bindEvents() {
    // Input listeners live in the Rust view; nothing to bind in the shell.
  }

  // -- Rendering --------------------------------------------------------------

  #lineHeight() {
    const o = this.#options;
    const lh = o.lineHeight || 0;
    if (!lh) return Math.round(1.5 * (o.fontSize || 14));
    return Math.round(lh < 8 ? lh * (o.fontSize || 14) : lh);
  }

  /** Wrapped segments of a line: [startOffset, endOffset] pairs. */
  #wrapSegments(text) {
    const o = this.#options;
    if (!o.wordWrap || o.wordWrap === 'off') return [[0, text.length]];
    const charWidth = (o.fontSize || 14) * 0.602;
    const viewport = this.#scroller?.clientWidth || 600;
    // Monaco wrappingColumn: viewportColumn - 1 (word wrap indicator),
    // viewportColumn = floor((contentWidth - scrollbar - 2) / charWidth).
    const viewportColumn = Math.max(1, Math.floor((viewport - 14 - 2) / charWidth) - 1);
    let budget = o.wordWrap === 'wordWrapColumn' || o.wordWrap === 'bounded'
      ? (o.wordWrapColumn || 80)
      : viewportColumn;
    if (o.wordWrap === 'bounded') budget = Math.min(budget, viewportColumn);
    budget = Math.max(1, budget);
    if (text.length <= budget) return [[0, text.length]];
    const segments = [];
    let start = 0;
    while (text.length - start > budget) {
      const hard = start + budget;
      let brk = hard;
      for (let i = hard; i > start + 1; i--) {
        if (' \t,.;:!?)]}/\\-'.includes(text[i - 1])) { brk = i; break; }
      }
      segments.push([start, brk]);
      start = brk;
    }
    segments.push([start, text.length]);
    return segments;
  }

  // `force` is an internal request from the decorations or tokens frame: it renders unless everything the render
  // reads is as it was at the last one. `bypass` is the public `render(true)`, which redraws regardless.
  #render(force = false, bypass = false) {
    if (this.#disposed || !this.#rustView) return;
    const selections = this.#model ? this.#core.getSelections() : [];
    if (this.#model && !bypass) {
      // One edit typically requests several renders (content, selections, reveal), and the frame after it one
      // more for the decorations and tokens: skip a render whose observable state is identical to the last.
      // The key holds everything the render below reads: the text and token versions, the decorations cache
      // version, the scroll and viewport, the selections, the theme, and the options it consults.
      const o = this.#options;
      const key = [
        this.#model.getVersionId(), this.#model.core.tokenEpoch(),
        this.#decorationsVersion, this.#decorationsWindow,
        this.#scroller.scrollTop, this.#scroller.scrollLeft,
        this.#scroller.clientHeight, this.#scroller.clientWidth,
        this.hasTextFocus(), this.#themeVersion, this.#themeInfo?.base, this.#tabSize,
        JSON.stringify(selections),
        JSON.stringify([
          o.fontSize, o.lineHeight, o.lineNumbers, o.wordWrap, o.wordWrapColumn, o.renderWhitespace,
          o.glyphMargin, o.minimap, o.folding, o.showFoldingControls, o.cursorStyle, o.cursorBlinking,
          o.fontFamily, o.letterSpacing, o.ariaLabel, o.readOnly, o.domReadOnly, o.stickyScroll,
          o.contextMenu, o.scrollBeyondLastLine,
        ]),
      ].join('|');
      if (key === this.#lastRenderKey) {
        // A decorations read may still be owed; it schedules the shared frame if so.
        this.#readDecorations();
        return;
      }
      this.#lastRenderKey = key;
    } else if (bypass) {
      this.#lastRenderKey = "";
    }
    const count = this.#model ? this.#core.getLineCount() : 0;
    const lh = this.#lineHeight();
    const viewportHeight = this.#scroller?.clientHeight || 600;
    const height = count * lh + heightBeyondLastLine({ ...this.#options, lineHeight: lh }, viewportHeight);
    if (height !== this.#contentHeight) {
      this.#contentHeight = height;
      this.#scrollTo(this.#wantedScrollTop);
    }
    const { first, last } = count ? this.#windowFor(count, this.#scroller.scrollTop) : { first: 1, last: 0 };
    this.#first = first;
    this.#last = last;

    // Decorations are read asynchronously (see #readDecorations): reading
    // them synchronously here would flush decoration-change events at the
    // wrong time relative to model/editor events.
    const decorations = this.#decorationsCache.filter(
      (d) => d.range.endLineNumber >= first && d.range.startLineNumber <= last);
    const byLine = new Map();
    for (const d of decorations) {
      for (let ln = d.range.startLineNumber; ln <= d.range.endLineNumber; ln++) {
        if (!byLine.has(ln)) byLine.set(ln, []);
        byLine.get(ln).push(d);
      }
    }
    const currentLine = selections[0]?.positionLineNumber;
    const colorMap = currentThemeInfo().colorMap;
    const lines = [];
    const texts = [];
    let maxWidth = 0;
    for (let n = first; n <= last; n++) {
      const text = this.#core.getLineContent(n);
      maxWidth = Math.max(maxWidth, text.length);
      const raw = this.#model ? this.#model.core.currentEncodedLineTokens(n) : null;
      // The spans are a pure function of the encoded tokens, the line length and the colour map, so a line
      // whose tokens did not change reuses the spans of the last render.
      const cachedSpans = this.#spanCache.get(n);
      let spans;
      if (cachedSpans && cachedSpans.textLength === text.length && cachedSpans.colorMap === colorMap
        && cachedSpans.raw.length === (raw?.length || 0)
        && cachedSpans.raw.every((value, i) => value === raw[i])) {
        spans = cachedSpans.spans;
      } else {
        spans = [];
        if (raw?.length) {
          for (let i = 0; i + 1 < raw.length; i += 2) {
            const metadata = raw[i + 1];
            const fontStyle = (metadata >> 11) & 0xf;
            const cls = `mtk${(metadata >> 15) & 0x1ff}`
              + (fontStyle & 1 ? ' mtki' : '') + (fontStyle & 2 ? ' mtkb' : '')
              + (fontStyle & 4 ? ' mtku' : '') + (fontStyle & 8 ? ' mtks' : '');
            const bgIndex = (metadata >> 24) & 0xff;
            spans.push([Math.min(raw[i], text.length), cls, bgIndex !== 2 ? (colorMap[bgIndex] || '') : '']);
          }
        }
        if (this.#spanCache.size > 1000) this.#spanCache.clear();
        this.#spanCache.set(n, { raw: raw || [], textLength: text.length, colorMap, spans });
      }
      const lineClasses = [];
      const marginClasses = [];
      const glyphClasses = [];
      const linesDecorationsClasses = [];
      const inline = [];
      for (const d of byLine.get(n) || []) {
        const opts = d.options;
        if (opts.className) lineClasses.push(opts.className);
        if (opts.glyphMarginClassName) glyphClasses.push(opts.glyphMarginClassName);
        if (opts.linesDecorationsClassName) linesDecorationsClasses.push(opts.linesDecorationsClassName);
        if (opts.inlineClassName) {
          inline.push([
            d.range.startLineNumber === n ? d.range.startColumn - 1 : 0,
            d.range.endLineNumber === n ? d.range.endColumn - 1 : text.length,
            opts.inlineClassName,
          ]);
        }
        if (opts.beforeContentClassName) inline.push([d.range.startColumn - 1, d.range.startColumn - 1, opts.beforeContentClassName]);
        if (opts.afterContentClassName) inline.push([d.range.endColumn - 1, d.range.endColumn - 1, opts.afterContentClassName]);
      }
      const segments = this.#wrapSegments(text);
      segments.forEach(([segStart, segEnd], segIndex) => {
        lines.push({
          n,
          spans: spans.filter(([end]) => end > segStart).map(([end, cls, bg]) => [Math.min(end, segEnd) - segStart, cls, bg]),
          lineClasses, marginClasses, glyphClasses, linesDecorationsClasses,
          indent: (text.match(/^[ \t]*/)[0].replace(/\t/g, ' '.repeat(this.#tabSize || 4))).length,
          inline: inline.map(([a, b, cls]) => [Math.max(0, a - segStart), Math.max(0, b - segStart), cls]),
          current: n === currentLine,
          continuation: segIndex > 0,
        });
        texts.push(text.slice(segStart, segEnd));
      });
    }

    const info = this.#themeInfo || currentThemeInfo();
    const colors = new Map(info.colors);
    const o = this.#options;
    const stickyLines = [];
    if (o.stickyScroll?.enabled !== false && this.#model && first > 1) {
      // Enclosing lines: walk up collecting strictly decreasing indents.
      let minIndent = Infinity;
      for (let n = first - 1; n >= 1 && stickyLines.length < 5; n--) {
        const text = this.#core.getLineContent(n);
        if (!text.trim()) continue;
        const indent = text.match(/^[ \t]*/)[0].length;
        if (indent < minIndent) { stickyLines.unshift(n); minIndent = indent; }
        if (indent === 0) break;
      }
    }
    this.#rustView.render(JSON.stringify({
      lines,
      firstLine: first,
      lineCount: count,
      lineHeight: lh,
      contentHeight: height,
      contentWidth: maxWidth * (o.fontSize || 14) * 0.6 + 50,
      scrollTop: this.#scroller.scrollTop,
      scrollLeft: this.#scroller.scrollLeft,
      selections: selections.map((s) => [s.startLineNumber, s.startColumn, s.endLineNumber, s.endColumn, s.positionLineNumber, s.positionColumn]),
      focused: this.hasTextFocus(),
      lineNumbers: typeof o.lineNumbers === 'string' ? o.lineNumbers : 'on',
      glyphMargin: o.glyphMargin !== false,
      // Lane count from the rendered window's decorations only: reading
      // all decorations here would flush decoration-change events early.
      glyphLanes: o.glyphMargin !== false
        && decorations.some((d) => d.options?.glyphMarginClassName) ? 1 : 0,
      folding: o.folding !== false && o.showFoldingControls !== 'never',
      minimap: o.minimap?.enabled !== false,
      renderWhitespace: o.renderWhitespace || 'selection',
      cursorStyle: o.cursorStyle || 'line',
      cursorBlinking: o.cursorBlinking || 'blink',
      themeBase: info.base,
      background: colors.get('editor.background') || '',
      foreground: colors.get('editor.foreground') || '',
      fontFamily: o.fontFamily,
      fontSize: o.fontSize || 14,
      letterSpacing: o.letterSpacing || 0,
      tabSize: this.#tabSize || o.tabSize || 4,
      ariaLabel: o.ariaLabel || 'Editor content',
      readOnly: !!o.readOnly,
      domReadOnly: !!o.domReadOnly,
      stickyLines,
      contextMenu: o.contextmenu !== false,
    }), texts);
    this.#readDecorations();
  }

  #readDecorations() {
    if (!this.#model) return;
    const windowKey = `${this.#first}-${this.#last}`;
    if (!this.#decorationsDirty && this.#decorationsWindow === windowKey) return;
    this.#frameReadsDecorations = true;
    this.#scheduleFrame();
  }

  // The one animation frame after an edit, a decorations change or new tokens: it reads the decorations when
  // they are owed and renders once. A keystroke used to queue a decorations frame and a tokens frame, each
  // rebuilding the whole window, on top of the synchronous content render.
  #scheduleFrame() {
    if (this.#frame) return;
    this.#frame = requestAnimationFrame(() => {
      this.#frame = 0;
      const readsDecorations = this.#frameReadsDecorations;
      this.#frameReadsDecorations = false;
      if (!this.#model || this.#disposed) return;
      const windowKey = `${this.#first}-${this.#last}`;
      if (readsDecorations || this.#decorationsDirty || this.#decorationsWindow !== windowKey) {
        this.#updateViewportStart();
        this.#decorationsCache = this.#model.getLinesDecorations(this.#first, this.#last, this.#id);
        this.#decorationsWindow = windowKey;
        this.#decorationsDirty = false;
        this.#decorationsVersion++;
      }
      this.#render(true);
    });
  }

  #windowFor(count, scrollTop) {
    const lh = this.#lineHeight();
    const viewport = this.#scroller.clientHeight || 600;
    const O = StandaloneEditor.OVERSCAN;
    const first = Math.max(1, Math.floor(scrollTop / lh) + 1 - O);
    const last = Math.min(count, Math.ceil((scrollTop + viewport) / lh) + O);
    return { first: Math.min(first, count), last: Math.max(last, Math.min(first, count)) };
  }

  #syncWindow(force = false) {
    if (this.#disposed) return;
    if (force) { this.#render(); return; }
    const count = this.#model ? this.#core.getLineCount() : 0;
    const lh = this.#lineHeight();
    const top = this.#scroller.scrollTop;
    const visFirst = Math.floor(top / lh) + 1;
    const visLast = Math.ceil((top + (this.#scroller.clientHeight || 600)) / lh);
    const M = StandaloneEditor.SCROLL_MARGIN;
    const covered =
      (this.#first === 1 || this.#first <= visFirst - M) &&
      (this.#last === count || this.#last >= visLast + M);
    if (!covered) this.#render();
    else this.#renderSelections();
  }

  #renderSelections() {
    // Selections/cursors are painted by the Rust view as part of render;
    // a selections-only change re-renders the current window.
    if (!this.#disposed && this.#rustView) this.#render();
  }

  #caretBox(lineNumber, column) {
    const box = this.#rustView?.caretBox(lineNumber, column);
    if (!box) return null;
    const content = this.#root.querySelector('.lines-content').getBoundingClientRect();
    return { left: content.left + box.left, top: content.top + box.top, bottom: content.top + box.top + box.height, right: content.left + box.left + 2 };
  }

  // -- Input ----------------------------------------------------------------

  #run(fn, source, reason = CursorChangeReason.NotSet) {
    if (!this.#model) return false;
    try {
      this.#act(source, reason, fn);
    } catch (err) {
      if (this.#options.readOnly) return false;
      throw err;
    }
    this.#renderSelections();
    if (this.#hasActed) this.#revealCursors(source);
    return true;
  }

  #move(id, select, source) {
    if (!this.#model) return undefined;
    this.#act(source, CursorChangeReason.Explicit, () => this.#core.runCursorCommand(id, select));
    this.#renderSelections();
    if (id !== 'editor.action.selectAll') this.#revealCursors(source);
    return true;
  }

  #onMouseDown(e) {
    if (e.button !== 0) return undefined;
    if (!this.#model) return undefined;
    this.focus();
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos) return undefined;
    if (pos.target === 'margin') {
      this.#select(pos.lineNumber, 1, pos.lineNumber + 1 > this.#core.getLineCount() ? pos.lineNumber : pos.lineNumber + 1, 1);
      this.#dragAnchor = { lineNumber: pos.lineNumber, column: 1 };
      return true;
    }
    if (e.detail === 3) {
      const max = this.#core.getLineMaxColumn(pos.lineNumber);
      this.#select(pos.lineNumber, 1, pos.lineNumber, max);
      this.#dragAnchor = null;
      return true;
    }
    if (e.detail === 2) {
      const word = this.#model.getWordAtPosition(pos);
      const [start, end] = word ? [word.startColumn, word.endColumn] : [pos.column, pos.column];
      this.#select(pos.lineNumber, start, pos.lineNumber, end);
      this.#dragAnchor = null;
      return true;
    }
    if (e.alt && !e.shift) {
      // Multi-cursor modifier (Alt by default): add a cursor.
      const sels = this.getSelections();
      sels.push(new Selection(pos.lineNumber, pos.column, pos.lineNumber, pos.column));
      this.setSelections(sels, 'mouse', CursorChangeReason.Explicit);
      this.#dragAnchor = null;
      return true;
    }
    if (e.shift) {
      const cur = this.#primary();
      this.#dragAnchor = { lineNumber: cur.selectionStartLineNumber, column: cur.selectionStartColumn };
    } else {
      this.#dragAnchor = pos;
    }
    this.#select(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column);
    return true;
  }

  #select(...ends) {
    this.setSelections([new Selection(...ends)], 'mouse', CursorChangeReason.Explicit);
  }

  #onMouseMove(e) {
    if (!this.#dragAnchor || !this.#model) return undefined;
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos) return undefined;
    this.#select(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column);
    return undefined;
  }

  #positionFromPoint(x, y) {
    const pos = this.#rustView?.positionFromPoint(x, y);
    if (!pos) return null;
    const count = this.#core.getLineCount();
    const lineNumber = Math.min(count, Math.max(1, pos.lineNumber));
    const column = Math.min(this.#core.getLineMaxColumn(lineNumber), Math.max(1, pos.column));
    const result = new Position(lineNumber, column);
    result.target = pos.target;
    return result;
  }

  #onKeyDown(e) {
    if (e.composing) return false;
    const mod = e.ctrl || e.meta;
    const shift = e.shift;
    // Registered commands / keybindings first.
    const binding = keybindingFor(e);
    if (binding && this.#commands?.has(binding)) {
      this.#commands.get(binding)(this);
      return true;
    }
    if (mod && !e.alt) {
      switch (e.key.toLowerCase()) {
        case 'z': shift ? this.redo() : this.undo(); return true;
        case 'y': this.redo(); return true;
        case 'a': this.#move('editor.action.selectAll', false, 'keyboard'); return true;
        case 'home': this.#move('cursorTop', shift, 'keyboard'); return true;
        case 'end': this.#move('cursorBottom', shift, 'keyboard'); return true;
        case 'arrowleft': this.trigger('keyboard', shift ? 'cursorWordStartLeftSelect' : 'cursorWordStartLeft'); return true;
        case 'arrowright': this.trigger('keyboard', shift ? 'cursorWordEndRightSelect' : 'cursorWordEndRight'); return true;
        case 'arrowup': this.trigger('keyboard', 'editor.action.moveLinesUpAction'); return true;
        case 'arrowdown': this.trigger('keyboard', 'editor.action.moveLinesDownAction'); return true;
        case '/': this.trigger('keyboard', 'editor.action.commentLine'); return true;
        case 'd': this.trigger('keyboard', 'editor.action.addSelectionToNextFindMatch'); return true;
        case 'x': case 'c': case 'v': return false; // clipboard events handle these
        default: return false;
      }
    }
    if (e.alt && !mod) {
      switch (e.key) {
        case 'ArrowUp': this.trigger('keyboard', 'editor.action.moveLinesUpAction'); return true;
        case 'ArrowDown': this.trigger('keyboard', 'editor.action.moveLinesDownAction'); return true;
        case 'ArrowLeft': this.trigger('keyboard', 'cursorWordStartLeft'); return true;
        case 'ArrowRight': this.trigger('keyboard', 'cursorWordEndRight'); return true;
        default: return false;
      }
    }
    if (MOVEMENT_BY_KEY[e.key]) {
      this.#move(MOVEMENT_BY_KEY[e.key], shift, 'keyboard');
      return true;
    }
    switch (e.key) {
      case 'Enter':
        this.#run(() => this.#core.typeKeyboard('\n'), 'keyboard');
        return true;
      case 'Tab':
        if (!this.#options.readOnly) {
          this.#run(() => (shift ? this.#core.outdent() : this.#core.tab()), shift ? 'outdent' : 'tab');
        }
        return true;
      case 'Backspace':
        this.#run(() => this.#core.deleteLeft(), 'deleteLeft');
        return true;
      case 'Delete':
        this.#run(() => this.#core.deleteRight(), 'deleteRight');
        return true;
      case 'PageUp':
        this.trigger('keyboard', shift ? 'cursorPageUpSelect' : 'cursorPageUp');
        return true;
      case 'PageDown':
        this.trigger('keyboard', shift ? 'cursorPageDownSelect' : 'cursorPageDown');
        return true;
      case 'Escape':
        this.trigger('keyboard', 'cancelSelection');
        return true;
      default:
        return false;
    }
  }

  #onInput(text) {
    if (this.#composedLength !== null) return undefined;
    if (text) this.#run(() => this.#core.typeKeyboard(text), 'keyboard');
    return undefined;
  }

  #onCompositionStart() {
    const open = this.#composedLength !== null;
    this.#composedLength = 0;
    if (!open) this.trigger('keyboard', 'compositionStart');
    return undefined;
  }

  #onCompositionUpdate(e) {
    if (this.#composedLength === null) return undefined;
    const text = e.data ?? '';
    const previous = this.#composedLength;
    this.#composedLength = text.length;
    if (previous) this.#compositionType(text, previous, 0, 0, 'keyboard');
    else if (text) this.#run(() => this.#core.typeKeyboard(text), 'keyboard');
    return undefined;
  }

  #onCompositionEnd(e) {
    if (this.#composedLength === null) return undefined;
    this.#onCompositionUpdate(e);
    this.#endComposition();
    return undefined;
  }

  #endComposition() {
    this.#composedLength = null;
    this.trigger('keyboard', 'compositionEnd');
  }

  /** Copy payload for the Rust view to write to the clipboard. */
  #copyData() {
    const { text, ...copied } = this.#core.getCopyData(IS_WINDOWS);
    const metadata = { version: 1, id: crypto.randomUUID?.() ?? String(Math.random()), ...copied, mode: null };
    lastCopy = { text: IS_FIREFOX ? text.replace(/\r\n/g, '\n') : text, metadata };
    let html = '';
    if (this.#options.copyWithSyntaxHighlighting !== false && this.#model) {
      html = this.#copyHtml(text);
    }
    return { text, html, metadata: JSON.stringify(metadata) };
  }

  /** `copyWithSyntaxHighlighting`: Monaco's HTML copy format. */
  #copyHtml(text) {
    const info = currentThemeInfo();
    const colors = new Map(info.colors);
    const fg = colors.get('editor.foreground') || '#d4d4d4';
    const bg = colors.get('editor.background') || '#1e1e1e';
    const o = this.#options;
    const sel = this.getSelection();
    const lines = [];
    for (let ln = sel.startLineNumber; ln <= sel.endLineNumber; ln++) {
      lines.push(colorizeModelLine(this.#model, ln, { tabSize: this.#tabSize || 4 }));
    }
    const body = lines.length ? lines.join('<br>') : escapeHtml(text).replace(/\n/g, '<br>');
    return `<div style="color: ${fg};background-color: ${bg};font-family: ${o.fontFamily};font-weight: normal;font-size: ${o.fontSize || 14}px;line-height: ${this.#lineHeight()}px;white-space: pre;">${body}</div>`;
  }

  #onPaste(e) {
    const text = e.text;
    if (!text) return undefined;
    let metadata = null;
    try { metadata = JSON.parse(e.metadata); } catch { /* not from an editor */ }
    if (!metadata && lastCopy?.text === text) metadata = lastCopy.metadata;
    const { isBlock, isFromEmptySelection, multicursorText } = metadata ?? {};
    const pasteOnNewLine = this.#options.emptySelectionClipboard !== false && !!isFromEmptySelection;
    this.#paste({ text, isBlock, pasteOnNewLine, multicursorText }, 'keyboard');
    this.#emitters.paste?.fire?.({ range: this.getSelection(), languageId: this.#model?.getLanguageId?.() ?? null, clipboardEvent: null });
    return undefined;
  }

}

/**
 * Creates an editor inside `container`. Mirrors `monaco.editor.create`, but
 * requires `ready()` to have resolved first, because WebAssembly loads asynchronously.
 */
export function create(container, options) {
  return new StandaloneEditor(container, options);
}

/** A `monaco`-shaped namespace, so `import { monaco } from './rustaco.js'` reads like Monaco. */
export const monaco = {
  editor: {
    create,
    getEditors: () => [...editors],
    onDidCreateEditor: (listener) => editorAdded.event((editor) => listener(editor)),
    ...modelApi,
    defineTheme,
    setTheme,
    remeasureFonts: () => { for (const editor of editors) editor.render(true); },
    addCommand: (descriptor) => { globalCommands.set(descriptor.id, descriptor); return { dispose: () => globalCommands.delete(descriptor.id) }; },
    addEditorAction: (descriptor) => { globalActions.push(descriptor); for (const editor of editors) editor.addAction(descriptor); return { dispose: () => { const i = globalActions.indexOf(descriptor); if (i >= 0) globalActions.splice(i, 1); } }; },
    addKeybindingRule: (rule) => { if (rule.keybinding) keybindings.set(rule.keybinding, rule.command); },
    addKeybindingRules: (rules) => { for (const rule of rules) if (rule.keybinding) keybindings.set(rule.keybinding, rule.command); },
    registerCommand: (id, handler) => { globalCommands.set(id, handler); return { dispose: () => globalCommands.delete(id) }; },
    registerLinkOpener: (opener) => { linkOpeners.push(opener); return { dispose: () => { const i = linkOpeners.indexOf(opener); if (i >= 0) linkOpeners.splice(i, 1); } }; },
    registerEditorOpener: (opener) => { editorOpeners.push(opener); return { dispose: () => { const i = editorOpeners.indexOf(opener); if (i >= 0) editorOpeners.splice(i, 1); } }; },
    createDiffEditor: () => { throw new Error('Diff editor is deferred to milestone 8'); },
    createMultiFileDiffEditor: () => { throw new Error('Diff editor is deferred to milestone 8'); },
    getDiffEditors: () => [],
    onDidCreateDiffEditor: () => ({ dispose() {} }),
    createWebWorker: () => { throw new Error('Web workers are milestone 8'); },
    EditorOption,
    EditorOptions,
    ConfigurationChangedEvent,
    ApplyUpdateResult,
    ScrollbarVisibility: enums.ScrollbarVisibility,
    AccessibilitySupport: enums.AccessibilitySupport,
    TextEditorCursorBlinkingStyle: enums.TextEditorCursorBlinkingStyle,
    TextEditorCursorStyle: enums.TextEditorCursorStyle,
    RenderMinimap: enums.RenderMinimap,
    ShowLightbulbIconMode: enums.ShowLightbulbIconMode,
    RenderLineNumbersType: enums.RenderLineNumbersType,
    WrappingIndent: enums.WrappingIndent,
    ScrollType: enums.ScrollType,
    MouseTargetType: enums.MouseTargetType,
    ContentWidgetPositionPreference: enums.ContentWidgetPositionPreference,
    OverlayWidgetPositionPreference: enums.OverlayWidgetPositionPreference,
    EditorAutoIndentStrategy: enums.EditorAutoIndentStrategy,
    tokenize: (text, languageId) => monarchTokenize(String(languageId), String(text))
      .map((line) => line.map((t) => new Token(t.offset, t.type, t.language))),
    colorize,
    colorizeElement,
    colorizeModelLine,
    CursorChangeReason,
    DefaultEndOfLine: enums.DefaultEndOfLine,
    EndOfLinePreference: enums.EndOfLinePreference,
    EndOfLineSequence: enums.EndOfLineSequence,
    GlyphMarginLane: enums.GlyphMarginLane,
    InjectedTextCursorStops: enums.InjectedTextCursorStops,
    MinimapPosition: enums.MinimapPosition,
    MinimapSectionHeaderStyle: enums.MinimapSectionHeaderStyle,
    OverviewRulerLane: enums.OverviewRulerLane,
    PositionAffinity: enums.PositionAffinity,
    TextDirection: enums.TextDirection,
    TrackedRangeStickiness: enums.TrackedRangeStickiness,
    TextModelResolvedOptions,
    FindMatch,
    EditorType: { ICodeEditor: 'vs.editor.ICodeEditor', IDiffEditor: 'vs.editor.IDiffEditor' },
  },
  CancellationTokenSource,
  Emitter,
  KeyCode,
  KeyMod,
  MarkerSeverity: enums.MarkerSeverity,
  MarkerTag: enums.MarkerTag,
  Position,
  Range,
  Selection,
  SelectionDirection: enums.SelectionDirection,
  Token,
  Uri: URI,
};
