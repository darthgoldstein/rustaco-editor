// Monaco's text model and model service on top of the core (`textModel.js` and `modelService.js` of monaco-editor
// 0.58.0). The core holds the text, the undo history and the decorations. This module has the API, the order of the
// events, and what Monaco keeps for all models together: the settings, the markers and the history of closed files.

import { ModelDecorationOptions, coreOptions } from './decorations.js';
import { Emitter, onUnexpectedError } from './events.js';
import { MarkerDecorations, MarkerService } from './markers.js';
import { RustacoModelDefaults, detectLanguage, isRegisteredLanguage, languageOfMimeType, requestRichLanguage } from './pkg/rustaco_wasm.js';
import { SETTINGS } from './settings.js';
import { Position, Range, Selection, URI, isWindows } from './types.js';

const PLAINTEXT = 'plaintext';
const LIMIT_FIND_COUNT = 999;
const LONG_LINE_BOUNDARY = 10000;
const SNAPSHOT_CHUNK = 64 * 1024;
// `ModelService.MAX_MEMORY_FOR_CLOSED_FILES_UNDO_STACK`, and the length up to which a text is compared with another one.
const MAX_CLOSED_HISTORY = 20 * 1024 * 1024;
const MAX_COMPARED_LENGTH = 10 * 1024 * 1024;
const MAX_LINE = 0x7fffffff;

let modelCount = 0;

// The language events the core queues (a language encountered, a model
// in a language, a tokens provider factory to resolve) are drained by
// `web/languages.js`, which owns the callbacks and factories. It
// registers its drainer here so model creation and tokenization can
// flush them without a circular import.
let languageEventDrainer = null;
export function setLanguageEventDrainer(drainer) {
  languageEventDrainer = drainer;
}
export function drainLanguageEvents() {
  languageEventDrainer?.();
}

/** A line, a column or an offset as Monaco reads it: what is not a number is 1. The core takes anything below 1 as 0. */
const whole = (value) => (
  typeof value === 'number' && !isNaN(value) ? Math.max(0, Math.min(MAX_LINE, Math.floor(value))) : 1
);
const quad = (range) => [
  whole(range.startLineNumber), whole(range.startColumn), whole(range.endLineNumber), whole(range.endColumn),
];
const toRange = ([a, b, c, d]) => new Range(a, b, c, d);
const toPosition = ([line, column]) => new Position(line, column);

export function flatSelections(selections) {
  return Uint32Array.from(Array.from(selections).flatMap((s) => [
    whole(s.selectionStartLineNumber), whole(s.selectionStartColumn), whole(s.positionLineNumber), whole(s.positionColumn),
  ]));
}

function singleLetterHash(n) {
  const letter = n % 52;
  return String.fromCharCode(letter < 26 ? 97 + letter : 65 + letter - 26);
}

/** The text of a string or of a snapshot. */
function textOf(value) {
  if (typeof value === 'string') return value;
  let text = '';
  for (let chunk = value.read(); typeof chunk === 'string'; chunk = value.read()) text += chunk;
  return text;
}

export class FindMatch {
  constructor(range, matches) {
    this.range = range;
    this.matches = matches;
  }
}

export class TextModelResolvedOptions {
  constructor(options) {
    this.tabSize = Math.max(1, options.tabSize | 0);
    this._indentSizeIsTabSize = options.indentSize === 'tabSize';
    this.indentSize = this._indentSizeIsTabSize ? this.tabSize : Math.max(1, options.indentSize | 0);
    this.insertSpaces = Boolean(options.insertSpaces);
    this.defaultEOL = options.defaultEOL | 0;
    this.trimAutoWhitespace = Boolean(options.trimAutoWhitespace);
    this.bracketPairColorizationOptions = options.bracketPairColorizationOptions;
  }

  get originalIndentSize() {
    return this._indentSizeIsTabSize ? 'tabSize' : this.indentSize;
  }
}

class TextChange {
  constructor({ oldPosition, oldText, newPosition, newText }) {
    this.oldPosition = oldPosition;
    this.oldText = oldText;
    this.newPosition = newPosition;
    this.newText = newText;
  }

  get oldLength() {
    return this.oldText.length;
  }

  get oldEnd() {
    return this.oldPosition + this.oldText.length;
  }

  get newLength() {
    return this.newText.length;
  }

  get newEnd() {
    return this.newPosition + this.newText.length;
  }
}

class TextModelSnapshot {
  #chunks;
  #next = 0;

  constructor(chunks) {
    this.#chunks = chunks;
  }

  read() {
    let text = '';
    while (this.#next < this.#chunks.length && text.length < SNAPSHOT_CHUNK) text += this.#chunks[this.#next++];
    return text === '' ? null : text;
  }
}

/** `runWhenGlobalIdle`. */
export function whenIdle(run) {
  if (globalThis.requestIdleCallback) requestIdleCallback(run);
  else setTimeout(() => run({ timeRemaining: () => 15 }));
}

const invalidAccessor = () => {
  throw new Error('Invalid change accessor');
};

// The events of decorations, in the order in which Monaco fires them.
const WAITS = ['lineHeight', 'font', 'decorations'];

function mergeDecorationEvents(first, second) {
  if (!first) return second;
  if (second.kind === 'decorations') {
    const merged = { ...first };
    for (const name of Object.keys(second)) merged[name] ||= second[name];
    return merged;
  }
  const changes = new Map([...first.changes, ...second.changes].map((change) => [JSON.stringify(change), change]));
  return { ...first, changes: [...changes.values()] };
}

export class TextModel {
  #service;
  #core;
  #options;
  #uri;
  #prefix;
  #disposing = false;
  #disposed = false;
  // How the language was chosen (`LanguageSelection`): by id, or by
  // guessing from the URI and first line. Registering a language
  // re-evaluates it.
  #languageSelection = { kind: 'id', id: PLAINTEXT };
  // The language of a disposed model.
  #lastLanguage = PLAINTEXT;
  // The view models of the editors on this model. They hear of a change of the text before any listener.
  #views = new Set();
  // The options of the decorations that came through this API, by the number in their id.
  #decorationOptions = new Map();
  #deltaDecorationCalls = 0;
  #tokenizing = false;
  /** Goes up with each new background tokenizer. */
  #tokenizer = 0;
  // While an edit is under way, the events of the decorations wait for its end.
  #edits = 0;
  #waiting = new Map();

