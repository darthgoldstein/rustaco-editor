// Browser layer for Rustaco. Rust owns the document, cursors and history;
// this module owns the DOM, keyboard/mouse input, and event dispatch.
//
// The API is shaped after Monaco's standalone editor (`monaco.editor.create`,
// `getValue`, `onDidChangeModelContent`, and so on). It is a subset. See the
// README for the parity matrix.

import init, { RustacoEditor as Core } from './pkg/rustaco_wasm.js';

let initPromise = null;

/** Loads the WebAssembly module. Await this before calling `create`. */
export function ready(input) {
  initPromise ??= init(input);
  return initPromise;
}

// ---------------------------------------------------------------------------
// Value types, matching the shape of Monaco's Position / Range / Selection.

export class Position {
  constructor(lineNumber, column) {
    this.lineNumber = lineNumber;
    this.column = column;
  }

  equals(other) {
    return other.lineNumber === this.lineNumber && other.column === this.column;
  }
}

export class Range {
  constructor(startLineNumber, startColumn, endLineNumber, endColumn) {
    this.startLineNumber = startLineNumber;
    this.startColumn = startColumn;
    this.endLineNumber = endLineNumber;
    this.endColumn = endColumn;
  }

  isEmpty() {
    return this.startLineNumber === this.endLineNumber && this.startColumn === this.endColumn;
  }

  containsPosition(p) {
    const afterStart =
      p.lineNumber > this.startLineNumber ||
      (p.lineNumber === this.startLineNumber && p.column >= this.startColumn);
    const beforeEnd =
      p.lineNumber < this.endLineNumber ||
      (p.lineNumber === this.endLineNumber && p.column <= this.endColumn);
    return afterStart && beforeEnd;
  }
}

export class Selection extends Range {
  constructor(selectionStartLineNumber, selectionStartColumn, positionLineNumber, positionColumn) {
    const anchorFirst =
      selectionStartLineNumber < positionLineNumber ||
      (selectionStartLineNumber === positionLineNumber && selectionStartColumn <= positionColumn);
    super(
      ...(anchorFirst
        ? [selectionStartLineNumber, selectionStartColumn, positionLineNumber, positionColumn]
        : [positionLineNumber, positionColumn, selectionStartLineNumber, selectionStartColumn]),
    );
    this.selectionStartLineNumber = selectionStartLineNumber;
    this.selectionStartColumn = selectionStartColumn;
    this.positionLineNumber = positionLineNumber;
    this.positionColumn = positionColumn;
  }
}

// ---------------------------------------------------------------------------

class Emitter {
  #listeners = new Set();

