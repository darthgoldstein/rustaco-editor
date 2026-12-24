// Browser layer for Rustaco. Rust owns the document, cursors and history;
// this module owns the DOM, keyboard/mouse input, and the events of the editor.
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
import init, { RustacoEditor as Core, languageOfMimeType, monarchTokenize } from './pkg/rustaco_wasm.js';
import { heightBeyondLastLine, RevealType, scrollTopToReveal } from './reveal.js';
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
  #content;
  #linesEl;
  #overlay;
  #input;
  #lineEls = [];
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
  #resizeObserver = null;
  #highlightTimer = undefined;
  #themeRegistration = null;
  #themeListener = null;
  #highlights = false;
  static OVERSCAN = 30;
  static SCROLL_MARGIN = 6;

  constructor(container, options = {}) {
    if (!initPromise) {
      throw new Error('Rustaco: call `await ready()` before creating an editor');
    }
    this.#options = {
      readOnly: false,
      fontSize: 14,
      lineHeight: 20,
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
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
      this.#applyTheme(info);
      this.#tokenizedLines = '';
      this.#render();
      this.#renderSelections();
      this.#visibleLinesChanged();
    });
    this.#applyOptions();
    this.#bindEvents();
    editors.add(this);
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
    listen(model.onDidChangeDecorations, 'decorations');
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
      this.#render();
      this.#renderSelections();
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
    this.#trackViewportStart(first, this.#scroller.scrollTop - (first - 1) * this.#options.lineHeight);
  }

  /** When somebody else edits the text, an editor without the focus keeps showing the same lines. */
  #recoverViewport(focused) {
    const { id, delta, isValid } = this.#viewportStart;
    this.#viewportStart.isValid = false;
    if (focused || !isValid || this.#model.getAttachedEditorCount() < 2) return;
    const range = this.#model.core.getDecorationRange(id);
    if (range) this.#scrollTo((range[0] - 1) * this.#options.lineHeight + delta);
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
    const lineHeight = this.#options.lineHeight;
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
    return this.#model.deltaDecorations(oldIds, decorations, this.#id);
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
    this.#syncWindow(true);
  }

  getOption(name) {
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
    this.#root.remove();
  }

  // -- Internals --------------------------------------------------------------

  #assertAlive() {
    if (this.#disposed) throw new Error('Rustaco: editor has been disposed');
  }

  #primary() {
    return Selection.liftSelection(this.#core.getSelections()[0]);
  }

  #buildDom(container) {
    const root = document.createElement('div');
    root.className = 'rustaco-editor monaco-editor showUnused showDeprecated';
    root.style.cssText =
      'position:relative;overflow:hidden;width:100%;height:100%;display:flex;flex-direction:column;';

    const scroller = document.createElement('div');
    scroller.className = 'rustaco-scroller';
    scroller.style.cssText = 'position:relative;flex:1;overflow:auto;';

    const content = document.createElement('div');
    content.className = 'rustaco-content';
    content.style.cssText = 'position:relative;min-width:100%;';

    // Height is set in #render() to the full document height; this element holds
    // only the rendered window, offset by its top.
    const lines = document.createElement('div');
    lines.className = 'rustaco-lines';
    lines.style.cssText = 'position:absolute;left:0;right:0;top:0;white-space:pre;';

    const overlay = document.createElement('div');
    overlay.className = 'rustaco-overlay';
    overlay.style.cssText = 'position:absolute;inset:0;pointer-events:none;';

    const input = document.createElement('textarea');
    input.className = 'rustaco-input';
    input.setAttribute('autocapitalize', 'off');
    input.setAttribute('autocomplete', 'off');
    input.setAttribute('autocorrect', 'off');
    input.setAttribute('spellcheck', 'false');
    input.setAttribute('aria-label', 'Editor content');
    input.setAttribute('aria-multiline', 'true');
    input.setAttribute('role', 'textbox');
    input.style.cssText =
      'position:absolute;top:0;left:0;width:1px;height:1px;opacity:0;padding:0;border:0;resize:none;outline:none;overflow:hidden;';

    content.append(lines, overlay);
    scroller.append(content);
    root.append(scroller, input);
    container.append(root);

    this.#root = root;
    this.#scroller = scroller;
    this.#content = content;
    this.#linesEl = lines;
    this.#overlay = overlay;
    this.#input = input;
    this.#injectStyles();
  }

  #injectStyles() {
    if (document.getElementById('rustaco-styles')) return;
    const style = document.createElement('style');
    style.id = 'rustaco-styles';
    style.textContent = `
      .rustaco-line { white-space: pre; }
      .rustaco-selection { position:absolute; background: var(--vscode-editor-selectionBackground, rgba(38,79,120,.55)); }
      .rustaco-cursor { position:absolute; width:2px; background: var(--vscode-editorCursor-foreground, #aeafad); animation: rustaco-blink 1.06s step-end infinite; }
      @keyframes rustaco-blink { 50% { opacity: 0; } }
    `;
    document.head.append(style);
  }

  /** The theme on this editor: the selector class of its base, and the editor colours. */
  #applyTheme(info) {
    for (const base of ['vs', 'vs-dark', 'hc-black', 'hc-light']) {
      this.#root.classList.toggle(base, base === info.base);
    }
    const colors = new Map(info.colors);
    this.#root.style.background = colors.get('editor.background') || '';
    this.#root.style.color = colors.get('editor.foreground') || '';
  }

  #applyOptions() {
    const o = this.#options;
    for (const name of CORE_OPTIONS) {
      if (o[name] !== undefined) this.#core[`set${name[0].toUpperCase()}${name.slice(1)}`](o[name]);
    }
    this.#root.style.fontFamily = o.fontFamily;
    this.#root.style.fontSize = `${o.fontSize}px`;
    this.#root.style.lineHeight = `${o.lineHeight}px`;
    this.#applyTabSize();
    this.#input.readOnly = !!(o.readOnly && o.domReadOnly);
  }

  /** The model's tab size, which its text or a command may have changed, sets the width of a tab. */
  #applyTabSize() {
    const { tabSize } = this.#core.getModelOptions();
    this.#root.style.tabSize = String(tabSize);
    this.#linesEl.style.tabSize = String(tabSize);
  }

  #bindEvents() {
    const listen = (target, type, handler, opts) => {
      target.addEventListener(type, handler, opts);
      this.#listenerCleanup.push(() => target.removeEventListener(type, handler, opts));
    };

    for (const type of ['keydown', 'mousedown', 'mousemove', 'mouseup', 'wheel', 'contextmenu']) {
      listen(this.#root, type, () => {
        this.#core.contributionsReady();
        this.#model?.flushEvents();
      }, { capture: true, passive: true });
    }
    listen(this.#input, 'focus', () => { this.#root.classList.add('focused'); this.#core.textFocused(); });
    listen(this.#input, 'blur', () => {
      this.#root.classList.remove('focused');
      this.#core.textBlurred();
      // Without a `compositionend`, the composition ends here.
      if (this.#composedLength !== null) this.#endComposition();
    });
    listen(this.#content, 'mousedown', (e) => this.#onMouseDown(e));
    const onMove = (e) => this.#onMouseMove(e);
    const onUp = () => {
      this.#dragAnchor = null;
    };
    listen(window, 'mousemove', onMove);
    listen(window, 'mouseup', onUp);

    // Scroll and resize update the rendered window. Scroll is coalesced to one frame.
    listen(this.#scroller, 'scroll', () => {
      this.#scrolled();
      if (this.#scrollPending) return;
      this.#scrollPending = true;
      requestAnimationFrame(() => {
        this.#scrollPending = false;
        this.#syncWindow();
        this.#updateViewportStart();
      });
    });
    this.#resizeObserver = new ResizeObserver(() => this.#syncWindow(true));
    this.#resizeObserver.observe(this.#scroller);

    listen(this.#input, 'keydown', (e) => this.#onKeyDown(e));
    listen(this.#input, 'input', (e) => this.#onInput(e));
    listen(this.#input, 'compositionstart', () => this.#onCompositionStart());
    listen(this.#input, 'compositionupdate', (e) => this.#onCompositionUpdate(e));
    listen(this.#input, 'compositionend', (e) => this.#onCompositionEnd(e));
    listen(this.#input, 'copy', (e) => this.#onCopy(e));
    listen(this.#input, 'cut', (e) => this.#onCut(e));
    listen(this.#input, 'paste', (e) => this.#onPaste(e));
  }

  // -- Rendering --------------------------------------------------------------

  /** Rebuilds the DOM for the current window of lines and sizes the scroll height. */
  #render() {
    if (this.#disposed) return;
    const count = this.#core.getLineCount();
    const lh = this.#options.lineHeight;
    const height = count * lh + heightBeyondLastLine(this.#options, this.#scroller.clientHeight);
    if (height !== this.#contentHeight) {
      this.#contentHeight = height;
      this.#content.style.height = `${height}px`;
      this.#scrollTo(this.#wantedScrollTop);
    }
    const { first, last } = this.#windowFor(count, this.#scroller.scrollTop);

    this.#linesEl.style.top = `${(first - 1) * lh}px`;

    const frag = document.createDocumentFragment();
    this.#lineEls = [];
    for (let n = first; n <= last; n++) {
      const el = document.createElement('div');
      el.className = 'rustaco-line';
      el.dataset.line = String(n);
      el.style.height = `${lh}px`;
      const text = this.#core.getLineContent(n);
      if (text) this.#appendLineTokens(el, n, text);
      frag.append(el);
      this.#lineEls.push(el);
    }
    this.#linesEl.replaceChildren(frag);
    this.#first = first;
    this.#last = last;
    this.#readDecorations();
  }

  /** Draws a line as token spans of the theme's classes, from the model's encoded tokens as they are now. */
  #appendLineTokens(el, lineNumber, text) {
    const raw = this.#model ? this.#model.core.currentEncodedLineTokens(lineNumber) : null;
    if (!raw?.length) {
      el.append(document.createTextNode(text));
      return;
    }
    const colorMap = currentThemeInfo().colorMap;
    let start = 0;
    for (let i = 0; i + 1 < raw.length; i += 2) {
      const end = Math.min(raw[i], text.length);
      const metadata = raw[i + 1];
      const span = document.createElement('span');
      const fontStyle = (metadata >> 11) & 0xf;
      span.className = `mtk${(metadata >> 15) & 0x1ff}`
        + (fontStyle & 1 ? ' mtki' : '') + (fontStyle & 2 ? ' mtkb' : '')
        + (fontStyle & 4 ? ' mtku' : '') + (fontStyle & 8 ? ' mtks' : '');
      const background = colorMap[(metadata >> 24) & 0xff];
      if (background && ((metadata >> 24) & 0xff) !== 2) span.style.backgroundColor = background;
      span.append(document.createTextNode(text.slice(start, end)));
      el.append(span);
      start = end;
      if (start >= text.length) break;
    }
    if (start < text.length) el.append(document.createTextNode(text.slice(start)));
  }

  /** Reads the decorations of the visible lines before the next frame, as Monaco does to draw them. */
  #readDecorations() {
    if (this.#frame || !this.#model) return;
    this.#frame = requestAnimationFrame(() => {
      this.#frame = 0;
      this.#updateViewportStart();
      this.#model?.getLinesDecorations(this.#first, this.#last, this.#id);
    });
  }

  /** The line range to render for a given scrollTop, including overscan. */
  #windowFor(count, scrollTop) {
    const lh = this.#options.lineHeight;
    const viewport = this.#scroller.clientHeight || 600;
    const O = StandaloneEditor.OVERSCAN;
    const first = Math.max(1, Math.floor(scrollTop / lh) + 1 - O);
    const last = Math.min(count, Math.ceil((scrollTop + viewport) / lh) + O);
    return { first: Math.min(first, count), last: Math.max(last, Math.min(first, count)) };
  }

  /**
   * Re-renders the window if the visible lines are close to its edge, and
   * redraws the overlay. Called on scroll, resize and reveal.
   */
  #syncWindow(force = false) {
    if (this.#disposed) return;
    const count = this.#core.getLineCount();
    const lh = this.#options.lineHeight;
    const top = this.#scroller.scrollTop;
    const visFirst = Math.floor(top / lh) + 1;
    const visLast = Math.ceil((top + (this.#scroller.clientHeight || 600)) / lh);
    const M = StandaloneEditor.SCROLL_MARGIN;
    const covered =
      (this.#first === 1 || this.#first <= visFirst - M) &&
      (this.#last === count || this.#last >= visLast + M);
    if (force || !covered || this.#lineEls.length === 0) this.#render();
    this.#renderSelections();
  }

  /** Element for a 1-based line if it is in the rendered window, else null. */
  #lineEl(lineNumber) {
    return lineNumber >= this.#first && lineNumber <= this.#last
      ? this.#lineEls[lineNumber - this.#first]
      : null;
  }

  #renderSelections() {
    if (this.#disposed) return;
    const base = this.#content.getBoundingClientRect();
    const nodes = [];
    const lineHeight = this.#options.lineHeight;

    for (const s of this.#core.getSelections()) {
      if (!(s.startLineNumber === s.endLineNumber && s.startColumn === s.endColumn)) {
        // Only lines in the rendered window can be measured; the rest are skipped.
        const visFrom = Math.max(s.startLineNumber, this.#first);
        const visTo = Math.min(s.endLineNumber, this.#last);
        for (let ln = visFrom; ln <= visTo; ln++) {
          const from = ln === s.startLineNumber ? s.startColumn : 1;
          const maxCol = this.#core.getLineMaxColumn(ln);
          const to = ln === s.endLineNumber ? s.endColumn : maxCol;
          for (const box of this.#selectionBoxes(ln, from, to, ln < s.endLineNumber)) {
            const div = document.createElement('div');
            div.className = 'rustaco-selection';
            div.style.left = `${box.left - base.left}px`;
            div.style.top = `${box.top - base.top}px`;
            div.style.width = `${box.width}px`;
            div.style.height = `${box.height || lineHeight}px`;
            nodes.push(div);
          }
        }
      }

      const caret = this.#caretBox(s.positionLineNumber, s.positionColumn);
      if (caret) {
        const div = document.createElement('div');
        div.className = 'rustaco-cursor';
        div.style.left = `${caret.left - base.left}px`;
        div.style.top = `${caret.top - base.top}px`;
        div.style.height = `${lineHeight}px`;
        nodes.push(div);
      }
    }
    this.#overlay.replaceChildren(...nodes);
  }

  #lineBox(lineNumber) {
    const el = this.#lineEl(lineNumber);
    return el ? el.getBoundingClientRect() : null;
  }

  /** The text node and offset of a 1-based column in a rendered line of token spans. */
  #textPosition(el, column) {
    let remaining = column - 1;
    let last = null;
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      last = node;
      if (remaining <= node.length) return [node, remaining];
      remaining -= node.length;
    }
    return last ? [last, last.length] : [null, 0];
  }

  /** Viewport box of the caret at a 1-based line and UTF-16 column. */
  #caretBox(lineNumber, column) {
    const el = this.#lineEl(lineNumber);
    if (!el) return null;
    const line = el.getBoundingClientRect();
    const [node, offset] = this.#textPosition(el, column);
    let left = line.left;
    if (node) {
      const r = document.createRange();
      r.setStart(node, offset);
      r.collapse(true);
      const rects = r.getClientRects();
      if (rects.length) left = rects[0].left;
    }
    return { left, top: line.top, bottom: line.bottom, right: left + 2 };
  }

  #selectionBoxes(lineNumber, fromCol, toCol, continuesToNextLine) {
    const el = this.#lineEl(lineNumber);
    if (!el) return [];
    const line = el.getBoundingClientRect();
    const [fromNode, fromOffset] = this.#textPosition(el, fromCol);
    if (!fromNode) {
      return [{ left: line.left, top: line.top, width: 6, height: line.height }];
    }
    const [toNode, toOffset] = this.#textPosition(el, Math.max(toCol, fromCol));
    const r = document.createRange();
    r.setStart(fromNode, fromOffset);
    r.setEnd(toNode, toOffset);
    const boxes = [...r.getClientRects()]
      .filter((rc) => rc.width > 0)
      .map((rc) => ({ left: rc.left, top: line.top, width: rc.width, height: line.height }));
    if (continuesToNextLine) {
      // Show the newline being selected, as Monaco does.
      const last = boxes[boxes.length - 1];
      const endLeft = last ? last.left + last.width : line.left;
      boxes.push({ left: endLeft, top: line.top, width: 6, height: line.height });
    }
    return boxes;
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
    if (e.button !== 0) return;
    e.preventDefault();
    if (!this.#model) return;
    this.focus();
    const pos = this.#positionFromPoint(e.clientX, e.clientY);
    if (!pos) return;

    if (e.detail === 2) {
      const word = this.#model.getWordAtPosition(pos);
      const [start, end] = word ? [word.startColumn, word.endColumn] : [pos.column, pos.column];
      this.#select(pos.lineNumber, start, pos.lineNumber, end);
      this.#dragAnchor = null;
      return;
    }

    if (e.shiftKey) {
      const cur = this.#primary();
      this.#dragAnchor = { lineNumber: cur.selectionStartLineNumber, column: cur.selectionStartColumn };
    } else {
      this.#dragAnchor = pos;
    }
    this.#select(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column);
  }

  #select(...ends) {
    this.setSelections([new Selection(...ends)], 'mouse', CursorChangeReason.Explicit);
  }

  #onMouseMove(e) {
    if (!this.#dragAnchor || !this.#model) return;
    const pos = this.#positionFromPoint(e.clientX, e.clientY);
    if (!pos) return;
    this.#select(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column);
  }

  /** Maps a viewport point to a document position using the browser's caret hit-testing. */
  #positionFromPoint(x, y) {
    let node = null;
    let offset = 0;
    if (document.caretPositionFromPoint) {
      const cp = document.caretPositionFromPoint(x, y);
      if (cp) {
        node = cp.offsetNode;
        offset = cp.offset;
      }
    } else if (document.caretRangeFromPoint) {
      const r = document.caretRangeFromPoint(x, y);
      if (r) {
        node = r.startContainer;
        offset = r.startOffset;
      }
    }

    const el = node ? (node.nodeType === Node.TEXT_NODE ? node.parentElement : node) : null;
    const lineEl = el?.closest?.('.rustaco-line');
    if (lineEl && this.#linesEl.contains(lineEl)) {
      const lineNumber = Number(lineEl.dataset.line);
      if (node.nodeType === Node.TEXT_NODE) {
        let column = offset + 1;
        const walker = document.createTreeWalker(lineEl, NodeFilter.SHOW_TEXT);
        for (let text = walker.nextNode(); text && text !== node; text = walker.nextNode()) {
          column += text.length;
        }
        return new Position(lineNumber, column);
      }
      return new Position(lineNumber, offset === 0 ? 1 : this.#core.getLineMaxColumn(lineNumber));
    }

    // Outside any rendered line (below the last line, or in a line not yet
    // rendered): compute the line from y directly, so this is O(1) in document size.
    const count = this.#core.getLineCount();
    const lh = this.#options.lineHeight;
    const contentTop = this.#content.getBoundingClientRect().top;
    const n = Math.min(count, Math.max(1, Math.floor((y - contentTop) / lh) + 1));
    const box = this.#lineBox(n);
    if (!box) return new Position(n, 1);
    return new Position(n, x > box.right ? this.#core.getLineMaxColumn(n) : 1);
  }

  #onKeyDown(e) {
    if (e.isComposing) return;
    const mod = e.ctrlKey || e.metaKey;
    const shift = e.shiftKey;
    let handled = true;

    if (mod && !e.altKey) {
      switch (e.key.toLowerCase()) {
        case 'z':
          shift ? this.redo() : this.undo();
          break;
        case 'y':
          this.redo();
          break;
        case 'a':
          this.#move('editor.action.selectAll', false, 'keyboard');
          break;
        case 'home':
          this.#move('cursorTop', shift, 'keyboard');
          break;
        case 'end':
          this.#move('cursorBottom', shift, 'keyboard');
          break;
        default:
          handled = false;
      }
    } else if (MOVEMENT_BY_KEY[e.key]) {
      this.#move(MOVEMENT_BY_KEY[e.key], shift, 'keyboard');
    } else {
      switch (e.key) {
        case 'Enter':
          this.#run(() => this.#core.typeKeyboard('\n'), 'keyboard');
          break;
        case 'Tab':
          // Monaco's Tab command indents, and Shift+Tab outdents, as its keybindings do.
          if (!this.#options.readOnly) {
            this.#run(() => (shift ? this.#core.outdent() : this.#core.tab()), shift ? 'outdent' : 'tab');
          }
          break;
        case 'Backspace':
          this.#run(() => this.#core.deleteLeft(), 'deleteLeft');
          break;
        case 'Delete':
          this.#run(() => this.#core.deleteRight(), 'deleteRight');
          break;
        default:
          handled = false;
      }
    }

    if (handled) e.preventDefault();
  }

  #onInput() {
    if (this.#composedLength !== null) return;
    const text = this.#input.value;
    this.#input.value = '';
    if (text) this.#run(() => this.#core.typeKeyboard(text), 'keyboard');
  }

  #onCompositionStart() {
    const open = this.#composedLength !== null;
    this.#composedLength = 0;
    if (!open) this.trigger('keyboard', 'compositionStart');
  }

  /** Puts the text of the input method into the document, in place of the text it had before. */
  #onCompositionUpdate(e) {
    if (this.#composedLength === null) return;
    const text = e.data ?? '';
    const previous = this.#composedLength;
    this.#composedLength = text.length;
    if (previous) this.#compositionType(text, previous, 0, 0, 'keyboard');
    else if (text) this.#run(() => this.#core.typeKeyboard(text), 'keyboard');
  }

  #onCompositionEnd(e) {
    if (this.#composedLength === null) return;
    this.#onCompositionUpdate(e);
    this.#endComposition();
  }

  #endComposition() {
    this.#composedLength = null;
    this.#input.value = '';
    this.trigger('keyboard', 'compositionEnd');
  }

  #onCopy(e) {
    const { text, ...copied } = this.#core.getCopyData(IS_WINDOWS);
    const metadata = { version: 1, id: crypto.randomUUID?.() ?? String(Math.random()), ...copied, mode: null };
    e.preventDefault();
    e.clipboardData?.setData('text/plain', text);
    e.clipboardData?.setData('vscode-editor-data', JSON.stringify(metadata));
    // Firefox pastes `\n` for a copied `\r\n`.
    lastCopy = { text: IS_FIREFOX ? text.replace(/\r\n/g, '\n') : text, metadata };
  }

  #onCut(e) {
    this.#onCopy(e);
    setTimeout(() => {
      if (!this.#disposed) this.trigger('keyboard', 'cut');
    });
  }

  #onPaste(e) {
    e.preventDefault();
    const text = e.clipboardData?.getData('text/plain');
    if (!text) return;
    const { isBlock, isFromEmptySelection, multicursorText } = clipboardMetadata(e.clipboardData, text) ?? {};
    const pasteOnNewLine = this.#options.emptySelectionClipboard !== false && !!isFromEmptySelection;
    this.#paste({ text, isBlock, pasteOnNewLine, multicursorText }, 'keyboard');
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