  #willDispose = new Emitter();
  #contentChanged = new Emitter();
  #decorationsChanged = new Emitter();
  #optionsChanged = new Emitter();
  #languageChanged = new Emitter();
  #languageConfigurationChanged = new Emitter();
  #attachedChanged = new Emitter();
  #lineHeightChanged = new Emitter();
  #fontChanged = new Emitter();

  constructor(service, core, uri) {
    modelCount++;
    this.id = `$model${modelCount}`;
    this.#service = service;
    this.#core = core;
    this.#uri = uri ?? URI.parse(`inmemory://model/${modelCount}`);
    this.#prefix = `${singleLetterHash(modelCount)};`;
    this.isForSimpleWidget = false;
    this.#readOptions();
  }

  get uri() {
    return this.#uri;
  }

  toString() {
    return `TextModel(${this.uri.toString()})`;
  }

  // -- Events -----------------------------------------------------------------

  get onWillDispose() {
    return this.#willDispose.event;
  }

  get onDidChangeDecorations() {
    return this.#decorationsChanged.event;
  }

  get onDidChangeOptions() {
    return this.#optionsChanged.event;
  }

  get onDidChangeLanguage() {
    return this.#languageChanged.event;
  }

  get onDidChangeLanguageConfiguration() {
    return this.#languageConfigurationChanged.event;
  }

  get onDidChangeAttached() {
    return this.#attachedChanged.event;
  }

  get onDidChangeLineHeight() {
    return this.#lineHeightChanged.event;
  }

  get onDidChangeFont() {
    return this.#fontChanged.event;
  }

  onDidChangeContent(listener) {
    return this.#contentChanged.event((e) => listener(e));
  }

  /**
   * Fires what has happened in the core. The editors hear of each change of the text first, and `actor` is the one that
   * made it. `afterEditors` runs before the listeners of the model.
   */
  flushEvents(actor = null, afterEditors = null, isEdit = false) {
    let pending = afterEditors;
    const ready = () => {
      pending?.();
      pending = null;
    };
    const events = this.#core.takeEvents();
    this.#tokenizeInIdleTime();
    if (!events.some((e) => e.kind === undefined)) ready();
    for (const event of events) {
      const { kind } = event;
      if (isEdit && kind === undefined) {
        // What the listeners do to the decorations belongs to the event of the edit, which comes next.
        this.#edits++;
        try {
          this.#fire(event, actor, ready);
        } finally {
          this.#edits--;
        }
      } else if (!WAITS.includes(kind)) {
        this.#fire(event, actor, ready);
      } else {
        this.#waiting.set(kind, mergeDecorationEvents(this.#waiting.get(kind), event));
        if (kind === 'decorations' || !this.#waiting.has('decorations')) this.#fireWaiting(kind);
      }
    }
    this.#fireWaiting('decorations');
    drainLanguageEvents();
  }

  /** `flushEvents` for an edit. */
  flushEdit(actor = null, afterEditors = null) {
    this.flushEvents(actor, afterEditors, true);
  }

  /** Fires the waiting events up to `last`, in the order of `WAITS`. */
  #fireWaiting(last) {
    if (this.#edits) return;
    for (const kind of WAITS.slice(0, WAITS.indexOf(last) + 1)) {
      const event = this.#waiting.get(kind);
      this.#waiting.delete(kind);
      if (event) this.#fire(event);
    }
  }

  #fire(event, actor, ready) {
    switch (event.kind) {
      case undefined:
        this.#contentEvent(event, actor, ready);
        break;
      case 'decorations': {
        const { affectsMinimap, affectsOverviewRuler, affectsGlyphMargin, affectsLineNumber } = event;
        this.#decorationsChanged.fire({ affectsMinimap, affectsOverviewRuler, affectsGlyphMargin, affectsLineNumber });
        break;
      }
      case 'options': {
        const { tabSize, indentSize, insertSpaces, trimAutoWhitespace } = event;
        this.#readOptions();
        this.#optionsChanged.fire({ tabSize, indentSize, insertSpaces, trimAutoWhitespace });
        break;
      }
      case 'lineHeight':
        this.#lineHeightChanged.fire({
          changes: event.changes.map(({ ownerId, decorationId, lineNumber, lineHeight }) => ({
            ownerId, decorationId: this.#prefix + decorationId, lineNumber, lineHeightMultiplier: lineHeight,
          })),
        });
        break;
      case 'font':
        this.#fontChanged.fire({ changes: event.changes.map(({ ownerId, lineNumber }) => ({ ownerId, lineNumber })) });
        break;
      case 'injectedText':
        for (const view of [...this.#views]) view.injectedTextChanged();
        break;
      case 'failed':
        onUnexpectedError(new Error(event.message));
        break;
      case 'attached':
        this.#attachedChanged.fire(undefined);
        break;
      default:
    }
  }

  #contentEvent(core, actor, ready) {
    if (this.#disposing) {
      ready();
      return;
    }
    const merged = this.#toContentEvent(core);
    if (merged.isFlush) this.#decorationOptions.clear();
    this.#service.historyChanged(this.#uri, this.#core, merged.isFlush);
    const parts = core.parts();
    for (const part of parts.length ? parts : [core]) {
      const event = part === core ? merged : this.#toContentEvent(part);
      for (const view of [...this.#views]) {
        try {
          view.modelContentChanged(part, event, view === actor);
        } catch (e) {
          onUnexpectedError(e);
        }
      }
    }
    if (this.#edits) {
      for (const event of this.#core.takeEvents()) {
        this.#waiting.set(event.kind, mergeDecorationEvents(this.#waiting.get(event.kind), event));
      }
    }
    ready();
    this.#contentChanged.fire(merged);
  }

  #toContentEvent(core) {
    const event = core.toEvent();
    event.detailedReasons = (event.detailedReasonsChangeLengths ?? [])
      .map(() => undefined);
    for (const change of event.changes) change.range = Range.lift(change.range);
    return event;
  }