  get event() {
    return (listener) => {
      this.#listeners.add(listener);
      return { dispose: () => this.#listeners.delete(listener) };
    };
  }

  fire(payload) {
    for (const listener of [...this.#listeners]) listener(payload);
  }

  clear() {
    this.#listeners.clear();
  }
}

function toRange(r) {
  return new Range(r.startLineNumber, r.startColumn, r.endLineNumber, r.endColumn);
}

function toSelection(s) {
  return new Selection(
    s.selectionStartLineNumber,
    s.selectionStartColumn,
    s.positionLineNumber,
    s.positionColumn,
  );
}

function selectionInput(sel) {
  return {
    selectionStartLineNumber: sel.selectionStartLineNumber ?? sel.startLineNumber,
    selectionStartColumn: sel.selectionStartColumn ?? sel.startColumn,
    positionLineNumber: sel.positionLineNumber ?? sel.endLineNumber,
    positionColumn: sel.positionColumn ?? sel.endColumn,
  };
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
  'trimWhitespaceOnDelete', 'selectedTextMatchMode', 'selectionHighlight', 'selectionHighlightMultiline', 'selectionHighlightMaxLength',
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
const modelSettings = (options) => ({ ...options, defaultEOL: /Windows/.test(navigator.userAgent) ? 2 : 1 });

const WORD_CHAR = /[\p{L}\p{N}_]/u;

// ---------------------------------------------------------------------------

/** The model facade returned by `editor.getModel()`. */
class Model {
  #editor;
  #contentEmitter;

  constructor(editor, contentEmitter) {
    this.#editor = editor;
    this.#contentEmitter = contentEmitter;
  }

  #core() {
    return this.#editor.coreForModel();
  }

  getValue() {
    return this.#core().getValue();
  }

  setValue(text) {
    this.#editor.setValue(text);
  }

  getEOL() {
    return this.#core().getEOL();
  }

  getVersionId() {
    return this.#core().getVersionId();
  }

  getLineCount() {
    return this.#core().getLineCount();
  }

  getLineContent(lineNumber) {
    const line = this.#core().getLineContent(lineNumber);
    if (line === undefined) throw new RangeError(`Illegal value for lineNumber: ${lineNumber}`);
    return line;
  }

  getLineMaxColumn(lineNumber) {
    return this.#core().getLineMaxColumn(lineNumber);
  }

  getLineLength(lineNumber) {
    return this.getLineMaxColumn(lineNumber) - 1;
  }

  getLinesContent() {
    const out = [];
    for (let i = 1; i <= this.getLineCount(); i++) out.push(this.getLineContent(i));
    return out;
  }

  getFullModelRange() {
    const last = this.getLineCount();
    return new Range(1, 1, last, this.getLineMaxColumn(last));
  }

  getValueInRange(range) {
    return this.#core().getValueInRange(range);
  }

  getOffsetAt(position) {
    return this.#core().getOffsetAt(position);
  }

  getPositionAt(offset) {
    const p = this.#core().getPositionAt(offset);
    return new Position(p.lineNumber, p.column);
  }

  validatePosition(position) {
    const p = this.#core().validatePosition(position);
    return new Position(p.lineNumber, p.column);
  }

  validateRange(range) {
    return toRange(this.#core().validateRange(range));
  }

  onDidChangeContent(listener) {
    return this.#contentEmitter.event(listener);
  }
}

// ---------------------------------------------------------------------------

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
  #model;
  #dragAnchor = null;
  #lastPositionKey = '';
  #lastSelectionKey = '';
  #contentEmitter = new Emitter();
  #cursorPositionEmitter = new Emitter();
  #cursorSelectionEmitter = new Emitter();
  #compositionStartEmitter = new Emitter();
  #compositionEndEmitter = new Emitter();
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
      ...options,
    };
    this.#core = new Core(options.value ?? '', modelSettings(this.#options));
    this.#core.setReadOnly(!!this.#options.readOnly);
    this.#model = new Model(this, this.#contentEmitter);

    this.#buildDom(container);
    this.#applyOptions();
    this.#bindEvents();
    this.#render();
    this.#renderSelections();
    this.#emitCursorIfChanged('api');

    // Monaco creates its contributions at the first idle time, or before the first interaction.
    const idle = window.requestIdleCallback ?? ((callback) => setTimeout(callback));
    idle(() => {
      if (!this.#disposed) this.#core.contributionsReady();
    });
  }

  /** Used by the model facade. Kept off the public surface. */
  coreForModel() {
    this.#assertAlive();
    return this.#core;
  }

  // -- Document -------------------------------------------------------------

  getModel() {
    return this.#model;
  }

  getValue() {
    this.#assertAlive();
    return this.#core.getValue();
  }

  setValue(text) {
    this.#assertAlive();
    const changes = this.#core.setValue(text);
    this.#commit(changes, { isFlush: true, source: 'api' });
  }

  executeEdits(source, edits, endCursorState) {
    this.#assertAlive();
    const after = Array.isArray(endCursorState)
      ? endCursorState.map(selectionInput)
      : null;
    const ops = edits.map((e) => ({ range: e.range, text: e.text ?? '' }));
    try {
      const changes = this.#core.executeEdits(ops, after, true);
      this.#commit(changes, { source });
      return true;
    } catch (err) {
      if (this.#options.readOnly) return false;
      throw err;
    }
  }

  // -- Cursor and selection ---------------------------------------------------

  getPosition() {
    const s = this.#primary();
    return new Position(s.positionLineNumber, s.positionColumn);
  }

  setPosition(position) {
    this.setSelection(
      new Selection(position.lineNumber, position.column, position.lineNumber, position.column),
    );
  }

  getSelection() {
    return toSelection(this.#primary());
  }

  getSelections() {
    return this.#core.getSelections().map(toSelection);
  }

  setSelection(selection) {
    this.setSelections([selection]);
  }

  setSelections(selections) {
    this.#assertAlive();
    this.#core.setSelections(selections.map(selectionInput));
    this.#renderSelections();
    this.#emitCursorIfChanged('api');
  }

  getSelectedText() {
    return this.getSelections()
      .filter((s) => !s.isEmpty())
      .map((s) => this.#core.getValueInRange(s))
      .join(this.#core.getEOL());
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
    this.#assertAlive();
    switch (handlerId) {
      case 'type':
        return this.#run(() => (source === 'keyboard' ? this.#core.typeKeyboard(payload?.text ?? '') : this.#core.typeText(payload?.text ?? '')), source);
      case 'deleteLeft':
        return this.#run(() => this.#core.deleteLeft(), source);
      case 'deleteRight':
        return this.#run(() => this.#core.deleteRight(), source);
      case 'undo':
        return this.undo(source);
      case 'redo':
        return this.redo(source);
      case 'paste':
        return payload?.text ? this.#paste(payload, source) : undefined;
      case 'cut':
        return this.#run(() => this.#core.cut(), source);
      case 'compositionStart':
        this.#core.compositionStart();
        this.#compositionStartEmitter.fire();
        return undefined;
      case 'compositionEnd':
        this.#run(() => this.#core.compositionEnd(source === 'keyboard'), source);
        this.#compositionEndEmitter.fire();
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
    const changes = this.#core.runAction(id, { ...payload, textFocus: this.hasTextFocus() });
    if (changes === undefined) return undefined;
    this.#applyTabSize();
    this.#commit(changes, { source });
    const scroll = this.#core.takeScrollRequest();
    if (scroll) [this.#scroller.scrollTop, this.#scroller.scrollLeft] = scroll;
    return true;
  }

  #compositionType(text, previous, next, delta, source) {
    return this.#run(() => this.#core.compositionType(text, previous, next, delta), source);
  }

  /** Pastes as the user does: Monaco's `editor.trigger('keyboard', 'paste', payload)`. */
  #paste({ text, pasteOnNewLine, multicursorText, isBlock }, source) {
    const start = this.getSelection();
    const pasted = this.#run(() => this.#core.paste(text, !!pasteOnNewLine, multicursorText ?? null, !!isBlock), source);
    if (pasted && source === 'keyboard') {
      const end = this.getSelection();
      const range = {
        startLineNumber: start.startLineNumber,
        startColumn: start.startColumn,
        endLineNumber: end.startLineNumber,
        endColumn: end.startColumn,
      };
      this.#run(() => this.#core.indentPasted(range), source);
    }
    return pasted;
  }

  /** Updates the marks of the other occurrences of the selected text once the core asks for it. */
  #scheduleHighlights() {
    const delay = this.#core.takeHighlightTimer();
    if (delay === undefined) return;
    clearTimeout(this.#highlightTimer);
    this.#highlightTimer = setTimeout(() => {
      if (!this.#disposed) this.#core.updateSelectionHighlights();
    }, delay);
  }

  undo(source = 'api') {
    this.#assertAlive();
    const changes = this.#core.undo();
    if (changes === undefined) return false;
    this.#commit(changes, { isUndoing: true, source });
    return true;
  }

  redo(source = 'api') {
    this.#assertAlive();
    const changes = this.#core.redo();
    if (changes === undefined) return false;
    this.#commit(changes, { isRedoing: true, source });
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
    this.#core.configureModel(modelSettings(this.#options), changed);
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

  revealPosition(position) {
    this.#assertAlive();
    const lh = this.#options.lineHeight;
    const viewH = this.#scroller.clientHeight;
    const lineTop = (position.lineNumber - 1) * lh;
    const s = this.#scroller;
    if (lineTop < s.scrollTop) s.scrollTop = lineTop;
    else if (lineTop + lh > s.scrollTop + viewH) s.scrollTop = lineTop + lh - viewH;

    // Bring the window up to date, then correct horizontal scroll from the caret.
    this.#syncWindow();
    const caret = this.#caretBox(position.lineNumber, position.column);
    if (caret) {
      const box = s.getBoundingClientRect();
      if (caret.left < box.left) s.scrollLeft -= box.left - caret.left;
      else if (caret.right > box.right) s.scrollLeft += caret.right - box.right;
    }
  }

  revealLine(lineNumber) {
    this.revealPosition(new Position(lineNumber, 1));
  }

  revealLineInCenter(lineNumber) {
    this.#assertAlive();
    const lh = this.#options.lineHeight;
    const viewH = this.#scroller.clientHeight;
    this.#scroller.scrollTop = Math.max(0, (lineNumber - 1) * lh - (viewH - lh) / 2);
    this.#syncWindow();
  }

  // -- Events -----------------------------------------------------------------

  onDidChangeModelContent(listener) {
    return this.#contentEmitter.event(listener);
  }

  onDidChangeCursorPosition(listener) {
    return this.#cursorPositionEmitter.event(listener);
  }

  onDidChangeCursorSelection(listener) {
    return this.#cursorSelectionEmitter.event(listener);
  }

  onDidCompositionStart(listener) {
    return this.#compositionStartEmitter.event(listener);
  }

  onDidCompositionEnd(listener) {
    return this.#compositionEndEmitter.event(listener);
  }

  dispose() {
    if (this.#disposed) return;
    this.#disposed = true;
    for (const cleanup of this.#listenerCleanup) cleanup();
    this.#resizeObserver?.disconnect();
    this.#contentEmitter.clear();
    this.#cursorPositionEmitter.clear();
    this.#cursorSelectionEmitter.clear();
    this.#compositionStartEmitter.clear();
    this.#compositionEndEmitter.clear();
    this.#root.remove();
  }

  // -- Internals --------------------------------------------------------------

  #assertAlive() {
    if (this.#disposed) throw new Error('Rustaco: editor has been disposed');
  }

  #primary() {
    return this.#core.getSelections()[0];
  }

  #buildDom(container) {
    const root = document.createElement('div');
    root.className = 'rustaco-editor';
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
      .rustaco-selection { position:absolute; background: rgba(38,79,120,.55); }
      .rustaco-cursor { position:absolute; width:2px; background:#aeafad; animation: rustaco-blink 1.06s step-end infinite; }
      @keyframes rustaco-blink { 50% { opacity: 0; } }
    `;
    document.head.append(style);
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
      listen(this.#root, type, () => this.#core.contributionsReady(), { capture: true, passive: true });
    }
    listen(this.#input, 'focus', () => this.#core.textFocused());
    listen(this.#input, 'blur', () => {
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
      if (this.#scrollPending) return;
      this.#scrollPending = true;
      requestAnimationFrame(() => {
        this.#scrollPending = false;
        this.#syncWindow();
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
    const { first, last } = this.#windowFor(count, this.#scroller.scrollTop);

    this.#content.style.height = `${count * lh}px`;
    this.#linesEl.style.top = `${(first - 1) * lh}px`;

    const frag = document.createDocumentFragment();
    this.#lineEls = [];
    for (let n = first; n <= last; n++) {
      const el = document.createElement('div');
      el.className = 'rustaco-line';
      el.dataset.line = String(n);
      el.style.height = `${lh}px`;
      const text = this.#core.getLineContent(n);
      if (text) el.append(document.createTextNode(text));
      frag.append(el);
      this.#lineEls.push(el);
    }
    this.#linesEl.replaceChildren(frag);
    this.#first = first;
    this.#last = last;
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

  /** Viewport box of the caret at a 1-based line and UTF-16 column. */
  #caretBox(lineNumber, column) {
    const el = this.#lineEl(lineNumber);
    if (!el) return null;
    const line = el.getBoundingClientRect();
    const node = el.firstChild;
    let left = line.left;
    if (node) {
      const r = document.createRange();
      r.setStart(node, Math.min(column - 1, node.length));
      r.collapse(true);
      const rects = r.getClientRects();
      if (rects.length) left = rects[0].left;
    }
    return { left, top: line.top, bottom: line.bottom, right: left + 2 };
  }

  #selectionBoxes(lineNumber, fromCol, toCol, continuesToNextLine) {
    const el = this.#lineEl(lineNumber);
    if (!el) return [];
    const node = el.firstChild;
    const line = el.getBoundingClientRect();
    if (!node) {
      return [{ left: line.left, top: line.top, width: 6, height: line.height }];
    }
    const r = document.createRange();
    r.setStart(node, Math.min(fromCol - 1, node.length));
    r.setEnd(node, Math.min(Math.max(toCol - 1, fromCol - 1), node.length));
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

  #run(fn, source) {
    let changes;
    try {
      changes = fn();
    } catch (err) {
      if (this.#options.readOnly) return false;
      throw err;
    }
    this.#commit(changes, { source });
    return true;
  }

  #move(id, select, source) {
    this.#core.runCursorCommand(id, select);
    this.#afterCursorMove(source);
    return true;
  }

  #afterCursorMove(source) {
    this.#renderSelections();
    this.#emitCursorIfChanged(source);
    this.#scrollPrimaryIntoView();
  }

  #commit(changes, meta = {}) {
    const list = changes ?? [];
    if (list.length) {
      this.#render();
      this.#contentEmitter.fire({
        changes: list,
        eol: this.#core.getEOL(),
        versionId: this.#core.getVersionId(),
        isUndoing: !!meta.isUndoing,
        isRedoing: !!meta.isRedoing,
        isFlush: !!meta.isFlush,
        isEolChange: false,
      });
    }
    this.#renderSelections();
    this.#emitCursorIfChanged(meta.source ?? 'api');
    this.#scrollPrimaryIntoView();
  }

  #emitCursorIfChanged(source) {
    const sels = this.#core.getSelections();
    const positionKey = JSON.stringify(sels.map((s) => [s.positionLineNumber, s.positionColumn]));
    const selectionKey = JSON.stringify(sels.map((s) => [s.startLineNumber, s.startColumn, s.endLineNumber, s.endColumn]));
    const primary = sels[0];
    const selections = sels.map(toSelection);
    this.#scheduleHighlights();

    if (positionKey !== this.#lastPositionKey) {
      this.#lastPositionKey = positionKey;
      this.#cursorPositionEmitter.fire({
        position: new Position(primary.positionLineNumber, primary.positionColumn),
        selection: selections[0],
        selections,
        source,
      });
    }
    if (selectionKey !== this.#lastSelectionKey) {
      this.#lastSelectionKey = selectionKey;
      this.#cursorSelectionEmitter.fire({
        selection: selections[0],
        selections,
        source,
      });
    }
  }

  #scrollPrimaryIntoView() {
    const s = this.#primary();
    if (s) this.revealPosition(new Position(s.positionLineNumber, s.positionColumn));
  }

  #onMouseDown(e) {
    if (e.button !== 0) return;
    e.preventDefault();
    this.focus();
    const pos = this.#positionFromPoint(e.clientX, e.clientY);
    if (!pos) return;

    if (e.detail === 2) {
      const [start, end] = this.#wordAt(pos);
      this.setSelections([
        new Selection(pos.lineNumber, start, pos.lineNumber, end),
      ]);
      this.#dragAnchor = null;
      return;
    }

    if (e.shiftKey) {
      const cur = this.#primary();
      this.#dragAnchor = { lineNumber: cur.selectionStartLineNumber, column: cur.selectionStartColumn };
    } else {
      this.#dragAnchor = pos;
    }
    this.setSelections([
      new Selection(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column),
    ]);
  }

  #onMouseMove(e) {
    if (!this.#dragAnchor) return;
    const pos = this.#positionFromPoint(e.clientX, e.clientY);
    if (!pos) return;
    this.setSelections([
      new Selection(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column),
    ]);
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
        return new Position(lineNumber, offset + 1);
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

  /** Returns the [startColumn, endColumn] of the word around a position. */
  #wordAt(pos) {
    const text = this.#core.getLineContent(pos.lineNumber) ?? '';
    const chars = [];
    let col = 1;
    for (const ch of text) {
      chars.push({ ch, col });
      col += ch.length;
    }
    const endCol = col;
    const isWord = (i) => i >= 0 && i < chars.length && WORD_CHAR.test(chars[i].ch);

    // Prefer the character right of the caret, then the one to its left.
    let idx = chars.findIndex((c) => c.col >= pos.column);
    if (idx === -1) idx = chars.length;
    const k = isWord(idx) ? idx : isWord(idx - 1) ? idx - 1 : -1;
    if (k === -1) return [pos.column, pos.column];

    let a = k;
    let b = k;
    while (isWord(a - 1)) a--;
    while (isWord(b + 1)) b++;
    return [chars[a].col, b + 1 < chars.length ? chars[b + 1].col : endCol];
  }

  #onKeyDown(e) {
    if (e.isComposing) return;
    const mod = e.ctrlKey || e.metaKey;
    const shift = e.shiftKey;
    let handled = true;

    if (mod && !e.altKey) {
      switch (e.key.toLowerCase()) {
        case 'z':
          shift ? this.redo('keyboard') : this.undo('keyboard');
          break;
        case 'y':
          this.redo('keyboard');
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
            this.#run(() => (shift ? this.#core.outdent() : this.#core.tab()), 'keyboard');
          }
          break;
        case 'Backspace':
          this.#run(() => this.#core.deleteLeft(), 'keyboard');
          break;
        case 'Delete':
          this.#run(() => this.#core.deleteRight(), 'keyboard');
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
  editor: { create },
  Position,
  Range,
  Selection,
};