  /** The background tokenization, which only runs for a model that an editor shows. */
  #tokenizeInIdleTime() {
    if (!this.#tokenizing && this.#hasLinesToTokenize()) this.#requestIdleTime();
  }

  #requestIdleTime() {
    this.#tokenizing = true;
    const tokenizer = this.#tokenizer;
    whenIdle((deadline) => {
      if (tokenizer !== this.#tokenizer) return;
      this.#tokenizing = false;
      // Cap the slice well below the idle deadline: on a large file the
      // deadline can be long enough to tokenize for over a second in
      // setTimeout steps, starving animation frames (the view's first
      // paint included). Monaco tokenizes in a worker; here the main
      // thread must yield to frames between slices.
      const end = Date.now() + Math.min(deadline.timeRemaining(), 8);
      // Works for about a millisecond, and then lets other tasks run.
      const step = () => {
        if (tokenizer !== this.#tokenizer || !this.#hasLinesToTokenize()) return;
        const start = performance.now();
        let more = this.#core.tokenizeSome(20);
        while (more && performance.now() - start <= 1) more = this.#core.tokenizeSome(20);
        for (const event of this.#core.takeEvents()) this.#fire(event);
        for (const view of [...this.#views]) view.tokensChanged?.();
        drainLanguageEvents();
        if (Date.now() < end) setTimeout(step);
        else this.#tokenizeInIdleTime();
      };
      step();
    });
  }

  #hasLinesToTokenize() {
    return !this.#disposed && this.#views.size > 0 && this.#core.needsTokens();
  }

  /**
   * Monaco makes a new background tokenizer for a new text or language. It asks for idle time before the lines that an
   * editor shows get their tokens, so it does even when no other line is left.
   */
  #restartTokenizing() {
    this.#tokenizer++;
    this.#tokenizing = false;
    if (this.#views.size && this.#core.hasTokenizer()) this.#requestIdleTime();
  }

  // -- Lifecycle --------------------------------------------------------------

  /** The model in the core, for the editors and the model service. */
  get core() {
    return this.#core;
  }

  addView(view) {
    this.#views.add(view);
  }

  removeView(view) {
    this.#views.delete(view);
  }

  isAttachedToEditor() {
    return this.#views.size > 0;
  }

  getAttachedEditorCount() {
    return this.#views.size;
  }

  isDisposed() {
    return this.#disposed;
  }

  /** Monaco's `isTooLargeForSyncing` (the 50MB sync limit). */
  isTooLargeForSyncing() {
    return this.getValueLength() > 50 * 1024 * 1024;
  }

  dispose() {
    this.#disposing = true;
    this.#willDispose.fire();
    this.#languageChanged.dispose();
    this.#languageConfigurationChanged.dispose();
    this.#disposed = true;
    for (const emitter of [
      this.#willDispose, this.#decorationsChanged, this.#optionsChanged, this.#attachedChanged, this.#lineHeightChanged,
      this.#fontChanged, this.#contentChanged,
    ]) emitter.dispose();
    // The core stays with the model service if the file may be opened again.
    this.#lastLanguage = this.#core.getLanguageId();
    this.#core = this.#service.emptyCore();
    this.#disposing = false;
  }

  #assertNotDisposed() {
    if (this.#disposed) throw new Error('Model is disposed!');
  }

  #assertLine(lineNumber) {
    this.#assertNotDisposed();
    if (lineNumber < 1 || lineNumber > this.getLineCount()) throw new Error('Illegal value for lineNumber');
  }

  // -- Options and language ---------------------------------------------------

  #readOptions() {
    const { indentSizeIsTabSize, ...options } = this.#core.getOptions();
    if (indentSizeIsTabSize) options.indentSize = 'tabSize';
    this.#options = new TextModelResolvedOptions(options);
  }

  getOptions() {
    this.#assertNotDisposed();
    return this.#options;
  }

  getFormattingOptions() {
    return { tabSize: this.#options.indentSize, insertSpaces: this.#options.insertSpaces };
  }

  updateOptions(newOptions) {
    this.#assertNotDisposed();
    const { tabSize, indentSize, insertSpaces, trimAutoWhitespace, bracketColorizationOptions: colors } = newOptions;
    this.#core.updateOptions({
      tabSize: tabSize === undefined ? undefined : tabSize | 0,
      indentSize: indentSize === undefined || indentSize === 'tabSize' ? indentSize : indentSize | 0,
      insertSpaces: insertSpaces === undefined ? undefined : Boolean(insertSpaces),
      trimAutoWhitespace: trimAutoWhitespace === undefined ? undefined : Boolean(trimAutoWhitespace),
      bracketColorizationOptions: colors && {
        enabled: Boolean(colors.enabled),
        independentColorPoolPerBracketType: Boolean(colors.independentColorPoolPerBracketType),
      },
    });
    this.flushEvents();
  }

  detectIndentation(defaultInsertSpaces, defaultTabSize) {
    this.#assertNotDisposed();
    this.#core.detectIndentation(Boolean(defaultInsertSpaces), defaultTabSize | 0);
    this.flushEvents();
  }

  normalizeIndentation(text) {
    this.#assertNotDisposed();
    return this.#core.normalizeIndentation(text);
  }

  getLanguageId() {
    return this.#disposed ? this.#lastLanguage : this.#core.getLanguageId();
  }

  setLanguage(language, source = 'api') {
    const newLanguage = typeof language === 'string' ? language : language.languageId;
    const oldLanguage = this.#core.setLanguage(newLanguage);
    // Monaco requests the rich features even when the language is
    // already the model's.
    requestRichLanguage(newLanguage);
    if (oldLanguage === undefined) {
      drainLanguageEvents();
      return;
    }
    this.#restartTokenizing();
    this.flushEvents();
    this.#languageChanged.fire({ oldLanguage, newLanguage, source });
    this.#languageConfigurationChanged.fire({});
    drainLanguageEvents();
  }

  /** How the language was chosen, for re-evaluation when a language is registered. */
  setLanguageSelection(selection) {
    this.#languageSelection = selection;
  }

  /** The language the selection resolves to now. */
  #selectedLanguage() {
    const selection = this.#languageSelection;
    if (selection.kind === 'id') {
      return isRegisteredLanguage(selection.id) ? selection.id : PLAINTEXT;
    }
    return detectLanguage(selection.path, selection.firstLine) || PLAINTEXT;
  }

  /** A language was registered: the selection may resolve differently now. */
  reevaluateLanguageSelection() {
    if (this.#disposed) return;
    const language = this.#selectedLanguage();
    if (language !== this.getLanguageId()) this.setLanguage(language);
  }

  /** The configuration of a language changed. */
  languageConfigurationChanged(languageId) {
    if (this.#disposed) return;
    this.#core.languageConfigurationChanged();
    if (this.getLanguageId() === languageId) {
      this.#languageConfigurationChanged.fire({});
      this.flushEvents();
    }
  }

  /** The tokenizer of a language arrived or went. */
  tokenizerChanged(languageId) {
    if (this.#disposed || this.getLanguageId() !== languageId) return;
    this.#core.resetTokenization();
    this.#restartTokenizing();
    this.flushEvents();
  }

  // -- Reading ----------------------------------------------------------------

  getVersionId() {
    this.#assertNotDisposed();
    return this.#core.getVersionId();
  }

  getAlternativeVersionId() {
    this.#assertNotDisposed();
    return this.#core.getAlternativeVersionId();
  }

  getValue(eol, preserveBOM = false) {
    this.#assertNotDisposed();
    const text = this.#core.getValue(this.#preference(eol));
    return preserveBOM ? this.#core.getBOM() + text : text;
  }

  getValueLength(eol, preserveBOM = false) {
    this.#assertNotDisposed();
    const length = this.getValueLengthInRange(this.getFullModelRange(), eol);
    return preserveBOM ? this.#core.getBOM().length + length : length;
  }

  createSnapshot(preserveBOM = false) {
    return new TextModelSnapshot(this.#core.snapshotChunks(Boolean(preserveBOM)));
  }

  #preference(eol = 0) {
    if (eol !== 0 && eol !== 1 && eol !== 2) throw new Error('Unknown EOL preference');
    return eol;
  }

  getValueInRange(range, eol = 0) {
    this.#assertNotDisposed();
    const valid = quad(this.validateRange(range));
    if (Range.isEmpty(toRange(valid))) return '';
    return this.#core.getValueInRange(...valid, this.#preference(eol));
  }

  getValueLengthInRange(range, eol = 0) {
    this.#assertNotDisposed();
    const valid = quad(this.validateRange(range));
    if (Range.isEmpty(toRange(valid))) return 0;
    return this.#core.getValueLengthInRange(...valid, this.#preference(eol));
  }

  getCharacterCountInRange(range, eol = 0) {
    this.#assertNotDisposed();
    return this.#core.getCharacterCountInRange(...quad(this.validateRange(range)), eol);
  }

  getLineCount() {
    this.#assertNotDisposed();
    return this.#core.getLineCount();
  }

  getLineContent(lineNumber) {
    this.#assertLine(lineNumber);
    return this.#core.getLineContent(lineNumber) ?? '';
  }

  getLineLength(lineNumber) {
    this.#assertLine(lineNumber);
    return this.#core.getLineLength(lineNumber) ?? 0;
  }

  getLinesContent() {
    this.#assertNotDisposed();
    return this.#core.getLinesContent();
  }

  getEOL() {
    this.#assertNotDisposed();
    return this.#core.getEOL();
  }

  getEndOfLineSequence() {
    return this.getEOL() === '\n' ? 0 : 1;
  }

  getLineMinColumn() {
    this.#assertNotDisposed();
    return 1;
  }

  getLineMaxColumn(lineNumber) {
    return this.getLineLength(lineNumber) + 1;
  }

  getLineFirstNonWhitespaceColumn(lineNumber) {
    this.#assertLine(lineNumber);
    return this.#core.getLineFirstNonWhitespaceColumn(lineNumber) ?? 0;
  }

  getLineLastNonWhitespaceColumn(lineNumber) {
    this.#assertLine(lineNumber);
    return this.#core.getLineLastNonWhitespaceColumn(lineNumber) ?? 0;
  }

  getLineIndentColumn(lineNumber) {
    return /^[ \t]*/.exec(this.getLineContent(lineNumber))[0].length + 1;
  }

  isDominatedByLongLines() {
    this.#assertNotDisposed();
    let short = 0;
    let long = 0;
    for (let line = 1, count = this.getLineCount(); line <= count; line++) {
      const length = this.#core.getLineLength(line);
      if (length >= LONG_LINE_BOUNDARY) long += length;
      else short += length;
    }
    return long > short;
  }

  // -- Positions --------------------------------------------------------------

  getOffsetAt(position) {
    this.#assertNotDisposed();
    return this.#core.getOffsetAt(whole(position.lineNumber), whole(position.column));
  }

  getPositionAt(offset) {
    this.#assertNotDisposed();
    return toPosition(this.#core.getPositionAt(Math.max(0, Math.min(MAX_LINE, Math.floor(offset)))));
  }

  modifyPosition(position, offset) {
    this.#assertNotDisposed();
    return this.getPositionAt(this.getOffsetAt(position) + offset);
  }

  /** A position that is valid already is returned as it is. */
  validatePosition(position) {
    this.#assertNotDisposed();
    const valid = toPosition(this.#core.validatePosition(whole(position.lineNumber), whole(position.column)));
    return position instanceof Position && valid.equals(position) ? position : valid;
  }

  validateRange(range) {
    this.#assertNotDisposed();
    const valid = toRange(this.#core.validateRange(...quad(range)));
    const plain = range instanceof Range && !(range instanceof Selection);
    return plain && valid.equalsRange(range) ? range : valid;
  }

  isValidRange(range) {
    const numbers = [range.startLineNumber, range.startColumn, range.endLineNumber, range.endColumn];
    if (!numbers.every((n) => typeof n === 'number' && n >= 1 && (n | 0) === n)) return false;
    this.#assertNotDisposed();
    return this.#core.isValidRange(...numbers);
  }

  normalizePosition(position) {
    return position;
  }

  getFullModelRange() {
    const lastLine = this.getLineCount();
    return new Range(1, 1, lastLine, this.getLineMaxColumn(lastLine));
  }

  getWordAtPosition(position) {
    if (this.#disposed) throw new Error('TextModelPart is disposed!');
    const word = this.#core.getWordAtPosition(whole(position.lineNumber), whole(position.column));
    // It has to touch the column as it was given.
    return word && word.startColumn <= position.column && position.column <= word.endColumn ? word : null;
  }

  getWordUntilPosition(position) {
    const { column } = position;
    const word = this.getWordAtPosition(position);
    if (!word) return { word: '', startColumn: column, endColumn: column };
    return {
      word: word.word.substring(0, column - word.startColumn),
      startColumn: word.startColumn,
      endColumn: column,
    };
  }

  // -- Searching --------------------------------------------------------------

  findMatches(text, scope, isRegex, matchCase, wordSeparators, captureMatches, limit = LIMIT_FIND_COUNT) {
    this.#assertNotDisposed();
    let scopes = [];
    if (scope !== null && typeof scope !== 'boolean') {
      const ranges = Array.isArray(scope) ? scope : [scope];
      if (ranges.every((range) => Range.isIRange(range))) {
        // Monaco merges the ranges with a `reduce`, which fails without any.
        ranges.reduce(() => null);
        scopes = ranges.flatMap((range) => quad(this.validateRange(range)));
      }
    }
    return this.#core.findMatches(
      text, scopes, Boolean(isRegex), Boolean(matchCase), wordSeparators || undefined, Boolean(captureMatches), limit,
    ).map(({ range, matches }) => new FindMatch(toRange(range), matches));
  }

  #findMatch(previous, text, start, isRegex, matchCase, wordSeparators, captureMatches) {
    const { lineNumber, column } = this.validatePosition(start);
    const found = this.#core.findMatch(
      previous, text, lineNumber, column, Boolean(isRegex), Boolean(matchCase), wordSeparators || undefined,
      Boolean(captureMatches),
    );
    return found && new FindMatch(toRange(found.range), found.matches);
  }

  findNextMatch(text, start, isRegex, matchCase, wordSeparators, captureMatches) {
    return this.#findMatch(false, text, start, isRegex, matchCase, wordSeparators, captureMatches);
  }

  findPreviousMatch(text, start, isRegex, matchCase, wordSeparators, captureMatches) {
    return this.#findMatch(true, text, start, isRegex, matchCase, wordSeparators, captureMatches);
  }

  // -- Editing ----------------------------------------------------------------

  setValue(value) {
    this.#assertNotDisposed();
    if (value === null || value === undefined) throw new Error('Illegal argument');
    this.#core.setValue(textOf(value));
    this.#restartTokenizing();
    this.flushEvents();
  }

  setEOL(eol) {
    this.#assertNotDisposed();
    this.#core.setEOL(eol === 1 ? 1 : 0);
    this.flushEvents();
  }

  pushEOL(eol) {
    if (this.getEndOfLineSequence() === eol) return;
    this.#core.pushEOL(eol === 1 ? 1 : 0);
    this.flushEdit();
  }

  pushStackElement() {
    this.#core.pushStackElement();
  }

  popStackElement() {
    this.#core.popStackElement();
  }

  /** The edits as the core takes them: four numbers and flags for each, and the texts. */
  #coreEdits(operations) {
    const ranges = [];
    const texts = [];
    const flags = [];
    for (const operation of operations) {
      ranges.push(...quad(this.validateRange(operation.range)));
      texts.push(operation.text);
      flags.push((operation.forceMoveMarkers ? 1 : 0) | (operation.isAutoWhitespaceEdit ? 2 : 0));
    }
    return [ranges, texts, flags];
  }

  /** What `applyEdits` and the cursor computer of `pushEditOperations` get: the edits that revert the others. */
  #reverseEdits(operations, reverse) {
    return reverse.map(({ index, range, text, textChange }) => ({
      sortIndex: index,
      identifier: operations[index]?.identifier || null,
      range: toRange(range),
      text,
      textChange: new TextChange(textChange),
    }));
  }

  applyEdits(operations, computeUndoEdits) {
    const reverse = this.#core.applyEdits(...this.#coreEdits(operations));
    this.flushEdit();
    return computeUndoEdits ? this.#reverseEdits(operations, reverse) : undefined;
  }

  pushEditOperations(beforeCursorState, operations, cursorStateComputer, actor = null) {
    this.#assertNotDisposed();
    const before = beforeCursorState ? flatSelections(beforeCursorState) : undefined;
    const tracked = operations.some((operation) => operation._isTracked);
    const reverse = this.#core.pushEdits(before, ...this.#coreEdits(operations), tracked);
    let after = null;
    this.flushEdit(actor, () => {
      try {
        after = cursorStateComputer ? cursorStateComputer(this.#reverseEdits(operations, reverse)) : null;
      } catch (e) {
        onUnexpectedError(e);
      }
      this.#core.setCursorsAfter(after ? flatSelections(after) : undefined);
    });
    return after;
  }

  /** Monaco's buffer flag: set by built/inserted U+2028/U+2029. */
  mightContainUnusualLineTerminators() {
    return this.#core.mightContainUnusualLineTerminators();
  }

  /** Monaco's `removeUnusualLineTerminators(selections)`. */
  removeUnusualLineTerminators(selections) {
    const matches = this.findMatches(
      '[\\u2028\\u2029]', null, true, false, null, false);
    this.#core.resetUnusualLineTerminatorsFlag();
    this.pushEditOperations(
      selections,
      matches.map((match) => ({ range: match.range, text: null })),
      () => null,
    );
  }

  undo() {
    return this.#service.undo(this.uri);
  }

  canUndo() {
    return this.#service.canUndo(this.uri);
  }

  redo() {
    return this.#service.redo(this.uri);
  }

  canRedo() {
    return this.#service.canRedo(this.uri);
  }

  // -- Decorations ------------------------------------------------------------

  /** The number in the id of a decoration of this model, or 0, which no decoration has. */
  #decorationNumber(id) {
    return typeof id === 'string' && id.startsWith(this.#prefix) ? Number(id.slice(this.#prefix.length)) || 0 : 0;
  }

  #deltaDecorations(ownerId, oldIds, decorations) {
    const all = decorations.map(({ range, options }) => ({
      range: quad(range),
      options: ModelDecorationOptions.from(options),
    }));
    const old = Array.from(oldIds, (id) => this.#decorationNumber(id));
    for (const id of old) this.#decorationOptions.delete(id);
    const ids = this.#core.deltaDecorations(
      ownerId, old, all.flatMap(({ range }) => range), all.map(({ options }) => coreOptions(options)),
    );
    ids.forEach((id, i) => this.#decorationOptions.set(id, all[i].options));
    return Array.from(ids, (id) => this.#prefix + id);
  }

  changeDecorations(callback, ownerId = 0) {
    this.#assertNotDisposed();
    const accessor = {
      addDecoration: (range, options) => this.#deltaDecorations(ownerId, [], [{ range, options }])[0],
      changeDecoration: (id, range) => {
        this.#core.changeDecorationRange(this.#decorationNumber(id), ...quad(range));
      },
      changeDecorationOptions: (id, options) => {
        const number = this.#decorationNumber(id);
        if (!this.#core.getDecorationRange(number)) return;
        const normalized = ModelDecorationOptions.from(options);
        this.#core.changeDecorationOptions(number, coreOptions(normalized));
        this.#decorationOptions.set(number, normalized);
      },
      removeDecoration: (id) => {
        this.#deltaDecorations(ownerId, [id], []);
      },
      deltaDecorations: (oldIds, decorations) => (
        oldIds.length || decorations.length ? this.#deltaDecorations(ownerId, oldIds, decorations) : []
      ),
    };
    let result = null;
    this.#core.beginDecorationChanges();
    try {
      result = callback(accessor);
    } catch (e) {
      onUnexpectedError(e);
    }
    for (const name of Object.keys(accessor)) accessor[name] = invalidAccessor;
    this.#core.endDecorationChanges();
    this.flushEvents();
    return result;
  }

  deltaDecorations(oldIds, decorations, ownerId = 0) {
    this.#assertNotDisposed();
    oldIds ||= [];
    if (oldIds.length === 0 && decorations.length === 0) return [];
    this.#deltaDecorationCalls++;
    try {
      if (this.#deltaDecorationCalls > 1) {
        const message = 'Invoking deltaDecorations recursively could lead to leaking decorations.';
        console.warn(message);
        onUnexpectedError(new Error(message));
      }
      const ids = this.#deltaDecorations(ownerId, oldIds, decorations);
      this.flushEvents();
      return ids;
    } finally {
      this.#deltaDecorationCalls--;
    }
  }

  removeAllDecorationsWithOwnerId(ownerId) {
    if (this.#disposed) return;
    this.#core.removeAllDecorationsWithOwnerId(ownerId);
    this.flushEvents();
    for (const id of [...this.#decorationOptions.keys()]) {
      if (!this.#core.getDecorationRange(id)) this.#decorationOptions.delete(id);
    }
  }

  #optionsOf(number) {
    let options = this.#decorationOptions.get(number);
    if (!options) {
      // The core made this one itself. Its colors are names of the theme's.
      const own = this.#core.getDecorationOptions(number);
      const themed = (part) => part && { ...part, color: { id: part.color }, darkColor: undefined };
      options = new ModelDecorationOptions({ ...own, overviewRuler: themed(own.overviewRuler), minimap: themed(own.minimap) });
    }
    return options;
  }

  getDecorationOptions(id) {
    const number = this.#decorationNumber(id);
    return this.#core.getDecorationRange(number) ? this.#optionsOf(number) : null;
  }

  getDecorationRange(id) {
    const range = this.#core.getDecorationRange(this.#decorationNumber(id));
    return range ? toRange(range) : null;
  }

  /** Reads decorations. The colors of the brackets are only computed for that, which may change them. */
  #readDecorations(read) {
    let found = read(this.#core);
    if (!this.#disposed) {
      const events = this.#core.takeEvents();
      if (events.length) {
        for (const event of events) {
          // During an edit, decoration events wait and merge with
          // the edit's own, as Monaco's deferred emitter does; a
          // read in a view's render must not fire them early.
          if (this.#edits && WAITS.includes(event.kind)) {
            this.#waiting.set(event.kind, mergeDecorationEvents(this.#waiting.get(event.kind), event));
          } else {
            this.#fire(event);
          }
        }
        found = read(this.#core);
      }
    }
    return found.map((decoration) => {
      if (decoration instanceof Float64Array) {
        const [number, ownerId, ...range] = decoration;
        return { id: this.#prefix + number, ownerId, range: toRange(range), options: this.#optionsOf(number) };
      }
      const { id, className, range } = decoration;
      return {
        id,
        options: { description: 'BracketPairColorization', inlineClassName: className },
        ownerId: 0,
        range: toRange(range),
      };
    });
  }

  getLineDecorations(lineNumber, ownerId = 0, filterOutValidation = false, filterFontDecorations = false) {
    if (lineNumber < 1 || lineNumber > this.getLineCount()) return [];
    return this.getLinesDecorations(lineNumber, lineNumber, ownerId, filterOutValidation, filterFontDecorations);
  }

  getLinesDecorations(
    startLineNumber, endLineNumber, ownerId = 0, filterOutValidation = false, filterFontDecorations = false,
    onlyMarginDecorations = false,
  ) {
    const lineCount = this.getLineCount();
    const start = Math.min(lineCount, Math.max(1, startLineNumber));
    const end = Math.min(lineCount, Math.max(1, endLineNumber));
    const range = new Range(start, 1, end, this.getLineMaxColumn(end));
    return this.getDecorationsInRange(
      range, ownerId, filterOutValidation, filterFontDecorations, false, onlyMarginDecorations,
    );
  }

  getDecorationsInRange(
    range, ownerId = 0, filterOutValidation = false, filterFontDecorations = false, onlyMinimapDecorations = false,
    onlyMarginDecorations = false,
  ) {
    const valid = quad(this.validateRange(range));
    return this.#readDecorations((core) => core.getDecorationsInRange(
      ...valid, ownerId, Boolean(filterOutValidation), Boolean(filterFontDecorations),
      Boolean(onlyMinimapDecorations), Boolean(onlyMarginDecorations),
    ));
  }

  getAllDecorations(ownerId = 0, filterOutValidation = false, filterFontDecorations = false) {
    this.#assertNotDisposed();
    return this.#readDecorations(
      (core) => core.getAllDecorations(ownerId, Boolean(filterOutValidation), Boolean(filterFontDecorations)),
    );
  }

  #decorationsOfKind(kind, range, ownerId, filterOutValidation = false, filterFontDecorations = false) {
    this.#assertNotDisposed();
    return this.#readDecorations((core) => core.getDecorationsOfKind(
      kind, range && quad(range), ownerId, Boolean(filterOutValidation), Boolean(filterFontDecorations),
    ));
  }

  getOverviewRulerDecorations(ownerId = 0, filterOutValidation = false, filterFontDecorations = false) {
    return this.#decorationsOfKind('overviewRuler', undefined, ownerId, filterOutValidation, filterFontDecorations);
  }

  getAllMarginDecorations(ownerId = 0) {
    return this.#decorationsOfKind('margin', undefined, ownerId);
  }

  getInjectedTextDecorations(ownerId = 0) {
    return this.#decorationsOfKind('injectedText', undefined, ownerId);
  }

  getCustomLineHeightsDecorations(ownerId = 0) {
    return this.#decorationsOfKind('lineHeight', undefined, ownerId);
  }

  getCustomLineHeightsDecorationsInRange(range, ownerId = 0) {
    return this.#decorationsOfKind('lineHeight', range, ownerId);
  }
}

// ---------------------------------------------------------------------------

// Files whose history outlives the model, because they may be opened again.
const KEEPS_HISTORY = new Set(['file', 'vscode-remote', 'vscode-userdata', 'vscode-notebook-cell', 'fake-fs']);

/** The path that decides the language of a resource. */
function pathOf(uri) {
  if (uri.scheme === 'file') return uri.fsPath.replace(/\\/g, '/');
  if (uri.scheme === 'vscode-notebook-cell') return '';
  if (uri.scheme !== 'data') return uri.path;
  // `data:image/png;label:name;base64,...`
  const metadata = uri.path.substring(uri.path.indexOf(';') + 1, uri.path.lastIndexOf(';'));
  const label = metadata.split(';').map((entry) => entry.split(':')).filter(([key, value]) => key && value)
    .findLast(([key]) => key === 'label');
  return label ? label[1] : '';
}

function sameValue(a, b) {
  if (a === b) return true;
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object' || Array.isArray(a) !== Array.isArray(b)) return false;
  const names = Object.keys(a);
  return names.length === Object.keys(b).length && names.every((name) => Object.hasOwn(b, name) && sameValue(a[name], b[name]));
}

class ModelService {
  #defaults = null;
  #empty = null;
  // The values of the `editor.*` settings that differ from the defaults.
  #settings = new Map();
  #models = new Map();
  // The files that were closed with a history, the oldest first.
  #closed = new Map();
  #closedSize = 0;
  // The URIs that a disposed model has left something to redo for. Only the edits that were not undone go with a model.
  #leftRedo = new Set();
  #markerDecorations = null;
  // The files that are undoing or redoing right now.
  #locked = new Set();
  #added = new Emitter();
  #removed = new Emitter();
  #languageChanged = new Emitter();

  constructor() {
    this.markers = new MarkerService();
  }

  /** The decorations for the markers, which Monaco starts with its first editor. */
  startMarkerDecorations() {
    this.#markerDecorations ??= new MarkerDecorations(this.markers, this);
  }

  /** The marker a decoration of the model shows, or null. */
  getMarker(model, decorationId) {
    return this.#markerDecorations?.getMarker(model, decorationId) ?? null;
  }

  get onModelAdded() {
    return this.#added.event;
  }

  get onModelRemoved() {
    return this.#removed.event;
  }

  get onModelLanguageChanged() {
    return this.#languageChanged.event;
  }

  /** The core of a model that is disposed. */
  emptyCore() {
    this.#empty ??= this.#core().createModel('', PLAINTEXT, '');
    return this.#empty;
  }

  #core() {
    this.#defaults ??= new RustacoModelDefaults(this.#modelSettings());
    return this.#defaults;
  }

  // -- Settings ---------------------------------------------------------------

  #setting(name) {
    return this.#settings.has(name) ? this.#settings.get(name) : SETTINGS[name];
  }

  /** The settings that decide the options of a model. The line ending of a text without one depends on the system. */
  #modelSettings() {
    const settings = { defaultEOL: isWindows ? 2 : 1 };
    for (const name of [
      'tabSize', 'indentSize', 'insertSpaces', 'detectIndentation', 'trimAutoWhitespace', 'largeFileOptimizations',
    ]) settings[name] = this.#setting(name);
    settings.bracketPairColorization = {
      enabled: this.#setting('bracketPairColorization.enabled'),
      independentColorPoolPerBracketType: this.#setting('bracketPairColorization.independentColorPoolPerBracketType'),
    };
    return settings;
  }

  /**
   * Takes the options of an editor into the settings, which all editors and models share. When one has a new value, each
   * model gets its options again.
   */
  updateSettings(options) {
    const changed = Object.keys(options)
      .filter((name) => Object.hasOwn(SETTINGS, name) && this.#setting(name) !== options[name]);
    if (!changed.length) return;
    for (const name of changed) {
      if (options[name] === undefined) this.#settings.delete(name);
      else this.#settings.set(name, options[name]);
    }
    this.#core().beginConfigure(this.#modelSettings());
    // Monaco compares the settings with the defaults, not with what they were. So a model keeps its options when
    // every setting that its language does not override is back at its default.
    const differing = [...this.#settings].filter(([name, value]) => !sameValue(value, SETTINGS[name])).map(([name]) => name);
    if (!differing.length) return;
    for (const model of this.getModels()) {
      this.#core().configureModel(model.core, model.uri.toString(), differing);
      model.flushEvents();
    }
  }

  /** The `editor.semanticHighlighting.enabled` setting. */
  semanticHighlightingSetting() {
    return this.#setting('semanticHighlighting.enabled');
  }

  // -- Models -----------------------------------------------------------------

  getModels() {
    return [...this.#models.values()];
  }

  getModel(uri) {
    return this.#models.get(uri.toString()) ?? null;
  }

  /** `value` is a string or a snapshot. Without `languageId`, the URI and the first line tell the language. */
  createModel(value, languageId, uri) {
    value ||= '';
    let language = languageId;
    let selection;
    if (!language) {
      // Monaco reads the first line off the value itself, so a
      // snapshot without a language throws here.
      const lineFeed = value.indexOf('\n');
      const firstLine = lineFeed === -1 ? value : value.substring(0, lineFeed);
      const path = uri ? pathOf(uri) : '';
      selection = { kind: 'guess', path, firstLine };
      language = detectLanguage(path, firstLine);
    } else {
      selection = { kind: 'id', id: language };
    }
    if (!language || !isRegisteredLanguage(language)) language = PLAINTEXT;

    const core = this.#core().createModel(textOf(value), language, String(uri));
    const model = new TextModel(this, core, uri);
    model.setLanguageSelection(selection);
    // Monaco's model constructor requests the rich features, which is
    // what `onLanguage` and the tokens provider factory hang off.
    requestRichLanguage(language);
    const key = model.uri.toString();
    if (uri) this.#reopen(key, core);
    if (this.#models.has(key)) throw new Error('ModelService: Cannot add model because it already exists!');
    this.#models.set(key, model);
    model.onWillDispose(() => this.#willDispose(model, core));
    model.onDidChangeLanguage(({ oldLanguage }) => {
      this.#core().languageChanged(core, key, oldLanguage);
      model.flushEvents();
      this.#languageChanged.fire({ model, oldLanguage });
    });
    drainLanguageEvents();
    this.#added.fire(model);
    return model;
  }

  #forgetClosed(key) {
    const closed = this.#closed.get(key);
    if (!closed) return undefined;
    this.#closed.delete(key);
    this.#closedSize -= closed.size;
    return closed.core;
  }

  /** Gives a new model the history of the closed one with the same URI, if the text is still the same. */
  #reopen(key, core) {
    const closed = this.#forgetClosed(key);
    if (!closed) return;
    if (core.getValueLengthInRange(1, 1, MAX_LINE, MAX_LINE, 0) <= MAX_COMPARED_LENGTH) core.restoreHistory(closed);
    closed.free();
  }

  #willDispose(model, core) {
    const { uri } = model;
    const key = uri.toString();
    const size = KEEPS_HISTORY.has(uri.scheme) ? core.historyBytes() : undefined;
    const keeps = size !== undefined && size <= MAX_CLOSED_HISTORY && model.getValueLength() <= MAX_COMPARED_LENGTH;
    if (keeps) {
      for (const oldest of [...this.#closed.keys()]) {
        if (this.#closedSize <= MAX_CLOSED_HISTORY - size) break;
        this.#forgetClosed(oldest).free();
      }
      this.#closed.set(key, { core, size });
      this.#closedSize += size;
    } else {
      if (core.canUndo() && core.canRedo()) this.#leftRedo.add(key);
      core.clearHistory();
    }
    this.#models.delete(key);
    this.#core().forget(model.getLanguageId(), key);
    this.#removed.fire(model);
  }

  // -- Undo and redo ----------------------------------------------------------

  // Monaco keeps the history by the URI. So the calls of a disposed model work on what has its URI now.

  canUndo(uri) {
    const key = uri.toString();
    return (this.#models.get(key)?.core ?? this.#closed.get(key)?.core)?.canUndo() ?? false;
  }

  canRedo(uri) {
    const key = uri.toString();
    if (this.#leftRedo.has(key)) return true;
    return (this.#models.get(key)?.core ?? this.#closed.get(key)?.core)?.canRedo() ?? false;
  }

  /** An edit of a model with a history, or a new text, ends what a disposed model has left. */
  historyChanged(uri, core, isFlush) {
    if (this.#leftRedo.size && (isFlush || core.canUndo())) this.#leftRedo.delete(uri.toString());
  }

  #restore(uri, can, restore) {
    const key = uri.toString();
    // The history of a closed file is no longer valid, and trying to use it drops it.
    const closed = this.#closed.get(key)?.core;
    if (closed && can(closed)) closed.clearHistory();
    const model = this.#models.get(key);
    // An undo from a listener of an undo does nothing.
    if (!model || !can(model.core) || this.#locked.has(key)) return;
    this.#locked.add(key);
    try {
      restore(model.core);
      model.flushEdit();
    } finally {
      this.#locked.delete(key);
    }
  }

  undo(uri) {
    this.#restore(uri, (core) => core.canUndo(), (core) => core.undo());
  }

  redo(uri) {
    if (this.#leftRedo.delete(uri.toString())) {
      onUnexpectedError(new Error('Model is disposed!'));
      return;
    }
    this.#restore(uri, (core) => core.canRedo(), (core) => core.redo());
  }
}

export const modelService = new ModelService();

/** `monaco.editor.createModel`. */
export function createModel(value, language, uri) {
  return modelService.createModel(value, languageOfMimeType(String(language)) || language, uri);
}

/** `monaco.editor.setModelLanguage`. */
export function setModelLanguage(model, mimeTypeOrLanguageId) {
  const language = languageOfMimeType(String(mimeTypeOrLanguageId)) || mimeTypeOrLanguageId || PLAINTEXT;
  model.setLanguageSelection({ kind: 'id', id: language });
  model.setLanguage(isRegisteredLanguage(language) ? language : PLAINTEXT);
}

/** The functions of `monaco.editor` for models and markers. */
export const modelApi = {
  createModel,
  setModelLanguage,
  getModel: (uri) => modelService.getModel(uri),
  getModels: () => modelService.getModels(),
  onDidCreateModel: (listener) => modelService.onModelAdded(listener),
  onWillDisposeModel: (listener) => modelService.onModelRemoved(listener),
  onDidChangeModelLanguage: (listener) => modelService.onModelLanguageChanged(listener),
  setModelMarkers(model, owner, markers) {
    if (model) modelService.markers.changeOne(owner, model.uri, markers);
  },
  removeAllMarkers: (owner) => modelService.markers.removeAll(owner),
  getModelMarkers: (filter) => modelService.markers.read(filter),
  onDidChangeMarkers: (listener) => modelService.markers.onMarkerChanged(listener),
};
