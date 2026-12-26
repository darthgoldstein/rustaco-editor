// Browser shell for Rustaco. Rust owns the document, cursors, history and
// the DOM view (web-sys, crates/rustaco-wasm/src/view.rs); this module
// exposes the Monaco-shaped API and orchestrates models and events.
// The text models are in `model.js`.
//
// The API is shaped after Monaco's standalone editor (`monaco.editor.create`,
// `getValue`, `onDidChangeModelContent`, and so on). It is a subset. See the
// README for the parity matrix.

import { ACTION_METADATA } from './action-metadata.js';
import { CancellationTokenSource } from './cancellation.js';
import * as enums from './enums.js';
import { DeliveryQueue, Emitter } from './events.js';
import { KeyCode, KeyMod } from './keys.js';
import { flatSelections, FindMatch, modelApi, modelService, TextModelResolvedOptions, whenIdle } from './model.js';
import { localizeString } from './nls.js';
import { CursorEvent, OutgoingEvent, OutgoingEvents } from './outgoing.js';
import init, { RustacoEditor as Core, RustacoView, languageOfMimeType, detectLanguage, monarchTokenize, monacoCss, suggestInitialSort, suggestFilter, expandSnippet, hoverValidateOptions, hoverShouldShow, hoverTriggerModifier, hoverMarkdown, hoverMarkdownText, hoverFilterLineDecorations, hoverMarkerOrder, hoverComputePositions, hoverDistanceToRect, codeActionProvidersToAsk, codeActionFilterActions, codeActionSort,
  codeActionSetFlags, codeActionDocumentation, codeActionCommandArgs, codeActionSupportedContains,
  codeActionValidateLightbulb, codeActionOracleShouldTrigger, codeActionIndentLevel,
  codeActionLightbulbPlacement, codeActionLightbulbInfo, codeActionMenuItems,
  codeActionKeybindingLabel, codeActionAutoApply, codeActionRangesTouch,
  renameResolveStep, renameProvideStep, renameFallbackLocation, renameExhaustedEdits,
  renameAcceptCancels, renameInputGeometry, renamePositionPreference, renameFilterCandidates,
  renameCandidateFocus, renameCandidateListSize, linkedReferenceIndex, linkedSyncEdits,
  highlightDecorationOptions, mergeHighlights, occurrenceQueryValid, highlightMove,
  bulkEditPlan, formatDocumentOrder, formatSelectionRanges,
  formatMergeRanges, formatIntersectingPair, formatEditPlan, formatOnTypeTrigger,
  formatOnTypeCancels,
  gotoValidateOptions, gotoPreference, gotoIncludeLocation, gotoCompact, gotoTitle,
  gotoNoResultMessage, gotoDecision, gotoReferencesModel, gotoNearestReference,
  gotoReferenceAt, gotoNextReference, gotoResourceNames, gotoFileAria,
  gotoReferenceAria, gotoPreviewText, gotoSymbolMessage, gotoSymbolResets,
  gotoLinkRange, gotoLinkHoverText, gotoPreviewRange, gotoStripPreview,
  gotoLinkEnabled, gotoOutlineModel, gotoSymbolKindInfo, gotoSymbolPicks,
  gotoOutlineLabel,
  parameterHintsValidateOptions, inlayHintsValidateOptions,
  parameterHintsMergeTrigger, parameterHintsNextSignature,
  parameterHintsRender, inlayAnchor, inlayHintsRanges, inlayLayoutInfo,
  inlayFixedLengths, inlayDecorationsPlan, inlayHoverParts,
  codeLensSort, codeLensGroups, codeLensLayout, codeLensChildren,
  linksUnion, linkHoverMessage, linkGestureOptions, linkOpenKind, linkRelativePath,
  colorFromRgba, colorFromHsva, computeDefaultColors, defaultColorPresentations,
  guessColorPresentation, applySemanticTokenEdits,
  inlineSuggestValidateOptions, inlineComputeGhostText, inlineRemoveCommonPrefix,
  inlineEditAugments, inlineIsVisible, inlineAcceptNextIndex, inlineIndentationInfo,
  inlineGhostTextViewData, inlineEditKind, inlineEditPlan, inlineFixBrackets,
  inlineGhostTokenSpans,
  miscCommentLine, miscBlockComment, miscBracketInfo, miscSelectionRanges, miscWordDistances, miscNavigateValueSet,
  miscMarkerMove, miscUnicodeHighlights,
  stickyState, middleScrollFrame,
  unusualLineTerminatorsDecision, zoneWidgetLayout,
  quickAccessProvider, quickAccessHelpPicks, quickAccessGotoParse,
  quickAccessGotoColumn, quickAccessVisibleColumn,
  quickAccessGotoOffsetLabel, quickAccessFilterPicks,
  quickAccessCommandPicks, quickAccessIndentationPicks,
  quickAccessFindMatchIndex, quickAccessFocusIndex,
  quickAccessKeybindingLabel, debounceGet, debounceUpdate,
} from './pkg/rustaco_wasm.js';
import { heightBeyondLastLine, RevealType, scrollTopToReveal } from './reveal.js';
import { ApplyUpdateResult, ConfigurationChangedEvent, EditorOption, EditorOptions } from './editor-options.js';
import { applyFontInfoTo, BareFontInfo, EDITOR_FONT_DEFAULTS, EditorZoom, FontInfo } from './font-info.js';
import { EditorMouseEvent, StandardKeyboardEvent } from './input-events.js';
import { trustedHtml } from './trusted-types.js';
import { applyThemeOptions, colorize, colorizeElement, colorizeModelLine, currentThemeInfo, defineTheme, onDidChangeTheme, registerEditorContainer, setTheme, tokenizeToString } from './theme.js';
import { ensureMarkdown, renderMarkdownHtml, renderMarkdownPlainText } from './markdown.js';
import { createWebWorker } from './workers.js';
import {
  addKeybindingRule as addKeybindingRuleService,
  addKeybindingRules as addKeybindingRulesService,
  createContextKey as createContextKeyService,
  evaluateWhen, executeCommand as executeCommandService,
  getCommand, hasCommand, parseWhen, setContextValue,
  getDialogService, initializeServices,
  registerCommand as registerCommandService,
  resolveKeybinding,
} from './services.js';
import {
  createDiffEditor, createMultiFileDiffEditor, getDiffEditors,
  initDiffEditor, onDidCreateDiffEditor,
} from './diff.js';
import { Position, Range, Selection, Token, URI } from './types.js';
import {
  LanguageFeatureRegistry, getEncodedLanguageId, getLanguages,
  onLanguage, onLanguageEncountered, queueFactory, register as registerLanguageApi,
  registerTokensProviderFactory, score as languageScoreApi, selectorMatches,
  setColorMap, setLanguageConfiguration, setMonarchTokensProvider, setTokensProvider,
  wordDefinition,
} from './languages.js';
import { drainLanguageEvents } from './model.js';
import {
  css as cssLanguage, html as htmlLanguage, json as jsonLanguage,
  typescript as typescriptLanguage,
} from './language-defaults.js';
import { initLanguageProviders } from './language-providers.js';
import {
  canSyncModel, computeLinksInWorker, computeMoreMinimalEdits, textualSuggest,
} from './editor-worker.js';

export { Position, Range, Selection, URI as Uri };

let initPromise = null;

/** Loads the WebAssembly module and the pinned markdown renderer.
 * Await this before calling `create`. */
export function ready(input) {
  initPromise ??= Promise.all([init(input), ensureMarkdown()]).then(([wasm]) => wasm);
  return initPromise;
}

// Monaco's `LanguageFeatureDebounceService`: a feature's
// recomputation delay adapts to its measured provider time (the
// averaging and clamping are the core's `debounce` module). The
// feature and its providers are identified by identity, as
// Monaco's `IdentityHash` does.
const identityHashes = new WeakMap();
let identityPool = 0;
function identityHash(object) {
  let value = identityHashes.get(object);
  if (value === undefined) {
    value = ++identityPool;
    identityHashes.set(object, value);
  }
  return value;
}

function debounceInformation(registry, min, max) {
  const feature = identityHash(registry);
  const providerIds = (model) => registry.all(model).map(identityHash);
  return {
    get: (model) => (model
      ? debounceGet(feature, min, max, model.id, providerIds(model))
      : (min ?? 50) * 1.5),
    update: (model, elapsed) => (model
      ? debounceUpdate(feature, min, max, model.id, providerIds(model), elapsed)
      : (min ?? 50) * 1.5),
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
  'trimWhitespaceOnDelete', 'selectedTextMatchMode', 'selectionHighlight', 'occurrencesHighlight', 'selectionHighlightMultiline', 'selectionHighlightMaxLength',
];

const IS_WINDOWS = navigator.userAgent.includes('Windows');
const IS_FIREFOX = navigator.userAgent.includes('Firefox');

/** The last copied text and what is known about it, for clipboards that only keep the text. */
let lastCopy = null;
let commandCount = 0;
// Monaco's `LinesLayout.INSTANCE_COUNT`: each editor's view zones are
// named with a letter hashed from it, then a per-editor counter.
let linesLayoutCount = 0;
function singleLetterHash(n) {
  const letters = 26;
  n %= 2 * letters;
  return String.fromCharCode((n < letters ? 97 : 65) + (n % letters));
}
// Models whose unusual line terminators the user chose to ignore,
// by URI (`ignoreUnusualLineTerminators` in the code-editor service).
const ignoreUnusualLineTerminators = new Set();
let arrowDecorationCount = 0;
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
  return resolveKeybinding(binding) ?? (keybindings.has(binding) ? { command: keybindings.get(binding) } : null);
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

// -- dropOrPasteInto default providers (`defaultProviders.js`) --
// No public registration exists in standalone Monaco
// (`monaco.d.ts` has no registerDocumentPasteEditProvider), so
// these four are the whole provider set. The relative-path
// provider needs a workspace folder and never yields standalone.

function kindContains(kind, other) {
  return other === kind || other.startsWith(kind + '.');
}

function uriListEntries(uriList) {
  const entries = [];
  for (const line of uriList.split(/\r?\n/)) {
    const entry = line.trim();
    if (!entry || entry.startsWith('#')) continue;
    try {
      entries.push({ uri: URI.parse(entry), originalText: entry });
    } catch { /* not a URI */ }
  }
  return entries;
}

const pasteDropProviders = [
  {
    id: 'text',
    kind: 'text.plain',
    pasteMimeTypes: ['text/plain'],
    dropMimeTypes: ['text/plain'],
    getEdit(data) {
      if (!data.has('text/plain') || data.has('text/uri-list')) return undefined;
      return {
        title: 'Insert Plain Text', kind: 'text.plain',
        handledMimeType: 'text/plain', insertText: data.get('text/plain') ?? '',
      };
    },
  },
  {
    kind: 'uri.path.absolute',
    pasteMimeTypes: ['text/uri-list'],
    dropMimeTypes: ['text/uri-list'],
    getEdit(data) {
      const entries = uriListEntries(data.get('text/uri-list') ?? '');
      if (!entries.length) return undefined;
      let uriCount = 0;
      const insertText = entries.map(({ uri, originalText }) => {
        if (uri.scheme === 'file') return uri.fsPath;
        uriCount++;
        return originalText;
      }).join(' ');
      const title = uriCount > 0
        ? (entries.length > 1 ? 'Insert Uris' : 'Insert Uri')
        : (entries.length > 1 ? 'Insert Paths' : 'Insert Path');
      return {
        title, kind: 'uri.path.absolute',
        handledMimeType: 'text/uri-list', insertText,
      };
    },
  },
  {
    // Relative path: no workspace folders standalone, never yields.
    kind: 'uri.path.relative',
    pasteMimeTypes: ['text/uri-list'],
    dropMimeTypes: ['text/uri-list'],
    getEdit: () => undefined,
  },
  {
    kind: 'html',
    pasteMimeTypes: ['text/html'],
    dropMimeTypes: null,
    getEdit(data, triggerKind, only) {
      if (triggerKind !== 'pasteAs' && !(only && kindContains(only, 'html'))) {
        return undefined;
      }
      const html = data.get('text/html');
      if (!html) return undefined;
      return {
        title: 'Insert HTML', kind: 'html',
        yieldTo: [{ mimeType: 'text/plain' }], insertText: html,
      };
    },
  },
];

/** `sortEditsByYieldTo`: topological, yielded-to edits first. */
function sortEditsByYieldTo(edits) {
  const yieldsTo = new Map();
  for (const edit of edits) {
    for (const yTo of edit.yieldTo ?? []) {
      for (const other of edits) {
        if (other === edit) continue;
        const matches = 'mimeType' in yTo
          ? yTo.mimeType === other.handledMimeType
          : other.kind && kindContains(yTo.kind, other.kind);
        if (matches) {
          if (!yieldsTo.has(edit)) yieldsTo.set(edit, []);
          yieldsTo.get(edit).push(other);
        }
      }
    }
  }
  if (!yieldsTo.size) return [...edits];
  const visited = new Set();
  const stack = [];
  const visit = (nodes) => {
    if (!nodes.length) return [];
    const node = nodes[0];
    if (stack.includes(node)) return nodes;
    if (visited.has(node)) return visit(nodes.slice(1));
    let pre = [];
    const yTo = yieldsTo.get(node);
    if (yTo) {
      stack.push(node);
      pre = visit(yTo);
      stack.pop();
    }
    visited.add(node);
    return [...pre, node, ...visit(nodes.slice(1))];
  };
  return visit([...edits]);
}

function dataTransferOf(event) {
  const values = new Map();
  let types = [];
  try { types = JSON.parse(event.types ?? '[]'); } catch { types = []; }
  if (event.text !== undefined && (types.includes('text/plain') || event.text)) {
    values.set('text/plain', event.text);
  }
  if (event.html) values.set('text/html', event.html);
  if (event.uriList) values.set('text/uri-list', event.uriList);
  for (const type of types) {
    if (!values.has(type)) values.set(type, '');
  }
  return {
    types: [...values.keys()],
    has: (type) => values.has(type),
    get: (type) => values.get(type),
  };
}

// Options of the model or the service, whose change is not a change of the editor's configuration.
// The diff editor's decoration classes, rendered as `cdr` overlay
// boxes (Monaco's view overlays) rather than line classes.
const DIFF_DECORATION_CLASSES = new Set([
  'line-insert', 'line-delete', 'char-insert', 'char-delete',
  'char-insert diff-range-empty', 'char-delete diff-range-empty',
  'diff-unchanged-lines',
]);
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


// -- Find and replace (`editor/contrib/find`) ---------------------------------
//
// The state machine, search, decorations and replace semantics are the
// core's (`crates/rustaco-core/src/find.rs`); the widget DOM is the Rust
// view's (`find_widget.rs`). This shell is the controller glue Monaco puts
// in `findController.js`: routing actions, focus, reveal, the persisted
// toggles and history (workspace storage, in memory in the standalone
// editor), timers, keybindings and the go-to-match input.

const FIND_IDS = new Set([
  'actions.find', 'actions.findWithSelection', 'editor.actions.findWithArgs',
  'editor.action.nextMatchFindAction', 'editor.action.previousMatchFindAction',
  'editor.action.goToMatchFindAction', 'editor.action.nextSelectionMatchFindAction',
  'editor.action.previousSelectionMatchFindAction', 'editor.action.startFindReplaceAction',
  'closeFindWidget', 'toggleFindCaseSensitive', 'toggleFindWholeWord', 'toggleFindRegex',
  'toggleFindInSelection', 'togglePreserveCase', 'editor.action.replaceOne',
  'editor.action.replaceAll', 'editor.action.selectAllMatches',
]);

// The find actions Monaco registers (`getActions`), with their labels and
// default keybindings (KeyMod | KeyCode).
const FIND_ACTIONS = [
  ['actions.find', 'Find', [2048 | 36]],
  ['editor.action.nextMatchFindAction', 'Find Next', [67]],
  ['editor.action.previousMatchFindAction', 'Find Previous', [1024 | 67]],
  ['editor.action.startFindReplaceAction', 'Replace', [2048 | 40]],
  ['editor.actions.findWithArgs', 'Find with Arguments', []],
  ['actions.findWithSelection', 'Find with Selection', []],
  ['editor.action.goToMatchFindAction', 'Go to Match...', []],
  ['editor.action.nextSelectionMatchFindAction', 'Find Next Selection', [2048 | 67]],
  ['editor.action.previousSelectionMatchFindAction', 'Find Previous Selection', [2048 | 1024 | 67]],
];

const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
// -- Folding (`editor/contrib/folding`) --------------------------------------
//
// The regions, hidden areas, decorations and action semantics are the
// core's (`crates/rustaco-core/src/folding.rs`); this shell is the
// controller glue Monaco puts in `folding.js`: the 200ms debounced
// recomputation, collecting `FoldingRangeProvider` results, routing the
// actions (which wait for the pending recomputation, as Monaco's do),
// keybindings and chords, mouse clicks on the gutter controls and the end
// of a collapsed line, and the view-line mapping the hidden lines need.

const FOLDING_IDS = new Set([
  'editor.fold', 'editor.unfold', 'editor.foldRecursively', 'editor.unfoldRecursively',
  'editor.toggleFold', 'editor.toggleFoldRecursively', 'editor.foldAll', 'editor.unfoldAll',
  'editor.foldAllExcept', 'editor.unfoldAllExcept', 'editor.foldAllBlockComments',
  'editor.foldAllMarkerRegions', 'editor.unfoldAllMarkerRegions', 'editor.gotoParentFold',
  'editor.gotoPreviousFold', 'editor.gotoNextFold', 'editor.createFoldingRangeFromSelection',
  'editor.removeManualFoldingRanges', 'editor.toggleImportFold',
  ...Array.from({ length: 7 }, (_, i) => `editor.foldLevel${i + 1}`),
]);

const chord = (second) => KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, second);
// The folding actions Monaco registers (`getActions`), with their labels and
// default keybindings. None of them is in the context menu.
const FOLDING_ACTIONS = [
  ['editor.fold', 'Fold', [IS_MAC
    ? KeyMod.CtrlCmd | KeyMod.Alt | KeyCode.BracketLeft
    : KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.BracketLeft]],
  ['editor.unfold', 'Unfold', [IS_MAC
    ? KeyMod.CtrlCmd | KeyMod.Alt | KeyCode.BracketRight
    : KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.BracketRight]],
  ['editor.foldRecursively', 'Fold Recursively', [chord(KeyMod.CtrlCmd | KeyCode.BracketLeft)]],
  ['editor.unfoldRecursively', 'Unfold Recursively', [chord(KeyMod.CtrlCmd | KeyCode.BracketRight)]],
  ['editor.toggleFold', 'Toggle Fold', [chord(KeyMod.CtrlCmd | KeyCode.KeyL)]],
  ['editor.toggleFoldRecursively', 'Toggle Fold Recursively', [chord(KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyL)]],
  ['editor.foldAllBlockComments', 'Fold All Block Comments', [chord(KeyMod.CtrlCmd | KeyCode.Slash)]],
  ['editor.foldAllMarkerRegions', 'Fold All Regions', [chord(KeyMod.CtrlCmd | KeyCode.Digit8)]],
  ['editor.unfoldAllMarkerRegions', 'Unfold All Regions', [chord(KeyMod.CtrlCmd | KeyCode.Digit9)]],
  ['editor.foldAllExcept', 'Fold All Except Selected', [chord(KeyMod.CtrlCmd | KeyCode.Minus)]],
  ['editor.unfoldAllExcept', 'Unfold All Except Selected', [chord(KeyMod.CtrlCmd | KeyCode.Equal)]],
  ['editor.foldAll', 'Fold All', [chord(KeyMod.CtrlCmd | KeyCode.Digit0)]],
  ['editor.unfoldAll', 'Unfold All', [chord(KeyMod.CtrlCmd | KeyCode.KeyJ)]],
  ['editor.gotoParentFold', 'Go to Parent Fold', []],
  ['editor.gotoPreviousFold', 'Go to Previous Folding Range', []],
  ['editor.gotoNextFold', 'Go to Next Folding Range', []],
  ['editor.createFoldingRangeFromSelection', 'Create Folding Range from Selection', [chord(KeyMod.CtrlCmd | KeyCode.Comma)]],
  ['editor.removeManualFoldingRanges', 'Remove Manual Folding Ranges', [chord(KeyMod.CtrlCmd | KeyCode.Period)]],
  ['editor.toggleImportFold', 'Toggle Import Fold', []],
  ...Array.from({ length: 7 }, (_, i) => [
    `editor.foldLevel${i + 1}`, `Fold Level ${i + 1}`,
    [chord(KeyMod.CtrlCmd | KeyCode[`Digit${i + 1}`])],
  ]),
];

/** `FoldingRangeKind` of `monaco.languages`. */
class FoldingRangeKind {
  constructor(value) { this.value = value; }
  static Comment = new FoldingRangeKind('comment');
  static Imports = new FoldingRangeKind('imports');
  static Region = new FoldingRangeKind('region');
  static fromValue(value) {
    switch (value) {
      case FoldingRangeKind.Comment.value: return FoldingRangeKind.Comment;
      case FoldingRangeKind.Imports.value: return FoldingRangeKind.Imports;
      case FoldingRangeKind.Region.value: return FoldingRangeKind.Region;
      default: return new FoldingRangeKind(value);
    }
  }
}

// The registered folding range providers, ordered for a model by
// selector score as Monaco's registry orders them.
const foldingProviders = new LanguageFeatureRegistry();
const foldingDebounce = debounceInformation(foldingProviders, 200, undefined);

/** The entries for a model, best first. */
function foldingProvidersFor(model) {
  return foldingProviders.orderedEntries(model)
    .filter(({ score }) => score > 0)
    .map(({ entry }) => entry);
}

function registerFoldingRangeProvider(selector, provider) {
  const registration = foldingProviders.register(selector, provider);
  const entry = registration.entry;
  if (typeof provider?.onDidChange === 'function') {
    entry.subscription = provider.onDidChange(() => {
      for (const editor of editors) editor.scheduleFoldingUpdateForProvider(entry);
    });
  }
  for (const editor of editors) editor.scheduleFoldingUpdateForProvider(entry);
  return {
    dispose: () => {
      registration.dispose();
      entry.subscription?.dispose?.();
      for (const editor of editors) editor.scheduleFoldingUpdateForProvider(entry);
    },
  };
}



// -- Suggest (`editor/contrib/suggest`) -------------------------------------
//
// The scoring, filtering, sorting and snippet expansion are the core's
// (`crates/rustaco-core/src/suggest.rs`, ported from `filters.js`,
// `completionModel.js` and `snippetParser.js`); the widget DOM is Rust
// (`suggest_widget.rs`). This shell is Monaco's controller glue:
// `suggest.js` (provider collection), `suggestModel.js` (triggers and
// refiltering), `suggestController.js` (accepting, alternatives, commit
// characters, tab completion), `suggestMemory.js`, the word-based
// provider, and the snippet session (`snippetController2.js`).

const SUGGEST_IDS = new Set([
  'acceptSelectedSuggestion', 'acceptSelectedSuggestionOnEnter', 'acceptAlternativeSelectedSuggestion',
  'hideSuggestWidget', 'selectNextSuggestion', 'selectPrevSuggestion', 'selectNextPageSuggestion',
  'selectPrevPageSuggestion', 'selectFirstSuggestion', 'selectLastSuggestion', 'focusSuggestion',
  'focusAndAcceptSuggestion', 'toggleSuggestionDetails', 'toggleExplainMode', 'toggleSuggestionFocus',
  'insertBestCompletion', 'insertNextSuggestion', 'insertPrevSuggestion', 'suggestWidgetCopy',
  'editor.action.triggerSuggest', 'editor.action.resetSuggestSize',
  'jumpToNextSnippetPlaceholder', 'jumpToPrevSnippetPlaceholder', 'leaveSnippet', 'acceptSnippet',
]);

const SUGGEST_KIND_ICONS = {
  0: 'codicon-symbol-method', 1: 'codicon-symbol-function', 2: 'codicon-symbol-constructor',
  3: 'codicon-symbol-field', 4: 'codicon-symbol-variable', 5: 'codicon-symbol-class',
  6: 'codicon-symbol-struct', 7: 'codicon-symbol-interface', 8: 'codicon-symbol-module',
  9: 'codicon-symbol-property', 10: 'codicon-symbol-event', 11: 'codicon-symbol-operator',
  12: 'codicon-symbol-unit', 13: 'codicon-symbol-value', 14: 'codicon-symbol-constant',
  15: 'codicon-symbol-enum', 16: 'codicon-symbol-enum-member', 17: 'codicon-symbol-keyword',
  18: 'codicon-symbol-text', 19: 'codicon-symbol-color', 20: 'codicon-symbol-file',
  21: 'codicon-symbol-reference', 22: 'codicon-symbol-custom-color', 23: 'codicon-symbol-folder',
  24: 'codicon-symbol-type-parameter', 25: 'codicon-account', 26: 'codicon-issues',
  27: 'codicon-tools', 28: 'codicon-symbol-snippet',
};
const SUGGEST_KIND_LABELS = {
  0: 'Method', 1: 'Function', 2: 'Constructor', 3: 'Field', 4: 'Variable', 5: 'Class',
  6: 'Struct', 7: 'Interface', 8: 'Module', 9: 'Property', 10: 'Event', 11: 'Operator',
  12: 'Unit', 13: 'Value', 14: 'Constant', 15: 'Enum', 16: 'Enum Member', 17: 'Keyword',
  18: 'Text', 19: 'Color', 20: 'File', 21: 'Reference', 22: 'Custom Color', 23: 'Folder',
  24: 'Type Parameter', 25: 'User', 26: 'Issue', 27: 'Tool', 28: 'Snippet',
};

// The registered completion item providers. Monaco asks them in
// ordered groups of equal selector score and stops after the first
// group that adds results; the word-based provider is registered
// first with a `*` selector, as Monaco's is, so it is asked with the
// other score-5 providers and only when no better group produced
// items. Its provider is a marker: the editor makes the real one,
// which reads the editor's `wordBasedSuggestions` option.
const completionProviders = new LanguageFeatureRegistry();
completionProviders.register('*', { wordBased: true });
const suggestStorage = {}; // expandSuggestionDocs, widget size (in-memory)

function registerCompletionItemProvider(selector, provider) {
  const registration = completionProviders.register(selector, provider);
  const entry = registration.entry;
  if (typeof provider?.onDidChange === 'function') {
    entry.subscription = provider.onDidChange(() => {
      for (const editor of editors) editor.suggestProvidersChanged(entry);
    });
  }
  for (const editor of editors) editor.suggestProvidersChanged(entry);
  return {
    dispose: () => {
      registration.dispose();
      entry.subscription?.dispose?.();
      for (const editor of editors) editor.suggestProvidersChanged(entry);
    },
  };
}


// -- Hover (`editor/contrib/hover`) ----------------------------------------
//
// The computation (option validation, the anchor/decoration filtering,
// marker ordering, hover positions and the markdown subset) is the
// core's (`crates/rustaco-core/src/hover.rs`); the widget DOM is Rust
// (`hover_widget.rs`). This shell is Monaco's controller glue:
// `contentHoverController.js` and `glyphHoverController.js` (mouse
// dwell, sticky, hiding delay, keyboard), `contentHoverWidgetWrapper.js`
// (adopting/filtering a visible hover), `hoverOperation.js` (the
// half-delay async start, the sync computation at the full delay and
// the loading message at three times the delay), the markdown and
// marker participants, and the actions of `hoverActions.js`.
// Participants of other contributions (color picker, inlay hints,
// inline completions, unicode highlighter) arrive with those slices.

const HOVER_IDS = new Set([
  'editor.action.showHover', 'editor.action.showDefinitionPreviewHover',
  'editor.action.hideHover', 'editor.action.scrollUpHover',
  'editor.action.scrollDownHover', 'editor.action.scrollLeftHover',
  'editor.action.scrollRightHover', 'editor.action.pageUpHover',
  'editor.action.pageDownHover', 'editor.action.goToTopHover',
  'editor.action.goToBottomHover', 'editor.action.increaseHoverVerbosityLevel',
  'editor.action.decreaseHoverVerbosityLevel',
]);

// The hover actions Monaco registers (`getActions`), with their labels
// and default keybindings.
const HOVER_ACTIONS = [
  ['editor.action.showHover', 'Show or Focus Hover',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyI)]],
  ['editor.action.showDefinitionPreviewHover', 'Show Definition Preview Hover', []],
  ['editor.action.hideHover', 'Hide Hover', []],
  ['editor.action.scrollUpHover', 'Scroll Up Hover', [KeyCode.UpArrow]],
  ['editor.action.scrollDownHover', 'Scroll Down Hover', [KeyCode.DownArrow]],
  ['editor.action.scrollLeftHover', 'Scroll Left Hover', [KeyCode.LeftArrow]],
  ['editor.action.scrollRightHover', 'Scroll Right Hover', [KeyCode.RightArrow]],
  ['editor.action.pageUpHover', 'Page Up Hover',
    [KeyCode.PageUp, KeyMod.Alt | KeyCode.UpArrow]],
  ['editor.action.pageDownHover', 'Page Down Hover',
    [KeyCode.PageDown, KeyMod.Alt | KeyCode.DownArrow]],
  ['editor.action.goToTopHover', 'Go To Top Hover',
    [KeyCode.Home, KeyMod.CtrlCmd | KeyCode.UpArrow]],
  ['editor.action.goToBottomHover', 'Go To Bottom Hover',
    [KeyCode.End, KeyMod.CtrlCmd | KeyCode.DownArrow]],
  ['editor.action.increaseHoverVerbosityLevel', 'Increase Hover Verbosity Level', []],
  ['editor.action.decreaseHoverVerbosityLevel', 'Decrease Hover Verbosity Level', []],
];

/** `HoverVerbosityAction` of `monaco.languages`. */
const HoverVerbosityAction = { Increase: 0, Decrease: 1 };

/** `isMarkdownString`: a markdown string object, as Monaco tests it. */
function isMarkdownString(thing) {
  return !!thing && typeof thing === 'object'
    && typeof thing.value === 'string'
    && (typeof thing.isTrusted === 'boolean' || typeof thing.isTrusted === 'object'
      || thing.isTrusted === undefined)
    && (typeof thing.supportThemeIcons === 'boolean' || thing.supportThemeIcons === undefined)
    && (typeof thing.supportAlertSyntax === 'boolean' || thing.supportAlertSyntax === undefined);
}

/** `isEmptyMarkdownString` over one-or-many markdown strings. */
function isEmptyMarkdownString(oneOrMany) {
  if (isMarkdownString(oneOrMany)) return !oneOrMany.value;
  if (Array.isArray(oneOrMany)) return oneOrMany.every(isEmptyMarkdownString);
  return true;
}

/** The `hover` option as Monaco validates it (`EditorHover`). */
function validatedHoverOptions(value) {
  return hoverValidateOptions(value ?? null);
}

// The registered hover providers, asked in selector-score order.
const hoverProviders = new LanguageFeatureRegistry();

function registerHoverProvider(selector, provider) {
  return hoverProviders.register(selector, provider);
}

// -- Code actions (`editor/contrib/codeAction`) -----------------------------
//
// The computation (kind filtering, the comparator, documentation
// choice, the lightbulb oracle/placement/info, menu grouping) is the
// core's (`crates/rustaco-core/src/code_action.rs`); the widget DOM is
// Rust (`code_action_widget.rs`). This shell is Monaco's controller
// glue: `codeActionModel.js` (oracle, debounce, nearby quick fixes),
// `codeActionController.js` (update, menu, apply), `codeAction.js`
// (collection), `codeActionCommands.js` and the standalone provider
// wrapper's marker filtering.

const CODE_ACTION_IDS = new Set([
  'editor.action.quickFix', 'editor.action.codeAction',
  'editor.action.refactor', 'editor.action.sourceAction',
  'editor.action.organizeImports', 'editor.action.fixAll',
  'editor.action.autoFix',
]);

// The code-action actions Monaco registers (`getActions`), with their
// labels and default keybindings. Quick Fix and the code-action
// command are not editor actions, so they are not here.
const CODE_ACTION_ACTIONS = [
  ['editor.action.refactor', 'Refactor...',
    [IS_MAC ? KeyMod.WinCtrl | KeyMod.Shift | KeyCode.KeyR
      : KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyR],
    'editorHasCodeActionsProvider'],
  ['editor.action.sourceAction', 'Source Action...', [],
    'editorHasCodeActionsProvider'],
  ['editor.action.organizeImports', 'Organize Imports',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.KeyO],
    'supportedCodeAction =~ /(\\s|^)source\\.organizeImports\\b/'],
  ['editor.action.autoFix', 'Auto Fix...',
    [IS_MAC ? KeyMod.CtrlCmd | KeyMod.Alt | KeyCode.Period
      : KeyMod.Alt | KeyMod.Shift | KeyCode.Period],
    'supportedCodeAction =~ /(\\s|^)quickfix\\b/'],
  ['editor.action.fixAll', 'Fix All', [],
    'supportedCodeAction =~ /(\\s|^)source\\.fixAll\\b/'],
];

// The registered code action providers, asked in selector-score
// order, later registration first on a tie.
const codeActionProviders = new LanguageFeatureRegistry();

function registerCodeActionProvider(selector, provider, metadata) {
  const registration = codeActionProviders.register(selector, provider, { metadata });
  for (const editor of editors) editor.codeActionProvidersChanged();
  return {
    dispose: () => {
      registration.dispose();
      for (const editor of editors) editor.codeActionProvidersChanged();
    },
  };
}


// -- Rename, linked editing, word highlighting -------------------------------
//
// The computation (the skeleton decisions, widget geometry, candidate
// filtering and focus, mirror-sync edits, highlight options, merging
// and navigation, the standalone bulk-edit plan) is the core's
// (`crates/rustaco-core/src/rename.rs`); the widget DOM is Rust
// (`rename_widget.rs`). This shell is Monaco's controller glue:
// `rename.js` and `renameWidget.js`, `linkedEditing.js`, and
// `wordHighlighter.js` with its textual provider. The standalone
// editor has no bulk-edit preview handler, so
// `editor.rename.enablePreview` never shows a preview and
// CtrlCmd+Enter accepts like Enter.

// WordHighlighter's statics, shared across editors.
let wordHighlightQuery = null;
const wordHighlightStoredIds = new Map();

const RENAME_IDS = new Set([
  'editor.action.rename', 'acceptRenameInput', 'acceptRenameInputWithPreview',
  'cancelRenameInput', 'focusNextRenameSuggestion', 'focusPreviousRenameSuggestion',
  'editor.action.linkedEditing', 'cancelLinkedEditingInput',
  'editor.action.wordHighlight.next', 'editor.action.wordHighlight.prev',
  'editor.action.wordHighlight.trigger',
]);

// The actions Monaco registers (`getActions`), with labels and
// default keybindings. Only rename is in the context menu
// (`1_modification`, order 1.1).
const RENAME_ACTIONS = [
  ['editor.action.rename', 'Rename Symbol', [KeyCode.F2],
    'editorHasRenameProvider && !editorReadonly'],
  ['editor.action.linkedEditing', 'Start Linked Editing',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.F2],
    'editorHasRenameProvider && !editorReadonly'],
  ['editor.action.wordHighlight.next', 'Go to Next Symbol Highlight',
    [KeyCode.F7], 'hasWordHighlights'],
  ['editor.action.wordHighlight.prev', 'Go to Previous Symbol Highlight',
    [KeyMod.Shift | KeyCode.F7], 'hasWordHighlights'],
  ['editor.action.wordHighlight.trigger', 'Trigger Symbol Highlight', [], undefined],
];

/** A language-feature registry as Monaco's orders it (`web/languages.js`). */
function providerRegistry(onChange) {
  return new LanguageFeatureRegistry(onChange);
}

const renameProviders = providerRegistry();
const newSymbolNameProviders = providerRegistry();
const linkedEditingProviders = providerRegistry(() => {
  for (const editor of editors) editor.linkedProvidersChanged();
});
const linkedEditingDebounce = debounceInformation(linkedEditingProviders, undefined, 200);
// The textual document highlight provider, registered first with a
// `*` selector as Monaco's feature does, so user providers win.
const USUAL_WORD_SEPARATORS = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";
const textualHighlightProvider = {
  selector: { language: '*' },
  provideDocumentHighlights(model, position) {
    if (model.isDisposed()) return undefined;
    const word = model.getWordAtPosition(position);
    if (!word) return Promise.resolve([]);
    return model.findMatches(word.word, true, false, true, USUAL_WORD_SEPARATORS, false)
      .map((match) => ({ range: match.range, kind: 0 }));
  },
  provideMultiDocumentHighlights(primaryModel, position, otherModels) {
    if (primaryModel.isDisposed()) return undefined;
    const result = new Map();
    const word = primaryModel.getWordAtPosition(position);
    if (!word) return Promise.resolve(result);
    for (const model of [primaryModel, ...otherModels]) {
      if (model.isDisposed()) continue;
      const highlights = model
        .findMatches(word.word, true, false, true, USUAL_WORD_SEPARATORS, false)
        .map((match) => ({ range: match.range, kind: 0 }));
      if (highlights) result.set(model.uri, highlights);
    }
    return result;
  },
};
const documentHighlightProviders = providerRegistry();
documentHighlightProviders.register('*', textualHighlightProvider);
const multiDocumentHighlightProviders = providerRegistry();
multiDocumentHighlightProviders.register('*', textualHighlightProvider);

// -- Formatting (`editor/contrib/format`) -----------------------------------
//
// The computation (provider ordering and selector scoring, the
// synthetic document formatters, range merging, intersecting-edit
// recomputation, the worker's minimal edits over Monaco's LCS diff,
// the format-on-type trigger and cancellation rules) is the core's
// (`crates/rustaco-core/src/format.rs`); this shell is Monaco's
// controller glue: `format.js` (asking the selected provider under
// an editor-state cancellation token), `formatActions.js` (the two
// actions, format on type, format on paste and the old
// `editor.action.format` command) and `formattingEdit.js` (applying
// the edits). The standalone formatter selector picks the first
// ordered formatter and its progress service shows nothing, so
// there is no choice UI or progress here.

const FORMAT_IDS = new Set([
  'editor.action.formatDocument', 'editor.action.formatSelection',
  'editor.action.format',
]);

// The format actions Monaco registers (`getActions`), with their
// labels and default keybindings. Both are in the context menu's
// `1_modification` group; Format Selection only with a non-empty
// selection. On Linux, Format Document is CtrlCmd+Shift+I instead of Shift+Alt+F.
const IS_LINUX = /Linux/.test(navigator.platform || navigator.userAgent);
const FORMAT_ACTIONS = [
  ['editor.action.formatDocument', 'Format Document',
    [IS_LINUX ? KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyI
      : KeyMod.Shift | KeyMod.Alt | KeyCode.KeyF],
    '1_modification', 1.3],
  ['editor.action.formatSelection', 'Format Selection',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyF)],
    '1_modification', 1.31],
];

/** The same registry, for the formatting providers and the features
 * that shared it. */
function formatProviderRegistry(onChange) {
  return new LanguageFeatureRegistry(onChange);
}

const documentFormattingProviders = formatProviderRegistry();
const documentRangeFormattingProviders = formatProviderRegistry(() => {
  for (const editor of editors) editor.formatPasteProvidersChanged();
});
const onTypeFormattingProviders = formatProviderRegistry(() => {
  for (const editor of editors) editor.formatOnTypeProvidersChanged();
});

// -- Go to definition / references / document symbols ------------------------
//
// (`editor/contrib/gotoSymbol`, `editor/contrib/peekView`,
// `editor/contrib/documentSymbols`, the standalone quick outline of
// `editor/contrib/quickAccess`.) The references model, the navigation
// decision, the outline model and the quick-outline picks are the
// core's (`crates/rustaco-core/src/goto.rs`); the peek zone, the
// quick-input widget and the inline message DOM are the Rust view's
// (`goto_widget.rs`). This shell is Monaco's controller glue:
// `goToSymbol.js` (asking the providers), `goToCommands.js` (the
// actions), `peek/referencesController.js` (the peek widget's
// behaviour, its preview a second editor in the preview pane),
// `link/goToDefinitionAtPosition.js` (the Ctrl/Cmd definition link)
// and `gotoSymbolQuickAccess.js` (the quick outline). The peek
// widget is an overlay below its anchor line, not a true view zone:
// the lines below are not pushed down (recorded in the port plan).
//
// None of the navigation actions is an editor action in Monaco
// (`getAction` answers null for them; they are commands with
// keybindings and context-menu entries). Only
// `editor.action.quickOutline` is registered, as Monaco registers it.

const GOTO_IDS = new Set([
  'editor.action.revealDefinition', 'editor.action.revealDefinitionAside',
  'editor.action.peekDefinition', 'editor.action.revealDeclaration',
  'editor.action.peekDeclaration', 'editor.action.goToTypeDefinition',
  'editor.action.peekTypeDefinition', 'editor.action.goToImplementation',
  'editor.action.peekImplementation', 'editor.action.goToReferences',
  'editor.action.referenceSearch.trigger', 'editor.action.goToLocations',
  'editor.action.peekLocations', 'editor.action.findReferences',
  'editor.action.showReferences', 'editor.action.goToDeclaration',
  'editor.action.openDeclarationToTheSide', 'editor.action.previewDeclaration',
  'goToNextReference', 'goToPreviousReference', 'closeReferenceSearch',
  'togglePeekWidgetFocus', 'revealReference', 'openReferenceToSide',
  'openReference', 'goToNextReferenceFromEmbeddedEditor',
  'goToPreviousReferenceFromEmbeddedEditor', 'closeReferenceSearchEditor',
  'editor.gotoNextSymbolFromResult', 'editor.gotoNextSymbolFromResult.cancel',
  'editor.action.quickOutline',
  '_executeDefinitionProvider', '_executeDeclarationProvider',
  '_executeTypeDefinitionProvider', '_executeImplementationProvider',
  '_executeReferenceProvider', '_executeDocumentSymbolProvider',
]);

/** The navigation kind and shape of each go-to command. */
const GOTO_COMMANDS = {
  'editor.action.revealDefinition': { kind: 'definition' },
  'editor.action.revealDefinitionAside': { kind: 'definition', side: true },
  'editor.action.peekDefinition': { kind: 'definition', peek: true },
  'editor.action.revealDeclaration': { kind: 'declaration' },
  'editor.action.peekDeclaration': { kind: 'declaration', peek: true },
  'editor.action.goToTypeDefinition': { kind: 'typeDefinition' },
  'editor.action.peekTypeDefinition': { kind: 'typeDefinition', peek: true },
  'editor.action.goToImplementation': { kind: 'implementation' },
  'editor.action.peekImplementation': { kind: 'implementation', peek: true },
  'editor.action.goToReferences': { kind: 'references', compact: true },
  'editor.action.referenceSearch.trigger': { kind: 'references', peek: true },
  'editor.action.goToDeclaration': { kind: 'definition' },
  'editor.action.openDeclarationToTheSide': { kind: 'definition', side: true },
  'editor.action.previewDeclaration': { kind: 'definition', peek: true },
};

const gotoProvidersChanged = () => {
  for (const editor of editors) editor.gotoProvidersChanged();
};
const definitionProviders = formatProviderRegistry(gotoProvidersChanged);
const declarationProviders = formatProviderRegistry(gotoProvidersChanged);
const typeDefinitionProviders = formatProviderRegistry(gotoProvidersChanged);
const implementationProviders = formatProviderRegistry(gotoProvidersChanged);
const referenceProviders = formatProviderRegistry(gotoProvidersChanged);

// -- Quick access (`platform/quickinput`, `editor/contrib/quickAccess`) ----
//
// The standalone providers: help (the default provider), commands
// (`>`, F1), go to line/offset (`:`/`::`) and go to symbol (`@`).
// No workspace-symbol provider is registered standalone. The
// command palette makes the whole action registry observable, so
// the core line/word/multi-cursor actions Monaco registers are
// registered here too, with their labels, keybindings and
// writable preconditions; most run in the core already.

const QUICK_ACCESS_PROVIDERS = new Set([
  'help', 'commands', 'gotoLine', 'gotoOffset', 'outline',
]);

const anchorActions = new Set([
  'editor.action.cancelSelectionAnchor',
  'editor.action.goToSelectionAnchor',
  'editor.action.selectFromAnchorToCursor',
]);

const QUICK_ACCESS_IDS = new Set([
  'editor.action.quickCommand', 'editor.action.gotoLine',
  'editor.action.gotoOffset', 'editor.action.indentUsingTabs',
  'editor.action.indentUsingSpaces', 'editor.action.changeTabDisplaySize',
  'editor.action.showContextMenu', 'editor.action.toggleHighContrast',
  'editor.action.pasteAs', 'editor.action.pasteAsText',
  'editor.action.clipboardCopyWithSyntaxHighlightingAction',
  'editor.action.inspectTokens', 'editor.action.forceRetokenize',
  'editor.action.debugEditorGpuRenderer',
]);

/** The command palette's recently-used history (MRU counters,
 * workspace storage in Monaco, in memory standalone) and the
 * go-to-offset zero-based toggle. */
// (Per editor: Monaco's standalone storage does not carry either
// across editors; they live on the editor's goto state.)

/** Highlight spans (`{start, end}`) over a label, as sync parts. */
function quickInputParts(text, spans) {
  if (!text) return [];
  if (!spans?.length) return [{ text, highlight: false }];
  const out = [];
  let at = 0;
  for (const span of spans) {
    if (span.start > at) {
      out.push({ text: text.slice(at, span.start), highlight: false });
    }
    out.push({ text: text.slice(span.start, span.end), highlight: true });
    at = span.end;
  }
  if (at < text.length) out.push({ text: text.slice(at), highlight: false });
  return out;
}

/** A plain label row (the go-to line provider's only row). */
function quickInputLabelRow(item, label) {
  return {
    item,
    separator: '',
    ariaLabel: item.ariaLabel ?? label,
    label: quickInputParts(label, null),
    description: [],
    detail: [],
    icon: '',
    id: '',
    tooltip: '',
    keybinding: [],
    keybindingAria: '',
    deprecated: false,
    buttons: [],
    height: 22,
  };
}

/** `stripIcons`: remove `$(icon)` codicon references from a label. */
function stripIcons(label) {
  return label.replace(/\$\([^)]*\)\s?/g, '').trim();
}

// Monaco's action registration order (`getActions` order): the
// order its contributions register in, measured against the
// oracle. User actions append after the built-ins.
const ACTION_ORDER = [
  'editor.action.setSelectionAnchor', 'editor.action.goToSelectionAnchor', 'editor.action.selectFromAnchorToCursor',
  'editor.action.cancelSelectionAnchor', 'editor.action.selectToBracket', 'editor.action.jumpToBracket',
  'editor.action.removeBrackets', 'editor.action.moveCarretLeftAction', 'editor.action.moveCarretRightAction',
  'editor.action.transposeLetters', 'editor.action.clipboardCopyWithSyntaxHighlightingAction', 'editor.action.refactor',
  'editor.action.sourceAction', 'editor.action.organizeImports', 'editor.action.autoFix',
  'editor.action.fixAll', 'codelens.showLensesInCurrentLine', 'editor.action.hideColorPicker',
  'editor.action.insertColorWithStandaloneColorPicker', 'editor.action.commentLine', 'editor.action.addCommentLine',
  'editor.action.removeCommentLine', 'editor.action.blockComment', 'editor.action.showContextMenu',
  'cursorUndo', 'cursorRedo', 'editor.action.pasteAs',
  'editor.action.pasteAsText', 'actions.find', 'editor.action.nextMatchFindAction',
  'editor.action.previousMatchFindAction', 'editor.action.startFindReplaceAction', 'editor.actions.findWithArgs',
  'actions.findWithSelection', 'editor.action.goToMatchFindAction', 'editor.action.nextSelectionMatchFindAction',
  'editor.action.previousSelectionMatchFindAction', 'editor.unfold', 'editor.unfoldRecursively',
  'editor.fold', 'editor.foldRecursively', 'editor.toggleFoldRecursively',
  'editor.foldAll', 'editor.unfoldAll', 'editor.foldAllBlockComments',
  'editor.foldAllMarkerRegions', 'editor.unfoldAllMarkerRegions', 'editor.foldAllExcept',
  'editor.unfoldAllExcept', 'editor.toggleFold', 'editor.gotoParentFold',
  'editor.gotoPreviousFold', 'editor.gotoNextFold', 'editor.createFoldingRangeFromSelection',
  'editor.removeManualFoldingRanges', 'editor.toggleImportFold', 'editor.foldLevel1',
  'editor.foldLevel2', 'editor.foldLevel3', 'editor.foldLevel4',
  'editor.foldLevel5', 'editor.foldLevel6', 'editor.foldLevel7',
  'editor.action.fontZoomIn', 'editor.action.fontZoomOut', 'editor.action.fontZoomReset',
  'editor.action.formatDocument', 'editor.action.formatSelection', 'editor.action.marker.next',
  'editor.action.marker.prev', 'editor.action.marker.nextInFiles', 'editor.action.marker.prevInFiles',
  'editor.action.copyLinesUpAction', 'editor.action.copyLinesDownAction', 'editor.action.duplicateSelection',
  'editor.action.moveLinesUpAction', 'editor.action.moveLinesDownAction', 'editor.action.sortLinesAscending',
  'editor.action.sortLinesDescending', 'editor.action.removeDuplicateLines', 'editor.action.trimTrailingWhitespace',
  'editor.action.deleteLines', 'editor.action.indentLines', 'editor.action.outdentLines',
  'editor.action.insertLineBefore', 'editor.action.insertLineAfter', 'deleteAllLeft',
  'deleteAllRight', 'editor.action.joinLines', 'editor.action.transpose',
  'editor.action.transformToUppercase', 'editor.action.transformToLowercase', 'editor.action.reverseLines',
  'editor.action.transformToSnakecase', 'editor.action.transformToCamelcase', 'editor.action.transformToPascalcase',
  'editor.action.transformToTitlecase', 'editor.action.transformToKebabcase', 'editor.action.rename',
  'editor.action.triggerSuggest', 'editor.action.resetSuggestSize', 'editor.action.inlineSuggest.trigger',
  'editor.action.inlineSuggest.showNext', 'editor.action.inlineSuggest.showPrevious', 'editor.action.inlineSuggest.acceptNextWord',
  'editor.action.inlineSuggest.acceptNextLine', 'editor.action.inlineSuggest.commit', 'editor.action.inlineSuggest.commitAlternativeAction',
  'editor.action.inlineSuggest.toggleShowCollapsed', 'editor.action.inlineSuggest.hide', 'editor.action.inlineSuggest.jump',
  'editor.action.inlineSuggest.dev.extractRepro', 'editor.action.debugEditorGpuRenderer', 'editor.action.showHover',
  'editor.action.showDefinitionPreviewHover', 'editor.action.hideHover', 'editor.action.scrollUpHover',
  'editor.action.scrollDownHover', 'editor.action.scrollLeftHover', 'editor.action.scrollRightHover',
  'editor.action.pageUpHover', 'editor.action.pageDownHover', 'editor.action.goToTopHover',
  'editor.action.goToBottomHover', 'editor.action.increaseHoverVerbosityLevel', 'editor.action.decreaseHoverVerbosityLevel',
  'editor.action.indentationToSpaces', 'editor.action.indentationToTabs', 'editor.action.indentUsingTabs',
  'editor.action.indentUsingSpaces', 'editor.action.changeTabDisplaySize', 'editor.action.detectIndentation',
  'editor.action.reindentlines', 'editor.action.reindentselectedlines', 'editor.action.inPlaceReplace.up',
  'editor.action.inPlaceReplace.down', 'editor.action.insertFinalNewLine', 'expandLineSelection',
  'editor.action.linkedEditing', 'editor.action.openLink', 'editor.action.insertCursorAbove',
  'editor.action.insertCursorBelow', 'editor.action.insertCursorAtEndOfEachLineSelected', 'editor.action.addSelectionToNextFindMatch',
  'editor.action.addSelectionToPreviousFindMatch', 'editor.action.moveSelectionToNextFindMatch', 'editor.action.moveSelectionToPreviousFindMatch',
  'editor.action.selectHighlights', 'editor.action.changeAll', 'editor.action.addCursorsToBottom',
  'editor.action.addCursorsToTop', 'editor.action.focusNextCursor', 'editor.action.focusPreviousCursor',
  'editor.action.triggerParameterHints', 'editor.action.smartSelect.expand', 'editor.action.smartSelect.shrink',
  'editor.action.forceRetokenize', 'editor.action.wordHighlight.next', 'editor.action.wordHighlight.prev',
  'editor.action.wordHighlight.trigger', 'deleteInsideWord', 'editor.action.inspectTokens',
  'editor.action.gotoLine', 'editor.action.gotoOffset', 'editor.action.quickOutline',
  'editor.action.quickCommand', 'editor.action.toggleHighContrast',
];
const ACTION_ORDER_INDEX = new Map(ACTION_ORDER.map((id, i) => [id, i]));

// The core actions Monaco registers (`getActions`) that the
// palette lists: [id, label, keybindings, writableOnly,
// description]. They run in the core by id, except the
// quick-access/indentation ones above.
const CORE_ACTIONS = [
  ['editor.action.setSelectionAnchor', 'Set Selection Anchor',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyB)]],
  ['editor.action.goToSelectionAnchor', 'Go to Selection Anchor', []],
  ['editor.action.selectFromAnchorToCursor', 'Select from Anchor to Cursor',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyK)]],
  ['editor.action.cancelSelectionAnchor', 'Cancel Selection Anchor',
    [KeyCode.Escape]],
  ['editor.action.moveCarretLeftAction', 'Move Selected Text Left', [], true],
  ['editor.action.moveCarretRightAction', 'Move Selected Text Right', [], true],
  ['editor.action.transposeLetters', 'Transpose Letters', [], true],
  ['editor.action.clipboardCopyWithSyntaxHighlightingAction',
    'Copy with Syntax Highlighting', []],
  ['editor.action.showContextMenu', 'Show Editor Context Menu',
    [KeyMod.Shift | KeyCode.F10]],
  ['cursorUndo', 'Cursor Undo', [KeyMod.CtrlCmd | KeyCode.KeyU]],
  ['cursorRedo', 'Cursor Redo', []],
  ['editor.action.pasteAs', 'Paste As...', [], true],
  ['editor.action.pasteAsText', 'Paste as Text', [], true],
  ['editor.action.copyLinesUpAction', 'Copy Line Up',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyMod.Alt | KeyCode.UpArrow], true],
  ['editor.action.copyLinesDownAction', 'Copy Line Down',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyMod.Alt | KeyCode.DownArrow], true],
  ['editor.action.duplicateSelection', 'Duplicate Selection', [], true],
  ['editor.action.moveLinesUpAction', 'Move Line Up',
    [KeyMod.Alt | KeyCode.UpArrow], true],
  ['editor.action.moveLinesDownAction', 'Move Line Down',
    [KeyMod.Alt | KeyCode.DownArrow], true],
  ['editor.action.sortLinesAscending', 'Sort Lines Ascending', [], true],
  ['editor.action.sortLinesDescending', 'Sort Lines Descending', [], true],
  ['editor.action.removeDuplicateLines', 'Delete Duplicate Lines', [], true],
  ['editor.action.trimTrailingWhitespace', 'Trim Trailing Whitespace',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyX)],
    true],
  ['editor.action.deleteLines', 'Delete Line',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyK], true],
  ['editor.action.indentLines', 'Indent Line',
    [KeyMod.CtrlCmd | KeyCode.BracketRight], true],
  ['editor.action.outdentLines', 'Outdent Line',
    [KeyMod.CtrlCmd | KeyCode.BracketLeft], true],
  ['editor.action.insertLineBefore', 'Insert Line Above',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Enter], true],
  ['editor.action.insertLineAfter', 'Insert Line Below',
    [KeyMod.CtrlCmd | KeyCode.Enter], true],
  ['deleteAllLeft', 'Delete All Left',
    IS_MAC ? [KeyMod.WinCtrl | KeyCode.KeyK] : [], true],
  ['deleteAllRight', 'Delete All Right',
    IS_MAC ? [KeyMod.WinCtrl | KeyCode.KeyK] : [], true],
  ['editor.action.joinLines', 'Join Lines',
    IS_MAC ? [KeyMod.WinCtrl | KeyCode.KeyJ] : [], true],
  ['editor.action.transpose', 'Transpose Characters around the Cursor',
    [], true],
  ['editor.action.transformToUppercase', 'Transform to Uppercase', [], true],
  ['editor.action.transformToLowercase', 'Transform to Lowercase', [], true],
  ['editor.action.reverseLines', 'Reverse lines', [], true],
  ['editor.action.transformToSnakecase', 'Transform to Snake Case', [], true],
  ['editor.action.transformToCamelcase', 'Transform to Camel Case', [], true],
  ['editor.action.transformToPascalcase', 'Transform to Pascal Case', [], true],
  ['editor.action.transformToTitlecase', 'Transform to Title Case', [], true],
  ['editor.action.transformToKebabcase', 'Transform to Kebab Case', [], true],
  ['editor.action.debugEditorGpuRenderer',
    'Developer: Debug Editor GPU Renderer', []],
  ['editor.action.indentationToSpaces', 'Convert Indentation to Spaces',
    [], true, 'Convert the tab indentation to spaces.'],
  ['editor.action.indentationToTabs', 'Convert Indentation to Tabs',
    [], true, 'Convert the spaces indentation to tabs.'],
  ['editor.action.indentUsingTabs', 'Indent Using Tabs', [],
    false, 'Use indentation with tabs.'],
  ['editor.action.indentUsingSpaces', 'Indent Using Spaces', [],
    false, 'Use indentation with spaces.'],
  ['editor.action.changeTabDisplaySize', 'Change Tab Display Size', [],
    false, 'Change the space size equivalent of the tab.'],
  ['editor.action.detectIndentation', 'Detect Indentation from Content',
    [], false, 'Detect the indentation from content.'],
  ['editor.action.reindentlines', 'Reindent Lines', [],
    true, 'Reindent the lines of the editor.'],
  ['editor.action.reindentselectedlines', 'Reindent Selected Lines', [],
    true, 'Reindent the selected lines of the editor.'],
  ['editor.action.insertFinalNewLine', 'Insert Final New Line', [], true],
  ['expandLineSelection', 'Expand Line Selection',
    [KeyMod.CtrlCmd | KeyCode.KeyL]],
  ['editor.action.insertCursorAbove', 'Add Cursor Above',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.UpArrow]],
  ['editor.action.insertCursorBelow', 'Add Cursor Below',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.DownArrow]],
  ['editor.action.insertCursorAtEndOfEachLineSelected',
    'Add Cursors to Line Ends', [KeyMod.Shift | KeyMod.Alt | KeyCode.KeyI]],
  ['editor.action.addSelectionToNextFindMatch',
    'Add Selection to Next Find Match', [KeyMod.CtrlCmd | KeyCode.KeyD]],
  ['editor.action.addSelectionToPreviousFindMatch',
    'Add Selection to Previous Find Match', []],
  ['editor.action.moveSelectionToNextFindMatch',
    'Move Last Selection to Next Find Match',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyD)]],
  ['editor.action.moveSelectionToPreviousFindMatch',
    'Move Last Selection to Previous Find Match', []],
  ['editor.action.selectHighlights', 'Select All Occurrences of Find Match',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyL]],
  ['editor.action.changeAll', 'Change All Occurrences',
    [KeyMod.CtrlCmd | KeyCode.F2], true],
  ['editor.action.addCursorsToBottom', 'Add Cursors to Bottom', []],
  ['editor.action.addCursorsToTop', 'Add Cursors to Top', []],
  ['editor.action.focusNextCursor', 'Focus Next Cursor', [],
    false, 'Focuses the next cursor'],
  ['editor.action.focusPreviousCursor', 'Focus Previous Cursor', [],
    false, 'Focuses the previous cursor'],
  ['editor.action.forceRetokenize', 'Developer: Force Retokenize', []],
  ['deleteInsideWord', 'Delete Word', [], true, 'Delete the word at the cursor'],
  ['editor.action.inspectTokens', 'Developer: Inspect Tokens', []],
  ['editor.action.gotoLine', 'Go to Line/Column...',
    [IS_MAC ? KeyMod.WinCtrl | KeyCode.KeyG : KeyMod.CtrlCmd | KeyCode.KeyG]],
  ['editor.action.gotoOffset', 'Go to Offset...', []],
  ['editor.action.quickCommand', 'Command Palette', [KeyCode.F1]],
  ['editor.action.toggleHighContrast', 'Toggle High Contrast Theme', []],
];


const documentSymbolProviders = formatProviderRegistry(gotoProvidersChanged);

const GOTO_REGISTRIES = {
  definition: definitionProviders,
  declaration: declarationProviders,
  typeDefinition: typeDefinitionProviders,
  implementation: implementationProviders,
  references: referenceProviders,
};
const GOTO_METHODS = {
  definition: 'provideDefinition',
  declaration: 'provideDeclaration',
  typeDefinition: 'provideTypeDefinition',
  implementation: 'provideImplementation',
  references: 'provideReferences',
};

/** The peek layout Monaco persists (`peekViewLayout`), in memory in
 * the standalone editor. */

// -- Parameter hints, inlay hints, code lens --------------------------------
//
// (`editor/contrib/parameterHints`, `editor/contrib/inlayHints`,
// `editor/contrib/codelens`.) The computation (option validation,
// trigger merging and signature cycling, the widget render plan, the
// inlay anchor/ranges/layout/decoration plan and hover parts, the
// code lens sort/grouping/layout/children plan) is the core's
// (`crates/rustaco-core/src/hints.rs`); the parameter hints and code
// lens widget DOM is the Rust view's (`hints_widget.rs`), and inlay
// hints render as injected-text decorations in the view lines. This
// shell is Monaco's controller glue: `parameterHintsModel.js` (the
// 120ms delayer, trigger/retrigger characters, retriggering on
// cursor/content change), `inlayHintsController.js` (the debounced
// visible-range requests, the cache, the pressed modes, the link and
// double-click gestures) and `codelensController.js` (the debounced
// provide/resolve, the cache, the current-line picker). Code lens
// zones reserve height above their line in the view; the generic
// view-zone API remains the milestone 6 gap it was.

const PARAMETER_HINTS_IDS = new Set([
  'editor.action.triggerParameterHints', 'closeParameterHints',
  'showPrevParameterHint', 'showNextParameterHint',
  '_executeSignatureHelpProvider',
]);
const INLAY_HINTS_IDS = new Set(['_executeInlayHintProvider']);
const CODE_LENS_IDS = new Set([
  'codelens.showLensesInCurrentLine', '_executeCodeLensProvider',
]);

// The actions Monaco registers (`getActions`), with labels and
// default keybindings. The close/prev/next parameter hint commands
// and the `_execute*Provider` commands are not editor actions.
const PARAMETER_HINTS_ACTIONS = [
  ['editor.action.triggerParameterHints', 'Trigger Parameter Hints',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Space],
    'editorHasSignatureHelpProvider'],
];
const CODE_LENS_ACTIONS = [
  ['codelens.showLensesInCurrentLine',
    'Show CodeLens Commands for Current Line', [],
    'editorHasCodeLensProvider'],
];

const hintsProvidersChanged = () => {
  for (const editor of editors) editor.hintsProvidersChanged();
};
const signatureHelpProviders = formatProviderRegistry(hintsProvidersChanged);
const inlayHintsProviders = formatProviderRegistry(hintsProvidersChanged);
const inlayHintsDebounce = debounceInformation(inlayHintsProviders, 25, undefined);
const codeLensProviders = formatProviderRegistry(hintsProvidersChanged);
const codeLensDebounce = debounceInformation(codeLensProviders, 250, undefined);

// -- Links (`editor/contrib/links`) -----------------------------------------
//
// The union, hover message, gesture modifiers and opener decision
// are the core's (`links.rs`); this shell is `links.js` /
// `getLinks.js`. There is no built-in URL detection in the
// standalone editor: links come only from registered providers.

const LINKS_IDS = new Set(['editor.action.openLink', '_executeLinkProvider']);

const linksProvidersChanged = () => {
  for (const editor of editors) editor.linksProvidersChanged();
};
const linkProviders = formatProviderRegistry(linksProvidersChanged);
const linksDebounce = debounceInformation(linkProviders, 1000, 4000);
// The editor worker service's default link provider (`{language:
// '*', hasAccessToAllModels: true}`): `$computeLinks` in the
// pinned editor worker (web/editor-worker.js). Registered before
// any user provider.
linkProviders.register({ language: '*', hasAccessToAllModels: true }, {
  provideLinks: (model) => computeLinksInWorker(model),
});

// -- Color picker (`editor/contrib/colorPicker`) -----------------------------
//
// Conversions, detection and presentations are the core's
// (`color_picker.rs`); the widget DOM is Rust (`color_widget.rs`).

const COLOR_IDS = new Set([
  'editor.action.showOrFocusStandaloneColorPicker',
  'editor.action.hideColorPicker',
  'editor.action.insertColorWithStandaloneColorPicker',
  '_executeDocumentColorProvider',
  '_executeColorPresentationProvider',
]);
const COLOR_DECORATION_MARKER = Object.create({});
const colorsProvidersChanged = () => {
  for (const editor of editors) editor.colorsProvidersChanged();
};
const colorProviders = formatProviderRegistry(colorsProvidersChanged);
const colorDebounce = debounceInformation(colorProviders, 1000, undefined);
const defaultColorProvider = {
  __isDefaultColorProvider: true,
  provideDocumentColors(model) {
    return computeDefaultColors(model.getValue());
  },
  provideColorPresentations(_model, colorInfo) {
    const { red, green, blue, alpha } = colorInfo.color;
    return defaultColorPresentations(colorInfo.range, [red, green, blue, alpha]);
  },
};
colorProviders.register('*', defaultColorProvider);

// -- Semantic tokens (`editor/contrib/semanticTokens`) ----------------------
//
// Decoding, styling, merging and edits validation are the core's
// (`semantic_tokens.rs`). This shell is Monaco's
// `DocumentSemanticTokensFeature` (one watcher per model) and the
// viewport contribution's glue. The adaptive debounce is approximated
// by Monaco's minimum delays (300ms document, 100ms range).

const SEMANTIC_IDS = new Set([
  '_provideDocumentSemanticTokensLegend',
  '_provideDocumentSemanticTokens',
  '_provideDocumentRangeSemanticTokensLegend',
  '_provideDocumentRangeSemanticTokens',
]);

const isSemanticTokens = (v) => !!v && !!v.data;
const isSemanticTokensEdits = (v) => !!v && Array.isArray(v.edits);

/** `isSemanticColoringEnabled`: a boolean setting wins; otherwise the
 * standalone theme's `semanticHighlighting`, which is always false. */
const semanticColoringEnabled = () => {
  const setting = modelService.semanticHighlightingSetting();
  return typeof setting === 'boolean' ? setting : false;
};

const semanticLegendCache = new Map();
const semanticLegendJson = (provider) => {
  let json = semanticLegendCache.get(provider);
  if (json === undefined) {
    const legend = provider.getLegend() ?? {};
    json = JSON.stringify({
      tokenTypes: legend.tokenTypes ?? [],
      tokenModifiers: legend.tokenModifiers ?? [],
    });
    semanticLegendCache.set(provider, json);
  }
  return json;
};

const semanticRenderModel = (model) => {
  for (const editor of editors) editor.semanticTokensChanged?.(model);
};

/** `getDocumentSemanticTokens`: the highest-score group, asked in
 * parallel; the first tokens (or first error) in group order wins. */
async function getDocumentSemanticTokens(model, lastProvider, lastResultId, token) {
  const groups = documentSemanticTokensProviders.orderedGroups(model);
  const providers = groups.length > 0 ? groups[0] : [];
  const results = await Promise.all(providers.map(async (provider) => {
    let result;
    let error = null;
    try {
      result = await provider.provideDocumentSemanticTokens(
        model, provider === lastProvider ? lastResultId : null, token);
    } catch (err) {
      error = err;
      result = null;
    }
    if (!result || (!isSemanticTokens(result) && !isSemanticTokensEdits(result))) {
      result = null;
    }
    return { provider, tokens: result, error };
  }));
  for (const result of results) {
    if (result.error) throw result.error;
    if (result.tokens) return result;
  }
  return results.length > 0 ? results[0] : null;
}

/** `getDocumentRangeSemanticTokens`: errors become null. */
async function getDocumentRangeSemanticTokens(model, range, token) {
  const groups = documentRangeSemanticTokensProviders.orderedGroups(model);
  const providers = groups.length > 0 ? groups[0] : [];
  const results = await Promise.all(providers.map(async (provider) => {
    let result;
    try {
      result = await provider.provideDocumentRangeSemanticTokens(model, range, token);
    } catch {
      result = null;
    }
    if (!result || !isSemanticTokens(result)) result = null;
    return { provider, tokens: result };
  }));
  for (const result of results) {
    if (result.tokens) return result;
  }
  return results.length > 0 ? results[0] : null;
}

const encodeSemanticTokensDto = (data) => {
  const dest = new Uint32Array(3 + data.length);
  dest[0] = 0;
  dest[1] = 1; // EncodedSemanticTokensType.Full
  dest[2] = data.length;
  dest.set(data, 3);
  return new Uint8Array(dest.buffer);
};

/** `ModelSemanticColoring`: one watcher per model. */
class ModelSemanticColoring {
  constructor(model) {
    this.model = model;
    this.relevantProviders = new Set();
    this.disposed = false;
    this.timer = 0;
    this.scheduled = false;
    this.currentResponse = null;
    this.requestTokenSource = null;
    this.providersChangedDuringRequest = false;
    this.listeners = [];
    this.updateRelevantProviders();
    const scheduleDebounced = () => {
      if (!this.scheduled) this.schedule(semanticDocumentDebounce.get(this.model));
    };
    this.listeners.push(model.onDidChangeContent(scheduleDebounced));
    this.listeners.push(model.onDidChangeAttached(scheduleDebounced));
    this.listeners.push(model.onDidChangeLanguage(() => {
      if (this.currentResponse) {
        this.currentResponse.provider
          .releaseDocumentSemanticTokens(this.currentResponse.resultId);
        this.currentResponse = null;
      }
      this.requestTokenSource?.cancel();
      this.requestTokenSource = null;
      this.setTokens(null, null, []);
      this.updateRelevantProviders();
      this.schedule(0);
    }));
    this.schedule(0);
  }

  schedule(delay) {
    clearTimeout(this.timer);
    this.scheduled = true;
    this.timer = setTimeout(() => {
      this.scheduled = false;
      this.fetchNow();
    }, delay);
  }

  handleThemeChange() {
    this.setTokens(null, null, []);
    this.schedule(semanticDocumentDebounce.get(this.model));
  }

  handleRegistryChange() {
    this.updateRelevantProviders();
    this.schedule(semanticDocumentDebounce.get(this.model));
  }

  handleProviderDidChange(provider) {
    if (!this.relevantProviders.has(provider)) return;
    if (this.requestTokenSource) {
      this.providersChangedDuringRequest = true;
      return;
    }
    this.schedule(0);
  }

  updateRelevantProviders() {
    this.relevantProviders = new Set(documentSemanticTokensProviders.all(this.model));
  }

  dispose() {
    if (this.currentResponse) {
      this.currentResponse.provider
        .releaseDocumentSemanticTokens(this.currentResponse.resultId);
      this.currentResponse = null;
    }
    this.requestTokenSource?.cancel();
    this.requestTokenSource = null;
    clearTimeout(this.timer);
    this.scheduled = false;
    this.setTokens(null, null, []);
    this.disposed = true;
    for (const listener of this.listeners.splice(0)) listener.dispose();
  }

  fetchNow() {
    if (this.requestTokenSource) return;
    if (!documentSemanticTokensProviders.has(this.model)) {
      if (this.currentResponse) {
        this.model.core.setSemanticTokens(null, '', false);
        semanticRenderModel(this.model);
      }
      return;
    }
    if (!this.model.isAttachedToEditor()) return;
    const tokenSource = new CancellationTokenSource();
    const lastProvider = this.currentResponse?.provider ?? null;
    const lastResultId = this.currentResponse?.resultId || null;
    const request = getDocumentSemanticTokens(
      this.model, lastProvider, lastResultId, tokenSource.token);
    this.requestTokenSource = tokenSource;
    this.providersChangedDuringRequest = false;
    const pendingChanges = [];
    const listener = this.model.onDidChangeContent((e) => pendingChanges.push(e));
    const started = Date.now();
    request.then((res) => {
      semanticDocumentDebounce.update(this.model, Date.now() - started);
      this.requestTokenSource = null;
      listener.dispose();
      if (!res) this.setTokens(null, null, pendingChanges);
      else this.setTokens(res.provider, res.tokens || null, pendingChanges);
    }, () => {
      // Errors mean the result is temporarily not available.
      this.requestTokenSource = null;
      listener.dispose();
      if ((pendingChanges.length > 0 || this.providersChangedDuringRequest)
        && !this.scheduled) {
        this.schedule(semanticDocumentDebounce.get(this.model));
      }
    });
  }

  setTokens(provider, tokens, pendingChanges) {
    const currentResponse = this.currentResponse;
    const rescheduleIfNeeded = () => {
      if ((pendingChanges.length > 0 || this.providersChangedDuringRequest)
        && !this.scheduled) {
        this.schedule(semanticDocumentDebounce.get(this.model));
      }
    };
    if (this.currentResponse) {
      this.currentResponse.provider
        .releaseDocumentSemanticTokens(this.currentResponse.resultId);
      this.currentResponse = null;
    }
    if (this.disposed) {
      if (provider && tokens) provider.releaseDocumentSemanticTokens(tokens.resultId);
      return;
    }
    if (!provider) {
      this.model.core.setSemanticTokens(null, '', false);
      semanticRenderModel(this.model);
      return;
    }
    if (!tokens) {
      semanticLegendJson(provider);
      this.model.core.setSemanticTokens(null, '', true);
      semanticRenderModel(this.model);
      rescheduleIfNeeded();
      return;
    }
    if (isSemanticTokensEdits(tokens)) {
      const rejectInvalidEdits = (requestFullRefresh) => {
        provider.releaseDocumentSemanticTokens(tokens.resultId);
        this.model.core.setSemanticTokens(null, '', true);
        semanticRenderModel(this.model);
        if (requestFullRefresh) this.schedule(0);
      };
      if (!currentResponse) {
        rejectInvalidEdits(false);
        return;
      }
      if (tokens.edits.length === 0) {
        tokens = { resultId: tokens.resultId, data: currentResponse.data };
      } else {
        let data;
        try {
          data = applySemanticTokenEdits(
            Array.from(currentResponse.data),
            JSON.stringify(tokens.edits.map((edit) => ({
              start: edit.start,
              deleteCount: edit.deleteCount,
              data: edit.data ? Array.from(edit.data) : undefined,
            }))));
        } catch {
          rejectInvalidEdits(true);
          return;
        }
        tokens = { resultId: tokens.resultId, data: new Uint32Array(data) };
      }
    }
    if (isSemanticTokens(tokens)) {
      this.currentResponse = {
        provider, resultId: tokens.resultId, data: tokens.data,
      };
      this.model.core.setSemanticTokens(
        Array.from(tokens.data), semanticLegendJson(provider), true);
      semanticRenderModel(this.model);
    } else {
      this.model.core.setSemanticTokens(null, '', true);
      semanticRenderModel(this.model);
    }
    rescheduleIfNeeded();
  }
}

const semanticWatchers = new Map();
let semanticProviderListeners = [];

const semanticHandleSettingOrThemeChange = (themeChanged) => {
  if (themeChanged) semanticLegendCache.clear();
  for (const model of modelService.getModels()) {
    if (model.isDisposed()) continue;
    const current = semanticWatchers.get(model);
    if (semanticColoringEnabled()) {
      if (!current) semanticWatchers.set(model, new ModelSemanticColoring(model));
      else if (themeChanged) current.handleThemeChange();
    } else if (current) {
      current.dispose();
      semanticWatchers.delete(model);
    }
  }
  for (const editor of editors) editor.semanticSettingOrThemeChanged?.(themeChanged);
};

const semanticBindProviderListeners = () => {
  for (const listener of semanticProviderListeners.splice(0)) listener.dispose();
  for (const provider of documentSemanticTokensProviders.allNoModel()) {
    if (typeof provider.onDidChange === 'function') {
      semanticProviderListeners.push(provider.onDidChange(() => {
        for (const watcher of semanticWatchers.values()) {
          watcher.handleProviderDidChange(provider);
        }
      }));
    }
  }
};

const documentSemanticTokensProviders = formatProviderRegistry(() => {
  semanticBindProviderListeners();
  for (const watcher of semanticWatchers.values()) watcher.handleRegistryChange();
});
const documentRangeSemanticTokensProviders = formatProviderRegistry(() => {
  for (const editor of editors) editor.semanticRangeProvidersChanged?.();
});
const semanticDocumentDebounce = debounceInformation(documentSemanticTokensProviders, 300, 2000);
const semanticRangeDebounce = debounceInformation(documentRangeSemanticTokensProviders, 100, 500);

modelService.onModelAdded((model) => {
  if (semanticColoringEnabled()) {
    semanticWatchers.set(model, new ModelSemanticColoring(model));
  }
});
modelService.onModelRemoved((model) => {
  const watcher = semanticWatchers.get(model);
  if (watcher) {
    watcher.dispose();
    semanticWatchers.delete(model);
  }
});
onDidChangeTheme(() => semanticHandleSettingOrThemeChange(true));

/** The `_provide…SemanticTokens…` commands. */
async function runSemanticCommand(id, payload, rangeArg) {
  const uri = payload;
  const range = rangeArg;
  const model = uri ? modelService.getModel(uri) : null;
  if (!model) return undefined;
  const noneToken = new CancellationTokenSource().token;
  if (id === '_provideDocumentSemanticTokensLegend') {
    const groups = documentSemanticTokensProviders.orderedGroups(model);
    if (groups.length === 0) {
      return runSemanticCommand('_provideDocumentRangeSemanticTokensLegend', uri);
    }
    return groups[0][0].getLegend();
  }
  if (id === '_provideDocumentSemanticTokens') {
    if (!documentSemanticTokensProviders.has(model)) {
      return runSemanticCommand('_provideDocumentRangeSemanticTokens',
        uri, model.getFullModelRange());
    }
    const result = await getDocumentSemanticTokens(model, null, null, noneToken);
    if (!result || !result.tokens || !isSemanticTokens(result.tokens)) return undefined;
    const buff = encodeSemanticTokensDto(result.tokens.data);
    if (result.tokens.resultId) {
      result.provider.releaseDocumentSemanticTokens(result.tokens.resultId);
    }
    return buff;
  }
  if (id === '_provideDocumentRangeSemanticTokensLegend') {
    const groups = documentRangeSemanticTokensProviders.orderedGroups(model);
    const providers = groups.length > 0 ? groups[0] : [];
    if (providers.length === 0) return undefined;
    if (providers.length === 1) return providers[0].getLegend();
    if (!range || typeof range.startLineNumber !== 'number') {
      console.warn('provideDocumentRangeSemanticTokensLegend might be out-of-sync '
        + 'with provideDocumentRangeSemanticTokens unless a range argument is passed in');
      return providers[0].getLegend();
    }
    const result = await getDocumentRangeSemanticTokens(
      model, Range.lift(range), noneToken);
    return result ? result.provider.getLegend() : undefined;
  }
  // _provideDocumentRangeSemanticTokens
  if (!range || typeof range.startLineNumber !== 'number') return undefined;
  const result = await getDocumentRangeSemanticTokens(
    model, Range.lift(range), noneToken);
  if (!result || !result.tokens) return undefined;
  return encodeSemanticTokensDto(result.tokens.data);
}


// -- Small contribs ----------------------------------------------------------
//
// `comment`, `bracketMatching`, `smartSelect`, `gotoError`,
// `inPlaceReplace`, `fontZoom`, `toggleTabFocusMode`, `placeholderText`,
// `message`, `readOnlyMessage`, `longLinesHelper` and
// `unicodeHighlighter`. The computations are the core's
// (`crates/rustaco-core/src/misc.rs`); this is Monaco's controller glue.
// Recorded gaps: bracket matching and smart select scan the plain text
// (Monaco's bracket tree skips brackets in strings and comments);
// in-place replace has no worker value-set navigation in the standalone
// editor either, so it is a no-op here too; the marker widget is a
// simplified peek; unicode highlighting uses a subset of Monaco's
// ambiguous-character table and does not filter by token type.

const MISC_IDS = new Set([
  'editor.action.commentLine', 'editor.action.addCommentLine',
  'editor.action.removeCommentLine', 'editor.action.blockComment',
  'editor.action.jumpToBracket', 'editor.action.selectToBracket',
  'editor.action.removeBrackets',
  'editor.action.smartSelect.expand', 'editor.action.smartSelect.shrink',
  'editor.action.smartSelect.grow',
  'editor.action.marker.next', 'editor.action.marker.prev',
  'editor.action.marker.nextInFiles', 'editor.action.marker.prevInFiles',
  'editor.action.inPlaceReplace.up', 'editor.action.inPlaceReplace.down',
  'editor.action.fontZoomIn', 'editor.action.fontZoomOut',
  'editor.action.fontZoomReset', 'editor.action.toggleTabFocusMode',
  'leaveEditorMessage',
  'editor.action.unicodeHighlight.showExcludeOptions',
  'jumpToNextSnippetPlaceholder', 'jumpToPrevSnippetPlaceholder',
  'leaveSnippet', 'acceptSnippet',
]);

const MISC_ACTIONS = [
  ['editor.action.commentLine', 'Toggle Line Comment',
    [KeyMod.CtrlCmd | KeyCode.Slash]],
  ['editor.action.addCommentLine', 'Add Line Comment',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyC)]],
  ['editor.action.removeCommentLine', 'Remove Line Comment',
    [KeyMod.chord(KeyMod.CtrlCmd | KeyCode.KeyK, KeyMod.CtrlCmd | KeyCode.KeyU)]],
  ['editor.action.blockComment', 'Toggle Block Comment',
    [IS_LINUX ? KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyA
      : KeyMod.Shift | KeyMod.Alt | KeyCode.KeyA]],
  ['editor.action.jumpToBracket', 'Go to Bracket',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Backslash]],
  ['editor.action.selectToBracket', 'Select to Bracket', []],
  ['editor.action.removeBrackets', 'Remove Brackets',
    [KeyMod.CtrlCmd | KeyMod.Alt | KeyCode.Backspace]],
  ['editor.action.smartSelect.expand', 'Expand Selection',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.RightArrow]],
  ['editor.action.smartSelect.shrink', 'Shrink Selection',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.LeftArrow]],
  ['editor.action.marker.next', 'Go to Next Problem (Error, Warning, Info)',
    [KeyMod.Alt | KeyCode.F8]],
  ['editor.action.marker.prev', 'Go to Previous Problem (Error, Warning, Info)',
    [KeyMod.Shift | KeyMod.Alt | KeyCode.F8]],
  ['editor.action.marker.nextInFiles',
    'Go to Next Problem in Files (Error, Warning, Info)', [KeyCode.F8]],
  ['editor.action.marker.prevInFiles',
    'Go to Previous Problem in Files (Error, Warning, Info)',
    [KeyMod.Shift | KeyCode.F8]],
  ['editor.action.inPlaceReplace.up', 'Replace with Previous Value',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Comma]],
  ['editor.action.inPlaceReplace.down', 'Replace with Next Value',
    [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Period]],
  ['editor.action.fontZoomIn', 'Increase Editor Font Size', []],
  ['editor.action.fontZoomOut', 'Decrease Editor Font Size', []],
  ['editor.action.fontZoomReset', 'Reset Editor Font Size', []],
];

const selectionRangeProviders = providerRegistry();

/** Monaco's `ComputedEditorOptions` (`IComputedEditorOptions`). */
class ComputedEditorOptions {
  constructor(values) { this._values = values; }
  get(id) { return this._values[id]; }
}

// `EditorZoom` (web/font-info.js) is the global zoom level; every
// editor subscribes to its change event in its constructor.

/** `TabFocus`: the global tab-focus mode. */
const tabFocus = { enabled: false };

/** `EditorState`: a snapshot that validates against the editor. */
class EditorState {
  constructor(editor, flags) {
    this._model = flags & 1 ? editor.getModel() : null;
    this._version = this._model?.getVersionId();
    this._position = flags & 4 ? editor.getPosition() : null;
    this._selection = flags & 2 ? editor.getSelection() : null;
    this._scrollTop = flags & 8 ? editor.getScrollTop() : null;
    this._scrollLeft = flags & 8 ? editor.getScrollLeft() : null;
  }

  validate(editor) {
    if (this._model && editor.getModel() !== this._model) return false;
    if (this._version !== undefined
      && this._model.getVersionId() !== this._version) return false;
    if (this._position && !editor.getPosition()?.equals(this._position)) return false;
    if (this._selection && !editor.getSelection()?.equalsSelection(this._selection)) {
      return false;
    }
    return true;
  }
}


// -- Inline completions (`editor/contrib/inlineCompletions`) -----------------
//
// The ghost-text computation (computeGhostText, visibility, partial
// accept, option validation) is the core's
// (`crates/rustaco-core/src/inline_completions.rs`); the additional
// lines and hints toolbar DOM is the Rust view's
// (`inline_widget.rs`), and the inline ghost text itself renders as
// injected-text decorations, as Monaco's GhostTextView does. This
// shell is Monaco's controller glue: `inlineCompletionsController.js`
// (triggers, context keys), `inlineCompletionsModel.js` (state,
// accept/partial accept, next/previous), `inlineCompletionsSource.js`
// (debounced fetching) and `provideInlineCompletions.js` (provider
// collection, yieldsTo/excludes groups). Inline edits
// (`isInlineEdit`, the inlineEdits views), jump-to items, hint-only
// items, completeBracketPairs, cross-file items, the hover toolbar
// participant and the accessible view are recorded gaps in the port
// plan; ghost text is the landed subset.

const INLINE_IDS = new Set([
  'editor.action.inlineSuggest.trigger',
  'editor.action.inlineSuggest.showNext',
  'editor.action.inlineSuggest.showPrevious',
  'editor.action.inlineSuggest.acceptNextWord',
  'editor.action.inlineSuggest.acceptNextLine',
  'editor.action.inlineSuggest.commit',
  'editor.action.inlineSuggest.commitAlternativeAction',
  'editor.action.inlineSuggest.hide',
  'editor.action.inlineSuggest.jump',
  'editor.action.inlineSuggest.toggleShowCollapsed',
  'editor.action.inlineSuggest.toggleAlwaysShowToolbar',
  'editor.action.inlineSuggest.dev.extractRepro',
]);

// The inline completion actions Monaco registers (`getActions`),
// with their labels and default keybindings. The trigger, toggle
// and dev actions have no default keybinding; accept-next-line's
// keybinding is unbound in Monaco too.
const INLINE_ACTIONS = [
  ['editor.action.inlineSuggest.trigger', 'Trigger Inline Suggestion', []],
  ['editor.action.inlineSuggest.showNext', 'Show Next Inline Suggestion',
    [KeyMod.Alt | KeyCode.BracketRight]],
  ['editor.action.inlineSuggest.showPrevious', 'Show Previous Inline Suggestion',
    [KeyMod.Alt | KeyCode.BracketLeft]],
  ['editor.action.inlineSuggest.acceptNextWord', 'Accept Next Word Of Inline Suggestion',
    [KeyMod.CtrlCmd | KeyCode.RightArrow]],
  ['editor.action.inlineSuggest.acceptNextLine', 'Accept Next Line Of Inline Suggestion', []],
  ['editor.action.inlineSuggest.commit', 'Accept Inline Suggestion', [KeyCode.Tab]],
  ['editor.action.inlineSuggest.commitAlternativeAction',
    'Accept Inline Suggestion Alternative Action', [KeyMod.Shift | KeyCode.Tab]],
  ['editor.action.inlineSuggest.hide', 'Hide Inline Suggestion', [KeyCode.Escape]],
  ['editor.action.inlineSuggest.jump', 'Jump to next inline edit', [KeyCode.Tab]],
  ['editor.action.inlineSuggest.toggleShowCollapsed',
    'Toggle Inline Suggestions Show Collapsed', []],
  ['editor.action.inlineSuggest.dev.extractRepro',
    'Developer: Extract Inline Suggest State', []],
];

// The registered inline completions providers, asked in
// selector-score order.
const inlineProviders = new LanguageFeatureRegistry();

function registerInlineCompletionsProvider(selector, provider) {
  const registration = inlineProviders.register(selector, provider);
  const entry = registration.entry;
  if (typeof provider?.onDidChangeInlineCompletions === 'function') {
    entry.subscription = provider.onDidChangeInlineCompletions((changeHint) => {
      for (const editor of editors) editor.inlineProviderChanged(entry, changeHint);
    });
  }
  return {
    dispose: () => {
      registration.dispose();
      entry.subscription?.dispose?.();
      for (const editor of editors) editor.inlineProviderDisposed(entry);
    },
  };
}

/** `EditDeltaInfo` (`textModelEditSource.js`): the line/character
 * delta an inline completion would make, handed to
 * `handleItemDidShow`. `fromText` counts `\n` line breaks only, as
 * `TextLength.ofText` does. */
class EditDeltaInfo {
  static fromText(text) {
    let linesAdded = 0;
    for (const c of text) {
      if (c === '\n') linesAdded++;
    }
    return new EditDeltaInfo(linesAdded, 0, text.length, 0);
  }

  static tryCreate(linesAdded, linesRemoved, charsAdded, charsRemoved) {
    if (linesAdded === undefined || linesRemoved === undefined
      || charsAdded === undefined || charsRemoved === undefined) {
      return undefined;
    }
    return new EditDeltaInfo(linesAdded, linesRemoved, charsAdded, charsRemoved);
  }

  constructor(linesAdded, linesRemoved, charsAdded, charsRemoved) {
    this.linesAdded = linesAdded;
    this.linesRemoved = linesRemoved;
    this.charsAdded = charsAdded;
    this.charsRemoved = charsRemoved;
  }
}

/** `SelectedSuggestionInfo` (`languages.js`). */
class SelectedSuggestionInfo {
  constructor(range, text, completionKind, isSnippetText) {
    this.range = range;
    this.text = text;
    this.completionKind = completionKind;
    this.isSnippetText = isSnippetText;
  }

  equals(other) {
    return this.text === other.text
      && this.completionKind === other.completionKind
      && this.isSnippetText === other.isSnippetText
      && Range.equalsRange(this.range, other.range);
  }
}

/** `DynamicCssRules` (`editorDom.js`): ref-counted generated classes
 * for inlay hint styles, `dyn-rule-<instance>-<counter>`. Rules are
 * kept for the editor's life instead of garbage-collected after a
 * second, so a style element per distinct property set remains. */
let dynamicCssRulesCount = 0;
class DynamicCssRules {
  #instanceId = ++dynamicCssRulesCount;
  #counter = 0;
  #rules = new Map();
  createClassNameRef(properties) {
    const key = JSON.stringify(properties);
    let rule = this.#rules.get(key);
    if (!rule) {
      const className = `dyn-rule-${this.#instanceId}-${this.#counter++}`;
      const style = document.createElement('style');
      const declarations = Object.entries(properties)
        .map(([prop, value]) => `\n\t${prop.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}: ${value};`)
        .join('');
      style.textContent = `.${className} {${declarations}\n}`;
      document.head.append(style);
      rule = { className, style };
      this.#rules.set(key, rule);
    }
    return { className: rule.className, dispose: () => {} };
  }
  dispose() {
    for (const rule of this.#rules.values()) rule.style.remove();
    this.#rules.clear();
  }
}

/** The inlay hints cache (`InlayHintsCache`, LRU 50 by uri+version)
 * and the code lens cache (`CodeLensCache`, LRU 20 by uri), shared
 * across editors as Monaco's singletons are. The code lens cache's
 * storage persistence is not ported. */
const inlayHintsCache = new Map();
const codeLensCache = new Map();
function cacheSet(cache, key, value, limit) {
  cache.delete(key);
  cache.set(key, value);
  while (cache.size > limit) cache.delete(cache.keys().next().value);
}

const peekLayout = { ratio: 0.7, height: 18 };

/** One provider result entry as a link: `{uri, range,
 * targetSelectionRange?, originSelectionRange?}` with the URI parts
 * the core's references model sorts by. */
function gotoLink(entry) {
  if (!entry || !entry.uri || !entry.range) return null;
  const uri = entry.uri;
  const range = Range.lift(entry.range);
  const link = {
    uri: uri.toString(),
    scheme: uri.scheme ?? '',
    authority: uri.authority ?? '',
    path: uri.path ?? '',
    query: uri.query ?? '',
    fragment: uri.fragment ?? '',
    fsPath: uri.fsPath ?? uri.path ?? '',
    range,
    resource: uri,
  };
  if (entry.targetSelectionRange) {
    link.targetSelectionRange = Range.lift(entry.targetSelectionRange);
  }
  if (entry.originSelectionRange) {
    link.originSelectionRange = Range.lift(entry.originSelectionRange);
  }
  return link;
}

function gotoLinkSync(link) {
  const sync = {
    uri: link.uri, scheme: link.scheme, authority: link.authority,
    path: link.path, query: link.query, fragment: link.fragment,
    fsPath: link.fsPath, range: link.range,
  };
  if (link.targetSelectionRange) sync.targetSelectionRange = link.targetSelectionRange;
  if (link.originSelectionRange) sync.originSelectionRange = link.originSelectionRange;
  return sync;
}

/** `getDefinitionsAtPosition` and its siblings (`goToSymbol.js`):
 * the ordered providers are asked in turn, a single location or an
 * array is flattened, errors are unexpected external errors and
 * count as no result, and internal-scheme locations are filtered.
 * References take the context (and the compact re-ask). */
async function gotoCollect(kind, model, position, token, compact = false) {
  const providers = GOTO_REGISTRIES[kind].ordered(model);
  const method = GOTO_METHODS[kind];
  const ask = async (includeDeclaration) => {
    const links = [];
    for (const provider of providers) {
      if (token?.isCancellationRequested) break;
      let result;
      try {
        result = kind === 'references'
          ? await provider[method](model, position, { includeDeclaration }, token)
          : await provider[method](model, position, token);
      } catch (error) {
        setTimeout(() => { throw error; });
        continue;
      }
      if (!result) continue;
      for (const entry of Array.isArray(result) ? result : [result]) {
        const link = gotoLink(entry);
        if (link && gotoIncludeLocation(model.uri.scheme, link.scheme)) {
          links.push(link);
        }
      }
    }
    return links;
  };
  const links = await ask(true);
  if (gotoCompact(compact, links.length, null).askAgain
    && !token?.isCancellationRequested) {
    const without = await ask(false);
    if (gotoCompact(compact, links.length, without.length).keepWithout) {
      return without;
    }
  }
  return links;
}

/** The references model of a link list, with the links attached:
 * `{links, references: [{link, group, range, uri}], groups:
 * [{uri, children}], first, ariaMessage, title}`. */
function gotoModel(links, title) {
  const model = gotoReferencesModel(links.map(gotoLinkSync));
  const references = model.references.map((reference) => ({
    link: links[reference.link],
    group: reference.group,
    range: Range.lift(reference.range),
    uri: links[reference.link].uri,
    isProviderFirst: reference.isProviderFirst,
  }));
  return {
    links,
    references,
    groups: model.groups,
    first: model.first,
    ariaMessage: model.ariaMessage,
    title,
  };
}

/** The model a URI names, or null (`ITextModelService` lookup). */
function gotoModelForUri(uri) {
  try {
    return modelService.getModel(uri) ?? null;
  } catch {
    return null;
  }
}

/** The one-line preview of a reference in its model
 * (`FilePreview.preview`), or null without the model. */
function gotoPreview(link, range) {
  const model = gotoModelForUri(link.resource);
  if (!model || model.isDisposed()) return null;
  const startLine = Math.min(range.startLineNumber, model.getLineCount());
  const word = model.getWordUntilPosition({
    lineNumber: startLine,
    column: Math.max(1, range.startColumn - 8),
  });
  const beforeStart = word.word ? word.startColumn : Math.max(1, range.startColumn - 8);
  const before = model.getValueInRange(new Range(
    startLine, beforeStart, startLine, range.startColumn));
  const inside = model.getValueInRange(range);
  const endLine = Math.min(range.endLineNumber, model.getLineCount());
  const after = model.getValueInRange(new Range(
    endLine, range.endColumn, endLine, model.getLineMaxColumn(endLine)));
  return gotoPreviewText(before, inside, after);
}

/** Monaco's code-block renderer for markdown: tokenized source in a
 * span, language resolved by alias (case-insensitive) as
 * `EditorMarkdownCodeBlockRenderer` does. */
function markdownCodeBlock(lang, text) {
  const root = document.createElement('span');
  let languageId = 'plaintext';
  if (lang) {
    const wanted = lang.toLowerCase();
    for (const language of getLanguages()) {
      if (language.id.toLowerCase() === wanted
        || (language.aliases ?? []).some((alias) => alias.toLowerCase() === wanted)) {
        languageId = language.id;
        break;
      }
    }
  }
  try {
    root.innerHTML = trustedHtml('tokenizeToString', tokenizeToString(text, languageId));
  } catch {
    const source = document.createElement('div');
    source.className = 'monaco-tokenized-source';
    source.textContent = text;
    root.append(source);
  }
  return root;
}

/** One markdown string as the widget sync takes it: pinned
 * marked+DOMPurify HTML (milestone 8), with the core subset as the
 * pre-`ready()` fallback. */
function markdownContentSync(markdown, allowedOrigins = []) {
  const rendered = renderMarkdownHtml(markdown, markdownCodeBlock, allowedOrigins);
  if (rendered) return { html: rendered.html, blocks: [], hasCode: rendered.hasCode };
  const parsed = JSON.parse(hoverMarkdown(
    markdown.value ?? '', markdown.isTrusted ?? false,
    !!markdown.supportHtml, !!markdown.supportThemeIcons));
  return { html: '', blocks: parsed.blocks, hasCode: parsed.hasCode };
}

/** The plain text of one markdown string (copy/accessible content). */
function markdownPlainText(markdown) {
  return renderMarkdownPlainText(markdown) ?? hoverMarkdownText(
    markdown.value ?? '', markdown.isTrusted ?? false,
    !!markdown.supportHtml, !!markdown.supportThemeIcons);
}

const SUGGEST_OPTION_DEFAULTS = {
  insertMode: 'insert',
  filterGraceful: true,
  snippetsPreventQuickSuggestions: false,
  localityBonus: false,
  shareSuggestSelections: false,
  selectionMode: 'always',
  showIcons: true,
  showStatusBar: false,
  preview: false,
  previewMode: 'subwordSmart',
  showInlineDetails: true,
  fitWidthToDetails: false,
  matchOnWordStartOnly: true,
  showMethods: true,
  showFunctions: true,
  showConstructors: true,
  showFields: true,
  showVariables: true,
  showClasses: true,
  showStructs: true,
  showInterfaces: true,
  showModules: true,
  showProperties: true,
  showEvents: true,
  showOperators: true,
  showUnits: true,
  showValues: true,
  showConstants: true,
  showEnums: true,
  showEnumMembers: true,
  showKeywords: true,
  showWords: true,
  showColors: true,
  showFiles: true,
  showReferences: true,
  showFolders: true,
  showTypeParameters: true,
  showSnippets: true,
  showUsers: true,
  showIssues: true,
  showDeprecated: true,
};

/** The `suggest` option as Monaco validates it (`EditorSuggest`). */
function validatedSuggestOptions(value) {
  const out = { ...SUGGEST_OPTION_DEFAULTS };
  if (!value || typeof value !== 'object') return out;
  const bool = (name) => {
    if (typeof value[name] === 'boolean') out[name] = value[name];
  };
  if (['insert', 'replace'].includes(value.insertMode)) out.insertMode = value.insertMode;
  bool('filterGraceful');
  // Monaco validates this against the `filterGraceful` default (a quirk).
  out.snippetsPreventQuickSuggestions = typeof value.snippetsPreventQuickSuggestions === 'boolean'
    ? value.snippetsPreventQuickSuggestions : SUGGEST_OPTION_DEFAULTS.filterGraceful;
  bool('localityBonus');
  bool('shareSuggestSelections');
  if (['always', 'never', 'whenTriggerCharacter', 'whenQuickSuggestion'].includes(value.selectionMode)) {
    out.selectionMode = value.selectionMode;
  }
  for (const name of Object.keys(SUGGEST_OPTION_DEFAULTS)) {
    if (name.startsWith('show') || ['fitWidthToDetails', 'matchOnWordStartOnly'].includes(name)) bool(name);
  }
  bool('preview');
  if (['subword', 'subwordSmart', 'prefix'].includes(value.previewMode)) out.previewMode = value.previewMode;
  return out;
}

/** The `quickSuggestions` option as Monaco validates it. */
function validatedQuickSuggestions(value) {
  const out = { other: 'offWhenInlineCompletions', comments: 'off', strings: 'off' };
  const check = (v) => (v === true ? 'on' : v === false ? 'off'
    : ['on', 'off', 'inline', 'offWhenInlineCompletions'].includes(v) ? v : undefined);
  if (typeof value === 'boolean' || typeof value === 'string') {
    const v = check(value);
    if (v) return { other: v, comments: v, strings: v };
    return out;
  }
  if (value && typeof value === 'object') {
    for (const key of ['other', 'comments', 'strings']) {
      const v = check(value[key]);
      if (v) out[key] = v;
    }
  }
  return out;
}

/** The `wordBasedSuggestions` option, with Monaco's boolean migration. */
function validatedWordBasedSuggestions(value) {
  if (value === true) return 'matchingDocuments';
  if (value === false) return 'off';
  if (['off', 'currentDocument', 'matchingDocuments', 'allDocuments', 'offWithInlineSuggestions'].includes(value)) {
    return value;
  }
  return 'offWithInlineSuggestions';
}

/** A completion item as the widget and the controller see it (`CompletionItem`). */
class SuggestItem {
  constructor(completion, provider, position) {
    this.completion = completion;
    this.provider = provider;
    this.position = position;
    const label = completion.label;
    this.textLabel = typeof label === 'string' ? label : (label?.label ?? '');
    this.labelLow = this.textLabel.toLowerCase();
    this.sortTextLow = completion.sortText?.toLowerCase();
    this.filterTextLow = completion.filterText?.toLowerCase();
    this.isInvalid = !label || !this.textLabel;
    const range = completion.range;
    if (!this.isInvalid && range) {
      const insert = range.insert ?? range;
      const replace = range.replace ?? range;
      if (insert.startLineNumber !== insert.endLineNumber
        || replace.startLineNumber !== replace.endLineNumber
        || insert.startLineNumber !== position.lineNumber
        || replace.startLineNumber !== position.lineNumber
        || insert.startColumn !== replace.startColumn) {
        this.isInvalid = true;
      } else {
        this.editStart = { lineNumber: insert.startLineNumber, column: insert.startColumn };
        this.editInsertEnd = { lineNumber: insert.endLineNumber, column: insert.endColumn };
        this.editReplaceEnd = { lineNumber: replace.endLineNumber, column: replace.endColumn };
      }
    }
    this.score = -100;
    this.distance = 0;
    this.word = '';
    this.matches = [];
    this.resolved = !provider?.resolveCompletionItem;
    this.resolvePromise = null;
  }

  get label() { return this.completion.label; }
  get kind() { return this.completion.kind; }
  get detail() { return this.completion.detail; }
  get documentation() { return this.completion.documentation; }
  get sortText() { return this.completion.sortText; }
  get filterText() { return this.completion.filterText; }
  get preselect() { return this.completion.preselect; }
  get insertText() { return this.completion.insertText; }
  get insertTextRules() { return this.completion.insertTextRules; }
  get tags() { return this.completion.tags; }
  get commitCharacters() { return this.completion.commitCharacters; }
  get additionalTextEdits() { return this.completion.additionalTextEdits; }
  get command() { return this.completion.command; }
  get range() { return this.completion.range; }
  get isDeprecated() { return this.completion.tags?.includes(1) ?? false; }

  /** The DTO the core's filtering and sorting take. */
  coreInfo(distanceActive = true) {
    return {
      label: this.textLabel,
      filterText: this.completion.filterText,
      sortText: this.completion.sortText,
      kind: this.completion.kind ?? 0,
      editStartColumn: this.editStart?.column ?? this.position.column,
      positionColumn: this.position.column,
      invalid: this.isInvalid,
      distance: distanceActive ? this.distance : 0,
    };
  }

  resolve(token) {
    if (!this.provider?.resolveCompletionItem) return Promise.resolve(this);
    if (this.resolved) return Promise.resolve(this);
    if (!this.resolvePromise) {
      const request = Promise.resolve()
        .then(() => this.provider.resolveCompletionItem(this.completion, token));
      this.resolvePromise = request.then((resolved) => {
        if (resolved && resolved !== this.completion) {
          // Monaco assigns the resolved item onto the completion.
          Object.assign(this.completion, resolved);
        }
        this.resolved = true;
        return this;
      }, () => {
        this.resolvePromise = null;
        return this;
      });
    }
    return this.resolvePromise;
  }
}

/** Suggest selection memory (`suggestMemory.js`), in-memory. */
const suggestMemory = {
  recent: [], // keys, most recent last
  byPrefix: new Map(), // `${language}/${word}` -> label
  memorize(item, context) {
    if (!item) return;
    const key = `${context.language}/${item.textLabel}`;
    const i = this.recent.indexOf(key);
    if (i >= 0) this.recent.splice(i, 1);
    this.recent.push(key);
    if (this.recent.length > 300) this.recent.shift();
    if (context.wordUntilPosition) {
      this.byPrefix.set(`${context.language}/${context.wordUntilPosition}`, item.textLabel);
    }
  },
  select(items, context, mode) {
    // The preselect item within the top-score group wins; `first` only
    // looks for it. Recently-used modes pick the most recent item in the
    // group (a preselect found later in the scan still wins, as Monaco's).
    let bestScore = -Infinity;
    for (const item of items) bestScore = Math.max(bestScore, item.score);
    const top = items.filter((item) => item.score === bestScore);
    if (mode === 'first') {
      const i = top.findIndex((item) => item.preselect);
      return i >= 0 ? items.indexOf(top[i]) : 0;
    }
    let result = 0;
    let bestRecent = -1;
    const prefixLabel = mode === 'recentlyUsedByPrefix' && context.wordUntilPosition
      ? this.byPrefix.get(`${context.language}/${context.wordUntilPosition}`) : undefined;
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      if (item.score !== bestScore) continue;
      if (item.preselect) return i;
      if (prefixLabel !== undefined && item.textLabel === prefixLabel) return i;
      const recent = this.recent.indexOf(`${context.language}/${item.textLabel}`);
      if (recent > bestRecent) {
        bestRecent = recent;
        result = i;
      }
    }
    return result;
  },
};

/** Monaco's `getSuggestionComparator` snippet order for the option. */
function snippetSortOrder(snippetSuggestions) {
  return snippetSuggestions === 'top' ? 0 : snippetSuggestions === 'bottom' ? 2 : 1;
}

/** The kind filter of `createSuggestFilter`, as a set of hidden kinds. */
function suggestKindFilter(options) {
  const hidden = new Set();
  const hide = (show, kinds) => { if (!show) for (const kind of kinds) hidden.add(kind); };
  hide(options.showMethods, [0]);
  hide(options.showFunctions, [1]);
  hide(options.showConstructors, [2]);
  hide(options.showFields, [3]);
  hide(options.showVariables, [4]);
  hide(options.showClasses, [5]);
  hide(options.showStructs, [6]);
  hide(options.showInterfaces, [7]);
  hide(options.showModules, [8]);
  hide(options.showProperties, [9]);
  hide(options.showEvents, [10]);
  hide(options.showOperators, [11]);
  hide(options.showUnits, [12]);
  hide(options.showValues, [13]);
  hide(options.showConstants, [14]);
  hide(options.showEnums, [15]);
  hide(options.showEnumMembers, [16]);
  hide(options.showKeywords, [17]);
  hide(options.showWords, [18]);
  hide(options.showColors, [19, 22]);
  hide(options.showFiles, [20]);
  hide(options.showReferences, [21]);
  hide(options.showFolders, [23]);
  hide(options.showTypeParameters, [24]);
  hide(options.showSnippets, [28]);
  hide(options.showUsers, [25]);
  hide(options.showIssues, [26]);
  return hidden;
}

const COLOR_RE = /#(?:[0-9a-fA-F]{3,8})\b|rgba?\([^)]*\)|hsla?\([^)]*\)/;
function suggestItemColor(item) {
  if (item.kind !== 19 && item.kind !== 22) return null;
  for (const text of [item.textLabel, item.detail,
    typeof item.documentation === 'string' ? item.documentation : item.documentation?.value]) {
    const match = text?.match(COLOR_RE);
    if (match) return match[0];
  }
  return null;
}


/** `SnippetParser.escape`. */
function escapeSnippetText(text) {
  return text.replace(/[$}\\]/g, '\\$&');
}

/** The range of a snippet placeholder offset in the inserted text. */
function offsetRange(start, text, startOffset, endOffset) {
  const at = (offset) => {
    const before = text.substring(0, offset);
    const lines = before.split('\n');
    if (lines.length === 1) {
      return { lineNumber: start.lineNumber, column: start.column + offset };
    }
    return {
      lineNumber: start.lineNumber + lines.length - 1,
      column: lines[lines.length - 1].length + 1,
    };
  };
  const from = at(startOffset);
  const to = at(endOffset);
  return new Range(from.lineNumber, from.column, to.lineNumber, to.column);
}


/** The selections of the first snippet placeholder group, for the edit's end cursor state. */
function primaryPlaceholderSelections(sessions) {
  const primary = sessions[0];
  if (!primary || primary.placeholders.length === 0) return null;
  const ordered = [...primary.placeholders].sort((a, b) =>
    (a.index === 0 ? Infinity : a.index) - (b.index === 0 ? Infinity : b.index));
  const first = ordered[0];
  return ordered.filter((placeholder) => placeholder.index === first.index)
    .flatMap((placeholder) => placeholder.ranges).map(([start, end]) => {
    const range = offsetRange(primary.start, primary.text, start, end);
    return new Selection(range.startLineNumber, range.startColumn,
      range.endLineNumber, range.endColumn);
  });
}

/** Adds the line's leading whitespace to continuation lines (adjustWhitespace). */
function mapSnippetIndentation(original, outLines, placeholders) {
  const originalLines = original.split('\n');
  const text = outLines.join('\n');
  const mapOffset = (offset) => {
    let remaining = offset;
    let out = 0;
    for (let i = 0; i < originalLines.length; i++) {
      const lineLength = originalLines[i].length;
      if (remaining <= lineLength) {
        const origWs = originalLines[i].match(/^\s*/)[0].length;
        const outWs = (outLines[i] ?? '').match(/^\s*/)[0].length;
        let column;
        if (remaining <= origWs) {
          column = origWs === 0 ? remaining : Math.round(remaining * outWs / origWs);
        } else {
          column = outWs + (remaining - origWs);
        }
        return out + Math.min(column, outLines[i]?.length ?? column);
      }
      remaining -= lineLength + 1;
      out += outLines[i].length + 1;
    }
    return text.length;
  };
  return {
    text,
    placeholders: placeholders.map((placeholder) => ({
      ...placeholder,
      ranges: placeholder.ranges.map(([a, b]) => [mapOffset(a), mapOffset(b)]),
    })),
  };
}

// Workspace storage for the find toggles and history, shared by editors.
const findStorage = {};
const findSearchHistory = new Set();
const findReplaceHistory = new Set();

const FIND_OPTION_DEFAULTS = {
  cursorMoveOnType: true,
  findOnType: true,
  seedSearchStringFromSelection: 'always',
  autoFindInSelection: 'never',
  globalFindClipboard: false,
  addExtraSpaceOnTop: true,
  loop: true,
  closeOnResult: false,
  history: 'workspace',
  replaceHistory: 'workspace',
};

/** The `find` option as Monaco validates it (`EditorFind`). */
function validatedFindOptions(value) {
  const out = { ...FIND_OPTION_DEFAULTS };
  if (!value || typeof value !== 'object') return out;
  for (const name of ['cursorMoveOnType', 'findOnType', 'globalFindClipboard', 'addExtraSpaceOnTop', 'loop', 'closeOnResult']) {
    if (typeof value[name] === 'boolean') out[name] = value[name];
  }
  const seed = value.seedSearchStringFromSelection;
  if (seed === true) out.seedSearchStringFromSelection = 'always';
  else if (seed === false) out.seedSearchStringFromSelection = 'never';
  else if (['never', 'always', 'selection'].includes(seed)) out.seedSearchStringFromSelection = seed;
  const auto = value.autoFindInSelection;
  if (auto === true) out.autoFindInSelection = 'always';
  else if (auto === false) out.autoFindInSelection = 'never';
  else if (['never', 'always', 'multiline'].includes(auto)) out.autoFindInSelection = auto;
  for (const name of ['history', 'replaceHistory']) {
    if (['never', 'workspace'].includes(value[name])) out[name] = value[name];
  }
  return out;
}

/** Monaco's option `boolean()` helper: only `undefined` defaults. */
function optionBoolean(value, byDefault) {
  if (value === undefined) return byDefault;
  if (value === 'false') return false;
  return Boolean(value);
}

function optionStringSet(value, byDefault, allowed) {
  return allowed.includes(value) ? value : byDefault;
}

function optionClampedInt(value, byDefault, min, max) {
  const n = parseInt(value, 10);
  return Number.isNaN(n) ? byDefault : Math.max(min, Math.min(max, n));
}

function optionClampedFloat(value, byDefault, min, max) {
  const n = typeof value === 'number' ? value : parseFloat(value);
  return Number.isNaN(n) ? byDefault : Math.max(min, Math.min(max, n));
}

/** The `stickyScroll` option as Monaco validates it (`EditorStickyScroll`). */
function validatedStickyScrollOptions(value) {
  const defaults = {
    enabled: true, maxLineCount: 5,
    defaultModel: 'outlineModel', scrollWithEditor: true,
  };
  if (!value || typeof value !== 'object') return defaults;
  return {
    enabled: optionBoolean(value.enabled, defaults.enabled),
    maxLineCount: optionClampedInt(value.maxLineCount, defaults.maxLineCount, 1, 20),
    defaultModel: optionStringSet(value.defaultModel, defaults.defaultModel,
      ['outlineModel', 'foldingProviderModel', 'indentationModel']),
    scrollWithEditor: optionBoolean(value.scrollWithEditor, defaults.scrollWithEditor),
  };
}

/** The `minimap` option as Monaco validates it (`EditorMinimap`). */
function validatedMinimapOptions(value) {
  const defaults = {
    enabled: true,
    autohide: 'none',
    size: 'proportional',
    side: 'right',
    showSlider: 'mouseover',
    renderCharacters: true,
    scale: 1,
    maxColumn: 120,
    showRegionSectionHeaders: true,
    showMarkSectionHeaders: true,
    markSectionHeaderRegex: '\\bMARK:\\s*(?<separator>-?)\\s*(?<label>.*)$',
    sectionHeaderFontSize: 9,
    sectionHeaderLetterSpacing: 1,
  };
  if (!value || typeof value !== 'object') return defaults;
  let markSectionHeaderRegex = defaults.markSectionHeaderRegex;
  if (typeof value.markSectionHeaderRegex === 'string') {
    try {
      new RegExp(value.markSectionHeaderRegex, 'd');
      markSectionHeaderRegex = value.markSectionHeaderRegex;
    } catch { /* keep the default, as Monaco does */ }
  }
  return {
    enabled: optionBoolean(value.enabled, defaults.enabled),
    autohide: optionStringSet(value.autohide, defaults.autohide,
      ['none', 'mouseover', 'scroll']),
    size: optionStringSet(value.size, defaults.size,
      ['proportional', 'fill', 'fit']),
    side: optionStringSet(value.side, defaults.side, ['right', 'left']),
    showSlider: optionStringSet(value.showSlider, defaults.showSlider,
      ['always', 'mouseover']),
    renderCharacters: optionBoolean(value.renderCharacters, defaults.renderCharacters),
    scale: optionClampedInt(value.scale, 1, 1, 3),
    maxColumn: optionClampedInt(value.maxColumn, defaults.maxColumn, 1, 10000),
    showRegionSectionHeaders: optionBoolean(
      value.showRegionSectionHeaders, defaults.showRegionSectionHeaders),
    showMarkSectionHeaders: optionBoolean(
      value.showMarkSectionHeaders, defaults.showMarkSectionHeaders),
    markSectionHeaderRegex,
    sectionHeaderFontSize: optionClampedFloat(
      value.sectionHeaderFontSize, defaults.sectionHeaderFontSize, 4, 32),
    sectionHeaderLetterSpacing: optionClampedFloat(
      value.sectionHeaderLetterSpacing, defaults.sectionHeaderLetterSpacing, 0, 5),
  };
}

/** Keybinding suffixes for the widget labels, as `appendKeybinding`. */
function findLabels() {
  const alt = IS_MAC ? '⌥' : 'Alt+';
  const cmd = IS_MAC ? '⌘' : 'Ctrl+';
  const join = (mod, key) => (IS_MAC ? ` (${mod}${key})` : ` (${mod}${key})`);
  return {
    matchCase: `Match Case${join(IS_MAC ? '⌘⌥' : alt, 'C')}`,
    wholeWord: `Match Whole Word${join(IS_MAC ? '⌘⌥' : alt, 'W')}`,
    isRegex: `Use Regular Expression${join(IS_MAC ? '⌘⌥' : alt, 'R')}`,
    preserveCase: `Preserve Case${join(IS_MAC ? '⌘⌥' : alt, 'P')}`,
    searchScope: `Find in Selection${join(IS_MAC ? '⌘⌥' : alt, 'L')}`,
    previous: `Previous Match${join(IS_MAC ? '⇧' : 'Shift+', 'Enter')}`,
    next: 'Next Match (Enter)',
    close: 'Close (Escape)',
    replace: 'Replace (Enter)',
    replaceAll: IS_MAC ? 'Replace All (⌘Enter)' : `Replace All (${cmd}Alt+Enter)`,
    toggleReplace: 'Toggle Replace',
  };
}

// The aria live regions (`base/browser/ui/aria`), created on first use.
let ariaContainers = null;
function ariaAlert(message, status = false) {
  if (!ariaContainers) {
    const container = document.createElement('div');
    container.className = 'monaco-aria-container';
    const make = (cls, attrs) => {
      const node = document.createElement('div');
      node.className = cls;
      for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
      container.append(node);
      return node;
    };
    ariaContainers = {
      alert: [make('monaco-alert', { role: 'alert', 'aria-atomic': 'true' }),
        make('monaco-alert', { role: 'alert', 'aria-atomic': 'true' })],
      status: [make('monaco-status', { 'aria-live': 'polite', 'aria-atomic': 'true' }),
        make('monaco-status', { 'aria-live': 'polite', 'aria-atomic': 'true' })],
    };
    document.body.append(container);
  }
  const [first, second] = status ? ariaContainers.status : ariaContainers.alert;
  const target = first.textContent !== message ? first : second;
  (target === first ? second : first).textContent = '';
  target.textContent = message.slice(0, 20000);
  target.style.visibility = 'hidden';
  target.style.visibility = 'visible';
}

/** `HistoryNavigator` over a shared set, limit 100. */
class FindHistory {
  #set;
  #position = null;
  constructor(set) { this.#set = set; }
  get length() { return this.#set.size; }
  has(value) { return this.#set.has(value); }
  add(value) {
    if (!value) return;
    const elements = [...this.#set];
    if (elements[elements.length - 1] === value) { this.#position = null; return; }
    this.#set.delete(value);
    this.#set.add(value);
    while (this.#set.size > 100) this.#set.delete(this.#set.values().next().value);
    this.#position = null;
  }
  #elements() { return [...this.#set]; }
  #current() {
    const elements = this.#elements();
    return this.#position === null || this.#position >= elements.length ? null : elements[this.#position];
  }
  #next() {
    const elements = this.#elements();
    if (this.#position === null) this.#position = elements.length;
    if (this.#position < elements.length) this.#position++;
    return this.#current();
  }
  #previous() {
    const elements = this.#elements();
    if (this.#position === null) this.#position = elements.length;
    if (this.#position === 0) return null;
    this.#position--;
    return this.#current();
  }
  /** `HistoryInputBox.showPreviousValue` / `showNextValue`. */
  show(value, previous) {
    if (!this.has(value)) this.add(value);
    let next = previous ? this.#previous() : this.#next();
    if (next && next === value) next = previous ? this.#previous() : this.#next();
    if (previous && !next) return null;
    const result = next ?? '';
    ariaAlert(result || 'Cleared Input', true);
    return result;
  }
}

export class StandaloneEditor {
  #core;
  #root;
  #scroller;
  #input;
  #rustView = null;
  #themeInfo = null;
  #tabSize = 4;
  #commands = new Map();
  #pasteDrop = { pasteAsContext: null, postPaste: null, postDrop: null, selector: null };
  #actions = new Map();
  #contributions = new Map();
  #viewZones = new Map();
  // Monaco's per-editor whitespace counter and layout letter.
  #viewZoneCounter = 0;
  #viewZoneLetter = singleLetterHash(++linesLayoutCount);
  #viewZonesVersion = 0;
  #viewZonesSynced = false;
  #zoneLayoutCache = null;
  #contentWidgets = new Map();
  #overlayWidgets = new Map();
  #glyphMarginWidgets = new Map();
  #options;
  #rawOptions = {};
  #overrideServices;
  #id = ++editorCount;
  #model = null;
  // Whether the editor made its model itself, which it then disposes.
  #ownsModel = false;
  // What the editor listens to in its model.
  #modelListeners = [];
  #outgoing = new OutgoingEvents();
  #dragAnchor = null;
  // Monaco's `MouseDownOperation` (milestone 10): the active drag
  // (selection or drag-and-drop of a selection), or null.
  #mouseOp = null;
  // `DragAndDropController` state (`editor.contrib.dragAndDrop`).
  #dnd = { mouseDown: false, modifierPressed: false, dragSelection: null, deco: null };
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
  #contentWidth = 0;
  // As in Monaco, one queue delivers the events of all emitters of the editor.
  #queue = new DeliveryQueue();
  #emitters = Object.fromEntries([
    'content', 'language', 'languageConfiguration', 'options', 'decorations', 'willChangeModel', 'model', 'position',
    'selection', 'attemptReadOnlyEdit', 'compositionStart', 'compositionEnd',
    'focus', 'blur', 'mouseDown', 'mouseMove', 'mouseUp', 'mouseDrag', 'mouseDrop', 'mouseDropCanceled', 'contextMenu', 'scroll', 'paste', 'configuration',
    'keyDown', 'keyUp', 'mouseLeave', 'layout', 'beginUpdate', 'endUpdate',
  ].map((name) => [name, new Emitter({ deliveryQueue: this.#queue })]));
  #disposeEmitter = new Emitter();
  // The length of the text that the open composition has typed, or null without a composition.
  #composedLength = null;
  #disposed = false;
  #listenerCleanup = [];
  // Virtualization: only lines #first..#last (1-based, inclusive) are in the DOM.
  #first = 0;
  #last = -1;
  // The model lines the rendered view window covers.
  #firstModel = 1;
  #lastModel = 0;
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
  #minimapCache = { key: '', data: null };
  #resizeObserver = null;
  #highlightTimer = undefined;
  #themeRegistration = null;
  #themeListener = null;
  #highlights = false;
  #findState = null;
  #findFocus = null;
  #findWidgetFocused = false;
  #findHistory = new FindHistory(findSearchHistory);
  #replaceHistory = new FindHistory(findReplaceHistory);
  #findHistoryTimer = 0;
  #findOptionsTimer = 0;
  #findContentTimer = 0;
  #findPendingSearch = undefined;
  #findAnnounced = '';
  #findSyncing = false;
  #findHint = { find: false, replace: false };
  #findLastValues = { find: null, replace: null };
  #findApplying = false;
  #findStaleSearch = null;
  #findHistoryValues = null;
  #findForceSync = false;
  #findViewZone = null;
  #findWidgetCreated = false;
  // Folding: the hidden ranges as [start, end] pairs, the debounced
  // recomputation, and the mouse-down half of a folding click.
  #hiddenRanges = [];
  // Hidden areas set from outside folding (the diff editor's
  // unchanged-region hiding, Monaco's `setHiddenAreas`), as
  // inclusive [start, end] pairs merged into `#hiddenRanges`.
  #externalHiddenRanges = [];
  #contextKeys = new Map();
  #foldingTimer = 0;
  #foldingPending = null;
  #foldingResolve = null;
  #foldingGeneration = 0;
  #foldingMouse = null;
  #foldingRevealTimer = 0;
  #chordPending = false;
  #suggest = null;
  #overtyping = { locked: false, last: [] };
  #hover = null;
  #codeActions = null;
  #rename = {
    cts: null, session: 0, visible: false, range: null, currentName: '',
    value: '', selectionStart: 0, selectionEnd: 0, size: 20, labelFontSize: 11.2,
    candidates: [], focusedCandidate: -1, listHeight: null, listWidth: null,
    availableHeight: 0, minimumWidth: 0, pxAvailableAbove: 0, pxAvailableBelow: 0,
    button: 'hidden', buttonState: null, requestCandidates: null,
    candidatesCts: null, shownNames: new Set(), isEditingCandidate: false,
    accept: null, cancel: null, widgetCreated: false,
  };
  #linked = {
    enabled: false, visible: false, decorationIds: [], wordPattern: null,
    languageWordPattern: null, requestCts: null, requestPosition: null,
    requestVersion: null, syncToken: 0, ignoreChange: false,
    timer: 0, syncTimer: 0, lastChanges: [],
  };
  #wordHighlight = {
    decorationIds: [], workerRequest: false, tokenId: 0, completed: true,
    value: new Map(), lastCursorTime: 0, renderTimer: 0, delayer: 0,
    ignorePositionChange: false,
  };
  #glyphHover = null;
  #snippet = null;
  // Formatting: the format-on-type trigger characters of the first
  // provider as of the last update (null when the session is off),
  // and whether format-on-paste is armed. Monaco's FormatOnPaste
  // is instantiated before the first interaction or at idle time
  // and never updates in its constructor, so it starts disarmed,
  // misses changes before it exists, and arms on the first
  // configuration, model, language or provider change after that.
  #format = { onTypeTriggerCharacters: null, pasteArmed: false, pasteReady: false };
  // Go to definition / references / document symbols: the peek
  // widget state, the quick outline, the inline message, the
  // definition link, peek-less symbol navigation, the outline
  // cache and the sticky-scroll outline request.
  #goto = {
    request: 0,
    peek: null,
    quickInput: null,
    quickSession: 0,
    lastAccepted: new Map(),
    anchorSet: false,
    commandsHistory: new Map(),
    commandsHistoryCounter: 0,
    zeroBasedOffset: false,
    outlineCache: null,
    message: null,
    messageTimer: 0,
    link: {
      decorationIds: [], wordKey: null, cts: null, range: null,
      mouseDown: null, keyboard: false,
    },
    symbolNav: null,
    stickyTimer: 0,
    widgetCreated: false,
    sashDrag: null,
  };
  // Parameter hints / inlay hints / code lens controller state.
  #parameterHints = null;
  #inlayHints = null;
  #codeLens = null;
  #links = null;
  #color = null;
  #semanticRange = null;
  #inline = null;
  #misc = null;
  // floatingMenu / inlineProgress / middleScroll /
  // unusualLineTerminators / sectionHeaders controller state.
  #contrib2 = null;
  // Sticky scroll: the chosen model's tree (compact rows), its
  // version, and the widget interaction state.
  #sticky = {
    model: null,
    tree: null,
    treeVersion: 0,
    candidateLines: [],
    state: { startLineNumbers: [], endLineNumbers: [], lastLineRelativePosition: 0 },
    stateKey: '',
    showEndForLine: -1,
    hoverIndex: -1,
    regionsVersion: 0,
    indentCache: null,
    indentVersion: 0,
    indentTimer: 0,
  };
  // The editor whose peek preview this editor is, or null.
  #previewOf = null;
  #suggestWillInsert = new Emitter();
  static OVERSCAN = 5;
  static SCROLL_MARGIN = 2;

  constructor(container, options = {}, overrideServices) {
    this.#overrideServices = overrideServices;
    if (!initPromise) {
      throw new Error('Rustaco: call `await ready()` before creating an editor');
    }
    this.#rawOptions = { ...options };
    this.#options = {
      readOnly: false,
      fontSize: EDITOR_FONT_DEFAULTS.fontSize,
      lineHeight: 0,
      fontFamily: EDITOR_FONT_DEFAULTS.fontFamily,
      lineNumbers: 'on',
      glyphMargin: false,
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

    if (options.dimension) {
      if (options.dimension.width !== undefined) {
        container.style.width = `${options.dimension.width}px`;
      }
      if (options.dimension.height !== undefined) {
        container.style.height = `${options.dimension.height}px`;
      }
    }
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
    this.#registerFind();
    this.#registerFolding();
    this.#registerSuggest();
    this.#registerHover();
    this.#registerCodeActions();
    this.#registerRename();
    this.#registerFormat();
    this.#registerGoto();
    this.#registerHints();
    this.#registerLinks();
    this.#registerColor();
    this.#registerSemanticRange();
    this.#registerInline();
    this.#registerMisc();
    this.#registerContrib2();
    this.#registerQuickAccess();
    if ('semanticHighlighting.enabled' in options) semanticHandleSettingOrThemeChange(false);
    this.onDidChangeCursorPosition(() => {
      this.#symbolNavCursorMoved();
      if (this.#goto.message && !this.#goto.message.sticky) {
        this.#closeGotoMessage();
      }
      if (this.#goto.link.keyboard) this.#clearDefinitionLink();
    });
    this.#bindEvents();
    const zoomListener = EditorZoom.onDidChangeZoomLevel(() => this.fontZoomChanged());
    this.#listenerCleanup.push(() => zoomListener.dispose());
    editors.add(this);
    for (const descriptor of globalActions) this.addAction(descriptor);
    // A peek preview is an embedded editor; Monaco still counts
    // it among the editors.
    if (options.__rustacoPreviewOf) this.#previewOf = options.__rustacoPreviewOf;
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
    whenIdle(() => { this.#codeActionActivate(); });
    whenIdle(() => { if (!this.#disposed) this.#formatContributionsReady(); });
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

  /** Whether this editor is a peek preview (an embedded editor). */
  isPeekPreview() {
    return this.#previewOf !== null;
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
    this.#formatOnTypeUpdate();
    this.#formatPasteUpdate();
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
    this.#findOutcome(this.#core.findModelChanged(
      !!findStorage['editor.matchCase'], !!findStorage['editor.wholeWord'],
      !!findStorage['editor.isRegex'], !!findStorage['editor.preserveCase']), 'model', false);
    if (this.hasTextFocus()) this.#core.textFocused();
    model.addView(this.#view);
    model.flushEvents();

    const listen = (event, name, handle) => {
      this.#modelListeners.push(event((e) => {
        handle?.();
        this.#send(name, e);
      }));
    };
    listen(model.onDidChangeLanguageConfiguration, 'languageConfiguration', () => {
      this.#scheduleFoldingUpdate();
      this.#sectionHeadersReset(true);
    });
    listen(model.onDidChangeLanguage, 'language', () => {
      this.#core.modelLanguageChanged();
      this.#root.dataset.modeId = model.getLanguageId();
      this.#scheduleFoldingUpdate();
      this.#suggestCancel(false);
      this.#suggestClear();
      this.#codeActionModelUpdate();
      this.#formatOnTypeUpdate();
      this.#formatPasteUpdate();
      this.#closePeek(false);
      this.#hintsModelChanged();
      this.#linksModelChanged();
      this.#colorModelChanged();
      this.#semanticRangeModelChanged();
      this.#inlineStop('automatic');
      this.#goto.outlineCache = null;
      this.#clearDefinitionLink();
      this.#scheduleStickyOutline();
      this.#sectionHeadersReset(true);
    });
    listen(model.onDidChangeOptions, 'options', () => {
      this.#core.modelOptionsChanged();
      this.#applyTabSize();
      this.#renderSelections();
    });
    listen(model.onDidChangeDecorations, 'decorations', () => {
      this.#decorationsDirty = true;
      this.#readDecorations();
      // The glyph hover recomputes when decorations change.
      const glyph = this.#glyphHover;
      if (glyph.visible && glyph.options) {
        const { lineNumber, laneOrLine } = glyph.options;
        glyph.options = null;
        glyph.visible = false;
        this.#glyphStartShowingAt(lineNumber, laneOrLine);
      }
    });
    this.#modelListeners.push(model.onWillDispose(() => this.setModel(null)));

    this.#applyTabSize();
    this.#scheduleFoldingUpdate();
    this.#formatOnTypeUpdate();
    this.#scheduleStickyOutline();
    this.#linkedReinitialize(true);
    if (wordHighlightQuery) this.#wordHighlightRun();
    if (this.#codeActions?.activated) this.#codeActionModelUpdate();
    this.#scroller.scrollTop = 0;
    this.#scroller.scrollLeft = 0;
    this.#scrollTop = 0;
    this.#wantedScrollTop = 0;
    this.#hintsModelChanged();
    this.#linksModelChanged();
    this.#colorModelChanged();
    this.#semanticRangeModelChanged();
    if (this.#misc) {
      this.#misc.markerIndex = -1;
      this.#misc.smartState = null;
      this.#misc.unicodeBannerClosed = false;
      this.#scheduleBracketMatch();
      this.#syncPlaceholder();
      this.#syncUnicodeHighlights();
    }
    this.#contrib2ModelChanged();
    this.#render();
    this.#renderSelections();
  }

  #detachModel() {
    if (this.#contrib2) {
      clearTimeout(this.#contrib2.sectionTimer);
      this.#contrib2.sectionScheduled = false;
      this.#contrib2.sectionDecorationIds = [];
      this.#middleCancel();
    }
    this.#format.onTypeTriggerCharacters = null;
    this.#format.pasteArmed = false;
    this.#renameCancel(false);
    this.#linkedClearRanges();
    this.#linked.enabled = false;
    this.#wordHighlightStopAll();
    this.#codeActionDetach();
    this.#gotoDetach();
    this.#hintsDetach();
    this.#linksDetach();
    this.#colorDetach();
    this.#semanticRangeDetach();
    this.#inlineDetach();
    this.#hideContentHover();
    this.#hideGlyphHover();
    this.#suggestCancel(false);
    this.#suggestClear();
    this.#snippet = null;
    const model = this.#model;
    if (!model) return null;
    this.#inlineDetach();
    clearTimeout(this.#foldingTimer);
    clearTimeout(this.#foldingRevealTimer);
    if (this.#suggest) {
      clearTimeout(this.#suggest.quickTimer);
      clearTimeout(this.#suggest.loadingTimer);
      clearTimeout(this.#suggest.visibleTimer);
      this.#suggest.requestToken?.cancel();
    }
    this.#foldingTimer = 0;
    this.#foldingPending = null;
    this.#foldingGeneration++;
    this.#hiddenRanges = [];
    this.#externalHiddenRanges = [];
    this.#foldingMouse = null;
    for (const listener of this.#modelListeners.splice(0)) listener.dispose();
    this.#model = null;
    this.#core.leaveSharedModel();
    if (this.#rustView?.hasFindWidget()) this.#syncFindWidget();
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
      this.#contrib2ContentChanged(event);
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
      if (this.#findState?.isRevealed && !this.#findApplying) {
        clearTimeout(this.#findContentTimer);
        const flush = event.isFlush;
        this.#findContentTimer = setTimeout(() => {
          if (!this.#disposed && this.#model) {
            this.#findOutcome(this.#core.findContentChanged(flush), 'model', false);
          }
        }, 100);
      }
      this.#visibleLinesChanged();
      this.#scheduleFoldingUpdate();
      this.#scheduleStickyOutline();
      const bulb = this.#codeActions?.bulb;
      if (bulb && bulb.placement !== 'hidden' && this.#model
        && bulb.position.lineNumber >= this.#model.getLineCount()) {
        this.#hideLightbulb();
      }
      if (reveals) this.#revealCursors('modelChange');
    },
    /** The text that the decorations add to the lines has changed. */
    /** Background tokenization has drawn new tokens. */
    tokensChanged: () => {
      // Background tokenization can fire many times per frame on a large file, and a keystroke also queues a
      // decorations read: both share one animation frame and one render (see #scheduleFrame).
      this.#scheduleFrame();
      if (this.#contrib2 && !this.#contrib2.sectionScheduled) {
        this.#sectionHeadersSchedule(1000);
      }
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
    this.#trackViewportStart(first,
      this.#scroller.scrollTop - this.#lineTop(first));
  }

  /** When somebody else edits the text, an editor without the focus keeps showing the same lines. */
  #recoverViewport(focused) {
    const { id, delta, isValid } = this.#viewportStart;
    this.#viewportStart.isValid = false;
    if (focused || !isValid || this.#model.getAttachedEditorCount() < 2) return;
    const range = this.#model.core.getDecorationRange(id);
    if (range) this.#scrollTo(this.#lineTop(range[0]) + delta);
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
    // Monaco's `getVisibleRanges` is the completely visible range:
    // a partially cut line at either edge is not in it.
    const top = this.#scroller.scrollTop;
    const bottom = top + this.#scroller.clientHeight;
    const lh = this.#lineHeight();
    let viewFirst = this.#firstViewLineBelow(top);
    if (this.#lineTop(this.#viewToModelLine(viewFirst)) < top) viewFirst++;
    let viewLast = this.#lastViewLineBefore(bottom);
    if (viewLast >= viewFirst
      && this.#lineTop(this.#viewToModelLine(viewLast)) + lh > bottom) {
      viewLast--;
    }
    if (viewLast < viewFirst) viewLast = viewFirst;
    return [this.#viewToModelLine(viewFirst), this.#viewToModelLine(viewLast)];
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
    this.#refreshHiddenRanges();
    this.#scheduleRevealCursor();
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
  #updateDepth = 0;

  #act(source, reason, run, middle = null) {
    const model = this.#model;
    this.#hasActed = false;
    if (this.#updateDepth++ === 0) this.#emitters.beginUpdate.fire();
    try {
      return this.#actInner(source, reason, run, middle, model);
    } finally {
      if (--this.#updateDepth === 0) this.#emitters.endUpdate.fire();
    }
  }

  #actInner(source, reason, run, middle, model) {
    return this.#outgoing.collect((collect) => {
      const before = this.#core.cursorStates();
      const oldSelections = this.getSelections();
      const oldModelVersionId = model.getVersionId();
      const result = run(collect);
      if (this.#model !== model) return result;
      model.flushEdit(this.#view);
      if (this.#model !== model) return result;
      const middleEvent = middle?.();
      if (middleEvent) collect(middleEvent);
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
      // Snippet and suggest edits are handled by the cursor, so it
      // does not recover from the markers on the content change;
      // the end cursor state is set with `source` below. Other
      // edits recover first (`modelChange`), and setting the end
      // state then emits nothing when it is already there.
      const selections = model.pushEditOperations(this.getSelections(), tracked, computer,
        endCursorState !== undefined
          && (source === 'snippet' || source === 'suggest') ? this.#view : null);
      if (selections && this.#model === model) {
        this.#act(source, source === 'modelChange' ? CursorChangeReason.RecoverFromMarkers : CursorChangeReason.NotSet, () => this.#core.setCursors(flatSelections(selections)));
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
    return this.#model
      ? this.#model.getLineDecorations(lineNumber, this.#id, this.#filterValidationDecorations())
      : null;
  }

  /** `filterValidationDecorations`: marker decorations in read-only. */
  #filterValidationDecorations() {
    const render = this.#options.renderValidationDecorations ?? 'editable';
    if (render === 'editable') return !!this.#options.readOnly;
    return render !== 'on';
  }

  getDecorationsInRange(range) {
    return this.#model
      ? this.#model.getDecorationsInRange(range, this.#id, this.#filterValidationDecorations())
      : null;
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
      case 'type': {
        if (this.#options.readOnly && payload?.text) {
          this.#emitters.attemptReadOnlyEdit.fire();
          // Monaco still fires `onDidType` in a read-only editor, so
          // format-on-type asks its provider (the edits are dropped).
          if (source === 'keyboard') this.#formatTyped(payload.text);
          return undefined;
        }
        if (source === 'keyboard') {
          this.#captureOvertyping();
          this.#suggestWillType(payload?.text ?? '');
        }
        const result = this.#run(() => (source === 'keyboard' ? this.#core.typeKeyboard(payload?.text ?? '') : this.#core.typeText(payload?.text ?? '')), source);
        if (source === 'keyboard') {
          this.#suggestTyped(payload?.text ?? '');
          this.#formatTyped(payload?.text ?? '');
          this.#parameterHintsTyped(payload?.text ?? '');
          this.#inlineTriggerAutomatic();
        }
        return result;
      }
      case 'deleteLeft': {
        const result = this.#run(() => this.#core.deleteLeft(), 'deleteLeft');
        this.#inlineTriggerAutomatic();
        return result;
      }
      case 'deleteRight': {
        const result = this.#run(() => this.#core.deleteRight(), 'deleteRight');
        this.#inlineTriggerAutomatic();
        return result;
      }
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
        if (FIND_IDS.has(handlerId)) return this.#runFindAction(handlerId, payload, source);
        if (FOLDING_IDS.has(handlerId)) { void this.#runFoldingAction(handlerId, payload); return undefined; }
        if (SUGGEST_IDS.has(handlerId)) return this.#runSuggestCommand(handlerId, payload);
        if (HOVER_IDS.has(handlerId)) return this.#runHoverCommand(handlerId, payload);
        if (CODE_ACTION_IDS.has(handlerId)) return this.#runCodeActionCommand(handlerId, payload);
        if (RENAME_IDS.has(handlerId)) return this.#runRenameCommand(handlerId, payload);
        if (FORMAT_IDS.has(handlerId)) return this.#runFormatCommand(handlerId);
        if (GOTO_IDS.has(handlerId)) return this.#runGotoCommand(handlerId, payload);
        if (QUICK_ACCESS_IDS.has(handlerId)) return this.#runQuickAccessCommand(handlerId, payload);
        if (handlerId === 'editor.changePasteType') {
          this.#showPostEditSelector('pasteIntoEditor'); return undefined;
        }
        if (handlerId === 'editor.hidePasteWidget') {
          this.#clearPostEditWidget('pasteIntoEditor'); return undefined;
        }
        if (handlerId === 'editor.changeDropType') {
          this.#showPostEditSelector('dropIntoEditor'); return undefined;
        }
        if (handlerId === 'editor.hideDropWidget') {
          this.#clearPostEditWidget('dropIntoEditor'); return undefined;
        }
        if (handlerId === 'editor.action.setSelectionAnchor') this.#goto.anchorSet = true;
        if (handlerId === 'editor.action.cancelSelectionAnchor') this.#goto.anchorSet = false;
        if (LINKS_IDS.has(handlerId)) return this.#runLinksCommand(handlerId, payload);
        if (COLOR_IDS.has(handlerId)) return this.#runColorCommand(handlerId, payload);
        if (SEMANTIC_IDS.has(handlerId)) return runSemanticCommand(handlerId, payload);
        if (INLINE_IDS.has(handlerId)) return this.#runInlineCommand(handlerId, payload, source);
        if (MISC_IDS.has(handlerId)) return this.#runMiscCommand(handlerId, payload);
        if (PARAMETER_HINTS_IDS.has(handlerId) || INLAY_HINTS_IDS.has(handlerId)
          || CODE_LENS_IDS.has(handlerId)) {
          return this.#runHintsCommand(handlerId, payload);
        }
        if (handlerId === 'cursorMove') return this.#runCursorMove(payload, source);
        // The sticky-scroll Action2 commands are not editor actions
        // in standalone Monaco; triggering them is inert. The
        // keyboard path while a sticky line is focused runs them.
        if (hasCommand(handlerId) || globalCommands.has(handlerId)) {
          // Monaco's `_triggerCommand`: the payload is the command's
          // single argument, `trigger` answers undefined, and a
          // failing command surfaces as an unhandled rejection.
          void this.#executeCommand(handlerId, [payload]);
          return undefined;
        }
        return this.#runAction(handlerId, payload, source);
    }
  }

  /** Runs an action of the core, and answers `undefined` for an id that is not one. */
  #runAction(id, payload, source) {
    this.#core.setScrollPosition(this.#scroller.scrollTop, this.#scroller.scrollLeft);
    const findBefore = this.#core.findState();
    const oldSelectionsForFlash = this.getSelections();
    const apiSource = KEEPS_SOURCE.has(id)
      || /FindMatch|selectHighlights|changeAll/.test(id);
    const ran = this.#act(apiSource ? (KEEPS_SOURCE.has(id) ? source : 'api') : id,
      CursorChangeReason.NotSet, () => (
        this.#core.runAction(id, { ...payload, textFocus: this.hasTextFocus() }) !== undefined
      ));
    if (!ran) return undefined;
    const findAfter = this.#core.findState();
    const sessionAction = /addSelectionTo|moveSelectionTo|selectHighlights|changeAll/.test(id);
    const usesFindOptions = findBefore.isRevealed
      || this.#options.selectedTextMatchMode === undefined
      || this.#options.selectedTextMatchMode === 'findOptions'
      || !this.hasTextFocus();
    const expandingWord = /addSelectionTo|moveSelectionTo/.test(id)
      && oldSelectionsForFlash?.length === 1 && oldSelectionsForFlash[0].isEmpty();
    if (sessionAction && usesFindOptions && !expandingWord) {
      this.#highlightFindOptions(findAfter);
    } else if (this.#rustView.hasFindWidget()) {
      this.#syncFindWidget(findAfter);
    }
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
  #paste({ text, pasteOnNewLine, multicursorText, isBlock, mode, clipboardEvent }, source) {
    const start = this.getSelection();
    const pasted = this.#run(() => this.#core.paste(text, !!pasteOnNewLine, multicursorText ?? null, !!isBlock), source, CursorChangeReason.Paste);
    if (source === 'keyboard') {
      this.#inlineTriggerAutomatic();
      const end = this.getSelection();
      const range = new Range(
        start.startLineNumber, start.startColumn,
        end.startLineNumber, end.startColumn);
      if (pasted) this.#run(() => this.#core.indentPasted(range), 'autoIndentOnPaste');
      // `onDidPaste` fires after the paste (and its auto-indent);
      // format-on-paste listens to it.
      this.#emitters.paste.fire({
        range, languageId: mode ?? null, clipboardEvent: clipboardEvent ?? null,
      });
      this.#formatPasted(range);
    }
    return pasted;
  }

  /** `new SelectionHighlighter`. */
  #startHighlighter() {
    this.#highlights = true;
    this.#emitters.selection.event(({ reason }) => {
      if (reason === CursorChangeReason.Explicit
        || reason === CursorChangeReason.Undo || reason === CursorChangeReason.Redo) {
        this.#core.findCursorMoved();
        if (this.#rustView.hasFindWidget()) this.#syncFindWidget();
      }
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
    if (options.inlineSuggest && previous.inlineSuggest) {
      options = {
        ...options,
        inlineSuggest: {
          ...previous.inlineSuggest, ...options.inlineSuggest,
          edits: { ...previous.inlineSuggest.edits, ...options.inlineSuggest.edits },
          experimental: {
            ...previous.inlineSuggest.experimental,
            ...options.inlineSuggest.experimental,
          },
        },
      };
    }
    // Monaco's configuration service merges nested option objects
    // (minimap, stickyScroll, guides, ...) instead of replacing.
    for (const [name, value] of Object.entries(options)) {
      const before = previous[name];
      if (value && before && typeof value === 'object'
        && typeof before === 'object'
        && !Array.isArray(value) && !Array.isArray(before)) {
        options = { ...options, [name]: { ...before, ...value } };
      }
    }
    this.#options = { ...previous, ...options };
    this.#rawOptions = { ...this.#rawOptions, ...options };
    this.#core.setReadOnly(!!this.#options.readOnly);
    const changed = Object.keys(options)
      .filter((name) => JSON.stringify(options[name]) !== JSON.stringify(previous[name]));
    modelService.updateSettings(options);
    if ('semanticHighlighting.enabled' in options) semanticHandleSettingOrThemeChange(false);
    applyThemeOptions(options);
    this.#applyOptions();
    if (this.#options.readOnly && this.#core.findState().isReplaceRevealed) {
      this.#findChange({ isReplaceRevealed: false }, { updateHistory: false });
    } else if (this.#rustView.hasFindWidget()) {
      this.#syncFindWidget();
    }
    const foldingChanged = changed.filter((name) => [
      'folding', 'foldingStrategy', 'foldingHighlight', 'foldingImportsByDefault',
      'foldingMaximumRegions', 'unfoldOnClickAfterEndOfLine', 'showFoldingControls',
    ].includes(name));
    if (foldingChanged.length) {
      this.#applyFoldingOptions();
      if (foldingChanged.some((name) => name !== 'unfoldOnClickAfterEndOfLine')) {
        if (this.#options.folding === false) {
          clearTimeout(this.#foldingTimer);
          this.#foldingTimer = 0;
          this.#foldingPending = null;
          this.#hiddenRanges = [];
          this.#model?.flushEvents();
          this.#render();
          this.#renderSelections();
        } else {
          this.#scheduleFoldingUpdate();
        }
      }
    }
    if (changed.some((name) => ['suggest', 'quickSuggestions', 'wordBasedSuggestions',
      'snippetSuggestions', 'suggestFontSize', 'suggestLineHeight', 'fontSize', 'fontFamily'].includes(name))) {
      this.#syncSuggestWidget();
    }
    if (changed.includes('readOnly') && this.#options.readOnly) {
      this.#inlineStop('automatic');
    }
    if (changed.some((name) => ['placeholder', 'unicodeHighlight',
      'matchBrackets', 'fontSize', 'fontFamily'].includes(name))) {
      this.#syncPlaceholder();
      this.#syncUnicodeHighlights();
      this.#scheduleBracketMatch();
    }
    if (changed.includes('inlineSuggest')) {
      if (!this.#inlineOptions().enabled) this.#inlineStop('automatic');
      else {
        this.#inlineUpdateGhost();
        if (this.#inlineOptions().showToolbar === 'always' && this.#inline.ghost
          && this.#inline.lastTriggerKind !== 1) {
          void this.#inlineTrigger({ explicit: true });
        }
      }
    }
    if (changed.includes('hover')) {
      if (this.#hoverOptions().enabled === 'off') {
        this.#hoverCancelScheduler();
        this.#hideContentHover();
        this.#hideGlyphHover();
      }
    }
    if (changed.some((name) => ['fontSize', 'fontFamily', 'lineHeight'].includes(name))
      && this.#hover.currentResult) {
      this.#hoverSyncWidget();
    }
    if (changed.includes('lightbulb')) this.#codeActionModelUpdate();
    if (changed.includes('occurrencesHighlight')) {
      const enablement = this.#occurrencesHighlight();
      if (enablement === 'off') this.#wordHighlightStopAll();
      else if (enablement === 'singleFile') {
        this.#wordHighlightStopAll(wordHighlightQuery?.modelUri);
      } else if (wordHighlightQuery) this.#wordHighlightRun(true);
    }
    if (changed.includes('occurrencesHighlightFromAllProviders')) {
      this.#wordHighlightStopAll();
      if (this.#occurrencesHighlight() !== 'off') this.#wordHighlightRun();
    }
    if (changed.some((name) => ['linkedEditing', 'renameOnType'].includes(name))) {
      this.#linkedReinitialize(false);
    }
    if (changed.includes('formatOnType')) this.#formatOnTypeUpdate();
    if (changed.includes('parameterHints')) this.#parameterHintsConfigChanged();
    if (changed.some((name) => ['inlayHints', 'fontSize', 'fontFamily'].includes(name))) {
      this.#inlayHintsUpdate();
    }
    if (changed.some((name) => ['codeLens', 'codeLensFontSize', 'codeLensFontFamily',
      'fontSize', 'fontFamily', 'lineHeight'].includes(name))) {
      if (changed.includes('codeLens')) this.#codeLensModelChanged();
      else this.#codeLensStyleChanged();
    }
    if (changed.includes('links')) {
      this.#linksUpdateDecorations([]);
      this.#linksStop();
      this.#linksSchedule(0);
    }
    if (changed.some((name) => ['multiCursorModifier', 'mouseMiddleClickAction'].includes(name))) {
      this.#linksGestureReset();
    }
    if (changed.includes('colorDecoratorsActivatedOn')
      && this.#colorHoverSession()) {
      this.#hideContentHover();
    }
    if (changed.some((name) => ['colorDecorators', 'colorDecoratorsLimit',
      'defaultColorDecorators'].includes(name))) {
      const wasEnabled = this.#color.enabled;
      this.#color.enabled = this.#colorIsEnabled();
      if (wasEnabled !== this.#color.enabled
        || changed.includes('colorDecoratorsLimit')
        || changed.includes('defaultColorDecorators')) {
        if (this.#color.enabled) this.#colorUpdateColors();
        else this.#colorRemoveAllDecorations();
      }
    }
    if (changed.includes('minimap')) {
      // The section detector recomputes its options and clears its
      // decorations when the minimap option changes.
      this.#sectionHeadersReset(true);
    }
    if (changed.includes('stickyScroll')) {
      this.#sticky.treeVersion++;
      this.#sticky.indentVersion++;
      this.#scheduleStickyOutline();
    }
    if (changed.includes('scrollOnMiddleClick')) {
      if (!this.getOption('scrollOnMiddleClick')) this.#middleCancel();
      this.#syncMiddleScroll();
    }
    if (changed.some((name) => ['unusualLineTerminators', 'readOnly'].includes(name))) {
      this.#unusualCheck();
    }
    if (changed.length) this.#formatPasteUpdate();
    if (changed.some((name) => ['fontSize', 'fontFamily', 'lineHeight'].includes(name))) {
      this.#codeActionRelayout();
    }
    if (changed.some((name) => !NOT_EDITOR_OPTIONS.has(name))) this.#core.configurationChanged();
    this.#emitters.configuration.fire(new ConfigurationChangedEvent(
      changed.map((name) => EditorOption[name]).filter((id) => id !== undefined)));
    this.#syncWindow(true);
  }

  getOption(name) {
    if (name === 'find' || name === EditorOption.find) return this.#findOptions();
    const optionName = typeof name === 'number' ? EditorOption[name] : name;
    if (optionName === 'suggest') return this.#suggestOptions();
    if (optionName === 'inlineSuggest') return this.#inlineOptions();
    if (optionName === 'hover') return this.#hoverOptions();
    if (optionName === 'parameterHints') {
      return parameterHintsValidateOptions(this.#options.parameterHints ?? null);
    }
    if (optionName === 'inlayHints') {
      return inlayHintsValidateOptions(this.#options.inlayHints ?? null);
    }
    if (optionName === 'lightbulb') return this.#lightbulbOptions();
    if (optionName === 'gotoLocation') {
      return gotoValidateOptions(this.#options.gotoLocation ?? null);
    }
    if (optionName === 'stickyScroll') {
      return validatedStickyScrollOptions(this.#options.stickyScroll);
    }
    if (optionName === 'minimap') {
      return validatedMinimapOptions(this.#options.minimap);
    }
    if (optionName === 'scrollOnMiddleClick') {
      return optionBoolean(this.#options.scrollOnMiddleClick, false);
    }
    if (optionName === 'unusualLineTerminators') {
      return optionStringSet(this.#options.unusualLineTerminators, 'prompt',
        ['auto', 'off', 'prompt']);
    }
    const gotoDefaults = {
      peekWidgetDefaultFocus: 'tree',
      definitionLinkOpensInPeek: false,
      stablePeek: false,
    };
    if (optionName in gotoDefaults && this.#options[optionName] === undefined) {
      return gotoDefaults[optionName];
    }
    if (optionName === 'comments') {
      return { insertSpace: true, ignoreEmptyLines: true, ...this.#options.comments };
    }
    if (optionName === 'smartSelect') {
      return {
        selectLeadingAndTrailingWhitespace: true, selectSubwords: true,
        ...this.#options.smartSelect,
      };
    }
    if (optionName === 'unicodeHighlight' || optionName === 'unicodeHighlighting') {
      return {
        nonBasicASCII: 'inUntrustedWorkspace', invisibleCharacters: true,
        ambiguousCharacters: true, includeComments: 'inUntrustedWorkspace',
        includeStrings: true, allowedCharacters: {},
        allowedLocales: { _os: true, _vscode: true },
        ...this.#options.unicodeHighlight,
      };
    }
    if (optionName === 'fontSize') return this.#zoomedFontSize();
    if (optionName === 'matchBrackets') return this.#options.matchBrackets ?? 'always';
    if (optionName === 'tabFocusMode') return this.#options.tabFocusMode ?? tabFocus.enabled;
    if (optionName === 'placeholder') return this.#options.placeholder;
    if (optionName === 'readOnlyMessage') return this.#options.readOnlyMessage;
    if (optionName === 'quickSuggestions') return validatedQuickSuggestions(this.#options.quickSuggestions);
    if (optionName === 'wordBasedSuggestions') {
      return validatedWordBasedSuggestions(this.#options.wordBasedSuggestions);
    }
    const colorDefaults = {
      colorDecorators: true, colorDecoratorsLimit: 500,
      colorDecoratorsActivatedOn: 'clickAndHover', defaultColorDecorators: 'auto',
    };
    if (optionName in colorDefaults && this.#options[optionName] === undefined) {
      return colorDefaults[optionName];
    }
    if (optionName === 'colorDecoratorsLimit') {
      const value = Math.floor(this.#options.colorDecoratorsLimit);
      return Number.isFinite(value) ? Math.min(1000000, Math.max(1, value)) : 500;
    }
    const linksDefaults = { links: true, multiCursorModifier: 'altKey', mouseMiddleClickAction: 'default' };
    if (optionName in linksDefaults && this.#options[optionName] === undefined) {
      return linksDefaults[optionName];
    }
    if (optionName === 'multiCursorModifier') return this.#multiCursorModifier();
    const codeLensDefaults = { codeLens: true, codeLensFontFamily: '', codeLensFontSize: 0 };
    if (optionName in codeLensDefaults && this.#options[optionName] === undefined) {
      return codeLensDefaults[optionName];
    }
    const formatDefaults = { formatOnPaste: false, formatOnType: false };
    if (optionName in formatDefaults && this.#options[optionName] === undefined) {
      return formatDefaults[optionName];
    }
    const renameDefaults = {
      occurrencesHighlight: 'singleFile',
      occurrencesHighlightDelay: 0,
      occurrencesHighlightFromAllProviders: false,
      linkedEditing: false,
      renameOnType: false,
    };
    if (optionName in renameDefaults && this.#options[optionName] === undefined) {
      return renameDefaults[optionName];
    }
    const suggestDefaults = {
      acceptSuggestionOnCommitCharacter: true,
      acceptSuggestionOnEnter: 'on',
      quickSuggestionsDelay: 10,
      snippetSuggestions: 'inline',
      suggestFontSize: 0,
      suggestLineHeight: 0,
      suggestOnTriggerCharacters: true,
      suggestSelection: 'first',
      tabCompletion: 'off',
    };
    if (optionName in suggestDefaults && this.#options[optionName] === undefined) {
      return suggestDefaults[optionName];
    }
    if (typeof name === 'number') {
      const optionName = EditorOption[name];
      return optionName ? this.#computedOption(optionName) : undefined;
    }
    return this.#options[name];
  }

  layout(dimension) {
    if (dimension) {
      const container = this.#root.parentElement;
      if (container) {
        if (dimension.width !== undefined) {
          container.style.width = `${dimension.width}px`;
        }
        if (dimension.height !== undefined) {
          container.style.height = `${dimension.height}px`;
        }
      }
    }
    this.#hideCodeActionMenu(false);
    this.#syncWindow(true);
    this.#codeActionRelayout();
    this.#emitters.layout.fire(this.getLayoutInfo());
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

  getContainerDomNode() {
    return this.#root.parentElement;
  }

  hasWidgetFocus() {
    return this.#root.contains(document.activeElement);
  }

  onDidFocusEditorWidget(listener, thisArgs, disposables) {
    return this.#emitters.focus.event(listener, thisArgs, disposables);
  }

  onDidBlurEditorWidget(listener, thisArgs, disposables) {
    return this.#emitters.blur.event(listener, thisArgs, disposables);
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

  revealRange(range) {
    this.#revealRange(range, RevealType.Simple, true);
  }

  revealRangeInCenter(range) {
    this.#revealRange(range, RevealType.Center, true);
  }

  revealRangeInCenterIfOutsideViewport(range) {
    this.#revealRange(range, RevealType.CenterIfOutsideViewport, true);
  }

  revealRangeNearTop(range) {
    this.#revealRange(range, RevealType.NearTop, true);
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
    // The scroll computation is in view lines; hidden lines take no room.
    const viewRequest = this.#hiddenRanges.length ? {
      ...request,
      ranges: request.ranges.map((r) => new Range(
        this.#modelToViewLine(r.startLineNumber), r.startColumn,
        this.#modelToViewLine(r.endLineNumber), r.endColumn)),
    } : request;
    const top = scrollTopToReveal(viewport, {
      ...this.#options,
      stickyScroll: validatedStickyScrollOptions(this.#options.stickyScroll),
      lineHeight: this.#lineHeight(),
      lineTop: (viewLine) => this.#lineTop(this.#viewToModelLine(viewLine)),
    }, viewRequest);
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
  // Runtime surface of Monaco's editor widget, not in the typings:
  // fired while a selection is dragged (`MouseDownOperation`), with
  // an OUTSIDE_EDITOR target when the drag leaves the editor.
  get onMouseDrag() { return this.#emitters.mouseDrag.event; }
  get onMouseDrop() { return this.#emitters.mouseDrop.event; }
  get onMouseDropCanceled() { return this.#emitters.mouseDropCanceled.event; }
  get onContextMenu() { return this.#emitters.contextMenu.event; }
  get onDidScrollChange() { return this.#emitters.scroll.event; }
  get onDidPaste() { return this.#emitters.paste.event; }
  get onDidChangeConfiguration() { return this.#emitters.configuration.event; }
  get onKeyDown() { return this.#emitters.keyDown.event; }
  get onKeyUp() { return this.#emitters.keyUp.event; }
  get onMouseLeave() { return this.#emitters.mouseLeave.event; }
  get onDidLayoutChange() { return this.#emitters.layout.event; }
  get onBeginUpdate() { return this.#emitters.beginUpdate.event; }
  get onEndUpdate() { return this.#emitters.endUpdate.event; }
  get inComposition() { return this.#composedLength !== null; }

  getRawOptions() {
    // Monaco's standalone defaults inject ariaLabel and
    // markdownImages into the raw options.
    return {
      ariaLabel: 'Editor content',
      markdownImages: { allowedOrigins: [] },
      ...this.#rawOptions,
    };
  }

  getOptions() {
    const values = [];
    for (const [name, id] of Object.entries(EditorOption)) {
      if (typeof id === 'number') values[id] = this.#computedOption(name);
    }
    return new ComputedEditorOptions(values);
  }

  /** Monaco's computed option value (`IComputedEditorOptions.get`). */
  #computedOption(name) {
    const o = this.#options;
    const raw = o[name];
    switch (name) {
      case 'fontInfo': return this.getFontInfo();
      case 'layoutInfo': return this.getLayoutInfo();
      case 'wrappingInfo': return this.#wrappingInfo();
      case 'pixelRatio': return window.devicePixelRatio || 1;
      case 'fontSize': return this.#zoomedFontSize();
      case 'lineHeight': return this.#lineHeight();
      case 'fontFamily': return o.fontFamily;
      case 'fontWeight': return String(o.fontWeight ?? 'normal');
      case 'letterSpacing': return o.letterSpacing || 0;
      case 'fontLigatures': return this.getFontInfo().fontFeatureSettings;
      case 'fontVariations': return this.getFontInfo().fontVariationSettings;
      case 'accessibilitySupport':
        return { auto: 0, off: 1, on: 2 }[raw] ?? 0;
      case 'cursorBlinking':
        return { hidden: 0, blink: 1, smooth: 2, phase: 3, expand: 4, solid: 5 }[raw] ?? 1;
      case 'cursorStyle':
      case 'effectiveCursorStyle':
        return { line: 1, block: 2, underline: 3, 'line-thin': 4, 'block-outline': 5, 'underline-thin': 6 }[o.cursorStyle] ?? 1;
      case 'overtypeCursorStyle':
        return { line: 1, block: 2, underline: 3, 'line-thin': 4, 'block-outline': 5, 'underline-thin': 6 }[raw] ?? 2;
      case 'autoIndent':
        return { none: 0, keep: 1, brackets: 2, advanced: 3, full: 4 }[raw] ?? 3;
      case 'wrappingIndent':
        return { none: 0, same: 1, indent: 2, deepIndent: 3 }[raw] ?? 1;
      case 'lineNumbers': {
        if (typeof raw === 'function') return { renderType: 4, renderFn: raw };
        return {
          renderType: { off: 0, on: 1, relative: 2, interval: 3 }[raw] ?? 1,
          renderFn: null,
        };
      }
      case 'multiCursorModifier': return this.#multiCursorModifier();
      case 'tabFocusMode': return raw ?? tabFocus.enabled;
      case 'editorClassName': {
        const parts = ['monaco-editor', 'no-user-select', ''];
        if (o.showUnused !== false) parts.push('showUnused');
        if (o.showDeprecated !== false) parts.push('showDeprecated');
        return parts.join(' ');
      }
      case 'effectiveEditContext': return o.editContext !== false;
      case 'effectiveAllowVariableFonts': return o.allowVariableFonts !== false;
      case 'effectiveFullwidthCharacterWidth':
        return o.fullwidthCharacterWidth ?? 'font';
      case 'scrollbar': {
        const visibility = { auto: 1, hidden: 2, visible: 3 };
        const merged = {
          ...structuredClone(EditorOptions.scrollbar.defaultValue),
          ...(raw ?? {}),
        };
        merged.vertical = visibility[merged.vertical] ?? merged.vertical;
        merged.horizontal = visibility[merged.horizontal] ?? merged.horizontal;
        return merged;
      }
      case 'markdownImages':
        return { allowedOrigins: raw?.allowedOrigins ?? [] };
      case 'theme': return raw ?? null;
      case 'placeholder': return raw;
      case 'readOnlyMessage': return raw;
      default: break;
    }
    // Object options: Monaco's validated shape is the registry
    // default merged with the raw value; the string-name path above
    // already validates several of them.
    const entry = EditorOptions[name]
      ?? EditorOptions[{ guides: 'bracketPairGuides' }[name]];
    const fallback = entry?.defaultValue;
    if (fallback && typeof fallback === 'object' && !Array.isArray(fallback)) {
      const validated = this.getOption(name);
      if (validated && typeof validated === 'object') {
        return { ...structuredClone(fallback), ...validated };
      }
      return { ...structuredClone(fallback), ...(raw ?? {}) };
    }
    if (Array.isArray(fallback)) return raw ?? [...fallback];
    if (raw !== undefined) return raw;
    const byName = this.getOption(name);
    return byName !== undefined ? byName : fallback;
  }

  #wrappingInfo() {
    const o = this.#options;
    const wrapping = o.wordWrap && o.wordWrap !== 'off';
    return {
      isDominatedByLongLines: false,
      isWordWrapMinified: false,
      isViewportWrapping: !!wrapping && o.wordWrap !== 'wordWrapColumn',
      wrappingColumn: !wrapping ? -1
        : o.wordWrap === 'wordWrapColumn' ? (o.wordWrapColumn ?? 80)
          : Math.max(1, Math.floor(this.getLayoutInfo().contentWidth
            / Math.max(1, this.getFontInfo().typicalHalfwidthCharacterWidth))),
    };
  }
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
  /**
   * Monaco's `EditorLayoutInfoComputer.computeLayout` (with
   * `_computeMinimapLayout`), over the editor's options. The outer
   * height is the container height less the banner's reserved
   * height (`setBanner`).
   */
  getLayoutInfo() {
    const o = this.#options;
    const rect = this.#root.getBoundingClientRect();
    const outerWidth = rect.width | 0;
    const outerHeight = Math.max(0,
      (this.#root.parentElement?.getBoundingClientRect().height ?? rect.height)
      - (this.#bannerHeight || 0)) | 0;
    const lineHeight = this.#lineHeight() | 0;
    const metrics = this.#fontMetrics();
    const typicalHalfwidthCharacterWidth = metrics.charWidth
      || (o.fontSize || 14) * 0.6;
    const maxDigitWidth = metrics.digitWidth || typicalHalfwidthCharacterWidth;
    const pixelRatio = window.devicePixelRatio || 1;
    const viewLineCount = this.#model
      ? this.#visibleLineCount(this.#core.getLineCount()) : 1;
    const lineNumbersDigitCount = this.#model
      ? String(this.#core.getLineCount()).length : 1;
    const glyphMarginDecorationLaneCount = this.#glyphLaneModel().requiredLanes;

    const wordWrap = o.wordWrap ?? 'off';
    const wordWrapColumn = o.wordWrapColumn ?? 80;
    const showGlyphMargin = o.glyphMargin === true;
    const showLineNumbers = o.lineNumbers !== 'off';
    const lineNumbersMinChars = o.lineNumbersMinChars ?? 5;
    const scrollBeyondLastLine = o.scrollBeyondLastLine !== false;
    const padding = o.padding ?? {};
    const minimapOptions = {
      enabled: true, side: 'right', size: 'proportional',
      showSlider: 'mouseover', renderCharacters: true,
      maxColumn: 120, scale: 1, ...(o.minimap ?? {}),
    };
    const scrollbar = {
      verticalScrollbarSize: 14, horizontalScrollbarSize: 12,
      verticalHasArrows: false, horizontalHasArrows: false,
      arrowSize: 11, ...(o.scrollbar ?? {}),
    };
    const verticalScrollbarWidth = scrollbar.verticalScrollbarSize;
    const horizontalScrollbarHeight = scrollbar.horizontalScrollbarSize;
    let lineDecorationsWidth = o.lineDecorationsWidth ?? 10;
    if (o.folding !== false && o.showFoldingControls !== 'never') {
      lineDecorationsWidth += 16;
    }
    let lineNumbersWidth = 0;
    if (showLineNumbers) {
      const digitCount = Math.max(lineNumbersDigitCount, lineNumbersMinChars);
      lineNumbersWidth = Math.round(digitCount * maxDigitWidth);
    }
    const glyphMarginWidth = showGlyphMargin
      ? lineHeight * glyphMarginDecorationLaneCount : 0;
    let glyphMarginLeft = 0;
    let lineNumbersLeft = glyphMarginLeft + glyphMarginWidth;
    let decorationsLeft = lineNumbersLeft + lineNumbersWidth;
    let contentLeft = decorationsLeft + lineDecorationsWidth;
    const remainingWidth = outerWidth - glyphMarginWidth
      - lineNumbersWidth - lineDecorationsWidth;
    let isWordWrapMinified = false;
    let isViewportWrapping = false;
    let wrappingColumn = -1;
    if ((o.accessibilitySupport === 'on' || o.accessibilitySupport === 2)
      && this.#isDominatedByLongLines()) {
      isWordWrapMinified = true;
      isViewportWrapping = true;
    } else if (wordWrap === 'on' || wordWrap === 'bounded') {
      isViewportWrapping = true;
    } else if (wordWrap === 'wordWrapColumn') {
      wrappingColumn = wordWrapColumn;
    }

    const minimap = this.#minimapLayout({
      outerWidth, outerHeight, lineHeight,
      typicalHalfwidthCharacterWidth, pixelRatio, scrollBeyondLastLine,
      paddingTop: padding.top ?? 0, paddingBottom: padding.bottom ?? 0,
      minimap: minimapOptions, verticalScrollbarWidth,
      viewLineCount, remainingWidth, isViewportWrapping,
    });
    if (minimap.renderMinimap !== 0 && minimap.minimapLeft === 0) {
      glyphMarginLeft += minimap.minimapWidth;
      lineNumbersLeft += minimap.minimapWidth;
      decorationsLeft += minimap.minimapWidth;
      contentLeft += minimap.minimapWidth;
    }
    const contentWidth = remainingWidth - minimap.minimapWidth;
    const viewportColumn = Math.max(1, Math.floor(
      (contentWidth - verticalScrollbarWidth - 2)
      / typicalHalfwidthCharacterWidth));
    const verticalArrowSize = scrollbar.verticalHasArrows
      ? scrollbar.arrowSize : 0;
    if (isViewportWrapping) {
      wrappingColumn = Math.max(1,
        viewportColumn - ((o.wordWrapIndicator ?? 'on') !== 'off' ? 1 : 0));
      if (wordWrap === 'bounded') {
        wrappingColumn = Math.min(wrappingColumn, wordWrapColumn);
      }
    }
    return {
      width: outerWidth, height: outerHeight,
      glyphMarginLeft, glyphMarginWidth, glyphMarginDecorationLaneCount,
      lineNumbersLeft, lineNumbersWidth,
      decorationsLeft, decorationsWidth: lineDecorationsWidth,
      contentLeft, contentWidth,
      minimap,
      viewportColumn, isWordWrapMinified, isViewportWrapping,
      wrappingColumn,
      verticalScrollbarWidth, horizontalScrollbarHeight,
      overviewRuler: {
        top: verticalArrowSize,
        width: verticalScrollbarWidth,
        height: outerHeight - 2 * verticalArrowSize,
        right: 0,
      },
    };
  }

  #isDominatedByLongLines() {
    // Monaco's long-lines helper: a model whose average line length
    // is large. Only consulted with accessibility support on.
    return false;
  }

  /** Monaco's `_computeMinimapLayout`. */
  #minimapLayout(input) {
    const { outerWidth, outerHeight, pixelRatio } = input;
    if (!input.minimap.enabled) {
      return {
        renderMinimap: 0, minimapLeft: 0, minimapWidth: 0,
        minimapHeightIsEditorHeight: false, minimapIsSampling: false,
        minimapScale: 1, minimapLineHeight: 1,
        minimapCanvasInnerWidth: 0,
        minimapCanvasInnerHeight: Math.floor(pixelRatio * outerHeight),
        minimapCanvasOuterWidth: 0,
        minimapCanvasOuterHeight: outerHeight,
      };
    }
    const memory = this.#minimapLayoutMemory ??= {
      stableMinimapLayoutInput: null,
      stableFitRemainingWidth: 0, stableFitMaxMinimapScale: 0,
    };
    const stable = memory.stableMinimapLayoutInput;
    const couldUseMemory = stable
      && input.outerHeight === stable.outerHeight
      && input.lineHeight === stable.lineHeight
      && input.typicalHalfwidthCharacterWidth
        === stable.typicalHalfwidthCharacterWidth
      && input.pixelRatio === stable.pixelRatio
      && input.scrollBeyondLastLine === stable.scrollBeyondLastLine
      && input.paddingTop === stable.paddingTop
      && input.paddingBottom === stable.paddingBottom
      && input.minimap.enabled === stable.minimap.enabled
      && input.minimap.side === stable.minimap.side
      && input.minimap.size === stable.minimap.size
      && input.minimap.showSlider === stable.minimap.showSlider
      && input.minimap.renderCharacters === stable.minimap.renderCharacters
      && input.minimap.maxColumn === stable.minimap.maxColumn
      && input.minimap.scale === stable.minimap.scale
      && input.verticalScrollbarWidth === stable.verticalScrollbarWidth
      && input.isViewportWrapping === stable.isViewportWrapping;
    const lineHeight = input.lineHeight;
    const typicalHalfwidthCharacterWidth = input.typicalHalfwidthCharacterWidth;
    const minimapRenderCharacters = input.minimap.renderCharacters;
    let minimapScale = pixelRatio >= 2
      ? Math.round(input.minimap.scale * 2)
      : Math.max(input.minimap.scale,
        Math.floor(input.minimap.scale * pixelRatio + 0.125));
    const minimapMaxColumn = input.minimap.maxColumn;
    const minimapSize = input.minimap.size;
    const minimapSide = input.minimap.side;
    const verticalScrollbarWidth = input.verticalScrollbarWidth;
    const viewLineCount = input.viewLineCount;
    const remainingWidth = input.remainingWidth;
    const isViewportWrapping = input.isViewportWrapping;
    const baseCharHeight = minimapRenderCharacters ? 2 : 3;
    let minimapCanvasInnerHeight = Math.floor(pixelRatio * outerHeight);
    const minimapCanvasOuterHeight = minimapCanvasInnerHeight / pixelRatio;
    let minimapHeightIsEditorHeight = false;
    let minimapIsSampling = false;
    let minimapLineHeight = baseCharHeight * minimapScale;
    let minimapCharWidth = minimapScale / pixelRatio;
    let minimapWidthMultiplier = 1;
    if (minimapSize === 'fill' || minimapSize === 'fit') {
      const typicalViewportLineCount = outerHeight / lineHeight;
      const extraLinesBeforeFirstLine = Math.floor(input.paddingTop / lineHeight);
      let extraLinesBeyondLastLine = Math.floor(input.paddingBottom / lineHeight);
      if (input.scrollBeyondLastLine) {
        extraLinesBeyondLastLine = Math.max(
          extraLinesBeyondLastLine, typicalViewportLineCount - 1);
      }
      const desiredRatio = (extraLinesBeforeFirstLine + viewLineCount
        + extraLinesBeyondLastLine) / (pixelRatio * outerHeight);
      const minimapLineCount = Math.floor(viewLineCount / desiredRatio);
      const ratio = viewLineCount / minimapLineCount;
      if (ratio > 1) {
        minimapHeightIsEditorHeight = true;
        minimapIsSampling = true;
        minimapScale = 1;
        minimapLineHeight = 1;
        minimapCharWidth = minimapScale / pixelRatio;
      } else {
        let fitBecomesFill = false;
        let maxMinimapScale = minimapScale + 1;
        if (minimapSize === 'fit') {
          const effectiveMinimapHeight = Math.ceil(
            (extraLinesBeforeFirstLine + viewLineCount
              + extraLinesBeyondLastLine) * minimapLineHeight);
          if (isViewportWrapping && couldUseMemory
            && remainingWidth <= memory.stableFitRemainingWidth) {
            fitBecomesFill = true;
            maxMinimapScale = memory.stableFitMaxMinimapScale;
          } else {
            fitBecomesFill = effectiveMinimapHeight > minimapCanvasInnerHeight;
          }
        }
        if (minimapSize === 'fill' || fitBecomesFill) {
          minimapHeightIsEditorHeight = true;
          const configuredMinimapScale = minimapScale;
          minimapLineHeight = Math.min(lineHeight * pixelRatio,
            Math.max(1, Math.floor(1 / desiredRatio)));
          if (isViewportWrapping && couldUseMemory
            && remainingWidth <= memory.stableFitRemainingWidth) {
            maxMinimapScale = memory.stableFitMaxMinimapScale;
          }
          minimapScale = Math.min(maxMinimapScale,
            Math.max(1, Math.floor(minimapLineHeight / baseCharHeight)));
          if (minimapScale > configuredMinimapScale) {
            minimapWidthMultiplier = Math.min(
              2, minimapScale / configuredMinimapScale);
          }
          minimapCharWidth = minimapScale / pixelRatio / minimapWidthMultiplier;
          minimapCanvasInnerHeight = Math.ceil(
            Math.max(typicalViewportLineCount,
              extraLinesBeforeFirstLine + viewLineCount
                + extraLinesBeyondLastLine) * minimapLineHeight);
          if (isViewportWrapping) {
            memory.stableMinimapLayoutInput = input;
            memory.stableFitRemainingWidth = remainingWidth;
            memory.stableFitMaxMinimapScale = minimapScale;
          } else {
            memory.stableMinimapLayoutInput = null;
            memory.stableFitRemainingWidth = 0;
          }
        }
      }
    }
    const minimapMaxWidth = Math.floor(minimapMaxColumn * minimapCharWidth);
    const minimapWidth = Math.min(minimapMaxWidth, Math.max(0, Math.floor(
      ((remainingWidth - verticalScrollbarWidth - 2) * minimapCharWidth)
      / (typicalHalfwidthCharacterWidth + minimapCharWidth))) + 8);
    let minimapCanvasInnerWidth = Math.floor(pixelRatio * minimapWidth);
    const minimapCanvasOuterWidth = minimapCanvasInnerWidth / pixelRatio;
    minimapCanvasInnerWidth = Math.floor(
      minimapCanvasInnerWidth * minimapWidthMultiplier);
    return {
      renderMinimap: minimapRenderCharacters ? 1 : 2,
      minimapLeft: minimapSide === 'left'
        ? 0 : outerWidth - minimapWidth - verticalScrollbarWidth,
      minimapWidth, minimapHeightIsEditorHeight, minimapIsSampling,
      minimapScale, minimapLineHeight,
      minimapCanvasInnerWidth, minimapCanvasInnerHeight,
      minimapCanvasOuterWidth, minimapCanvasOuterHeight,
    };
  }
  #minimapLayoutMemory = null;

  getVisibleRanges() {
    if (!this.#model) return [];
    const [first, last] = this.#visibleRange();
    const ranges = [];
    let start = first;
    for (const [hs, he] of this.#hiddenRanges) {
      if (he < start) continue;
      if (hs > last) break;
      if (hs > start) {
        const end = Math.min(hs - 1, last);
        ranges.push(new Range(start, 1, end, this.#core.getLineMaxColumn(end)));
      }
      start = Math.max(start, he + 1);
      if (start > last) break;
    }
    if (start <= last) {
      ranges.push(new Range(start, 1, last, this.#core.getLineMaxColumn(last)));
    }
    return ranges;
  }
  getVisibleRangesPlusViewportAboveBelow() {
    if (!this.#model) return [];
    const [first, last] = this.#visibleRange();
    const linesAround = Math.max(20, Math.round(
      (this.#scroller.clientHeight || 600) / this.#lineHeight()));
    const start = Math.max(1, first - linesAround);
    const end = Math.min(this.#model.getLineCount(), last + linesAround);
    return [new Range(start, 1, end, this.#core.getLineMaxColumn(end))];
  }
  getScrolledVisiblePosition(position) {
    if (!this.#model) return null;
    // Monaco validates the position (a line past the end becomes the
    // end of the last line) and answers from layout arithmetic, so
    // unrendered lines still have a position.
    const count = this.#model.getLineCount();
    let line = Math.max(1, Math.trunc(position.lineNumber) || 1);
    let column = Math.max(1, Math.trunc(position.column) || 1);
    if (line > count) {
      line = count;
      column = this.#model.getLineMaxColumn(line);
    } else {
      column = Math.min(column, this.#model.getLineMaxColumn(line));
    }
    const hidden = this.#hiddenRanges
      .find(([start, end]) => start <= line && line <= end);
    if (hidden) {
      // Monaco reports a hidden line at the fold start's top, with
      // zero height and the offset of the fold start line's end.
      const layout = this.getLayoutInfo();
      const startLine = Math.max(1, hidden[0] - 1);
      return {
        top: this.#lineTop(line) - this.#scroller.scrollTop,
        left: layout.contentLeft
          + (this.#model.getLineMaxColumn(startLine) - 1)
            * (this.#options.fontSize || 14) * 0.6
          - this.#scroller.scrollLeft,
        height: 0,
      };
    }
    const box = this.#caretBox(line, column);
    const root = this.#root.getBoundingClientRect();
    if (box) {
      return { top: box.top - root.top, left: box.left - root.left, height: this.#lineHeight() };
    }
    const layout = this.getLayoutInfo();
    return {
      top: this.#lineTop(line) - this.#scroller.scrollTop,
      left: layout.contentLeft
        + (column - 1) * (this.#options.fontSize || 14) * 0.6
        - this.#scroller.scrollLeft,
      height: this.#lineHeight(),
    };
  }
  saveViewState() {
    if (!this.#model) return null;
    // `CodeEditorWidget.saveViewState`: the first (possibly
    // partially) visible position and its delta from the scroll
    // top, plus each contribution's state. The find controller
    // only appears once its widget exists.
    const scrollTop = this.getScrollTop();
    let firstLine = this.#visibleRange()[0];
    if (firstLine > 1 && !this.#isHiddenLine(firstLine - 1)
      && this.#lineTop(firstLine) > scrollTop) firstLine--;
    return {
      cursorState: this.getSelections().map((s) => ({
        inSelectionMode: !(s.startLineNumber === s.endLineNumber && s.startColumn === s.endColumn),
        selectionStart: { lineNumber: s.selectionStartLineNumber, column: s.selectionStartColumn },
        position: { lineNumber: s.positionLineNumber, column: s.positionColumn },
      })),
      viewState: {
        scrollLeft: this.#scroller.scrollLeft,
        firstPosition: { lineNumber: firstLine, column: 1 },
        firstPositionDeltaTop: this.#lineTop(firstLine) - scrollTop,
      },
      contributionsState: {
        ...(this.#findWidgetCreated ? {
          'editor.contrib.findController': {
            widgetViewZoneVisible: !!this.#findViewZone
              && this.#findViewZone.height > scrollTop,
            scrollTop,
          },
        } : {}),
        ...(this.#options.folding !== false || this.#options.inDiffEditor ? {
          'editor.contrib.folding': this.#foldingViewState(),
        } : {}),
        'editor.contrib.wordHighlighter':
          this.#wordHighlight.decorationIds.length > 0,
      },
    };
  }
  #foldingViewState() {
    // In a diff editor folding is disabled and Monaco's folding
    // contribution saves an empty memento.
    if (this.#options.inDiffEditor) return {};
    const memento = this.#core.foldingMemento();
    const collapsedRegions = memento.collapsedRegions.map(([startLineNumber, endLineNumber, isCollapsed, source, checksum]) => ({
      startLineNumber, endLineNumber, isCollapsed, source, checksum,
    }));
    return {
      collapsedRegions: collapsedRegions.length ? collapsedRegions : undefined,
      lineCount: this.#core.getLineCount(),
      provider: memento.provider ?? undefined,
      foldedImports: memento.foldedImports,
    };
  }

  restoreViewState(state) {
    if (!state || !this.#model) return;
    const foldingState = state.contributionsState?.['editor.contrib.folding'];
    if (foldingState && this.#options.folding !== false) {
      const rows = (foldingState.collapsedRegions || []).map((r) => [
        r.startLineNumber, r.endLineNumber, r.isCollapsed, r.source, r.checksum,
      ]);
      this.#act('api', CursorChangeReason.NotSet, () => {
        this.#core.foldingApplyMemento(rows, !!foldingState.foldedImports);
      });
      this.#refreshHiddenRanges();
      this.#scheduleFoldingUpdate();
    }
    if (state.viewState) {
      const view = state.viewState;
      if (view.firstPosition) {
        this.#scrollTo(this.#lineTop(view.firstPosition.lineNumber)
          - (view.firstPositionDeltaTop || 0));
      } else {
        this.#scrollTo(view.scrollTop || 0);
      }
      this.#scroller.scrollLeft = view.scrollLeft || 0;
    }
    // `FindWidget.setViewState`: re-add the extra-space zone at
    // the saved scroll top when it was visible. Restoring does
    // not reopen a closed find widget.
    const findState = state.contributionsState?.['editor.contrib.findController'];
    if (findState?.widgetViewZoneVisible && this.#findState?.isRevealed
      && !this.#findViewZone) {
      this.#findSyncViewZone(this.#findState);
      if (typeof findState.scrollTop === 'number') {
        this.setScrollTop(findState.scrollTop);
      }
    }
    if (state.cursorState?.length) {
      this.setSelections(state.cursorState.map((c) => new Selection(
        c.selectionStart.lineNumber, c.selectionStart.column, c.position.lineNumber, c.position.column)));
    }
    this.#syncWindow(true);
  }
  addCommand(keybinding, handler, context) {
    const id = `DYNAMIC_${++commandCount}`;
    this.#commands.set(id, handler);
    if (keybinding) {
      addKeybindingRuleService({ keybinding, command: id, when: context });
    }
    return id;
  }
  createContextKey(key, defaultValue) {
    const serviceKey = createContextKeyService(key, defaultValue);
    if (!this.#contextKeys.has(key)) this.#contextKeys.set(key, defaultValue);
    return {
      set: (value) => { this.#contextKeys.set(key, value); serviceKey.set(value); },
      reset: () => { this.#contextKeys.set(key, defaultValue); serviceKey.reset(); },
      get: () => serviceKey.get(),
    };
  }
  addAction(descriptor) {
    if ((typeof descriptor.id !== 'string') || (typeof descriptor.label !== 'string')
      || (typeof descriptor.run !== 'function')) {
      throw new Error('Invalid action descriptor, `id`, `label` and `run` are required properties!');
    }
    const action = {
      // Monaco prefixes a contributed action's id with the
      // editor id; lookup by the raw id still works.
      id: `vs.editor.ICodeEditor:${this.#id}:${descriptor.id}`,
      label: descriptor.label, alias: descriptor.alias ?? descriptor.label,
      precondition: descriptor.precondition, keybindings: descriptor.keybindings || [],
      contextMenuGroupId: descriptor.contextMenuGroupId, contextMenuOrder: descriptor.contextMenuOrder,
      run: (editor) => descriptor.run(editor ?? this),
    };
    this.#actions.set(descriptor.id, action);
    const rules = addKeybindingRulesService(action.keybindings.map((kb) => ({
      keybinding: kb, command: descriptor.id,
      when: descriptor.keybindingContext ?? descriptor.precondition,
    })));
    return { dispose: () => { rules.dispose(); this.#actions.delete(descriptor.id); } };
  }
  // The public action shape carries no context-menu fields;
  // those live in Monaco's menu registry, not on the action.
  #publicAction(action) {
    if (!action) return null;
    // Monaco's `IEditorAction`: id, label, alias, metadata,
    // isSupported and run; keybindings/preconditions live in the
    // keybinding and menu registries, not on the action.
    const editor = this;
    // Built-in action labels localize through the NLS table a
    // locale file installed; user action labels are literal.
    const builtin = ACTION_ORDER_INDEX.has(action.id);
    return {
      id: action.id,
      label: builtin ? localizeString(action.label) : action.label,
      alias: builtin
        ? localizeString(action.alias ?? action.label)
        : action.alias ?? action.label,
      metadata: action.metadata,
      // The action's own `isSupported` is Monaco's precondition
      // evaluated against the editor's context keys; actions
      // without one fall back to their precondition string.
      isSupported: () => action.isSupported
        ? action.isSupported()
        : !action.precondition
          || evaluateWhen(parseWhen(action.precondition)),
      run: async (args) => {
        const supported = action.isSupported
          ? action.isSupported()
          : !action.precondition
            || evaluateWhen(parseWhen(action.precondition));
        if (!supported) return;
        return action.run(editor, args);
      },
    };
  }
  getAction(id) { return this.#publicAction(this.#actions.get(id)); }
  getActions() {
    return [...this.#actions.values()]
      .sort((a, b) => (ACTION_ORDER_INDEX.get(a.id) ?? ACTION_ORDER.length)
        - (ACTION_ORDER_INDEX.get(b.id) ?? ACTION_ORDER.length))
      .map((a) => this.#publicAction(a));
  }
  getSupportedActions() {
    return this.getActions().filter((action) => !action.isSupported || action.isSupported());
  }
  getContribution(id) {
    if (id === 'editor.contrib.autoFormat' || id === 'editor.contrib.formatOnPaste') {
      this.#formatContributionsReady();
    }
    return this.#contributions.get(id) ?? null;
  }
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
  /**
   * Monaco's `changeViewZones`: the accessor is only valid inside
   * the callback, zone ids are `<letter><counter>`, and a zone
   * reserves its height after its line (0 = before the first line).
   * The layout arithmetic is `#zoneLayout`; the DOM placement is
   * the Rust view's `syncViewZones` (Monaco's `ViewZones.render`).
   */
  changeViewZones(callback) {
    let valid = true;
    const check = () => {
      if (!valid) throw new Error('Invalid change accessor');
    };
    const accessor = {
      addZone: (zone) => {
        check();
        const id = `${this.#viewZoneLetter}${++this.#viewZoneCounter}`;
        const record = {
          id,
          zone,
          afterLineNumber: zone.afterLineNumber | 0,
          afterColumn: zone.afterColumn,
          ordinal: (zone.ordinal ?? zone.afterColumn ?? 10000) | 0,
          seq: this.#viewZoneCounter,
          computedHeight: null,
        };
        this.#viewZones.set(id, record);
        for (const node of [zone.domNode, zone.marginDomNode]) {
          if (!node) continue;
          node.setAttribute('monaco-view-zone', id);
          node.style.position = 'absolute';
          node.style.width = '100%';
          node.style.display = 'none';
        }
        this.#viewZonesVersion++;
        this.#zoneLayoutCache = null;
        this.#zoneComputedHeight(record);
        return id;
      },
      removeZone: (id) => {
        check();
        if (!id) return;
        const record = this.#viewZones.get(id);
        if (!record) return;
        this.#viewZones.delete(id);
        for (const node of [record.zone.domNode, record.zone.marginDomNode]) {
          if (!node) continue;
          node.removeAttribute('monaco-view-zone');
          node.removeAttribute('monaco-visible-view-zone');
          node.remove();
        }
        this.#viewZonesVersion++;
        this.#zoneLayoutCache = null;
      },
      layoutZone: (id) => {
        check();
        if (!id) return;
        const record = this.#viewZones.get(id);
        if (!record) return;
        // Monaco rescans the position and height, not the ordinal.
        record.afterLineNumber = record.zone.afterLineNumber | 0;
        record.afterColumn = record.zone.afterColumn;
        this.#viewZonesVersion++;
        this.#zoneLayoutCache = null;
        this.#zoneComputedHeight(record);
      },
    };
    try {
      callback(accessor);
    } catch (error) {
      // Monaco's `safeInvoke1Arg` reports and swallows.
      setTimeout(() => { throw error; });
    } finally {
      valid = false;
    }
    this.#render();
    this.#syncViewZones();
    this.#emitters.viewZones?.fire();
  }

  /** A zone's reserved height in pixels (0 in a hidden area). */
  #zoneHeight(record) {
    const zone = record.zone;
    if (this.#zoneInHiddenArea(record)) return 0;
    const lh = this.#lineHeight();
    const height = typeof zone.heightInPx === 'number'
      ? zone.heightInPx
      : typeof zone.heightInLines === 'number'
        ? lh * zone.heightInLines
        : lh;
    return Math.trunc(height);
  }

  #zoneInHiddenArea(record) {
    if (record.zone.showInHiddenAreas || !this.#model) return false;
    const after = record.afterLineNumber;
    if (after <= 0) return false;
    const count = this.#core.getLineCount();
    const line = Math.min(after, count);
    const maxColumn = this.#core.getLineMaxColumn(line);
    const column = record.afterColumn ?? maxColumn;
    const beforeLine = column < maxColumn ? line : line + 1;
    return beforeLine <= count && this.#isHiddenLine(beforeLine);
  }

  /** `onComputedHeight`, when the height it reports changes. */
  #zoneComputedHeight(record) {
    const height = this.#zoneHeight(record);
    if (record.computedHeight === height) return;
    record.computedHeight = height;
    try {
      record.zone.onComputedHeight?.(height);
    } catch (error) {
      setTimeout(() => { throw error; });
    }
  }

  /**
   * Every reserved-height entry — public view zones plus the
   * internal code-lens and inline-completion zones — sorted by the
   * model line they sit above (`key`), then ordinal, then insertion
   * order, with prefix sums so line tops are a binary search, not a
   * document scan. Cached until zones, folding, or the internal
   * zones change.
   */
  #zoneLayout() {
    const lh = this.#lineHeight();
    const count = this.#model ? this.#core.getLineCount() : 0;
    const internal = new Map();
    if (this.#model) {
      for (const [line, height] of this.#codeLensZoneHeights()) {
        internal.set(line, (internal.get(line) ?? 0) + height);
      }
      for (const [line, height] of this.#inlineZoneHeights()) {
        internal.set(line, (internal.get(line) ?? 0) + height);
      }
      // The unicode banner reserves 26px above the first line
      // (`editor.setBanner(element, 26)`), it does not overlay it.
      if (this.#misc?.unicodeBanner) {
        internal.set(1, (internal.get(1) ?? 0) + 26);
      }
    }
    const key = [
      this.#viewZonesVersion, lh, count,
      JSON.stringify(this.#hiddenRanges),
      [...internal.entries()].map(([l, h]) => `${l}:${h}`).join(','),
      [...this.#viewZones.values()]
        .map((r) => `${r.id}:${r.afterLineNumber}:${r.afterColumn ?? ''}:${r.zone.heightInPx ?? ''}:${r.zone.heightInLines ?? ''}:${r.zone.showInHiddenAreas ? 1 : 0}`)
        .join(','),
    ].join('|');
    if (this.#zoneLayoutCache?.key === key) return this.#zoneLayoutCache;
    const entries = [];
    for (const [line, height] of internal) {
      if (height > 0) {
        entries.push({
          key: Math.max(1, line), ordinal: 10000, seq: 0, height, record: null,
        });
      }
    }
    for (const record of this.#viewZones.values()) {
      const height = this.#zoneHeight(record);
      entries.push({
        key: Math.max(1, Math.min(record.afterLineNumber, count) + 1),
        ordinal: record.ordinal,
        seq: record.seq,
        height,
        record,
      });
    }
    entries.sort((a, b) => a.key - b.key || a.ordinal - b.ordinal || a.seq - b.seq);
    let prefix = 0;
    const byKey = new Map();
    for (const entry of entries) {
      entry.prefixBefore = prefix;
      prefix += entry.height;
      byKey.set(entry.key, (byKey.get(entry.key) ?? 0) + entry.height);
    }
    const layout = { key, entries, byKey, total: prefix };
    this.#zoneLayoutCache = layout;
    return layout;
  }

  /** Reserved height above model lines up to and including `line`'s key. */
  #zoneHeightAbove(line) {
    const { entries } = this.#zoneLayout();
    let low = 0;
    let high = entries.length;
    while (low < high) {
      const mid = (low + high) >> 1;
      if (entries[mid].key <= line) low = mid + 1;
      else high = mid;
    }
    if (!low) return 0;
    const last = entries[low - 1];
    return last.prefixBefore + last.height;
  }

  /** The absolute top of a model line, view zones included. */
  #lineTop(line) {
    // A hidden line reports the top of the line before its hidden
    // range, as Monaco's lines layout does.
    for (const [start, end] of this.#hiddenRanges) {
      if (start <= line && line <= end) {
        return start > 1 ? this.#lineTop(start - 1) : 0;
      }
    }
    return (this.#modelToViewLine(line) - 1) * this.#lineHeight()
      + this.#zoneHeightAbove(line);
  }

  /** The absolute top of one zone entry. */
  #zoneEntryTop(entry) {
    const count = this.#model ? this.#core.getLineCount() : 0;
    if (entry.key > count) {
      return this.#visibleLineCount(count) * this.#lineHeight()
        + entry.prefixBefore;
    }
    // The entry sits above the first visible line at or after its
    // key, so a zone shown in a hidden area lands right after the
    // fold start line.
    let line = entry.key;
    for (const [start, end] of this.#hiddenRanges) {
      if (start <= line && line <= end) line = end + 1;
    }
    if (line > count) {
      return this.#visibleLineCount(count) * this.#lineHeight()
        + entry.prefixBefore;
    }
    return (this.#modelToViewLine(line) - 1) * this.#lineHeight()
      + entry.prefixBefore;
  }

  /** The first view line whose bottom is below `y`. */
  #firstViewLineBelow(y) {
    const count = this.#model ? this.#core.getLineCount() : 0;
    const viewCount = Math.max(1, this.#visibleLineCount(count));
    const lh = this.#lineHeight();
    let low = 1;
    let high = viewCount;
    let answer = viewCount;
    while (low <= high) {
      const mid = (low + high) >> 1;
      const bottom = this.#lineTop(this.#viewToModelLine(mid)) + lh;
      if (bottom > y) {
        answer = mid;
        high = mid - 1;
      } else {
        low = mid + 1;
      }
    }
    return answer;
  }

  /** The last view line whose top is above `y`. */
  #lastViewLineBefore(y) {
    const count = this.#model ? this.#core.getLineCount() : 0;
    const viewCount = Math.max(1, this.#visibleLineCount(count));
    let low = 1;
    let high = viewCount;
    let answer = 1;
    while (low <= high) {
      const mid = (low + high) >> 1;
      if (this.#lineTop(this.#viewToModelLine(mid)) < y) {
        answer = mid;
        low = mid + 1;
      } else {
        high = mid - 1;
      }
    }
    return answer;
  }

  getTopForLineNumber(lineNumber, includeViewZones = false) {
    if (!this.#model) return 0;
    const count = this.#core.getLineCount();
    const line = Math.max(1, Math.min(lineNumber | 0, count));
    // Monaco converts to a view line first; with `includeViewZones`
    // the whitespace above that view line is excluded, so the
    // result is the top of the zone area above the line.
    const view = this.#modelToViewLine(line);
    const before = view - (includeViewZones ? 1 : 0);
    let whitespace = 0;
    for (const entry of this.#zoneLayout().entries) {
      if (this.#zoneViewKey(entry) <= before) whitespace += entry.height;
    }
    return (view - 1) * this.#lineHeight() + whitespace;
  }

  /** The view line a zone entry sits above. */
  #zoneViewKey(entry) {
    const count = this.#model ? this.#core.getLineCount() : 0;
    let line = entry.key;
    for (const [start, end] of this.#hiddenRanges) {
      if (start <= line && line <= end) line = end + 1;
    }
    if (line > count) return this.#visibleLineCount(count) + 1;
    return this.#modelToViewLine(line);
  }

  getBottomForLineNumber(lineNumber, includeViewZones = false) {
    if (!this.#model) return 0;
    const line = Math.max(1, Math.min(lineNumber | 0, this.#core.getLineCount()));
    let bottom = this.getTopForLineNumber(line) + this.#lineHeight();
    if (includeViewZones) {
      for (const entry of this.#zoneLayout().entries) {
        if (entry.key === line + 1) bottom += entry.height;
      }
    }
    return bottom;
  }

  onDidChangeViewZones(listener, thisArgs, disposables) {
    this.#emitters.viewZones ??= new Emitter({ deliveryQueue: this.#queue });
    return this.#emitters.viewZones.event(listener, thisArgs, disposables);
  }

  onDidContentSizeChange(listener, thisArgs, disposables) {
    this.#emitters.contentSize ??= new Emitter({ deliveryQueue: this.#queue });
    return this.#emitters.contentSize.event(listener, thisArgs, disposables);
  }

  getContentWidth() {
    return this.#contentWidth || 0;
  }

  /**
   * Places the zone DOM nodes for the current scroll position and
   * fires `onDomNodeTop`, as Monaco's `ViewZones.render` does on
   * every frame.
   */
  #syncViewZones() {
    if (!this.#rustView) return;
    // No public zones and none synced before: nothing to place, and
    // the margin rect below would force layout on every render.
    if (!this.#viewZones.size && !this.#viewZonesSynced) return;
    this.#viewZonesSynced = this.#viewZones.size > 0;
    const scrollTop = this.#scroller.scrollTop;
    const viewportHeight = this.#scroller.clientHeight || 600;
    const layout = this.#zoneLayout();
    const zones = [];
    const contentNodes = [];
    const marginNodes = [];
    let anyVisible = false;
    let minWidth = 0;
    // DOM order is insertion order, as in Monaco; layout order only
    // decides the tops.
    const entryByRecord = new Map(
      layout.entries.filter((entry) => entry.record)
        .map((entry) => [entry.record, entry]));
    const hiddenSignature = JSON.stringify(this.#hiddenRanges);
    for (const record of this.#viewZones.values()) {
      const entry = entryByRecord.get(record);
      if (!entry) continue;
      minWidth = Math.max(minWidth, record.zone.minWidthInPx ?? 0);
      const top = this.#zoneEntryTop(entry);
      const inViewport = top < scrollTop + viewportHeight
        && ((entry.height > 0 && top + entry.height > scrollTop)
          || (entry.height === 0 && !this.#zoneInHiddenArea(record)
            && top >= scrollTop));
      if (inViewport) anyVisible = true;
      zones.push({
        id: record.id,
        visible: inViewport,
        top,
        marginTop: top,
        height: entry.height,
      });
      contentNodes.push(record.zone.domNode ?? null);
      marginNodes.push(record.zone.marginDomNode ?? null);
      try {
        record.zone.onDomNodeTop?.(inViewport ? top - scrollTop : -1000000 - scrollTop);
      } catch (error) {
        setTimeout(() => { throw error; });
      }
      // A hidden-area change recomputes every whitespace in Monaco
      // and reports each computed height again, changed or not.
      if (record.hiddenSignature !== undefined
        && record.hiddenSignature !== hiddenSignature) {
        record.computedHeight = undefined;
      }
      record.hiddenSignature = hiddenSignature;
      this.#zoneComputedHeight(record);
    }
    // The textarea cover also carries Monaco's `margin` class;
    // the margin element is the one with width.
    const marginWidth = [...this.#root.querySelectorAll('.margin')]
      .map((el) => el.getBoundingClientRect().width)
      .find((width) => width > 0) ?? 0;
    this.#rustView.syncViewZones(JSON.stringify({
      containerWidth: anyVisible
        ? Math.max(this.#scroller.scrollWidth, this.#scroller.clientWidth, minWidth)
        : 0,
      marginWidth: anyVisible ? marginWidth : 0,
      scrollTop,
      zones,
    }), contentNodes, marginNodes);
  }

  /** Shifts view zones with a content change, as the lines layout does. */
  #shiftViewZones(event) {
    if (!this.#viewZones.size || !event?.changes) return;
    let changed = false;
    for (const change of event.changes) {
      const range = change.range;
      if (!range) continue;
      const newLines = (change.text.match(/\n/g) || []).length;
      const delta = newLines - (range.endLineNumber - range.startLineNumber);
      if (!delta) continue;
      for (const record of this.#viewZones.values()) {
        if (record.afterLineNumber > range.endLineNumber) {
          record.afterLineNumber += delta;
          changed = true;
        }
      }
    }
    if (changed) {
      this.#viewZonesVersion++;
      this.#zoneLayoutCache = null;
    }
  }
  addContentWidget(widget) { this.#contentWidgets.set(widget.getId(), widget); this.#layoutWidget(widget, 'content'); }
  layoutContentWidget(widget) { this.#layoutWidget(widget, 'content'); }
  removeContentWidget(widget) { widget.getDomNode()?.remove(); this.#contentWidgets.delete(widget.getId()); }
  addOverlayWidget(widget) { this.#overlayWidgets.set(widget.getId(), widget); this.#layoutWidget(widget, 'overlay'); }
  layoutOverlayWidget(widget) { this.#layoutWidget(widget, 'overlay'); }
  removeOverlayWidget(widget) { widget.getDomNode()?.remove(); this.#overlayWidgets.delete(widget.getId()); }
  addGlyphMarginWidget(widget) { this.#glyphMarginWidgets.set(widget.getId(), widget); this.#syncWindow(true); this.#layoutWidget(widget, 'glyph'); }
  layoutGlyphMarginWidget(widget) { this.#layoutWidget(widget, 'glyph'); }
  removeGlyphMarginWidget(widget) { widget.getDomNode()?.remove(); this.#glyphMarginWidgets.delete(widget.getId()); this.#syncWindow(true); }
  #layoutWidget(widget, kind) {
    const node = widget.getDomNode();
    if (!node) return;
    node.setAttribute('widgetid', widget.getId());
    node.style.position = 'absolute';
    node.style.zIndex = '10';
    const position = widget.getPosition?.();
    const layout = this.getLayoutInfo();
    if (kind === 'overlay') {
      // OverlayWidgetPositionPreference: TOP_RIGHT_CORNER 0,
      // BOTTOM_RIGHT_CORNER 1, TOP_CENTER 2. The right corner
      // leaves room for the minimap and two scrollbar widths.
      const maxRight = 2 * layout.verticalScrollbarWidth
        + layout.minimap.minimapWidth;
      if (position?.preference === 1) {
        node.style.top = `${layout.height - node.offsetHeight
          - 2 * layout.horizontalScrollbarHeight}px`;
        node.style.bottom = '';
        node.style.right = `${maxRight}px`;
      } else if (position?.preference === 2) {
        node.style.top = '0px';
        node.style.right = '50%';
      } else {
        node.style.top = '0px';
        node.style.right = `${maxRight}px`;
      }
      node.style.left = '';
      const container = this.#root.querySelector('.overlayWidgets')
        ?? this.#root;
      if (node.parentElement !== container) container.append(node);
      return;
    }
    if (kind === 'glyph') {
      // Inside `.glyph-margin-widgets`, at its lane's index on its
      // line (`GlyphMarginWidgets`).
      const range = position?.range;
      const lane = position?.lane ?? 2;
      const line = range?.startLineNumber ?? 1;
      const laneIndex = Math.max(0,
        this.#glyphLanesAtLine(line).indexOf(lane));
      const lh = this.#lineHeight();
      if (node.style.display !== 'none') node.style.display = 'block';
      node.style.top = `${this.#lineTop(line) - this.#scroller.scrollTop}px`;
      node.style.left = `${layout.glyphMarginLeft + laneIndex * lh}px`;
      node.style.width = `${lh}px`;
      node.style.height = `${lh}px`;
      const container = this.#root.querySelector('.glyph-margin-widgets')
        ?? this.#root;
      if (node.parentElement !== container) container.append(node);
      return;
    }
    if (position?.position) {
      const box = this.#caretBox(position.position.lineNumber, position.position.column);
      const root = this.#root.getBoundingClientRect();
      if (box) {
        // ContentWidgetPositionPreference: EXACT 0, ABOVE 1, BELOW 2.
        const preferences = Array.isArray(position.preference)
          ? position.preference : [position.preference ?? 2];
        const preference = preferences[0];
        node.style.left = `${box.left - root.left}px`;
        node.style.top = preference === 0
          ? `${box.top - root.top}px`
          : preference === 1
            ? `${box.top - root.top - node.offsetHeight}px`
            : `${box.top - root.top + this.#lineHeight()}px`;
      }
    }
    let container = this.#root.querySelector(':scope > .contentWidgets');
    if (!container) {
      container = document.createElement('div');
      container.className = 'contentWidgets';
      container.style.cssText = 'position:absolute;top:0;left:0;width:100%;height:100%;pointer-events:none;';
      this.#root.append(container);
    }
    node.style.pointerEvents = 'auto';
    if (node.parentElement !== container) container.append(node);
  }
  setAriaOptions(options) {
    if (options.ariaLabel) this.updateOptions({ ariaLabel: options.ariaLabel });
  }
  applyFontInfo(target) { applyFontInfoTo(target, this.getFontInfo()); }
  #fontMetrics() {
    const key = `${this.#options.fontFamily}|${this.#options.fontSize || 14}|${this.#options.letterSpacing || 0}`;
    if (this.#fontMetricsCache?.key !== key) {
      this.#fontMetricsCache = {
        key,
        metrics: JSON.parse(this.#rustView.remeasureFonts(
          this.#options.fontFamily, this.#options.fontSize || 14,
          this.#options.letterSpacing || 0)),
      };
    }
    return this.#fontMetricsCache.metrics;
  }
  #fontMetricsCache = null;

  getFontInfo() {
    const metrics = this.#fontMetrics();
    const ligatures = this.#options.fontLigatures;
    return new FontInfo({
      pixelRatio: window.devicePixelRatio || 1,
      fontFamily: this.#options.fontFamily,
      fontWeight: String(this.#options.fontWeight ?? 'normal'),
      fontSize: this.#zoomedFontSize(),
      fontFeatureSettings: typeof ligatures === 'string' ? ligatures
        : ligatures ? '"liga" on, "calt" on' : '"liga" off, "calt" off',
      fontVariationSettings: typeof this.#options.fontVariations === 'string'
        ? this.#options.fontVariations : 'normal',
      lineHeight: this.#lineHeight(), letterSpacing: this.#options.letterSpacing || 0,
      isMonospace: metrics.isMonospace,
      typicalHalfwidthCharacterWidth: metrics.charWidth,
      typicalFullwidthCharacterWidth: metrics.charWidth * 2,
      canUseHalfwidthRightwardsArrow: false,
      spaceWidth: metrics.spaceWidth, middotWidth: metrics.charWidth,
      wsmiddotWidth: metrics.charWidth, maxDigitWidth: metrics.digitWidth,
    }, true);
  }
  writeScreenReaderContent(reason) { return undefined; }
  render(forceRedraw) { this.#render(!!forceRedraw, !!forceRedraw); }
  handleAccessibilityHelp() { return undefined; }
  showAccessibilityHelp() { return undefined; }
  getTargetAtClientPoint(clientX, clientY) {
    const rect = this.#root.getBoundingClientRect();
    if (clientX < rect.left || clientX >= rect.right
      || clientY < rect.top || clientY >= rect.bottom) return null;
    const layout = this.getLayoutInfo();
    const x = clientX - rect.left;
    const element = document.elementFromPoint(clientX, clientY);
    const charWidth = Math.max(1,
      this.getFontInfo().typicalHalfwidthCharacterWidth);
    // Monaco's `_getMouseColumn`, over the content offset.
    const mouseColumnOf = (position, keepColumn = false) => {
      if (keepColumn && position && this.#model
        && position.column < this.#model.getLineMaxColumn(position.lineNumber)) {
        return position.column;
      }
      const offset = this.#scroller.scrollLeft + x - layout.contentLeft;
      return offset < 0 ? 1 : Math.round(offset / charWidth) + 1;
    };
    const T = enums.MouseTargetType;

    // Content and overlay widgets first (`_hitTestContentWidget`,
    // `_hitTestOverlayWidget`): the detail is the widget id.
    for (const [widgets, type] of [
      [this.#contentWidgets, T.CONTENT_WIDGET],
      [this.#overlayWidgets, T.OVERLAY_WIDGET],
    ]) {
      for (const widget of widgets.values()) {
        const node = widget.getDomNode();
        if (node && element && node.contains(element)) {
          return {
            type, element, mouseColumn: mouseColumnOf(null),
            position: null, range: null, detail: widget.getId(),
          };
        }
      }
    }

    const pos = this.#positionFromPoint(clientX, clientY);
    if (!pos) return null;
    const position = new Position(pos.lineNumber, pos.column);

    // The minimap and the scrollable element's scrollbar/overview
    // ruler answer as scrollbar targets (`_hitTestMinimap`,
    // `_hitTestScrollbarSlider`, `_hitTestScrollbar`).
    const inMinimap = layout.minimap.minimapWidth > 0
      && x >= layout.minimap.minimapLeft
      && x < layout.minimap.minimapLeft + layout.minimap.minimapWidth;
    const inScrollbar = layout.verticalScrollbarWidth > 0
      && x >= rect.width - layout.verticalScrollbarWidth;
    if (inMinimap || inScrollbar) {
      const maxColumn = this.#model
        ? this.#model.getLineMaxColumn(pos.lineNumber) : 1;
      const scrollbarPosition = new Position(pos.lineNumber, maxColumn);
      return {
        type: T.SCROLLBAR, element,
        mouseColumn: mouseColumnOf(scrollbarPosition),
        position: scrollbarPosition,
        range: new Range(pos.lineNumber, maxColumn, pos.lineNumber, maxColumn),
      };
    }

    // A foreign element inside the editor (not part of the view)
    // answers unknown, as Monaco's hit test falls through.
    if (element && element !== this.#root
      && !element.closest('.overflow-guard, .contentWidgets, '
        + '.overlayWidgets, .overflowingContentWidgets')) {
      return {
        type: T.UNKNOWN, element, mouseColumn: mouseColumnOf(null),
        position: null, range: null,
      };
    }

    const types = {
      margin: T.GUTTER_LINE_NUMBERS,
      gutterLineDecorations: T.GUTTER_LINE_DECORATIONS,
      contentText: T.CONTENT_TEXT,
      contentEmpty: T.CONTENT_EMPTY,
      contentViewZone: T.CONTENT_VIEW_ZONE,
      gutterViewZone: T.GUTTER_VIEW_ZONE,
    };
    let type = types[pos.target] ?? T.CONTENT_TEXT;
    // Margin sub-areas by offset (`_hitTestMargin`): glyph margin
    // (with its lane), line numbers, then line decorations.
    let marginDetail = null;
    if (pos.target !== 'gutterViewZone'
      && x < layout.contentLeft && x >= layout.glyphMarginLeft) {
      const detail = {
        isAfterLines: false,
        glyphMarginLeft: layout.glyphMarginLeft,
        glyphMarginWidth: layout.glyphMarginWidth,
        lineNumbersWidth: layout.lineNumbersWidth,
        offsetX: Math.abs(x),
      };
      let offset = x - layout.glyphMarginLeft;
      if (offset <= layout.glyphMarginWidth) {
        type = T.GUTTER_GLYPH_MARGIN;
        const lanes = this.#glyphLanesAtLine(pos.lineNumber);
        detail.glyphMarginLane = lanes[
          Math.floor(offset / this.#lineHeight())];
      } else {
        offset -= layout.glyphMarginWidth;
        type = offset <= layout.lineNumbersWidth
          ? T.GUTTER_LINE_NUMBERS : T.GUTTER_LINE_DECORATIONS;
      }
      marginDetail = detail;
    }
    if (type === T.CONTENT_TEXT
      && x > layout.contentLeft + Math.max(0, this.getWidthOfLine(pos.lineNumber))) {
      type = T.CONTENT_EMPTY;
    }
    let range;
    let detail;
    if (type === T.CONTENT_TEXT) {
      range = new Range(pos.lineNumber, Math.max(1, pos.column - 1),
        pos.lineNumber, pos.column);
      detail = { mightBeForeignElement: false, injectedText: null };
    } else if (type === T.CONTENT_EMPTY) {
      range = new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column);
      const lineWidth = this.getWidthOfLine(pos.lineNumber);
      detail = {
        isAfterLines: false,
        horizontalDistanceToText: Math.max(0,
          Math.round(x - layout.contentLeft - Math.max(0, lineWidth))),
      };
    } else if (marginDetail) {
      const maxColumn = this.#model
        ? this.#model.getLineMaxColumn(pos.lineNumber) : 1;
      range = new Range(pos.lineNumber, 1, pos.lineNumber, maxColumn);
      detail = marginDetail;
    } else {
      range = new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column);
    }
    const target = {
      type, element, position,
      mouseColumn: mouseColumnOf(position, pos.target === 'contentText'), range,
    };
    if (detail !== undefined) target.detail = detail;
    if (pos.viewZoneId) {
      target.detail = {
        viewZoneId: pos.viewZoneId,
        positionBefore: pos.positionBefore,
        positionAfter: pos.positionAfter,
        position,
        afterLineNumber: pos.afterLineNumber,
      };
    }
    return target;
  }

  // -- Remaining ICodeEditor surface (milestone 9) ----------------------------

  hasPendingScrollAnimation() { return false; }

  handleInitialized() { return undefined; }

  renderAsync(forceRedraw) { this.render(forceRedraw); }

  revealAllCursors(revealHorizontal, minimalReveal) {
    if (this.#model) this.#revealCursors('api');
  }

  getVisibleColumnFromPosition(rawPosition) {
    if (!this.#model) return rawPosition.column;
    const position = this.#model.validatePosition(rawPosition);
    const tabSize = this.#model.getOptions().tabSize;
    const line = this.#model.getLineContent(position.lineNumber);
    let visible = 0;
    for (let i = 0; i < position.column - 1 && i < line.length; i++) {
      visible += line[i] === '\t' ? tabSize - (visible % tabSize) : 1;
    }
    return visible + 1;
  }

  getTopForPosition(lineNumber, column) {
    return this.getTopForLineNumber(lineNumber);
  }

  getLineHeightForPosition(position) {
    if (!this.#model) return -1;
    if (this.#hiddenRanges.some(([start, end]) =>
      start <= position.lineNumber && position.lineNumber <= end)) return 0;
    return this.#lineHeight();
  }

  getFontSizeAtPosition(position) {
    if (!this.#model) return null;
    return `${this.#zoomedFontSize()}px`;
  }

  getOffsetForColumn(lineNumber, column) {
    const box = this.#caretBox(lineNumber, column);
    if (!box) return -1;
    const content = this.#root.querySelector('.lines-content')
      ?.getBoundingClientRect();
    return content ? Math.round(box.left - content.left) : -1;
  }

  getWidthOfLine(lineNumber) {
    if (!this.#model) return -1;
    const maxColumn = this.#model.getLineMaxColumn(lineNumber);
    const offset = this.getOffsetForColumn(lineNumber, maxColumn);
    return offset;
  }

  setBanner(domNode, domNodeHeight) {
    // Monaco prepends the banner to the editor's container element
    // and reserves its height in the layout, so the editor root
    // moves below it and shrinks by that height.
    if (this.#bannerDomNode) this.#bannerDomNode.remove();
    this.#bannerDomNode = domNode ?? null;
    this.#bannerHeight = domNode ? domNodeHeight : 0;
    if (this.#bannerDomNode) {
      this.#root.parentElement?.prepend(this.#bannerDomNode);
    }
    this.#syncWindow(true);
    this.#emitters.layout.fire(this.getLayoutInfo());
  }

  #bannerDomNode = null;
  #bannerHeight = 0;

  /** `ICommand` execution: builder edits plus a cursor-state computer. */
  executeCommand(source, command) {
    if (!this.#model) return;
    const edits = [];
    const tracked = new Map();
    let trackedCount = 0;
    const builder = {
      addEditOperation: (range, text, forceMoveMarkers) => {
        edits.push({ range, text, forceMoveMarkers });
      },
      addTrackedEditOperation: (range, text, forceMoveMarkers) => {
        edits.push({ range, text, forceMoveMarkers, _isTracked: true });
      },
      trackSelection: (selection, trackPreviousOnEmpty) => {
        const id = `tracked-${++trackedCount}`;
        const range = new Range(
          selection.selectionStartLineNumber, selection.selectionStartColumn,
          selection.positionLineNumber, selection.positionColumn);
        const [decorationId] = this.#model.deltaDecorations([], [{
          range,
          options: {
            stickiness: trackPreviousOnEmpty
              ? enums.TrackedRangeStickiness.AlwaysGrowsWhenTypingAtEdges
              : enums.TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
          },
        }], this.#id);
        tracked.set(id, decorationId);
        return id;
      },
    };
    command.getEditOperations(this.#model, builder);
    const helperFor = (inverseEditOperations) => ({
      getInverseEditOperations: () => inverseEditOperations,
      getTrackedSelection: (id) => {
        const range = this.#model.getDecorationRange(tracked.get(id));
        return range
          ? new Selection(range.startLineNumber, range.startColumn,
            range.endLineNumber, range.endColumn)
          : null;
      },
    });
    if (!edits.length) {
      const selection = command.computeCursorState(this.#model, helperFor([]));
      if (selection) this.setSelection(selection, source);
      return;
    }
    this.executeEdits(source, edits, (inverseEditOperations) => {
      const selection = command.computeCursorState(
        this.#model, helperFor(inverseEditOperations));
      return selection ? [selection] : null;
    });
    if (tracked.size) {
      this.#model.deltaDecorations([...tracked.values()], [], this.#id);
    }
  }

  executeCommands(source, commands) {
    for (const command of commands) this.executeCommand(source, command);
  }

  // -- Find and replace -------------------------------------------------------

  /** Registers the find actions and the controller contribution. */
  #registerFind() {
    for (const [id, label, keybindings] of FIND_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        run: () => { this.trigger('api', id); },
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.findController', {
      getId: () => 'editor.contrib.findController',
      getState: () => editor.#core.findState(),
      closeFindWidget: () => editor.trigger('api', 'closeFindWidget'),
      dispose: () => {},
    });
    this.#core.findLoadQueryState(
      !!findStorage['editor.matchCase'], !!findStorage['editor.wholeWord'],
      !!findStorage['editor.isRegex'], !!findStorage['editor.preserveCase']);
  }


  // -- Folding ----------------------------------------------------------------

  /** Registers the folding actions and the controller contribution. */
  #registerFolding() {
    for (const [id, label, keybindings] of FOLDING_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        precondition: 'foldingEnabled',
        isSupported: () => this.#foldingEnabled(),
        run: (_editor, args) => this.#runFoldingAction(id, args),
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.folding', {
      getId: () => 'editor.contrib.folding',
      getFoldingModel: () => editor.#foldingModel(),
      dispose: () => {},
    });
  }

  /** The folding model as the contribution exposes it internally. */
  #foldingModel() {
    if (!this.#model || this.#options.folding === false) return null;
    const regions = this.#core.foldingRegions();
    const editor = this;
    return {
      regions: {
        length: regions.length,
        getStartLineNumber: (i) => regions[i][0],
        getEndLineNumber: (i) => regions[i][1],
        isCollapsed: (i) => regions[i][2],
      },
      getRegionAtLine: (line) => {
        const found = regions.find(([start]) => start === line);
        return found ? { startLineNumber: found[0], endLineNumber: found[1], isCollapsed: found[2] } : null;
      },
      get hiddenRanges() { return editor.#hiddenRanges.map(([s, e]) => new Range(s, 1, e, 1)); },
    };
  }

  #foldingEnabled() {
    return !!this.#model && this.#options.folding !== false;
  }

  #applyFoldingOptions() {
    const o = this.#options;
    this.#core.setFoldingOptions({
      enabled: o.folding !== false,
      useProviders: o.foldingStrategy !== 'indentation',
      highlight: o.foldingHighlight !== false,
      importsByDefault: !!o.foldingImportsByDefault,
      maximumRegions: Math.min(65000, Math.max(10, o.foldingMaximumRegions ?? 5000)),
      showControls: o.showFoldingControls ?? 'mouseover',
      unfoldOnClickAfterEndOfLine: !!o.unfoldOnClickAfterEndOfLine,
    });
    this.#refreshHiddenRanges();
  }

  /** Reads the hidden ranges from the core (they track edits). */
  #refreshHiddenRanges() {
    if (!this.#model) { this.#hiddenRanges = []; return this.#hiddenRanges; }
    const flat = this.#core.foldingHiddenRanges();
    const ranges = [];
    for (let i = 0; i + 1 < flat.length; i += 2) ranges.push([flat[i], flat[i + 1]]);
    for (const range of this.#externalHiddenRanges) ranges.push(range);
    ranges.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const merged = [];
    for (const [start, end] of ranges) {
      const last = merged[merged.length - 1];
      if (last && start <= last[1] + 1) last[1] = Math.max(last[1], end);
      else merged.push([start, end]);
    }
    this.#hiddenRanges = merged;
    return merged;
  }

  /**
   * Monaco's internal `setHiddenAreas` (the diff editor's
   * unchanged-region hiding): ranges of lines not rendered, on top
   * of folding's. `onDidChangeHiddenAreas` fires when they change.
   */
  setHiddenAreas(ranges) {
    const next = (ranges || [])
      .map((r) => [r.startLineNumber, r.endLineNumber])
      .filter(([start, end]) => end >= start && start >= 1)
      .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    if (JSON.stringify(next) === JSON.stringify(this.#externalHiddenRanges)) return;
    this.#externalHiddenRanges = next;
    this.#refreshHiddenRanges();
    this.#zoneLayoutCache = null;
    this.#emitters.hiddenAreas?.fire();
    this.#render(true);
    this.#syncWindow(true);
    this.#visibleLinesChanged();
  }

  onDidChangeHiddenAreas(listener, thisArgs, disposables) {
    this.#emitters.hiddenAreas ??= new Emitter({ deliveryQueue: this.#queue });
    return this.#emitters.hiddenAreas.event(listener, thisArgs, disposables);
  }

  /** Monaco's internal `getWhitespaces`: the view zones, for the diff alignment. */
  getWhitespaces() {
    return [...this.#viewZones.values()].map((record) => ({
      id: record.id,
      afterLineNumber: record.afterLineNumber,
      height: this.#zoneHeight(record),
    }));
  }

  /** View lines a model line wraps to (the diff alignment's wrapping heights). */
  _modelLineViewLineCount(lineNumber) {
    if (!this.#model) return 1;
    return this.#wrapSegments(this.#model.getLineContent(lineNumber)).length;
  }

  #isHiddenLine(line) {
    return this.#hiddenRanges.some(([s, e]) => s <= line && line <= e);
  }

  /** The view line a model line is on; a hidden line is on its collapsed line. */
  #modelToViewLine(line) {
    let view = line;
    for (const [s, e] of this.#hiddenRanges) {
      if (e < line) view -= e - s + 1;
      else if (s <= line) view -= line - s + 1;
      else break;
    }
    return Math.max(1, view);
  }

  /** The model line on a view line. */
  #viewToModelLine(viewLine) {
    let model = viewLine;
    for (const [s, e] of this.#hiddenRanges) {
      if (s - 1 < model) model += e - s + 1;
      else break;
    }
    return model;
  }

  #visibleLineCount(count) {
    let hidden = 0;
    for (const [s, e] of this.#hiddenRanges) {
      if (s > count) break;
      hidden += Math.min(e, count) - s + 1;
    }
    return count - hidden;
  }

  /** Schedules a recomputation, resetting the 200ms delay (`Delayer`). */
  #scheduleFoldingUpdate() {
    if (!this.#foldingEnabled() || this.#disposed) return;
    if (!this.#foldingPending) {
      this.#foldingPending = new Promise((resolve) => { this.#foldingResolve = resolve; });
    }
    clearTimeout(this.#foldingTimer);
    this.#foldingTimer = setTimeout(() => {
      this.#foldingTimer = 0;
      void this.#updateFolding();
    }, foldingDebounce.get(this.#model));
  }

  /** A provider was registered, changed or disposed. */
  scheduleFoldingUpdateForProvider(entry) {
    if (!this.#model || this.#disposed) return;
    if (selectorMatches(entry.selector, this.#model)) this.#scheduleFoldingUpdate();
  }

  /** Waits for the pending recomputation, as a folding action does. */
  async #foldingReady() {
    while (this.#foldingPending) {
      const pending = this.#foldingPending;
      await pending;
      if (this.#foldingPending === pending) break;
    }
  }

  /** One recomputation: collect provider ranges, then update the core. */
  async #updateFolding() {
    const resolve = this.#foldingResolve;
    this.#foldingPending = null;
    this.#foldingResolve = null;
    const generation = ++this.#foldingGeneration;
    const started = Date.now();
    try {
      if (!this.#foldingEnabled() || this.#disposed) return;
      const model = this.#model;
      const useProviders = this.#options.foldingStrategy !== 'indentation';
      const providers = useProviders ? foldingProvidersFor(model) : [];
      let providerRanges = null;
      let providerId = 'indent';
      if (providers.length) {
        providerId = 'syntax';
        const collected = [];
        let anyResult = false;
        const source = new CancellationTokenSource();
        const results = await Promise.all(providers.map(async (entry, rank) => {
          try {
            return await entry.provider.provideFoldingRanges(model, {}, source.token);
          } catch {
            return null;
          }
        }));
        if (generation !== this.#foldingGeneration || this.#model !== model || this.#disposed) return;
        results.forEach((result, rank) => {
          if (result === null || result === undefined) return;
          anyResult = true;
          for (const range of result) {
            collected.push([
              range.start, range.end,
              range.kind ? (range.kind.value ?? String(range.kind)) : null,
              rank,
            ]);
          }
        });
        providerRanges = anyResult ? collected : null;
      }
      // Keep the line at the top of the viewport where it is when imports
      // fold by default (Monaco's stable scroll state, approximated).
      const topLine = this.#viewToModelLine(this.#firstViewLineBelow(this.#scroller.scrollTop));
      const topDelta = this.#scroller.scrollTop - this.#lineTop(topLine);
      this.#act('api', CursorChangeReason.NotSet, () => {
        this.#core.foldingUpdate(providerRanges, providerId);
      });
      this.#refreshHiddenRanges();
      this.#sticky.treeVersion++;
      this.#sticky.indentVersion++;
      const wanted = this.#lineTop(topLine) + topDelta;
      if (Math.abs(wanted - this.#scroller.scrollTop) > 0.5 && this.#scroller.scrollTop > 0) {
        this.#scrollTo(wanted);
      }
      this.#model?.flushEvents();
      this.#render();
      this.#renderSelections();
      foldingDebounce.update(model, Date.now() - started);
    } finally {
      resolve?.();
    }
  }

  /** Runs a folding action after the pending recomputation settles. */
  async #runFoldingAction(id, args) {
    if (!this.#model) return;
    if (args !== undefined && (args === null || typeof args !== 'object'
      || (args.levels !== undefined && typeof args.levels !== 'number')
      || (args.direction !== undefined && typeof args.direction !== 'string')
      || (args.selectionLines !== undefined
        && (!Array.isArray(args.selectionLines)
          || args.selectionLines.some((n) => typeof n !== 'number'))))) {
      return;
    }
    await this.#foldingReady();
    if (!this.#model || this.#disposed || this.#options.folding === false) return;
    const outcome = this.#act('api', CursorChangeReason.NotSet, () => this.#core.foldingAction(id, args ?? {}));
    this.#refreshHiddenRanges();
    this.#model.flushEvents();
    this.#render();
    this.#renderSelections();
    const selection = this.getSelection();
    if (selection) {
      this.#revealRange(
        new Range(selection.selectionStartLineNumber, 1, selection.selectionStartLineNumber, 1),
        RevealType.CenterIfOutsideViewport, false);
    }
    if (outcome?.scheduleUpdate) this.#scheduleFoldingUpdate();
  }

  /** `cursorMove` by its Monaco id, with its payload. */
  #runCursorMove(payload, source) {
    const args = payload ?? {};
    this.#act(source || 'api', CursorChangeReason.Explicit, () => this.#core.cursorMove(args));
    this.#renderSelections();
    this.#revealCursors(source);
    return true;
  }

  /**
   * The mouse-down half of a folding click (`onEditorMouseDown`): a click on
   * the gutter control, or at the end of a line with hidden ranges (or past
   * it, with `unfoldOnClickAfterEndOfLine`).
   */
  #foldingMouseDown(e, pos) {
    this.#foldingMouse = null;
    if (!this.#foldingEnabled() || (e.button !== 0 && e.button !== 1)) return;
    if (pos.target === 'gutterLineDecorations') {
      if ((pos.offsetX ?? 0) < 4) return;
      this.#foldingMouse = { line: pos.lineNumber, iconClicked: true };
      return;
    }
    const hidden = this.#refreshHiddenRanges();
    if (!hidden.length) return;
    if (pos.target === 'contentEmpty' && (this.#options.unfoldOnClickAfterEndOfLine
      || hidden.some(([s]) => s === pos.lineNumber + 1))) {
      this.#foldingMouse = { line: pos.lineNumber, iconClicked: false };
    } else if (pos.target === 'contentText'
      && pos.column >= this.#core.getLineMaxColumn(pos.lineNumber)) {
      this.#foldingMouse = { line: pos.lineNumber, iconClicked: false };
    }
  }

  /** The mouse-up half (`onEditorMouseUp`). */
  #foldingMouseUp(e) {
    const down = this.#foldingMouse;
    this.#foldingMouse = null;
    if (!down || !this.#foldingEnabled()) return;
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos || pos.lineNumber !== down.line) return;
    if (down.iconClicked && pos.target !== 'gutterLineDecorations') return;
    if (!down.iconClicked && pos.target === 'contentText'
      && pos.column < this.#core.getLineMaxColumn(pos.lineNumber)) return;
    const recursive = !!e.shift || e.button === 1;
    const toggled = this.#act('mouse', CursorChangeReason.NotSet, () => this.#core.foldingMouse(
      down.line, down.iconClicked, !!e.alt, recursive));
    if (!toggled) return;
    this.#refreshHiddenRanges();
    this.#model.flushEvents();
    this.#render();
    this.#renderSelections();
    this.#revealRange(new Range(down.line, 1, down.line, 1),
      RevealType.CenterIfOutsideViewport, false);
  }

  /**
   * After the cursors move, a cursor in a hidden line unfolds its region
   * after 200ms (`revealCursor`).
   */
  #scheduleRevealCursor() {
    if (!this.#hiddenRanges.length) return;
    clearTimeout(this.#foldingRevealTimer);
    this.#foldingRevealTimer = setTimeout(async () => {
      if (this.#disposed || !this.#model) return;
      await this.#foldingReady();
      if (this.#disposed || !this.#model) return;
      const unfolded = this.#act('api', CursorChangeReason.NotSet,
        () => this.#core.foldingRevealCursor());
      if (!unfolded) return;
      this.#refreshHiddenRanges();
      this.#model.flushEvents();
      this.#render();
      this.#renderSelections();
      const selection = this.getSelection();
      if (selection) {
        this.#revealRange(
          new Range(selection.positionLineNumber, selection.positionColumn,
            selection.positionLineNumber, selection.positionColumn),
          RevealType.CenterIfOutsideViewport, true);
      }
    }, 200);
  }

  #findOptions() {
    return validatedFindOptions(this.#options.find);
  }

  /** Whether the find input (or replace input) has the focus. */
  #findInputFocused(which = 'find') {
    return this.#findFocus === which;
  }

  /** Runs a find action in the core and carries out its outcome. */
  #runFindAction(id, payload, source) {
    if (!this.#model && id !== 'closeFindWidget') {
      // Monaco's controller still tracks the widget without a model.
      if (!['actions.find', 'editor.action.startFindReplaceAction'].includes(id)) return undefined;
    }
    this.#core.setFindLayoutHeight(this.#root.clientHeight || 0);
    if ((id === 'editor.action.nextSelectionMatchFindAction'
      || id === 'editor.action.previousSelectionMatchFindAction')
      && !this.#rustView.hasFindWidget()) {
      this.#findStaleSearch = true;
    }
    let outcome;
    this.#findApplying = true;
    const source2 = 'api';
    const oldSelections = this.getSelections();
    const ran = this.#act(source2, CursorChangeReason.NotSet, () => {
      outcome = this.#core.findAction(id, {
        ...payload,
        textFocus: this.hasTextFocus(),
        findInputFocused: this.#findInputFocused('find'),
      });
      return outcome !== undefined;
    }, () => {
      if (!outcome?.replaceSelection) return null;
      const [sl, sc, el, ec] = outcome.replaceSelection;
      const selection = new Selection(sl, sc, el, ec);
      return new OutgoingEvent(() => {
        this.#emitters.position.fire({
          position: selection.getPosition(), secondaryPositions: [],
          reason: CursorChangeReason.NotSet, source: 'replace',
        });
        this.#emitters.selection.fire({
          selection, secondarySelections: [],
          modelVersionId: this.#model.getVersionId(),
          oldSelections, oldModelVersionId: this.#model.getVersionId(),
          source: 'replace', reason: CursorChangeReason.NotSet,
        });
      });
    });
    this.#findApplying = false;
    if (!ran || !outcome) return undefined;
    this.#findOutcome(outcome, source);
    return true;
  }

  /** A state change from the widget (`FindReplaceState.change`). */
  #findChange(change, { updateHistory = true } = {}) {
    if (!this.#model) return;
    let outcome;
    this.#findApplying = true;
    this.#act('api', CursorChangeReason.NotSet, () => {
      outcome = this.#core.findChange(change);
    });
    this.#findApplying = false;
    this.#findOutcome(outcome, 'find', updateHistory);
  }

  /** Focus, reveal, persistence, history and widget sync for an outcome. */
  #findOutcome(outcome, source, updateHistory = true) {
    if (!outcome) return;
    const state = outcome.state;
    this.#findState = state;
    // Persist the actual toggles (`saveQueryState`).
    findStorage['editor.matchCase'] = state.actualMatchCase;
    findStorage['editor.wholeWord'] = state.actualWholeWord;
    findStorage['editor.isRegex'] = state.actualIsRegex;
    findStorage['editor.preserveCase'] = state.actualPreserveCase;
    if (updateHistory
      && (this.#findHistoryValues?.search !== state.searchString
        || this.#findHistoryValues?.replace !== state.replaceString)) {
      this.#findHistoryValues = { search: state.searchString, replace: state.replaceString };
      this.#scheduleFindHistory(state);
    }
    this.#syncFindWidget(state);
    if (outcome.highlightOptions) this.#highlightFindOptions(state);
    if (outcome.reveal) {
      const [sl, sc, el, ec] = outcome.reveal;
      this.#revealRange(new Range(sl, sc, el, ec), RevealType.CenterIfOutsideViewport, true);
    }
    if (outcome.goToMatch) this.#goToMatch(state);
    else if (outcome.noMatchesWarning) ariaAlert('No results. Try searching for something else.');
    if (outcome.focus === 'find') this.#rustView.focusFindInput('find');
    else if (outcome.focus === 'replace') this.#rustView.focusFindInput('replace');
    else if (outcome.focus === 'editor') this.focus();
    this.#renderSelections();
    this.#decorationsDirty = true;
    this.#readDecorations();
    // The selection highlighter re-evaluates against the find state.
    if (this.#highlights) {
      this.#core.updateSelectionHighlights();
      this.#model?.flushEvents();
    }
    this.#announceFind(state);
  }

  #announceFind(state) {
    if (!state.isRevealed) return;
    const key = [state.searchString, state.matchesPosition, state.matchesCount,
      state.currentMatch?.join(',')].join('|');
    if (key === this.#findAnnounced) return;
    this.#findAnnounced = key;
    if (!state.searchString) return;
    if (state.matchesCount === 0) {
      ariaAlert('No results found');
      return;
    }
    let message = `${state.matchesPosition} of ${state.matchesCount}`;
    if (state.currentMatch && this.#model) {
      const line = this.#model.getLineContent(state.currentMatch[0]);
      message += `, ${line}`;
    }
    ariaAlert(message);
  }

  #scheduleFindHistory(state) {
    clearTimeout(this.#findHistoryTimer);
    this.#findHistoryTimer = setTimeout(() => {
      const options = this.#findOptions();
      if (options.history === 'workspace') this.#findHistory.add(state.searchString);
      if (options.replaceHistory === 'workspace') this.#replaceHistory.add(state.replaceString);
      this.#syncFindWidget();
    }, 500);
  }

  /** Syncs the Rust widget DOM from the core state. */
  #syncFindWidget(state = this.#core.findState(), force = false) {
    this.#findState = state;
    this.#findForceSync = force;
    if (this.#findSyncing) {
      queueMicrotask(() => this.#syncFindWidget());
      return;
    }
    this.#findSyncing = true;
    try {
      this.#syncFindWidgetNow(state);
    } finally {
      this.#findSyncing = false;
    }
  }

  #syncFindWidgetNow(state) {
    if (state.isRevealed) this.#findWidgetCreated = true;
    if (!state.isRevealed && !this.#rustView.hasFindWidget() && !this.#findForceSync) return;
    let validationError = '';
    if (state.isRegex && state.searchString) {
      try { new RegExp(state.searchString, 'gu'); } catch (e) { validationError = e.message; }
    }
    const rect = this.#root.getBoundingClientRect();
    const minimapWidth = this.getLayoutInfo().minimap.minimapWidth;
    // The history hint does not appear while the go-to-match
    // quick input is open over the find widget.
    if (!this.#goto.quickInput && this.#findHistory.length
      && state.searchString
      && this.#findLastValues.find !== state.searchString) {
      this.#findHint.find = true;
    }
    if (!this.#goto.quickInput && this.#replaceHistory.length
      && state.replaceString
      && this.#findLastValues.replace !== state.replaceString) {
      this.#findHint.replace = true;
    }
    this.#findLastValues = { find: state.searchString, replace: state.replaceString };
    const historyHint = (which) => (
      this.#findHint[which] && !(which === 'find' && this.#findStaleSearch !== null)
        ? ' (⇅ for history)' : '');
    if (this.#findStaleSearch === true) this.#findStaleSearch = state.searchString;
    else if (this.#findStaleSearch !== null && state.searchString !== this.#findStaleSearch) {
      this.#findStaleSearch = null;
    }
    this.#rustView.updateFindWidget(JSON.stringify({
      ...state,
      displaySearchString: this.#findStaleSearch !== null ? '' : state.searchString,
      readOnly: !!this.#options.readOnly,
      selectionNonEmpty: !!this.getSelections()?.some((s) => !s.isEmpty()),
      editorWidth: rect.width,
      minimapWidth,
      rightOffset: 28 + minimapWidth,
      validationError,
      findPlaceholder: `Find${historyHint('find')}`,
      replacePlaceholder: `Replace${historyHint('replace')}`,
      labels: findLabels(),
    }));
    this.#findSyncViewZone(state);
  }

  /** The find widget's extra space on top (`FindWidget._showViewZone`
   * / `_removeViewZone`): a view zone before the first line, as tall
   * as the widget, with the scroll adjusted so the text does not
   * move. Only while revealed and `find.addExtraSpaceOnTop`. */
  #findSyncViewZone(state) {
    const wanted = state.isRevealed && this.#findOptions().addExtraSpaceOnTop;
    const lines = (text) => Math.min(5, (text ?? '').split('\n').length);
    const height = 4 + (23 + 19 * (lines(state.searchString) - 1)) + 2
      + (state.isReplaceRevealed && !this.#options.readOnly
        ? 4 + (23 + 19 * (lines(state.replaceString) - 1)) + 2 : 0)
      + 4;
    if (!wanted) {
      if (this.#findViewZone) {
        const zone = this.#findViewZone;
        this.#findViewZone = null;
        this.changeViewZones((accessor) => accessor.removeZone(zone.id));
        this.setScrollTop(this.getScrollTop() - zone.height);
      }
      return;
    }
    if (this.#findViewZone) {
      if (this.#findViewZone.widgetHeight === height) return;
      const adjustment = height - this.#findViewZone.height;
      this.#findViewZone.widgetHeight = height;
      this.#findViewZone.height = height;
      this.#findViewZone.zone.heightInPx = height;
      this.changeViewZones((accessor) => accessor.layoutZone(this.#findViewZone.id));
      this.setScrollTop(this.getScrollTop() + adjustment);
      return;
    }
    const paddingTop = this.#options.padding?.top ?? 0;
    const zoneHeight = height - paddingTop;
    if (zoneHeight <= 0) return;
    const domNode = document.createElement('div');
    domNode.className = 'dock-find-viewzone';
    const zone = {
      afterLineNumber: 0,
      heightInPx: zoneHeight,
      suppressMouseDown: false,
      domNode,
    };
    let id = null;
    this.changeViewZones((accessor) => { id = accessor.addZone(zone); });
    this.#findViewZone = { id, zone, height: zoneHeight, widgetHeight: height };
    this.setScrollTop(this.getScrollTop() + zoneHeight);
  }

  #highlightFindOptions(state) {
    if (state.isRevealed) {
      this.#rustView.highlightFindOptions();
      return;
    }
    this.#syncFindWidget(state, true);
    this.#rustView.showFindOptionsWidget(true);
    clearTimeout(this.#findOptionsTimer);
    this.#findOptionsTimer = setTimeout(() => this.#rustView.showFindOptionsWidget(false), 2000);
  }

  /** The go-to-match quick input (`MoveToMatchFindAction` over
   * the quick-input service's input box). */
  #goToMatch(state) {
    const count = state.matchesCount;
    const placeholder = `Type a number to go to a specific match (between 1 and ${count})`;
    let highlightIds = [];
    const clearHighlights = () => {
      if (highlightIds.length) highlightIds = this.deltaDecorations(highlightIds, []);
    };
    const navigate = (value) => {
      const index = quickAccessFindMatchIndex(value, count);
      if (index === null) return false;
      this.#runFindAction(
        'editor.action.goToMatchFindAction', { goToIndex: index + 1 }, 'keyboard');
      const current = this.#findState?.currentMatch;
      if (current) {
        const range = new Range(current[0], current[1], current[2], current[3]);
        highlightIds = this.deltaDecorations(highlightIds, [
          { range, options: { description: 'find-match-quick-access-range-highlight', className: 'rangeHighlight', isWholeLine: true } },
          { range, options: { description: 'find-match-quick-access-range-highlight-overview', overviewRuler: { color: { id: 'editorOverviewRuler.rangeHighlightForeground' }, position: 7 } } },
        ]);
      }
      return true;
    };
    this.#quickInputBox({
      placeholder,
      onChangeValue: (input) => {
        if (navigate(input.value)) {
          input.message = "Press 'Enter' to confirm your input or 'Escape' to cancel";
        } else {
          input.message = `Please type a number between 1 and ${count}`;
          clearHighlights();
        }
      },
      onAccept: (input) => {
        if (navigate(input.value)) {
          input.accepted = true;
          this.#quickInputHide({ restore: false });
        } else {
          input.message = `Please type a number between 1 and ${count}`;
          this.#gotoSyncWidget();
        }
      },
      onHide: () => clearHighlights(),
    });
    const input = this.#goto.quickInput;
    if (input) {
      input.returnFocus = () => this.#rustView.focusFindInput('find', false);
    }
    this.#findHint.find = false;
    this.#syncFindWidget();
  }

  /** Events from the Rust find widget. Returns true when handled. */
  #onFindEvent(event) {
    switch (event.type) {
      case 'findInput': {
        const change = event.target === 'find'
          ? { searchString: event.value, moveCursor: true }
          : { replaceString: event.value };
        // `findOnType: false` defers the search until Enter.
        if (event.target === 'find' && !this.#findOptions().findOnType) {
          this.#findPendingSearch = event.value;
          return undefined;
        }
        this.#findChange(change);
        return undefined;
      }
      case 'findFocus':
        this.#findFocus = event.target;
        if ((event.target === 'find' ? this.#findHistory : this.#replaceHistory).length) {
          this.#findHint[event.target] = true;
        }
        this.#syncFindWidget();
        return undefined;
      case 'findBlur':
        if (this.#findFocus === event.target) this.#findFocus = null;
        this.#findHint[event.target] = false;
        this.#syncFindWidget();
        return undefined;
      case 'findWidgetFocus':
        this.#findWidgetFocused = true;
        return undefined;
      case 'findWidgetBlur':
        setTimeout(() => {
          this.#findWidgetFocused = !!this.#root.querySelector('.find-widget')?.contains(document.activeElement);
        }, 0);
        return undefined;
      case 'findToggle': {
        if (event.name === 'searchScope') {
          this.#runFindAction('toggleFindInSelection', {}, 'keyboard');
        } else if (event.name.startsWith('options:')) {
          this.#findChange({ [event.name.slice(8)]: event.checked });
        } else {
          this.#findChange({ [event.name]: event.checked, moveCursor: true });
        }
        if (!event.viaKeyboard && event.name !== 'searchScope'
          && this.#options.accessibilitySupport !== 'on') {
          // Clicking a toggle refocuses its input.
          const state = this.#findState;
          if (state?.isRevealed) {
            this.#rustView.focusFindInput(event.name === 'preserveCase' ? 'replace' : 'find', false);
          }
        }
        return undefined;
      }
      case 'findButton': {
        const ids = {
          previous: 'editor.action.previousMatchFindAction',
          next: 'editor.action.nextMatchFindAction',
          close: 'closeFindWidget',
          replace: 'editor.action.replaceOne',
          replaceAll: 'editor.action.replaceAll',
        };
        if (event.name === 'toggleReplace') {
          const state = this.#core.findState();
          this.#findChange({ isReplaceRevealed: !state.isReplaceRevealed });
        } else {
          this.#runFindAction(ids[event.name], {}, 'keyboard');
        }
        return undefined;
      }
      case 'findKey':
        return this.#onFindKey(event);
      case 'findSash': {
        const startX = event.x;
        const startWidth = event.width;
        const move = (e) => {
          const width = Math.max(300, startWidth + (startX - e.clientX));
          this.#rustView.setFindWidgetWidth(width);
          this.#syncFindWidget();
        };
        const up = () => {
          document.removeEventListener('mousemove', move, true);
          document.removeEventListener('mouseup', up, true);
        };
        document.addEventListener('mousemove', move, true);
        document.addEventListener('mouseup', up, true);
        return undefined;
      }
      case 'findSashReset':
        this.#rustView.setFindWidgetWidth(0);
        this.#syncFindWidget();
        return undefined;
      case 'findOptionsHover':
        clearTimeout(this.#findOptionsTimer);
        return undefined;
      case 'findOptionsLeave':
        clearTimeout(this.#findOptionsTimer);
        this.#findOptionsTimer = setTimeout(() => this.#rustView.showFindOptionsWidget(false), 2000);
        return undefined;
      default:
        return undefined;
    }
  }

  /** Keybindings inside the find widget (weight 105/200 contexts). */
  #onFindKey(e) {
    const state = this.#core.findState();
    const mod = e.ctrl || e.meta;
    const key = e.key.toLowerCase();
    const inFind = e.target === 'find';
    const inReplace = e.target === 'replace';
    const run = (id, payload = {}) => { this.#runFindAction(id, payload, 'keyboard'); return true; };
    if (e.key === 'Escape' && !mod && !e.alt) return run('closeFindWidget');
    if (e.alt && !mod) {
      const toggles = {
        c: 'toggleFindCaseSensitive', w: 'toggleFindWholeWord', r: 'toggleFindRegex',
        l: 'toggleFindInSelection', p: 'togglePreserveCase',
      };
      if (toggles[key]) return run(toggles[key]);
      if (e.key === 'Enter' && state.isRevealed) return run('editor.action.selectAllMatches');
      if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && (inFind || inReplace)) {
        return this.#findHistoryNav(e.target, e.key === 'ArrowUp');
      }
      if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight')
        && ['matchCase', 'wholeWord', 'isRegex', 'preserveCase'].includes(e.target)) {
        const order = e.target === 'preserveCase'
          ? ['preserveCase'] : ['matchCase', 'wholeWord', 'isRegex'];
        const index = order.indexOf(e.target) + (e.key === 'ArrowRight' ? 1 : -1);
        if (index < 0 || index >= order.length) {
          this.#rustView.focusFindInput(e.target === 'preserveCase' ? 'replace' : 'find');
        } else {
          this.#rustView.focusFindElement(order[index]);
        }
        return true;
      }
      return false;
    }
    if (mod && e.alt && e.key === 'Enter') return run('editor.action.replaceAll');
    if (mod && e.key === 'Enter' && (inFind || inReplace)) {
      const value = inFind ? state.searchString : state.replaceString;
      const next = value.slice(0, e.selStart ?? value.length) + '\n'
        + value.slice(e.selEnd ?? value.length);
      this.#findChange(inFind
        ? { searchString: next, moveCursor: true } : { replaceString: next });
      return true;
    }
    if (mod && !e.alt) {
      if (key === 'f') return run('actions.find');
      if (key === 'h' && !IS_MAC) return run('editor.action.startFindReplaceAction');
      if (IS_MAC && e.meta && e.alt && key === 'f') return run('editor.action.startFindReplaceAction');
      if (e.key === 'F3') return run(e.shift
        ? 'editor.action.previousSelectionMatchFindAction'
        : 'editor.action.nextSelectionMatchFindAction');
      if (e.shift && e.code === 'Digit1') return run('editor.action.replaceOne');
      if (key === 'd') return this.#runAction('editor.action.addSelectionToNextFindMatch', {}, 'keyboard'), true;
      return false;
    }
    if (e.key === 'F3') {
      return run(e.shift
        ? 'editor.action.previousMatchFindAction' : 'editor.action.nextMatchFindAction');
    }
    if (e.key === 'Enter' && (inFind || inReplace)) {
      if (inReplace) {
        return run(IS_MAC && e.meta ? 'editor.action.replaceAll' : 'editor.action.replaceOne');
      }
      if (this.#findPendingSearch !== undefined) {
        const value = this.#findPendingSearch;
        this.#findPendingSearch = undefined;
        this.#findChange({ searchString: value, moveCursor: true });
        return true;
      }
      return run(e.shift
        ? 'editor.action.previousMatchFindAction' : 'editor.action.nextMatchFindAction');
    }
    if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && (inFind || inReplace)) {
      const value = inFind ? state.searchString : state.replaceString;
      const multiline = value.includes('\n');
      if (!multiline) return this.#findHistoryNav(e.target, e.key === 'ArrowUp');
      return false;
    }
    if (e.key === 'Tab') {
      const replaceVisible = state.isReplaceRevealed && !this.#options.readOnly;
      const focusInput = (which) => { this.#rustView.focusFindInput(which, false); return true; };
      const focusEl = (which) => { this.#rustView.focusFindElement(which); return true; };
      if (inFind && !e.shift) return replaceVisible ? focusInput('replace') : focusEl('matchCase');
      if (inReplace && !e.shift) return focusEl('matchCase');
      if (inReplace && e.shift) return focusInput('find');
      if (e.target === 'matchCase' && e.shift && replaceVisible) return focusInput('replace');
      if (e.target === 'isRegex' && !e.shift && replaceVisible) return focusEl('preserveCase');
      if (e.target === 'preserveCase' && !e.shift) {
        if (state.searchString && state.matchesCount && state.canNavigateBack) return focusEl('previous');
        if (state.searchString && state.matchesCount && state.canNavigateForward) return focusEl('next');
        return focusEl('close');
      }
      if (e.target === 'close' && !e.shift && replaceVisible) {
        if (state.searchString) return focusEl('replace');
        this.focus();
        return true;
      }
      if (e.target === 'replace' && e.shift) return focusEl('close');
      return false;
    }
    return false;
  }

  #findHistoryNav(target, previous) {
    const state = this.#core.findState();
    const history = target === 'find' ? this.#findHistory : this.#replaceHistory;
    const value = target === 'find' ? state.searchString : state.replaceString;
    const next = history.show(value, previous);
    if (next === null) return true;
    this.#findChange(target === 'find'
      ? { searchString: next, moveCursor: true } : { replaceString: next });
    this.#rustView.focusFindInput(target, false);
    return true;
  }

  /** Editor keybindings for find (weight 100/105), before the defaults. */
  #findEditorKey(e) {
    const mod = e.ctrl || e.meta;
    const key = e.key.toLowerCase();
    const state = this.#findState;
    const run = (id) => { this.#runFindAction(id, {}, 'keyboard'); return true; };
    if (e.key === 'Escape' && state?.isRevealed && !mod && !e.alt) {
      return run('closeFindWidget');
    }
    if (mod && e.alt && e.key === 'Enter' && state?.isRevealed) {
      return run('editor.action.replaceAll');
    }
    if (mod && !e.alt) {
      if (key === 'f') return run('actions.find');
      if (key === 'h' && !IS_MAC) return run('editor.action.startFindReplaceAction');
      if (e.key === 'F3') {
        return run(e.shift
          ? 'editor.action.previousSelectionMatchFindAction'
          : 'editor.action.nextSelectionMatchFindAction');
      }
      if (e.shift && e.code === 'Digit1' && state?.isRevealed) {
        return run('editor.action.replaceOne');
      }
      if (IS_MAC && key === 'e') return run('actions.findWithSelection');
      if (IS_MAC && key === 'g') {
        return run(e.shift
          ? 'editor.action.previousMatchFindAction' : 'editor.action.nextMatchFindAction');
      }
      return false;
    }
    if (e.alt && !mod) {
      const toggles = {
        c: 'toggleFindCaseSensitive', w: 'toggleFindWholeWord', r: 'toggleFindRegex',
        l: 'toggleFindInSelection', p: 'togglePreserveCase',
      };
      if (IS_MAC) return false; // macOS uses Cmd+Alt
      if (toggles[key]) return run(toggles[key]);
      if (e.key === 'Enter' && state?.isRevealed) return run('editor.action.selectAllMatches');
      return false;
    }
    if (IS_MAC && e.meta && e.alt) {
      const toggles = {
        c: 'toggleFindCaseSensitive', w: 'toggleFindWholeWord', r: 'toggleFindRegex',
        l: 'toggleFindInSelection', p: 'togglePreserveCase', f: 'editor.action.startFindReplaceAction',
      };
      if (toggles[key]) return run(toggles[key]);
      return false;
    }
    if (e.key === 'F3') {
      return run(e.shift
        ? 'editor.action.previousMatchFindAction' : 'editor.action.nextMatchFindAction');
    }
    return false;
  }

  dispose() {
    if (this.#disposed) return;
    this.#stopMouseOp();
    editors.delete(this);
    for (const subscription of this.#codeActions?.subscriptions ?? []) subscription.dispose();
    this.#themeListener?.dispose();
    this.#themeRegistration?.dispose();
    this.#cleanUpModel(this.#detachModel());
    if (this.#inlayHints) {
      this.#inlayHints.ruleFactory.dispose();
      this.#parameterHintsCancel();
      clearTimeout(this.#parameterHints.showTimer);
    }
    this.#disposed = true;
    this.#disposeEmitter.fire();
    for (const cleanup of this.#listenerCleanup) cleanup();
    this.#resizeObserver?.disconnect();
    clearTimeout(this.#highlightTimer);
    clearTimeout(this.#findHistoryTimer);
    clearTimeout(this.#findOptionsTimer);
    clearTimeout(this.#findContentTimer);
    clearTimeout(this.#foldingTimer);
    clearTimeout(this.#foldingRevealTimer);
    if (this.#contrib2) {
      clearTimeout(this.#contrib2.sectionTimer);
      cancelAnimationFrame(this.#contrib2.middleFrame);
    }
    cancelAnimationFrame(this.#frame);
    this.#disposeEmitter.dispose();
    for (const emitter of Object.values(this.#emitters)) emitter.dispose();
    this.#rustView?.dispose();
  }

  // -- Suggest --------------------------------------------------------------
  //
  // `suggestModel.js` + `suggestController.js` + the widget state, over
  // the core's filtering/scoring and the Rust widget DOM.

  #registerSuggest() {
    this.#suggest = {
      state: 'idle', // idle | manual | auto
      auto: false,
      triggerOptions: null,
      requestToken: null,
      items: [], // all collected, initially sorted (SuggestItem)
      filtered: [], // the completion model's items
      disposables: [],
      incompleteProviders: new Set(),
      providerItems: new Map(), // provider entry -> its items (for reuse)
      lineContext: null, // {leadingLineContent, leadingWord, characterCountDelta}
      triggerContext: null, // {lineNumber, column, leadingWord}
      widgetState: 'hidden', // hidden | loading | empty | open | frozen | details
      focusedIndex: -1,
      scrollTop: 0,
      size: suggestStorage['suggestWidget.size'] ? { ...suggestStorage['suggestWidget.size'] } : null,
      detailsSize: null,
      detailsVisible: false,
      explainMode: false,
      visibleClass: false,
      visibleTimer: 0,
      loadingTimer: 0,
      quickTimer: 0,
      commitCharacters: new Set(),
      alternatives: null,
      lineSuffix: null, // {id, column} decoration tracking text right of the cursor
      lastAutoTrigger: false,
      shy: false,
    };
    this.#snippet = null;
    this.#contributions.set('editor.contrib.suggestController', {
      getId: () => 'editor.contrib.suggestController',
      triggerSuggest: (options) => this.#suggestTrigger({ auto: false, ...options }),
      acceptSelectedSuggestion: () => this.#suggestAccept(false, 0),
      cancelSuggestWidget: () => { this.#suggestCancel(false); this.#suggestClear(); },
      focusSuggestion: () => this.#suggestFocus(),
      selectNextSuggestion: () => this.#suggestSelect(1),
      selectPrevSuggestion: () => this.#suggestSelect(-1),
      selectNextPageSuggestion: () => this.#suggestSelectPage(1),
      selectPrevPageSuggestion: () => this.#suggestSelectPage(-1),
      toggleSuggestionDetails: () => this.#suggestToggleDetails(),
      toggleSuggestionFocus: () => this.#suggestToggleFocus(),
      resetWidgetSize: () => this.#suggestResetSize(),
      onWillInsertSuggestItem: this.#suggestWillInsert.event,
    });
    this.#contributions.set('snippetController2', {
      getId: () => 'snippetController2',
      insert: (template, options) => this.#snippetInsert(template, options),
      cancel: () => this.#snippetCancel(),
      next: () => this.#snippetMove(1),
      prev: () => this.#snippetMove(-1),
      finish: () => { while (this.#snippet && this.#snippetMove(1)) { /* until the end */ } },
      isInSnippet: () => !!this.#snippet,
    });
    for (const [id, label, keybindings] of [
      ['editor.action.triggerSuggest', 'Trigger Suggest', IS_MAC
        ? [KeyMod.WinCtrl | KeyCode.Space, KeyMod.Alt | KeyCode.Escape, KeyMod.CtrlCmd | KeyCode.KeyI]
        : [KeyMod.CtrlCmd | KeyCode.Space, KeyMod.CtrlCmd | KeyCode.KeyI]],
      ['editor.action.resetSuggestSize', 'Reset Suggest Widget Size', []],
    ]) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        precondition: id === 'editor.action.triggerSuggest' ? 'editorHasCompletionItemProvider' : undefined,
        // The word-based provider is always registered; Monaco's
        // precondition also requires a writable editor.
        isSupported: id === 'editor.action.triggerSuggest'
          ? () => !!this.#model && !this.#options.readOnly
          : () => !!this.#model,
        run: () => this.#runSuggestCommand(id),
      });
    }
    this.#emitters.selection.event((e) => this.#suggestCursorChanged(e));
    this.#emitters.content.event((e) => this.#suggestContentChanged(e));
    this.#emitters.blur.event(() => {
      // Focus moving into the details pane is not leaving the editor widget.
      setTimeout(() => {
        if (!this.#disposed && !this.#root.contains(document.activeElement)) {
          this.#suggestCancel(false);
          this.#suggestClear();
        }
      }, 0);
    });
  }

  suggestProvidersChanged(entry) {
    if (this.#disposed) return;
    // `_updateActiveSuggestSession`: a provider coming or going while a
    // session is active retriggers it, or cancels it when none is left.
    if (this.#suggest?.state !== 'idle' && this.#model
      && selectorMatches(entry.selector, this.#model)) {
      if (this.#suggestHasProvider()) {
        const { auto } = this.#suggest;
        this.#suggestTrigger({ auto, retrigger: true });
      } else {
        this.#suggestCancel(false);
        this.#suggestClear();
      }
    }
  }

  #suggestOptions() {
    return validatedSuggestOptions(this.#options.suggest);
  }

  #suggestScalar(name, fallback) {
    const value = this.#options[name];
    return value === undefined ? fallback : value;
  }

  #suggestProvidersFor(model) {
    return completionProviders.orderedEntryGroups(model);
  }

  #wordBasedEnabled() {
    return validatedWordBasedSuggestions(this.#options.wordBasedSuggestions) !== 'off';
  }

  #suggestHasProvider() {
    // The word-based provider is always registered (`*` selector).
    return !!this.#model;
  }

  #suggestVisible() {
    return ['open', 'frozen', 'details'].includes(this.#suggest.widgetState)
      || (this.#suggest.widgetState === 'empty' && this.#suggest.items.length >= 0
        && this.#suggest.state === 'manual' && !this.#suggest.shy);
  }

  #suggestFocusedItem() {
    const s = this.#suggest;
    return s.focusedIndex >= 0 ? s.filtered[s.focusedIndex] : undefined;
  }

  /** The line context at the cursor (`LineContext`). */
  #suggestLineContext() {
    const position = this.getPosition();
    const model = this.#model;
    const leadingLineContent = model.getLineContent(position.lineNumber).substring(0, position.column - 1);
    const leadingWord = model.getWordUntilPosition(position);
    return { position, leadingLineContent, leadingWord };
  }

  #suggestShouldAutoTrigger(lineContext = this.#suggestLineContext()) {
    const word = this.#model.getWordAtPosition(lineContext.position);
    if (!word) return false;
    const { column } = lineContext.position;
    if (!(column === word.endColumn || column === word.startColumn + 1)) return false;
    return Number.isNaN(Number(word.word));
  }

  // -- Triggering (`suggestModel.js`) --

  #suggestTrigger(options = {}) {
    const s = this.#suggest;
    if (!this.#model || this.#options.readOnly) return Promise.resolve(false);
    const retrigger = !!options.retrigger;
    this.#suggestCancel(retrigger);
    this.#overtyping.locked = true;
    const auto = !!options.auto;
    s.state = auto ? 'auto' : 'manual';
    s.auto = auto;
    s.shy = !!options.shy;
    s.triggerOptions = options;
    const position = this.getPosition();
    const lineContext = this.#suggestLineContext();
    s.triggerContext = {
      lineNumber: position.lineNumber,
      column: position.column,
      leadingWord: lineContext.leadingWord,
    };
    // Loading state after a delay (manual only shows it).
    clearTimeout(s.loadingTimer);
    if (!auto) {
      s.loadingTimer = setTimeout(() => {
        if (s.state !== 'idle' && s.widgetState === 'hidden') {
          s.widgetState = 'loading';
          this.#syncSuggestWidget();
        }
      }, options.shy ? 250 : 50);
    }
    const tokenSource = new CancellationTokenSource();
    s.requestToken = tokenSource;
    const context = { triggerKind: options.triggerKind ?? 0 };
    if (options.triggerCharacter !== undefined) context.triggerCharacter = options.triggerCharacter;
    const collectOptions = {
      kindFilter: this.#suggestKindFilter(),
      showDeprecated: this.#suggestOptions().showDeprecated,
      providerFilter: options.providerFilter ?? null,
      providerItemsToReuse: options.providerItemsToReuse ?? null,
      snippetSuggestions: this.#suggestScalar('snippetSuggestions', 'inline'),
    };
    const promise = this.#collectCompletionItems(position, context, tokenSource.token, collectOptions)
      .then((result) => {
        if (tokenSource.token.isCancellationRequested || s.requestToken !== tokenSource) {
          result.disposables.forEach((d) => d.dispose?.());
          return false;
        }
        clearTimeout(s.loadingTimer);
        const current = this.#suggestLineContext();
        s.items = result.items;
        s.disposables = result.disposables;
        s.incompleteProviders = result.incompleteProviders;
        s.providerItems = result.providerItems;
        s.lineContext = {
          leadingLineContent: current.leadingLineContent,
          leadingWord: current.leadingWord,
          characterCountDelta: current.position.column - position.column,
        };
        this.#suggestRefilter(auto ? 'auto' : 'manual', options);
        return s.filtered.length > 0;
      }, () => false);
    s.pendingPromise = promise;
    // The line suffix marker: text right of the cursor, for overwriteAfter.
    this.#suggestSetLineSuffix(position);
    return promise;
  }

  #suggestKindFilter() {
    const hidden = suggestKindFilter(this.#suggestOptions());
    if (this.#suggestScalar('snippetSuggestions', 'inline') === 'none') hidden.add(28);
    return hidden;
  }

  #suggestSetLineSuffix(position) {
    const s = this.#suggest;
    if (s.lineSuffix?.id) this.removeDecorations([s.lineSuffix.id]);
    const model = this.#model;
    const maxColumn = model.getLineMaxColumn(position.lineNumber);
    const ids = this.deltaDecorations([], [{
      range: new Range(position.lineNumber, position.column, position.lineNumber, maxColumn),
      options: { stickiness: 1 }, // NeverGrowsWhenTypingAtEdges
    }]);
    s.lineSuffix = { id: ids[0], lineNumber: position.lineNumber, column: position.column };
  }

  #suggestLineSuffixDelta() {
    const s = this.#suggest;
    if (!s.lineSuffix?.id || !this.#model) return 0;
    const range = this.#model.getDecorationRange(s.lineSuffix.id);
    if (!range) return 0;
    return range.endColumn - range.startColumn
      - (this.#model.getLineMaxColumn(s.lineSuffix.lineNumber) - s.lineSuffix.column);
  }

  /** Provider collection (`provideSuggestionItems` of `suggest.js`). */
  async #collectCompletionItems(position, context, token, options) {
    const model = this.#model;
    const word = model.getWordAtPosition(position);
    const defaultRange = word
      ? {
        insert: new Range(position.lineNumber, word.startColumn, position.lineNumber, position.column),
        replace: new Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn),
      }
      : {
        insert: new Range(position.lineNumber, position.column, position.lineNumber, position.column),
        replace: new Range(position.lineNumber, position.column, position.lineNumber, position.column),
      };
    const groups = this.#suggestProvidersFor(model)
      .map((group) => group.filter(
        (entry) => !options.providerFilter || options.providerFilter.has(entry)))
      .filter((group) => group.length);
    const items = [];
    const disposables = [];
    const incompleteProviders = new Set();
    const providerItems = new Map();
    const ask = async (entry, provider) => {
      if (options.providerItemsToReuse?.has(entry)) {
        const reused = options.providerItemsToReuse.get(entry);
        providerItems.set(entry, reused.items);
        if (reused.incomplete) incompleteProviders.add(entry);
        items.push(...reused.items);
        return reused.items.length > 0;
      }
      let list;
      try {
        list = await provider.provideCompletionItems(model, position, context, token);
      } catch {
        return false;
      }
      if (!list || token.isCancellationRequested) return false;
      if (list.dispose) disposables.push(list);
      if (list.incomplete) incompleteProviders.add(entry);
      const mine = [];
      for (const suggestion of list.suggestions ?? []) {
        if (options.kindFilter.has(suggestion.kind)) continue;
        if (!options.showDeprecated && suggestion.tags?.includes(1)) continue;
        suggestion.range ??= defaultRange;
        suggestion.sortText ??= typeof suggestion.label === 'string'
          ? suggestion.label : suggestion.label?.label;
        mine.push(new SuggestItem(suggestion, provider, position));
      }
      providerItems.set(entry, mine);
      items.push(...mine);
      return mine.length > 0;
    };
    // Providers are asked in groups of equal selector score, and the
    // asking stops after the first group that adds items. The
    // word-based provider is in the score-5 group with the other `*`
    // providers.
    for (const group of groups) {
      const added = await Promise.all(group.map((entry) => ask(
        entry, entry.provider.wordBased ? this.#wordBasedProvider() : entry.provider)));
      if (added.some(Boolean) || token.isCancellationRequested) break;
    }
    // The locality bonus (`WordDistance.create`): only when the
    // option is on and the model can sync to the worker.
    if (this.#suggestOptions().localityBonus && !model.isTooLargeForSyncing()) {
      const distances = miscWordDistances(this.#miscInput({
        skipRanges: this.#tokenSkipRanges(),
        lineNumber: position.lineNumber,
        column: position.column,
        wordUntil: model.getWordUntilPosition(position).word,
        items: items.map((item) => ({
          label: item.textLabel, kind: item.completion.kind ?? 0,
        })),
      }));
      items.forEach((item, i) => { item.distance = distances[i] ?? 0; });
    }
    const order = suggestInitialSort(items.map((item) => item.coreInfo()),
      snippetSortOrder(options.snippetSuggestions));
    return {
      items: Array.from(order, (i) => items[i]),
      disposables,
      incompleteProviders,
      providerItems,
    };
  }

  /** The word-based suggestions provider (`$textualSuggest` in
   * the pinned editor worker, web/editor-worker.js), with
   * Monaco's model selection: the current document only, matching
   * documents, or all documents, skipping models too large for
   * syncing. `offWithInlineSuggestions` never suppresses it
   * standalone: Monaco's completions-enablement setting name
   * comes from the product's chat agent, which standalone has
   * none of. */
  #wordBasedProvider() {
    return {
      provideCompletionItems: async (model, position) => {
        const mode = validatedWordBasedSuggestions(this.#options.wordBasedSuggestions);
        if (mode === 'off') return undefined;
        const models = [];
        if (mode === 'currentDocument') {
          if (canSyncModel(model.uri)) models.push(model.uri);
        } else {
          for (const candidate of modelService.getModels()) {
            if (!canSyncModel(candidate.uri)) continue;
            if (candidate === model) {
              models.unshift(candidate.uri);
            } else if (mode === 'allDocuments'
              || candidate.getLanguageId() === model.getLanguageId()) {
              models.push(candidate.uri);
            }
          }
        }
        if (models.length === 0) return undefined;
        const word = model.getWordAtPosition(position);
        const replace = word
          ? new Range(position.lineNumber, word.startColumn,
            position.lineNumber, word.endColumn)
          : new Range(position.lineNumber, position.column,
            position.lineNumber, position.column);
        const insert = replace.setEndPosition(position.lineNumber, position.column);
        const data = await textualSuggest(
          models, word?.word, wordDefinition(model.getLanguageId()));
        if (!data) return undefined;
        return {
          duration: data.duration,
          suggestions: data.words.map((text) => ({
            kind: 18,
            label: text,
            insertText: text,
            range: { insert, replace },
          })),
        };
      },
    };
  }

  /** Filtering the collected items against the line context. */
  #suggestRefilter(reason, triggerOptions = {}) {
    const s = this.#suggest;
    const options = this.#suggestOptions();
    const position = this.getPosition();
    const { leadingLineContent, characterCountDelta } = s.lineContext;
    const source = triggerOptions.refilterSource ?? s.items;
    const distanceActive = !!s.triggerContext
      && position.lineNumber === s.triggerContext.lineNumber
      && position.column === s.triggerContext.column;
    const filtered = suggestFilter(
      source.map((item) => item.coreInfo(distanceActive)),
      leadingLineContent,
      characterCountDelta,
      position.column,
      options.filterGraceful,
      options.matchOnWordStartOnly,
      this.#suggestScalar('snippetSuggestions', 'inline'),
    );
    s.filtered = filtered.map((entry) => {
      const item = source[entry.index];
      item.score = entry.score;
      item.word = entry.word;
      item.matches = entry.matches;
      return item;
    });
    if (s.filtered.length === 0) {
      if (s.auto) {
        this.#suggestCancel(false);
        this.#suggestClear();
      } else if (s.shy) {
        s.widgetState = 'hidden';
        this.#syncSuggestWidget();
      } else {
        s.widgetState = 'empty';
        this.#syncSuggestWidget();
        this.#suggestShowVisibleClass();
      }
      return;
    }
    // Selection: memory, then the selection mode's focus rule.
    const context = {
      language: this.#model.getLanguageId(),
      wordUntilPosition: s.lineContext.leadingWord?.word ?? '',
    };
    const index = suggestMemory.select(s.filtered, context,
      this.#suggestScalar('suggestSelection', 'first'));
    let noFocus = false;
    if (s.auto) {
      const mode = options.selectionMode;
      if (mode === 'never') noFocus = true;
      else if (mode === 'whenTriggerCharacter') {
        noFocus = s.triggerOptions?.triggerKind !== 1;
      } else if (mode === 'whenQuickSuggestion') {
        noFocus = !(reason === 'refilter' || s.triggerOptions?.quick);
      }
    }
    s.detailsVisible = !!suggestStorage.expandSuggestionDocs;
    s.ariaDetailsVisible = s.detailsVisible;
    s.widgetState = 'open';
    if (noFocus) {
      s.focusedIndex = -1;
      s.commitCharacters = new Set();
      this.#syncSuggestWidget();
    } else {
      this.#suggestFocusIndex(index, true);
    }
    this.#suggestShowVisibleClass();
  }

  #suggestShowVisibleClass() {
    const s = this.#suggest;
    clearTimeout(s.visibleTimer);
    if (!s.visibleClass) {
      s.visibleTimer = setTimeout(() => {
        s.visibleClass = true;
        this.#syncSuggestWidget();
      }, 100);
    }
  }

  #suggestCancel(retrigger) {
    const s = this.#suggest;
    if (!s) return;
    if (!retrigger) this.#overtyping.locked = false;
    clearTimeout(s.quickTimer);
    clearTimeout(s.loadingTimer);
    s.requestToken?.cancel();
    s.requestToken = null;
    s.state = 'idle';
    s.commitCharacters = new Set();
    if (!retrigger) {
      s.widgetState = 'hidden';
      s.visibleClass = false;
      clearTimeout(s.visibleTimer);
      this.#syncSuggestWidget();
    }
  }

  #suggestClear() {
    const s = this.#suggest;
    for (const disposable of s.disposables) disposable.dispose?.();
    s.disposables = [];
    s.items = [];
    s.filtered = [];
    s.providerItems = new Map();
    s.incompleteProviders = new Set();
    s.focusedIndex = -1;
    if (s.lineSuffix?.id) this.removeDecorations([s.lineSuffix.id]);
    s.lineSuffix = null;
  }

  // -- Cursor and content changes (`_onCursorChange`, `_onNewContext`) --

  #suggestCursorChanged(e) {
    const s = this.#suggest;
    if (!s || this.#disposed || !this.#model) return;
    // Alternatives reset when the cursor moves away.
    if (s.alternatives && !s.alternatives.ignorePositionChange) {
      s.alternatives = null;
    }
    this.#snippetCursorChanged(e);
    const selection = e.selection;
    if (!selection.isEmpty()
      || ![0, 3].includes(e.reason) // NotSet, Explicit
      || !['keyboard', 'deleteLeft'].includes(e.source)) {
      if (s.state !== 'idle') {
        this.#suggestCancel(false);
        this.#suggestClear();
      }
      return;
    }
    if (s.state === 'idle') {
      const old = e.oldSelections?.[0];
      const movedRight = !old || old.containsPosition(selection.getPosition())
        || old.getEndPosition().isBeforeOrEqual(selection.getPosition());
      if (movedRight) this.#suggestScheduleQuick();
      return;
    }
    this.#suggestNewContext();
  }

  #suggestContentChanged(e) {
    const s = this.#suggest;
    if (!s || this.#disposed || !this.#model) return;
    this.#snippetContentChanged(e);
    if (s.state !== 'idle' && this.#composedLength === null) {
      const key = `${this.#model.getVersionId()}:${this.getPosition().column}`;
      queueMicrotask(() => {
        if (s.state !== 'idle' && s.lastContextKey !== key) this.#suggestNewContext();
      });
    }
  }

  #suggestNewContext() {
    const s = this.#suggest;
    if (!this.#model || s.state === 'idle' || !s.triggerContext) return;
    s.lastContextKey = `${this.#model.getVersionId()}:${this.getPosition().column}`;
    const position = this.getPosition();
    if (position.lineNumber !== s.triggerContext.lineNumber) {
      this.#suggestCancel(false);
      this.#suggestClear();
      return;
    }
    const current = this.#suggestLineContext();
    const old = s.lineContext;
    if (old) {
      const oldLeading = old.leadingLineContent.substring(0, old.leadingWord?.startColumn - 1 || 0);
      const newLeading = current.leadingLineContent.substring(0, current.leadingWord?.startColumn - 1 || 0);
      if (oldLeading !== newLeading) {
        this.#suggestCancel(false);
        this.#suggestClear();
        return;
      }
    }
    if (position.column < s.triggerContext.column) {
      if (this.#suggestShouldAutoTrigger(current)) {
        this.#suggestTrigger({ auto: s.auto, retrigger: true });
      } else {
        this.#suggestCancel(false);
        this.#suggestClear();
      }
      return;
    }
    const newWord = current.leadingWord.startColumn > (s.triggerContext.leadingWord?.startColumn ?? 1);
    if (newWord && this.#suggestShouldAutoTrigger(current)) {
      // A new word: retrigger, reusing every provider's items.
      this.#suggestTrigger({
        auto: s.auto,
        retrigger: true,
        providerItemsToReuse: this.#suggestReuseMap(),
      });
      return;
    }
    if (s.incompleteProviders.size > 0 && this.#suggestShouldAutoTrigger(current)) {
      const reuse = new Map();
      for (const [entry, items] of s.providerItems) {
        if (!s.incompleteProviders.has(entry)) reuse.set(entry, { items, incomplete: false });
      }
      this.#suggestTrigger({
        auto: s.auto,
        retrigger: true,
        triggerKind: 2,
        providerItemsToReuse: reuse,
      });
      return;
    }
    // Refilter against the new line context.
    const previousFiltered = s.filtered;
    s.lineContext = {
      leadingLineContent: current.leadingLineContent,
      leadingWord: current.leadingWord,
      characterCountDelta: position.column - s.triggerContext.column,
    };
    const source = previousFiltered.length ? previousFiltered : s.items;
    const before = s.filtered;
    this.#suggestRefilter('refilter', { refilterSource: source });
    if (s.filtered.length === 0 && s.state !== 'idle') {
      if (newWord) {
        this.#suggestTrigger({ auto: s.auto, retrigger: true });
      } else if (!s.auto) {
        // Freeze: keep showing the previous items.
        if (before.length === 0 || !this.#model.getWordAtPosition(position)) {
          this.#suggestCancel(false);
          this.#suggestClear();
        } else {
          s.filtered = before;
          s.widgetState = 'frozen';
          if (s.focusedIndex < 0 || s.focusedIndex >= before.length) {
            s.focusedIndex = Math.max(0, before.length - 1);
          }
          this.#syncSuggestWidget();
        }
      }
    }
  }

  #suggestReuseMap() {
    const reuse = new Map();
    for (const [entry, items] of this.#suggest.providerItems) {
      reuse.set(entry, { items, incomplete: this.#suggest.incompleteProviders.has(entry) });
    }
    return reuse;
  }

  // -- Quick suggest and trigger characters --

  #suggestScheduleQuick() {
    const s = this.#suggest;
    clearTimeout(s.quickTimer);
    const delay = this.#suggestScalar('quickSuggestionsDelay', 10);
    s.quickTimer = setTimeout(() => this.#suggestQuick(), delay);
  }

  #suggestQuick() {
    const s = this.#suggest;
    if (!this.#model || this.#options.readOnly || s.state !== 'idle') return;
    if (this.#composedLength !== null) return;
    const quick = validatedQuickSuggestions(this.#options.quickSuggestions);
    if (quick.other === 'off' && quick.comments === 'off' && quick.strings === 'off') return;
    if (this.#suggestOptions().snippetsPreventQuickSuggestions && this.#snippet) return;
    const lineContext = this.#suggestLineContext();
    if (!this.#suggestShouldAutoTrigger(lineContext)) return;
    if (!this.hasTextFocus()) return;
    const position = lineContext.position;
    const tokenType = this.#suggestTokenType(position);
    const value = tokenType === 1 ? quick.comments : tokenType === 2 ? quick.strings : quick.other;
    if (value === 'off' || value === 'inline') return;
    if (!this.#suggestHasProvider()) return;
    if (value === 'offWhenInlineCompletions' && this.#inlineOptions().enabled
      && this.#inlineProvidersFor(this.#model).length > 0) {
      // Wait for inline completions: the suggest widget only opens
      // when no ghost text shows (and is suppressed outright when
      // `inlineSuggest.suppressSuggestions` or the list says so).
      if (this.#inline.ghost) { this.#inline.quickWaiting = true; return; }
      void this.#inlineTrigger({}).then(() => {
        if (this.#inline.ghost) this.#inline.quickWaiting = true;
        if (this.#disposed || !this.#model || s.state !== 'idle') return;
        if (this.#inline.ghost) return;
        if (this.#inlineOptions().suppressSuggestions
          || this.#inline.suppressSuggestions) return;
        if (!this.hasTextFocus()) return;
        this.#suggestTrigger({ auto: true, quick: true });
      });
      return;
    }
    if (this.#inline.ghost && (this.#inlineOptions().suppressSuggestions
      || this.#inline.suppressSuggestions)) return;
    this.#suggestTrigger({ auto: true, quick: true });
  }

  /** The standard token type at the cursor (0 other, 1 comment, 2 string).
   * Monaco's suggest model calls `tokenizeIfCheap` then reads the
   * line's current tokens; forcing tokenization to the cursor line
   * would tokenize the whole document above it on a large file. */
  #suggestTokenType(position, cheap = true) {
    if (cheap) this.#model.core.tokenizeIfCheap(position.lineNumber);
    const tokens = this.#model.core.currentEncodedLineTokens(position.lineNumber);
    const offset = Math.max(position.column - 2, 0);
    for (let i = 0; i < tokens.length; i += 2) {
      if (tokens[i] > offset) return (tokens[i + 1] >> 8) & 3;
    }
    return 0;
  }

  /** `onDidType`: trigger characters, after typing. */
  #suggestTyped(text) {
    const s = this.#suggest;
    if (!this.#model || this.#options.readOnly || !text) return;
    if (this.#suggestScalar('suggestOnTriggerCharacters', true) === false) return;
    const lineContext = this.#suggestLineContext();
    if (this.#suggestShouldAutoTrigger(lineContext)) return;
    const last = text.codePointAt(text.length - (text.codePointAt(text.length - 1) > 0xffff ? 2 : 1));
    const char = String.fromCodePoint(last);
    const entries = this.#suggestProvidersFor(this.#model).flat()
      .filter((entry) => entry.provider.triggerCharacters?.includes(char));
    if (entries.length === 0) return;
    const reuse = new Map();
    for (const [entry, items] of s.providerItems) {
      if (!entries.includes(entry)) reuse.set(entry, { items, incomplete: s.incompleteProviders.has(entry) });
    }
    this.#suggestTrigger({
      auto: true,
      retrigger: s.state !== 'idle',
      triggerKind: 1,
      triggerCharacter: char,
      providerFilter: new Set(entries),
      providerItemsToReuse: s.state !== 'idle' ? reuse : null,
    });
  }

  /** Commit characters (`suggestCommitCharacters.js`), on will-type. */
  /** `OvertypingCapturer`: remember overtyped selections for
   * `$TM_SELECTED_TEXT`, locked while suggest is triggered. */
  #captureOvertyping() {
    const capturer = this.#overtyping;
    if (capturer.locked || !this.#model) return;
    const selections = this.getSelections() ?? [];
    if (!selections.some((selection) => !selection.isEmpty())) {
      capturer.last = [];
      return;
    }
    const captured = [];
    for (let i = 0; i < selections.length; i++) {
      const selection = selections[i];
      if (this.#model.getValueLengthInRange(selection) > 51200) return;
      captured[i] = {
        value: this.#model.getValueInRange(selection),
        multiline: selection.startLineNumber !== selection.endLineNumber,
      };
    }
    capturer.last = captured;
  }

  #suggestWillType(text) {
    const s = this.#suggest;
    if (!text || s.state === 'idle' || s.widgetState === 'frozen') return;
    if (this.#suggestScalar('acceptSuggestionOnCommitCharacter', true) === false) return;
    const char = text[text.length - 1];
    if (s.commitCharacters.has(char.charCodeAt(0))) {
      this.#suggestAccept(false, 4); // NoAfterUndoStop
    }
  }

  // -- Focus and navigation --

  #suggestFocusIndex(index, reveal) {
    const s = this.#suggest;
    if (s.filtered.length === 0) return;
    s.focusedIndex = Math.max(0, Math.min(index, s.filtered.length - 1));
    const item = s.filtered[s.focusedIndex];
    s.commitCharacters = new Set(
      (item.commitCharacters ?? []).map((c) => c.charCodeAt(0)));
    if (reveal) this.#suggestReveal(s.focusedIndex);
    s.detailsVisible = !!suggestStorage.expandSuggestionDocs;
    this.#syncSuggestWidget();
    this.#suggestResolveFocused(item);
    this.#inlineSuggestChanged();
  }

  #suggestReveal(index) {
    const s = this.#suggest;
    const itemHeight = this.#suggestItemHeight();
    const listHeight = this.#suggestListHeight();
    const top = index * itemHeight;
    const padding = index === 0 ? 0 : itemHeight * 0.33;
    if (top - padding < s.scrollTop) s.scrollTop = Math.max(0, top - padding);
    else if (top + itemHeight + padding > s.scrollTop + listHeight) {
      s.scrollTop = top + itemHeight + padding - listHeight;
    }
    const max = Math.max(0, s.filtered.length * itemHeight - listHeight);
    s.scrollTop = Math.max(0, Math.min(s.scrollTop, max));
  }

  #suggestResolveFocused(item) {
    const s = this.#suggest;
    if (item.resolved || !item.provider?.resolveCompletionItem) return;
    const tokenSource = new CancellationTokenSource();
    const timer = setTimeout(() => {
      if (this.#suggestFocusedItem() === item && s.detailsVisible) {
        s.detailsLoading = true;
        this.#syncSuggestWidget();
      }
    }, 250);
    item.resolve(tokenSource.token).then(() => {
      clearTimeout(timer);
      s.detailsLoading = false;
      if (this.#suggestFocusedItem() === item) this.#syncSuggestWidget();
    });
  }

  #suggestSelect(delta) {
    const s = this.#suggest;
    if (s.filtered.length === 0) return;
    if (s.widgetState === 'details' && s.detailsFocused) {
      s.detailsFocused = false;
      s.widgetState = 'open';
    }
    const count = s.filtered.length;
    const next = s.focusedIndex < 0
      ? (delta > 0 ? 0 : count - 1)
      : (s.focusedIndex + delta + count) % count;
    this.#suggestFocusIndex(next, true);
  }

  #suggestSelectPage(delta) {
    const s = this.#suggest;
    if (s.filtered.length === 0) return;
    if (s.detailsFocused) {
      this.#rustView?.scrollSuggestDetails(delta * 80);
      return;
    }
    const itemHeight = this.#suggestItemHeight();
    const listHeight = this.#suggestListHeight();
    const count = s.filtered.length;
    const maxScroll = Math.max(0, count * itemHeight - listHeight);
    if (delta > 0) {
      let lastPageIndex = Math.floor((s.scrollTop + listHeight) / itemHeight);
      lastPageIndex = Math.min(count - 1, lastPageIndex === 0 ? 0 : lastPageIndex - 1);
      if (s.focusedIndex !== lastPageIndex && lastPageIndex > s.focusedIndex) {
        this.#suggestFocusIndex(lastPageIndex, false);
      } else {
        const previous = s.scrollTop;
        s.scrollTop = Math.min(maxScroll, s.scrollTop + listHeight);
        if (s.scrollTop !== previous) {
          s.focusedIndex = -1;
          this.#suggestSelectPage(1);
          return;
        }
        this.#suggestFocusIndex(count - 1, false);
      }
    } else {
      let firstPageIndex;
      if (s.scrollTop === 0) firstPageIndex = 0;
      else firstPageIndex = Math.min(count - 1, Math.floor((s.scrollTop - 1) / itemHeight) + 1);
      if (s.focusedIndex !== firstPageIndex && s.focusedIndex >= firstPageIndex) {
        this.#suggestFocusIndex(firstPageIndex, false);
      } else {
        const previous = s.scrollTop;
        s.scrollTop = Math.max(0, s.scrollTop - listHeight);
        if (s.scrollTop !== previous) {
          s.focusedIndex = -1;
          this.#suggestSelectPage(-1);
          return;
        }
        this.#suggestFocusIndex(0, false);
      }
    }
    this.#syncSuggestWidget();
  }

  #suggestFocus() {
    const s = this.#suggest;
    if (s.focusedIndex < 0 && s.filtered.length > 0) {
      const context = {
        language: this.#model.getLanguageId(),
        wordUntilPosition: s.lineContext?.leadingWord?.word ?? '',
      };
      this.#suggestFocusIndex(
        suggestMemory.select(s.filtered, context, this.#suggestScalar('suggestSelection', 'first')), true);
    }
  }

  #suggestCanExpand(item) {
    if (!item) return false;
    if (this.#suggest.explainMode) return true;
    const documentation = typeof item.documentation === 'string'
      ? item.documentation : item.documentation?.value;
    return !!documentation || (!!item.detail && item.detail !== item.textLabel);
  }

  #suggestToggleDetails() {
    const s = this.#suggest;
    const item = this.#suggestFocusedItem();
    if (suggestStorage.expandSuggestionDocs) {
      suggestStorage.expandSuggestionDocs = false;
      s.detailsVisible = false;
      s.detailsCtxVisible = false;
      if (s.widgetState === 'details') s.widgetState = 'open';
      s.detailsFocused = false;
    } else if (item && this.#suggestCanExpand(item)
      && ['open', 'details', 'frozen'].includes(s.widgetState)) {
      suggestStorage.expandSuggestionDocs = true;
      s.detailsVisible = true;
      s.detailsCtxVisible = true;
    }
    this.#syncSuggestWidget();
  }

  #suggestToggleFocus() {
    const s = this.#suggest;
    if (s.widgetState === 'details') {
      s.widgetState = 'open';
      s.detailsFocused = false;
      this.#syncSuggestWidget();
    } else if (s.widgetState === 'open' || s.widgetState === 'frozen') {
      s.widgetState = 'details';
      s.detailsFocused = true;
      if (!suggestStorage.expandSuggestionDocs) this.#suggestToggleDetails();
      this.#syncSuggestWidget();
      this.#rustView?.focusSuggestDetails();
    }
  }

  #suggestResetSize() {
    const s = this.#suggest;
    s.size = null;
    delete suggestStorage['suggestWidget.size'];
    this.#syncSuggestWidget();
  }

  // -- Accepting (`suggestController.js`) --

  #suggestMakesTextEdit(item) {
    if (!item) return false;
    if (item.additionalTextEdits?.length) return true;
    if ((item.insertTextRules ?? 0) & 4) return true;
    const position = this.getPosition();
    const overwriteBefore = position.column - item.editStart.column;
    const line = this.#model.getLineContent(position.lineNumber);
    const current = line.substring(item.editStart.column - 1, position.column - 1);
    return current !== item.insertText || overwriteBefore !== item.insertText.length;
  }

  /**
   * Inserts the focused suggestion. `flags`: 1 keep alternatives,
   * 2 no before undo stop, 4 no after undo stop.
   */
  #suggestAccept(alternative, flags = 0) {
    const item = this.#suggestFocusedItem();
    if (!item) return false;
    this.#suggestInsert(item, alternative, flags);
    return true;
  }

  #suggestInsert(item, alternative, flags) {
    this.#inlineSuggestAccepted(item);
    const s = this.#suggest;
    const model = this.#model;
    const position = this.getPosition();
    const insertMode = this.#suggestOptions().insertMode;
    const replace = alternative ? insertMode !== 'replace' : insertMode === 'replace';
    const columnDelta = position.column - item.position.column;
    const overwriteBefore = position.column - item.editStart.column + columnDelta;
    const suffixDelta = this.#suggestLineSuffixDelta();
    const overwriteAfter = (replace ? item.editReplaceEnd.column : item.editInsertEnd.column)
      - position.column + suffixDelta;
    const alternativesItems = s.filtered.length ? [...s.filtered] : [item];
    const alternativesVersion = model.getAlternativeVersionId();
    this.#suggestWillInsert.fire({ item: item.completion });
    suggestMemory.memorize(item, {
      language: model.getLanguageId(),
      wordUntilPosition: s.lineContext?.leadingWord?.word ?? '',
    });
    if (!(flags & 2)) this.pushUndoStop();
    const additionalEdits = item.additionalTextEdits;
    if (additionalEdits?.length) {
      this.#suggestCancel(false);
      const shift = (edit) => {
        if (edit.range.startLineNumber === position.lineNumber
          && edit.range.startColumn > position.column) {
          const delta = -overwriteBefore;
          return {
            ...edit,
            range: new Range(edit.range.startLineNumber, edit.range.startColumn + delta,
              edit.range.endLineNumber, edit.range.endColumn + delta),
          };
        }
        return edit;
      };
      this.executeEdits('suggestController.additionalTextEdits.sync',
        additionalEdits.map(shift));
    } else if (!item.resolved && item.provider?.resolveCompletionItem) {
      // Resolve in the background for additional edits.
      const version = model.getVersionId();
      item.resolve(new CancellationTokenSource().token).then(() => {
        const edits = item.additionalTextEdits;
        if (!edits?.length || this.#model !== model) return;
        if (model.getVersionId() !== version + 1) return; // typed since
        this.popUndoStop();
        this.executeEdits('suggestController.additionalTextEdits.async', edits);
        this.pushUndoStop();
      });
    }
    this.#suggestCancel(false);
    this.#suggestClear();
    const isSnippet = ((item.insertTextRules ?? 0) & 4) !== 0;
    const template = isSnippet ? item.insertText : escapeSnippetText(item.insertText);
    this.#snippetInsert(template, {
      overwriteBefore,
      overwriteAfter: Math.max(0, overwriteAfter),
      adjustWhitespace: !((item.insertTextRules ?? 0) & 1),
      source: this.#snippet ? 'snippet' : (flags & 8 ? 'modelChange' : 'suggest'),
      clipboard: item.needsClipboard ? s.clipboardText : undefined,
    });
    if (!(flags & 4)) this.pushUndoStop();
    if (flags & 1) {
      s.alternatives = {
        items: alternativesItems,
        index: Math.max(0, alternativesItems.indexOf(item)),
        version: alternativesVersion,
        ignorePositionChange: true,
      };
      setTimeout(() => {
        if (s.alternatives) s.alternatives.ignorePositionChange = false;
      }, 0);
    }
    const command = item.command;
    if (command) {
      if (command.id === 'editor.action.triggerSuggest') {
        this.#suggestTrigger({ auto: true });
      } else {
        this.trigger('suggest', command.id, command.arguments);
      }
    }
  }

  /** Tab completion: trigger shyly and accept the best item. */
  async #suggestInsertBest() {
    const s = this.#suggest;
    const ok = await this.#suggestTrigger({ auto: false, shy: true });
    const item = this.#suggestFocusedItem();
    if (!ok || !item || !this.#suggestMakesTextEdit(item)) {
      this.#suggestCancel(false);
      this.#suggestClear();
      this.trigger('keyboard', 'tab', null);
      return;
    }
    this.pushUndoStop();
    this.#suggestInsert(item, false, 1 | 2 | 4);
  }

  #suggestAlternative(delta) {
    const s = this.#suggest;
    const alternatives = s.alternatives;
    if (!alternatives) return false;
    const model = this.#model;
    // Undo back to before the insertion, then insert the next item.
    let guard = 0;
    while (model.getAlternativeVersionId() !== alternatives.version && guard++ < 100) {
      if (!model.undo()) break;
    }
    let index = alternatives.index;
    for (let tries = 0; tries < alternatives.items.length; tries++) {
      index = (index + delta + alternatives.items.length) % alternatives.items.length;
      const item = alternatives.items[index];
      if (!item.additionalTextEdits?.length) break;
    }
    alternatives.index = index;
    const item = alternatives.items[index];
    s.filtered = alternatives.items;
    s.focusedIndex = index;
    this.#suggestInsert(item, false, 1 | 2 | 4);
    return true;
  }

  // -- Snippet session (`snippetController2.js`, simplified) --

  #snippetInsert(template, options = {}) {
    const model = this.#model;
    if (!model) return;
    const selections = this.getSelections();
    const overwriteBefore = options.overwriteBefore ?? 0;
    const overwriteAfter = options.overwriteAfter ?? 0;
    const adjustWhitespace = options.adjustWhitespace ?? true;
    const edits = [];
    const sessions = [];
    for (const [cursorIndex, selection] of selections.entries()) {
      const position = selection.getPosition();
      const start = overwriteBefore || overwriteAfter
        ? { lineNumber: position.lineNumber, column: Math.max(1, position.column - overwriteBefore) }
        : { lineNumber: selection.startLineNumber, column: selection.startColumn };
      const end = overwriteBefore || overwriteAfter
        ? { lineNumber: position.lineNumber, column: position.column + overwriteAfter }
        : { lineNumber: selection.endLineNumber, column: selection.endColumn };
      const variables = this.#snippetVariables(selection, cursorIndex, options);
      const expanded = expandSnippet(template, variables);
      let text = expanded.text;
      let placeholders = expanded.placeholders;
      if (adjustWhitespace) {
        const line = model.getLineContent(start.lineNumber);
        const leading = line.substring(0, start.column - 1).match(/^\s*/)[0];
        const lines = text.split('\n').map((part, i) => (i === 0
          ? model.normalizeIndentation(part)
          : model.normalizeIndentation(leading + part)));
        const mapped = mapSnippetIndentation(text, lines, placeholders);
        text = mapped.text;
        placeholders = mapped.placeholders;
      }
      edits.push({
        range: new Range(start.lineNumber, start.column, end.lineNumber, end.column),
        text,
        forceMoveMarkers: true,
      });
      sessions.push({ start, text, placeholders });
    }
    const firstPlaceholder = primaryPlaceholderSelections(sessions);
    const onlyFinalAtEnd = sessions.every((session) =>
      session.placeholders.every((placeholder) => placeholder.index === 0
        && placeholder.ranges.every(([, end]) => end === session.text.length)));
    const trivial = (!firstPlaceholder || onlyFinalAtEnd)
      && overwriteAfter === 0;
    this.executeEdits(trivial && options.source === 'suggest' ? 'modelChange' : (options.source ?? 'snippet'), edits,
      () => firstPlaceholder ?? sessions.map((session) => {
        const end = offsetRange(session.start, session.text, session.text.length, session.text.length);
        return new Selection(end.startLineNumber, end.startColumn, end.endLineNumber, end.endColumn);
      }));
    // Placeholder decorations, from the inserted text positions. With
    // several cursors the primary session's placeholders are tracked;
    // mirrored selections apply to its ranges.
    const primary = sessions[0];
    if (!primary || primary.placeholders.length === 0) {
      // A trivial snippet inside a session merges into it (choice accept).
      if (!this.#snippet) this.#snippet = null;
      return;
    }
    const decorations = [];
    const groups = new Map(); // index -> {ranges, choice, ids}
    for (const placeholder of primary.placeholders) {
      for (const [startOffset, endOffset] of placeholder.ranges) {
        const range = offsetRange(primary.start, primary.text, startOffset, endOffset);
        decorations.push({
          range,
          options: {
            description: `snippet-placeholder-${Math.min(4, Math.abs(placeholder.index) + 1)}`,
            className: placeholder.index === 0 ? 'finish-snippet-placeholder' : 'snippet-placeholder',
            stickiness: 0, // AlwaysGrowsWhenTypingAtEdges
          },
          _placeholder: placeholder,
        });
      }
    }
    const ids = this.deltaDecorations([], decorations);
    let at = 0;
    for (const placeholder of primary.placeholders) {
      const group = groups.get(placeholder.index) ?? { index: placeholder.index, ids: [], choice: placeholder.choice };
      for (let i = 0; i < placeholder.ranges.length; i++) group.ids.push(ids[at++]);
      if (placeholder.choice) group.choice = placeholder.choice;
      groups.set(placeholder.index, group);
    }
    const ordered = [...groups.values()].sort((a, b) =>
      (a.index === 0 ? Infinity : a.index) - (b.index === 0 ? Infinity : b.index));
    this.#snippet = {
      groups: ordered,
      groupIndex: -1,
      version: model.getVersionId(),
      ids,
      moving: false,
    };
    this.#snippetMove(1);
  }

  #snippetVariables(selection, cursorIndex, options) {
    const model = this.#model;
    const position = selection.getPosition();
    const now = new Date();
    const pad = (v, n = 2) => String(v).padStart(n, '0');
    const path = model.uri.path || '';
    const filename = path.split('/').pop() ?? '';
    const word = model.getWordAtPosition(position)?.word ?? '';
    const selectedText = model.getValueInRange(selection)
      || this.#overtyping.last[cursorIndex]?.value || '';
    return {
      SELECTION: selectedText,
      TM_SELECTED_TEXT: selectedText,
      TM_CURRENT_LINE: model.getLineContent(position.lineNumber),
      TM_CURRENT_WORD: word,
      TM_LINE_INDEX: String(position.lineNumber - 1),
      TM_LINE_NUMBER: String(position.lineNumber),
      TM_FILENAME: filename,
      TM_FILENAME_BASE: filename.replace(/\.[^.]*$/, ''),
      TM_DIRECTORY: path.split('/').slice(0, -1).join('/'),
      TM_DIRECTORY_BASE: path.split('/').slice(-2, -1)[0] ?? '',
      TM_FILEPATH: path,
      RELATIVE_FILEPATH: path.replace(/^\//, ''),
      CLIPBOARD: options.clipboard ?? '',
      CURRENT_YEAR: String(now.getFullYear()),
      CURRENT_YEAR_SHORT: pad(now.getFullYear() % 100),
      CURRENT_MONTH: pad(now.getMonth() + 1),
      CURRENT_DATE: pad(now.getDate()),
      CURRENT_HOUR: pad(now.getHours()),
      CURRENT_MINUTE: pad(now.getMinutes()),
      CURRENT_SECOND: pad(now.getSeconds()),
      CURRENT_MILLISECOND: pad(now.getMilliseconds(), 3),
      CURRENT_DAY_NAME: now.toLocaleDateString('en-US', { weekday: 'long' }),
      CURRENT_DAY_NAME_SHORT: now.toLocaleDateString('en-US', { weekday: 'short' }),
      CURRENT_MONTH_NAME: now.toLocaleDateString('en-US', { month: 'long' }),
      CURRENT_MONTH_NAME_SHORT: now.toLocaleDateString('en-US', { month: 'short' }),
      CURRENT_SECONDS_UNIX: String(Math.floor(now.getTime() / 1000)),
      CURRENT_MILLISECONDS_UNIX: String(now.getTime()),
      RANDOM: String(Math.floor(Math.random() * 1000000)).padStart(6, '0'),
      RANDOM_HEX: Array.from({ length: 6 }, () => '0123456789abcdef'[Math.floor(Math.random() * 16)]).join(''),
      UUID: crypto.randomUUID?.() ?? '',
      CURSOR_INDEX: String(cursorIndex),
      CURSOR_NUMBER: String(cursorIndex + 1),
    };
  }

  #snippetGroupRanges(group) {
    return group.ids
      .map((id) => this.#model.getDecorationRange(id))
      .filter(Boolean)
      .map((range) => new Selection(range.startLineNumber, range.startColumn,
        range.endLineNumber, range.endColumn));
  }

  #snippetMove(delta) {
    const session = this.#snippet;
    if (!session) return false;
    let index = session.groupIndex + delta;
    while (index >= 0 && index < session.groups.length) {
      const group = session.groups[index];
      const ranges = this.#snippetGroupRanges(group);
      {
        session.groupIndex = index;
        session.moving = true;
        this.setSelections(ranges.length ? ranges : [this.getSelection()], 'api');
        session.moving = false;
        if (group.choice) this.#snippetChoice(group, ranges[0]);
        if (index === session.groups.length - 1 && group.index === 0) {
          // The final tabstop ends the session once reached by moving.
          if (delta > 0 && session.groups.length > 1) this.#snippetCancel(true);
        }
        return true;
      }
      index += delta;
    }
    if (delta > 0) this.#snippetCancel(true);
    return false;
  }

  #snippetChoice(group, range) {
    if (!range) return;
    const current = this.#model.getValueInRange(range);
    const provider = {
      provideCompletionItems: () => ({
        suggestions: group.choice.map((option, i) => ({
          label: option,
          kind: 13,
          insertText: option,
          sortText: 'a'.repeat(i + 1),
          filterText: group.choice.includes(current) ? `${current}_${option}` : option,
          range: { insert: range, replace: range },
          command: { id: 'jumpToNextSnippetPlaceholder' },
        })),
      }),
    };
    const registration = completionProviders.register('*', provider);
    this.#suggestTrigger({ auto: false, providerFilter: new Set([registration.entry]) })
      .finally(() => registration.dispose());
  }

  #snippetCancel(keepSelection = false) {
    const session = this.#snippet;
    if (!session) return;
    this.#snippet = null;
    this.removeDecorations(session.ids);
    if (!keepSelection) {
      const selection = this.getSelection();
      if (selection) {
        const position = selection.getPosition();
        this.setSelections([new Selection(position.lineNumber, position.column,
          position.lineNumber, position.column)], 'api');
      }
    }
  }

  #snippetCursorChanged(e) {
    const session = this.#snippet;
    if (!session || session.moving) return;
    const group = session.groups[session.groupIndex];
    if (!group) return;
    const ranges = this.#snippetGroupRanges(group);
    const position = e.selection.getPosition();
    const inside = ranges.some((range) => range.containsPosition(position)
      || (range.startLineNumber === position.lineNumber
        && position.column >= range.startColumn && position.column <= range.endColumn));
    if (!inside) this.#snippetCancel(true);
  }

  #snippetContentChanged(e) {
    const session = this.#snippet;
    if (!session) return;
    if (e.isFlush) {
      this.#snippetCancel(true);
      return;
    }
    if (e.isUndoing && this.#model.getVersionId() < session.version) {
      this.#snippetCancel(true);
    }
  }

  // -- Widget layout and sync --

  #suggestItemHeight() {
    const lineHeight = this.#suggestScalar('suggestLineHeight', 0) || this.#lineHeight();
    return Math.max(8, Math.min(1000, lineHeight));
  }

  #suggestFontSize() {
    return this.#suggestScalar('suggestFontSize', 0) || this.#options.fontSize || 14;
  }

  #suggestListHeight() {
    const s = this.#suggest;
    const itemHeight = this.#suggestItemHeight();
    const statusHeight = this.#suggestOptions().showStatusBar ? itemHeight : 0;
    const height = s.size?.height ?? (statusHeight + 12 * itemHeight);
    const full = statusHeight + s.filtered.length * itemHeight + 2;
    return Math.max(itemHeight, Math.min(height, full) - statusHeight);
  }

  #syncSuggestWidget() {
    const s = this.#suggest;
    if (!s || !this.#rustView) return;
    const state = s.widgetState;
    if (state === 'hidden' || !this.#model) {
      this.#rustView.updateSuggestWidget(JSON.stringify({ state: 'hidden' }));
      return;
    }
    const options = this.#suggestOptions();
    const itemHeight = this.#suggestItemHeight();
    const fontSize = this.#suggestFontSize();
    const messageState = state === 'loading' || state === 'empty';
    const statusHeight = options.showStatusBar && !messageState ? itemHeight : 0;
    const border = 2;
    let width = s.size?.width ?? 430;
    let height = s.size?.height ?? (statusHeight + 12 * itemHeight);
    if (messageState) {
      height = itemHeight + border;
      width = Math.min(width, 215);
    } else {
      const fullHeight = statusHeight + s.filtered.length * itemHeight + border;
      height = Math.max(itemHeight + statusHeight + border, Math.min(height, fullHeight));
    }
    const rootRect = this.#root.getBoundingClientRect();
    const position = this.getPosition();
    const caret = this.#caretBox(position.lineNumber, position.column);
    const anchorLeft = caret ? caret.left - rootRect.left : 0;
    const anchorTop = caret ? caret.top - rootRect.top : 0;
    const lineHeight = this.#lineHeight();
    const spaceBelow = rootRect.height - (anchorTop + lineHeight);
    const above = spaceBelow < height && anchorTop > spaceBelow;
    let top = above ? anchorTop - height : anchorTop + lineHeight;
    top = Math.max(0, Math.min(top, Math.max(0, rootRect.height - height)));
    let left = Math.max(0, Math.round(anchorLeft));
    if (left + width > rootRect.width) left = Math.max(0, rootRect.width - width);
    const item = this.#suggestFocusedItem();
    const details = this.#suggestDetailsSync(item, left, top, width, height, rootRect);
    const sync = {
      state,
      visibleClass: s.visibleClass,
      message: state === 'loading' ? 'Loading...' : 'No suggestions.',
      items: s.filtered.map((entry) => this.#suggestItemSync(entry)),
      focusedIndex: s.focusedIndex,
      showIcons: options.showIcons,
      showStatusBar: options.showStatusBar,
      showInlineDetails: options.showInlineDetails,
      fitWidthToDetails: options.fitWidthToDetails,
      detailsVisible: s.detailsVisible,
      left,
      top,
      width,
      height,
      itemHeight,
      fontSize,
      fontFamily: this.#options.fontFamily,
      fontWeight: String(this.#options.fontWeight ?? 'normal'),
      letterSpacing: this.#options.letterSpacing ?? 0,
      scrollTop: s.scrollTop,
      maxWidth: window.innerWidth,
      statusLeft: this.#suggestStatusLeft(item),
      statusRight: this.#suggestStatusRight(item),
      details,
      sashes: [above, true, !above, false],
      detailsSashes: details?.sashes ?? [false, true, false, true],
    };
    s.geometry = { left, top, width, height, above };
    this.#rustView.updateSuggestWidget(JSON.stringify(sync));
  }

  #suggestItemSync(item) {
    const label = item.label;
    const stringLabel = typeof label === 'string';
    const signature = stringLabel ? '' : (label.detail ?? '');
    const detailsLabel = stringLabel
      ? (item.detail ?? '').replace(/\r\n|\r|\n/g, '')
      : (label.description ?? '');
    const kindLabel = SUGGEST_KIND_LABELS[item.kind] ?? '';
    let ariaLabel;
    if (!stringLabel && (label.detail || label.description)) {
      const parts = [item.textLabel + (label.detail ? ` ${label.detail}` : '')];
      if (label.description) parts.push(label.description);
      parts.push(kindLabel);
      ariaLabel = parts.join(', ');
    } else {
      ariaLabel = `${item.textLabel}, ${kindLabel}`;
    }
    if (item.resolved && this.#suggest.ariaDetailsVisible) {
      const docs = (item.detail ?? '') + (typeof item.documentation === 'string'
        ? item.documentation : (item.documentation?.value ?? ''));
      ariaLabel = `${ariaLabel}, docs: ${docs}`;
    }
    return {
      label: item.textLabel,
      iconClass: SUGGEST_KIND_ICONS[item.kind] ?? 'codicon-symbol-property',
      deprecated: item.isDeprecated,
      stringLabel,
      signature,
      detailsLabel,
      canExpand: this.#suggestCanExpand(item),
      highlights: item.isDeprecated ? [] : item.matches,
      ariaLabel,
      color: suggestItemColor(item),
    };
  }

  #suggestStatusLeft(item) {
    const insertMode = this.#suggestOptions().insertMode;
    if (!item) return [{ title: 'Select (DownArrow)', ariaLabel: 'Select (DownArrow)', action: 'select' }];
    const differs = item.editInsertEnd.column !== item.editReplaceEnd.column;
    const primary = insertMode === 'replace' ? 'Replace' : 'Insert';
    const enterOff = this.#suggestScalar('acceptSuggestionOnEnter', 'on') === 'off';
    const actions = [{
      title: enterOff ? `${primary} (Tab)` : `${primary} (⏎)`,
      ariaLabel: enterOff ? `${primary} (Tab)` : `${primary} (Enter)`,
      action: 'accept',
    }];
    if (differs) {
      const alternative = insertMode === 'replace' ? 'Insert' : 'Replace';
      actions.push({
        title: `${alternative} (Shift+⏎)`,
        ariaLabel: `${alternative} (Shift+Enter)`,
        action: 'acceptAlternative',
      });
    }
    return actions;
  }

  #suggestStatusRight(item) {
    const canResolve = item && (!!item.provider?.resolveCompletionItem
      || !!item.documentation || item.detail !== item.label);
    if (!canResolve) return [];
    const mod = IS_MAC ? '⌘' : 'Ctrl+';
    return [this.#suggest.detailsCtxVisible
      ? { title: `Show Less (${mod}Space)`, ariaLabel: `Show Less (${IS_MAC ? 'Command' : 'Ctrl'}+Space)`, action: 'toggleDetails' }
      : { title: `Show More (${mod}Space)`, ariaLabel: `Show More (${IS_MAC ? 'Command' : 'Ctrl'}+Space)`, action: 'toggleDetails' }];
  }

  #suggestDetailsSync(item, left, top, width, height, rootRect) {
    const s = this.#suggest;
    if (!item || !s.detailsVisible || !this.#suggestCanExpand(item)) return null;
    let detail = item.detail ?? '';
    let documentation = typeof item.documentation === 'string'
      ? item.documentation : (item.documentation?.value ?? '');
    if (s.explainMode) {
      documentation = [
        `score: ${item.score}`,
        `word: ${item.word}`,
        `sortText: ${item.sortText ?? ''}`,
        `commitCharacters: ${(item.commitCharacters ?? []).join(' ')}`,
      ].join('\n');
      detail = 'Provider: completion';
    }
    // Content height: type and docs paragraphs at the suggest line height.
    const lineHeight = this.#suggestItemHeight();
    const estimateLines = (text, widthPx) => text.split('\n').reduce((sum, part) =>
      sum + Math.max(1, Math.ceil(part.length / Math.max(10, (widthPx - 10) / 7))), 0);
    const contentHeight = (widthPx) => {
      let h = 0;
      if (detail) h += estimateLines(detail, widthPx) * lineHeight + (documentation ? 16 : 8);
      if (documentation) h += estimateLines(documentation, widthPx) * lineHeight + 8;
      return h;
    };
    // `_placeAtAnchor` of the details overlay, in body coordinates.
    const anchor = {
      left: rootRect.left + left, top: rootRect.top + top,
      width: width + 2, height: height + 2,
    };
    const body = { width: window.innerWidth, height: window.innerHeight };
    const borderWidth = 1;
    const borderHeight = 2;
    const verticalPadding = 22;
    const horizontalPadding = 14;
    const size = {
      width: s.detailsSize?.width ?? 330,
      height: s.detailsSize?.height ?? contentHeight(330),
    };
    const east = {
      top: anchor.top,
      left: -borderWidth + anchor.left + anchor.width,
      fit: body.width - (anchor.left + anchor.width + borderWidth + horizontalPadding) - size.width,
      maxWidth: body.width - (anchor.left + anchor.width + borderWidth + horizontalPadding),
      maxHeightTop: body.height - anchor.top - borderHeight - verticalPadding,
      maxHeightBottom: anchor.top + anchor.height - borderHeight - verticalPadding,
    };
    const westWidth = anchor.left - borderWidth - horizontalPadding;
    const west = {
      top: anchor.top,
      left: Math.max(horizontalPadding, anchor.left - size.width - borderWidth),
      fit: westWidth - size.width,
      maxWidth: westWidth,
      maxHeightTop: east.maxHeightTop,
      maxHeightBottom: east.maxHeightBottom,
    };
    const south = {
      top: -borderWidth + anchor.top + anchor.height,
      left: anchor.left,
      fit: (body.height - anchor.top - anchor.height - verticalPadding) - size.height,
      maxWidth: anchor.width - borderHeight,
      maxHeightTop: body.height - anchor.top - anchor.height - verticalPadding,
      maxHeightBottom: body.height - anchor.top - anchor.height - verticalPadding,
    };
    const placements = [east, west, south];
    const placement = placements.find((pl) => pl.fit >= 0)
      ?? [...placements].sort((a, b) => b.fit - a.fit)[0];
    const detailsWidth = Math.min(placement.maxWidth, size.width === 330 && placement === south
      ? placement.maxWidth : size.width);
    let detailsHeight = s.detailsSize?.height ?? contentHeight(detailsWidth);
    const maxHeight = Math.max(placement.maxHeightTop, placement.maxHeightBottom);
    detailsHeight = Math.min(detailsHeight, maxHeight);
    const alignAtTop = detailsHeight <= placement.maxHeightTop;
    let detailsTop = placement.top;
    if (!alignAtTop && detailsHeight > anchor.height && placement !== south) {
      detailsTop = anchor.top + anchor.height - borderHeight - detailsHeight;
    }
    const sashes = placement === east
      ? [!alignAtTop, true, alignAtTop, false]
      : [!alignAtTop, false, alignAtTop, true];
    return {
      detail,
      documentation,
      documentationIsMarkdown: typeof item.documentation === 'object' && !!item.documentation,
      documentationHtml: !s.explainMode && typeof item.documentation === 'object' && item.documentation
        ? (renderMarkdownHtml(item.documentation, markdownCodeBlock, this.#options.markdownImages?.allowedOrigins ?? [])?.html ?? '')
        : '',
      loading: !!s.detailsLoading,
      left: placement.left - rootRect.left,
      top: detailsTop - rootRect.top,
      width: detailsWidth,
      height: detailsHeight,
      sashes,
    };
  }

  #onSuggestEvent(event) {
    const s = this.#suggest;
    switch (event.type) {
      case 'suggestSelect':
        if (event.button === 0) {
          s.focusedIndex = event.index;
          this.#suggestAccept(false, 8);
        }
        return true;
      case 'suggestToggleDetails':
        this.#suggestToggleDetails();
        return true;
      case 'suggestDetailsClose':
        this.#suggestToggleDetails();
        this.focus();
        return true;
      case 'suggestStatus':
        if (event.action === 'accept') this.#suggestAccept(false, 0);
        else if (event.action === 'acceptAlternative') this.#suggestAccept(true, 0);
        else if (event.action === 'toggleDetails') this.#suggestToggleDetails();
        else if (event.action === 'select') this.#suggestFocus();
        return true;
      case 'suggestScroll': {
        const delta = event.deltaMode === 1 ? event.deltaY * this.#suggestItemHeight() : event.deltaY;
        const max = Math.max(0, s.filtered.length * this.#suggestItemHeight() - this.#suggestListHeight());
        s.scrollTop = Math.max(0, Math.min(max, s.scrollTop + delta));
        this.#syncSuggestWidget();
        return true;
      }
      case 'suggestResize': {
        const size = {
          width: Math.max(220, event.width),
          height: Math.max(this.#suggestItemHeight() * 2, event.height),
        };
        if (event.which === 'details') s.detailsSize = size;
        else {
          s.size = size;
          if (event.done) suggestStorage['suggestWidget.size'] = { ...size };
        }
        this.#syncSuggestWidget();
        return true;
      }
      case 'suggestDetailsKey': {
        const mod = IS_MAC ? event.meta : event.ctrl;
        if (mod && event.alt && event.key === ' ') {
          this.#suggestToggleFocus();
          return true;
        }
        return true;
      }
      default:
        return undefined;
    }
  }

  /** Suggest keybindings, with Monaco's preconditions. True when handled. */
  #suggestKey(e, inDetails = false) {
    const s = this.#suggest;
    const mod = IS_MAC ? e.meta : e.ctrl;
    const winCtrl = IS_MAC && e.ctrl && !e.meta;
    const visible = ['open', 'frozen', 'details'].includes(s.widgetState);
    const focused = s.focusedIndex >= 0;
    const key = e.key;
    // Trigger / focus / toggle details: CtrlCmd+Space, CtrlCmd+I
    // (mac: WinCtrl+Space, Alt+Escape, CtrlCmd+I).
    const triggerChord = !e.alt && ((mod && (key === ' ' || key.toLowerCase() === 'i'))
      || (winCtrl && key === ' '))
      || (IS_MAC && e.alt && key === 'Escape');
    if (triggerChord && !e.shift) {
      if (!visible) {
        if (this.#suggestHasProvider() && !this.#options.readOnly) {
          this.#suggestTrigger({ auto: false });
          return true;
        }
        return false;
      }
      if (!focused) {
        this.#suggestFocus();
        return true;
      }
      this.#suggestToggleDetails();
      return true;
    }
    if (mod && e.alt && key === ' ') {
      if (visible) {
        this.#suggestToggleFocus();
        return true;
      }
      return false;
    }
    if (mod && key === '/' && visible) {
      s.explainMode = !s.explainMode;
      if (s.explainMode && !s.detailsVisible) this.#suggestToggleDetails();
      else this.#syncSuggestWidget();
      return true;
    }
    if (!visible) {
      // Tab completion and alternatives, with the widget hidden.
      if (key === 'Tab' && !e.ctrl && !e.meta && !e.alt) {
        if (e.shift && s.alternatives) {
          this.#suggestAlternative(-1);
          return true;
        }
        if (!e.shift && s.alternatives) {
          this.#suggestAlternative(1);
          return true;
        }
        if (!e.shift && this.#suggestScalar('tabCompletion', 'off') === 'on' && !this.#snippet) {
          const position = this.getPosition();
          const word = this.#model?.getWordAtPosition(position);
          if (word && position.column === word.endColumn) {
            this.#suggestInsertBest();
            return true;
          }
        }
      }
      return false;
    }
    switch (key) {
      case 'Escape':
        this.#suggestCancel(false);
        this.#suggestClear();
        if (inDetails) this.focus();
        if (this.#inline?.active) this.#inlineTriggerAutomatic();
        return true;
      case 'ArrowDown':
        if (s.filtered.length > 1 || !focused) this.#suggestSelect(1);
        return true;
      case 'ArrowUp':
        if (s.filtered.length > 1 || !focused) this.#suggestSelect(-1);
        return true;
      case 'PageDown':
        this.#suggestSelectPage(1);
        return true;
      case 'PageUp':
        this.#suggestSelectPage(-1);
        return true;
      case 'Enter':
        if (e.shift) {
          if (focused) this.#suggestAccept(true, 1);
          return true;
        }
        if (focused && this.#suggestEnterAccepts()) {
          this.#suggestAccept(false, 1);
          return true;
        }
        return false;
      case 'Tab':
        if (e.shift) {
          if (focused) this.#suggestAccept(true, 1);
          return true;
        }
        if (focused) {
          this.#suggestAccept(false, 1);
          return true;
        }
        return false;
      default:
        return false;
    }
  }

  #suggestEnterAccepts() {
    const mode = this.#suggestScalar('acceptSuggestionOnEnter', 'on');
    if (mode === 'off') return false;
    if (mode === 'smart' && this.#suggest.auto) {
      return this.#suggestMakesTextEdit(this.#suggestFocusedItem());
    }
    return true;
  }

  /** Runs a suggest or snippet command by id (`trigger`). */
  #runSuggestCommand(id, payload) {
    const s = this.#suggest;
    switch (id) {
      case 'editor.action.triggerSuggest':
        this.#suggestTrigger({ auto: false });
        return true;
      case 'editor.action.resetSuggestSize':
        this.#suggestResetSize();
        return true;
      case 'acceptSelectedSuggestion':
      case 'acceptSelectedSuggestionOnEnter':
        return this.#suggestAccept(false, 1);
      case 'acceptAlternativeSelectedSuggestion':
        return this.#suggestAccept(true, 1);
      case 'hideSuggestWidget':
        this.#suggestCancel(false);
        this.#suggestClear();
        return true;
      case 'selectNextSuggestion': this.#suggestSelect(1); return true;
      case 'selectPrevSuggestion': this.#suggestSelect(-1); return true;
      case 'selectNextPageSuggestion': this.#suggestSelectPage(1); return true;
      case 'selectPrevPageSuggestion': this.#suggestSelectPage(-1); return true;
      case 'selectFirstSuggestion': this.#suggestFocusIndex(0, true); return true;
      case 'selectLastSuggestion':
        this.#suggestFocusIndex(s.filtered.length - 1, true);
        return true;
      case 'focusSuggestion': this.#suggestFocus(); return true;
      case 'focusAndAcceptSuggestion':
        this.#suggestFocus();
        return this.#suggestAccept(false, 1);
      case 'toggleSuggestionDetails': this.#suggestToggleDetails(); return true;
      case 'toggleExplainMode':
        s.explainMode = !s.explainMode;
        this.#syncSuggestWidget();
        return true;
      case 'toggleSuggestionFocus': this.#suggestToggleFocus(); return true;
      case 'insertBestCompletion': this.#suggestInsertBest(); return true;
      case 'insertNextSuggestion': return this.#suggestAlternative(1);
      case 'insertPrevSuggestion': return this.#suggestAlternative(-1);
      case 'suggestWidgetCopy': return true;
      case 'jumpToNextSnippetPlaceholder': return this.#snippetMove(1);
      case 'jumpToPrevSnippetPlaceholder': return this.#snippetMove(-1);
      case 'leaveSnippet': this.#snippetCancel(false); return true;
      case 'acceptSnippet':
        while (this.#snippet && this.#snippetMove(1)) { /* to the end */ }
        return true;
      default:
        return false;
    }
  }

  // -- Inline completions ---------------------------------------------------
  //
  // `inlineCompletionsController.js` + `inlineCompletionsModel.js` +
  // `inlineCompletionsSource.js` over the core's ghost-text
  // computation and the Rust widget DOM.

  // -- Small contribs ---------------------------------------------------------

  #registerMisc() {
    this.#misc = {
      bracketDecorationIds: [],
      bracketTimer: null,
      smartState: null,
      smartIgnoreSelection: false,
      markerIndex: -1,
      markerWidget: null,
      markerState: null,
      messageWidget: null,
      placeholderNode: null,
      unicodeDecorationIds: [],
      unicodeInfo: new Map(),
      unicodeBanner: null,
      unicodeBannerClosed: false,
      inPlaceDecorationIds: [],
    };
    for (const [id, label, keybindings] of MISC_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        run: (_editor, args) => this.#runMiscCommand(id, args),
      });
    }
    const editor = this;
    const contribution = (id, extra) => this.#contributions.set(id, {
      getId: () => id, dispose: () => {}, ...extra,
    });
    contribution('editor.contrib.bracketMatchingController', {
      jumpToBracket: () => editor.#jumpToBracket(),
      selectToBracket: (selectBrackets = true) =>
        editor.#selectToBracket(selectBrackets),
      removeBrackets: () => editor.#removeBrackets(),
    });
    contribution('editor.contrib.smartSelectController', {
      run: (forward) => editor.#smartSelect(forward),
    });
    contribution('editor.contrib.markerController', {
      navigate: (next, multiFile) => editor.#markerNavigate(next, multiFile),
      close: () => editor.#markerClose(),
      showAtMarker: (marker) => editor.#markerShowAt(marker),
    });
    contribution('editor.contrib.inPlaceReplaceController', {
      run: (source, up) => editor.#inPlaceReplace(source, up),
    });
    contribution('editor.contrib.messageController', {
      showMessage: (message, position) => editor.#showMessage(message, position),
      closeMessage: () => editor.#closeMessage(),
    });
    contribution('editor.contrib.readOnlyMessageController', {});
    contribution('editor.contrib.placeholderText', {});
    contribution('editor.contrib.longLinesHelper', {});
    contribution('editor.contrib.unicodeHighlighter', {});
    this.#emitters.selection.event(() => {
      this.#scheduleBracketMatch();
      if (this.#misc.smartState && !this.#misc.smartIgnoreSelection) {
        this.#misc.smartState = null;
      }
      if (this.#misc.messageWidget) this.#closeMessage();
      if (this.#misc.markerState) {
        const marker = this.#misc.markerState.marker;
        const position = this.getPosition();
        if (!marker || !position
          || !Range.containsPosition(Range.lift(marker), position)) {
          this.#misc.markerIndex = -1;
        }
      }
    });
    this.#emitters.content.event(() => {
      this.#scheduleBracketMatch();
      this.#syncPlaceholder();
      this.#syncUnicodeHighlights();
      if (this.#misc.markerState && !this.#misc.markerState.stale) {
        this.#misc.markerState.stale = true;
        this.#gotoSyncWidget();
      }
    });
    this.#emitters.attemptReadOnlyEdit.event(() => {
      if (!this.#model) return;
      const message = this.#options.readOnlyMessage?.value
        ?? this.#options.readOnlyMessage
        ?? 'Cannot edit in read-only editor';
      this.#showMessage(String(message), this.getPosition());
    });
    this.#scheduleBracketMatch();
    this.#syncPlaceholder();
    this.#syncUnicodeHighlights();
  }

  // -- Remaining contribs -----------------------------------------------------
  // floatingMenu, inlineProgress, middleScroll, symbolIcons (colours,
  // in the core theme), unusualLineTerminators, sectionHeaders, and
  // sticky scroll. The computations are the core's (`contrib2.rs`);
  // the DOM is the Rust view's; this is the controller glue.

  #registerContrib2() {
    this.#contrib2 = {
      middleSession: null,
      middleFrame: 0,
      unusualPresenting: false,
      sectionTimer: 0,
      sectionScheduled: false,
      sectionDecorationIds: [],
      sectionOptions: null,
      inlineProgress: new Map(),
    };
    const editor = this;
    const contribution = (id, extra = {}) => this.#contributions.set(id, {
      getId: () => id, dispose: () => {}, ...extra,
    });
    // The floating toolbar reads the `EditorContent` menu, which
    // standalone registers no actions into: it exists, and renders
    // nothing, exactly as Monaco standalone does.
    contribution('editor.contrib.floatingToolbar');
    this.#rustView?.syncFloatingMenu(JSON.stringify({ actions: [] }));
    contribution('editor.contrib.middleScroll');
    this.#syncMiddleScroll();
    contribution('editor.contrib.unusualLineTerminatorsDetector');
    contribution('editor.sectionHeaderDetector');
    contribution('store.contrib.stickyScrollController', {
      getId: () => 'store.contrib.stickyScrollController',
    });
    void editor;
  }

  /** Model attached: the detectors' initial checks. */
  #contrib2ModelChanged() {
    if (!this.#contrib2) return;
    this.#sectionHeadersReset(true);
    this.#unusualCheck();
    this.#sticky.treeVersion++;
    this.#sticky.indentVersion++;
  }

  /** Content changed (not undoing, for the unusual detector). */
  #contrib2ContentChanged(event) {
    if (!this.#contrib2) return;
    this.#shiftViewZones(event);
    this.#sectionHeadersSchedule(250);
    if (!event?.isUndoing) this.#unusualCheck();
    this.#sticky.treeVersion++;
    if (!this.#foldingEnabled()) {
      // No folding recomputation will settle to refresh the
      // sticky indentation regions; do it on the same delay.
      clearTimeout(this.#sticky.indentTimer);
      this.#sticky.indentTimer = setTimeout(() => {
        this.#sticky.indentVersion++;
        this.#sticky.stateKey = '';
        if (!this.#disposed) this.#render();
      }, 200);
    }
  }

  // -- middleScroll --

  #syncMiddleScroll() {
    const session = this.#contrib2?.middleSession;
    this.#rustView?.syncMiddleScroll(JSON.stringify({
      enabled: this.getOption('scrollOnMiddleClick'),
      active: !!session,
      left: session?.initialInEditor.x ?? 0,
      top: session?.initialInEditor.y ?? 0,
      direction: session ? session.direction : null,
    }));
  }

  /**
   * `MiddleScrollController.onMouseDown`: a session in progress is
   * cancelled by any editor mouse down; otherwise the middle button
   * starts one (and is consumed). Returns whether it consumed.
   */
  #middleMouseDown(event) {
    if (!this.getOption('scrollOnMiddleClick')) return false;
    const state = this.#contrib2;
    if (state.middleSession) {
      this.#middleCancel();
      return false;
    }
    if (event.button !== 1) return false;
    // Monaco's mouse handler still places the cursor and drag
    // selection continues while the session scrolls.
    const pos = this.#positionFromPoint(event.x, event.y);
    if (pos && (pos.target === 'contentText' || pos.target === 'contentEmpty')) {
      this.#dragAnchor = pos;
      this.#select(pos.lineNumber, pos.column, pos.lineNumber, pos.column);
    }
    const rect = this.#root.getBoundingClientRect();
    state.middleSession = {
      initial: { x: event.x, y: event.y },
      current: { x: event.x, y: event.y },
      initialInEditor: { x: event.x - rect.left, y: event.y - rect.top },
      didScroll: false,
      direction: '',
      lastTime: performance.now(),
    };
    this.#syncMiddleScroll();
    const frame = () => {
      const session = state.middleSession;
      if (!session || this.#disposed) return;
      const now = performance.now();
      const result = middleScrollFrame({
        dx: session.current.x - session.initial.x,
        dy: session.current.y - session.initial.y,
        frameMs: now - session.lastTime,
      });
      session.lastTime = now;
      if (result.direction !== session.direction) {
        session.direction = result.direction;
        this.#syncMiddleScroll();
      }
      if (result.didScroll) session.didScroll = true;
      if (result.scrollDx || result.scrollDy) {
        this.setScrollPosition({
          scrollLeft: this.#scroller.scrollLeft + result.scrollDx,
          scrollTop: this.#scroller.scrollTop + result.scrollDy,
        });
      }
      state.middleFrame = requestAnimationFrame(frame);
    };
    state.middleFrame = requestAnimationFrame(frame);
    return true;
  }

  #middleCancel() {
    const state = this.#contrib2;
    if (!state?.middleSession) return;
    state.middleSession = null;
    cancelAnimationFrame(state.middleFrame);
    this.#syncMiddleScroll();
  }

  // -- inlineProgress --
  // Triggered by the drop/paste controllers (`#onPaste`/`#onDrop`)
  // while their providers run, as Monaco's are. The default
  // providers answer synchronously, so the 500ms-delayed widget
  // does not show standalone; the resolve-edit progress (delay 0)
  // needs a resolving provider, which standalone has none of.

  #inlineProgressManager(typeId) {
    const managers = this.#contrib2.inlineProgress;
    if (!managers.has(typeId)) {
      const editor = this;
      managers.set(typeId, {
        typeId,
        operation: 0,
        current: null,
        timer: 0,
        decorationIds: [],
        async showWhile(position, title, promise, delegate, delayOverride) {
          const operation = ++this.operation;
          this.clear();
          this.timer = setTimeout(() => {
            if (this.operation !== operation || editor.#disposed) return;
            const range = new Range(
              position.lineNumber, position.column,
              position.lineNumber, position.column);
            this.decorationIds = editor.deltaDecorations(this.decorationIds, [{
              range,
              options: {
                description: 'inline-progress-widget',
                stickiness: 1,
                showIfCollapsed: true,
                after: {
                  content: '\u00a0',
                  inlineClassName: 'inline-editor-progress-decoration',
                  inlineClassNameAffectsLetterSpacing: true,
                  widthInEm: 1,
                },
              },
            }]);
            if (this.decorationIds.length) {
              this.current = { position, title, delegate };
              editor.#syncInlineProgress(this);
            }
          }, delayOverride ?? 500);
          try {
            return await promise;
          } finally {
            if (this.operation === operation) this.clear();
          }
        },
        clear() {
          clearTimeout(this.timer);
          this.current = null;
          if (this.decorationIds.length) {
            editor.deltaDecorations(this.decorationIds, []);
            this.decorationIds = [];
          }
          editor.#syncInlineProgress(this);
        },
      });
    }
    return managers.get(typeId);
  }

  #syncInlineProgress(manager) {
    if (!this.#rustView) return;
    const current = manager.current;
    if (!current) {
      this.#rustView.syncInlineProgress(JSON.stringify({ visible: false }));
      return;
    }
    const box = this.#caretBox(
      current.position.lineNumber, current.position.column);
    const root = this.#root.getBoundingClientRect();
    const lh = this.#lineHeight();
    this.#rustView.syncInlineProgress(JSON.stringify({
      visible: true,
      title: current.title,
      left: box ? box.left - root.left : 0,
      top: box ? box.top - root.top : 0,
      width: Math.ceil(0.8 * lh),
      height: lh,
    }));
  }

  // -- unusualLineTerminators --

  #unusualCheck() {
    const state = this.#contrib2;
    if (!state || this.#disposed) return;
    // Monaco's detector is instantiated after the first render and
    // checks asynchronously; the standalone dialog is the native
    // confirm.
    setTimeout(() => {
      if (this.#disposed || !this.#model) return;
      const decision = unusualLineTerminatorsDecision({
        config: this.getOption('unusualLineTerminators'),
        hasModel: !!this.#model,
        mightContain: this.#model.mightContainUnusualLineTerminators(),
        ignored: ignoreUnusualLineTerminators.has(this.#model.uri.toString()),
        readOnly: !!this.#options.readOnly,
        presenting: state.unusualPresenting,
      });
      if (decision === 'none') return;
      if (decision === 'remove') {
        this.#model.removeUnusualLineTerminators(this.getSelections());
        this.#render();
        return;
      }
      state.unusualPresenting = true;
      const basename = this.#model.uri.path.split('/').pop() ?? '';
      const model = this.#model;
      getDialogService().confirm({
        title: 'Unusual Line Terminators',
        message: 'Detected unusual line terminators',
        detail: `The file '${basename}' contains one or more unusual line terminator characters, like Line Separator (LS) or Paragraph Separator (PS).\n\nIt is recommended to remove them from the file. This can be configured via \`editor.unusualLineTerminators\`.`,
        primaryButton: '&&Remove Unusual Line Terminators',
        cancelButton: 'Ignore',
      }).then((result) => {
        if (result?.confirmed) {
          model.removeUnusualLineTerminators(this.getSelections());
          this.#render();
        } else {
          ignoreUnusualLineTerminators.add(model.uri.toString());
        }
      }).finally(() => {
        state.unusualPresenting = false;
      });
    }, 50);
  }

  // -- sectionHeaders --
  // The computation and decorations; minimap rendering of them is
  // the recorded minimap gap. The detector does not check
  // `minimap.enabled`, only that minimap options exist.

  #sectionHeadersOptions() {
    if (!this.#model) return null;
    const minimap = this.getOption('minimap');
    if (!minimap) return null;
    return {
      findMarkSectionHeaders: minimap.showMarkSectionHeaders,
      findRegionSectionHeaders: minimap.showRegionSectionHeaders,
      markSectionHeaderRegex: minimap.markSectionHeaderRegex,
    };
  }

  #sectionHeadersReset(scheduleNow) {
    const state = this.#contrib2;
    if (!state) return;
    state.sectionOptions = this.#sectionHeadersOptions();
    if (state.sectionDecorationIds.length && this.#model) {
      this.deltaDecorations(state.sectionDecorationIds, []);
      state.sectionDecorationIds = [];
    }
    clearTimeout(state.sectionTimer);
    state.sectionScheduled = false;
    if (scheduleNow) this.#sectionHeadersSchedule(0);
  }

  #sectionHeadersSchedule(delay) {
    const state = this.#contrib2;
    if (!state || this.#disposed) return;
    clearTimeout(state.sectionTimer);
    state.sectionScheduled = true;
    state.sectionTimer = setTimeout(() => {
      state.sectionScheduled = false;
      // Monaco computes in a worker; the result lands later.
      setTimeout(() => this.#sectionHeadersCompute(), 50);
    }, delay);
  }

  #sectionHeadersCompute() {
    const state = this.#contrib2;
    const model = this.#model;
    if (!state || !model || this.#disposed) return;
    const options = state.sectionOptions ?? this.#sectionHeadersOptions();
    if (!options
      || (!options.findMarkSectionHeaders && !options.findRegionSectionHeaders)) {
      return;
    }
    const version = model.getVersionId();
    const result = this.#core.sectionHeadersForModel(options);
    if (this.#model !== model || model.getVersionId() !== version) return;
    if (!result.hasOptions) {
      state.sectionOptions = null;
      return;
    }
    const languageId = model.getLanguageId();
    const encodedLanguage = getEncodedLanguageId(languageId);
    const headers = result.headers.filter((header) => {
      if (!header.shouldBeInComments) return true;
      // Kept only inside a comment of the model's own language.
      const { startLineNumber, startColumn } = header.range;
      const raw = model.core.currentEncodedLineTokens(startLineNumber);
      if (!raw?.length) return false;
      for (let i = 0; i + 1 < raw.length; i += 2) {
        const endOffset = raw[i];
        if (startColumn - 1 < endOffset || i + 2 >= raw.length) {
          const metadata = raw[i + 1];
          return ((metadata >> 8) & 0x3) === 1
            && (metadata & 0xff) === encodedLanguage;
        }
      }
      return false;
    });
    state.sectionDecorationIds = this.deltaDecorations(
      state.sectionDecorationIds,
      headers.map((header) => ({
        range: Range.lift(header.range),
        options: {
          description: 'section-header',
          stickiness: 3,
          collapseOnReplaceEdit: true,
          minimap: {
            color: undefined,
            position: 1,
            sectionHeaderStyle: header.hasSeparatorLine ? 2 : 1,
            sectionHeaderText: header.text,
          },
        },
      })));
  }

  // -- sticky scroll --

  #stickyOptions() {
    return validatedStickyScrollOptions(this.#options.stickyScroll);
  }

  /** The compact symbol rows the core sticky model reads. */
  #stickySymbolRows(symbols) {
    return (symbols ?? []).map((symbol) => [
      symbol.selectionRange.startLineNumber,
      symbol.range.endLineNumber,
      this.#stickySymbolRows(symbol.children),
    ]);
  }

  /**
   * The sticky state for the current scroll position, or null when
   * sticky scroll is off or has no model. Model fallthrough is
   * Monaco's: outline, then folding provider, then indentation
   * (from the requested default model down).
   */
  #stickyState() {
    const options = this.#stickyOptions();
    if (!options.enabled || !this.#model) return null;
    const [visibleStart, visibleEnd] = this.#visibleRange();
    const lh = this.#lineHeight();
    const key = [
      this.#sticky.treeVersion, options.defaultModel, options.maxLineCount,
      visibleStart, visibleEnd, this.#scroller.scrollTop,
      this.#scroller.clientHeight, lh, this.#model.getVersionId(),
      JSON.stringify(this.#hiddenRanges), this.#viewZonesVersion,
    ].join('|');
    if (this.#sticky.stateKey === key) return this.#sticky.state;
    const base = {
      visibleStart,
      visibleEnd,
      scrollTop: this.#scroller.scrollTop,
      lineHeight: lh,
      maxLineCount: options.maxLineCount,
      editorHeight: this.#scroller.clientHeight || 600,
      lineCount: this.#core.getLineCount(),
      hiddenRanges: this.#hiddenRanges,
      zones: this.#zoneLayout().entries
        .filter((entry) => entry.height > 0)
        .map((entry) => [entry.key, entry.height]),
    };
    let state = null;
    const tryOutline = options.defaultModel === 'outlineModel'
      && this.#goto.stickySymbolGroups?.some(([, symbols]) => symbols.length);
    if (tryOutline) {
      state = stickyState({
        ...base,
        model: 'outlineModel',
        symbolGroups: this.#goto.stickySymbolGroups,
        previousProviderId: this.#sticky.previousProviderId ?? '',
      });
      if (!state.startLineNumbers.length && !this.#stickyOutlineValid()) {
        state = null;
      }
    }
    if (!state && options.defaultModel !== 'indentationModel') {
      const regions = this.#core.foldingRegions()
        .map(([start, end]) => [start, end]);
      if (regions.length) {
        state = stickyState({ ...base, model: 'foldingProviderModel', regions });
      }
    }
    if (!state) {
      // The indentation regions depend only on the text, language,
      // tab size and region limit, not on the scroll position:
      // cache them instead of rescanning the document per scroll
      // step (Monaco's sticky model is built by an async provider).
      // Monaco builds the sticky model in an async provider, so
      // the indentation regions refresh when the folding
      // recomputation settles (or the model/options change), not
      // synchronously on every keystroke.
      const indentKey = [
        this.#sticky.indentVersion,
        this.#model.getLanguageId(),
        this.#options.foldingMaximumRegions ?? 5000,
        this.#model.getOptions().tabSize,
      ].join('|');
      if (this.#sticky.indentCache?.key !== indentKey) {
        this.#sticky.indentCache = {
          key: indentKey, regions: this.#core.indentFoldingRegions(),
        };
      }
      const regions = this.#sticky.indentCache.regions;
      state = regions.length
        ? stickyState({ ...base, model: 'indentationModel', regions })
        : { startLineNumbers: [], endLineNumbers: [], lastLineRelativePosition: 0 };
    }
    this.#sticky.state = state;
    this.#sticky.stateKey = key;
    return state;
  }

  /** Whether the outline model itself is valid (has any symbols). */
  #stickyOutlineValid() {
    return !!this.#goto.stickySymbolGroups?.some(([, symbols]) => symbols.length);
  }

  /** The sticky lines' render data for the Rust view, or null. */
  #stickyRenderData(texts) {
    const state = this.#stickyState();
    if (!state?.startLineNumbers.length) return null;
    const options = this.#stickyOptions();
    const lh = this.#lineHeight();
    const showEnd = this.#sticky.showEndForLine;
    const foldingRegions = new Map(
      this.#core.foldingRegions().map(([start, end, collapsed]) => [start, collapsed]));
    const showControls = this.#options.showFoldingControls ?? 'mouseover';
    const lines = state.startLineNumbers.map((start, index) => {
      const end = state.endLineNumbers[index];
      const n = showEnd === index ? end : start;
      const text = this.#core.getLineContent(n);
      // Rendered lines carry non-breaking spaces, as in Monaco.
      texts.push(text.replace(/ /g, '\u00a0'));
      const label = this.#options.lineNumbers === 'off'
        ? ''
        : this.#options.lineNumbers === 'relative'
          ? String(Math.abs(n - (this.getPosition()?.lineNumber ?? 1)))
          : this.#options.lineNumbers === 'interval'
            ? (n % 10 === 0 ? String(n) : '')
            : String(n);
      const collapsed = foldingRegions.get(n);
      const folding = collapsed !== undefined
        && this.#options.folding !== false
        && showControls !== 'never'
        ? collapsed : null;
      return {
        n,
        label,
        folding,
        foldingVisible: folding !== null
          && (collapsed || showControls === 'always'
            || this.#sticky.hoverIndex === index),
        line: this.#stickyLineData(n, text),
      };
    });
    return {
      height: lines.length * lh + state.lastLineRelativePosition,
      lastRelative: state.lastLineRelativePosition,
      scrollableWidth: Math.max(
        this.#scroller.scrollWidth, this.#scroller.clientWidth) - 14,
      scrollWithEditor: options.scrollWithEditor,
      peek: !!this.#previewOf,
      lines,
    };
  }

  /** One sticky line's spans and inline decorations, as a view line. */
  #stickyLineData(n, text) {
    const spans = this.#lineSpans(n, text);
    const inline = [];
    const injected = [];
    for (const d of this.#decorationsCache) {
      if (d.range.startLineNumber > n || d.range.endLineNumber < n) continue;
      const opts = d.options;
      if (opts.inlineClassName) {
        inline.push([
          d.range.startLineNumber === n ? d.range.startColumn - 1 : 0,
          d.range.endLineNumber === n ? d.range.endColumn - 1 : text.length,
          opts.inlineClassName,
        ]);
      }
      if (opts.beforeContentClassName && d.range.startLineNumber === n) {
        inline.push([d.range.startColumn - 1, d.range.startColumn - 1,
          opts.beforeContentClassName]);
      }
      if (opts.afterContentClassName && d.range.endLineNumber === n) {
        inline.push([d.range.endColumn - 1, d.range.endColumn - 1,
          opts.afterContentClassName]);
      }
    }
    return {
      n, spans, inline, injected,
      lineClasses: [], marginClasses: [], glyphClasses: [],
      linesDecorationsClasses: [], linesDecorationsTooltip: '',
      indent: 0, current: false, continuation: false, topOffset: 0,
    };
  }

  /** Token spans of a line, cached as the render loop caches them. */
  #lineSpans(n, text) {
    const colorMap = currentThemeInfo().colorMap;
    const raw = this.#model ? this.#model.core.currentEncodedLineTokens(n) : null;
    const cached = this.#spanCache.get(n);
    if (cached && cached.textLength === text.length
      && cached.colorMap === colorMap
      && cached.raw.length === (raw?.length || 0)
      && cached.raw.every((value, i) => value === raw[i])) {
      return cached.spans;
    }
    const spans = [];
    if (raw?.length) {
      for (let i = 0; i + 1 < raw.length; i += 2) {
        const metadata = raw[i + 1];
        const fontStyle = (metadata >> 11) & 0xf;
        const cls = `mtk${(metadata >> 15) & 0x1ff}`
          + (fontStyle & 1 ? ' mtki' : '') + (fontStyle & 2 ? ' mtkb' : '')
          + (fontStyle & 4 ? ' mtku' : '') + (fontStyle & 8 ? ' mtks' : '');
        const bgIndex = (metadata >> 24) & 0xff;
        spans.push([Math.min(raw[i], text.length), cls,
          bgIndex !== 2 ? (colorMap[bgIndex] || '') : '']);
      }
    }
    if (this.#spanCache.size > 1000) this.#spanCache.clear();
    this.#spanCache.set(n, { raw: raw || [], textLength: text.length, colorMap, spans });
    return spans;
  }

  /** Sticky click: reveal and select the line (shift: its end). */
  #stickyClick(event) {
    const state = this.#stickyState();
    if (!state) return;
    const index = event.stickyLineIndex;
    if (index < 0 || index >= state.startLineNumbers.length) return;
    if (event.stickyIsFoldingIcon) {
      const line = state.startLineNumbers[index];
      const wasCollapsed = this.#core.foldingRegions()
        .some(([start, , collapsed]) => start === line && collapsed);
      const toggled = this.#act('mouse', CursorChangeReason.NotSet, () =>
        this.#core.foldingMouse(line, true, false, false));
      if (toggled) {
        this.#refreshHiddenRanges();
        this.#model.flushEvents();
        // Monaco adjusts the scroll so the sticky line stays put.
        const lh = this.#lineHeight();
        if (wasCollapsed) {
          this.#scrollTo(this.#scroller.scrollTop + (index + 1) * lh);
        } else {
          this.#scrollTo(Math.max(0,
            this.#scroller.scrollTop - (index + 1) * lh));
        }
        this.#sticky.stateKey = '';
        this.#render();
      }
      return;
    }
    if (!event.stickyIsLine) return;
    if (event.shift) {
      const end = state.endLineNumbers[index];
      this.revealLineInCenterIfOutsideViewport(end);
      this.setPosition({ lineNumber: end, column: 1 }, 'mouse');
      this.focus();
      return;
    }
    const line = state.startLineNumbers[index];
    const column = this.#stickyColumnAt(event, line);
    this.revealPosition({ lineNumber: line, column });
    this.setPosition({ lineNumber: line, column }, 'mouse');
    this.focus();
  }

  /**
   * The column a sticky-line click maps to: Monaco resolves the
   * clicked leaf span at offset 0, so it is that span's start
   * column.
   */
  #stickyColumnAt(event, line) {
    const node = this.#root.querySelector(
      `.sticky-line-content[data-sticky-line-index="${event.stickyLineIndex}"]`);
    if (!node) return 1;
    const leaf = document.elementFromPoint(event.x, event.y);
    const wrapper = node.firstElementChild;
    if (!leaf || !wrapper || !wrapper.contains(leaf)) return 1;
    let offset = 0;
    for (const span of wrapper.children) {
      if (span === leaf || span.contains(leaf)) break;
      offset += span.textContent.length;
    }
    return Math.min(this.#core.getLineMaxColumn(line), offset + 1);
  }

  /** The sticky focus commands (Action2 commands, not actions). */
  #stickyCommand(id) {
    const state = this.#stickyState();
    const count = state?.startLineNumbers.length ?? 0;
    switch (id) {
      case 'editor.action.toggleStickyScroll':
        // Standalone's configuration service does not move the
        // editor option; Monaco standalone is inert here.
        return true;
      case 'editor.action.focusStickyScroll':
        if (count) this.#rustView?.focusStickyLine(count - 1);
        return true;
      case 'editor.action.selectNextStickyScrollLine': {
        const focused = this.#rustView?.focusedStickyLine() ?? -1;
        if (focused >= 0 && focused < count - 1) {
          this.#rustView.focusStickyLine(focused + 1);
        }
        return true;
      }
      case 'editor.action.selectPreviousStickyScrollLine': {
        const focused = this.#rustView?.focusedStickyLine() ?? -1;
        if (focused > 0) this.#rustView.focusStickyLine(focused - 1);
        return true;
      }
      case 'editor.action.goToFocusedStickyScrollLine': {
        const focused = this.#rustView?.focusedStickyLine() ?? -1;
        if (focused >= 0 && state) {
          const line = state.startLineNumbers[focused];
          this.revealLine(line);
          this.setPosition({ lineNumber: line, column: 1 }, 'keyboard');
          this.focus();
        }
        return true;
      }
      case 'editor.action.selectEditor':
        this.focus();
        return true;
      default:
        return false;
    }
  }

  // The model text as one string for the misc core scans (bracket
  // matching, unicode highlighting, ...): an array of per-line
  // strings costs over 100ms of decoding on a 50k-line file.
  #miscText() {
    return this.#model.getValue();
  }

  #miscInput(extra = {}) {
    return {
      languageId: this.#model.getLanguageId(),
      text: this.#miscText(),
      selections: this.getSelections().map((s) => ({
        selectionStartLineNumber: s.selectionStartLineNumber,
        selectionStartColumn: s.selectionStartColumn,
        positionLineNumber: s.positionLineNumber,
        positionColumn: s.positionColumn,
      })),
      ...extra,
    };
  }

  /** Comment/string token ranges, so brackets inside them do not
   * pair (Monaco's bracket tree). Only lines containing a bracket
   * character are tokenized. */
  #tokenSkipRanges() {
    const model = this.#model;
    const ranges = [];
    if (!model) return ranges;
    const bracketChars = /[\(\)\[\]\{\}<>]/;
    for (let line = 1; line <= model.getLineCount(); line++) {
      if (!bracketChars.test(model.getLineContent(line))) continue;
      const raw = model.core.currentEncodedLineTokens(line);
      if (!raw?.length) continue;
      let start = 0;
      for (let i = 0; i + 1 < raw.length; i += 2) {
        const end = raw[i];
        const type = (raw[i + 1] >> 8) & 3;
        if (type === 1 || type === 2) {
          ranges.push([line, start + 1, end + 1]);
        }
        start = end;
      }
    }
    return ranges;
  }

  #applyMiscEdits(source, result) {
    if (!result.edits.length) return false;
    this.pushUndoStop();
    const selections = result.selections.map((s) => new Selection(
      s.selectionStartLineNumber, s.selectionStartColumn,
      s.positionLineNumber, s.positionColumn));
    this.executeEdits(source, result.edits.map((e) => ({
      range: Range.lift(e), text: e.text,
    })), () => selections);
    this.pushUndoStop();
    return true;
  }

  #commentCommand(id) {
    if (!this.#model || this.#options.readOnly) return false;
    const comments = this.#options.comments ?? {};
    const common = {
      insertSpace: comments.insertSpace ?? true,
      ignoreEmptyLines: comments.ignoreEmptyLines ?? true,
      indentSize: this.#model.getOptions().indentSize ?? 4,
    };
    if (id === 'editor.action.blockComment') {
      return this.#applyMiscEdits(id, miscBlockComment(this.#miscInput(common)));
    }
    const type = id === 'editor.action.addCommentLine' ? 1
      : id === 'editor.action.removeCommentLine' ? 2 : 0;
    return this.#applyMiscEdits(id,
      miscCommentLine(this.#miscInput({ ...common, type })));
  }

  #bracketInfo(position) {
    // On the model in core: sending the whole text and every
    // comment/string skip range through JSON made each bracket-match
    // update on a large file cost hundreds of milliseconds.
    return this.#model.core.bracketInfo(position.lineNumber, position.column);
  }

  #jumpToBracket() {
    if (!this.#model) return;
    const newSelections = this.getSelections().map((selection) => {
      const position = selection.getStartPosition();
      const info = this.#bracketInfo(position);
      let target = null;
      if (info.match) {
        const [open, close] = info.match.map((r) => Range.lift(r));
        if (open.containsPosition(position) && !close.containsPosition(position)) {
          target = close.getStartPosition();
        } else if (close.containsPosition(position)) {
          target = open.getStartPosition();
        }
      } else if (info.enclosing) {
        target = Range.lift(info.enclosing[1]).getStartPosition();
      } else if (info.next) {
        target = Range.lift(info.next).getStartPosition();
      }
      const at = target ?? position;
      return new Selection(at.lineNumber, at.column, at.lineNumber, at.column);
    });
    this.setSelections(newSelections);
    this.revealRange(newSelections[0]);
  }

  #selectToBracket(selectBrackets = true) {
    if (!this.#model) return;
    const newSelections = [];
    for (const selection of this.getSelections()) {
      const position = selection.getStartPosition();
      const info = this.#bracketInfo(position);
      let pair = info.match ?? info.enclosing;
      if (!pair && info.next) {
        pair = this.#bracketInfo(Range.lift(info.next).getStartPosition()).match;
      }
      if (!pair) continue;
      const [open, close] = pair.map((r) => Range.lift(r));
      let from = selectBrackets ? open.getStartPosition() : open.getEndPosition();
      let to = selectBrackets ? close.getEndPosition() : close.getStartPosition();
      if (close.containsPosition(position)) [from, to] = [to, from];
      newSelections.push(new Selection(
        from.lineNumber, from.column, to.lineNumber, to.column));
    }
    if (newSelections.length) {
      this.setSelections(newSelections);
      this.revealRange(newSelections[0]);
    }
  }

  #removeBrackets() {
    if (!this.#model || this.#options.readOnly) return;
    for (const selection of this.getSelections()) {
      const info = this.#bracketInfo(selection.getPosition());
      const pair = info.match ?? info.enclosing;
      if (!pair) continue;
      this.pushUndoStop();
      this.executeEdits('editor.action.removeBrackets',
        pair.map((r) => ({ range: Range.lift(r), text: '' })));
      this.pushUndoStop();
    }
  }

  #scheduleBracketMatch() {
    if (this.#disposed) return;
    clearTimeout(this.#misc.bracketTimer);
    this.#misc.bracketTimer = setTimeout(() => this.#updateBracketMatch(), 50);
  }

  #updateBracketMatch() {
    if (this.#disposed || !this.#model) return;
    const matchBrackets = this.#options.matchBrackets ?? 'always';
    const decorations = [];
    if (matchBrackets !== 'never' && this.hasTextFocus()) {
      for (const selection of this.getSelections().slice(0, 100)) {
        if (!selection.isEmpty()) continue;
        const info = this.#bracketInfo(selection.getStartPosition());
        const pair = info.match
          ?? (matchBrackets === 'always' ? info.enclosing : null);
        if (!pair) continue;
        for (const range of pair) {
          decorations.push({
            range: Range.lift(range),
            options: {
              description: info.match ? 'bracket-match-overview' : 'bracket-match-no-overview',
              className: 'bracket-match',
              inlineClassName: 'bracket-match-inline',
              stickiness: 1,
            },
          });
        }
      }
    }
    this.#misc.bracketDecorationIds = this.deltaDecorations(
      this.#misc.bracketDecorationIds, decorations);
  }

  async #smartSelect(forward) {
    if (!this.#model) return;
    const selections = this.getSelections();
    if (!this.#misc.smartState) {
      const positions = selections.map((s) => s.getPosition());
      const providers = selectionRangeProviders.ordered(this.#model);
      const customRanges = positions.map(() => []);
      await Promise.all(providers.map(async (provider) => {
        try {
          const result = await provider.provideSelectionRanges(
            this.#model, positions, new CancellationTokenSource().token);
          if (Array.isArray(result) && result.length === positions.length) {
            result.forEach((bucket, i) => {
              for (const entry of bucket ?? []) {
                const range = Range.lift(entry.range ?? entry);
                if (range.containsPosition(positions[i])) {
                  customRanges[i].push(range);
                }
              }
            });
          }
        } catch { /* provider errors are reported, not thrown */ }
      }));
      if (!this.#model
        || !this.getSelections().every((s, i) => s.equalsSelection(selections[i]))) {
        return;
      }
      const options = this.#options.smartSelect ?? {};
      const ranges = miscSelectionRanges(this.#miscInput({
        skipRanges: this.#tokenSkipRanges(),
        positions: positions.map((p) => ({
          lineNumber: p.lineNumber, column: p.column,
        })),
        selectSubwords: options.selectSubwords ?? true,
        selectLeadingAndTrailingWhitespace:
          options.selectLeadingAndTrailingWhitespace ?? true,
        customRanges,
        hasCustomProvider: providers.length > 0,
      }));
      this.#misc.smartState = ranges.map((bucket, i) => {
        const filtered = bucket.map((r) => Range.lift(r)).filter((range) =>
          range.containsPosition(selections[i].getStartPosition())
          && range.containsPosition(selections[i].getEndPosition()));
        return { index: 0, ranges: [selections[i], ...filtered] };
      });
    }
    const move = (state) => {
      let index = state.index + (forward ? 1 : -1);
      while (index >= 0 && index < state.ranges.length
        && state.ranges[index].equalsRange(state.ranges[state.index])) {
        index += forward ? 1 : -1;
      }
      if (index < 0 || index >= state.ranges.length) return state;
      return { index, ranges: state.ranges };
    };
    this.#misc.smartState = this.#misc.smartState.map(move);
    const newSelections = this.#misc.smartState.map((state) => {
      const range = state.ranges[state.index];
      return Selection.fromPositions(range.getStartPosition(), range.getEndPosition());
    });
    this.#misc.smartIgnoreSelection = true;
    try {
      this.setSelections(newSelections);
    } finally {
      this.#misc.smartIgnoreSelection = false;
    }
  }

  #markersForNavigation(multiFile) {
    const filter = multiFile ? {} : { resource: this.#model.uri };
    const markers = modelApi.getModelMarkers(filter)
      .filter((m) => [8, 4, 2].includes(m.severity));
    markers.sort((a, b) => String(a.resource).localeCompare(String(b.resource))
      || b.severity - a.severity
      || a.startLineNumber - b.startLineNumber
      || a.startColumn - b.startColumn);
    return markers;
  }

  #markerNavigate(next, multiFile) {
    if (!this.#model) return;
    const markers = this.#markersForNavigation(multiFile);
    const position = this.getPosition();
    const result = miscMarkerMove({
      markers, text: this.#miscText(),
      lineNumber: position.lineNumber, column: position.column,
      fwd: next, nextIdx: this.#misc.markerIndex,
    });
    this.#misc.markerIndex = result.index;
    if (result.index < 0) return;
    const marker = markers[result.index];
    if (String(marker.resource) !== String(this.#model.uri)) {
      // Another file: open through the editor openers, as goto does.
      this.#misc.markerIndex = -1;
      return;
    }
    this.#markerShow(marker, result.index + 1, result.total);
  }

  #markerShowAt(marker) {
    const markers = this.#markersForNavigation(false);
    const index = markers.findIndex((m) =>
      m.startLineNumber === marker.startLineNumber
      && m.startColumn === marker.startColumn
      && m.message === marker.message);
    this.#misc.markerIndex = index;
    if (index >= 0) this.#markerShow(markers[index], index + 1, markers.length);
  }

  #markerShow(marker, index, total) {
    this.#markerClose(false);
    const range = Range.lift(marker);
    const severity = { 8: 'Error', 4: 'Warning', 2: 'Info', 1: 'Hint' }[marker.severity] ?? '';
    const frameColor = {
      8: 'var(--vscode-editorMarkerNavigationError-headerBackground)',
      4: 'var(--vscode-editorMarkerNavigationWarning-headerBackground)',
      2: 'var(--vscode-editorMarkerNavigationInfo-headerBackground)',
    }[marker.severity] ?? 'var(--vscode-editorMarkerNavigationInfo-headerBackground)';
    const messageLines = String(marker.message ?? '').split('\n').length;
    const state = {
      marker, index, total, stale: false, navigating: true, zone: null,
    };
    this.#misc.markerState = state;
    this.#misc.markerWidget = { marker };
    state.zone = this.#zoneWidget({
      showArrow: true, showFrame: true, isAccessible: true,
      frameWidth: 1, frameColor, arrowColor: frameColor,
      keepEditorSelection: true,
    }, () => this.#gotoSyncWidget());
    state.zone.show(range, 3 + Math.min(17, messageLines));
    this.setSelection(new Selection(range.startLineNumber, range.startColumn,
      range.startLineNumber, range.startColumn));
    this.revealRangeInCenterIfOutsideViewport(range);
    state.navigating = false;
    this.#gotoSyncWidget();
  }

  #markerClose(focusEditor = true) {
    const state = this.#misc?.markerState;
    if (state) {
      this.#misc.markerState = null;
      this.#misc.markerWidget = null;
      state.zone?.dispose();
      this.#gotoSyncWidget();
    }
    if (focusEditor) this.focus();
  }

  /** The marker navigation widget sync (`MarkerNavigationWidget`
   * extends `PeekViewWidget`). */
  #markerSyncData(rootRect) {
    const state = this.#misc?.markerState;
    if (!state) return { visible: false };
    const marker = state.marker;
    const severity = { 8: 'Error', 4: 'Warning', 2: 'Info', 1: 'Hint' }[marker.severity] ?? '';
    const basename = String(marker.resource?.path ?? marker.resource ?? '')
      .split('/').pop() || 'untitled';
    const lineContent = this.#model
      && marker.startLineNumber <= this.#model.getLineCount()
      ? this.#model.getLineContent(marker.startLineNumber) : '';
    const code = marker.code;
    const zone = state.zone;
    if (zone) zone.layout();
    return {
      visible: true,
      stale: state.stale,
      title: basename,
      detail: `${state.index} of ${state.total} `
        + (state.total === 1 ? 'problem' : 'problems'),
      severity,
      iconClass: { 8: 'codicon codicon-error', 4: 'codicon codicon-warning',
        2: 'codicon codicon-info' }[marker.severity]
        ?? 'codicon codicon-lightbulb',
      headerBackground: {
        8: 'var(--vscode-editorMarkerNavigationError-headerBackground)',
        4: 'var(--vscode-editorMarkerNavigationWarning-headerBackground)',
        2: 'var(--vscode-editorMarkerNavigationInfo-headerBackground)',
      }[marker.severity]
        ?? 'var(--vscode-editorMarkerNavigationInfo-headerBackground)',
      background: {
        8: 'var(--vscode-editorMarkerNavigationError-background)',
        4: 'var(--vscode-editorMarkerNavigationWarning-background)',
        2: 'var(--vscode-editorMarkerNavigationInfo-background)',
      }[marker.severity]
        ?? 'var(--vscode-editorMarkerNavigationInfo-background)',
      message: String(marker.message ?? ''),
      ariaLabel: `${lineContent}, ${severity}: ${marker.message} at `
        + `${marker.startLineNumber}:${marker.startColumn}. `,
      source: marker.source ?? '',
      codeValue: code ? (typeof code === 'string' ? code : code.value) : '',
      codeHref: code && typeof code !== 'string'
        ? code.target.toString(true) : '',
      related: (marker.relatedInformation ?? []).map((related) => ({
        label: `${String(related.resource?.path ?? related.resource ?? '')
          .split('/').pop()}(${related.startLineNumber}, ${related.startColumn}): `,
        title: String(related.resource ?? ''),
        message: related.message,
      })),
      top: zone?.visible ? zone.top : 0,
      left: 0,
      width: Math.max(0, rootRect.width - 14),
      height: zone ? zone.height : 0,
      containerTop: zone ? zone.containerTop : 7,
      containerHeight: zone ? zone.containerHeight : 0,
      lineHeight: this.#lineHeight(),
      fontSize: this.#options.fontSize || 14,
    };
  }

  #inPlaceReplace(source, up) {
    if (!this.#model || this.#options.readOnly) return undefined;
    const selection = this.getSelection();
    if (!selection || selection.startLineNumber !== selection.endLineNumber) {
      return undefined;
    }
    const state = new EditorState(this, 1 | 4);
    // `$navigateValueSet`: an empty selection widens by one
    // column, then the selection text, then the word at its start.
    let range = selection;
    if (range.startColumn === range.endColumn) {
      range = new Range(range.startLineNumber, range.startColumn,
        range.endLineNumber, range.endColumn + 1);
    }
    const text1 = this.#model.getValueInRange(range);
    const wordRange = this.#model.getWordAtPosition({
      lineNumber: range.startLineNumber, column: range.startColumn,
    });
    if (!wordRange) return undefined;
    const word = new Range(range.startLineNumber, wordRange.startColumn,
      range.startLineNumber, wordRange.endColumn);
    const text2 = this.#model.getValueInRange(word);
    const result = miscNavigateValueSet({ text1, text2, up });
    if (!result?.value) return undefined;
    if (!state.validate(this)) return undefined;
    const editRange = result.which === 1 ? range : word;
    const highlightRange = new Range(editRange.startLineNumber,
      editRange.startColumn, editRange.endLineNumber,
      editRange.startColumn + result.value.length);
    const diff = result.value.length
      - (selection.endColumn - selection.startColumn);
    let modified = selection;
    if (diff > 1) {
      modified = new Selection(selection.startLineNumber,
        selection.startColumn, selection.endLineNumber,
        selection.endColumn + diff - 1);
    }
    // `InPlaceReplaceCommand.computeCursorState` over the
    // possibly extended selection.
    const newSelection = !modified.isEmpty()
      ? new Selection(editRange.endLineNumber,
        editRange.startColumn, editRange.endLineNumber,
        editRange.startColumn + result.value.length)
      : new Selection(editRange.endLineNumber,
        Math.min(modified.positionColumn,
          editRange.startColumn + result.value.length),
        editRange.endLineNumber,
        Math.min(modified.positionColumn,
          editRange.startColumn + result.value.length));
    this.pushUndoStop();
    this.executeEdits(source, [{ range: editRange, text: result.value }], () => [
      newSelection,
    ]);
    this.pushUndoStop();
    this.#misc.inPlaceDecorationIds = this.deltaDecorations(
      this.#misc.inPlaceDecorationIds, [{
        range: highlightRange,
        options: { description: 'in-place-replace', className: 'valueSetReplacement' },
      }]);
    setTimeout(() => {
      if (!this.#disposed) {
        this.#misc.inPlaceDecorationIds = this.deltaDecorations(
          this.#misc.inPlaceDecorationIds, []);
      }
    }, 350);
    return undefined;
  }

  fontZoomChanged() {
    if (this.#disposed) return;
    this.#render(true);
  }

  #fontZoom(id) {
    if (id === 'editor.action.fontZoomIn') EditorZoom.setZoomLevel(EditorZoom.getZoomLevel() + 1);
    else if (id === 'editor.action.fontZoomOut') EditorZoom.setZoomLevel(EditorZoom.getZoomLevel() - 1);
    else EditorZoom.setZoomLevel(0);
    return EditorZoom.getZoomLevel();
  }

  #showMessage(message, position) {
    if (!position) return;
    const text = typeof message === 'string' ? message : message.value ?? '';
    ariaAlert(text);
    this.#closeMessage();
    const node = document.createElement('div');
    node.className = 'monaco-editor-overlaymessage fadeIn';
    node.style.marginLeft = '-6px';
    const anchorTop = document.createElement('div');
    anchorTop.className = 'anchor top';
    const body = document.createElement('div');
    body.className = 'message';
    body.textContent = text;
    const anchorBottom = document.createElement('div');
    anchorBottom.className = 'anchor below';
    node.append(anchorTop, body, anchorBottom);
    const widget = {
      getId: () => 'messageoverlay',
      getDomNode: () => node,
      getPosition: () => ({
        position, preference: [1, 2], positionAffinity: 1,
      }),
    };
    this.#misc.messageWidget = widget;
    this.addContentWidget(widget);
  }

  #closeMessage() {
    if (this.#misc.messageWidget) {
      this.removeContentWidget(this.#misc.messageWidget);
      this.#misc.messageWidget = null;
    }
  }

  #syncPlaceholder() {
    if (this.#disposed) return;
    const placeholder = this.#options.placeholder;
    const empty = !this.#model || this.#model.getValueLength() === 0;
    if (!placeholder) {
      this.#misc.placeholderNode?.remove();
      this.#misc.placeholderNode = null;
      return;
    }
    let node = this.#misc.placeholderNode;
    if (!node) {
      node = document.createElement('div');
      node.className = 'editorPlaceholder';
      node.style.position = 'absolute';
      node.style.pointerEvents = 'none';
      this.#root.append(node);
      this.#misc.placeholderNode = node;
    }
    const layout = this.getLayoutInfo();
    node.textContent = empty ? placeholder : '';
    node.style.display = 'block';
    node.style.left = `${layout.contentLeft}px`;
    node.style.width = `${layout.contentWidth - (layout.verticalScrollbarWidth ?? 0)}px`;
    node.style.top = '0px';
    node.style.fontFamily = this.#options.fontFamily;
    node.style.fontSize = `${this.#options.fontSize || 14}px`;
    node.style.lineHeight = `${this.#lineHeight()}px`;
  }

  #syncUnicodeHighlights() {
    // Monaco's highlighter runs on a 250ms scheduler.
    clearTimeout(this.#misc.unicodeTimer);
    this.#misc.unicodeTimer = setTimeout(() => this.#updateUnicodeHighlights(), 250);
  }

  #unicodeOptions() {
    const options = this.getOption('unicodeHighlighting');
    // The standalone workspace is trusted.
    const resolve = (value) => value === 'inUntrustedWorkspace' ? false : value;
    return {
      nonBasicASCII: resolve(options.nonBasicASCII),
      invisibleCharacters: options.invisibleCharacters,
      ambiguousCharacters: options.ambiguousCharacters,
      includeComments: resolve(options.includeComments),
      includeStrings: resolve(options.includeStrings),
      allowedCharacters: options.allowedCharacters ?? {},
      allowedLocales: Object.keys(options.allowedLocales ?? {})
        .filter((locale) => options.allowedLocales[locale])
        .map((locale) => locale === '_os'
          ? Intl.NumberFormat().resolvedOptions().locale
          : locale === '_vscode' ? 'en' : locale),
    };
  }

  #updateUnicodeHighlights() {
    if (this.#disposed || !this.#model) return;
    const options = this.#unicodeOptions();
    if (!options.nonBasicASCII && !options.ambiguousCharacters
      && !options.invisibleCharacters) {
      this.#misc.unicodeDecorationIds = this.deltaDecorations(
        this.#misc.unicodeDecorationIds, []);
      this.#misc.unicodeInfo.clear();
      this.#unicodeBannerHide();
      return;
    }
    const info = miscUnicodeHighlights({
      text: this.#miscText(),
      options: {
        invisibleCharacters: options.invisibleCharacters,
        ambiguousCharacters: options.ambiguousCharacters,
        nonBasicASCII: options.nonBasicASCII,
        allowedCharacters: options.allowedCharacters,
        allowedLocales: options.allowedLocales,
      },
    });
    this.#unicodeBannerUpdate(info);
    // Don't show decorations if there are too many; the banner
    // shows instead.
    const highlights = info.hasMore ? [] : info.ranges;
    const decorations = highlights.map((h) => ({
      range: Range.lift(h.range),
      options: {
        description: 'unicode-highlight',
        stickiness: 1,
        className: 'unicode-highlight',
        showIfCollapsed: true,
        hideInCommentTokens: !options.includeComments,
        hideInStringTokens: !options.includeStrings,
      },
    }));
    this.#misc.unicodeDecorationIds = this.deltaDecorations(
      this.#misc.unicodeDecorationIds, decorations);
    this.#misc.unicodeInfo = new Map(
      this.#misc.unicodeDecorationIds.map((id, i) => [id, highlights[i]]));
  }

  /** The many-characters banner (`_updateState` + BannerController). */
  #unicodeBannerUpdate(info) {
    if (!info.hasMore || this.#misc.unicodeBannerClosed) {
      if (!info.hasMore) this.#unicodeBannerHide();
      return;
    }
    const max = Math.max(info.ambiguousCharacterCount,
      info.nonBasicAsciiCharacterCount, info.invisibleCharacterCount);
    let message;
    let label;
    if (info.nonBasicAsciiCharacterCount >= max) {
      message = 'This document contains many non-basic ASCII unicode characters';
      label = 'Disable Non ASCII Highlight';
    } else if (info.ambiguousCharacterCount >= max) {
      message = 'This document contains many ambiguous unicode characters';
      label = 'Disable Ambiguous Highlight';
    } else {
      message = 'This document contains many invisible unicode characters';
      label = 'Disable Invisible Highlight';
    }
    if (this.#misc.unicodeBanner?.message === message) return;
    this.#unicodeBannerHide();
    const banner = document.createElement('div');
    banner.className = 'editor-banner';
    banner.tabIndex = 0;
    banner.setAttribute('aria-label', message);
    banner.style.cssText = 'position:absolute;top:0;left:0;right:0;z-index:30;'
      + 'display:flex;overflow:visible;height:26px;'
      + 'background:var(--vscode-banner-background,#04395e);'
      + 'color:var(--vscode-banner-foreground,#fff);';
    const icon = document.createElement('div');
    icon.className = 'icon-container';
    icon.setAttribute('aria-hidden', 'true');
    const iconGlyph = document.createElement('div');
    iconGlyph.className = 'codicon codicon-warning';
    icon.append(iconGlyph);
    const messageContainer = document.createElement('div');
    messageContainer.className = 'message-container';
    messageContainer.setAttribute('aria-hidden', 'true');
    const messageSpan = document.createElement('span');
    messageSpan.textContent = message;
    messageContainer.append(messageSpan);
    const actions = document.createElement('div');
    actions.className = 'message-actions-container';
    const link = document.createElement('a');
    link.className = 'monaco-link';
    link.textContent = label;
    actions.append(link);
    const actionContainer = document.createElement('div');
    actionContainer.className = 'action-container';
    const close = document.createElement('a');
    close.className = 'action-label codicon codicon-close';
    close.title = 'Close Banner';
    close.style.cursor = 'pointer';
    close.addEventListener('click', () => {
      this.#misc.unicodeBannerClosed = true;
      this.#unicodeBannerHide();
    });
    actionContainer.append(close);
    banner.append(icon, messageContainer, actions, actionContainer);
    this.#root.append(banner);
    this.#misc.unicodeBanner = { element: banner, message };
    this.#zoneLayoutCache = null;
    this.#render();
  }

  #unicodeBannerHide() {
    if (!this.#misc.unicodeBanner) return;
    this.#misc.unicodeBanner.element.remove();
    this.#misc.unicodeBanner = null;
    this.#zoneLayoutCache = null;
    this.#render();
  }

  /** `ShowExcludeOptions`: the Adjust settings quick pick. The
   * configuration writes have no standalone editor surface, so
   * choosing an option changes nothing here, as in Monaco. */
  #unicodeShowExcludeOptions(args) {
    if (!args) return;
    const { codePoint, reason, inString, inComment } = args;
    const char = String.fromCodePoint(codePoint);
    const hex = `U+${codePoint.toString(16).padStart(4, '0')}`;
    const items = [];
    if (reason?.kind === 0) {
      for (const locale of reason.notAmbiguousInLocales ?? []) {
        items.push({
          label: `Allow unicode characters that are more common in the language "${locale}".`,
        });
      }
    }
    items.push({
      label: reason?.kind === 1
        ? `Exclude ${hex} (invisible character) from being highlighted`
        : `Exclude ${hex} "${char}" from being highlighted`,
    });
    if (inComment) {
      items.push({ label: 'Disable highlighting of characters in comments' });
    } else if (inString) {
      items.push({ label: 'Disable highlighting of characters in strings' });
    }
    items.push({
      label: reason?.kind === 0
        ? 'Disable highlighting of ambiguous characters'
        : reason?.kind === 1
          ? 'Disable highlighting of invisible characters'
          : 'Disable highlighting of non basic ASCII characters',
    });
    this.#quickPick(items, {
      placeholder: 'Configure Unicode Highlight Options',
      onAccept: () => {},
    });
  }

  #runMiscCommand(id, payload) {
    switch (id) {
      case 'editor.action.commentLine':
      case 'editor.action.addCommentLine':
      case 'editor.action.removeCommentLine':
      case 'editor.action.blockComment':
        return this.#commentCommand(id);
      case 'editor.action.jumpToBracket': return this.#jumpToBracket();
      case 'editor.action.selectToBracket':
        return this.#selectToBracket(payload?.selectBrackets !== false);
      case 'editor.action.removeBrackets': return this.#removeBrackets();
      case 'editor.action.smartSelect.expand':
      case 'editor.action.smartSelect.grow':
        return this.#smartSelect(true);
      case 'editor.action.smartSelect.shrink':
        return this.#smartSelect(false);
      case 'editor.action.marker.next': return this.#markerNavigate(true, false);
      case 'editor.action.marker.prev': return this.#markerNavigate(false, false);
      case 'editor.action.marker.nextInFiles':
        return this.#markerNavigate(true, true);
      case 'editor.action.marker.prevInFiles':
        return this.#markerNavigate(false, true);
      case 'editor.action.inPlaceReplace.up':
        return this.#inPlaceReplace(id, false);
      case 'editor.action.inPlaceReplace.down':
        return this.#inPlaceReplace(id, true);
      case 'editor.action.fontZoomIn':
      case 'editor.action.fontZoomOut':
      case 'editor.action.fontZoomReset':
        return this.#fontZoom(id);
      case 'editor.action.toggleTabFocusMode': {
        tabFocus.enabled = !tabFocus.enabled;
        this.updateOptions({ tabFocusMode: tabFocus.enabled });
        ariaAlert(tabFocus.enabled
          ? 'Pressing Tab will now move focus to the next focusable element'
          : 'Pressing Tab will now insert the tab character');
        return tabFocus.enabled;
      }
      case 'editor.action.unicodeHighlight.showExcludeOptions':
        return this.#unicodeShowExcludeOptions(payload);
      case 'leaveEditorMessage': return this.#closeMessage();
      case 'jumpToNextSnippetPlaceholder': return this.#snippetMove(1);
      case 'jumpToPrevSnippetPlaceholder': return this.#snippetMove(-1);
      case 'leaveSnippet': return this.#snippetCancel(true);
      case 'acceptSnippet':
        while (this.#snippet && this.#snippetMove(1)) { /* until the end */ }
        return undefined;
      default: return undefined;
    }
  }

  /** Keybindings of the small contribs, before the generic handlers. */
  #miscKey(e) {
    const mod = IS_MAC ? e.meta : e.ctrl;
    if (e.code === 'F8' && !mod) {
      if (e.alt && e.shift) this.trigger('keyboard', 'editor.action.marker.prev');
      else if (e.alt) this.trigger('keyboard', 'editor.action.marker.next');
      else if (e.shift) this.trigger('keyboard', 'editor.action.marker.prevInFiles');
      else this.trigger('keyboard', 'editor.action.marker.nextInFiles');
      return true;
    }
    if (mod && e.shift && !e.alt && e.code === 'Backslash') {
      this.trigger('keyboard', 'editor.action.jumpToBracket');
      return true;
    }
    if (mod && e.alt && !e.shift && e.code === 'Backspace') {
      this.trigger('keyboard', 'editor.action.removeBrackets');
      return true;
    }
    if (e.alt && e.shift && !mod
      && (e.code === 'ArrowRight' || e.code === 'ArrowLeft')) {
      this.trigger('keyboard', e.code === 'ArrowRight'
        ? 'editor.action.smartSelect.expand'
        : 'editor.action.smartSelect.shrink');
      return true;
    }
    if (mod && e.shift && !e.alt && e.code === 'Comma') {
      this.trigger('keyboard', 'editor.action.inPlaceReplace.up');
      return true;
    }
    if (mod && e.shift && !e.alt && e.code === 'Period') {
      this.trigger('keyboard', 'editor.action.inPlaceReplace.down');
      return true;
    }
    if (!IS_LINUX && e.alt && e.shift && !mod && e.code === 'KeyA') {
      this.trigger('keyboard', 'editor.action.blockComment');
      return true;
    }
    if (IS_LINUX && mod && e.shift && !e.alt && e.code === 'KeyA') {
      this.trigger('keyboard', 'editor.action.blockComment');
      return true;
    }
    if (mod && !e.shift && !e.alt && e.code === 'KeyM' && !IS_MAC) {
      this.trigger('keyboard', 'editor.action.toggleTabFocusMode');
      return true;
    }
    if (this.#misc.messageWidget && e.key === 'Escape' && !mod && !e.alt) {
      this.#closeMessage();
      return true;
    }
    if (this.#misc.markerWidget && e.key === 'Escape' && !mod && !e.alt) {
      this.#markerClose();
      return true;
    }
    return false;
  }


  #registerInline() {
    this.#inline = {
      active: false,
      items: [], // normalised items of the last fetch
      lists: [], // {entry, result, items, disposed}
      index: 0,
      selectedId: null,
      lastTriggerKind: undefined,
      suppressSuggestions: undefined,
      commands: [],
      ghost: null, // {line, parts, item, suggestItem, additionalLines}
      decorationIds: [],
      widgetCreated: false,
      seq: 0,
      tokenSource: null,
      fetchPromise: null,
      shownItem: null,
      sessionColumn: null,
      sessionLine: null,
      acceptingPartially: false,
      suggestFetchKey: null,
      editItem: null, // the shown inline edit / jump / hint item
      editPlan: null,
      jumpedToId: null,
      inAcceptFlow: false,
      menuOpen: false,
      hoverToolbar: false,
      editDecorationIds: [],
    };
    for (const [id, label, keybindings] of INLINE_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        precondition: id === 'editor.action.inlineSuggest.trigger'
          ? 'editorWritable'
          : id === 'editor.action.inlineSuggest.toggleShowCollapsed'
            ? undefined : 'inlineSuggestionVisible',
        run: (_editor, args) => this.#runInlineCommand(id, args),
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.inlineCompletionsController', {
      getId: () => 'editor.contrib.inlineCompletionsController',
      get model() { return editor.#inlineModel(); },
      reject: () => editor.#inlineStop('explicitCancel'),
      jump: () => editor.#runInlineCommand('editor.action.inlineSuggest.jump'),
      shouldShowHoverAt: (range) => {
        const ghost = editor.#inline.ghost;
        return !!ghost && ghost.parts.some((part) => range.containsPosition(
          new Position(ghost.line, part.column)));
      },
      dispose: () => {},
    });
    this.#emitters.content.event((e) => this.#inlineContentChanged(e));
    this.#emitters.selection.event((e) => this.#inlineSelectionChanged(e));
    this.#emitters.blur.event(() => {
      setTimeout(() => {
        if (this.#disposed || this.#root.contains(document.activeElement)) return;
        if (!this.#inlineOptions().keepOnBlur) this.#inlineStop('automatic');
      }, 0);
    });
  }

  /** The model shape the contribution exposes internally. */
  #inlineModel() {
    const editor = this;
    return {
      get state() {
        const ghost = editor.#inline.ghost;
        if (ghost) return { kind: 'ghostText', primaryGhostText: ghost };
        const editItem = editor.#inline.editItem;
        return editItem ? { kind: 'inlineEdit', inlineSuggestion: editItem }
          : undefined;
      },
      trigger: () => editor.#inlineTrigger({}),
      triggerExplicitly: () => editor.#inlineTrigger({ explicit: true }),
      stop: (reason) => editor.#inlineStop(reason ?? 'automatic'),
      next: () => editor.#inlineDelta(1),
      previous: () => editor.#inlineDelta(-1),
      accept: () => editor.#inlineAccept(false),
      acceptNextWord: () => editor.#inlineAcceptNext('word'),
      acceptNextLine: () => editor.#inlineAcceptNext('line'),
    };
  }

  #inlineOptions() {
    return inlineSuggestValidateOptions(this.#options.inlineSuggest ?? null);
  }

  #inlineProvidersFor(model) {
    return inlineProviders.orderedEntries(model)
      .filter(({ score }) => score > 0)
      .map(({ entry }) => entry);
  }

  inlineProviderChanged(entry, changeHint) {
    if (this.#disposed || !this.#model) return;
    if (!this.#inlineOptions().enabled) return;
    if (!selectorMatches(entry.selector, this.#model)) return;
    if (!this.hasTextFocus()) return;
    const current = this.#inline.ghost?.item;
    if (current && current.entry !== entry) return;
    if (this.#inlineOptions().triggerCommandOnProviderChange) {
      void this.#inlineFetch({ explicit: false, onlyInlineEdits: true });
    } else {
      void this.#inlineFetch({
        explicit: false, providerEntry: entry,
        changeHint: changeHint ?? undefined,
      });
    }
  }

  inlineProviderDisposed(_entry) {
    // Unregistering a provider does not hide a shown suggestion;
    // it only stops future fetches from asking it.
  }

  #inlineDetach() {
    const state = this.#inline;
    if (!state) return;
    state.seq++;
    state.tokenSource?.cancel();
    this.#inlineDisposeLists(state.lists, { kind: 'other' });
    state.lists = [];
    state.items = [];
    state.active = false;
    state.ghost = null;
    state.editItem = null;
    state.editPlan = null;
    state.decorationIds = [];
    state.editDecorationIds = [];
    state.shownItem = null;
    if (state.widgetCreated && this.#rustView) {
      this.#rustView.updateInlineWidget(JSON.stringify({}));
    }
  }

  /** `disposeInlineCompletions` + end-of-life for a list's items. */
  #inlineDisposeLists(lists, reason) {
    for (const list of lists) {
      if (list.disposed) continue;
      list.disposed = true;
      for (const item of list.items) this.#inlineReportEndOfLife(item);
      try {
        list.entry.provider.disposeInlineCompletions?.(list.result, reason);
      } catch { /* provider errors are reported, not thrown */ }
    }
  }

  #inlineReportEndOfLife(item, reason) {
    if (item.endOfLifeReported) return;
    item.endOfLifeReported = true;
    let finalReason = reason ?? item.endOfLifeReason
      ?? { kind: 2, userTypingDisagreed: false, supersededBy: undefined };
    if (finalReason.kind === 1 && !item.shown) {
      finalReason = { kind: 2, userTypingDisagreed: false, supersededBy: undefined };
    }
    const provider = item.entry.provider;
    try {
      if (finalReason.kind === 1) {
        provider.handleRejection?.(item.list.result, item.source);
      }
      // `InlineSuggestData.reportEndOfLife`'s summary, field for
      // field. Timings are measured; `typingInterval` and the
      // performance markers are approximated (recorded gap), and
      // `availableProviders` is empty standalone, where providers
      // carry no provider id.
      const info = item.requestInfo ?? {};
      const telemetry = item.telemetry ?? {};
      const shownDuration = item.shownDuration
        + (item.shownAt ? Date.now() - item.shownAt : 0);
      provider.handleEndOfLifetime?.(item.list.result, item.source, finalReason, {
        requestUuid: item.requestUuid,
        correlationId: item.source.correlationId,
        selectedSuggestionInfo: !!info.selectedSuggestionInfo,
        partiallyAccepted: item.partialCount,
        partiallyAcceptedCountSinceOriginal: item.partialCount,
        partiallyAcceptedRatioSinceOriginal: item.partialRatio,
        partiallyAcceptedCharactersSinceOriginal: item.partialCharacters,
        shown: item.shown,
        shownDuration,
        shownDurationUncollapsed: shownDuration,
        editKind: item.editKind ?? undefined,
        preceeded: false,
        timeUntilShown: item.shownAt && info.startTime
          ? item.shownAt - info.startTime : undefined,
        timeUntilActuallyShown: item.shownAt && info.startTime
          ? item.shownAt - info.startTime : undefined,
        timeUntilProviderRequest: info.providerStartTime && info.startTime
          ? info.providerStartTime - info.startTime : 0,
        timeUntilProviderResponse: info.providerEndTime && info.startTime
          ? info.providerEndTime - info.startTime : 0,
        editorType: 'textEditor',
        languageId: info.languageId ?? this.#model?.getLanguageId() ?? '',
        requestReason: item.explicit ? 'explicit' : '',
        viewKind: item.shown ? 'ghostText' : undefined,
        notShownReason: undefined,
        performanceMarkers: JSON.stringify(
          ['providerReturned', 'itemCreated', 'providersResolved',
            'renameProcessed', 'minShowDelayPassed', 'activeSuggestion',
            ...(item.shown ? ['shown'] : [])]
            .map((name) => ({ [name]: 0 }))),
        renameCreated: undefined,
        renameDuration: undefined,
        renameTimedOut: undefined,
        renameDroppedOtherEdits: undefined,
        renameDroppedRenameEdits: undefined,
        typingInterval: 0,
        typingIntervalCharacterCount: 0,
        skuPlan: undefined,
        skuType: undefined,
        availableProviders: '',
        cursorColumnDistance: telemetry.cursorColumnDistance,
        cursorLineDistance: telemetry.cursorLineDistance,
        lineCountOriginal: telemetry.lineCountOriginal,
        lineCountModified: telemetry.lineCountModified,
        characterCountOriginal: telemetry.characterCountOriginal,
        characterCountModified: telemetry.characterCountModified,
        disjointReplacements: telemetry.disjointReplacements,
        sameShapeReplacements: telemetry.sameShapeReplacements ?? undefined,
        longDistanceHintVisible: undefined,
        longDistanceHintDistance: undefined,
        isForAnotherDocument: undefined,
      });
    } catch { /* provider errors are reported, not thrown */ }
  }

  /** `trigger` / `triggerExplicitly` of the model. */
  #inlineTrigger(options = {}) {
    if (options.explicit) this.#inline.inAcceptFlow = true;
    if (!this.#model || this.#options.readOnly) return Promise.resolve(false);
    if (!options.explicit && !this.#inlineOptions().enabled) {
      return Promise.resolve(false);
    }
    this.#inline.active = true;
    return this.#inlineFetch(options);
  }

  /** Automatic triggering on type/paste/delete/tab/accept. */
  #inlineTriggerAutomatic(noDelay = false) {
    if (!this.#model || this.#options.readOnly) return;
    if (!this.#inlineOptions().enabled) return;
    if (!this.hasTextFocus()) return;
    if (this.#inlineProvidersFor(this.#model).length === 0) return;
    void this.#inlineTrigger({ noDelay });
  }

  /** The debounced fetch (`InlineCompletionsSource.fetch`). */
  async #inlineFetch(options = {}) {
    const state = this.#inline;
    const model = this.#model;
    if (!model) return false;
    const explicit = !!options.explicit;
    let entries = options.providerEntry
      ? [options.providerEntry] : this.#inlineProvidersFor(model);
    // `getAvailableProviders`: excludesGroupIds, and the suppressed
    // groups of `experimental.suppressInlineSuggestions`.
    const suppressed = new Set(
      this.#inlineOptions().experimental.suppressInlineSuggestions.split(','));
    entries = entries.filter((entry) => !(entry.provider.groupId
      && suppressed.has(entry.provider.groupId)));
    const excluded = new Set();
    for (const entry of entries) {
      for (const groupId of entry.provider.excludesGroupIds ?? []) excluded.add(groupId);
    }
    entries = entries.filter((entry) => !(entry.provider.groupId
      && excluded.has(entry.provider.groupId)));
    if (entries.length === 0) {
      if (!options.providerEntry) {
        this.#inlineDisposeLists(state.lists, { kind: 'other' });
        state.lists = [];
        state.items = [];
        state.suppressSuggestions = undefined;
        state.commands = [];
        this.#inlineUpdateGhost();
      }
      return false;
    }
    const fetchKey = {
      version: model.getVersionId(),
      line: this.getPosition().lineNumber,
      column: this.getPosition().column,
      explicit,
      selected: options.selectedSuggestionInfo
        ? `${options.selectedSuggestionInfo.range.startLineNumber},`
          + `${options.selectedSuggestionInfo.range.startColumn}-`
          + `${options.selectedSuggestionInfo.range.endColumn}:`
          + `${options.selectedSuggestionInfo.text}:`
          + `${options.selectedSuggestionInfo.completionKind}`
        : '',
    };
    // `UpdateRequest.satisfies`: a fetch at the same position and
    // version is reused unless an explicit fetch follows an
    // automatic one. This is why a provider change at an unchanged
    // cursor does not refetch.
    const last = state.lastFetchKey;
    if (last && last.version === fetchKey.version
      && last.line === fetchKey.line && last.column === fetchKey.column
      && last.selected === fetchKey.selected
      && (!explicit || last.explicit)) {
      return !!state.ghost;
    }
    this.#inlineFlushPendingDispose();
    const seq = ++state.seq;
    state.tokenSource?.cancel();
    const tokenSource = new CancellationTokenSource();
    state.tokenSource = tokenSource;
    const versionId = model.getVersionId();
    const position = this.getPosition();
    const debounce = Math.max(50,
      ...entries.map((entry) => entry.provider.debounceDelayMs ?? 0));
    if (!explicit && !options.noDelay) {
      await new Promise((resolve) => setTimeout(resolve, debounce));
      if (seq !== state.seq || tokenSource.token.isCancellationRequested
        || this.#model !== model || model.getVersionId() !== versionId) {
        return false;
      }
    }
    const requestUuid = `icr-${crypto.randomUUID()}`;
    const startTime = Date.now();
    const context = {
      triggerKind: explicit ? 1 : 0,
      selectedSuggestionInfo: options.selectedSuggestionInfo,
      includeInlineEdits: this.#inlineOptions().edits.enabled,
      includeInlineCompletions: !options.onlyInlineEdits,
      requestIssuedDateTime: startTime,
      earliestShownDateTime: startTime
        + (explicit ? 0 : this.#inlineOptions().minShowDelay),
      changeHint: options.changeHint,
    };
    const defaultRange = this.#inlineDefaultRange(position);
    // Providers are asked in parallel; results are taken in resolve
    // order, stopping early on the first visible item when automatic
    // (`provideInlineCompletions` + the source's early stop).
    const yieldsTo = (entry) => entries.filter((other) => other !== entry
      && (entry.provider.yieldsToGroupIds ?? []).includes(other.provider.groupId));
    const query = async (entry) => {
      for (const other of yieldsTo(entry)) {
        const otherResult = await getQuery(other);
        if (otherResult?.items.some((item) => item.visibleAtFetch)) return null;
      }
      let result;
      const providerStartTime = Date.now();
      try {
        result = await entry.provider.provideInlineCompletions(
          model, position, context, tokenSource.token);
      } catch {
        return null;
      }
      const providerEndTime = Date.now();
      if (!result || !Array.isArray(result.items)) return null;
      const list = { entry, result, items: [], disposed: false };
      for (const source of result.items) {
        const item = this.#inlineNormalize(source, list, defaultRange, {
          explicit, requestUuid, startTime, providerStartTime, providerEndTime,
          languageId: model.getLanguageId(),
          selectedSuggestionInfo: !!options.selectedSuggestionInfo,
          availableProviders: entries
            .map((e) => e.provider.displayName ?? e.provider.groupId)
            .filter((name) => name !== undefined && name !== null)
            .join(','),
        });
        if (item) list.items.push(item);
      }
      for (const item of list.items) {
        item.visibleAtFetch = this.#inlineItemVisible(item, position);
      }
      return list;
    };
    const results = new Map();
    const getQuery = (entry) => {
      if (!results.has(entry)) results.set(entry, query(entry));
      return results.get(entry);
    };
    for (const entry of entries) getQuery(entry);
    const lists = [];
    let shouldStopEarly = false;
    const pending = new Map(results);
    while (pending.size > 0 && !shouldStopEarly) {
      const [entry, list] = await Promise.race(
        [...pending.entries()].map(async ([e, promise]) => [e, await promise]));
      pending.delete(entry);
      if (!list) continue;
      lists.push(list);
      if (!explicit && list.items.some((item) => item.visibleAtFetch
        && !this.#inlineIsEdit(item))) {
        shouldStopEarly = true;
      }
    }
    // Late results are disposed as not taken.
    for (const promise of pending.values()) {
      void promise.then((list) => {
        if (list) this.#inlineDisposeLists([list], { kind: 'notTaken' });
      });
    }
    const remaining = context.earliestShownDateTime - Date.now();
    if (remaining > 0) {
      await new Promise((resolve) => setTimeout(resolve, remaining));
    }
    if (seq !== state.seq || tokenSource.token.isCancellationRequested
      || this.#model !== model || model.getVersionId() !== versionId
      || this.#disposed) {
      this.#inlineDisposeLists(lists, { kind: 'tokenCancellation' });
      return false;
    }
    state.lastFetchKey = fetchKey;
    const previousLists = state.lists;
    // `createStateWithAppliedResults`: when a visible inline
    // completion exists, inline edits are dropped, and vice versa;
    // duplicates by semantic id keep the first. Lists whose items
    // were not taken are disposed at once (`empty`/`notTaken`).
    const allItems = lists.flatMap((list) => list.items);
    // `includeInlineEdits`/`includeInlineCompletions` filtering and
    // cross-file items, whose target model standalone Monaco cannot
    // resolve (`Model not found`): they are never shown.
    const eligible = allItems.filter((item) => {
      if (item.crossFile) return false;
      if (!context.includeInlineEdits
        && (this.#inlineIsEdit(item) || item.source.showInlineEditMenu)) {
        return false;
      }
      if (!context.includeInlineCompletions
        && !(this.#inlineIsEdit(item) || item.source.showInlineEditMenu)) {
        return false;
      }
      return true;
    });
    const preferInline = eligible.some(
      (item) => !this.#inlineIsEdit(item) && item.visibleAtFetch);
    const seenIds = new Set();
    const taken = eligible.filter((item) => {
      if (preferInline === this.#inlineIsEdit(item)) return false;
      if (seenIds.has(item.id)) return false;
      seenIds.add(item.id);
      return true;
    });
    const takenLists = lists.filter(
      (list) => list.items.some((item) => taken.includes(item)));
    const untakenLists = lists.filter((list) => !takenLists.includes(list));
    state.lists = takenLists;
    state.items = taken;
    state.lastTriggerKind = explicit ? 1 : 0;
    state.suppressSuggestions = takenLists.find(
      (list) => list.result.suppressSuggestions !== undefined)
      ?.result.suppressSuggestions;
    state.commands = takenLists.flatMap((list) => list.result.commands ?? []);
    const visible = this.#inlineVisibleItems();
    const preserved = visible.findIndex((item) => item.id === state.selectedId);
    state.index = preserved >= 0 ? preserved : 0;
    if (visible[state.index]) state.selectedId = visible[state.index].id;
    this.#inlineDisposeLists(previousLists, { kind: 'other' });
    for (const list of untakenLists) {
      if (list.items.length && list.items.every((item) => item.crossFile)) {
        continue;
      }
      this.#inlineDisposeLists([list],
        { kind: list.items.length === 0 ? 'empty' : 'notTaken' });
    }
    this.#inlineUpdateGhost();
    return !!state.ghost || !!state.editItem;
  }

  #inlineDefaultRange(position) {
    const model = this.#model;
    const word = model.getWordAtPosition(position);
    const maxColumn = model.getLineMaxColumn(position.lineNumber);
    return word
      ? new Range(position.lineNumber, word.startColumn, position.lineNumber, maxColumn)
      : new Range(position.lineNumber, position.column, position.lineNumber, maxColumn);
  }

  /** `toInlineSuggestData`: one provider item, normalised. */
  #inlineNormalize(source, list, defaultRange, request) {
    if (!source || typeof source !== 'object') return null;
    const model = this.#model;
    const crossFile = !!(source.uri
      && source.uri.toString() !== model.uri.toString());
    let insertText = '';
    let snippetInfo = null;
    let range = source.range ? Range.lift(source.range) : defaultRange;
    let jumpToPosition = null;
    if (source.jumpToPosition !== undefined) {
      jumpToPosition = {
        lineNumber: source.jumpToPosition.lineNumber,
        column: source.jumpToPosition.column,
      };
      range = new Range(jumpToPosition.lineNumber, jumpToPosition.column,
        jumpToPosition.lineNumber, jumpToPosition.column);
    } else if (source.insertText !== undefined) {
      if (typeof source.insertText === 'string') {
        insertText = source.insertText;
        if (source.completeBracketPairs) {
          const line = model.getLineContent(range.startLineNumber);
          const fixed = inlineFixBrackets(insertText, model.getLanguageId(),
            line.substring(0, range.startColumn - 1));
          const diff = fixed.length - insertText.length;
          insertText = fixed;
          if (diff !== 0) {
            range = new Range(range.startLineNumber, range.startColumn,
              range.endLineNumber, range.endColumn + diff);
          }
        }
      } else if (source.insertText && typeof source.insertText.snippet === 'string') {
        let snippet = source.insertText.snippet;
        if (source.completeBracketPairs) {
          const line = model.getLineContent(range.startLineNumber);
          const fixed = inlineFixBrackets(snippet, model.getLanguageId(),
            line.substring(0, range.startColumn - 1));
          const diff = fixed.length - snippet.length;
          snippet = fixed;
          if (diff !== 0) {
            range = new Range(range.startLineNumber, range.startColumn,
              range.endLineNumber, range.endColumn + diff);
          }
        }
        const expanded = expandSnippet(snippet, {});
        insertText = expanded.text;
        if (expanded.placeholders?.length) {
          snippetInfo = { snippet };
        }
      } else {
        return null;
      }
    } else if (!source.hint) {
      return null;
    }
    return {
      jumpToPosition,
      hintOnly: source.insertText === undefined && !jumpToPosition,
      crossFile,
      source,
      list,
      entry: list.entry,
      edit: {
        startLineNumber: range.startLineNumber,
        startColumn: range.startColumn,
        endLineNumber: range.endLineNumber,
        endColumn: range.endColumn,
        text: insertText,
      },
      snippetInfo,
      additionalTextEdits: source.additionalTextEdits ?? [],
      explicit: request.explicit,
      requestUuid: request.requestUuid,
      requestInfo: request,
      shownAt: null,
      shownDuration: 0,
      telemetry: null,
      id: `${range.startLineNumber},${range.startColumn}-${range.endLineNumber},`
        + `${range.endColumn}:${insertText}`,
      shown: false,
      partialCount: 0,
      partialRatio: 0,
      partialCharacters: 0,
      endOfLifeReported: false,
      endOfLifeReason: null,
    };
  }

  /** `InlineSuggestionItem.create`: an item is an inline edit when
   * it says so, jumps, is hint-only, or targets another file. */
  #inlineIsEdit(item) {
    return !!(item.source.isInlineEdit || item.jumpToPosition
      || item.hintOnly || item.crossFile);
  }

  #inlineItemVisible(item, position = this.getPosition()) {
    const model = this.#model;
    if (!model || !position || this.#inlineIsEdit(item)) return false;
    if (item.source.showRange
      && !Range.lift(item.source.showRange).containsPosition(position)) {
      return false;
    }
    return inlineIsVisible({
      edit: item.edit,
      valueInRange: model.getValueInRange(item.edit, 1),
      cursorLine: position.lineNumber,
      cursorColumn: position.column,
      lineIndentColumn: model.getLineIndentColumn(item.edit.startLineNumber),
    });
  }

  #inlineVisibleItems() {
    return this.#inline.items.filter((item) => this.#inlineItemVisible(item));
  }

  #inlineSelectedItem() {
    const visible = this.#inlineVisibleItems();
    return visible[Math.min(this.#inline.index, visible.length - 1)] ?? null;
  }

  /** The suggest widget's focused item as a single text edit. */
  #inlineSuggestEdit() {
    const item = this.#suggestFocusedItem();
    if (!item || !this.#suggestVisible()) return null;
    const position = this.getPosition();
    const insertMode = this.#suggestOptions().insertMode;
    const overwriteBefore = position.column - item.editStart.column;
    const overwriteAfter = (insertMode === 'replace'
      ? item.editReplaceEnd.column : item.editInsertEnd.column) - position.column;
    let insertText = item.insertText;
    let isSnippetText = false;
    if ((item.insertTextRules ?? 0) & 4) {
      insertText = expandSnippet(insertText, {}).text;
      isSnippetText = true;
    }
    return {
      item,
      edit: {
        startLineNumber: position.lineNumber,
        startColumn: position.column - overwriteBefore,
        endLineNumber: position.lineNumber,
        endColumn: position.column + Math.max(0, overwriteAfter),
        text: insertText,
      },
      isSnippetText,
    };
  }

  /** Recompute the ghost text and its rendering (`state` + view). */
  #inlineUpdateGhost() {
    const state = this.#inline;
    if (!state) return;
    const model = this.#model;
    let ghost = null;
    if (model && !this.#options.readOnly && !this.#disposed
      && this.#composedLength === null
      && !(this.#inlineOptions().suppressInSnippetMode && this.#snippet)) {
      ghost = this.#inlineComputeGhost();
    }
    state.ghost = ghost;
    const editItem = model && !this.#options.readOnly && !this.#disposed
      ? this.#inlineComputeEdit(ghost) : null;
    state.editItem = editItem;
    state.editPlan = editItem ? this.#inlineEditPlanFor(editItem) : null;
    this.#inlineRenderGhost(ghost);
    this.#inlineRenderEdit(editItem, state.editPlan);
    if (editItem) this.#inlineSyncWidget(ghost, [], '');
  }

  #inlineComputeGhost() {
    const state = this.#inline;
    const model = this.#model;
    const position = this.getPosition();
    const suggest = this.#inlineSuggestEdit();
    const conflict = this.#inlineOptions().experimental.showOnSuggestConflict;
    if (suggest && conflict === 'never') {
      // Augmentation of the suggest item, or its preview.
      const suggestEdit = inlineRemoveCommonPrefix({
        edit: suggest.edit,
        valueInRange: model.getValueInRange(suggest.edit, 1),
      });
      let augmented = null;
      for (const item of state.items) {
        if (this.#inlineIsEdit(item)) continue;
        const edit = inlineRemoveCommonPrefix({
          edit: item.edit,
          valueInRange: model.getValueInRange(item.edit, 1),
          validRange: {
            startLineNumber: item.edit.startLineNumber,
            startColumn: item.edit.startColumn,
            endLineNumber: suggest.edit.endLineNumber,
            endColumn: suggest.edit.endColumn,
          },
        });
        if (inlineEditAugments(edit, suggestEdit)) {
          augmented = { item, edit };
          break;
        }
      }
      const previewEnabled = this.#suggestOptions().preview;
      if (!augmented && !previewEnabled) return null;
      const edit = augmented?.edit ?? suggestEdit;
      const previewSuffix = augmented
        ? edit.text.length - suggestEdit.text.length : 0;
      const parts = this.#inlineGhostParts(
        edit, this.#suggestOptions().previewMode, previewSuffix);
      if (!parts) return null;
      return {
        line: edit.startLineNumber, parts, edit,
        item: augmented?.item ?? null, suggestItem: suggest.item,
        suggestEdit, edits: [edit],
      };
    }
    if (!state.active) return null;
    const item = this.#inlineSelectedItem();
    if (!item) return null;
    const parts = this.#inlineGhostParts(
      item.edit, this.#inlineOptions().mode, 0);
    if (!parts || parts.every((part) => part.text === '')) return null;
    // Secondary cursors (`getSecondaryEdits`): replay the edit at
    // each other cursor whose context matches the primary's.
    const secondary = [];
    const selections = this.getSelections() ?? [];
    if (selections.length > 1 && item.edit.startLineNumber
      === item.edit.endLineNumber) {
      const primary = selections[0].getPosition();
      const contextStart = Math.min(item.edit.startColumn, primary.column);
      const contextEnd = Math.max(item.edit.endColumn, primary.column);
      const primaryContext = model.getValueInRange(new Range(
        primary.lineNumber, contextStart, primary.lineNumber, contextEnd), 1);
      for (const selection of selections.slice(1)) {
        const pos = selection.getPosition();
        const startColumn = pos.column + (item.edit.startColumn - primary.column);
        const endColumn = pos.column + (item.edit.endColumn - primary.column);
        if (startColumn < 1) continue;
        const context = model.getValueInRange(new Range(pos.lineNumber,
          pos.column + (contextStart - primary.column), pos.lineNumber,
          pos.column + (contextEnd - primary.column)), 1);
        if (context !== primaryContext) continue;
        const edit = {
          startLineNumber: pos.lineNumber, startColumn,
          endLineNumber: pos.lineNumber, endColumn,
          text: item.edit.text,
        };
        const secondaryParts = inlineComputeGhostText({
          edit,
          sourceLine: model.getLineContent(pos.lineNumber),
          valueInRange: model.getValueInRange(edit, 1),
          mode: this.#inlineOptions().mode,
          cursorColumn: pos.column,
          previewSuffixLength: 0,
        });
        if (secondaryParts?.some((part) => part.text !== '')) {
          secondary.push({ line: pos.lineNumber, parts: secondaryParts, edit });
        }
      }
    }
    return {
      line: item.edit.startLineNumber, parts, edit: item.edit,
      item, suggestItem: null,
      edits: [item.edit, ...secondary.map((entry) => entry.edit)],
      secondary,
    };
  }

  #inlineGhostParts(edit, mode, previewSuffixLength) {
    const model = this.#model;
    const position = this.getPosition();
    const clamped = {
      ...edit,
      endColumn: Math.min(edit.endColumn,
        model.getLineMaxColumn(edit.endLineNumber)),
    };
    return inlineComputeGhostText({
      edit: clamped,
      sourceLine: model.getLineContent(edit.startLineNumber),
      valueInRange: model.getValueInRange(clamped, 1),
      mode,
      cursorColumn: position.lineNumber === edit.startLineNumber
        ? position.column : 0,
      previewSuffixLength,
    });
  }

  /** Ghost decorations, additional lines and toolbar sync. */
  #inlineRenderGhost(ghost) {
    const state = this.#inline;
    if (ghost && state.lastTriggerKind === 0
      && validatedQuickSuggestions(this.#options.quickSuggestions).other
        === 'offWhenInlineCompletions') {
      state.quickWaiting = true;
    }
    const model = this.#model;
    const options = this.#inlineOptions();
    const decorations = [];
    let additionalLines = [];
    let ghostClass = '';
    if (ghost && model) {
      const lineContent = model.getLineContent(ghost.line);
      const viewData = inlineGhostTextViewData({
        parts: ghost.parts, lineContent,
        cursorColumn: this.getSelection()?.startColumn ?? 1,
      });
      additionalLines = viewData.additionalLines;
      const allText = ghost.parts.map((part) => part.text).join('');
      const nonWhitespace = allText.replace(/\s/g, '').length;
      if (ghost.item?.source.warning) ghostClass += ' warning';
      if (nonWhitespace > 0 && nonWhitespace < 3) ghostClass += ' short-text';
      else if (options.syntaxHighlightingEnabled) ghostClass += ' syntax-highlighted';
      if (viewData.hiddenRange) {
        decorations.push({
          range: new Range(ghost.line, viewData.hiddenRange[0],
            ghost.line, viewData.hiddenRange[1]),
          options: { inlineClassName: 'ghost-text-hidden', description: 'ghost-text-hidden' },
        });
      }
      const pushGhostText = (line, column, text, preview) => {
        let extra = ghostClass;
        if (text.length < 5) extra += ' short-text';
        const base = (preview
          ? 'ghost-text-decoration-preview' : 'ghost-text-decoration') + extra;
        // Syntax-tokenized ghost text: one injected span per token
        // of the proposed line, each with its `mtk` class.
        if (options.syntaxHighlightingEnabled && !ghostClass.includes('warning')) {
          const content = model.getLineContent(line);
          const proposed = content.substring(0, column - 1) + text
            + content.substring(column - 1);
          for (const span of this.#inlineSyntaxSpans(
            proposed, column - 1, text.length)) {
            decorations.push({
              range: new Range(line, column, line, column),
              options: {
                description: 'ghost-text-decoration',
                after: {
                  content: span.text,
                  inlineClassName: `${span.className} ${base}`,
                  cursorStops: 0,
                },
                showIfCollapsed: true,
              },
            });
          }
          return;
        }
        decorations.push({
          range: new Range(line, column, line, column),
          options: {
            description: 'ghost-text-decoration',
            after: {
              content: text,
              inlineClassName: base,
              cursorStops: 0, // InjectedTextCursorStops.Left
            },
            showIfCollapsed: true,
          },
        });
      };
      for (const inlineText of viewData.inlineTexts) {
        if (inlineText.text === '') continue;
        pushGhostText(ghost.line, inlineText.column,
          inlineText.text, inlineText.preview);
      }
      for (const entry of ghost.secondary ?? []) {
        for (const part of entry.parts) {
          const firstLine = part.text.split('\n')[0];
          if (firstLine) pushGhostText(entry.line, part.column, firstLine, false);
        }
      }
      ghost.additionalLines = additionalLines;
      if (ghost.item && !ghost.item.shown) {
        ghost.item.shown = true;
        ghost.item.shownAt = Date.now();
        ghost.item.telemetry = viewData.telemetry;
        ghost.item.editKind = inlineEditKind({
          oldText: model.getValueInRange(ghost.item.edit, 1),
          newText: ghost.item.edit.text,
          lineContent,
          insertColumn: ghost.item.edit.startColumn,
        });
        const provider = ghost.item.entry.provider;
        try {
          const telemetry = viewData.telemetry;
          provider.handleItemDidShow?.(ghost.item.list.result, ghost.item.source,
            ghost.item.edit.text, new EditDeltaInfo(
              telemetry.lineCountModified, telemetry.lineCountOriginal,
              telemetry.characterCountModified, telemetry.characterCountOriginal));
        } catch { /* provider errors are reported, not thrown */ }
        const shownCommand = ghost.item.source.shownCommand;
        if (shownCommand) {
          this.trigger('inlineCompletion', shownCommand.id, shownCommand.arguments);
        }
      }
      state.shownItem = ghost.item;
    } else {
      state.shownItem = null;
      state.sessionColumn = null;
      state.sessionLine = null;
    }
    state.decorationIds = this.deltaDecorations(state.decorationIds, decorations);
    this.#inlineSyncWidget(ghost, additionalLines, ghostClass);
    this.#render();
  }

  /** The shown inline edit item (`_inlineSuggestionItems.inlineEdit`):
   * the last edit item, suppressed by a visible ghost completion. */
  #inlineComputeEdit(ghost) {
    const state = this.#inline;
    if (!state.active || ghost?.item) return null;
    let editItem = null;
    for (const item of state.items) {
      if (this.#inlineIsEdit(item)) editItem = item;
    }
    if (!editItem) return null;
    if (this.#inlineVisibleItems().length) return null;
    return editItem;
  }

  /** The render plan for the shown inline edit, from the core. */
  #inlineEditPlanFor(item) {
    const state = this.#inline;
    const model = this.#model;
    const options = this.#inlineOptions();
    const position = this.getPosition();
    const edit = item.edit;
    const originalLines = [];
    for (let line = edit.startLineNumber; line <= edit.endLineNumber; line++) {
      originalLines.push(model.getLineContent(line));
    }
    const showCollapsed = !item.source.hint && !item.jumpToPosition
      && options.edits.showCollapsed
      && state.jumpedToId !== item.id;
    const layout = this.getLayoutInfo();
    const charWidth = (this.#options.fontSize || 14) * 0.6;
    const modifiedWidth = Math.max(...originalLines.map((l) => l.length), 0)
      * charWidth;
    const plan = inlineEditPlan({
      edit,
      original: item.jumpToPosition || item.hintOnly
        ? '' : model.getValueInRange(edit, 1),
      originalLines,
      cursorLine: position.lineNumber,
      cursorColumn: position.column,
      showCollapsed,
      renderSideBySide: options.edits.renderSideBySide,
      allowCodeShifting: options.edits.allowCodeShifting,
      fitsSideBySide: modifiedWidth * 2
        < layout.width - layout.contentLeft,
      inAcceptFlow: state.inAcceptFlow,
      jumpedTo: state.jumpedToId === item.id,
      tabShouldIndent: this.#inlineTabShouldIndent(),
    });
    if (item.jumpToPosition) plan.kind = 'jumpTo';
    else if (item.hintOnly) plan.kind = 'custom';
    else if (item.source.hint && state.jumpedToId !== item.id) {
      plan.kind = 'custom';
    }
    return plan;
  }

  #inlineTabShouldIndent() {
    const model = this.#model;
    return (this.getSelections() ?? []).some((selection) => {
      if (selection.isEmpty()) {
        return model.getLineLength(selection.startLineNumber) === 0;
      }
      if (selection.startLineNumber !== selection.endLineNumber) return true;
      const indentColumn = model.getLineIndentColumn(selection.startLineNumber);
      const lastNonWs = model.getLineLastNonWhitespaceColumn(
        selection.startLineNumber);
      const end = Math.max(lastNonWs, indentColumn);
      return selection.startColumn <= indentColumn
        && selection.endColumn >= end;
    });
  }

  /** Inline edit decorations + widget sync (`InlineEditsView`). */
  #inlineRenderEdit(item, plan) {
    const state = this.#inline;
    const model = this.#model;
    const decorations = [];
    if (item && plan && model) {
      const edit = item.edit;
      if (plan.kind === 'jumpTo') {
        decorations.push({
          range: new Range(edit.startLineNumber, edit.startColumn,
            edit.startLineNumber, edit.startColumn),
          options: {
            description: 'inline-edit-jump-to-decoration',
            inlineClassNameAffectsLetterSpacing: true,
            before: {
              content: '          ',
              inlineClassName: 'inline-edit-jump-to-decoration',
            },
            showIfCollapsed: true,
          },
        });
      } else if (!item.hintOnly) {
        for (const change of plan.inner) {
          const range = Range.lift(change.originalRange);
          const singleLine = range.startLineNumber === range.endLineNumber;
          if (change.original && plan.kind !== 'wordReplacements'
            && plan.kind !== 'collapsed') {
            decorations.push({
              range,
              options: {
                description: 'char-delete',
                inlineClassName: 'inlineCompletions-char-delete'
                  + (plan.kind === 'insertionInline' && singleLine
                    ? ' single-line-inline' : '')
                  + '',
                showIfCollapsed: true,
              },
            });
          }
          if (!change.original && change.modified
            && plan.kind === 'insertionInline') {
            decorations.push({
              range,
              options: {
                description: 'char-delete',
                after: {
                  content: '',
                  inlineClassName:
                    'inlineCompletions-char-delete empty single-line-inline',
                  cursorStops: 0,
                },
                showIfCollapsed: true,
              },
            });
          }
          if (change.modified && plan.kind !== 'insertionInline'
            && plan.kind !== 'wordReplacements'
            && plan.kind !== 'collapsed') {
            decorations.push({
              range: new Range(range.endLineNumber, range.endColumn,
                range.endLineNumber, range.endColumn),
              options: {
                description: 'char-insert',
                after: {
                  content: '',
                  inlineClassName: 'inlineCompletions-char-insert',
                  cursorStops: 0,
                },
                showIfCollapsed: true,
              },
            });
          }
          if (change.modified && plan.kind === 'insertionInline') {
            // Syntax-tokenized inserted text, as the diff view does.
            const line = model.getLineContent(range.startLineNumber);
            const proposed = line.substring(0, range.startColumn - 1)
              + change.modified + line.substring(range.startColumn - 1);
            const spans = this.#inlineSyntaxSpans(
              proposed, range.startColumn - 1, change.modified.length);
            for (const span of spans) {
              decorations.push({
                range: new Range(range.startLineNumber, range.startColumn,
                  range.startLineNumber, range.startColumn),
                options: {
                  description: 'inserted-text',
                  after: {
                    content: span.text,
                    inlineClassName: `${span.className} `
                      + 'inlineCompletions-char-insert single-line-inline'
                      + (span.first ? ' start' : '')
                      + (span.last ? ' end' : ''),
                    cursorStops: 0,
                  },
                  showIfCollapsed: true,
                },
              });
            }
          }
        }
        if (plan.kind === 'deletion' && plan.inner.length === 0) {
          decorations.push({
            range: Range.lift(edit),
            options: {
              description: 'char-delete',
              inlineClassName: 'inlineCompletions-char-delete',
              showIfCollapsed: true,
            },
          });
        }
      }
      if (!item.shown) {
        item.shown = true;
        item.shownAt = Date.now();
        const updated = item.jumpToPosition || item.hintOnly
          ? '' : plan.updatedInsertText;
        try {
          item.entry.provider.handleItemDidShow?.(
            item.list.result, item.source, updated,
            new EditDeltaInfo(plan.modifiedLines.length,
              Math.max(1, edit.endLineNumber - edit.startLineNumber + 1),
              plan.characterCountModified, plan.characterCountOriginal));
        } catch { /* provider errors are reported, not thrown */ }
        const shownCommand = item.source.shownCommand;
        if (shownCommand) {
          this.trigger('inlineCompletion', shownCommand.id,
            shownCommand.arguments);
        }
      }
      state.shownItem = item;
    }
    state.editDecorationIds = this.deltaDecorations(
      state.editDecorationIds, decorations);
  }

  /** Token spans of `proposed` covering [from, from+length). */
  #inlineSyntaxSpans(proposed, from, length) {
    const model = this.#model;
    let spans;
    try {
      spans = inlineGhostTokenSpans(proposed, model.getLanguageId());
    } catch {
      spans = [];
    }
    if (!spans?.length) {
      return [{ text: proposed.substring(from, from + length),
        className: 'mtk1', first: true, last: true }];
    }
    const out = [];
    let offset = 0;
    for (const span of spans) {
      const start = offset;
      const end = offset + span.text.length;
      offset = end;
      const overlapStart = Math.max(start, from);
      const overlapEnd = Math.min(end, from + length);
      if (overlapEnd <= overlapStart) continue;
      out.push({
        text: span.text.substring(overlapStart - start, overlapEnd - start),
        className: span.className,
      });
    }
    if (!out.length) {
      return [{ text: proposed.substring(from, from + length),
        className: 'mtk1', first: true, last: true }];
    }
    out[0].first = true;
    out[out.length - 1].last = true;
    return out;
  }

  /** Geometry + content for the Rust inline-edit DOM. */
  #inlineEditSync(item, plan) {
    if (!item || !plan || !this.#model) return null;
    const state = this.#inline;
    const model = this.#model;
    const root = this.#root.getBoundingClientRect();
    const lineHeight = this.#lineHeight();
    const layout = this.getLayoutInfo();
    const edit = item.edit;
    const targetLine = item.source.hint?.range?.startLineNumber
      ?? edit.startLineNumber;
    const caret = this.#caretBox(targetLine, 1);
    const top = caret ? caret.top - root.top : 0;
    const position = this.getPosition();
    const far = Math.abs(position.lineNumber - targetLine) > 1;
    const options = this.#inlineOptions();
    const modifiedLines = plan.modifiedLines.map((text) => ({
      text,
      spans: this.#inlineSyntaxSpans(text, 0, text.length)
        .map((span) => ({ text: span.text, className: span.className })),
    }));
    const grown = plan.grown.map((g) => ({
      text: g.text,
      left: (this.#caretBox(g.startLineNumber, g.startColumn)?.left
        ?? root.left) - root.left,
      top: (this.#caretBox(g.startLineNumber, g.startColumn)?.top
        ?? root.top) - root.top,
    }));
    return {
      kind: plan.kind,
      tabAction: item.jumpToPosition ? 'jump'
        : item.hintOnly ? 'inactive' : plan.tabAction,
      gutterLine: targetLine,
      gutterTop: top,
      gutterWidth: layout.contentLeft,
      lineHeight,
      contentLeft: layout.contentLeft - this.#scroller.scrollLeft,
      top,
      modifiedLines,
      grown,
      hintContent: item.source.hint?.content ?? '',
      hintStyle: item.source.hint?.style ?? 0,
      menuOpen: state.menuOpen,
      displayName: item.entry.provider.displayName
        ?? item.entry.provider.groupId ?? '',
      showCollapsed: options.edits.showCollapsed,
      longDistance: far && options.edits.showLongDistanceHint
        && !item.hintOnly
        && !this.getVisibleRanges().some((range) =>
          targetLine >= range.startLineNumber
          && targetLine <= range.endLineNumber),
      filename: model.uri.path.split('/').pop() ?? '',
      jumpLeft: (this.#caretBox(edit.startLineNumber, edit.startColumn)?.left
        ?? root.left) - root.left,
    };
  }

  /** Jump to the shown inline edit (`jump` command / Tab). */
  #inlineJump() {
    const state = this.#inline;
    const item = state.editItem;
    if (!item) return false;
    const target = item.jumpToPosition ?? {
      lineNumber: item.edit.startLineNumber,
      column: item.edit.startColumn,
    };
    state.jumpedToId = item.id;
    state.menuOpen = false;
    this.setSelections([new Selection(target.lineNumber, target.column,
      target.lineNumber, target.column)], 'inlineCompletionJump');
    this.revealPositionInCenterIfOutsideViewport(target);
    this.focus();
    if (item.jumpToPosition) {
      // Accepting a jump reports accepted and stops.
      const lists = state.lists;
      state.active = false;
      state.lists = [];
      state.items = [];
      state.editItem = null;
      state.editPlan = null;
      this.#inlineRenderEdit(null, null);
      this.#inlineSyncWidget(null, [], '');
      this.#inlineReportEndOfLife(item, { kind: 0 });
      this.#inlineDisposeLists(lists, { kind: 'other' });
    } else {
      this.#inlineUpdateGhost();
    }
    return true;
  }

  /** Accept the shown inline edit. */
  #inlineAcceptEdit(alternativeAction = false) {
    const state = this.#inline;
    const item = state.editItem;
    if (!item) return false;
    if (item.jumpToPosition) return this.#inlineJump();
    if (item.hintOnly) {
      const lists = state.lists;
      state.active = false;
      state.lists = [];
      state.items = [];
      state.editItem = null;
      state.editPlan = null;
      this.#inlineRenderEdit(null, null);
      this.#inlineSyncWidget(null, [], '');
      state.lastFetchKey = null;
      this.#inlineReportEndOfLife(item, { kind: 0, alternativeAction });
      this.#inlineDisposeLists(lists, { kind: 'other' });
      this.#inlineTriggerAutomatic(true);
      return true;
    }
    const plan = state.editPlan ?? this.#inlineEditPlanFor(item);
    state.accepting = true;
    this.pushUndoStop();
    const edits = [
      { range: Range.lift(item.edit), text: item.edit.text },
      ...item.additionalTextEdits.map((edit) => ({
        range: Range.lift(edit.range), text: edit.text ?? '',
        forceMoveMarkers: edit.forceMoveMarkers,
      })),
    ];
    this.executeEdits('inlineCompletionAccept', edits);
    if (item.source.hint === undefined) {
      // Cursor at the end of the minimal (inner) edit.
      const last = plan.inner[plan.inner.length - 1];
      const end = last
        ? { lineNumber: last.modifiedRange.endLineNumber,
            column: last.modifiedRange.endColumn }
        : this.#inlineEditEnd(item.edit);
      this.setSelections([new Selection(end.lineNumber, end.column,
        end.lineNumber, end.column)], 'inlineCompletionAccept');
    }
    state.accepting = false;
    state.inAcceptFlow = true;
    state.lastFetchKey = null;
    const command = item.source.command;
    const lists = state.lists;
    state.active = false;
    state.lists = [];
    state.items = [];
    state.editItem = null;
    state.editPlan = null;
    state.menuOpen = false;
    this.#inlineRenderEdit(null, null);
    this.#inlineSyncWidget(null, [], '');
    if (command) {
      this.trigger('inlineCompletion', command.id, command.arguments);
    }
    this.#inlineReportEndOfLife(item, { kind: 0, alternativeAction });
    this.#inlineDisposeLists(lists, { kind: 'other' });
    this.#inlineTriggerAutomatic(true);
    return true;
  }

  #inlineSyncWidget(ghost, additionalLines, ghostClass) {
    const state = this.#inline;
    if (!this.#rustView) return;
    const options = this.#inlineOptions();
    const toolbarVisible = !!ghost && (options.showToolbar === 'always'
      || (options.showToolbar === 'onHover' && state.hoverToolbar));
    const editSync = this.#inlineEditSync(state.editItem, state.editPlan);
    if (!additionalLines.length && !toolbarVisible && !editSync
      && !state.widgetCreated) return;
    const root = this.#root.getBoundingClientRect();
    const lineHeight = this.#lineHeight();
    let left = 0;
    let top = 0;
    let toolbarLeft = 0;
    let toolbarTop = 0;
    if (ghost) {
      const layout = this.getLayoutInfo();
      const caret = this.#caretBox(ghost.line, 1);
      left = layout.contentLeft - this.#scroller.scrollLeft;
      top = caret ? caret.top - root.top + lineHeight : 0;
      const firstColumn = ghost.parts[0]?.column ?? 1;
      if (state.sessionLine !== ghost.line) {
        state.sessionLine = ghost.line;
        state.sessionColumn = null;
      }
      state.sessionColumn = Math.min(firstColumn, state.sessionColumn ?? Infinity);
      const anchor = this.#caretBox(ghost.line, state.sessionColumn);
      toolbarLeft = anchor ? anchor.left - root.left : left;
      toolbarTop = anchor ? Math.max(0, anchor.top - root.top - lineHeight - 8) : 0;
    }
    const visible = this.#inlineVisibleItems();
    const warning = ghost?.item?.source.warning;
    state.widgetCreated = true;
    this.#rustView.updateInlineWidget(JSON.stringify({
      additionalLines,
      ghostClass,
      left,
      top,
      lineHeight,
      fontFamily: options.fontFamily === 'default'
        ? this.#options.fontFamily : options.fontFamily,
      fontSize: this.#options.fontSize || 14,
      toolbarVisible,
      toolbarLeft,
      toolbarTop,
      countLabel: state.lastTriggerKind === 1 && visible.length
        ? `${Math.min(state.index, visible.length - 1) + 1}/${visible.length}` : '',
      prevNextEnabled: visible.length > 1,
      warning: warning
        ? (typeof warning.message === 'string'
          ? warning.message : warning.message?.value ?? '') : '',
      commands: state.commands.map((command, index) => ({
        title: command.command?.title ?? '', index,
      })),
      edit: editSync,
    }));
  }

  /** Zone height the additional ghost lines reserve below their line. */
  #inlineZoneHeights() {
    const zones = new Map();
    const ghost = this.#inline?.ghost;
    if (ghost?.additionalLines?.length) {
      zones.set(ghost.line + 1, ghost.additionalLines.length * this.#lineHeight());
    }
    return zones;
  }

  #inlineFlushPendingDispose() {
    const state = this.#inline;
    if (state.pendingDispose?.length) {
      const lists = state.pendingDispose;
      state.pendingDispose = [];
      this.#inlineDisposeLists(lists, { kind: 'other' });
    }
  }

  #inlineStop(reason = 'automatic', deferDispose = false) {
    const state = this.#inline;
    this.#inlineFlushPendingDispose();
    state.seq += 1;
    state.tokenSource?.cancel();
    state.tokenSource = null;
    state.active = false;
    state.lastFetchKey = null;
    const lists = state.lists;
    const rejectedItem = state.ghost?.item ?? state.editItem ?? state.shownItem;
    state.lists = [];
    state.items = [];
    state.selectedId = null;
    state.index = 0;
    state.ghost = null;
    state.editItem = null;
    state.editPlan = null;
    state.menuOpen = false;
    state.shownItem = null;
    this.#inlineRenderGhost(null);
    this.#inlineRenderEdit(null, null);
    if (reason === 'explicitCancel' && rejectedItem) {
      this.#inlineReportEndOfLife(rejectedItem, { kind: 1 });
    }
    if (deferDispose) {
      // The view still holds a reference until its next update.
      state.pendingDispose = lists;
    } else {
      this.#inlineDisposeLists(lists, { kind: 'other' });
    }
    if (reason === 'explicitCancel' && state.quickWaiting) {
      state.quickWaiting = false;
      this.#inlineTriggerAutomatic();
    }
  }

  async #inlineDelta(delta) {
    await this.#inlineTrigger({ explicit: true });
    const visible = this.#inlineVisibleItems();
    if (visible.length === 0) return;
    const state = this.#inline;
    state.index = (state.index + delta + visible.length) % visible.length;
    state.selectedId = visible[state.index].id;
    this.#inlineUpdateGhost();
  }

  /** Accept the shown inline completion (`accept`). */
  #inlineAccept(alternativeAction = false, source = 'api') {
    const state = this.#inline;
    const ghost = state.ghost;
    if (!ghost?.item || ghost.parts.every((part) => part.text === '')) return false;
    const item = ghost.item;
    state.accepting = true;
    this.pushUndoStop();
    if (item.snippetInfo) {
      const edits = [
        { range: Range.lift(item.edit), text: '' },
        ...item.additionalTextEdits,
      ];
      this.executeEdits('inlineCompletionAccept', edits);
      this.setPosition({
        lineNumber: item.edit.startLineNumber, column: item.edit.startColumn,
      }, 'inlineCompletionAccept');
      this.#snippetInsert(item.snippetInfo.snippet, { undoStopBefore: false });
    } else {
      const edits = [
        { range: Range.lift(item.edit), text: item.edit.text },
        ...(ghost.secondary ?? []).map((entry) => ({
          range: Range.lift(entry.edit), text: entry.edit.text,
        })),
        ...item.additionalTextEdits.map((edit) => ({
          range: Range.lift(edit.range), text: edit.text ?? '',
          forceMoveMarkers: edit.forceMoveMarkers,
        })),
      ];
      this.executeEdits('inlineCompletionAccept', edits);
      if (item.source.hint === undefined) {
        const end = this.#inlineEditEnd(item.edit);
        const selections = [new Selection(
          end.lineNumber, end.column, end.lineNumber, end.column)];
        for (const entry of ghost.secondary ?? []) {
          const secondaryEnd = this.#inlineEditEnd(entry.edit);
          selections.push(new Selection(secondaryEnd.lineNumber,
            secondaryEnd.column, secondaryEnd.lineNumber,
            secondaryEnd.column));
        }
        this.setSelections(selections, 'inlineCompletionAccept');
      }
    }
    state.accepting = false;
    const command = item.source.command;
    // Reset before invoking the command, as Monaco does, but the
    // end-of-life report and disposal follow it.
    const lists = state.lists;
    state.active = false;
    state.lists = [];
    state.items = [];
    state.ghost = null;
    this.#inlineRenderGhost(null);
    if (command) {
      this.trigger('inlineCompletion', command.id, command.arguments);
    }
    this.#inlineReportEndOfLife(item, { kind: 0, alternativeAction });
    this.#inlineDisposeLists(lists, { kind: 'other' });
    if (source === 'keyboard') this.#inlineTriggerAutomatic(true);
    return true;
  }

  #inlineEditEnd(edit) {
    const lines = edit.text.split(/\r\n|\r|\n/);
    if (lines.length === 1) {
      return {
        lineNumber: edit.startLineNumber,
        column: edit.startColumn + lines[0].length,
      };
    }
    return {
      lineNumber: edit.startLineNumber + lines.length - 1,
      column: lines[lines.length - 1].length + 1,
    };
  }

  /** Accept the next word or line (`acceptNextWord`/`acceptNextLine`). */
  #inlineAcceptNext(kind) {
    const state = this.#inline;
    const ghost = state.ghost;
    if (!ghost?.item || ghost.parts.every((part) => part.text === '')) return false;
    const item = ghost.item;
    if (item.snippetInfo) return this.#inlineAccept(false);
    const firstPart = ghost.parts[0];
    const ghostText = firstPart.text;
    let wordMatch = null;
    if (kind === 'word') {
      const match = ghostText.match(
        /(-?\d*\.\d\w*)|([^\`\~\!\@\#\%\^\&\*\(\)\-\=\+\[\{\]\}\\\|\;\:\'\"\,\.\<\>\/\?\s]+)/);
      if (match) wordMatch = { index: match.index, length: match[0].length };
    }
    const acceptUntil = inlineAcceptNextIndex({
      text: ghostText, kind, wordMatch,
    });
    if (acceptUntil === ghostText.length && ghost.parts.length === 1) {
      return this.#inlineAccept(false);
    }
    const partial = ghostText.substring(0, acceptUntil);
    const cursor = this.getPosition();
    const replaceRange = new Range(
      cursor.lineNumber, cursor.column, ghost.line, firstPart.column);
    const newText = this.#model.getValueInRange(replaceRange, 1) + partial;
    state.acceptingPartially = true;
    let end;
    try {
      this.pushUndoStop();
      this.executeEdits('inlineCompletionPartialAccept',
        [{ range: replaceRange, text: newText }]);
      end = this.#inlineEditEnd({
        startLineNumber: cursor.lineNumber, startColumn: cursor.column, text: newText,
      });
      this.setSelections([new Selection(end.lineNumber, end.column,
        end.lineNumber, end.column)], 'inlineCompletionPartialAccept');
      this.revealPositionInCenterIfOutsideViewport(end);
    } finally {
      state.acceptingPartially = false;
    }
    const acceptedRange = new Range(item.edit.startLineNumber, item.edit.startColumn,
      end.lineNumber, end.column);
    const acceptedLength = this.#model.getValueInRange(acceptedRange, 1).length;
    item.partialCount++;
    item.partialCharacters += acceptUntil;
    item.partialRatio = Math.min(
      item.partialRatio + (1 - item.partialRatio)
        * (ghostText.length ? acceptUntil / ghostText.length : 1), 1);
    try {
      item.entry.provider.handlePartialAccept?.(item.list.result, item.source,
        acceptedLength, {
          kind: kind === 'word' ? 0 : 1, acceptedLength,
        });
    } catch { /* provider errors are reported, not thrown */ }
    this.#inlineUpdateGhost();
    this.#inlineTriggerAutomatic();
    return true;
  }

  /** Content changed: keep items aligned, refetch when active. */
  #inlineContentChanged(e) {
    const state = this.#inline;
    if (!state || this.#disposed || !this.#model) return;
    if (e.isFlush) {
      this.#inlineStop('automatic');
      return;
    }
    for (const item of state.items) {
      for (const change of e.changes ?? []) {
        this.#inlineApplyChange(item, change);
      }
    }
    this.#inlineScheduleUpdateGhost();
    if (state.active && !state.acceptingPartially && !state.accepting) {
      void this.#inlineFetch({});
    }
  }

  /** One content change applied to an item's edit (single-line). */
  #inlineApplyChange(item, change) {
    const edit = item.edit;
    const range = change.range;
    if (!range || range.startLineNumber !== range.endLineNumber
      || edit.startLineNumber !== edit.endLineNumber
      || range.startLineNumber !== edit.startLineNumber) {
      return;
    }
    const inserted = change.text ?? '';
    const deleted = range.endColumn - range.startColumn;
    const delta = inserted.length - deleted;
    if (range.endColumn <= edit.startColumn) {
      edit.startColumn += delta;
      edit.endColumn += delta;
      return;
    }
    if (range.startColumn >= edit.startColumn && range.endColumn <= edit.endColumn) {
      // Typing or deleting inside the replaced range: the final text
      // is unchanged when the change matches it.
      const offset = range.startColumn - edit.startColumn;
      if (edit.text.substring(offset, offset + inserted.length) === inserted) {
        edit.endColumn += delta;
      }
    }
  }

  #inlineScheduleUpdateGhost() {
    const state = this.#inline;
    if (state.updateQueued) return;
    state.updateQueued = true;
    queueMicrotask(() => {
      state.updateQueued = false;
      if (!this.#disposed) this.#inlineUpdateGhost();
    });
  }

  #inlineSelectionChanged(e) {
    const state = this.#inline;
    if (!state || this.#disposed || !this.#model) return;
    if ((e.reason === CursorChangeReason.Explicit || e.source === 'api')
      && (state.ghost || state.editItem) && !state.acceptingPartially) {
      // Accept/partial-accept set selections with their own source.
      if (!['inlineCompletionAccept', 'inlineCompletionPartialAccept',
        'inlineCompletionJump'].includes(e.source)) {
        const defer = state.ghost
          ? e.selection.positionLineNumber !== state.ghost.line : false;
        this.#inlineStop('automatic', defer);
        return;
      }
    }
    this.#inlineFlushPendingDispose();
    this.#inlineScheduleUpdateGhost();
  }

  /** The suggest widget's focused item changed. */
  #inlineSuggestChanged() {
    const state = this.#inline;
    if (!state || this.#disposed || !this.#model) return;
    const suggest = this.#inlineSuggestEdit();
    if (suggest && this.#inlineOptions().enabled
      && this.#inlineProvidersFor(this.#model).length > 0) {
      const key = `${suggest.edit.startColumn}:${suggest.edit.text}:`
        + `${this.#model.getVersionId()}`;
      if (state.suggestFetchKey !== key) {
        state.suggestFetchKey = key;
        state.active = true;
        void this.#inlineFetch({
          explicit: false,
          selectedSuggestionInfo: new SelectedSuggestionInfo(
            Range.lift(suggest.edit), suggest.edit.text,
            suggest.item.kind ?? 0, suggest.isSnippetText),
        });
      }
    }
    this.#inlineUpdateGhost();
  }

  /** A suggest item is being inserted (`handleSuggestAccepted`). */
  #inlineSuggestAccepted(item) {
    const state = this.#inline;
    if (!state?.ghost?.item || state.ghost.suggestItem !== item) return;
    const completion = state.ghost.item;
    const suggestEdit = state.ghost.suggestEdit;
    const alreadyAccepted = this.#model.getValueInRange(completion.edit, 1).length;
    completion.partialCount++;
    try {
      completion.entry.provider.handlePartialAccept?.(
        completion.list.result, completion.source, suggestEdit.text.length, {
          kind: 2, acceptedLength: alreadyAccepted + suggestEdit.text.length,
        });
    } catch { /* provider errors are reported, not thrown */ }
  }

  /** Inline keybindings, with Monaco's preconditions. */
  #inlineKey(e) {
    const state = this.#inline;
    if (!state?.ghost && !state?.editItem) return false;
    const mod = IS_MAC ? e.meta : e.ctrl;
    if (!state.ghost && state.editItem) {
      if (e.key === 'Escape' && !mod && !e.alt) {
        this.#inlineStop('explicitCancel');
        return true;
      }
      if (e.key === 'Tab' && !e.ctrl && !e.meta && !e.alt && !e.shift
        && !this.#options.tabFocusMode && !this.#suggestVisible()) {
        const plan = state.editPlan ?? this.#inlineEditPlanFor(state.editItem);
        if (state.editItem.jumpToPosition || plan.tabAction === 'jump') {
          return this.#inlineJump();
        }
        if (plan.tabAction === 'accept') {
          return this.#inlineAcceptEdit(false);
        }
        // Hint-only: Tab is consumed without an edit.
        if (state.editItem.hintOnly) return true;
      }
      return false;
    }
    if (e.alt && !mod && !e.shift
      && (e.code === 'BracketRight' || e.code === 'BracketLeft')) {
      void this.#inlineDelta(e.code === 'BracketRight' ? 1 : -1);
      return true;
    }
    if (this.#suggestVisible()) return false;
    if (e.key === 'Tab' && !e.ctrl && !e.meta && !e.alt && !e.shift) {
      if (this.#options.tabFocusMode) return false;
      const selection = this.getSelection();
      if (selection && !selection.isEmpty()) return false;
      const ghost = state.ghost;
      const firstLine = ghost.parts[0]?.text.split('\n')[0] ?? '';
      const [, lessThanTabSize] = inlineIndentationInfo({
        column: ghost.parts[0]?.column ?? 1,
        firstLine,
        lineIndentColumn: this.#model.getLineIndentColumn(ghost.line),
        tabSize: this.#model.getOptions().tabSize,
      });
      // Monaco only binds Tab when the indentation info applies
      // (a suggest item is selected); without one it always accepts.
      if (ghost.suggestItem && !lessThanTabSize) return false;
      return this.#inlineAccept(false, 'keyboard');
    }
    if (e.key === 'Escape' && !mod && !e.alt) {
      this.#inlineStop('explicitCancel');
      return true;
    }
    if (mod && !e.alt && !e.shift && e.key === 'ArrowRight') {
      const position = this.getPosition();
      const firstPart = state.ghost.parts[0];
      if (position.lineNumber === state.ghost.line
        && position.column === firstPart?.column) {
        return this.#inlineAcceptNext('word');
      }
    }
    return false;
  }

  /** Runs an inline completion command by id (`trigger`). */
  #runInlineCommand(id, payload, source = 'api') {
    const state = this.#inline;
    switch (id) {
      case 'editor.action.inlineSuggest.trigger': {
        const args = payload ?? {};
        return this.#inlineTrigger({
          explicit: args.explicit ?? true,
          changeHint: args.changeHintData ? { data: args.changeHintData } : undefined,
        }).then((shown) => {
          if (args.showNoResultNotification && !shown) {
            ariaAlert('No inline suggestion is available.');
          }
          return shown;
        });
      }
      case 'editor.action.inlineSuggest.showNext': return this.#inlineDelta(1);
      case 'editor.action.inlineSuggest.showPrevious': return this.#inlineDelta(-1);
      case 'editor.action.inlineSuggest.acceptNextWord':
        return this.#inlineAcceptNext('word');
      case 'editor.action.inlineSuggest.acceptNextLine':
        return this.#inlineAcceptNext('line');
      case 'editor.action.inlineSuggest.commit': {
        const accepted = state.editItem && !state.ghost
          ? this.#inlineAcceptEdit(false)
          : this.#inlineAccept(false, source);
        if (accepted) this.focus();
        return accepted;
      }
      case 'editor.action.inlineSuggest.commitAlternativeAction':
        return state.editItem && !state.ghost
          ? this.#inlineAcceptEdit(true) : this.#inlineAccept(true);
      case 'editor.action.inlineSuggest.hide':
        this.#inlineStop('explicitCancel');
        this.focus();
        return true;
      case 'editor.action.inlineSuggest.jump': return this.#inlineJump();
      case 'editor.action.inlineSuggest.toggleShowCollapsed': {
        const options = this.#inlineOptions();
        this.updateOptions({
          inlineSuggest: {
            ...this.#options.inlineSuggest,
            edits: {
              ...this.#options.inlineSuggest?.edits,
              showCollapsed: !options.edits.showCollapsed,
            },
          },
        });
        return true;
      }
      case 'editor.action.inlineSuggest.toggleAlwaysShowToolbar': {
        const options = this.#inlineOptions();
        this.updateOptions({
          inlineSuggest: {
            ...this.#options.inlineSuggest,
            showToolbar: options.showToolbar === 'always' ? 'onHover' : 'always',
          },
        });
        return true;
      }
      case 'editor.action.inlineSuggest.dev.extractRepro': {
        const item = state.ghost?.item;
        if (!item) return undefined;
        const repro = `${this.#model.getValue()}\n\n// <json>\n`
          + `${JSON.stringify({ inlineCompletion: item.source }, null, 4)
            .split('\n').map((line) => `// ${line}`).join('\n')}\n// </json>\n`;
        void navigator.clipboard?.writeText(repro);
        return { reproCase: repro };
      }
      default:
        return false;
    }
  }

  /** Toolbar and widget events from the Rust view. */
  #onInlineEvent(event) {
    switch (event.type) {
      case 'inlinePrev': void this.#inlineDelta(-1); return true;
      case 'inlineNext': void this.#inlineDelta(1); return true;
      case 'inlineAccept': this.#inlineAccept(false); this.focus(); return true;
      case 'inlineAcceptWord': this.#inlineAcceptNext('word'); this.focus(); return true;
      case 'inlineCommand': {
        const command = this.#inline.commands[event.index]?.command;
        if (command) this.trigger('inlineCompletion', command.id, command.arguments);
        this.focus();
        return true;
      }
      case 'inlineGutterClick': {
        this.focus();
        const plan = this.#inline.editPlan;
        if (plan?.tabAction === 'accept' && !this.#inline.editItem?.jumpToPosition) {
          this.#inlineAcceptEdit(false);
        } else {
          this.#inlineJump();
        }
        return true;
      }
      case 'inlineGutterHover':
        this.#inline.menuOpen = event.index === 1;
        this.#inlineSyncWidget(this.#inline.ghost, [], '');
        return true;
      case 'inlineEditClick':
        this.focus();
        if (this.#inline.editItem?.jumpToPosition
          || this.#inline.editPlan?.tabAction === 'jump') {
          this.#inlineJump();
        } else {
          this.#inlineAcceptEdit(false);
        }
        return true;
      case 'inlineMenuAccept':
        this.#inline.menuOpen = false;
        this.focus();
        if (this.#inline.editPlan?.tabAction === 'jump') this.#inlineJump();
        else this.#inlineAcceptEdit(false);
        return true;
      case 'inlineMenuReject':
        this.#inline.menuOpen = false;
        this.#inlineStop('explicitCancel');
        this.focus();
        return true;
      case 'inlineMenuToggleCollapsed':
        this.#inline.menuOpen = false;
        this.#runInlineCommand('editor.action.inlineSuggest.toggleShowCollapsed');
        this.focus();
        return true;
      case 'inlineMenuSnooze':
      case 'inlineMenuSettings':
        // No snooze/settings command is registered standalone.
        this.#inline.menuOpen = false;
        this.#inlineSyncWidget(this.#inline.ghost, [], '');
        this.focus();
        return true;
      default:
        return undefined;
    }
  }

  // -- Hover ----------------------------------------------------------------
  //
  // `contentHoverController.js` + `glyphHoverController.js` +
  // `contentHoverWidgetWrapper.js` + `hoverOperation.js` over the
  // core's computation and the Rust widget DOM.

  #registerHover() {
    this.#hover = {
      currentResult: null, // {parts, rendered, status, isComplete, options}
      operation: null,
      mouseEvent: null,
      isMouseDown: false,
      reactTimer: 0,
      focusedIndex: -1,
      hoverFocused: false,
      highlightIds: [],
      placement: null,
      resizedWidth: 0,
      resizedHeight: 0,
      recentMarker: null,
      statusTimer: 0,
      chordPending: false,
      closestDistance: undefined,
    };
    this.#glyphHover = {
      visible: false,
      options: null, // {lineNumber, laneOrLine}
      timer: 0,
      mouseEvent: null,
      isMouseDown: false,
    };
    for (const [id, label, keybindings] of HOVER_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        precondition: id.includes('HoverVerbosityLevel') ? 'hoverVisible'
          : /Hover$/.test(id) && id !== 'editor.action.showHover'
            && id !== 'editor.action.showDefinitionPreviewHover'
            && id !== 'editor.action.hideHover' ? 'hoverFocused' : undefined,
        run: (_editor, args) => this.#runHoverCommand(id, args),
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.contentHover', {
      getId: () => 'editor.contrib.contentHover',
      showContentHover: (range, mode, source, focus) => {
        editor.#showContentHover(range, mode, source, focus);
      },
      hideContentHover: () => editor.#hideContentHover(),
      get isHoverVisible() { return !!editor.#hover.currentResult; },
      get isColorPickerVisible() { return !!editor.#colorHoverSession(); },
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.marginHover', {
      getId: () => 'editor.contrib.marginHover',
      hideGlyphHover: () => editor.#hideGlyphHover(),
      dispose: () => {},
    });
  }

  #hoverOptions() {
    return validatedHoverOptions(this.#options.hover);
  }

  #multiCursorModifier() {
    const value = this.#options.multiCursorModifier;
    if (value === 'ctrlCmd') return IS_MAC ? 'metaKey' : 'ctrlKey';
    return 'altKey';
  }

  #hoverProvidersFor(model) {
    return hoverProviders.orderedEntries(model)
      .filter(({ score }) => score > 0)
      .map(({ entry }) => entry);
  }

  #runHoverCommand(id, payload) {
    const hover = this.#hover;
    // The scroll actions carry the `hoverFocused` precondition.
    if (/^editor\.action\.(scroll|page|goTo).*Hover$/.test(id) && !hover.hoverFocused) {
      return true;
    }
    switch (id) {
      case 'editor.action.showHover':
        this.#showOrFocusHover(payload);
        return true;
      case 'editor.action.showDefinitionPreviewHover': {
        // The definition link lookup runs first (its decoration
        // carries the preview), then the content hover shows over
        // it, as Monaco's does once the lookup settles.
        const position = this.getPosition();
        if (!position) return true;
        const range = new Range(position.lineNumber, position.column,
          position.lineNumber, position.column);
        void this.#definitionLinkAt(position, true).then(() => {
          if (!this.#disposed) this.#showContentHover(range, 1, 2, true);
        });
        return true;
      }
      case 'editor.action.hideHover':
        this.#hideContentHover();
        return true;
      case 'editor.action.scrollUpHover':
        this.#rustView?.scrollHover(0, -this.#lineHeight());
        return true;
      case 'editor.action.scrollDownHover':
        this.#rustView?.scrollHover(0, this.#lineHeight());
        return true;
      case 'editor.action.scrollLeftHover':
        this.#rustView?.scrollHover(-30, 0);
        return true;
      case 'editor.action.scrollRightHover':
        this.#rustView?.scrollHover(30, 0);
        return true;
      case 'editor.action.pageUpHover':
        this.#rustView?.scrollHoverPage(-1);
        return true;
      case 'editor.action.pageDownHover':
        this.#rustView?.scrollHoverPage(1);
        return true;
      case 'editor.action.goToTopHover':
        this.#rustView?.scrollHoverTo(false);
        return true;
      case 'editor.action.goToBottomHover':
        this.#rustView?.scrollHoverTo(true);
        return true;
      case 'editor.action.increaseHoverVerbosityLevel':
      case 'editor.action.decreaseHoverVerbosityLevel': {
        if (!hover.currentResult) return true;
        const index = payload?.index !== undefined ? payload.index : hover.focusedIndex;
        void this.#updateHoverVerbosity(
          id === 'editor.action.increaseHoverVerbosityLevel' ? 0 : 1,
          index, payload?.focus);
        return true;
      }
      default:
        return false;
    }
  }

  /** `ShowOrFocusHoverAction.run`. */
  #showOrFocusHover(args) {
    if (!this.#model) return;
    let focusOption = 'focusIfVisible';
    if (['noAutoFocus', 'focusIfVisible', 'autoFocusImmediately'].includes(args?.focus)) {
      focusOption = args.focus;
    } else if (args?.focus === true) {
      focusOption = 'autoFocusImmediately';
    }
    const accessibility = this.#options.accessibilitySupport === 'on'
      || this.#options.accessibilitySupport === 2;
    const show = (focus) => {
      const position = this.getPosition();
      const range = new Range(position.lineNumber, position.column,
        position.lineNumber, position.column);
      this.#showContentHover(range, 1, 2, focus);
    };
    if (this.#hover.currentResult) {
      if (focusOption !== 'noAutoFocus') this.#focusHover();
      else show(accessibility);
    } else {
      show(accessibility || focusOption === 'autoFocusImmediately');
    }
  }

  #showContentHover(range, mode, source, focus) {
    const anchor = {
      type: 'range', range,
      initialMousePosX: undefined, initialMousePosY: undefined,
    };
    this.#hoverStartShowingOrUpdate(anchor, mode, source, focus, null);
  }

  #focusHover() {
    const result = this.#hover.currentResult;
    if (!result) return;
    if (result.rendered.length + (result.status ? 1 : 0) === 1) {
      this.#rustView?.focusHoverPart(0);
    } else {
      this.#rustView?.focusHover();
    }
  }

  #hideContentHover() {
    this.#hoverOperationCancel();
    const status = this.#hover.currentResult?.status;
    if (status) {
      status.tokenSource?.cancel();
      if (!status.showing) status.codeActions?.dispose();
    }
    this.#hoverSetCurrentResult(null);
  }

  #hideGlyphHover() {
    const glyph = this.#glyphHover;
    clearTimeout(glyph.timer);
    glyph.timer = 0;
    glyph.options = null;
    if (glyph.visible) {
      glyph.visible = false;
      this.#rustView?.updateGlyphHoverWidget(JSON.stringify({ visible: false }));
    }
  }

  /** The mouse state both hover controllers track. */
  #hoverMouseDown(e) {
    const hover = this.#hover;
    hover.isMouseDown = true;
    this.#glyphHover.isMouseDown = true;
    if (!e.inHoverWidget) {
      // Monaco keeps the hover (and its scheduler) on a color
      // decorator mouse down.
      if (!e.colorDecorator) this.#hideContentHover();
      this.#hideGlyphHover();
    }
  }

  #hoverMouseUp() {
    this.#hover.isMouseDown = false;
    this.#glyphHover.isMouseDown = false;
  }

  /** Whether the point is on the content hover widget (3px padding). */
  #isMouseOnHoverWidget(x, y) {
    const placement = this.#hover.placement;
    if (!placement || !this.#hover.currentResult) return false;
    const rect = this.#root.getBoundingClientRect();
    const left = rect.left + placement.left;
    const top = rect.top + placement.top;
    return x >= left + 3 && x <= left + placement.width + 2 - 3
      && y >= top + 3 && y <= top + placement.height + 2 - 3;
  }

  #shouldKeepCurrentHover(e) {
    const hover = this.#hover;
    if (!hover.currentResult) return false;
    const settings = this.#hoverOptions();
    return hover.hoverFocused
      || (settings.sticky && hover.currentResult.options.source === 2)
      || (settings.sticky && this.#isMouseOnHoverWidget(e.x, e.y));
  }

  /** `ContentHoverController._onEditorMouseMove` and the glyph one. */
  #hoverMouseMove(e) {
    const hover = this.#hover;
    const glyph = this.#glyphHover;
    const rect = this.#root.getBoundingClientRect();
    const inside = e.x >= rect.left && e.x <= rect.right
      && e.y >= rect.top && e.y <= rect.bottom;
    if (!inside && !e.inHoverWidget) {
      // Mouse leave: cancel the schedulers and hide, unless the
      // pointer is on the (sticky) widget itself.
      this.#hoverCancelScheduler();
      glyph.mouseEvent = null;
      if (!this.#isMouseOnHoverWidget(e.x, e.y)) {
        this.#hideContentHover();
        this.#hideGlyphHover();
      }
      return;
    }
    if (hover.isMouseDown && !e.inHoverWidget) {
      this.#hoverCancelScheduler();
      this.#hideContentHover();
      this.#hideGlyphHover();
      return;
    }
    hover.mouseEvent = e;
    glyph.mouseEvent = e;
    // Glyph hover first: it owns the margin.
    this.#glyphReactToMouseMove(e);
    if (this.#shouldKeepCurrentHover(e)) {
      clearTimeout(hover.reactTimer);
      hover.reactTimer = 0;
      return;
    }
    const settings = this.#hoverOptions();
    if (hover.currentResult && settings.sticky && settings.hidingDelay > 0) {
      if (!hover.reactTimer) {
        hover.reactTimer = setTimeout(() => {
          hover.reactTimer = 0;
          if (hover.mouseEvent) this.#hoverReactToMouseMove(hover.mouseEvent);
        }, settings.hidingDelay);
      }
      return;
    }
    this.#hoverReactToMouseMove(e);
  }

  #hoverReactToMouseMove(e) {
    const settings = this.#hoverOptions();
    if (hoverShouldShow(settings.enabled, this.#multiCursorModifier(),
      !!e.ctrl, !!e.meta, !!e.alt)) {
      if (this.#hoverShowsOrWillShow(e)) return;
    }
    this.#hideContentHover();
  }

  #hoverCancelScheduler() {
    const hover = this.#hover;
    hover.mouseEvent = null;
    clearTimeout(hover.reactTimer);
    hover.reactTimer = 0;
    const glyph = this.#glyphHover;
    glyph.mouseEvent = null;
  }

  /** The anchor for a mouse event, or null outside the content. */
  #hoverAnchorFromMouse(e) {
    if (!this.#model || e.inHoverWidget || e.inFindWidget || e.inSuggestWidget) return null;
    const inlayPart = this.#inlayHints ? this.#inlayPartFromEvent(e) : null;
    if (inlayPart) {
      const range = inlayPart.item.anchor.range;
      return {
        type: 'range', range, inlayPart,
        initialMousePosX: e.x, initialMousePosY: e.y,
      };
    }
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos) return null;
    if (pos.target === 'contentText') {
      // The hit test snaps to the nearest text; Monaco's target is
      // only content text on the line itself, near the text.
      const caret = this.#caretBox(pos.lineNumber, pos.column);
      if (!caret || e.y < caret.top || e.y >= caret.top + this.#lineHeight()) {
        return null;
      }
      const charWidth = (this.#options.fontSize || 14) * 0.6;
      if (pos.column >= this.#model.getLineMaxColumn(pos.lineNumber)
        && e.x - caret.left > charWidth) {
        return null;
      }
      return {
        type: 'range',
        range: new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column),
        initialMousePosX: e.x, initialMousePosY: e.y,
      };
    }
    if (pos.target === 'contentEmpty') {
      // Hover kicks in just past the end of a line, within half a
      // character of the text (`horizontalDistanceToText`).
      const caret = this.#caretBox(pos.lineNumber, pos.column);
      const charWidth = (this.#options.fontSize || 14) * 0.6;
      if (caret && e.x - caret.left < charWidth / 2
        && pos.lineNumber <= this.#core.getLineCount()) {
        return {
          type: 'range',
          range: new Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column),
          initialMousePosX: e.x, initialMousePosY: e.y,
        };
      }
    }
    return null;
  }

  #hoverShowsOrWillShow(e) {
    const anchor = this.#hoverAnchorFromMouse(e);
    return this.#hoverStartShowingOrUpdate(anchor, 0, 0, false, e);
  }

  /** `ContentHoverWidgetWrapper._startShowingOrUpdateHover`. */
  #hoverStartShowingOrUpdate(anchor, mode, source, focus, mouseEvent) {
    const hover = this.#hover;
    const visible = !!hover.currentResult;
    if (!visible) {
      if (anchor) {
        this.#hoverStartOperationIfNecessary(anchor, mode, source, focus, false);
        return true;
      }
      return false;
    }
    const settings = this.#hoverOptions();
    const gettingCloser = mouseEvent
      && this.#isMouseGettingCloser(mouseEvent.x, mouseEvent.y);
    if (settings.sticky && gettingCloser) {
      if (anchor) {
        this.#hoverStartOperationIfNecessary(anchor, mode, source, focus, true);
      }
      return true;
    }
    if (!anchor) {
      this.#hoverSetCurrentResult(null);
      return false;
    }
    const currentAnchor = hover.currentResult.options.anchor;
    if (currentAnchor.type === 'range' && anchor.range.equalsRange(currentAnchor.range)) {
      return true;
    }
    const showAtLine = hover.currentResult.showAtPosition?.lineNumber;
    const canAdopt = currentAnchor.type === 'range'
      && showAtLine === anchor.range.startLineNumber;
    if (!canAdopt) {
      this.#hoverSetCurrentResult(null);
      this.#hoverStartOperationIfNecessary(anchor, mode, source, focus, false);
      return true;
    }
    // Filter the visible parts to those still valid for the new anchor.
    const filtered = hover.currentResult.parts.filter((part) => (
      part.range.startColumn <= anchor.range.startColumn
      && part.range.endColumn >= anchor.range.endColumn
      && part.range.startLineNumber === anchor.range.startLineNumber));
    if (filtered.length !== hover.currentResult.parts.length) {
      this.#hoverSetCurrentResult({
        ...hover.currentResult,
        parts: filtered,
        originalParts: hover.currentResult.originalParts ?? hover.currentResult.parts,
      });
    }
    this.#hoverStartOperationIfNecessary(anchor, mode, source, focus, false);
    return true;
  }

  #isMouseGettingCloser(x, y) {
    const hover = this.#hover;
    const result = hover.currentResult;
    if (!result || !hover.placement) return false;
    const anchor = result.options.anchor;
    if (anchor.initialMousePosX === undefined) {
      anchor.initialMousePosX = x;
      anchor.initialMousePosY = y;
      return false;
    }
    const rect = this.#root.getBoundingClientRect();
    const left = rect.left + hover.placement.left;
    const top = rect.top + hover.placement.top;
    if (hover.closestDistance === undefined) {
      hover.closestDistance = hoverDistanceToRect(
        anchor.initialMousePosX, anchor.initialMousePosY,
        left, top, hover.placement.width, hover.placement.height);
    }
    const distance = hoverDistanceToRect(
      x, y, left, top, hover.placement.width, hover.placement.height);
    if (distance > hover.closestDistance + 4) return false;
    hover.closestDistance = Math.min(hover.closestDistance, distance);
    return true;
  }

  #hoverStartOperationIfNecessary(anchor, mode, source, shouldFocus, insist) {
    const hover = this.#hover;
    const current = hover.operation?.options;
    if (current && current.source === source
      && current.anchor.range.equalsRange(anchor.range)
      && current.anchor.inlayPart?.item === anchor.inlayPart?.item
      && current.anchor.inlayPart?.index === anchor.inlayPart?.index) {
      return;
    }
    this.#hoverOperationCancel();
    const options = { anchor, source, shouldFocus, insistOnKeepingHoverVisible: insist };
    const operation = {
      options,
      state: 'idle',
      asyncParts: [],
      syncParts: [],
      asyncDone: false,
      tokenSource: new CancellationTokenSource(),
      timers: [],
    };
    hover.operation = operation;
    hover.widgetCreated = true;
    const delay = this.#hoverOptions().delay;
    const firstWait = Math.floor(delay / 2);
    if (mode === 0) {
      operation.state = 'firstWait';
      operation.timers.push(setTimeout(
        () => this.#hoverTriggerAsync(operation), firstWait));
      operation.timers.push(setTimeout(
        () => this.#hoverTriggerLoading(operation), 3 * delay));
    } else {
      this.#hoverTriggerAsync(operation);
      this.#hoverTriggerSync(operation);
    }
  }

  #hoverOperationCancel() {
    const hover = this.#hover;
    const operation = hover.operation;
    if (!operation) return;
    for (const timer of operation.timers) clearTimeout(timer);
    operation.tokenSource.cancel();
    operation.tokenSource.dispose();
    hover.operation = null;
  }

  #hoverTriggerAsync(operation) {
    if (this.#hover.operation !== operation) return;
    operation.state = 'secondWait';
    const delay = this.#hoverOptions().delay;
    const secondWait = delay - Math.floor(delay / 2);
    if (operation.options.source === 0 || operation.state === 'secondWait') {
      // The sync computation is scheduled unless it already ran
      // (the immediate path calls it right after).
      if (!operation.syncDone) {
        operation.timers.push(setTimeout(
          () => this.#hoverTriggerSync(operation), secondWait));
      }
    }
    const anchor = operation.options.anchor;
    if (anchor.inlayPart) {
      operation.asyncDone = false;
      void this.#inlayHoverAsync(operation);
      return;
    }
    const providers = this.#model ? this.#hoverProvidersFor(this.#model) : [];
    if (anchor.type !== 'range') {
      operation.asyncDone = true;
      return;
    }
    let remaining = providers.length + 1;
    const done = () => {
      remaining--;
      if (remaining === 0) {
        operation.asyncDone = true;
        if (operation.state === 'waitingForAsync'
          || operation.state === 'waitingForAsyncShowingLoading') {
          operation.state = 'idle';
          this.#hoverFireResult(operation);
        }
      }
    };
    void this.#colorHoverAsync(operation).then(done, done);
    providers.forEach((entry, ordinal) => {
      void this.#hoverExecuteProvider(entry, ordinal, anchor, operation.tokenSource.token)
        .then((part) => {
          if (this.#hover.operation !== operation) return;
          if (part) {
            operation.asyncParts.push(part);
            this.#hoverFireResult(operation);
          }
          done();
        });
    });
  }

  /** Inlay hint hover participant (ordinal 6): resolve, then the
   * core's tooltip/link/double-click parts. Location hover contents
   * from hover providers at the target are included when the target
   * model is attached (ordinal 6002+ in this shell's ordering). */
  async #inlayHoverAsync(operation) {
    const anchor = operation.options.anchor;
    const rendered = anchor.inlayPart;
    try {
      await this.#inlayResolve(rendered.item, operation.tokenSource.token);
    } catch { /* unresolved hint still hovers */ }
    if (this.#hover.operation !== operation) return;
    const part = this.#inlayPartOf(rendered);
    const plan = inlayHoverParts({
      hintTooltip: rendered.item.hint.tooltip ?? null,
      hasTextEdits: Array.isArray(rendered.item.hint.textEdits)
        && rendered.item.hint.textEdits.length > 0,
      partTooltip: part.tooltip ?? null,
      partHasLocation: !!part.location,
      partCommand: part.command ?? null,
      multiCursorModifier: this.#multiCursorModifier(),
      isMac: IS_MAC,
    });
    for (const entry of plan) {
      operation.asyncParts.push({
        kind: 'markdown', owner: 'markdown',
        ordinal: 6000 + entry.ordinal,
        range: anchor.range,
        contents: entry.contents,
        isBeforeContent: rendered.item.anchor.direction === 'before',
        source: null,
      });
    }
    if (part.location) {
      const targetModel = modelService.getModel(part.location.uri);
      if (targetModel && targetModel === this.#model) {
        const providers = this.#hoverProvidersFor(targetModel);
        const locationAnchor = {
          type: 'range', range: Range.lift(part.location.range),
        };
        const parts = await Promise.all(providers.map((entry, i) => (
          this.#hoverExecuteProvider(entry, 6002 + i, locationAnchor,
            operation.tokenSource.token))));
        if (this.#hover.operation !== operation) return;
        for (const hoverPart of parts) {
          if (hoverPart) {
            hoverPart.range = anchor.range;
            operation.asyncParts.push(hoverPart);
          }
        }
      }
    }
    operation.asyncDone = true;
    if (operation.state === 'waitingForAsync'
      || operation.state === 'waitingForAsyncShowingLoading') {
      operation.state = 'idle';
    }
    this.#hoverFireResult(operation);
  }

  /** One provider call, with the standalone wrapper's range default. */
  async #hoverExecuteProvider(entry, ordinal, anchor, token, context) {
    const model = this.#model;
    const position = anchor.range.getStartPosition();
    const word = model.getWordAtPosition(position);
    let value;
    try {
      value = await entry.provider.provideHover(model, position, token, context);
    } catch {
      return null; // `onUnexpectedExternalError`: no hover from it
    }
    if (!value) return null;
    if (!value.range && word) {
      value.range = new Range(position.lineNumber, word.startColumn,
        position.lineNumber, word.endColumn);
    }
    if (!value.range) {
      value.range = new Range(position.lineNumber, position.column,
        position.lineNumber, position.column);
    }
    if (!value.contents || !value.contents.length) return null;
    if (isEmptyMarkdownString(value.contents)) return null;
    return {
      kind: 'markdown',
      owner: 'markdown',
      ordinal,
      range: Range.lift(value.range),
      contents: value.contents,
      isBeforeContent: false,
      source: { entry, hover: value, position, ongoing: null },
    };
  }

  #hoverTriggerSync(operation) {
    if (this.#hover.operation !== operation || operation.syncDone) return;
    operation.syncDone = true;
    operation.syncParts = this.#hoverComputeSync(operation.options.anchor);
    operation.state = operation.asyncDone ? 'idle' : 'waitingForAsync';
    this.#hoverFireResult(operation);
  }

  #hoverTriggerLoading(operation) {
    if (this.#hover.operation !== operation) return;
    if (operation.state === 'waitingForAsync') {
      operation.state = 'waitingForAsyncShowingLoading';
      this.#hoverFireResult(operation);
    }
  }

  #hoverFireResult(operation) {
    if (operation.state === 'firstWait' || operation.state === 'secondWait') return;
    const parts = [...operation.asyncParts, ...operation.syncParts];
    if (operation.state === 'waitingForAsyncShowingLoading') {
      parts.push({
        kind: 'markdown', owner: 'markdown', ordinal: 2000,
        range: operation.options.anchor.range,
        contents: [{ value: 'Loading...' }],
        isBeforeContent: false, source: null,
      });
    }
    this.#hoverWithResult({
      parts,
      isComplete: operation.state === 'idle',
      options: operation.options,
    });
  }

  /** `ContentHoverWidgetWrapper._withResult`. */
  #hoverWithResult(result) {
    const hover = this.#hover;
    // Async completion with the same parts as the result already
    // shown (e.g. the color participant finding nothing) does not
    // re-render in Monaco, so the marker status bar's quick-fix
    // lookup is not run again.
    if (result.isComplete && hover.currentResult
      && result.parts.length === hover.currentResult.parts.length
      && result.parts.every((part, i) => part === hover.currentResult.parts[i])) {
      hover.currentResult.isComplete = true;
      return;
    }
    const previousComplete = !!hover.currentResult?.isComplete;
    if (!previousComplete) {
      this.#hoverSetCurrentResult(result);
      return;
    }
    if (!result.isComplete) return;
    if (result.parts.length === 0
      && result.options.insistOnKeepingHoverVisible) {
      return;
    }
    this.#hoverSetCurrentResult(result);
  }

  #hoverSetCurrentResult(result) {
    const hover = this.#hover;
    if (hover.currentResult === result) return;
    if (result && result.parts.length === 0) result = null;
    const wasVisible = !!hover.currentResult;
    hover.currentResult = result;
    hover.closestDistance = undefined;
    if (result) {
      this.#hoverRender(result, result.options.shouldFocus);
    } else {
      clearTimeout(hover.statusTimer);
      hover.statusTimer = 0;
      hover.focusedIndex = -1;
      const stoleFocus = hover.hoverFocused;
      hover.hoverFocused = false;
      if (hover.highlightIds.length) {
        const ids = hover.highlightIds;
        hover.highlightIds = [];
        this.deltaDecorations(ids, []);
      }
      this.#rustView?.updateHoverWidget(JSON.stringify({ visible: false }));
      hover.placement = null;
      if (wasVisible && stoleFocus && !this.#disposed) this.focus();
    }
  }

  /** The parts in render order: marker, then markdown, then status. */
  #hoverRenderedParts(result) {
    const markers = result.parts.filter((part) => part.owner === 'marker');
    const order = hoverMarkerOrder(markers.map((part) => part.marker.severity));
    const sortedMarkers = Array.from(order, (i) => markers[i]);
    const markdown = result.parts
      .filter((part) => part.owner !== 'marker')
      .sort((a, b) => a.ordinal - b.ordinal);
    return [...sortedMarkers, ...markdown];
  }

  #hoverRender(result, focus = false, focusPart = undefined) {
    const rendered = this.#hoverRenderedParts(result);
    result.rendered = rendered;
    result.status = this.#hoverStatusFor(rendered);
    const anchor = result.options.anchor;
    const [showLine, showColumn, secondaryLine, secondaryColumn] = hoverComputePositions(
      anchor.range,
      rendered.map((part) => ({ ...part.range, forceShowAtRange: !!part.forceShowAtRange })),
      1,
    );
    result.showAtPosition = { lineNumber: showLine, column: showColumn };
    result.secondaryPosition = { lineNumber: secondaryLine, column: secondaryColumn };
    result.shouldAppearBeforeContent = rendered.some((part) => part.isBeforeContent);
    // The highlight decoration over the union of the part ranges.
    let highlight = rendered[0]?.range;
    for (const part of rendered) {
      highlight = highlight.plusRange(part.range);
    }
    if (highlight) {
      this.#hover.highlightIds = this.deltaDecorations(this.#hover.highlightIds, [{
        range: highlight,
        options: { description: 'content-hover-highlight', className: 'hoverHighlight' },
      }]);
    }
    this.#hoverSyncWidget(focus, focusPart);
  }

  #hoverSyncWidget(focus = false, focusPart = undefined) {
    const hover = this.#hover;
    const result = hover.currentResult;
    if (!result || !this.#rustView) return;
    const rootRect = this.#root.getBoundingClientRect();
    const anchorBox = this.#caretBox(
      result.showAtPosition.lineNumber, result.showAtPosition.column);
    const secondaryBox = this.#caretBox(
      result.secondaryPosition.lineNumber, result.secondaryPosition.column);
    const rows = result.rendered.map((part) => {
      if (part.kind === 'color') {
        return { kind: 'color', color: this.#colorSessionSync(part.session) };
      }
      if (part.kind === 'inlineHints') {
        return { kind: 'inlineHints', message: 'Accept' };
      }
      if (part.kind === 'marker') {
        const marker = part.marker;
        const code = marker.code;
        return {
          kind: 'marker',
          severityLabel: marker.severity === 1 ? 'Hint'
            : ({ 2: 'Info', 4: 'Warning', 8: 'Error' })[marker.severity] ?? '',
          iconClass: ({ 8: 'codicon codicon-error', 4: 'codicon codicon-warning',
            2: 'codicon codicon-info' })[marker.severity] ?? 'codicon codicon-lightbulb',
          message: marker.message,
          source: marker.source ?? '',
          codeValue: code ? (typeof code === 'string' ? code : code.value) : '',
          codeHref: code && typeof code !== 'string' ? code.target.toString(true) : '',
          related: (marker.relatedInformation ?? []).map((related) => ({
            label: `${related.resource.path.split('/').pop()}(${related.startLineNumber}, ${related.startColumn}): `,
            message: related.message,
          })),
        };
      }
      return {
        kind: 'markdown',
        contents: part.contents
          .filter((content) => !isEmptyMarkdownString(content))
          .map((content) => markdownContentSync(content, this.#options.markdownImages?.allowedOrigins ?? [])),
        // The verbosity actions render only when the provider
        // offers either direction.
        canIncreaseVerbosity: part.source
          && (part.source.hover.canIncreaseVerbosity
            || part.source.hover.canDecreaseVerbosity)
          ? !!part.source.hover.canIncreaseVerbosity : null,
        canDecreaseVerbosity: part.source
          && (part.source.hover.canIncreaseVerbosity
            || part.source.hover.canDecreaseVerbosity)
          ? !!part.source.hover.canDecreaseVerbosity : null,
      };
    });
    // The caret box at a colour range start already sits half a
    // character into the decorator's injected width, as Monaco's
    // visible position does.
    // Monaco places content widgets at a rounded horizontal position
    // (`HorizontalPosition`), which matters where glyph widths are not
    // whole pixels.
    const anchorLeft = anchorBox ? Math.round(anchorBox.left - rootRect.left) : 0;
    const placement = JSON.parse(this.#rustView.updateHoverWidget(JSON.stringify({
      visible: true,
      rows,
      status: result.status?.sync ?? null,
      anchorLeft,
      secondaryLeft: secondaryBox ? Math.round(secondaryBox.left - rootRect.left) : 0,
      anchorTop: anchorBox ? anchorBox.top - rootRect.top : 0,
      lineHeight: this.#lineHeight(),
      editorWidth: rootRect.width,
      editorHeight: rootRect.height,
      editorPageTop: rootRect.top + window.scrollY,
      editorPageLeft: rootRect.left + window.scrollX,
      bodyHeight: window.innerHeight,
      bodyWidth: window.innerWidth,
      above: this.#hoverOptions().above,
      fontSize: this.#options.fontSize || 14,
      fontFamily: this.#options.fontFamily,
      focus,
      focusPart: focusPart ?? null,
      resizedWidth: hover.resizedWidth,
      resizedHeight: hover.resizedHeight,
      minWidth: result.rendered.some((part) => part.kind === 'color') ? 302 : 0,
      minHeight: result.rendered.some((part) => part.kind === 'color')
        ? this.#lineHeight() + 8 : 0,
    })));
    hover.placement = placement.width ? placement : null;
  }

  /** The marker status bar (`_renderMarkerStatusbar`). */
  #hoverStatusFor(rendered) {
    const markerPart = rendered.find((part) => part.kind === 'marker');
    if (!markerPart) return null;
    const hover = this.#hover;
    const actions = [];
    const marker = markerPart.marker;
    if ([8, 4, 2].includes(marker.severity)) {
      actions.push({
        label: IS_MAC ? 'View Problem (⌥F8)' : 'View Problem (Alt+F8)',
        commandId: 'editor.action.marker.next',
        run: () => {
          this.#hideContentHover();
          this.#markerShowAt(marker);
          this.focus();
        },
      });
    }
    const status = { actions, sync: null };
    const placeholderAfter = actions.length;
    const syncStatus = (placeholder, placeholderHidden = false) => {
      status.sync = {
        placeholderAfter,
        actions: actions.map(({ label, commandId, iconClass }) => ({
          label, commandId, iconClass: iconClass ?? null,
        })),
        placeholder,
        placeholderHidden,
      };
    };
    if (this.#options.readOnly) {
      syncStatus(null);
      return actions.length ? status : null;
    }
    const key = JSON.stringify([
      marker.owner, marker.resource?.toString(), marker.severity, marker.message,
      marker.startLineNumber, marker.startColumn, marker.endLineNumber, marker.endColumn,
    ]);
    if (hover.recentMarker?.key === key && !hover.recentMarker.hasCodeActions) {
      syncStatus('No quick fixes available');
      return status;
    }
    syncStatus('\u00a0');
    clearTimeout(hover.statusTimer);
    hover.statusTimer = setTimeout(() => {
      if (this.#hover.currentResult?.status !== status) return;
      syncStatus('Checking for quick fixes...');
      this.#hoverSyncWidget(false,
        hover.focusedIndex >= 0 ? hover.focusedIndex : undefined);
    }, 200);
    // The marker hover's quick-fix lookup (`markerHoverParticipant.js`):
    // invoke-triggered, quickfix-filtered, at the marker's range.
    const model = this.#model;
    const tokenSource = new CancellationTokenSource();
    status.tokenSource = tokenSource;
    const range = new Range(marker.startLineNumber, marker.startColumn,
      marker.endLineNumber, marker.endColumn);
    // The marker participant renders in both the sync and async hover
    // phases, so the lookup runs twice and the first set is disposed.
    void this.#getCodeActions(model, range, {
      type: 1, triggerAction: 'quick fix hover window', filter: { include: 'quickfix' },
    }, tokenSource.token).then((first) => first.dispose()).catch(() => {});
    void this.#getCodeActions(model, range, {
      type: 1, triggerAction: 'quick fix hover window', filter: { include: 'quickfix' },
    }, tokenSource.token).then((codeActions) => {
      hover.recentMarker = { key, hasCodeActions: codeActions.validActions.length > 0 };
      if (this.#hover.currentResult?.status !== status) {
        codeActions.dispose();
        return;
      }
      clearTimeout(hover.statusTimer);
      hover.statusTimer = 0;
      if (!codeActions.validActions.length) {
        codeActions.dispose();
        syncStatus('No quick fixes available');
      } else {
        status.codeActions = codeActions;
        status.showing = false;
        actions.push({
          label: IS_MAC ? 'Quick Fix... (⌘.)' : 'Quick Fix... (Ctrl+.)',
          commandId: 'editor.action.quickFix',
          run: (target) => {
            status.showing = true;
            this.#showCodeActionList(codeActions, {
              x: target.x, y: target.y, width: target.width, height: target.height,
            }, { includeDisabledActions: false, fromLightbulb: false });
          },
        });
        const ai = codeActions.validActions.find((item) => item.action.isAI);
        if (ai) {
          actions.push({
            label: ai.action.title,
            commandId: ai.action.command?.id ?? '',
            iconClass: 'codicon codicon-sparkle',
            run: () => { void this.#applyCodeAction(ai, false, false); },
          });
        }
        syncStatus('\u00a0', true);
      }
      this.#hoverSyncWidget(false,
        hover.focusedIndex >= 0 ? hover.focusedIndex : undefined);
    }).catch(() => {});
    return status;
  }

  /** The sync participants: decoration messages and markers. */
  #hoverComputeSync(anchor) {
    if (!this.#model || anchor.type !== 'range') return [];
    const model = this.#model;
    const lineNumber = anchor.range.startLineNumber;
    if (lineNumber > model.getLineCount()) return [];
    const maxColumn = model.getLineMaxColumn(lineNumber);
    const lineDecorations = this.getLineDecorations(lineNumber) ?? [];
    const kept = hoverFilterLineDecorations(
      anchor.range.startColumn, anchor.range.endColumn, lineNumber, maxColumn,
      lineDecorations.map((d) => ({
        ...d.range,
        isWholeLine: !!d.options.isWholeLine,
        showIfCollapsed: !!d.options.showIfCollapsed,
      })));
    const decorations = Array.from(kept, (i) => lineDecorations[i]);
    const parts = [];
    // Marker participant (ordinal 1).
    if (model.isValidRange(anchor.range)) {
      for (const d of decorations) {
        const marker = modelService.getMarker(model, d.id);
        if (!marker) continue;
        const startColumn = d.range.startLineNumber === lineNumber
          ? d.range.startColumn : 1;
        const endColumn = d.range.endLineNumber === lineNumber
          ? d.range.endColumn : maxColumn;
        parts.push({
          kind: 'marker', owner: 'marker', ordinal: 1,
          range: new Range(lineNumber, startColumn, lineNumber, endColumn),
          marker, isBeforeContent: false, source: null,
        });
      }
    }
    if (anchor.inlayPart) return parts;
    // Inline completions hover participant (ordinal 4): only when
    // the toolbar shows on hover and the anchor is over ghost text.
    {
      const inlineOptions = this.#inlineOptions();
      const ghost = this.#inline.ghost;
      if (inlineOptions.showToolbar === 'onHover' && ghost
        && anchor.range.startLineNumber === ghost.edit.startLineNumber
        && anchor.range.startColumn >= ghost.edit.endColumn) {
        parts.push({
          kind: 'inlineHints', owner: 'inlineHints', ordinal: 4,
          range: new Range(ghost.edit.startLineNumber,
            ghost.edit.endColumn, ghost.edit.startLineNumber,
            ghost.edit.endColumn + ghost.parts.ghostText.length),
          isBeforeContent: false, source: null,
        });
      }
    }
    // Markdown participant sync (ordinal 3; parts from 1000).
    let index = 1000;
    const lineLength = model.getLineLength(lineNumber);
    const stopRenderingLineAfter = this.#options.stopRenderingLineAfter ?? 10000;
    const showLongLineWarning = this.#hoverOptions().showLongLineWarning;
    let stopRenderingMessage = false;
    if (stopRenderingLineAfter >= 0 && lineLength > stopRenderingLineAfter
      && anchor.range.startColumn >= stopRenderingLineAfter) {
      stopRenderingMessage = true;
      if (showLongLineWarning) {
        parts.push({
          kind: 'markdown', owner: 'markdown', ordinal: index++,
          range: anchor.range,
          contents: [{
            value: 'Rendering paused for long line for performance reasons. '
              + 'This can be configured via `editor.stopRenderingLineAfter`. '
              + "[Don't Show Again](command:editor.action.hideLongLineWarningHover)",
            isTrusted: true,
          }],
          isBeforeContent: false, source: null,
        });
      }
    }
    const maxTokenizationLineLength = this.#options.maxTokenizationLineLength ?? 20000;
    if (!stopRenderingMessage && typeof maxTokenizationLineLength === 'number'
      && lineLength >= maxTokenizationLineLength && showLongLineWarning) {
      parts.push({
        kind: 'markdown', owner: 'markdown', ordinal: index++,
        range: anchor.range,
        contents: [{
          value: 'Tokenization is skipped for long lines for performance reasons. '
            + 'This can be configured via `editor.maxTokenizationLineLength`. '
            + "[Don't Show Again](command:editor.action.hideLongLineWarningHover)",
          isTrusted: true,
        }],
        isBeforeContent: false, source: null,
      });
    }
    let isBeforeContent = false;
    for (const d of decorations) {
      const hoverMessage = d.options.hoverMessage;
      if (!hoverMessage || isEmptyMarkdownString(hoverMessage)) continue;
      if (d.options.beforeContentClassName) isBeforeContent = true;
      const startColumn = d.range.startLineNumber === lineNumber
        ? d.range.startColumn : 1;
      const endColumn = d.range.endLineNumber === lineNumber
        ? d.range.endColumn : maxColumn;
      parts.push({
        kind: 'markdown', owner: 'markdown', ordinal: index++,
        range: new Range(lineNumber, startColumn, lineNumber, endColumn),
        contents: Array.isArray(hoverMessage) ? hoverMessage : [hoverMessage],
        isBeforeContent, source: null,
      });
    }
    // Unicode highlighter participant (ordinal 5; parts from 300).
    {
      const seen = new Set();
      let unicodeIndex = 300;
      const formatCodePoint = (codePoint, invisible) => {
        const hex = `U+${codePoint.toString(16).padStart(4, '0')}`;
        return invisible ? `\`${hex}\``
          : `\`${hex}\` "\`${String.fromCodePoint(codePoint)}\`"`;
      };
      for (const d of decorations) {
        const info = this.#misc.unicodeInfo.get(d.id);
        if (!info) continue;
        const char = model.getValueInRange(d.range);
        const codePoint = char.codePointAt(0);
        const codePointStr = formatCodePoint(codePoint, info.kind === 'invisible');
        let reason;
        let reasonKind;
        if (info.kind === 'ambiguous') {
          reasonKind = 0;
          const confusable = info.confusableWith ?? '';
          const confusableStr = formatCodePoint(confusable.codePointAt(0), false);
          const basic = confusable.length === 1
            && confusable.charCodeAt(0) >= 0x20 && confusable.charCodeAt(0) <= 0x7e;
          reason = basic
            ? `The character ${codePointStr} could be confused with the ASCII character ${confusableStr}, which is more common in source code.`
            : `The character ${codePointStr} could be confused with the character ${confusableStr}, which is more common in source code.`;
        } else if (info.kind === 'invisible') {
          reasonKind = 1;
          reason = `The character ${codePointStr} is invisible.`;
        } else {
          reasonKind = 2;
          reason = `The character ${codePointStr} is not a basic ASCII character.`;
        }
        if (seen.has(reason)) continue;
        seen.add(reason);
        const tokenType = this.#suggestTokenType({
          lineNumber: d.range.startLineNumber,
          column: d.range.startColumn + 1,
        }, false);
        const args = {
          codePoint,
          reason: {
            kind: reasonKind,
            confusableWith: info.confusableWith ?? undefined,
            notAmbiguousInLocales: info.notAmbiguousInLocales ?? [],
          },
          inComment: tokenType === 1,
          inString: tokenType === 2,
        };
        const uri = 'command:editor.action.unicodeHighlight.showExcludeOptions?'
          + encodeURIComponent(JSON.stringify(args));
        parts.push({
          kind: 'markdown', owner: 'markdown', ordinal: unicodeIndex++,
          range: d.range,
          contents: [{
            value: `${reason} [Adjust settings](${uri} "Configure Unicode Highlight Options")`,
            isTrusted: true,
          }],
          isBeforeContent: false, source: null,
        });
      }
    }
    return parts;
  }

  /** The accessible (copy) text of a rendered part. */
  #hoverAccessibleText(part) {
    if (!part) return '';
    if (part.kind === 'color') return 'There is a color picker here.';
    if (part.kind === 'marker') {
      const { marker } = part;
      const label = marker.severity === 1 ? 'Hint'
        : ({ 2: 'Info', 4: 'Warning', 8: 'Error' })[marker.severity] ?? '';
      const related = (marker.relatedInformation ?? [])
        .map((r) => `${r.resource.path.split('/').pop()}(${r.startLineNumber}, ${r.startColumn}): ${r.message}`)
        .join('\n');
      return [`${label}: ${marker.message}`, related].filter(Boolean).join('\n');
    }
    return part.contents
      .filter((content) => !isEmptyMarkdownString(content))
      .map((content) => markdownPlainText(content))
      .join('\n\n')
      .replace(/[^\S\n\r]+/g, ' ');
  }

  /** Verbosity increase/decrease over the markdown parts. */
  async #updateHoverVerbosity(action, index, focus) {
    const result = this.#hover.currentResult;
    if (!result) return;
    const rendered = result.rendered;
    const indices = index >= 0
      ? [index]
      : rendered.map((part, i) => (part.owner === 'markdown' ? i : -1))
        .filter((i) => i >= 0);
    let changed = false;
    for (const i of indices) {
      const part = rendered[i];
      if (!part || part.owner !== 'markdown' || !part.source) continue;
      const supports = action === 0
        ? part.source.hover.canIncreaseVerbosity
        : part.source.hover.canDecreaseVerbosity;
      if (!supports) continue;
      let delta = action === 0 ? 1 : -1;
      if (part.source.ongoing) {
        part.source.ongoing.tokenSource.cancel();
        delta += part.source.ongoing.delta;
      }
      const tokenSource = new CancellationTokenSource();
      part.source.ongoing = { delta, tokenSource };
      const anchor = { type: 'range', range: new Range(
        part.source.position.lineNumber, part.source.position.column,
        part.source.position.lineNumber, part.source.position.column) };
      const updated = await this.#hoverExecuteProvider(
        part.source.entry, part.ordinal, anchor, tokenSource.token,
        { verbosityRequest: { verbosityDelta: delta, previousHover: part.source.hover } });
      tokenSource.dispose();
      if (part.source.ongoing?.tokenSource === tokenSource) part.source.ongoing = null;
      if (!updated || this.#hover.currentResult !== result) continue;
      updated.range = part.range;
      const at = result.parts.indexOf(part);
      if (at >= 0) result.parts[at] = updated;
      changed = true;
    }
    if (changed && this.#hover.currentResult === result) {
      this.#hoverRender(result, false,
        focus ? (index >= 0 ? index : undefined) : undefined);
      if (focus && index < 0) this.#focusHover();
    }
  }

  /** Editor keydown, as the hover controllers see it. */
  #hoverEditorKeyDown(e) {
    const settings = this.#hoverOptions();
    if (settings.enabled === 'onKeyboardModifier'
      && hoverTriggerModifier(this.#multiCursorModifier(), !!e.ctrl, !!e.meta, !!e.alt)
      && this.#hover.mouseEvent && !this.#hover.currentResult) {
      // Monaco's controller returns early until the content widget
      // has been created by an earlier hover.
      if (this.#hover.widgetCreated) this.#hoverShowsOrWillShow(this.#hover.mouseEvent);
      const glyphMouse = this.#glyphHover.mouseEvent;
      if (glyphMouse) this.#glyphReactToMouseMove(glyphMouse);
      return;
    }
    if (['Control', 'Meta', 'Shift', 'Alt'].includes(e.key)) return;
    // A chord in progress, or the show-hover chord itself, keeps it.
    if (this.#chordPending) return;
    if ((e.ctrl || e.meta) && !e.shift && !e.alt && e.code === 'KeyK') return;
    if (this.#hover.currentResult) this.#hideContentHover();
    if (this.#glyphHover.visible) this.#hideGlyphHover();
  }

  /** Events from the Rust hover widget. */
  #onHoverEvent(event) {
    const hover = this.#hover;
    switch (event.type) {
      case 'hoverFocus':
        hover.focusedIndex = event.index;
        hover.hoverFocused = true;
        return undefined;
      case 'hoverCopy': {
        const part = hover.currentResult?.rendered[event.index];
        const text = this.#hoverAccessibleText(part);
        if (text) {
          void navigator.clipboard?.writeText(text)
            .then(() => ariaAlert('Copied to clipboard', true))
            .catch(() => {});
        }
        return undefined;
      }
      case 'hoverStatus': {
        const action = hover.currentResult?.status?.actions[event.index];
        action?.run(event);
        return undefined;
      }
      case 'hoverRelated': {
        const part = hover.currentResult?.rendered[event.index];
        const related = part?.marker?.relatedInformation?.[event.relatedIndex];
        if (related) {
          this.#openCodeEditor(URI.revive(related.resource), {
            lineNumber: related.startLineNumber,
            column: related.startColumn,
          });
        }
        return undefined;
      }
      case 'hoverVerbosity':
        void this.#updateHoverVerbosity(event.increase ? 0 : 1, event.index, true);
        return undefined;
      case 'hoverLink': {
        if (event.command) {
          let args;
          try {
            args = event.commandArgs
              ? JSON.parse(decodeURIComponent(event.commandArgs)) : undefined;
          } catch { args = undefined; }
          if (event.command === 'editor.action.hideLongLineWarningHover') {
            const current = this.#hoverOptions();
            this.updateOptions({
              hover: { ...current, showLongLineWarning: false },
            });
            this.#hideContentHover();
          } else {
            this.trigger('api', event.command, Array.isArray(args) ? args[0] : args);
          }
        } else if (event.href && /^(https?|mailto):/.test(event.href)) {
          window.open(event.href, '_blank', 'noopener');
        }
        return undefined;
      }
      case 'hoverMouseLeave': {
        const rect = this.#root.getBoundingClientRect();
        const outside = event.x < rect.left || event.x > rect.right
          || event.y < rect.top || event.y > rect.bottom;
        if (outside) {
          if (event.which === 'glyph') this.#hideGlyphHover();
          else this.#hideContentHover();
        }
        return undefined;
      }
      case 'hoverResize':
        if (event.width) {
          hover.resizedWidth = event.width;
          hover.resizedHeight = event.height;
        }
        return undefined;
      case 'hoverKey':
        return this.#hoverWidgetKey(event);
      default:
        return undefined;
    }
  }

  /** Keydown while the hover widget holds focus. */
  #hoverWidgetKey(event) {
    const hover = this.#hover;
    const mod = event.ctrl || event.meta;
    if (hover.chordPending) {
      if (['Control', 'Meta', 'Shift', 'Alt'].includes(event.key)) return false;
      hover.chordPending = false;
      if (mod && event.code === 'KeyI') {
        this.#showOrFocusHover();
        return true;
      }
      return false;
    }
    if (mod && !event.shift && !event.alt && event.code === 'KeyK') {
      hover.chordPending = true;
      return true;
    }
    switch (event.key) {
      case 'Escape':
        if (event.which === 'glyph') this.#hideGlyphHover();
        else this.#hideContentHover();
        this.focus();
        return true;
      case 'ArrowUp':
        if (event.alt) this.#rustView?.scrollHoverPage(-1);
        else if (mod) this.#rustView?.scrollHoverTo(false);
        else this.#rustView?.scrollHover(0, -this.#lineHeight());
        return true;
      case 'ArrowDown':
        if (event.alt) this.#rustView?.scrollHoverPage(1);
        else if (mod) this.#rustView?.scrollHoverTo(true);
        else this.#rustView?.scrollHover(0, this.#lineHeight());
        return true;
      case 'ArrowLeft':
        this.#rustView?.scrollHover(-30, 0);
        return true;
      case 'ArrowRight':
        this.#rustView?.scrollHover(30, 0);
        return true;
      case 'PageUp':
        this.#rustView?.scrollHoverPage(-1);
        return true;
      case 'PageDown':
        this.#rustView?.scrollHoverPage(1);
        return true;
      case 'Home':
        this.#rustView?.scrollHoverTo(false);
        return true;
      case 'End':
        this.#rustView?.scrollHoverTo(true);
        return true;
      case 'Tab':
        return false; // focus moves through the parts
      default:
        if (mod && ['c', 'a'].includes(event.key.toLowerCase())) return false;
        if (['Control', 'Meta', 'Shift', 'Alt'].includes(event.key)) return false;
        // Other keys hide the hover, as the editor keydown does.
        this.#hideContentHover();
        this.#hideGlyphHover();
        this.focus();
        return false;
    }
  }

  // -- Glyph margin hover ---------------------------------------------------

  #glyphReactToMouseMove(e) {
    const glyph = this.#glyphHover;
    const settings = this.#hoverOptions();
    if (settings.sticky && glyph.visible && e.inHoverWidget) return;
    if (!hoverShouldShow(settings.enabled, this.#multiCursorModifier(),
      !!e.ctrl, !!e.meta, !!e.alt)) {
      this.#hideGlyphHover();
      return;
    }
    if (!this.#glyphShowsOrWillShow(e)) this.#hideGlyphHover();
  }

  #glyphShowsOrWillShow(e) {
    if (!this.#model || e.inHoverWidget) return false;
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos || pos.target !== 'margin') return false;
    if (pos.marginKind === 'glyph') {
      const lanes = this.#glyphLanesAtLine(pos.lineNumber);
      if (!lanes.length) return false;
      const laneIndex = Math.min(
        lanes.length - 1,
        Math.max(0, Math.floor(pos.marginOffset / this.#lineHeight())));
      this.#glyphStartShowingAt(pos.lineNumber, lanes[laneIndex]);
      return true;
    }
    if (pos.marginKind === 'lineNumbers') {
      this.#glyphStartShowingAt(pos.lineNumber, 'lineNo');
      return true;
    }
    return false;
  }

  /**
   * Monaco's `GlyphMarginLanesModel` over all margin decorations
   * and glyph-margin widgets (`View._computeGlyphMarginLanes`):
   * the lanes present per line (a persistent lane counts on every
   * line) and the required lane count, at least one.
   */
  #glyphLaneModel() {
    const glyphs = [];
    if (this.#model) {
      for (const d of this.#model.getAllMarginDecorations(0)) {
        if (!d.options.glyphMarginClassName) continue;
        glyphs.push({
          range: d.range,
          lane: d.options.glyphMargin?.position ?? 2,
          persist: d.options.glyphMargin?.persistLane,
        });
      }
    }
    for (const widget of this.#glyphMarginWidgets.values()) {
      const preference = widget.getPosition?.();
      if (preference?.range) {
        glyphs.push({ range: preference.range, lane: preference.lane ?? 2 });
      }
    }
    let persist = 0;
    const perLine = new Map();
    let requiredLanes = 1;
    for (const glyph of glyphs) {
      if (glyph.persist) persist |= (1 << (glyph.lane - 1));
      for (let line = glyph.range.startLineNumber;
        line <= glyph.range.endLineNumber; line++) {
        let lanes = perLine.get(line);
        if (!lanes) perLine.set(line, lanes = new Set());
        lanes.add(glyph.lane);
      }
    }
    const lanesAtLine = (lineNumber) => {
      const lanes = new Set(perLine.get(lineNumber) ?? []);
      for (let i = 0; i < 3; i++) if (persist & (1 << i)) lanes.add(i + 1);
      const sorted = [...lanes].sort((a, b) => a - b);
      return sorted.length ? sorted : [2];
    };
    for (const line of perLine.keys()) {
      requiredLanes = Math.max(requiredLanes, lanesAtLine(line).length);
    }
    if (persist) {
      requiredLanes = Math.max(requiredLanes, lanesAtLine(1).length);
    }
    return { requiredLanes, lanesAtLine };
  }

  /** The glyph lanes present on a line, in lane order. */
  #glyphLanesAtLine(lineNumber) {
    return this.#glyphLaneModel().lanesAtLine(lineNumber);
  }

  #glyphStartShowingAt(lineNumber, laneOrLine) {
    const glyph = this.#glyphHover;
    if (glyph.options
      && glyph.options.lineNumber === lineNumber
      && glyph.options.laneOrLine === laneOrLine) {
      return;
    }
    clearTimeout(glyph.timer);
    this.#hideGlyphHover();
    glyph.options = { lineNumber, laneOrLine };
    glyph.timer = setTimeout(() => {
      glyph.timer = 0;
      this.#glyphCompute();
    }, this.#hoverOptions().delay);
  }

  /** `GlyphHoverComputer.computeSync` and the widget placement. */
  #glyphCompute() {
    const glyph = this.#glyphHover;
    if (!glyph.options || !this.#model) return;
    const { lineNumber, laneOrLine } = glyph.options;
    const isLineHover = laneOrLine === 'lineNo';
    const contents = [];
    for (const d of this.getLineDecorations(lineNumber) ?? []) {
      const lane = d.options.glyphMargin?.position ?? 2;
      if (!isLineHover && lane !== laneOrLine) continue;
      const message = isLineHover
        ? d.options.lineNumberHoverMessage
        : d.options.glyphMarginHoverMessage;
      if (!message || isEmptyMarkdownString(message)) continue;
      for (const markdown of Array.isArray(message) ? message : [message]) {
        contents.push(markdownContentSync(markdown, this.#options.markdownImages?.allowedOrigins ?? []));
      }
    }
    if (!contents.length) {
      this.#hideGlyphHover();
      return;
    }
    glyph.visible = true;
    // `_showAt`: right of the glyph margin (and of the line numbers
    // for a line-number hover), centred on the line, clamped inside.
    const pos = this.#positionFromPoint(
      this.#root.getBoundingClientRect().left + 1,
      this.#root.getBoundingClientRect().top + 1);
    const glyphWidth = pos?.glyphWidth ?? this.#lineHeight();
    const lineNumbersWidth = pos?.lineNumbersWidth ?? 0;
    const left = glyphWidth + (isLineHover ? lineNumbersWidth : 0);
    const lineTop = (this.#modelToViewLine(lineNumber) - 1) * this.#lineHeight()
      - this.#scroller.scrollTop;
    this.#rustView?.updateGlyphHoverWidget(JSON.stringify({
      visible: true,
      contents,
      left,
      top: Math.max(0, Math.round(lineTop)),
      fontSize: this.#options.fontSize || 14,
      fontFamily: this.#options.fontFamily,
      lineHeight: this.#lineHeight(),
    }));
    // Centre on the line once the height is known.
    const node = this.#root.querySelector(
      '.monaco-hover:not(.hidden):not(.monaco-resizable-hover .monaco-hover)');
    if (node) {
      const height = node.getBoundingClientRect().height;
      const editorHeight = this.#root.getBoundingClientRect().height;
      const top = Math.max(0, Math.min(
        Math.round(lineTop - (height - this.#lineHeight()) / 2),
        editorHeight - height));
      this.#rustView?.updateGlyphHoverWidget(JSON.stringify({
        visible: true, contents, left, top,
        fontSize: this.#options.fontSize || 14,
        fontFamily: this.#options.fontFamily,
        lineHeight: this.#lineHeight(),
      }));
    }
  }

  // -- Code actions ---------------------------------------------------------
  //
  // `editor/contrib/codeAction`: the model/controller glue over the
  // core's filtering, comparator, documentation choice, lightbulb
  // oracle/placement/info and menu grouping (`code_action.rs`), with
  // the lightbulb, menu and overlay-message DOM in Rust
  // (`code_action_widget.rs`). Monaco creates the contribution at the
  // first idle time (or on the first interaction), and its first auto
  // trigger does not show the lightbulb; both are mirrored here.

  #registerCodeActions() {
    const state = {
      activated: false,
      generation: 0,
      tokenSource: null,
      triggerType: 0,
      autoTimer: 0,
      pendingTimer: 0,
      active: null, // the managed set of the last update
      untaken: null, // the first auto set, missed by the controller
      supported: '',
      showDisabled: false,
      bulb: null, // {actions, trigger, position, placement, iconClass, title, line, column, autoRun}
      gutterIds: [],
      highlightIds: [],
      menu: null,
      message: null, // {text, position}
      widgetCreated: false,
      subscriptions: [],
    };
    this.#codeActions = state;
    for (const [id, label, keybindings, precondition] of CODE_ACTION_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings, precondition,
        run: (_editor, args) => this.#runCodeActionCommand(id, args),
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.codeActionController', {
      getId: () => 'editor.contrib.codeActionController',
      manualTriggerAtCurrentPosition: (message, triggerAction, filter, autoApply) => {
        editor.#codeActionManualTrigger(message, triggerAction, filter, autoApply);
      },
      showCodeActions: (trigger, actions, at) => {
        editor.#showCodeActionList(actions, at, { includeDisabledActions: false, fromLightbulb: false });
      },
      applyCodeAction: (item, retrigger, preview) => editor.#applyCodeAction(item, retrigger, preview),
      hideLightBulbWidget: () => editor.#hideLightbulb(),
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.lightbulbWidget', {
      getId: () => 'editor.contrib.lightbulbWidget',
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.messageController', {
      getId: () => 'editor.contrib.messageController',
      showMessage: (text, position) => editor.#showCodeActionMessage(text, position),
      closeMessage: () => editor.#closeCodeActionMessage(),
      dispose: () => {},
    });
    state.subscriptions.push(this.#emitters.position.event(() => {
      this.#closeCodeActionMessage();
      this.#codeActionScheduleAuto();
    }));
    state.subscriptions.push(modelService.markers.onMarkerChanged((resources) => {
      if (this.#model && resources.some((uri) => uri.toString() === this.#model.uri.toString())) {
        this.#codeActionScheduleAuto();
      }
    }));
  }

  /** The registry changed: Monaco's `editorHasCodeActionsProvider`
   * updates at once (the refactor/source actions read it live),
   * while `supportedCodeAction` refreshes on the model's next
   * update, a tick later; losing the last provider clears it
   * immediately. */
  codeActionProvidersChanged() {
    if (this.#disposed || !this.#codeActions) return;
    if (!this.#model || this.#codeActionProvidersFor(this.#model).length === 0) {
      this.#codeActions.supported = '';
    } else {
      setTimeout(() => {
        if (!this.#disposed) this.#codeActionRefreshSupported();
      }, 0);
    }
    if (this.#codeActions.activated) this.#codeActionModelUpdate();
  }

  #codeActionProvidersFor(model) {
    return codeActionProviders.orderedEntries(model)
      .filter(({ score }) => score > 0)
      .map(({ entry }) => entry);
  }

  #lightbulbOptions() {
    return codeActionValidateLightbulb(this.#options.lightbulb ?? null);
  }

  /** Whether the oracle exists: a model, a provider, and writable. */
  #codeActionOracleActive() {
    return !!this.#model && !this.#options.readOnly
      && this.#codeActionProvidersFor(this.#model).length > 0;
  }

  #codeActionActivate(auto = true) {
    const state = this.#codeActions;
    if (!state || state.activated || this.#disposed) return;
    state.activated = true;
    if (auto) this.#codeActionModelUpdate({ suppressBulb: true });
    else this.#codeActionRefreshSupported();
  }

  #codeActionRefreshSupported() {
    const state = this.#codeActions;
    state.supported = this.#codeActionOracleActive()
      ? this.#codeActionProvidersFor(this.#model)
        .flatMap((entry) => entry.metadata?.providedCodeActionKinds ?? []).join(' ')
      : '';
  }

  /** `CodeActionModel._update`: reset, then an immediate auto trigger. */
  #codeActionModelUpdate({ suppressBulb = false } = {}) {
    const state = this.#codeActions;
    if (!state?.activated || this.#disposed) return;
    clearTimeout(state.autoTimer);
    state.autoTimer = 0;
    this.#codeActionRefreshSupported();
    if (!this.#codeActionOracleActive()) {
      state.generation++;
      state.tokenSource?.cancel();
      state.triggerType = 0;
      this.#hideLightbulb();
      return;
    }
    this.#codeActionTrigger(
      { type: 2, triggerAction: 'other (default)' }, { suppressBulb });
  }

  #codeActionScheduleAuto() {
    const state = this.#codeActions;
    if (!state?.activated || this.#disposed || !this.#codeActionOracleActive()) return;
    clearTimeout(state.autoTimer);
    state.autoTimer = setTimeout(() => {
      state.autoTimer = 0;
      if (!this.#disposed) {
        this.#codeActionTrigger({ type: 2, triggerAction: 'other (default)' });
      }
    }, 250);
  }

  /** The oracle: the selection an auto trigger may ask about, or null. */
  #codeActionOracleSelection(trigger) {
    if (!this.#model) return null;
    const selection = this.getSelection();
    if (!selection) return null;
    if (trigger.type === 1) return selection;
    const { lineNumber, column } = selection.getPosition();
    const should = codeActionOracleShouldTrigger(
      this.#lightbulbOptions().enabled, false, selection.isEmpty(),
      this.#model.getLineContent(lineNumber), column,
      this.#model.getLineMaxColumn(lineNumber));
    return should ? selection : null;
  }

  #codeActionTrigger(trigger, { suppressBulb = false } = {}) {
    const state = this.#codeActions;
    if (!state || this.#disposed || !this.#codeActionOracleActive()) return;
    const selection = this.#codeActionOracleSelection(trigger);
    if (!selection) {
      state.generation++;
      state.tokenSource?.cancel();
      state.triggerType = 0;
      this.#hideLightbulb();
      return;
    }
    const previousType = state.triggerType;
    const generation = ++state.generation;
    state.tokenSource?.cancel();
    const tokenSource = new CancellationTokenSource();
    state.tokenSource = tokenSource;
    state.triggerType = trigger.type;
    const position = selection.getStartPosition();
    const model = this.#model;
    const promise = this.#collectCodeActions(model, selection, trigger, tokenSource.token);
    if (state.untaken) {
      const untaken = state.untaken;
      state.untaken = null;
      untaken.dispose();
    }
    promise.then((actions) => {
      if (this.#disposed || generation !== state.generation) {
        actions.dispose();
        return;
      }
      const update = () => {
        if (!this.#disposed && generation === state.generation) {
          void this.#codeActionUpdate(trigger, position, actions, suppressBulb);
        } else {
          actions.dispose();
        }
      };
      // A manual-to-auto transition waits 500ms before the state (and
      // so the lightbulb) updates, though collection already ran.
      if (previousType === 1 && trigger.type === 2) {
        setTimeout(update, 500);
      } else {
        update();
      }
    }).catch(() => {
      // A provider's cancellation error surfaces as Monaco's
      // unexpected error; the lightbulb keeps its previous state.
    });
  }

  /** The controller's active set: replacing it disposes the old one. */
  #codeActionSetActive(actions) {
    const state = this.#codeActions;
    if (state.active && state.active !== actions) state.active.dispose();
    state.active = actions;
  }

  /** `CodeActionController.update`. */
  async #codeActionUpdate(trigger, position, actions, suppressBulb) {
    const state = this.#codeActions;
    if (suppressBulb) {
      // The model triggers its first auto collection before the
      // controller subscribes, so that set is never taken and the
      // lightbulb does not show; the next trigger disposes it.
      state.untaken = actions;
      return;
    }
    const selection = this.getSelection();
    if (!selection || selection.startLineNumber !== position.lineNumber) {
      actions.dispose();
      return;
    }
    this.#updateLightbulb(actions, trigger, position, suppressBulb);
    if (trigger.type === 1) {
      if (trigger.filter?.include !== undefined) {
        const decision = codeActionAutoApply(
          trigger.autoApply ?? null, actions.validActions.length, actions.allActions.length);
        if (decision.apply && actions.validActions.length) {
          try {
            this.#hideLightbulb();
            await this.#applyCodeAction(actions.validActions[0], false, false);
          } finally {
            actions.dispose();
          }
          return;
        }
        if (decision.invalidWouldApply && trigger.context) {
          const invalid = actions.allActions.find((item) => item.action.disabled);
          if (invalid?.action.disabled) {
            this.#showCodeActionMessage(invalid.action.disabled, trigger.context.position);
            actions.dispose();
            return;
          }
        }
      }
      const includeDisabledActions = trigger.filter?.include !== undefined;
      if (trigger.context
        && (!actions.allActions.length
          || (!includeDisabledActions && !actions.validActions.length))) {
        this.#showCodeActionMessage(trigger.context.notAvailableMessage, trigger.context.position);
        this.#codeActionSetActive(actions);
        actions.dispose();
        return;
      }
      this.#codeActionSetActive(actions);
      this.#showCodeActionList(actions, this.#codeActionCoords(position),
        { includeDisabledActions, fromLightbulb: false });
    } else if (state.menu) {
      actions.dispose();
    } else {
      this.#codeActionSetActive(actions);
    }
  }

  /** `toCoords`: the page position below the cursor. */
  #codeActionCoords(position) {
    this.revealPosition(position);
    const caret = this.#caretBox(position.lineNumber, position.column);
    if (!caret) return { x: 0, y: 0, width: 0, height: 0 };
    return {
      x: caret.left + window.scrollX,
      y: caret.bottom + window.scrollY,
      width: 0,
      height: 0,
    };
  }

  #codeActionManualTrigger(notAvailableMessage, triggerAction, filter, autoApply) {
    if (!this.#model) return;
    this.#codeActionActivate(false);
    this.#closeCodeActionMessage();
    this.#codeActionTrigger({
      type: 1,
      triggerAction,
      filter,
      autoApply,
      context: { notAvailableMessage, position: this.getPosition() },
    });
  }

  /** The seven commands of `codeActionCommands.js`, by id. */
  #runCodeActionCommand(id, userArgs) {
    if (!this.#model || this.#options.readOnly) return false;
    this.#codeActionActivate(false);
    const state = this.#codeActions;
    const hasProvider = this.#codeActionProvidersFor(this.#model).length > 0;
    const supported = (kind) => codeActionSupportedContains(state.supported, kind);
    const kindContains = (parent, child) => codeActionFilterActions(
      { include: parent, includeSourceActions: true }, [{ kind: child }]).length === 1;
    switch (id) {
      case 'editor.action.quickFix':
        if (!hasProvider) return false;
        this.#codeActionManualTrigger(
          'No code actions available', 'quick fix action', undefined, undefined);
        return true;
      case 'editor.action.codeAction': {
        if (!hasProvider) return false;
        const args = codeActionCommandArgs(userArgs ?? null, '', 'ifSingle');
        const message = typeof userArgs?.kind === 'string'
          ? (args.preferred
            ? `No preferred code actions for '${userArgs.kind}' available`
            : `No code actions for '${userArgs.kind}' available`)
          : (args.preferred
            ? 'No preferred code actions available'
            : 'No code actions available');
        this.#codeActionManualTrigger(message, 'other (default)', {
          include: args.kind,
          includeSourceActions: true,
          onlyIncludePreferredActions: args.preferred,
        }, args.apply);
        return true;
      }
      case 'editor.action.refactor': {
        if (!hasProvider) return false;
        const args = codeActionCommandArgs(userArgs ?? null, 'refactor', 'never');
        const message = typeof userArgs?.kind === 'string'
          ? (args.preferred
            ? `No preferred refactorings for '${userArgs.kind}' available`
            : `No refactorings for '${userArgs.kind}' available`)
          : (args.preferred ? 'No preferred refactorings available' : 'No refactorings available');
        this.#codeActionManualTrigger(message, 'refactor', {
          include: kindContains('refactor', args.kind) ? args.kind : '@@none@@',
          onlyIncludePreferredActions: args.preferred,
        }, args.apply);
        return true;
      }
      case 'editor.action.sourceAction': {
        if (!hasProvider) return false;
        const args = codeActionCommandArgs(userArgs ?? null, 'source', 'never');
        const message = typeof userArgs?.kind === 'string'
          ? (args.preferred
            ? `No preferred source actions for '${userArgs.kind}' available`
            : `No source actions for '${userArgs.kind}' available`)
          : (args.preferred
            ? 'No preferred source actions available'
            : 'No source actions available');
        this.#codeActionManualTrigger(message, 'source action', {
          include: kindContains('source', args.kind) ? args.kind : '@@none@@',
          includeSourceActions: true,
          onlyIncludePreferredActions: args.preferred,
        }, args.apply);
        return true;
      }
      case 'editor.action.organizeImports':
        if (!supported('source.organizeImports')) return false;
        this.#codeActionManualTrigger('No organize imports action available',
          'organize imports',
          { include: 'source.organizeImports', includeSourceActions: true }, 'ifSingle');
        return true;
      case 'editor.action.fixAll':
        if (!supported('source.fixAll')) return false;
        this.#codeActionManualTrigger('No fix all action available', 'fix all',
          { include: 'source.fixAll', includeSourceActions: true }, 'ifSingle');
        return true;
      case 'editor.action.autoFix':
        if (!supported('quickfix')) return false;
        this.#codeActionManualTrigger('No auto fixes available', 'auto fix',
          { include: 'quickfix', onlyIncludePreferredActions: true }, 'ifSingle');
        return true;
      default:
        return false;
    }
  }

  /** `getCodeActions`: collect, filter, document and sort (the core). */
  async #getCodeActions(model, range, trigger, token) {
    const filter = trigger.filter ?? {};
    const providerFilter = trigger.type === 2
      ? { ...filter, excludes: [...(filter.excludes ?? []), 'notebook'] }
      : filter;
    const providers = this.#codeActionProvidersFor(model);
    const asked = Array.from(codeActionProvidersToAsk(
      providerFilter,
      providers.map((entry) => entry.metadata?.providedCodeActionKinds ?? null)),
    ).map((index) => providers[index]);
    const markers = modelService.markers.read({ resource: model.uri })
      .filter((marker) => codeActionRangesTouch(marker, range));
    const context = { markers, only: filter.include, trigger: trigger.type };
    const meta = (action) => ({
      kind: action.kind,
      isPreferred: !!action.isPreferred,
      isAI: !!action.isAI,
      diagnostics: action.diagnostics,
      disabled: action.disabled,
    });
    const results = await Promise.all(asked.map(async (entry) => {
      try {
        const list = await entry.provider.provideCodeActions(model, range, context, token);
        if (token.isCancellationRequested) {
          list?.dispose?.();
          return { actions: [], documentation: undefined, list: null };
        }
        const provided = (list?.actions ?? []).filter(Boolean);
        const kept = Array.from(codeActionFilterActions(filter, provided.map(meta)));
        const filtered = kept.map((index) => provided[index]);
        let documentation;
        const entries = entry.metadata?.documentation;
        if (entries?.length) {
          const index = codeActionDocumentation(
            entries.map((entryDoc) => entryDoc.kind),
            filtered.map((action) => action.kind ?? null),
            filter.include ?? null);
          if (index >= 0) documentation = entries[index].command;
        }
        return {
          actions: filtered.map((action) => ({ action, provider: entry.provider })),
          documentation,
          list: list ?? null,
        };
      } catch (err) {
        if (err?.name === 'Canceled' || err?.message === 'Canceled') throw err;
        return { actions: [], documentation: undefined, list: null };
      }
    }));
    const all = results.flatMap((result) => result.actions);
    const order = Array.from(codeActionSort(all.map((item) => meta(item.action)), false));
    const allActions = order.map((index) => all[index]);
    const validActions = allActions.filter((item) => !item.action.disabled);
    const flags = codeActionSetFlags(validActions.map((item) => meta(item.action)));
    let disposed = false;
    return {
      allActions,
      validActions,
      documentation: results.map((result) => result.documentation).filter(Boolean),
      hasAutoFix: flags.hasAutoFix,
      hasAIFix: flags.hasAIFix,
      allAIFixes: flags.allAIFixes,
      dispose: () => {
        if (disposed) return;
        disposed = true;
        for (const result of results) result.list?.dispose?.();
      },
    };
  }

  /** Collection with the nearby-quick-fix merge of the model. */
  async #collectCodeActions(model, selection, trigger, token) {
    const actions = await this.#getCodeActions(model, selection, trigger, token);
    const kindContains = (parent, child) => !!child && codeActionFilterActions(
      { include: parent, includeSourceActions: true }, [{ kind: child }]).length === 1;
    const nearby = trigger.type === 1
      && (trigger.triggerAction === 'quick fix action'
        || kindContains(trigger.filter?.include ?? '', 'quickfix')
        && trigger.filter?.include !== undefined);
    if (!nearby || token.isCancellationRequested) return actions;
    const foundQuickfix = actions.validActions.some((item) => kindContains('quickfix', item.action.kind)
      && !item.action.isAI);
    if (foundQuickfix) return actions;
    const markers = modelService.markers.read({ resource: model.uri });
    if (!markers.length) return actions;
    const current = selection.getPosition();
    const currentActions = [...actions.validActions];
    const allActions = [...actions.allActions];
    const sets = [actions];
    let distance = Number.MAX_VALUE;
    for (const marker of markers) {
      if (marker.endLineNumber === current.lineNumber
        || marker.startLineNumber === current.lineNumber) {
        const tracked = { lineNumber: marker.endLineNumber, column: marker.endColumn };
        const atMarker = await this.#getCodeActions(model,
          new Selection(tracked.lineNumber, tracked.column, tracked.lineNumber, tracked.column),
          {
            type: trigger.type,
            triggerAction: trigger.triggerAction,
            filter: { include: trigger.filter?.include ?? 'quickfix' },
            autoApply: trigger.autoApply,
            context: {
              notAvailableMessage: trigger.context?.notAvailableMessage || '',
              position: tracked,
            },
          }, token);
        sets.push(atMarker);
        if (token.isCancellationRequested) break;
        if (atMarker.validActions.length) {
          if (!actions.allActions.length) allActions.push(...atMarker.allActions);
          if (Math.abs(current.column - marker.endColumn) < distance) {
            currentActions.unshift(...atMarker.validActions);
          } else {
            currentActions.push(...atMarker.validActions);
          }
        }
        distance = Math.abs(current.column - marker.endColumn);
      }
    }
    const deduped = currentActions.filter((item, index, self) => self.findIndex(
      (other) => other.action.title === item.action.title) === index);
    const order = Array.from(codeActionSort(deduped.map((item) => ({
      kind: item.action.kind,
      isPreferred: !!item.action.isPreferred,
      isAI: !!item.action.isAI,
      diagnostics: item.action.diagnostics,
      disabled: item.action.disabled,
    })), true));
    let disposed = false;
    return {
      allActions,
      validActions: order.map((index) => deduped[index]),
      documentation: actions.documentation,
      hasAutoFix: actions.hasAutoFix,
      hasAIFix: actions.hasAIFix,
      allAIFixes: actions.allAIFixes,
      dispose: () => {
        if (disposed) return;
        disposed = true;
        for (const set of sets) set.dispose();
      },
    };
  }

  /** `LightBulbWidget.update`: placement is the core's. */
  #updateLightbulb(actions, trigger, position, suppressBulb = false) {
    const state = this.#codeActions;
    const model = this.#model;
    if (!actions.validActions.length || !model || !this.hasTextFocus()
      || this.#lightbulbOptions().enabled === 'off' || suppressBulb) {
      state.bulb = { actions, trigger, position, placement: 'hidden' };
      this.#clearGutterLightbulb();
      this.#codeActionSyncWidget();
      return;
    }
    const lineNumber = Math.min(Math.max(1, position.lineNumber), model.getLineCount());
    const column = Math.min(Math.max(1, position.column), model.getLineMaxColumn(lineNumber));
    const tabSize = model.getOptions?.().tabSize ?? this.#tabSize ?? 4;
    const lineContent = model.getLineContent(lineNumber);
    const folded = (line) => this.#hiddenRanges.some(([start, end]) => start < line && line <= end);
    const decorations = this.getLineDecorations(lineNumber) ?? [];
    const hasGlyphDecoration = decorations.some((decoration) => {
      const glyphClass = decoration.options.glyphMarginClassName;
      return glyphClass && !state.gutterIds.includes(decoration.id)
        && !/codicon-gutter-lightbulb|codicon-gutter-sparkle/.test(glyphClass);
    });
    const placement = codeActionLightbulbPlacement({
      lineNumber,
      column,
      lineCount: model.getLineCount(),
      indent: codeActionIndentLevel(lineContent, tabSize),
      spaceWidth: this.getFontInfo().spaceWidth,
      previousLine: lineNumber > 1 ? model.getLineContent(lineNumber - 1) : null,
      currentLine: lineContent,
      nextLine: lineNumber < model.getLineCount()
        ? model.getLineContent(lineNumber + 1) : null,
      previousFolded: folded(lineNumber - 1),
      nextFolded: folded(lineNumber + 1),
      hasGlyphDecoration,
    });
    const info = (forGutter) => codeActionLightbulbInfo({
      validCount: actions.validActions.length,
      hasAutoFix: actions.hasAutoFix,
      hasAIFix: actions.hasAIFix,
      allAIFixes: actions.allAIFixes,
      firstTitle: actions.validActions[0].action.title,
      preferredKbLabel: IS_MAC ? '⌥⇧.' : 'Shift+Alt+.',
      quickFixKbLabel: IS_MAC ? '⌘.' : 'Ctrl+.',
      forGutter,
    });
    if (placement.placement === 'gutter') {
      const gutterInfo = info(true);
      state.bulb = {
        actions, trigger, position, placement: 'gutter',
        iconClass: gutterInfo.icon, title: gutterInfo.title,
        line: lineNumber, column: 1, autoRun: gutterInfo.autoRun,
      };
      const selection = this.getSelection();
      state.gutterIds = this.deltaDecorations(state.gutterIds, [{
        range: new Range(selection.startLineNumber, 1, selection.startLineNumber, 1),
        options: {
          description: 'codicon-gutter-lightbulb-decoration',
          glyphMarginClassName: gutterInfo.icon,
          glyphMargin: { position: 1 },
          stickiness: 1,
        },
      }]);
    } else if (placement.placement === 'content') {
      this.#clearGutterLightbulb();
      const contentInfo = info(false);
      state.bulb = {
        actions, trigger, position, placement: 'content',
        iconClass: contentInfo.icon, title: contentInfo.title,
        line: placement.line, column: placement.column, autoRun: contentInfo.autoRun,
      };
    } else {
      state.bulb = { actions, trigger, position, placement: 'hidden' };
      this.#clearGutterLightbulb();
    }
    this.#codeActionSyncWidget();
  }

  #clearGutterLightbulb() {
    const state = this.#codeActions;
    if (state?.gutterIds.length && this.#model) {
      this.deltaDecorations(state.gutterIds, []);
    }
    if (state) state.gutterIds = [];
  }

  #hideLightbulb() {
    const state = this.#codeActions;
    if (!state) return;
    if (state.bulb) state.bulb = { ...state.bulb, placement: 'hidden' };
    this.#clearGutterLightbulb();
    this.#codeActionSyncWidget();
  }

  /** `showCodeActionList` and the action widget over it. */
  #showCodeActionList(actions, anchor, options) {
    const state = this.#codeActions;
    const actionsToShow = options.includeDisabledActions
      && (state.showDisabled || !actions.validActions.length)
      ? actions.allActions : actions.validActions;
    if (!actionsToShow.length) return;
    const rows = codeActionMenuItems(actionsToShow.map((item) => ({
      title: item.action.title,
      kind: item.action.kind,
      disabled: typeof item.action.disabled === 'string' ? item.action.disabled : undefined,
      isAI: !!item.action.isAI,
      editCount: item.action.edit?.edits?.length ?? 0,
    })), true);
    const candidates = [{
      kind: 'source.organizeImports',
      preferred: false,
      label: IS_MAC ? '⇧⌥O' : 'Shift+Alt+O',
    }];
    const items = rows.map((row) => (row.kind === 'header'
      ? { kind: 'header', label: row.title }
      : {
        kind: 'action',
        item: actionsToShow[row.index],
        label: row.label,
        disabled: row.disabled,
        disabledReason: row.disabledReason,
        groupTitle: row.groupTitle,
        icon: row.icon,
        canPreview: row.canPreview
          || ['refactor.extract', 'refactor.inline', 'refactor.rewrite',
            'refactor.move', 'source'].some((kind) => codeActionFilterActions(
            { include: kind, includeSourceActions: true },
            [{ kind: actionsToShow[row.index].action.kind }]).length === 1),
        description: codeActionKeybindingLabel(
          candidates,
          actionsToShow[row.index].action.kind ?? null,
          !!actionsToShow[row.index].action.isPreferred),
      }));
    const actionBar = [];
    if (!options.fromLightbulb) {
      for (const command of actions.documentation) {
        actionBar.push({
          label: command.title,
          ariaLabel: command.tooltip || command.title,
          run: () => { void this.#executeCommand(command.id, command.arguments ?? []); },
        });
      }
      if (options.includeDisabledActions && actions.validActions.length
        && actions.allActions.length !== actions.validActions.length) {
        actionBar.push(state.showDisabled
          ? {
            label: 'Hide Disabled',
            ariaLabel: 'Hide Disabled',
            run: () => {
              state.showDisabled = false;
              this.#showCodeActionList(actions, anchor, options);
            },
          }
          : {
            label: 'Show Disabled',
            ariaLabel: 'Show Disabled',
            run: () => {
              state.showDisabled = true;
              this.#showCodeActionList(actions, anchor, options);
            },
          });
      }
    }
    state.menu = {
      actions,
      items,
      focusedIndex: items.findIndex((item) => item.kind === 'action' && !item.disabled),
      anchor,
      includeDisabledActions: options.includeDisabledActions,
      fromLightbulb: options.fromLightbulb,
      actionBar,
      keyboardNavigation: false,
      mouseNavigation: false,
      scrollTop: 0,
      listHeight: items.length * 24,
      typeBuffer: '',
      typeTimer: 0,
      suppressBlurUntil: 0,
    };
    this.#codeActionSyncWidget({ focusMenu: true });
    this.#codeActionMenuHighlight();
  }

  #hideCodeActionMenu(focusEditor = true) {
    const state = this.#codeActions;
    if (!state?.menu) return;
    clearTimeout(state.menu.typeTimer);
    state.menu = null;
    if (state.highlightIds.length && this.#model) {
      this.deltaDecorations(state.highlightIds, []);
    }
    state.highlightIds = [];
    this.#codeActionSyncWidget();
    if (focusEditor && !this.#disposed) this.focus();
  }

  /** The focused action's ranges/diagnostics highlight. */
  #codeActionMenuHighlight() {
    const state = this.#codeActions;
    const item = state.menu?.items[state.menu.focusedIndex]?.item;
    let ranges = [];
    if (item) {
      const { ranges: actionRanges, diagnostics } = item.action;
      if (actionRanges?.length) {
        ranges = diagnostics?.length > 1 ? diagnostics : actionRanges;
      } else if (diagnostics?.length) {
        ranges = diagnostics;
      }
    }
    if (this.#model) {
      state.highlightIds = this.deltaDecorations(state.highlightIds, ranges.map((range) => ({
        range,
        options: { description: 'quickfix-highlight', className: 'quickfix-edit-highlight' },
      })));
    }
  }

  #codeActionMenuFocus(index, keyboard = false) {
    const state = this.#codeActions;
    const menu = state.menu;
    if (!menu || index === menu.focusedIndex) return;
    menu.focusedIndex = index;
    menu.keyboardNavigation = keyboard;
    menu.mouseNavigation = !keyboard;
    const rowTop = index * 24;
    if (rowTop < menu.scrollTop) menu.scrollTop = rowTop;
    else if (rowTop + 24 > menu.scrollTop + menu.listHeight) {
      menu.scrollTop = rowTop + 24 - menu.listHeight;
    }
    this.#codeActionSyncWidget();
    this.#codeActionMenuHighlight();
  }

  #codeActionMenuMove(delta) {
    const menu = this.#codeActions.menu;
    if (!menu) return;
    const focusable = menu.items
      .map((item, index) => (item.kind === 'action' && !item.disabled ? index : -1))
      .filter((index) => index >= 0);
    if (!focusable.length) return;
    const at = focusable.indexOf(menu.focusedIndex);
    const next = focusable[(at + delta + focusable.length) % focusable.length];
    menu.keyboardNavigation = true;
    menu.mouseNavigation = false;
    if (next === menu.focusedIndex) this.#codeActionSyncWidget();
    else this.#codeActionMenuFocus(next, true);
  }

  #codeActionMenuAccept(preview = false) {
    const menu = this.#codeActions.menu;
    const item = menu?.items[menu.focusedIndex]?.item;
    if (!item) return;
    this.#hideCodeActionMenu(true);
    void this.#applyCodeAction(item, true, preview);
  }

  /** The menu's keys (`actionList.js` and the action widget). */
  #codeActionMenuKey(event) {
    const menu = this.#codeActions?.menu;
    if (!menu) return false;
    if (!menu.keyboardNavigation
      && ['ArrowDown', 'ArrowUp', 'Enter', 'Escape', ' '].includes(event.key)) {
      menu.keyboardNavigation = true;
      menu.mouseNavigation = false;
      this.#codeActionSyncWidget();
    }
    const mod = IS_MAC ? event.meta : event.ctrl;
    if (event.key === 'ArrowDown' && !event.alt && !event.shift) {
      this.#codeActionMenuMove(1);
      return true;
    }
    if (event.key === 'ArrowUp' && !event.alt && !event.shift) {
      this.#codeActionMenuMove(-1);
      return true;
    }
    if (event.key === 'Enter' && !event.alt && !event.shift) {
      this.#codeActionMenuAccept(mod);
      return true;
    }
    if (event.code === 'Period' && mod && !event.shift && !event.alt) {
      this.#codeActionMenuAccept(false);
      return true;
    }
    if (event.key === 'Escape' && !mod && !event.alt) {
      this.#hideCodeActionMenu(true);
      return true;
    }
    if (event.key === ' ' && !mod && !event.alt && !event.shift) {
      this.#codeActionMenuAccept(false);
      return true;
    }
    if (['ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'].includes(event.key)
      && !mod && !event.alt) {
      return true;
    }
    if (event.key.length === 1 && !mod && !event.alt && !event.ctrl && !event.meta) {
      // Type navigation: jump to the next label with the typed prefix.
      clearTimeout(menu.typeTimer);
      menu.typeBuffer += event.key.toLowerCase();
      menu.typeTimer = setTimeout(() => { menu.typeBuffer = ''; }, 500);
      const count = menu.items.length;
      for (let step = 1; step <= count; step++) {
        const index = (menu.focusedIndex + step) % count;
        const item = menu.items[index];
        if (item.kind === 'action' && !item.disabled
          && item.label.toLowerCase().startsWith(menu.typeBuffer)) {
          this.#codeActionMenuFocus(index, true);
          break;
        }
      }
      return true;
    }
    return false;
  }

  #onCodeActionEvent(event) {
    const state = this.#codeActions;
    switch (event.type) {
      case 'codeActionLightbulbClick': {
        const bulb = state.bulb;
        if (!bulb || bulb.placement !== 'content') return undefined;
        this.focus();
        this.#showCodeActionsFromLightbulb(bulb, {
          x: event.x,
          y: event.y + event.height + Math.floor(this.#lineHeight() / 3)
            + (bulb.line < bulb.position.lineNumber ? this.#lineHeight() : 0),
          width: 0,
          height: 0,
        });
        return undefined;
      }
      case 'codeActionMenuKey':
        return this.#codeActionMenuKey(event);
      case 'codeActionMenuHover': {
        const menu = state.menu;
        if (!menu || (!event.movementX && !event.movementY)) return undefined;
        const item = menu.items[event.index];
        if (item?.kind === 'action' && !item.disabled) {
          if (item.canPreview && !item.previewShown) {
            item.previewShown = true;
            if (event.index === menu.focusedIndex) this.#codeActionSyncWidget();
          }
          this.#codeActionMenuFocus(event.index, false);
        }
        return undefined;
      }
      case 'codeActionMenuClick': {
        const menu = state.menu;
        const item = menu?.items[event.index];
        if (item?.kind === 'action' && !item.disabled) {
          menu.focusedIndex = event.index;
          this.#codeActionMenuAccept(false);
        }
        return undefined;
      }
      case 'codeActionMenuBar':
        state.menu?.actionBar[event.index]?.run();
        return undefined;
      case 'codeActionMenuMouseDown':
        if (state.menu) state.menu.suppressBlurUntil = Date.now() + 1000;
        return undefined;
      case 'codeActionMenuBlur': {
        const menu = state.menu;
        if (!menu) return undefined;
        setTimeout(() => {
          if (state.menu !== menu || this.#disposed) return;
          if (Date.now() < menu.suppressBlurUntil) return;
          if (document.activeElement?.closest?.('.context-view')) return;
          this.#hideCodeActionMenu(true);
        }, 75);
        return undefined;
      }
      case 'codeActionMenuWheel': {
        const menu = state.menu;
        if (!menu) return undefined;
        const max = Math.max(0, menu.items.length * 24 - menu.listHeight);
        menu.scrollTop = Math.min(max, Math.max(0, menu.scrollTop + event.deltaY));
        this.#codeActionSyncWidget();
        return undefined;
      }
      default:
        return undefined;
    }
  }

  /** A mouse down on the gutter lightbulb opens the menu below it. */
  #codeActionGutterMouseDown(event) {
    const bulb = this.#codeActions?.bulb;
    if (!bulb || bulb.placement !== 'gutter' || event.button !== 0) return false;
    const pos = this.#positionFromPoint(event.x, event.y);
    if (!pos || pos.marginKind !== 'glyph' || pos.lineNumber !== bulb.line) return false;
    this.focus();
    const caret = this.#caretBox(bulb.line, 1);
    const top = caret ? caret.top + window.scrollY : event.y + window.scrollY;
    this.#showCodeActionsFromLightbulb(bulb, {
      x: event.x + window.scrollX,
      y: top + this.#lineHeight() + Math.floor(this.#lineHeight() / 3)
        + (bulb.line < bulb.position.lineNumber ? this.#lineHeight() : 0),
      width: 0,
      height: 0,
    });
    return true;
  }

  #showCodeActionsFromLightbulb(bulb, anchor) {
    const actions = bulb.actions;
    if (actions.allAIFixes && actions.validActions.length === 1) {
      void this.#applyCodeAction(actions.validActions[0], false, false);
      return;
    }
    this.#showCodeActionList(actions, anchor,
      { includeDisabledActions: false, fromLightbulb: true });
  }

  /** `applyCodeAction`: resolve, edit, then command. */
  async #applyCodeAction(item, retrigger, preview = false) {
    try {
      if (item.provider?.resolveCodeAction && !item.action.edit) {
        try {
          const token = new CancellationTokenSource().token;
          const resolved = await item.provider.resolveCodeAction(item.action, token);
          if (resolved?.edit) item.action.edit = resolved.edit;
        } catch {
          // Monaco reports the error and keeps the original action.
        }
      }
      if (item.action.edit?.edits?.length) {
        // The standalone bulk-edit service (`#applyBulkEdit`): file
        // and custom edits, stale versions and missing models
        // throw (and the command does not run), snippet text edits
        // apply as literal text, metadata and the preview request
        // are ignored — there is no preview handler standalone.
        const applied = this.#applyBulkEdit(item.action.edit);
        if (!applied.isApplied) return;
      }
      if (item.action.command) {
        try {
          await this.#executeCommand(
            item.action.command.id, item.action.command.arguments ?? []);
        } catch {
          // The notification service shows the message; standalone
          // Rustaco has no notification widget (recorded gap).
        }
      }
    } finally {
      if (retrigger && !this.#disposed) {
        this.#codeActionTrigger({
          type: 2, triggerAction: 'quick fix action', filter: {},
        });
      }
    }
  }

  /** The command service, as far as code actions reach it. */
  async #executeCommand(id, args = []) {
    if (hasCommand(id)) return executeCommandService(id, ...args);
    const registered = globalCommands.get(id);
    if (registered !== undefined) {
      const accessor = () => undefined;
      accessor.get = accessor;
      if (typeof registered === 'function') return registered(accessor, ...args);
      if (typeof registered.run === 'function') return registered.run(accessor, ...args);
    }
    if (CODE_ACTION_IDS.has(id)) return this.#runCodeActionCommand(id, args[0]);
    const action = this.#actions.get(id);
    if (action) return action.run(this, args.length <= 1 ? args[0] : args);
    if (this.#commands?.has(id)) return this.#commands.get(id)(this, ...args);
    throw new Error(`command '${id}' not found`);
  }

  #showCodeActionMessage(text, position) {
    if (!position) return;
    this.#codeActions.message = { text, position };
    this.#codeActionSyncWidget();
  }

  #closeCodeActionMessage() {
    const state = this.#codeActions;
    if (!state?.message) return;
    state.message = null;
    this.#codeActionSyncWidget();
  }

  /** Syncs the Rust widget DOM from the controller state. */
  #codeActionSyncWidget({ focusMenu = false } = {}) {
    const state = this.#codeActions;
    if (!state || !this.#rustView) return;
    const root = this.#root.getBoundingClientRect();
    let lightbulb = null;
    if (state.bulb?.placement === 'content') {
      const caret = this.#caretBox(state.bulb.line, state.bulb.column);
      if (caret) {
        lightbulb = {
          iconClass: state.bulb.iconClass,
          title: state.bulb.title,
          left: Math.round(caret.left - root.left),
          top: Math.round(caret.top - root.top),
          editorWidth: root.width,
        };
      }
    }
    let message = null;
    if (state.message) {
      const { position } = state.message;
      const caret = this.#caretBox(position.lineNumber, position.column);
      if (caret) {
        message = {
          text: state.message.text,
          left: Math.round(caret.left - root.left),
          top: Math.round(caret.bottom - root.top),
          editorWidth: root.width,
        };
      }
    }
    let menu = null;
    if (state.menu) {
      menu = {
        items: state.menu.items.map((item) => (item.kind === 'header'
          ? { kind: 'header', label: item.label }
          : {
            kind: 'action',
            label: item.label,
            ariaLabel: `${item.label}, ${item.groupTitle}`,
            title: item.disabled ? item.label
              : item.previewShown
                ? `Enter to Apply, ${IS_MAC ? '⌘Enter' : 'Ctrl+Enter'} to Preview`
                : 'Enter to Apply',
            iconClass: item.icon ?? 'codicon codicon-light-bulb',
            iconColor: item.icon ? null : 'var(--vscode-editorLightBulb-foreground)',
            description: item.description,
            disabled: item.disabled,
          })),
        focusedIndex: state.menu.focusedIndex,
        keyboardNavigation: state.menu.keyboardNavigation,
        mouseNavigation: state.menu.mouseNavigation,
        scrollTop: state.menu.scrollTop,
        anchorX: state.menu.anchor.x,
        anchorY: state.menu.anchor.y,
        anchorWidth: state.menu.anchor.width ?? 0,
        anchorHeight: state.menu.anchor.height ?? 0,
        bodyWidth: window.innerWidth,
        bodyHeight: window.innerHeight,
        actionBar: state.menu.actionBar.map(({ label, ariaLabel }) => ({ label, ariaLabel })),
        focus: focusMenu,
      };
    }
    if (!lightbulb && !menu && !message && !state.widgetCreated) return;
    state.widgetCreated = true;
    const placement = JSON.parse(this.#rustView.updateCodeActionWidget(
      JSON.stringify({ lightbulb, menu, message })));
    if (state.menu && placement.listHeight) {
      state.menu.listHeight = placement.listHeight;
    }
  }

  /** Scroll/layout: the bulb and message follow their positions. */
  #codeActionRelayout() {
    if (this.#codeActions?.widgetCreated) this.#codeActionSyncWidget();
  }

  /** Detach/dispose: cancel, dispose the set, hide every widget. */
  #codeActionDetach() {
    const state = this.#codeActions;
    if (!state) return;
    clearTimeout(state.autoTimer);
    clearTimeout(state.pendingTimer);
    state.autoTimer = 0;
    state.pendingTimer = 0;
    state.generation++;
    state.tokenSource?.cancel();
    state.triggerType = 0;
    state.active?.dispose();
    state.active = null;
    state.untaken?.dispose();
    state.untaken = null;
    state.supported = '';
    state.message = null;
    if (state.menu) {
      clearTimeout(state.menu.typeTimer);
      state.menu = null;
    }
    if (state.bulb) state.bulb = { ...state.bulb, placement: 'hidden' };
    state.gutterIds = [];
    state.highlightIds = [];
    this.#codeActionSyncWidget();
  }

  // -- Rename, linked editing, word highlighting ----------------------------

  /** Registers the rename/linked/word-highlight actions and
   * contributions, and the listeners their controllers use. */
  #registerRename() {
    for (const [id, label, keybindings, precondition] of RENAME_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings, precondition,
        contextMenuGroupId: id === 'editor.action.rename' ? '1_modification' : undefined,
        contextMenuOrder: id === 'editor.action.rename' ? 1.1 : undefined,
        run: (_editor, args) => this.#runRenameCommand(id, args, true),
      });
    }
    const editor = this;
    this.#contributions.set('editor.contrib.renameController', {
      getId: () => 'editor.contrib.renameController',
      run: () => editor.#runRename(),
      acceptRenameInput: (wantsPreview) => editor.#renameAccept(wantsPreview),
      cancelRenameInput: () => editor.#renameCancel(true),
      focusNextRenameSuggestion: () => editor.#renameFocusCandidate(true),
      focusPreviousRenameSuggestion: () => editor.#renameFocusCandidate(false),
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.linkedEditing', {
      getId: () => 'editor.contrib.linkedEditing',
      updateRanges: (force) => editor.#linkedUpdateRanges(force),
      clearRanges: () => editor.#linkedClearRanges(),
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.wordHighlighter', {
      getId: () => 'editor.contrib.wordHighlighter',
      get wordHighlighter() { return editor.#wordHighlightState(); },
      moveNext: () => editor.#wordHighlightMove(true),
      moveBack: () => editor.#wordHighlightMove(false),
      saveViewState: () => editor.#wordHighlight.decorationIds.length > 0,
      restoreViewState: (state) => { if (state) editor.#wordHighlightRestore(250); },
      dispose: () => {},
    });
    // WordHighlighter's listeners.
    this.#emitters.position.event((e) => {
      const state = this.#wordHighlight;
      if (state.ignorePositionChange) return;
      if (this.#occurrencesHighlight() === 'off') return;
      clearTimeout(state.delayer);
      state.delayer = setTimeout(() => this.#wordHighlightPositionChanged(e), 50);
      if (this.#linked.enabled) this.#linkedScheduleUpdate();
    });
    this.#emitters.focus.event(() => {
      if (this.#occurrencesHighlight() === 'off') return;
      if (!this.#wordHighlight.workerRequest) {
        const state = this.#wordHighlight;
        clearTimeout(state.delayer);
        state.delayer = setTimeout(() => this.#wordHighlightRun(), 50);
      }
    });
    this.#emitters.content.event((e) => {
      this.#linked.lastChanges = e.changes;
      if (this.#model && this.#model.uri.scheme !== 'output') {
        this.#wordHighlightStopAll();
      }
      this.#linkedContentChanged();
    });
    this.#root.addEventListener('focusout', () => {
      setTimeout(() => {
        if (this.#disposed) return;
        if (this.#root.contains(document.activeElement)) return;
        if (document.querySelector('.rustaco-context-menu')) return;
        // onDidBlurEditorWidget: rename cancels, word highlights stop
        // when no editor has the focus.
        if (this.#rename.visible) this.#renameCancel(!document.hasFocus());
        const focused = [...editors].find((other) => other.hasTextFocus()
          || other.#root.contains(document.activeElement));
        if (!focused) this.#wordHighlightStopAll();
      }, 0);
    });
  }

  #occurrencesHighlight() {
    const value = this.#options.occurrencesHighlight;
    return value === 'off' || value === 'multiFile' ? value : 'singleFile';
  }

  #runRenameCommand(id, payload, fromCommand = false) {
    switch (id) {
      case 'editor.action.rename': {
        // The action's precondition: writable and a rename provider.
        // Command arguments may be [uri, position]: Monaco's
        // runCommand opens that resource through the code-editor
        // service, which standalone only succeeds for the attached
        // model (another resource does nothing). A trigger payload
        // is a single argument, so [uri, position] passed to
        // `trigger` does not take this path and renames at the
        // current position, as in Monaco.
        if (fromCommand && Array.isArray(payload) && payload.length >= 2
          && URI.isUri(payload[0]) && Position.isIPosition(payload[1])) {
          if (!this.#model
            || this.#model.uri.toString() !== payload[0].toString()) {
            return undefined;
          }
          this.setPosition(payload[1]);
        }
        if (!this.#model || this.#options.readOnly) return undefined;
        if (!renameProviders.has(this.#model)) return undefined;
        return this.#runRename();
      }
      case 'acceptRenameInput':
        this.#renameAccept(false);
        return undefined;
      case 'acceptRenameInputWithPreview':
        this.#renameAccept(true);
        return undefined;
      case 'cancelRenameInput':
        this.#renameCancel(true);
        return undefined;
      case 'focusNextRenameSuggestion':
        this.#renameFocusCandidate(true);
        return undefined;
      case 'focusPreviousRenameSuggestion':
        this.#renameFocusCandidate(false);
        return undefined;
      case 'editor.action.linkedEditing': {
        if (fromCommand && Array.isArray(payload) && payload.length >= 2
          && URI.isUri(payload[0]) && Position.isIPosition(payload[1])) {
          if (!this.#model
            || this.#model.uri.toString() !== payload[0].toString()) {
            return undefined;
          }
          this.setPosition(payload[1]);
        }
        if (!this.#model || this.#options.readOnly) return undefined;
        if (!renameProviders.has(this.#model)) return undefined;
        return this.#linkedUpdateRanges(true);
      }
      case 'cancelLinkedEditingInput':
        this.#linkedClearRanges();
        return undefined;
      case 'editor.action.wordHighlight.next':
        this.#wordHighlightMove(true);
        return undefined;
      case 'editor.action.wordHighlight.prev':
        this.#wordHighlightMove(false);
        return undefined;
      case 'editor.action.wordHighlight.trigger':
        this.#wordHighlightRestore(250);
        return undefined;
      default:
        return undefined;
    }
  }

  /** `RenameSkeleton`: providers in registry order, the resolve
   * iteration with the word fallback, and the provide iteration. */
  #renameSkeleton(model, position) {
    const providers = renameProviders.ordered(model);
    const skeleton = {
      providers,
      providerIndex: 0,
      hasProvider: () => providers.length > 0,
      async resolveRenameLocation(token) {
        const rejects = [];
        for (skeleton.providerIndex = 0;
          skeleton.providerIndex < providers.length;
          skeleton.providerIndex++) {
            const provider = providers[skeleton.providerIndex];
            if (!provider.resolveRenameLocation) break;
            const result = await provider.resolveRenameLocation(model, position, token);
            const step = renameResolveStep(result ?? null);
            if (step.action === 'continue') continue;
            if (step.action === 'reject') {
              rejects.push(step.reason);
              continue;
            }
            return result;
          }
        skeleton.providerIndex = 0;
        const word = model.getWordAtPosition(position);
        return renameFallbackLocation(
          position.lineNumber, position.column, word, rejects);
      },
      async provideRenameEdits(newName, token) {
        const rejects = [];
        for (let i = skeleton.providerIndex; i < providers.length; i++) {
          const result = await providers[i].provideRenameEdits(
            model, position, newName, token);
          const step = renameProvideStep(result ?? null);
          if (step.action === 'next') {
            rejects.push(step.reason);
            continue;
          }
          return result;
        }
        return renameExhaustedEdits(rejects);
      },
    };
    return skeleton;
  }

  /** `RenameController.run`. */
  async #runRename() {
    const state = this.#rename;
    state.cts?.dispose(true);
    state.cts = new CancellationTokenSource();
    if (!this.#model) return undefined;
    const position = this.getPosition();
    const model = this.#model;
    const skeleton = this.#renameSkeleton(model, position);
    if (!skeleton.hasProvider()) return undefined;
    // Part 1: resolve the rename location. The token cancels when
    // the position or the value changes (EditorStateCancellation).
    const cts1 = new CancellationTokenSource(state.cts.token);
    const cancelOnChange = () => cts1.cancel();
    const positionListener = this.#emitters.position.event(cancelOnChange);
    const contentListener = this.#emitters.content.event(cancelOnChange);
    let location;
    try {
      location = await skeleton.resolveRenameLocation(cts1.token);
    } catch (error) {
      if (typeof error === 'string' || isMarkdownString(error)) {
        this.#showCodeActionMessage(
          (typeof error === 'string' ? error : error.value)
            || 'An unknown error occurred while resolving rename location',
          position);
      }
      return undefined;
    } finally {
      positionListener.dispose();
      contentListener.dispose();
    }
    if (!location) return undefined;
    if (location.rejectReason) {
      this.#showCodeActionMessage(location.rejectReason, position);
      return undefined;
    }
    if (cts1.token.isCancellationRequested) return undefined;
    // Part 2: the input field, then the edits.
    const cts2 = new CancellationTokenSource(state.cts.token);
    // EditorStateCancellationTokenSource: a position move outside
    // the rename range, or a value change, cancels (clicking away
    // closes the input).
    const cts2Position = this.#emitters.position.event((e) => {
      if (!Range.containsPosition(location.range, e.position)) cts2.cancel();
    });
    const cts2Content = this.#emitters.content.event(() => cts2.cancel());
    const disposeCts2 = () => {
      cts2Position.dispose();
      cts2Content.dispose();
      cts2.dispose();
    };
    const nameProviders = newSymbolNameProviders.ordered(model);
    const resolvedNameProviders = await Promise.all(nameProviders.map(
      async (provider) => [provider,
        await provider.supportsAutomaticNewSymbolNamesTriggerKind ?? false]));
    const requestCandidates = (triggerKind, token) => {
      let providers = resolvedNameProviders.slice();
      if (triggerKind === 1) {
        providers = providers.filter(([, supportsAutomatic]) => supportsAutomatic);
      }
      return providers.map(([provider]) => provider.provideNewSymbolNames(
        model, location.range, triggerKind, token));
    };
    const inputResult = await this.#renameGetInput(
      location.range, location.text,
      nameProviders.length > 0 ? requestCandidates : undefined, cts2);
    if (typeof inputResult === 'boolean') {
      if (inputResult) this.focus();
      disposeCts2();
      return undefined;
    }
    this.focus();
    const renameOperation = (async () => {
      let result;
      try {
        result = await Promise.race([
          skeleton.provideRenameEdits(inputResult.newName, cts2.token),
          new Promise((resolve) => {
            cts2.token.onCancellationRequested(() => resolve(undefined));
          }),
        ]);
      } catch {
        // The notification service shows "Rename failed to compute
        // edits"; standalone Rustaco has no notification widget.
        return;
      } finally {
        // cts2 is disposed when the operation settles, below.
      }
      try {
        if (!result || !this.#model) return;
        if (result.rejectReason) return; // notification, as above
        // Collapse the selection to its active end.
        const selection = this.getSelection();
        if (selection) {
          this.setSelection(new Range(
            selection.positionLineNumber, selection.positionColumn,
            selection.positionLineNumber, selection.positionColumn));
        }
        try {
          const applied = this.#applyBulkEdit(result);
          if (applied.ariaSummary) {
            ariaAlert(`Successfully renamed '${location.text}' to `
              + `'${inputResult.newName}'. Summary: ${applied.ariaSummary}`);
          }
        } catch {
          // "Rename failed to apply edits" notification; see above.
        }
      } finally {
        disposeCts2();
      }
    })();
    return renameOperation;
  }

  /** The standalone bulk-edit service: validate everything first,
   * then apply per model with its own undo stop. Throws Monaco's
   * errors for file/custom edits, missing models and stale
   * versions; snippet text edits apply as literal text, as the
   * standalone service does. */
  #applyBulkEdit(edit) {
    const entries = (edit.edits ?? []).map((entry) => {
      const isTextEdit = !!entry && URI.isUri(entry.resource)
        && !!entry.textEdit && typeof entry.textEdit === 'object';
      const isFileEdit = !!entry && !isTextEdit
        && (!!entry.newResource || !!entry.oldResource);
      const model = isTextEdit
        ? modelService.getModel(entry.resource.toString()) : null;
      return {
        resource: entry?.resource?.toString(),
        isTextEdit,
        isFileEdit,
        modelFound: !!model,
        versionId: typeof entry?.versionId === 'number' ? entry.versionId : null,
        modelVersionId: model?.getVersionId() ?? 0,
      };
    });
    const plan = bulkEditPlan(entries);
    if (plan.error) throw new Error(plan.error);
    for (const [resource, indices] of plan.groups) {
      const model = modelService.getModel(resource);
      const operations = indices.map((index) => ({
        range: edit.edits[index].textEdit.range,
        text: edit.edits[index].textEdit.text,
        forceMoveMarkers: true,
      }));
      model.pushStackElement();
      model.pushEditOperations([], operations, () => []);
      model.pushStackElement();
    }
    this.#renderSelections();
    return {
      ariaSummary: `Made ${plan.totalEdits} edits in ${plan.totalFiles} files`,
      isApplied: plan.totalEdits > 0,
      totalEdits: plan.totalEdits,
      totalFiles: plan.totalFiles,
    };
  }

  /** `RenameWidget.getInput`: shows the input and resolves with
   * `{newName, wantsPreview}` or a boolean (focus the editor). */
  #renameGetInput(range, currentName, requestCandidates, cts) {
    const state = this.#rename;
    const geometry = renameInputGeometry(
      range, currentName, this.getSelection(), this.#options.fontSize || 14);
    state.session++;
    state.visible = true;
    state.range = range;
    state.currentName = currentName;
    state.value = currentName;
    state.selectionStart = geometry.start;
    state.selectionEnd = geometry.end;
    state.size = geometry.size;
    state.labelFontSize = geometry.labelFontSize;
    state.candidates = [];
    state.focusedCandidate = -1;
    // The candidate container keeps the size `clearCandidates`
    // left (0x0 after the first session, unset before it).
    state.shownNames = new Set();
    state.isEditingCandidate = false;
    state.requestCandidates = requestCandidates;
    state.button = requestCandidates ? 'sparkle' : 'hidden';
    state.buttonState = null;
    if (requestCandidates) this.#renameRequestCandidates(currentName, false);
    return new Promise((resolve) => {
      const done = (result) => {
        state.accept = null;
        state.cancel = null;
        state.visible = false;
        state.candidates = [];
        state.focusedCandidate = -1;
        state.listHeight = 0;
        state.listWidth = 0;
        state.candidatesCts?.dispose(true);
        state.candidatesCts = null;
        state.shownNames.clear();
        this.#renameSyncWidget();
        resolve(result);
      };
      state.cancel = (focusEditor) => done(focusEditor);
      state.accept = (wantsPreview) => {
        const focused = state.candidates[state.focusedCandidate];
        const newName = focused ? focused.newSymbolName : state.value;
        if (renameAcceptCancels(currentName, newName)) {
          state.cancel?.(true);
          return;
        }
        done({ newName, wantsPreview: false });
      };
      cts.token.onCancellationRequested(() => state.cancel?.(true));
      this.revealLineInCenterIfOutsideViewport(range.startLineNumber);
      this.#renameSyncWidget();
      // Monaco focuses the input after 100ms.
      const session = state.session;
      setTimeout(() => {
        if (!this.#disposed && state.visible && state.session === session) {
          this.#rustView?.focusRenameInput(geometry.start, geometry.end);
        }
      }, 100);
    });
  }

  #renameAccept(wantsPreview) {
    this.#rename.accept?.(wantsPreview);
  }

  #renameCancel(focusEditor) {
    this.#rename.cancel?.(focusEditor);
  }

  #renameFocusCandidate(next) {
    const state = this.#rename;
    if (!state.visible) return;
    const { focus, restore } = renameCandidateFocus(
      state.focusedCandidate, state.candidates.length, next);
    state.focusedCandidate = focus;
    if (restore || focus < 0) {
      state.value = state.currentName;
    } else {
      state.value = state.candidates[focus].newSymbolName;
      state.isEditingCandidate = false;
    }
    this.#renameSyncWidget();
    // The input keeps the focus; Monaco's list focus puts the
    // candidate in the input with the caret at its end.
    const input = this.#root.querySelector('.rename-input');
    if (input && document.activeElement === input) {
      input.value = state.value;
      input.setSelectionRange(state.value.length, state.value.length);
    }
  }

  /** `_requestRenameCandidates`: the button toggles between
   * generating (sparkle) and cancelling (stop). */
  #renameRequestCandidates(currentName, manual) {
    const state = this.#rename;
    if (!state.requestCandidates) return;
    state.candidatesCts?.dispose(true);
    if (state.buttonState === 'stop') {
      state.buttonState = 'sparkle';
      state.button = 'sparkle';
      this.#renameSyncWidget();
      return;
    }
    state.candidatesCts = new CancellationTokenSource();
    const triggerKind = manual ? 0 : 1;
    const candidates = state.requestCandidates(
      triggerKind, state.candidatesCts.token);
    if (candidates.length === 0) {
      state.buttonState = 'sparkle';
      state.button = 'sparkle';
      this.#renameSyncWidget();
      return;
    }
    state.buttonState = 'stop';
    state.button = 'stop';
    this.#renameSyncWidget();
    void this.#renameUpdateCandidates(candidates, currentName);
  }

  async #renameUpdateCandidates(candidates, currentName) {
    const state = this.#rename;
    const results = await Promise.allSettled(candidates);
    if (!state.visible) return;
    state.buttonState = 'sparkle';
    state.button = 'sparkle';
    const names = results.flatMap((result) => (
      result.status === 'fulfilled' && result.value ? result.value : []));
    const kept = Array.from(renameFilterCandidates(
      names.map((name) => name.newSymbolName),
      state.value, currentName, [...state.shownNames]));
    const valid = kept.map((index) => names[index]);
    for (const name of valid) state.shownNames.add(name.newSymbolName);
    if (valid.length < 1) {
      this.#renameSyncWidget();
      return;
    }
    state.candidates = [...state.candidates, ...valid];
    ariaAlert(`Received ${valid.length} rename suggestions`, true);
    // `setCandidates` sizes the list from the layout stored by the
    // last `afterRender` (zero before the first one).
    const size = renameCandidateListSize(
      state.candidates.map((name) => name.newSymbolName),
      state.availableHeight, this.#lineHeight(), state.minimumWidth,
      this.getFontInfo().typicalHalfwidthCharacterWidth);
    state.listHeight = size.height;
    state.listWidth = size.width;
    this.#renameSyncWidget();
  }

  /** Syncs the Rust widget DOM from the controller state. */
  #renameSyncWidget() {
    const state = this.#rename;
    if (!this.#rustView) return;
    if (!state.visible && !state.widgetCreated) return;
    state.widgetCreated = true;
    const rootRect = this.#root.getBoundingClientRect();
    let anchorLeft = 0;
    let anchorTop = 0;
    let preference = [2, 1];
    if (state.range) {
      const caret = this.#caretBox(state.range.startLineNumber, state.range.startColumn);
      if (caret) {
        anchorLeft = caret.left - rootRect.left;
        anchorTop = caret.top - rootRect.top;
      }
      // `getPosition`'s available space, in page coordinates.
      const visibleRanges = this.getVisibleRanges();
      const firstLine = visibleRanges.length
        ? visibleRanges[0].startLineNumber
        : Math.max(1, state.range.startLineNumber - 5);
      const cursorBoxTop = (this.#modelToViewLine(state.range.startLineNumber)
        - this.#modelToViewLine(firstLine)) * this.#lineHeight();
      const editorBoxTop = rootRect.top + window.scrollY;
      state.pxAvailableAbove = cursorBoxTop + editorBoxTop;
      state.pxAvailableBelow = window.innerHeight - state.pxAvailableAbove;
      preference = Array.from(renamePositionPreference(
        state.pxAvailableBelow, this.#lineHeight()));
    }
    const placement = JSON.parse(this.#rustView.updateRenameWidget(JSON.stringify({
      visible: state.visible,
      session: state.session,
      value: state.value,
      selectionStart: state.selectionStart,
      selectionEnd: state.selectionEnd,
      size: state.size,
      preview: false,
      label: `Enter to Rename, ${IS_MAC ? '⌘Enter' : 'Ctrl+Enter'} to Preview`,
      labelFontSize: state.labelFontSize,
      fontFamily: this.#options.fontFamily,
      fontSize: this.#options.fontSize || 14,
      lineHeight: this.#lineHeight(),
      letterSpacing: this.#options.letterSpacing || 0,
      button: state.button,
      candidates: state.candidates.map((name) => ({
        name: name.newSymbolName,
        ai: !!name.tags?.includes(1),
      })),
      focusedCandidate: state.focusedCandidate,
      listHeight: state.listHeight,
      listWidth: state.listWidth,
      anchorLeft,
      anchorTop,
      preference,
      rootPageLeft: rootRect.left + window.scrollX,
      rootPageTop: rootRect.top + window.scrollY,
      rootWidth: rootRect.width,
      windowWidth: window.innerWidth,
      windowHeight: window.innerHeight,
      background: 'var(--vscode-editorWidget-background)',
      shadow: 'var(--vscode-widget-shadow)',
      border: 'var(--vscode-widget-border)',
      foreground: 'var(--vscode-input-foreground)',
      inputBackground: 'var(--vscode-input-background)',
      inputBorder: 'var(--vscode-input-border)',
    })));
    if (state.visible && placement.position) {
      // `afterRender` stores the space the candidate list may use,
      // during the editor's render pass: candidates requested in
      // `getInput` resolve before it, so the first `setCandidates`
      // sizes from the previously stored layout (zero at first).
      const totalAvailable = placement.position === 2
        ? state.pxAvailableBelow : state.pxAvailableAbove;
      const availableHeight = totalAvailable
        - (placement.labelHeight ?? 0) - (placement.inputHeight ?? 0);
      const minimumWidth = placement.inputWidth ?? 0;
      requestAnimationFrame(() => {
        state.availableHeight = availableHeight;
        state.minimumWidth = minimumWidth;
      });
    }
  }

  #onRenameEvent(event) {
    const state = this.#rename;
    switch (event.type) {
      case 'renameInput': {
        if (state.focusedCandidate >= 0) state.isEditingCandidate = true;
        state.candidatesCts?.cancel();
        state.focusedCandidate = -1;
        state.value = event.value;
        this.#renameSyncWidget();
        return undefined;
      }
      case 'renameInputClick': {
        if (state.focusedCandidate >= 0) state.isEditingCandidate = true;
        state.candidatesCts?.cancel();
        state.focusedCandidate = -1;
        this.#renameSyncWidget();
        return undefined;
      }
      case 'renameKey': {
        const mod = IS_MAC ? event.meta && !event.ctrl : event.ctrl && !event.meta;
        if (event.key === 'Enter' && mod) {
          this.#renameAccept(true);
          return true;
        }
        if (event.key === 'Enter' && !event.ctrl && !event.meta
          && !event.shift && !event.alt) {
          this.#renameAccept(false);
          return true;
        }
        if (event.key === 'Escape') {
          this.#renameCancel(true);
          return true;
        }
        if (event.key === 'ArrowDown' && !event.ctrl && !event.meta && !event.alt) {
          this.#renameFocusCandidate(true);
          return true;
        }
        if (event.key === 'ArrowUp' && !event.ctrl && !event.meta && !event.alt) {
          this.#renameFocusCandidate(false);
          return true;
        }
        if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
          state.candidatesCts?.cancel();
          state.focusedCandidate = -1;
          this.#renameSyncWidget();
        }
        return undefined;
      }
      case 'renameButton':
        this.#renameRequestCandidates(state.currentName, true);
        this.#rustView?.focusRenameInput(
          state.selectionStart, state.selectionEnd);
        return undefined;
      case 'renameCandidateHover':
        state.focusedCandidate = event.index;
        state.value = state.candidates[event.index]?.newSymbolName ?? state.value;
        state.isEditingCandidate = false;
        this.#renameSyncWidget();
        return undefined;
      case 'renameCandidateClick':
        state.focusedCandidate = event.index;
        state.isEditingCandidate = false;
        this.#renameAccept(false);
        return undefined;
      case 'renameBlur':
        setTimeout(() => {
          if (this.#disposed || !state.visible) return;
          if (this.#root.contains(document.activeElement)) return;
          this.#renameCancel(!document.hasFocus());
        }, 0);
        return undefined;
      default:
        return undefined;
    }
  }

  // -- Word highlighting ------------------------------------------------------

  #wordHighlightState() {
    const state = this.#wordHighlight;
    return {
      hasDecorations: () => state.decorationIds.length > 0,
      decorations: {
        get length() { return state.decorationIds.length; },
        getRanges: () => state.decorationIds
          .map((id) => this.#model?.getDecorationRange(id)).filter(Boolean),
      },
      moveNext: () => this.#wordHighlightMove(true),
      moveBack: () => this.#wordHighlightMove(false),
      restore: (delay) => this.#wordHighlightRestore(delay),
      stop: () => this.#wordHighlightStopAll(),
    };
  }

  #wordHighlightPositionChanged(e) {
    if (this.#occurrencesHighlight() === 'off') {
      this.#wordHighlightStopAll();
      return;
    }
    // Ignore typing and the like: only api moves and explicit ones.
    if (e.source !== 'api' && e.reason !== CursorChangeReason.Explicit) {
      this.#wordHighlightStopAll();
      return;
    }
    this.#wordHighlightRun();
  }

  #wordHighlightRestore(delay) {
    if (this.#occurrencesHighlight() === 'off') return;
    const state = this.#wordHighlight;
    clearTimeout(state.delayer);
    state.delayer = setTimeout(() => this.#wordHighlightRun(false, delay), 50);
  }

  /** `_run`: validate the query, ask the providers, render after
   * the occurrences delay. */
  async #wordHighlightRun(multiFileConfigChange = false, delay = undefined) {
    const state = this.#wordHighlight;
    const model = this.#model;
    if (!model) return;
    if (!this.hasTextFocus()) {
      if (!wordHighlightQuery) {
        this.#wordHighlightStopAll();
        return;
      }
    } else {
      const selection = this.getSelection();
      if (!selection || selection.startLineNumber !== selection.endLineNumber) {
        wordHighlightQuery = null;
        this.#wordHighlightStopAll();
        return;
      }
      const word = model.getWordAtPosition({
        lineNumber: selection.startLineNumber, column: selection.startColumn,
      });
      if (!occurrenceQueryValid(selection, word)) {
        wordHighlightQuery = null;
        this.#wordHighlightStopAll();
        return;
      }
      wordHighlightQuery = {
        modelUri: model.uri.toString(),
        selection,
      };
    }
    state.lastCursorTime = Date.now();
    if (!wordHighlightQuery || wordHighlightQuery.modelUri !== model.uri.toString()) {
      return;
    }
    if (!multiFileConfigChange) {
      // Already inside a stored highlight: keep it.
      const position = this.getPosition();
      for (const id of state.decorationIds) {
        const range = model.getDecorationRange(id);
        if (range && Range.containsPosition(range, position)) return;
      }
    }
    this.#wordHighlightStopAll(
      multiFileConfigChange ? model.uri.toString() : undefined);
    const requestId = ++state.tokenId;
    state.completed = false;
    state.workerRequest = true;
    const otherModels = this.#wordHighlightOtherModels(model);
    const selection = wordHighlightQuery.selection;
    let value;
    try {
      value = otherModels.length
        ? await this.#occurrencesAcrossModels(model, selection, otherModels)
        : await this.#occurrencesAtPosition(model, selection);
    } catch {
      value = new Map();
    }
    if (requestId !== state.tokenId || this.#disposed) return;
    state.completed = true;
    state.value = value ?? new Map();
    const renderDelay = delay ?? (this.#options.occurrencesHighlightDelay ?? 0);
    const minimumRenderTime = state.lastCursorTime + renderDelay;
    const wait = minimumRenderTime - Date.now();
    if (wait <= 0) {
      this.#wordHighlightRender();
    } else {
      clearTimeout(state.renderTimer);
      state.renderTimer = setTimeout(() => this.#wordHighlightRender(), wait);
    }
  }

  #wordHighlightOtherModels(model) {
    if (this.#occurrencesHighlight() === 'singleFile') return [];
    const others = [];
    for (const editor of editors) {
      const other = editor.getModel();
      if (other && other !== model) others.push(other);
    }
    return others;
  }

  /** `getOccurrencesAtPosition`: first provider with a result, or
   * all of them merged when `occurrencesHighlightFromAllProviders`. */
  async #occurrencesAtPosition(model, selection) {
    const position = selection.getPosition();
    const ordered = documentHighlightProviders.ordered(model);
    const token = new CancellationTokenSource().token;
    if (this.#options.occurrencesHighlightFromAllProviders) {
      let providers = ordered.filter(
        (provider) => provider !== textualHighlightProvider);
      if (!providers.length) providers = ordered;
      const results = await Promise.all(providers.map(async (provider) => {
        try {
          return await provider.provideDocumentHighlights(model, position, token);
        } catch {
          return undefined;
        }
      }));
      const present = results.filter((result) => result !== undefined && result !== null);
      const map = new Map();
      if (present.length) {
        map.set(model.uri.toString(), mergeHighlights(present));
      }
      return map;
    }
    for (const provider of ordered) {
      let result;
      try {
        result = await provider.provideDocumentHighlights(model, position, token);
      } catch {
        result = undefined;
      }
      if (result !== undefined && result !== null) {
        return new Map([[model.uri.toString(), result]]);
      }
    }
    return new Map();
  }

  /** `getOccurrencesAcrossMultipleModels` (multiFile). */
  async #occurrencesAcrossModels(model, selection, otherModels) {
    const position = selection.getPosition();
    const token = new CancellationTokenSource().token;
    for (const provider of multiDocumentHighlightProviders.ordered(model)) {
      // `getOccurrencesAcrossMultipleModels`: other models are
      // filtered to synchronized ones the provider's selector
      // matches. Standalone registers no public multi-document
      // provider API; the textual provider above is the only one,
      // as in Monaco.
      const filteredModels = otherModels.filter((otherModel) =>
        !otherModel.isTooLargeForSyncing?.() && !otherModel.isForSimpleWidget
        && selectorMatches(provider.selector ?? '*', otherModel));
      let result;
      try {
        result = await provider.provideMultiDocumentHighlights(
          model, position, filteredModels, token);
      } catch {
        result = undefined;
      }
      if (result !== undefined && result !== null) {
        const map = new Map();
        for (const [uri, highlights] of result) {
          map.set(uri.toString(), highlights);
        }
        return map;
      }
    }
    return new Map();
  }

  /** `renderDecorations`: the stored ids are replaced, and the
   * decorations collection is set to the same decorations, as
   * Monaco does (so each highlight exists twice). */
  #wordHighlightRender() {
    const state = this.#wordHighlight;
    state.renderTimer = 0;
    for (const editor of editors) {
      const model = editor.getModel();
      if (!model) continue;
      const uri = model.uri.toString();
      if (!state.value.has(uri)) continue;
      const highlights = state.value.get(uri) ?? [];
      const decorations = highlights
        .filter((highlight) => highlight.range)
        .map((highlight) => ({
          range: highlight.range,
          options: highlightDecorationOptions(highlight.kind ?? -1),
        }));
      const oldIds = wordHighlightStoredIds.get(uri) ?? [];
      let newIds = [];
      editor.changeDecorations((accessor) => {
        newIds = accessor.deltaDecorations(oldIds, decorations);
      });
      wordHighlightStoredIds.set(uri, newIds);
      if (decorations.length > 0) {
        editor.#wordHighlight.decorationIds = editor.deltaDecorations(
          editor.#wordHighlight.decorationIds, decorations);
      }
    }
    state.workerRequest = false;
  }

  #wordHighlightRemoveAll(preservedUri = undefined) {
    for (const editor of editors) {
      const model = editor.getModel();
      if (!model || model.uri.toString() === preservedUri) continue;
      const uri = model.uri.toString();
      const stored = wordHighlightStoredIds.get(uri);
      if (!stored) continue;
      editor.removeDecorations(stored);
      wordHighlightStoredIds.delete(uri);
      if (editor.#wordHighlight.decorationIds.length > 0) {
        editor.removeDecorations(editor.#wordHighlight.decorationIds);
        editor.#wordHighlight.decorationIds = [];
        editor.#wordHighlight.workerRequest = false;
      }
    }
  }

  #wordHighlightStopAll(preservedUri = undefined) {
    const state = this.#wordHighlight;
    this.#wordHighlightRemoveAll(preservedUri);
    clearTimeout(state.renderTimer);
    state.renderTimer = 0;
    if (state.workerRequest) {
      state.workerRequest = false;
    }
    if (!state.completed) {
      state.tokenId++;
      state.completed = true;
    }
  }

  #wordHighlightMove(next) {
    const state = this.#wordHighlight;
    const model = this.#model;
    if (!model || !state.decorationIds.length) return;
    const ranges = state.decorationIds
      .map((id) => model.getDecorationRange(id)).filter(Boolean)
      .sort(Range.compareRangesUsingStarts);
    const index = highlightMove(
      ranges, this.getPosition().lineNumber, this.getPosition().column, next);
    if (index < 0) return;
    const destination = ranges[index];
    try {
      state.ignorePositionChange = true;
      this.setPosition(destination.getStartPosition());
      this.#revealRange(destination, RevealType.CenterIfOutsideViewport, true);
      const selection = this.getSelection();
      const word = model.getWordAtPosition({
        lineNumber: selection.startLineNumber, column: selection.startColumn,
      });
      if (word) {
        ariaAlert(`${model.getLineContent(destination.startLineNumber)}, `
          + `${index + 1} of ${ranges.length} for '${word.word}'`);
      }
    } finally {
      state.ignorePositionChange = false;
    }
  }

  // -- Linked editing ---------------------------------------------------------

  /** The registry changed: Monaco reinitializes every editor. */
  linkedProvidersChanged() {
    if (!this.#disposed) this.#linkedReinitialize(false);
  }

  #linkedEnabled() {
    return !!this.#model
      && !!(this.#options.linkedEditing || this.#options.renameOnType)
      && linkedEditingProviders.has(this.#model);
  }

  /** `reinitialize`: enable/disable with the options and providers. */
  #linkedReinitialize(forceRefresh) {
    const state = this.#linked;
    const enabled = this.#linkedEnabled();
    if (enabled === state.enabled && !forceRefresh) return;
    state.enabled = enabled;
    this.#linkedClearRanges();
    clearTimeout(state.timer);
    clearTimeout(state.syncTimer);
    if (!enabled || !this.#model) return;
    void this.#linkedUpdateRanges();
  }

  #linkedClearRanges() {
    const state = this.#linked;
    state.visible = false;
    if (state.decorationIds.length) {
      this.removeDecorations(state.decorationIds);
      state.decorationIds = [];
    }
    state.requestCts?.cancel();
    state.requestCts = null;
    state.requestPosition = null;
  }

  #linkedRanges() {
    const state = this.#linked;
    return state.decorationIds
      .map((id) => this.#model?.getDecorationRange(id)).filter(Boolean);
  }

  /** The content listener: mirror edits inside the reference range,
   * otherwise recompute the ranges (debounced). */
  #linkedContentChanged() {
    const state = this.#linked;
    if (!state.enabled || !this.#model) return;
    if (!state.ignoreChange && state.decorationIds.length > 0) {
      const reference = this.#model.getDecorationRange(state.decorationIds[0]);
      // The changes of the last content event are not kept here;
      // the reference-range test uses the cursor: typing happens
      // inside it. The shell records the event in #linkedLastChanges.
      const changes = state.lastChanges ?? [];
      if (reference && changes.length
        && changes.every((change) => Range.areIntersectingOrTouching(
          reference, change.range))) {
        state.requestVersion = this.#model.getVersionId();
        clearTimeout(state.syncTimer);
        const token = state.syncToken;
        state.syncTimer = setTimeout(() => this.#linkedSyncRanges(token), 0);
        return;
      }
    }
    this.#linkedScheduleUpdate();
  }

  #linkedScheduleUpdate() {
    const state = this.#linked;
    clearTimeout(state.timer);
    state.timer = setTimeout(() => { void this.#linkedUpdateRanges(); },
      linkedEditingDebounce.get(this.#model));
  }

  /** `_syncRanges`: mirror the reference value into the others. */
  #linkedSyncRanges(token) {
    const state = this.#linked;
    if (!this.#model || token !== state.syncToken || !state.decorationIds.length) {
      return;
    }
    const model = this.#model;
    const ranges = this.#linkedRanges();
    const reference = ranges[0];
    if (!reference) return;
    const referenceValue = model.getValueInRange(reference);
    let wordPatternOk = true;
    if (state.wordPattern) {
      const match = referenceValue.match(state.wordPattern);
      wordPatternOk = (match ? match[0].length : 0) === referenceValue.length;
    }
    const mirrors = ranges.slice(1).map((range) => ({
      range, value: model.getValueInRange(range),
    }));
    const sync = linkedSyncEdits(reference, referenceValue, wordPatternOk, mirrors);
    if (sync.clear) {
      this.#linkedClearRanges();
      return;
    }
    if (!sync.edits.length) return;
    try {
      this.popUndoStop();
      state.ignoreChange = true;
      this.executeEdits('linkedEditing', sync.edits);
    } finally {
      state.ignoreChange = false;
    }
  }

  /** `updateRanges`: ask the providers for the ranges at the cursor. */
  async #linkedUpdateRanges(force = false) {
    const state = this.#linked;
    if (!this.#model) {
      this.#linkedClearRanges();
      return;
    }
    const position = this.getPosition();
    if ((!state.enabled && !force) || this.getSelections().length > 1) {
      this.#linkedClearRanges();
      return;
    }
    const model = this.#model;
    const versionId = model.getVersionId();
    if (state.requestPosition && state.requestVersion === versionId) {
      if (position.equals(state.requestPosition)) return;
      if (state.decorationIds.length > 0) {
        const range = model.getDecorationRange(state.decorationIds[0]);
        if (range && Range.containsPosition(range, position)) return;
      }
    }
    if (!state.requestPosition?.equals(position)) {
      const current = state.decorationIds.length
        ? model.getDecorationRange(state.decorationIds[0]) : null;
      if (!current || !Range.containsPosition(current, position)) {
        this.#linkedClearRanges();
      }
    }
    state.requestPosition = position;
    state.requestVersion = versionId;
    const started = Date.now();
    const cts = new CancellationTokenSource();
    state.requestCts = cts;
    let response;
    try {
      response = await this.#linkedEditingRanges(model, position, cts.token);
    } catch {
      if (state.requestCts === cts || !state.requestCts) {
        this.#linkedClearRanges();
      }
      return;
    }
    linkedEditingDebounce.update(model, Date.now() - started);
    if (cts !== state.requestCts) return;
    state.requestCts = null;
    if (versionId !== model.getVersionId() || this.#model !== model) return;
    const ranges = [...(response?.ranges ?? [])];
    state.wordPattern = response?.wordPattern ?? state.languageWordPattern;
    const referenceIndex = linkedReferenceIndex(
      ranges, position.lineNumber, position.column);
    if (referenceIndex < 0) {
      this.#linkedClearRanges();
      return;
    }
    if (referenceIndex !== 0) {
      const [reference] = ranges.splice(referenceIndex, 1);
      ranges.unshift(reference);
    }
    const decorations = ranges.map((range) => ({
      range,
      options: {
        description: 'linked-editing',
        stickiness: 0,
        className: 'linked-editing-decoration',
      },
    }));
    state.visible = true;
    state.decorationIds = this.deltaDecorations(state.decorationIds, decorations);
    state.syncToken++;
  }

  /** `getLinkedEditingRanges`: first provider with ranges. */
  async #linkedEditingRanges(model, position, token) {
    for (const provider of linkedEditingProviders.ordered(model)) {
      let result;
      try {
        result = await provider.provideLinkedEditingRanges(model, position, token);
      } catch {
        result = undefined;
      }
      if (result && Array.isArray(result.ranges) && result.ranges.length > 0) {
        return result;
      }
    }
    return undefined;
  }


  // -- Formatting ---------------------------------------------------------------

  /** Registers the format actions and contributions. */
  #registerFormat() {
    for (const [id, label, keybindings, group, order] of FORMAT_ACTIONS) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings,
        contextMenuGroupId: group, contextMenuOrder: order,
        isSupported: () => this.#formatSupported(id),
        run: () => this.#runFormatAction(id),
      });
    }
    this.#contributions.set('editor.contrib.autoFormat', {
      getId: () => 'editor.contrib.autoFormat',
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.formatOnPaste', {
      getId: () => 'editor.contrib.formatOnPaste',
      dispose: () => {},
    });
  }

  /** The actions' preconditions: writable, and a provider. Format
   * Document also accepts a range provider (as a synthetic document
   * formatter). */
  #formatSupported(id) {
    if (!this.#model || this.#options.readOnly) return false;
    if (id === 'editor.action.formatSelection') {
      return documentRangeFormattingProviders.has(this.#model);
    }
    return documentFormattingProviders.has(this.#model)
      || documentRangeFormattingProviders.has(this.#model);
  }

  /** An action's `run`: unsupported actions resolve without doing
   * anything (`InternalEditorAction.run`). */
  #runFormatAction(id) {
    if (!this.#formatSupported(id)) return Promise.resolve(undefined);
    return id === 'editor.action.formatSelection'
      ? this.#formatSelection()
      : this.#formatDocument();
  }

  /** `trigger` of a format action or of the old `editor.action.format`
   * command, which formats the selection when there is one and the
   * document otherwise. Errors go to `onUnexpectedError`, as the
   * command service's do. */
  #runFormatCommand(id) {
    const run = id === 'editor.action.format'
      ? (this.getSelection()?.isEmpty()
        ? this.#runFormatAction('editor.action.formatDocument')
        : this.#runFormatAction('editor.action.formatSelection'))
      : this.#runFormatAction(id);
    Promise.resolve(run).then(undefined, (error) => {
      setTimeout(() => { throw error; });
    });
    return undefined;
  }

  /** An `EditorStateCancellationTokenSource` for Value and
   * Position: it cancels when the model, its content or the cursor
   * position changes. */
  #formatTokenSource() {
    const source = new CancellationTokenSource();
    const listeners = [
      this.onDidChangeModel(() => source.cancel()),
      this.onDidChangeModelContent(() => source.cancel()),
      this.onDidChangeCursorPosition(() => source.cancel()),
    ];
    return {
      token: source.token,
      get isCancellationRequested() { return source.token.isCancellationRequested; },
      dispose: () => {
        for (const listener of listeners) listener.dispose();
        source.dispose();
      },
    };
  }

  /** The editor worker's `computeMoreMinimalEdits`, with
   * Monaco's 1000ms timeout fallback to the raw edits
   * (web/editor-worker.js). */
  #minimalEdits(model, edits) {
    return computeMoreMinimalEdits(model, edits);
  }

  /** `FormattingEdit.execute`: undo stops around the edits, an
   * end-of-line edit first, and markers that move with the edits
   * except for a single full-model replace, which hopes they stay
   * put. The scroll keeps the cursor's relative position. */
  #applyFormattingEdits(edits, addUndoStops) {
    if (addUndoStops) this.pushUndoStop();
    const scrollTop = this.#scroller.scrollTop;
    const cursorLine = this.getPosition()?.lineNumber ?? null;
    const plan = formatEditPlan(edits);
    if (typeof plan.eol === 'number' && this.#model) {
      this.#model.pushEOL(plan.eol);
    }
    const single = plan.edits.length === 1 ? plan.edits[0] : null;
    const fullReplace = !!single && !!this.#model
      && this.#model.validateRange(single.range)
        .equalsRange(this.#model.getFullModelRange());
    this.executeEdits('formatEditsCommand', plan.edits.map((edit) => ({
      range: Range.lift(edit.range),
      text: edit.text,
      forceMoveMarkers: !fullReplace,
    })));
    if (addUndoStops) this.pushUndoStop();
    if (scrollTop !== 0 && cursorLine !== null && this.getPosition()) {
      const offset = (this.getPosition().lineNumber - cursorLine) * this.#lineHeight();
      if (offset) this.setScrollTop(this.#scroller.scrollTop + offset);
    }
  }

  /** `formatDocumentWithSelectedProvider` + `formatDocumentWithProvider`,
   * with the standalone selector picking the first formatter. */
  async #formatDocument() {
    const model = this.#model;
    if (!model) return;
    const documentProviders = documentFormattingProviders.ordered(model);
    const rangeProviders = documentRangeFormattingProviders.ordered(model);
    const order = formatDocumentOrder(
      documentProviders.map((provider) => ({ extensionId: provider.extensionId ?? null })),
      rangeProviders.map((provider) => ({ extensionId: provider.extensionId ?? null })));
    if (order.length === 0) return;
    const [kind, index] = order[0];
    const provider = kind === 0
      ? documentProviders[index]
      : {
        provideDocumentFormattingEdits: (m, options, token) =>
          rangeProviders[index].provideDocumentRangeFormattingEdits(
            m, m.getFullModelRange(), options, token),
      };
    const cts = this.#formatTokenSource();
    let edits;
    try {
      const rawEdits = await provider.provideDocumentFormattingEdits(
        model, model.getFormattingOptions(), cts.token);
      edits = await this.#minimalEdits(model, rawEdits);
      if (cts.isCancellationRequested) return;
    } finally {
      cts.dispose();
    }
    if (!edits || edits.length === 0) return;
    this.#applyFormattingEdits(edits, true);
    this.revealPositionInCenterIfOutsideViewport(this.getPosition());
  }

  /** `FormatSelectionAction.run`: an empty selection formats its
   * whole line, any other selection is asked as it is. */
  async #formatSelection() {
    const model = this.#model;
    if (!model) return;
    const ranges = formatSelectionRanges(this.getSelections().map((selection) => ({
      range: {
        startLineNumber: selection.startLineNumber,
        startColumn: selection.startColumn,
        endLineNumber: selection.endLineNumber,
        endColumn: selection.endColumn,
      },
      lineMaxColumn: model.getLineMaxColumn(selection.startLineNumber),
    })));
    await this.#formatRanges(ranges);
  }

  /** `formatDocumentRangesWithSelectedProvider` +
   * `formatDocumentRangesWithProvider`. */
  async #formatRanges(rangeOrRanges) {
    const model = this.#model;
    if (!model) return;
    const [provider] = documentRangeFormattingProviders.ordered(model);
    if (!provider) return;
    const cts = this.#formatTokenSource();
    let ranges = formatMergeRanges(rangeOrRanges);
    const computeEdits = async (range) =>
      (await provider.provideDocumentRangeFormattingEdits(
        model, Range.lift(range), model.getFormattingOptions(), cts.token)) || [];
    const allEdits = [];
    const rawEditsList = [];
    try {
      if (typeof provider.provideDocumentRangesFormattingEdits === 'function') {
        const result = (await provider.provideDocumentRangesFormattingEdits(
          model, ranges.map((range) => Range.lift(range)),
          model.getFormattingOptions(), cts.token)) || [];
        rawEditsList.push(result);
      } else {
        for (const range of ranges) {
          if (cts.isCancellationRequested) return;
          rawEditsList.push(await computeEdits(range));
        }
        // Intersecting edits: merge the ranges and ask again.
        for (;;) {
          if (cts.isCancellationRequested) return;
          const pair = formatIntersectingPair(ranges,
            rawEditsList.map((edits) => edits.map((edit) => edit.range)));
          if (!pair) break;
          const edits = await computeEdits(pair.range);
          ranges.splice(pair.j, 1);
          ranges.splice(pair.i, 1);
          ranges.push(pair.range);
          rawEditsList.splice(pair.j, 1);
          rawEditsList.splice(pair.i, 1);
          rawEditsList.push(edits);
        }
      }
      for (const rawEdits of rawEditsList) {
        if (cts.isCancellationRequested) return;
        const minimalEdits = await this.#minimalEdits(model, rawEdits);
        if (minimalEdits) allEdits.push(...minimalEdits);
      }
      if (cts.isCancellationRequested) return;
    } finally {
      cts.dispose();
    }
    if (allEdits.length === 0) return;
    this.#applyFormattingEdits(allEdits, true);
    this.revealPositionInCenterIfOutsideViewport(this.getPosition());
  }

  // -- Format on type (`FormatOnType`) --

  /** `_update`: the session's trigger characters come from the
   * first ordered provider, when the option is on. */
  #formatOnTypeUpdate() {
    this.#format.onTypeTriggerCharacters = null;
    if (!this.#options.formatOnType || !this.#model) return;
    const [support] = onTypeFormattingProviders.ordered(this.#model);
    if (!support || !support.autoFormatTriggerCharacters) return;
    this.#format.onTypeTriggerCharacters = support.autoFormatTriggerCharacters;
  }

  formatOnTypeProvidersChanged() {
    if (!this.#disposed) this.#formatOnTypeUpdate();
  }

  /** `onDidType`: a trigger character as the last typed character
   * formats, with a single empty selection. */
  #formatTyped(text) {
    const triggerCharacters = this.#format.onTypeTriggerCharacters;
    if (!triggerCharacters || !text) return;
    const ch = formatOnTypeTrigger(triggerCharacters, text);
    if (ch === null) return;
    if (!this.#model) return;
    const selections = this.getSelections();
    if (selections.length > 1 || !selections[0].isEmpty()) return;
    const model = this.#model;
    const position = this.getPosition();
    const source = new CancellationTokenSource();
    const listener = this.onDidChangeModelContent((event) => {
      if (formatOnTypeCancels(
        event.changes.map((change) => change.range.endLineNumber),
        event.isFlush, position.lineNumber)) {
        source.cancel();
        listener.dispose();
      }
    });
    this.#onTypeEdits(model, position, ch, source.token)
      .then((edits) => {
        if (source.token.isCancellationRequested) return;
        if (Array.isArray(edits) && edits.length > 0) {
          this.#applyFormattingEdits(edits, true);
        }
      })
      .finally(() => {
        listener.dispose();
        source.dispose(true);
      });
  }

  /** `getOnTypeFormattingEdits`: only the first ordered provider,
   * and only for its trigger characters. A provider that throws
   * synchronously throws out of the typing, as in Monaco; an
   * asynchronous failure is an external error and gives no edits. */
  #onTypeEdits(model, position, ch, token) {
    const [provider] = onTypeFormattingProviders.ordered(model);
    if (!provider) return Promise.resolve(undefined);
    if (provider.autoFormatTriggerCharacters.indexOf(ch) < 0) {
      return Promise.resolve(undefined);
    }
    return Promise.resolve(provider.provideOnTypeFormattingEdits(
      model, position, ch, model.getFormattingOptions(), token))
      .catch((error) => {
        // `onUnexpectedExternalError`.
        setTimeout(() => { throw error; });
        return undefined;
      })
      .then((edits) => this.#minimalEdits(model, edits));
  }

  // -- Format on paste (`FormatOnPaste`) --

  /** `_update`: armed when the option is on, there is a model and
   * a range provider. Not called from the constructor, as in
   * Monaco, so a fresh editor is disarmed until something changes. */
  #formatPasteUpdate() {
    if (!this.#format.pasteReady) return;
    this.#format.pasteArmed = !!this.#options.formatOnPaste && !!this.#model
      && documentRangeFormattingProviders.has(this.#model);
  }

  /** The format contributions are instantiated (idle time, the
   * first interaction, or `getContribution`). */
  #formatContributionsReady() {
    this.#format.pasteReady = true;
  }

  formatPasteProvidersChanged() {
    if (!this.#disposed) this.#formatPasteUpdate();
  }

  /** `onDidPaste`: format the pasted range, silently. */
  #formatPasted(range) {
    if (!this.#format.pasteArmed || !this.#model) return;
    if (this.getSelections().length > 1) return;
    this.#formatRanges([range]).catch((error) => {
      setTimeout(() => { throw error; });
    });
  }

  // -- Go to definition / references / document symbols ---------------------
  //
  // `goToCommands.js`, `peek/referencesController.js`,
  // `link/goToDefinitionAtPosition.js` and the quick outline over
  // the core's references/outline models and the Rust widget DOM.

  #registerGoto() {
    // Only the quick outline is an editor action; the navigation
    // commands are not (`getAction` answers null for them).
    this.#actions.set('editor.action.quickOutline', {
      id: 'editor.action.quickOutline',
      label: 'Go to Symbol...',
      alias: 'Go to Symbol...',
      precondition: null,
      keybindings: [KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.KeyO],
      contextMenuGroupId: 'navigation',
      contextMenuOrder: 3,
      isSupported: () => !!this.#model
        && documentSymbolProviders.has(this.#model),
      run: () => {
        this.#showQuickAccess('@', { itemActivation: 'none' });
      },
    });
    const editor = this;
    this.#contributions.set('editor.contrib.referencesController', {
      getId: () => 'editor.contrib.referencesController',
      get isVisible() { return !!editor.#goto.peek; },
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.gotodefinitionatposition', {
      getId: () => 'editor.contrib.gotodefinitionatposition',
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.messageController', {
      getId: () => 'editor.contrib.messageController',
      showMessage: (message, position) => editor.#showGotoMessage(message, position),
      closeMessage: () => editor.#closeGotoMessage(),
      dispose: () => {},
    });
  }

  /** A go-to provider registry changed: the definition link and
   * the outline cache are stale, and the sticky outline re-asks. */
  gotoProvidersChanged() {
    if (this.#disposed) return;
    this.#goto.outlineCache = null;
    const quickInput = this.#goto.quickInput;
    if (quickInput?.provider === 'outline' && !quickInput.symbols?.length) {
      void this.#outlineProvide(quickInput, this.#model);
    }
    this.#clearDefinitionLink();
    this.#scheduleStickyOutline();
  }

  #gotoSupported(kind) {
    return !!this.#model && GOTO_REGISTRIES[kind].has(this.#model);
  }

  #runGotoCommand(id, payload) {
    // Peek navigation from the preview editor belongs to the
    // outer editor's references controller.
    if (this.#previewOf && [
      'goToNextReference', 'goToPreviousReference', 'closeReferenceSearch',
      'togglePeekWidgetFocus', 'goToNextReferenceFromEmbeddedEditor',
      'goToPreviousReferenceFromEmbeddedEditor', 'closeReferenceSearchEditor',
    ].includes(id)) {
      return this.#previewOf.#runGotoCommand(
        id.replace('FromEmbeddedEditor', '').replace('closeReferenceSearchEditor', 'closeReferenceSearch'),
        payload);
    }
    switch (id) {
      case 'editor.action.quickOutline':
        if (this.#model && documentSymbolProviders.has(this.#model)) {
          this.#showQuickAccess('@', { itemActivation: 'none' });
        }
        return true;
      case 'goToNextReference':
      case 'goToNextReferenceFromEmbeddedEditor':
        this.#peekNextReference(true);
        return true;
      case 'goToPreviousReference':
      case 'goToPreviousReferenceFromEmbeddedEditor':
        this.#peekNextReference(false);
        return true;
      case 'closeReferenceSearch':
      case 'closeReferenceSearchEditor':
        this.#closePeek(true);
        return true;
      case 'togglePeekWidgetFocus':
        this.#togglePeekFocus();
        return true;
      case 'revealReference':
        this.#peekOpenFocused('open');
        return true;
      case 'openReferenceToSide':
        this.#peekOpenFocused('side');
        return true;
      case 'openReference':
        this.#peekOpenFocused('open');
        return true;
      case 'editor.gotoNextSymbolFromResult':
        this.#symbolNavNext();
        return true;
      case 'editor.gotoNextSymbolFromResult.cancel':
        this.#symbolNavCancel();
        return true;
      case 'editor.action.goToLocations':
      case 'editor.action.peekLocations':
      case 'editor.action.findReferences':
      case 'editor.action.showReferences': {
        // `editor.action.goToLocations` and friends: the payload is
        // `[uri, position, locations, multiple, label]`.
        const [uri, position, locations, multiple, label] = payload ?? [];
        const links = (locations ?? []).map(gotoLink).filter(Boolean);
        const model = gotoModel(links, label ?? gotoTitle('locations'));
        const anchor = position ?? this.getPosition();
        if (!anchor) return true;
        if (id === 'editor.action.goToLocations') {
          this.#gotoResult(model, 'locations', anchor, {
            preference: multiple ?? 'peek', alternative: '',
            openInPeek: false, side: false, muteMessage: false,
          });
        } else {
          this.#openPeek(model, anchor, true);
        }
        return true;
      }
      case '_executeDefinitionProvider':
      case '_executeDeclarationProvider':
      case '_executeTypeDefinitionProvider':
      case '_executeImplementationProvider':
      case '_executeReferenceProvider':
      case '_executeDocumentSymbolProvider': {
        void this.#executeProviderCommand(id, payload);
        return true;
      }
      default: {
        const command = GOTO_COMMANDS[id];
        if (!command) return false;
        void this.#navigate(command.kind, {
          peek: !!command.peek || !!payload?.openInPeek,
          side: !!command.side || !!payload?.openToSide,
          compact: !!command.compact,
          muteMessage: !!payload?.muteMessage,
          position: payload?.position,
        });
        return true;
      }
    }
  }

  /** The internal `_execute*Provider` commands: the collected
   * locations (or the top-level symbols) go to the payload's
   * callback, as the command service would answer them. */
  async #executeProviderCommand(id, payload) {
    const [uri, position] = payload ?? [];
    const model = uri ? gotoModelForUri(uri) : this.#model;
    if (!model) return;
    const token = new CancellationTokenSource().token;
    let result;
    if (id === '_executeDocumentSymbolProvider') {
      const outline = await this.#outlineFor(model, token);
      result = outline.topLevel;
    } else {
      const kind = {
        _executeDefinitionProvider: 'definition',
        _executeDeclarationProvider: 'declaration',
        _executeTypeDefinitionProvider: 'typeDefinition',
        _executeImplementationProvider: 'implementation',
        _executeReferenceProvider: 'references',
      }[id];
      const links = await gotoCollect(kind, model, position, token);
      result = links.map((link) => {
        const location = { uri: link.resource, range: link.range };
        if (link.targetSelectionRange) {
          location.targetSelectionRange = link.targetSelectionRange;
        }
        if (link.originSelectionRange) {
          location.originSelectionRange = link.originSelectionRange;
        }
        return location;
      });
    }
    if (typeof payload?.[2] === 'function') payload[2](result);
    return result;
  }

  /** `SymbolNavigationAction.run`: ask the providers at the cursor
   * (cancelling when the value or the position changes), then act
   * on the result. An unsupported command does nothing, as its
   * precondition keeps it from running. */
  async #navigate(kind, options = {}) {
    const model = this.#model;
    if (!model || !this.#gotoSupported(kind)) return;
    const position = options.position ?? this.getPosition();
    if (!position) return;
    const request = ++this.#goto.request;
    const source = new CancellationTokenSource();
    const cancel = () => source.cancel();
    const listeners = [
      this.onDidChangeModel(cancel),
      this.onDidChangeModelContent(cancel),
      this.onDidChangeCursorPosition(cancel),
    ];
    let links;
    try {
      links = await gotoCollect(kind, model, position, source.token, !!options.compact);
    } finally {
      for (const listener of listeners) listener.dispose();
    }
    if (source.token.isCancellationRequested || this.#disposed
      || request !== this.#goto.request || this.#model !== model) {
      return;
    }
    const references = gotoModel(links, gotoTitle(kind));
    const { preference, alternative } = gotoPreference(
      gotoValidateOptions(this.#options.gotoLocation ?? null), kind);
    this.#gotoResult(references, kind, position, {
      preference,
      alternative,
      openInPeek: !!options.peek,
      side: !!options.side,
      muteMessage: !!options.muteMessage,
    });
  }

  /** `SymbolNavigationAction._onResult`. */
  #gotoResult(references, kind, position, options) {
    const count = references.references.length;
    const atResult = count === 1 && references.references[0].uri
      === this.#model?.uri.toString()
      && references.references[0].range.containsPosition(position);
    const decision = gotoDecision({
      count,
      openInPeek: options.openInPeek,
      preference: options.preference,
      atResult,
      hasAlternative: !!options.alternative,
    });
    if (decision === 'message') {
      if (!options.muteMessage && this.#model) {
        const word = this.#model.getWordAtPosition(position);
        this.#showGotoMessage(
          gotoNoResultMessage(kind, word?.word ?? null), position);
      }
      return;
    }
    if (decision === 'alternative') {
      if (!this.#goto.alternativeActive) {
        this.#goto.alternativeActive = true;
        try {
          this.trigger('api', options.alternative);
        } finally {
          this.#goto.alternativeActive = false;
        }
      }
      return;
    }
    if (decision === 'peek') {
      this.#openPeek(references, position, true);
      return;
    }
    const first = references.references[references.first ?? 0];
    if (decision === 'gotoAndPeek') {
      const target = this.#jumpTo(first, options.side);
      (target ?? this).#openPeek(references, {
        lineNumber: first.range.startLineNumber,
        column: first.range.startColumn,
      }, true);
      return;
    }
    // `goto`: jump, and with several results arm peek-less
    // navigation over them.
    this.#jumpTo(first, options.side);
    if (count > 1 && options.preference === 'goto') {
      this.#goto.symbolNav = {
        references,
        index: references.first ?? 0,
      };
      this.#showSymbolNavMessage();
    }
  }

  /** `gotoLocation`: open the reference through the code-editor
   * service, selecting the start of its range, and flash the
   * `symbolHighlight` decoration. Answers the editor that opened
   * it, or null. */
  #jumpTo(reference, side = false) {
    const range = reference.range;
    const selection = new Range(
      range.startLineNumber, range.startColumn,
      range.startLineNumber, range.startColumn);
    const target = this.#openCodeEditor(reference.link.resource, selection, side);
    if (target) {
      target.#flashSymbolHighlight(range);
    }
    return target;
  }

  #flashSymbolHighlight(range) {
    if (!this.#model) return;
    const ids = this.deltaDecorations([], [{
      range,
      options: {
        description: 'symbol-navigate-action-highlight',
        className: 'symbolHighlight',
      },
    }]);
    setTimeout(() => {
      if (!this.#disposed && this.#model) this.deltaDecorations(ids, []);
    }, 350);
  }

  /** The standalone `openCodeEditor`: registered editor openers
   * first (the last registered first), then the default handler,
   * which only opens the attached model (or an `http(s)` resource
   * in a new window). A range selection is set and revealed in the
   * centre; a position likewise. */
  #openCodeEditor(resource, selection, side = false) {
    for (let i = editorOpeners.length - 1; i >= 0; i--) {
      let handled = false;
      try {
        handled = editorOpeners[i].openCodeEditor(this, resource, selection);
      } catch (error) {
        setTimeout(() => { throw error; });
      }
      if (handled) return this;
    }
    if (!this.#model || resource.toString() !== this.#model.uri.toString()) {
      if (resource.scheme === 'http' || resource.scheme === 'https') {
        window.open(resource.toString(), '_blank');
        return this;
      }
      return null;
    }
    if (!selection) {
      this.focus();
    } else if (selection.endLineNumber !== undefined) {
      this.setSelection(selection, 'api');
      this.#revealRange(selection, RevealType.Center, true);
    } else {
      this.setPosition(selection, 'api');
      this.#revealPosition(selection, RevealType.Center);
    }
    this.focus();
    return this;
  }

  #showSymbolNavMessage() {
    // Monaco shows `Symbol X of Y, F12 for next` in the status
    // bar, which the standalone editor does not render; the
    // message text is the core's (`gotoSymbolMessage`).
    const nav = this.#goto.symbolNav;
    if (!nav) return;
    void gotoSymbolMessage(nav.index, nav.references.references.length, 'F12');
  }

  #symbolNavNext() {
    const nav = this.#goto.symbolNav;
    if (!nav) return;
    const groups = nav.references.groups.map((group) => group.children);
    const next = gotoNextReference(groups, nav.index, true);
    if (next === null || next === undefined) return;
    nav.index = next;
    this.#jumpTo(nav.references.references[next], false);
    this.#showSymbolNavMessage();
  }

  #symbolNavCancel() {
    this.#goto.symbolNav = null;
    this.#closeGotoMessage();
  }

  /** Peek-less navigation resets when the cursor leaves the
   * retained references (checked on cursor moves the navigation
   * itself did not make). */
  #symbolNavCursorMoved() {
    const nav = this.#goto.symbolNav;
    if (!nav || !this.#model) return;
    const position = this.getPosition();
    if (!position) return;
    if (gotoSymbolResets(
      nav.references.references.map((reference) => ({
        uri: reference.uri, range: reference.range,
      })),
      this.#model.uri.toString(), position.lineNumber, position.column)) {
      this.#symbolNavCancel();
    }
  }

  /**
   * Monaco's generic `ZoneWidget`: a view zone reserving the height,
   * an overlay node at the zone's top (the Rust view's DOM, or the
   * peek widget's), an arrow decoration, a frame, and a resize
   * sash. `onLayout(widget)` syncs the subclass DOM from
   * `widget.top/height/containerTop/containerHeight/width/left`.
   */
  #zoneWidget(options, onLayout) {
    const editor = this;
    const widget = {
      options: {
        showArrow: true, showFrame: true, className: '',
        frameColor: 'rgb(0, 122, 204)', arrowColor: 'rgb(0, 122, 204)',
        keepEditorSelection: false, isResizeable: false,
        isAccessible: false, ...options,
      },
      visible: false,
      zoneId: null,
      zone: null,
      heightInLines: 0,
      top: 0,
      height: 0,
      containerTop: 0,
      containerHeight: 0,
      width: 0,
      left: 0,
      position: null,
      arrowDecorationIds: [],
      arrowRule: null,
      layout() {
        const lh = editor.#lineHeight();
        const root = editor.#root.getBoundingClientRect();
        const result = zoneWidgetLayout({
          lineHeight: lh,
          editorHeight: root.height,
          heightInLines: this.heightInLines,
          showArrow: this.options.showArrow,
          showFrame: this.options.showFrame,
          frameWidth: this.options.frameWidth,
        });
        this.heightInLines = result.heightInLines;
        this.height = result.heightInLines * lh;
        this.containerTop = result.arrowHeight;
        this.containerHeight = result.containerHeight;
        this.decoratingHeight = result.decoratingHeight;
        this.frameThickness = result.frameThickness;
        this.arrowHeight = result.arrowHeight;
        this.width = Math.max(0, root.width - 14
          - editor.getLayoutInfo().minimap.minimapWidth);
        this.left = 0;
        return result;
      },
      show(rangeOrPosition, heightInLines) {
        const range = Range.isIRange(rangeOrPosition)
          ? Range.lift(rangeOrPosition)
          : new Range(
            rangeOrPosition.lineNumber, rangeOrPosition.column,
            rangeOrPosition.lineNumber, rangeOrPosition.column);
        this.position = range.getStartPosition();
        this.heightInLines = heightInLines;
        this.layout();
        this.hide();
        this.visible = true;
        if (this.options.showArrow) this.showArrow();
        const domNode = document.createElement('div');
        domNode.style.overflow = 'hidden';
        this.zone = {
          afterLineNumber: range.startLineNumber,
          afterColumn: range.startColumn,
          heightInLines: this.heightInLines,
          domNode,
          showInHiddenAreas: this.options.showInHiddenAreas,
          ordinal: this.options.ordinal,
          onDomNodeTop: (top) => {
            this.top = top;
            onLayout(this);
          },
          onComputedHeight: (height) => {
            this.height = height;
            onLayout(this);
          },
        };
        editor.changeViewZones((accessor) => {
          this.zoneId = accessor.addZone(this.zone);
        });
        if (!this.options.keepEditorSelection) {
          editor.setSelection(range, 'api');
        }
        const count = editor.#core.getLineCount();
        if (range.startLineNumber >= count) {
          editor.revealLineNearTop(range.startLineNumber);
        } else {
          editor.revealRange(new Range(
            range.startLineNumber, 1, range.endLineNumber + 1, 1));
        }
        onLayout(this);
      },
      showArrow() {
        const lh = editor.#lineHeight();
        const arrowHeight = Math.round(lh / 3);
        if (!this.arrowRule) {
          const id = ++arrowDecorationCount;
          this.arrowClass = `arrow-decoration-${id}`;
          const style = document.createElement('style');
          style.textContent = `.monaco-editor .${this.arrowClass} {`
            + 'border-style: solid; border-color: transparent;'
            + `border-bottom-color: ${this.options.arrowColor};`
            + `border-width: ${arrowHeight}px;`
            + `bottom: ${-arrowHeight}px !important;`
            + `margin-left: ${-arrowHeight}px; }`;
          document.head.append(style);
          this.arrowRule = style;
        }
        const column = this.position.column === 1 ? 2 : this.position.column;
        this.arrowDecorationIds = editor.deltaDecorations(
          this.arrowDecorationIds, [{
            range: new Range(
              this.position.lineNumber, column,
              this.position.lineNumber, column),
            options: {
              description: 'zone-widget-arrow',
              className: this.arrowClass,
              stickiness: 1,
            },
          }]);
      },
      hide() {
        if (this.zoneId) {
          const id = this.zoneId;
          this.zoneId = null;
          editor.changeViewZones((accessor) => accessor.removeZone(id));
        }
        if (this.arrowDecorationIds.length) {
          editor.deltaDecorations(this.arrowDecorationIds, []);
          this.arrowDecorationIds = [];
        }
        this.visible = false;
      },
      dispose() {
        this.hide();
        this.arrowRule?.remove();
        this.arrowRule = null;
        this.position = null;
      },
      style(colors) {
        Object.assign(this.options, colors);
        if (this.arrowRule) {
          const arrowHeight = Math.round(editor.#lineHeight() / 3);
          this.arrowRule.textContent = `.monaco-editor .${this.arrowClass} {`
            + 'border-style: solid; border-color: transparent;'
            + `border-bottom-color: ${this.options.arrowColor};`
            + `border-width: ${arrowHeight}px;`
            + `bottom: ${-arrowHeight}px !important;`
            + `margin-left: ${-arrowHeight}px; }`;
        }
        onLayout(this);
      },
      /** Sash resize: whole lines, strictly inside the bounds. */
      resize(deltaPx, startHeightInLines) {
        if (!this.options.isResizeable) return;
        const lh = editor.#lineHeight();
        const deltaLines = deltaPx < 0
          ? Math.ceil(deltaPx / lh) : Math.floor(deltaPx / lh);
        const bounds = this.options.resizeBounds
          ?? { minLines: 5, maxLines: 35 };
        const next = startHeightInLines + deltaLines;
        if (next <= bounds.minLines || next >= bounds.maxLines) return;
        if (next === this.heightInLines) return;
        this.heightInLines = next;
        this.layout();
        if (this.zone) {
          this.zone.heightInLines = this.heightInLines;
          editor.changeViewZones((accessor) => {
            accessor.layoutZone(this.zoneId);
          });
        }
        onLayout(this);
      },
    };
    return widget;
  }

  /** `ReferencesController.toggleWidget`: opening closes the
   * widget that is there; asking again over the same range only
   * closes it. The nearest reference to the anchor is selected and
   * shown in the preview; the tree takes the focus unless
   * `peekWidgetDefaultFocus` says the editor. */
  #openPeek(references, anchor, peekMode) {
    const existing = this.#goto.peek;
    if (existing) {
      const sameRange = existing.anchor.lineNumber === anchor.lineNumber;
      this.#closePeek(false);
      if (sameRange) return;
    }
    const nearest = references.references.length
      ? gotoNearestReference(
        references.references.map((reference) => ({
          uri: reference.uri, range: reference.range,
        })),
        this.#model?.uri.toString() ?? '', anchor.lineNumber, anchor.column)
      : null;
    const peek = {
      references,
      anchor,
      peekMode,
      selected: nearest ?? references.first ?? 0,
      focusedRow: 0,
      expanded: new Set(),
      treeFocused: this.getOption('peekWidgetDefaultFocus') !== 'editor',
      previewEditor: null,
      previewUri: null,
      previewDecorations: [],
      rows: [],
    };
    if (references.references.length) {
      peek.expanded.add(references.references[peek.selected].group);
    }
    this.#goto.peek = peek;
    // The peek view is a ZoneWidget: it reserves real view-zone
    // height below the anchor line and reveals the anchor range.
    peek.zoneWidget = this.#zoneWidget({
      showFrame: false, showArrow: true, isResizeable: true,
      isAccessible: true, keepEditorSelection: true,
    }, () => this.#gotoSyncWidget());
    peek.zoneWidget.show(
      new Range(anchor.lineNumber, anchor.column,
        anchor.lineNumber, anchor.column),
      peekLayout.height);
    this.#gotoSyncWidget();
    if (references.references.length) {
      this.#peekShowReference(peek.selected);
    }
    if (peek.treeFocused) this.#rustView?.focusPeekTree();
    else peek.previewEditor?.focus();
    this.#gotoSyncWidget();
  }

  #closePeek(focusEditor) {
    const peek = this.#goto.peek;
    if (!peek) return;
    this.#goto.peek = null;
    peek.zoneWidget?.dispose();
    peek.zoneWidget = null;
    if (peek.previewEditor) {
      peek.previewEditor.dispose();
      peek.previewEditor = null;
    }
    this.#gotoSyncWidget();
    if (focusEditor && !this.#disposed) this.focus();
  }

  /** The tree rows of the peek widget: each file group, with its
   * references when expanded. */
  #peekRows(peek) {
    const rows = [];
    // With a single file group the tree root is the group and no
    // file row shows; the references are the top level.
    if (peek.references.groups.length === 1) {
      for (const reference of peek.references.groups[0].children) {
        rows.push({ type: 'reference', reference, group: 0 });
      }
      return rows;
    }
    peek.references.groups.forEach((group, groupIndex) => {
      rows.push({ type: 'file', group: groupIndex });
      if (peek.expanded.has(groupIndex)) {
        for (const reference of group.children) {
          rows.push({ type: 'reference', reference, group: groupIndex });
        }
      }
    });
    return rows;
  }

  #peekRowSync(peek, row) {
    const { references } = peek;
    if (row.type === 'file') {
      const group = references.groups[row.group];
      const link = references.references[group.children[0]].link;
      const names = gotoResourceNames(link.path, link.authority);
      return {
        kind: 'file',
        ariaLabel: gotoFileAria(group.children.length, names.basename, link.fsPath),
        level: 1,
        expanded: peek.expanded.has(row.group),
        selected: false,
        focused: false,
        name: names.basename,
        description: names.dirname,
        count: group.children.length,
        before: '', highlight: '', after: '',
      };
    }
    const reference = references.references[row.reference];
    const preview = gotoPreview(reference.link, reference.range);
    const names = gotoResourceNames(reference.link.path, reference.link.authority);
    const value = preview?.value ?? '';
    const highlight = preview?.highlight ?? { start: 0, end: 0 };
    return {
      kind: 'reference',
      ariaLabel: gotoReferenceAria(
        preview ? value : null, names.basename, reference.range),
      level: peek.references.groups.length === 1 ? 1 : 2,
      expanded: false,
      selected: row.reference === peek.selected,
      focused: false,
      name: '', description: '', count: 0,
      before: value.slice(0, highlight.start),
      highlight: value.slice(highlight.start, highlight.end),
      after: value.slice(highlight.end),
    };
  }

  /** Show a reference in the preview pane: the preview editor
   * (created on first use, inheriting this editor's options) gets
   * the reference's model, the selection at its range start, and
   * the `reference-decoration` decorations of its file. */
  #peekShowReference(index) {
    const peek = this.#goto.peek;
    if (!peek) return;
    peek.selected = index;
    const reference = peek.references.references[index];
    if (!reference) return;
    const model = gotoModelForUri(reference.link.resource);
    const container = this.#root.querySelector('.reference-zone-widget .preview');
    if (!container) return;
    if (!peek.previewEditor) {
      const { model: _model, value: _value, language: _language, ...options } = this.#options;
      peek.previewEditor = new StandaloneEditor(container, {
        ...options,
        __rustacoPreviewOf: this,
        model: model ?? undefined,
        minimap: { enabled: false },
        scrollBeyondLastLine: false,
        overviewRulerLanes: 2,
        fixedOverflowWidgets: true,
      });
      peek.previewUri = model?.uri.toString() ?? null;
    } else if (model && peek.previewUri !== model.uri.toString()) {
      peek.previewEditor.setModel(model);
      peek.previewUri = model.uri.toString();
    }
    const preview = peek.previewEditor;
    if (model && preview.getModel() === model) {
      const range = reference.range;
      preview.setSelection(new Selection(
        range.startLineNumber, range.startColumn,
        range.startLineNumber, range.startColumn), 'api');
      preview.revealRangeInCenter(range);
      const decorations = peek.references.groups[reference.group].children
        .map((child) => ({
          range: peek.references.references[child].range,
          options: {
            description: 'reference-decoration',
            stickiness: TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
            className: 'reference-decoration',
          },
        }));
      peek.previewDecorations = preview.deltaDecorations(
        peek.previewDecorations, decorations);
    }
    // The focused row follows the selection when the tree is
    // driven by navigation commands.
    const rows = this.#peekRows(peek);
    const rowIndex = rows.findIndex(
      (row) => row.type === 'reference' && row.reference === index);
    if (rowIndex >= 0) peek.focusedRow = rowIndex;
  }

  /** Open the focused reference (`onDidSelectReference`): `open`
   * goes to it (keeping the peek in peek mode), `side` opens to
   * the side, `show` only previews it. */
  #peekOpenReference(index, kind) {
    const peek = this.#goto.peek;
    if (!peek) return;
    const reference = peek.references.references[index];
    if (!reference) return;
    if (kind === 'show') {
      this.#peekShowReference(index);
      this.#gotoSyncWidget();
      return;
    }
    const anchor = {
      lineNumber: reference.range.startLineNumber,
      column: reference.range.startColumn,
    };
    const references = peek.references;
    const peekMode = peek.peekMode;
    if (peekMode && kind === 'open') {
      // Go there and keep the peek open at the target.
      this.#jumpTo(reference, false);
      peek.anchor = anchor;
      this.#peekShowReference(index);
      this.#gotoSyncWidget();
      if (peek.treeFocused) this.#rustView?.focusPeekTree();
      return;
    }
    this.#closePeek(false);
    this.#jumpTo(reference, kind === 'side');
    void references;
  }

  #peekOpenFocused(kind) {
    const peek = this.#goto.peek;
    if (!peek) return;
    const rows = this.#peekRows(peek);
    const row = rows[peek.focusedRow];
    if (!row) return;
    if (row.type === 'file') {
      if (kind === 'open') this.#peekToggleGroup(row.group);
      return;
    }
    this.#peekOpenReference(row.reference, kind === 'open' ? 'show' : kind);
  }

  #peekToggleGroup(group) {
    const peek = this.#goto.peek;
    if (!peek) return;
    if (peek.expanded.has(group)) peek.expanded.delete(group);
    else peek.expanded.add(group);
    this.#gotoSyncWidget();
  }

  /** `goToNextReference` / `goToPreviousReference`: move to the
   * next reference from the widget's anchor, keeping the peek
   * open, and restore the focus to where it was. */
  #peekNextReference(next) {
    const peek = this.#goto.peek;
    if (!peek || !peek.references.references.length) return;
    const groups = peek.references.groups.map((group) => group.children);
    const target = gotoNextReference(groups, peek.selected, next);
    if (target === null || target === undefined) return;
    const reference = peek.references.references[target];
    const wasTreeFocused = peek.treeFocused;
    // Monaco hides the widget, jumps, then shows it again at the
    // reference, so the reveal runs without the zone height.
    peek.zoneWidget?.hide();
    this.#jumpTo(reference, false);
    peek.anchor = {
      lineNumber: reference.range.startLineNumber,
      column: reference.range.startColumn,
    };
    peek.zoneWidget?.show(
      new Range(peek.anchor.lineNumber, peek.anchor.column,
        peek.anchor.lineNumber, peek.anchor.column),
      peekLayout.height);
    if (!peek.expanded.has(reference.group)) {
      peek.expanded.add(reference.group);
    }
    this.#peekShowReference(target);
    this.#gotoSyncWidget();
    if (wasTreeFocused) this.#rustView?.focusPeekTree();
    else peek.previewEditor?.focus();
  }

  #togglePeekFocus() {
    const peek = this.#goto.peek;
    if (!peek) return;
    peek.treeFocused = !peek.treeFocused;
    if (peek.treeFocused) this.#rustView?.focusPeekTree();
    else peek.previewEditor?.focus();
    this.#gotoSyncWidget();
  }

  /** The message controller's inline message at a position. A
   * sticky message (peek-less navigation) stays until cancelled;
   * the others close on the next cursor move or key, as Monaco's
   * do. */
  #showGotoMessage(text, position, sticky = false) {
    if (!position) return;
    this.#goto.message = { text, position, sticky };
    clearTimeout(this.#goto.messageTimer);
    this.#gotoSyncWidget();
  }

  #closeGotoMessage() {
    if (!this.#goto.message) return;
    this.#goto.message = null;
    this.#gotoSyncWidget();
  }

  /** The outline model of a model (`OutlineModel.create` through
   * the outline service's cache): the ordered providers are asked,
   * errors count as empty groups, and the result is cached by
   * model version. */
  async #outlineFor(model, token) {
    const cache = this.#goto.outlineCache;
    if (cache && cache.uri === model.uri.toString()
      && cache.versionId === model.getVersionId()) {
      return cache.outline;
    }
    const providers = documentSymbolProviders.ordered(model);
    const groups = [];
    for (const provider of providers) {
      let symbols = [];
      try {
        symbols = await provider.provideDocumentSymbols(model, token) ?? [];
      } catch (error) {
        setTimeout(() => { throw error; });
      }
      groups.push({
        displayName: provider.displayName ?? null,
        symbols: symbols.map((symbol) => this.#symbolSync(symbol)),
      });
    }
    const outline = gotoOutlineModel(groups);
    outline.flat = outline.flat.map((symbol) => ({
      ...symbol,
      range: Range.lift(symbol.range),
      selectionRange: Range.lift(symbol.selectionRange),
    }));
    outline.topLevel = outline.topLevel.map((symbol) => ({
      ...symbol,
      range: Range.lift(symbol.range),
      selectionRange: Range.lift(symbol.selectionRange),
      children: symbol.children?.map((child) => ({
        ...child,
        range: Range.lift(child.range),
        selectionRange: Range.lift(child.selectionRange),
      })),
    }));
    if (!token?.isCancellationRequested) {
      this.#goto.outlineCache = {
        uri: model.uri.toString(),
        versionId: model.getVersionId(),
        outline,
      };
    }
    return outline;
  }

  #symbolSync(symbol) {
    return {
      name: symbol.name,
      detail: symbol.detail ?? '',
      kind: symbol.kind,
      tags: symbol.tags ?? [],
      containerName: symbol.containerName ?? '',
      range: symbol.range,
      selectionRange: symbol.selectionRange,
      children: (symbol.children ?? []).map((child) => this.#symbolSync(child)),
    };
  }

  /** Sticky scroll asks the document symbol providers for its
   * outline model (on attach, on provider changes, and debounced
   * after content changes), bypassing the outline cache. The
   * symbols are kept for the sticky lines; the request itself is
   * Monaco's, so provider traces match. */
  #scheduleStickyOutline() {
    if (this.#options.stickyScroll?.enabled === false) return;
    clearTimeout(this.#goto.stickyTimer);
    this.#goto.stickyTimer = setTimeout(() => {
      void this.#stickyOutline();
    }, 50);
  }

  async #stickyOutline() {
    const model = this.#model;
    if (!model || this.#disposed) return;
    if (!documentSymbolProviders.has(model)) {
      this.#goto.stickySymbolGroups = null;
      this.#sticky.treeVersion++;
      this.#render();
      return;
    }
    const token = new CancellationTokenSource().token;
    const providers = documentSymbolProviders.ordered(model);
    const groups = [];
    for (const provider of providers) {
      let symbols = [];
      try {
        symbols = await provider.provideDocumentSymbols(model, token) ?? [];
      } catch (error) {
        setTimeout(() => { throw error; });
      }
      groups.push({
        displayName: provider.displayName ?? null,
        symbols,
      });
    }
    if (this.#model !== model || this.#disposed) return;
    // Sticky scroll reads only the compact rows below; building
    // the full outline model here (as quick outline does) would
    // round-trip every symbol through the core on each edit.
    this.#goto.stickySymbolGroups = groups.map((group) => [
      group.displayName ?? '',
      this.#stickySymbolRows(group.symbols),
    ]);
    this.#sticky.treeVersion++;
    this.#render();
  }

  /** Register the quick-access actions and the core actions the
   * palette lists, and wire the preconditions Monaco evaluates
   * for `getSupportedActions` (hover/code-action/rename/inline/
   * find visibility) onto the actions registered earlier. */
  #registerQuickAccess() {
    for (const [id, label, keybindings, writable, description]
      of CORE_ACTIONS) {
      if (this.#actions.has(id)) continue;
      this.#actions.set(id, {
        id,
        label,
        alias: label,
        precondition: null,
        keybindings,
        contextMenuGroupId: id === 'editor.action.quickCommand'
          ? 'z_commands' : null,
        contextMenuOrder: id === 'editor.action.quickCommand' ? 1 : null,
        metadata: description ? { description } : undefined,
        isSupported: id === 'editor.action.changeAll'
          ? () => !!this.#model && !this.#options.readOnly
            && this.hasTextFocus()
          : writable
            ? () => !!this.#model && !this.#options.readOnly
            : anchorActions.has(id)
              ? () => this.#goto.anchorSet
              : () => true,
        run: (args) => {
          if (QUICK_ACCESS_IDS.has(id)) this.#runQuickAccessCommand(id, args);
          else this.trigger('api', id);
        },
      });
    }
    const supported = (id, isSupported) => {
      const action = this.#actions.get(id);
      if (action && !action.isSupported) action.isSupported = isSupported;
    };
    const hoverVisible = () => !!this.#hover?.currentResult;
    const hoverFocused = () => !!this.#hover?.hoverFocused;
    for (const id of [
      'editor.action.increaseHoverVerbosityLevel',
      'editor.action.decreaseHoverVerbosityLevel',
    ]) supported(id, hoverVisible);
    for (const id of [
      'editor.action.scrollUpHover', 'editor.action.scrollDownHover',
      'editor.action.scrollLeftHover', 'editor.action.scrollRightHover',
      'editor.action.pageUpHover', 'editor.action.pageDownHover',
      'editor.action.goToTopHover', 'editor.action.goToBottomHover',
    ]) supported(id, hoverFocused);
    // Refactor/source are supported whenever a code-action
    // provider exists for the model (Monaco's
    // `editorHasCodeActionsProvider`); the kind-specific actions
    // follow the providers' declared kinds, read live so
    // registration and disposal take effect at once.
    const hasCodeActionProvider = () => !!this.#model
      && this.#codeActionProvidersFor(this.#model).length > 0;
    const codeActionKind = (kind) => () => !!this.#model
      && codeActionSupportedContains(this.#codeActions?.supported ?? '', kind);
    supported('editor.action.refactor', hasCodeActionProvider);
    supported('editor.action.sourceAction', hasCodeActionProvider);
    supported('editor.action.organizeImports',
      codeActionKind('source.organizeImports'));
    supported('editor.action.autoFix', codeActionKind('quickfix'));
    supported('editor.action.fixAll', codeActionKind('source.fixAll'));
    // Built-in action metadata (`ICommandMetadata`), as Monaco
    // registers it; user actions carry none.
    for (const [id, metadata] of Object.entries(ACTION_METADATA)) {
      const action = this.#actions.get(id);
      if (action) action.metadata = metadata;
    }
    const renameSupported = () => !!this.#model && !this.#options.readOnly
      && renameProviders.has(this.#model);
    supported('editor.action.rename', renameSupported);
    supported('editor.action.linkedEditing', renameSupported);
    const inlineVisible = () => !!this.#inline?.ghost;
    for (const id of [
      'editor.action.inlineSuggest.acceptNextLine',
      'editor.action.inlineSuggest.acceptNextWord',
      'editor.action.inlineSuggest.commit',
      'editor.action.inlineSuggest.commitAlternativeAction',
      'editor.action.inlineSuggest.hide',
      'editor.action.inlineSuggest.jump',
      'editor.action.inlineSuggest.showNext',
      'editor.action.inlineSuggest.showPrevious',
      'editor.action.inlineSuggest.dev.extractRepro',
    ]) supported(id, inlineVisible);
    supported('editor.action.goToMatchFindAction',
      () => !!this.#findState?.isRevealed);
    const writable = () => !!this.#model && !this.#options.readOnly;
    for (const id of [
      'editor.action.commentLine', 'editor.action.addCommentLine',
      'editor.action.removeCommentLine', 'editor.action.blockComment',
      'editor.action.triggerSuggest',
      'editor.action.inlineSuggest.trigger',
      'editor.action.inPlaceReplace.up', 'editor.action.inPlaceReplace.down',
    ]) supported(id, writable);
    const hasWordHighlights = () => this.#wordHighlight.decorationIds.length > 0;
    supported('editor.action.wordHighlight.next', hasWordHighlights);
    supported('editor.action.wordHighlight.prev', hasWordHighlights);
    // Monaco's aliases for these two differ from their labels.
    const hideHover = this.#actions.get('editor.action.hideHover');
    if (hideHover) hideHover.alias = 'Hide Content Hover';
    const devExtract = this.#actions.get(
      'editor.action.inlineSuggest.dev.extractRepro');
    if (devExtract) {
      devExtract.alias = 'Developer: Inline Suggest Extract Repro';
    }
    this.#contributions.set('editor.controller.quickInput', {
      getId: () => 'editor.controller.quickInput',
      dispose: () => {},
    });
  }

  // -- Quick access / quick input -------------------------------------------
  //
  // `platform/quickinput` (the controller, the widget behaviour)
  // and the standalone providers of `editor/contrib/quickAccess`:
  // help (the default provider, `?` in spirit), commands (`>`, the
  // F1 palette), go to line/offset (`:`/`::`) and go to symbol
  // (`@`, `@:` by category). There is no workspace-symbol provider
  // in the standalone editor. The filtering, scoring, parsing,
  // command picks and focus navigation are the core's
  // (`quick_access.rs`); the widget DOM is the Rust view's
  // (`goto_widget.rs`); this is Monaco's controller glue. The
  // quick-input service's `pick`/`input` (the indentation tab-size
  // pick, the find go-to-match input) share the same widget.

  /** `editor.action.quickCommand` / `gotoLine` / `gotoOffset` and
   * the indentation quick-pick actions. */
  #runQuickAccessCommand(id, args) {
    switch (id) {
      case 'editor.action.quickCommand':
        this.#showQuickAccess('>');
        return true;
      case 'editor.action.gotoLine':
        this.#showQuickAccess(':');
        return true;
      case 'editor.action.gotoOffset':
        this.#showQuickAccess('::');
        return true;
      case 'editor.action.indentUsingTabs':
        this.#indentationPick(false, false);
        return true;
      case 'editor.action.indentUsingSpaces':
        this.#indentationPick(true, false);
        return true;
      case 'editor.action.changeTabDisplaySize':
        this.#indentationPick(undefined, true);
        return true;
      case 'editor.action.showContextMenu': {
        const position = this.getPosition();
        const caret = position
          ? this.#caretBox(position.lineNumber, position.column) : null;
        const rect = this.#root.getBoundingClientRect();
        this.#showContextMenu({
          x: caret ? caret.left : rect.left + 40,
          y: caret ? caret.bottom : rect.top + 40,
        });
        return true;
      }
      case 'editor.action.toggleHighContrast': {
        const info = currentThemeInfo();
        setTheme(info.id === 'hc-black' ? 'vs' : 'hc-black');
        return true;
      }
      case 'editor.action.pasteAs': {
        let preference;
        if (args && 'kind' in args) preference = { only: args.kind };
        else if (args && 'preferences' in args) {
          preference = { preferences: args.preferences };
        }
        void this.#pasteAs(preference);
        return true;
      }
      case 'editor.action.pasteAsText':
        void this.#pasteAs({ providerId: 'text' });
        return true;
      case 'editor.action.clipboardCopyWithSyntaxHighlightingAction':
      case 'editor.action.inspectTokens':
      case 'editor.action.forceRetokenize':
      case 'editor.action.debugEditorGpuRenderer':
        // Registered as Monaco registers them; copy-with-syntax
        // needs the clipboard HTML path, and the developer actions
        // need the token inspector / GPU renderer (recorded gaps).
        return true;
      default:
        return false;
    }
  }

  /** The indentation actions (`indentation.js`): after 50ms, pick
   * a tab size 1..8 for the current file. */
  #indentationPick(insertSpaces, displaySizeOnly) {
    const model = this.#model;
    if (!model) return;
    const { picks, activeIndex, placeHolder } = quickAccessIndentationPicks(
      this.#options.tabSize ?? 4, model.getOptions().tabSize);
    setTimeout(() => {
      if (this.#disposed || this.#model !== model) return;
      this.#quickPick(picks.map((pick) => ({
        ...pick,
        ariaLabel: pick.description
          ? `${pick.label}, ${pick.description}` : pick.label,
      })), {
        placeholder: placeHolder,
        activeIndex,
        onAccept: (pick) => {
          const tabSize = Number(pick.id);
          if (displaySizeOnly) {
            model.updateOptions({ tabSize });
          } else {
            model.updateOptions({ tabSize, indentSize: tabSize, insertSpaces });
          }
        },
      });
    }, 50);
  }

  /** `QuickAccessController.show`: open (or switch) the quick
   * access for `value`, whose prefix picks the provider. */
  #showQuickAccess(value, options = {}) {
    const resolved = quickAccessProvider(value);
    const current = this.#goto.quickInput;
    if (current && current.kind === 'pick'
      && current.provider === resolved.id
      && QUICK_ACCESS_PROVIDERS.has(current.provider)) {
      // Already showing this provider: apply the value only when
      // it is more specific than the prefix and not preserved,
      // and always adjust the selection.
      if (value !== resolved.prefix && !options.preserveValue) {
        current.value = value;
        current.session = ++this.#goto.quickSession;
        this.#quickInputUpdate(current, 'first');
      }
      current.selectionStart = options.preserveValue
        ? current.value.length : resolved.prefix.length;
      current.selectionEnd = current.value.length;
      current.session = ++this.#goto.quickSession;
      this.#gotoSyncWidget();
      this.#rustView?.focusOutlineInput();
      return;
    }
    let nextValue = value;
    if (!options.preserveValue && current
      && QUICK_ACCESS_PROVIDERS.has(current.provider)) {
      // Carry the visible filter over to the new prefix.
      const filter = current.value.slice(current.prefix.length);
      if (filter) nextValue = resolved.prefix + filter;
    }
    this.#quickInputOpen({
      kind: 'pick',
      provider: resolved.id,
      prefix: resolved.prefix,
      value: nextValue,
      selectionStart: options.preserveValue
        ? nextValue.length : resolved.prefix.length,
      selectionEnd: nextValue.length,
      itemActivation: options.itemActivation ?? 'first',
    });
  }

  /** The quick-input service's `pick` (a generic quick pick). */
  #quickPick(items, options = {}) {
    this.#quickInputOpen({
      kind: 'pick',
      provider: 'pick',
      prefix: '',
      value: '',
      selectionStart: 0,
      selectionEnd: 0,
      itemActivation: 'first',
      placeholder: options.placeholder ?? '',
      items,
      activeIndex: options.activeIndex ?? -1,
      onAccept: options.onAccept,
      onHide: options.onHide,
    });
  }

  /** The quick-input service's `input` (a generic input box). */
  #quickInputBox(options = {}) {
    this.#quickInputOpen({
      kind: 'input',
      provider: 'input',
      prefix: '',
      value: options.value ?? '',
      selectionStart: (options.value ?? '').length,
      selectionEnd: (options.value ?? '').length,
      placeholder: options.placeholder ?? '',
      onChangeValue: options.onChangeValue,
      onAccept: options.onAccept,
      onHide: options.onHide,
    });
  }

  /** Create the picker state, let the provider fill it, show it. */
  #quickInputOpen(partial) {
    const previous = this.#goto.quickInput;
    if (previous) this.#quickInputDispose(previous, false);
    const state = {
      rows: [],
      active: -1,
      busy: false,
      placeholder: '',
      ariaLabel: '',
      title: '',
      message: '',
      severity: 'ignore',
      canAcceptInBackground: false,
      accepted: false,
      decorationIds: [],
      restoreViewState: null,
      scrollTop: 0,
      cursorAtEnd: true,
      hideActiveDescendant: false,
      session: ++this.#goto.quickSession,
      ...partial,
    };
    this.#goto.quickInput = state;
    this.#quickInputProvide(state);
    this.#gotoSyncWidget();
    this.#rustView?.focusOutlineInput();
  }

  /** Dispose a picker without hiding the widget (provider switch)
   * or with it. Navigation providers restore the view state on
   * cancellation: hiding without a selection. */
  #quickInputDispose(state, restore) {
    if (state.decorationIds.length) {
      this.deltaDecorations(state.decorationIds, []);
      state.decorationIds = [];
    }
    if (restore && !state.accepted && state.restoreViewState) {
      // Monaco updates the remembered view state on every cursor
      // position change, so a click while the picker is open is
      // what gets restored.
      const saved = state.restoreViewState.cursorState?.[0];
      const current = this.getSelection();
      const unchanged = !saved || !current
        || (saved.position.lineNumber === current.positionLineNumber
          && saved.position.column === current.positionColumn
          && saved.selectionStart.lineNumber
            === current.selectionStartLineNumber
          && saved.selectionStart.column === current.selectionStartColumn);
      if (unchanged) this.restoreViewState(state.restoreViewState);
    }
    state.onHide?.(state.accepted);
  }

  /** Hide the quick input. Focus returns to the editor unless the
   * hide is a blur (focus is already elsewhere) or the provider
   * asked for another target. */
  #quickInputHide({ focusEditor = true, restore = true } = {}) {
    const state = this.#goto.quickInput;
    if (!state) return;
    this.#goto.quickInput = null;
    this.#quickInputDispose(state, restore);
    this.#gotoSyncWidget();
    if (focusEditor && !this.#disposed) {
      if (state.returnFocus) state.returnFocus();
      else this.focus();
    }
  }

  /** Fill a fresh picker from its provider (`provide`). */
  #quickInputProvide(state) {
    const model = this.#model;
    switch (state.provider) {
      case 'help': {
        state.items = quickAccessHelpPicks();
        this.#quickInputUpdate(state, state.itemActivation);
        return;
      }
      case 'commands': {
        this.#quickInputUpdate(state, state.itemActivation);
        return;
      }
      case 'gotoLine':
      case 'gotoOffset': {
        state.canAcceptInBackground = true;
        state.ariaLabel = 'Go to line. Type a line number, optionally '
          + 'followed by colon and column number.';
        state.restoreViewState = this.saveViewState();
        if (this.#options.lineNumbers === 'relative') {
          state.previousLineNumbers = 'relative';
          this.updateOptions({ lineNumbers: 'on' });
          const restore = state.onHide;
          state.onHide = (accepted) => {
            this.updateOptions({ lineNumbers: 'relative' });
            restore?.(accepted);
          };
        }
        this.#quickInputUpdate(state, 'first');
        return;
      }
      case 'outline': {
        state.canAcceptInBackground = true;
        state.restoreViewState = this.saveViewState();
        state.symbols = null;
        state.busy = true;
        this.#quickInputUpdate(state, 'none');
        void this.#outlineProvide(state, model);
        return;
      }
      case 'pick': {
        this.#quickInputUpdate(state,
          state.activeIndex >= 0 ? 'activeIndex' : state.itemActivation);
        return;
      }
      case 'input': {
        state.message = "Press 'Enter' to confirm your input or 'Escape' to cancel";
        return;
      }
      default:
        return;
    }
  }

  /** The outline provider's symbol resolution: once per open,
   * reused for filtering. */
  async #outlineProvide(state, model) {
    if (!model || !documentSymbolProviders.has(model)) {
      state.symbols = [];
      state.busy = false;
      this.#quickInputUpdate(state, 'first');
      this.#gotoSyncWidget();
      return;
    }
    const token = new CancellationTokenSource().token;
    const outline = await this.#outlineFor(model, token);
    if (this.#goto.quickInput !== state || this.#disposed) return;
    state.symbols = outline.flat;
    state.busy = false;
    const query = state.value.slice(1).trim();
    this.#quickInputUpdate(state, query ? 'first' : 'enclosing');
    this.#gotoSyncWidget();
    this.#rustView?.focusOutlineInput();
  }

  /** Recompute the rows for the current value and activate per
   * `activation` (`first`, `none`, `enclosing`, `activeIndex`,
   * `keep`). */
  #quickInputUpdate(state, activation = 'first') {
    const previousActive = state.active;
    state.rows = this.#quickInputRows(state);
    let active = -1;
    if (state.rows.length) {
      if (activation === 'keep') {
        active = Math.min(Math.max(previousActive, 0), state.rows.length - 1);
      } else if (activation === 'activeIndex') {
        active = Math.min(state.activeIndex ?? 0, state.rows.length - 1);
      } else if (activation === 'enclosing') {
        // `itemActivation: NONE`: only the enclosing symbol is
        // activated, otherwise nothing is focused.
        active = this.#outlineEnclosing(state);
      } else if (activation !== 'none') {
        active = 0;
      }
    }
    state.active = -1;
    this.#quickInputSetActive(state, active, false);
  }

  /** The last outline row whose symbol range contains the cursor
   * (the enclosing symbol), or -1. */
  #outlineEnclosing(state) {
    const position = this.getPosition();
    if (!position) return -1;
    let active = -1;
    state.rows.forEach((row, index) => {
      const symbol = row.item.symbol;
      if (symbol && symbol.range.containsPosition(position)) active = index;
    });
    return active;
  }

  /** The display rows for the current value, per provider. */
  #quickInputRows(state) {
    switch (state.provider) {
      case 'help': {
        const filtered = quickAccessFilterPicks(
          state.items.map((item) => ({
            label: item.label, description: item.description,
          })),
          {
            query: state.value, matchOnLabel: true,
            matchOnDescription: false, matchOnDetail: false,
            sortByLabel: true,
          });
        return filtered.map((row) => {
          const item = state.items[row.index];
          const kb = item.commandId
            ? this.#quickInputKeybinding(item.commandId) : null;
          return {
            item,
            separator: row.separator ?? '',
            ariaLabel: item.ariaLabel,
            label: quickInputParts(item.label, row.label),
            description: quickInputParts(item.description, row.description),
            detail: [],
            icon: '',
            id: '',
            tooltip: '',
            keybinding: kb?.chords ?? [],
            keybindingAria: kb?.ariaLabel ?? '',
            deprecated: false,
            buttons: [],
            height: 22,
          };
        });
      }
      case 'commands': {
        const commands = this.getSupportedActions().map((action) => ({
          commandId: action.id,
          label: stripIcons(action.label ?? action.id),
          alias: action.alias,
          description: typeof action.metadata?.description === 'string'
            ? action.metadata.description
            : action.metadata?.description?.value,
        }));
        const picks = quickAccessCommandPicks(
          commands, state.value.slice(1),
          [...this.#goto.commandsHistory.entries()]);
        const rows = [];
        let separator = '';
        for (const pick of picks) {
          if (pick.type === 'separator') {
            separator = pick.label;
            continue;
          }
          const kb = this.#quickInputKeybinding(pick.commandId);
          rows.push({
            item: pick,
            separator,
            ariaLabel: kb
              ? `${pick.label}, ${kb.ariaLabel}` : pick.label,
            label: quickInputParts(pick.label, pick.highlights),
            description: pick.description
              ? quickInputParts(pick.description, null) : [],
            detail: [],
            icon: '',
            id: pick.commandId,
            tooltip: commands[pick.index]?.description ?? '',
            keybinding: kb?.chords ?? [],
            keybindingAria: kb?.ariaLabel ?? '',
            deprecated: false,
            buttons: pick.recentlyUsed ? [{
              icon: 'codicon-close',
              tooltip: 'Remove from Recently Used',
              toggle: false, checked: false,
            }] : [],
            height: 22,
          });
          separator = '';
        }
        return rows;
      }
      case 'gotoLine':
      case 'gotoOffset':
        return [this.#gotoLineRow(state)];
      case 'outline': {
        if (!state.symbols) return [];
        const query = state.value.slice(1);
        const { picks, separators } = gotoSymbolPicks(
          state.symbols.map((symbol) => ({
            ...symbol, range: symbol.range,
            selectionRange: symbol.selectionRange,
          })), query);
        if (!picks.length) {
          const label = gotoOutlineLabel(
            query, !!this.#model && documentSymbolProviders.has(this.#model),
            !!this.#model);
          state.ariaLabel = label;
          return [{
            item: { label, labelPick: true },
            separator: '',
            ariaLabel: label,
            label: quickInputParts(label, null),
            description: [],
            detail: [],
            icon: '',
            id: '',
            tooltip: '',
            keybinding: [],
            keybindingAria: '',
            deprecated: false,
            buttons: [],
            height: 22,
          }];
        }
        state.ariaLabel = '';
        const separatorAt = new Map(
          separators.map((separator) => [separator.at, separator.label]));
        return picks.map((pick, index) => ({
          item: { ...pick, symbol: state.symbols[pick.index] },
          separator: separatorAt.get(index) ?? '',
          ariaLabel: pick.ariaLabel,
          label: quickInputParts(pick.label, pick.highlights?.label),
          description: pick.description
            ? quickInputParts(pick.description, pick.highlights?.description)
            : [],
          detail: [],
          icon: `codicon-${gotoSymbolKindInfo(pick.kind).icon}`,
          id: '',
          tooltip: '',
          keybinding: [],
          keybindingAria: '',
          deprecated: !!pick.deprecated,
          buttons: [],
          height: 22,
        }));
      }
      case 'pick': {
        const filtered = quickAccessFilterPicks(
          state.items.map((item) => ({
            label: item.label, description: item.description ?? '',
            detail: item.detail ?? '',
          })),
          {
            query: state.value, matchOnLabel: true,
            matchOnDescription: false, matchOnDetail: false,
            sortByLabel: true,
          });
        return filtered.map((row) => {
          const item = state.items[row.index];
          return {
            item,
            separator: row.separator ?? '',
            ariaLabel: item.ariaLabel ?? item.label,
            label: quickInputParts(item.label, row.label),
            description: item.description
              ? quickInputParts(item.description, row.description) : [],
            detail: item.detail
              ? quickInputParts(item.detail, row.detail) : [],
            icon: '',
            id: item.id ?? '',
            tooltip: '',
            keybinding: [],
            keybindingAria: '',
            deprecated: false,
            buttons: [],
            height: item.detail ? 44 : 22,
          };
        });
      }
      default:
        return [];
    }
  }

  /** The go-to line/offset provider's single row, updating the
   * reveal and the range highlight as Monaco does on update. */
  #gotoLineRow(state) {
    const model = this.#model;
    state.inputButtons = [];
    if (!model) {
      const label = 'Open a text editor first to go to a line or an offset.';
      return quickInputLabelRow({ label }, label);
    }
    const text = state.value.trim().slice(1);
    const tabSize = model.getOptions().tabSize;
    const parsed = quickAccessGotoParse(
      text, model.getLineCount(), model.getValueLength(),
      this.#goto.zeroBasedOffset);
    let item;
    if (parsed.inOffsetMode) {
      state.inputButtons = [{
        icon: 'codicon-index-zero',
        tooltip: 'Toggle Zero-Based Offset',
        toggle: true,
        checked: this.#goto.zeroBasedOffset,
      }];
    }
    if (parsed.label) {
      item = { label: parsed.label };
    } else if (parsed.inOffsetMode) {
      const position = model.getPositionAt(parsed.offset);
      const visible = quickAccessVisibleColumn(
        model.getLineContent(position.lineNumber), position.column, tabSize);
      item = {
        label: quickAccessGotoOffsetLabel(position.lineNumber, visible),
        lineNumber: position.lineNumber,
        column: position.column,
      };
    } else {
      const lineContent = model.getLineContent(parsed.lineNumber);
      const column = quickAccessGotoColumn({
        lineNumber: parsed.lineNumber,
        columnPart: parsed.columnPart ?? undefined,
        hasColumnPart: parsed.hasColumnPart,
        lineContent,
        maxColumn: model.getLineMaxColumn(parsed.lineNumber),
        tabSize,
      });
      item = {
        label: column.label,
        lineNumber: column.lineNumber,
        column: column.column,
      };
    }
    if (item.lineNumber) {
      item.ariaLabel = `Go to line ${item.lineNumber}, column `
        + `${item.column || 1}. Press Enter to navigate.`;
      const range = new Range(
        item.lineNumber, item.column, item.lineNumber, item.column);
      this.revealRangeInCenter(range);
      this.#quickInputDecorate(state, range, 'quick-access-range-highlight');
    } else {
      item.ariaLabel = item.label;
      this.#quickInputDecorate(state, null, 'quick-access-range-highlight');
    }
    return quickInputLabelRow(item, item.label);
  }

  /** The range highlight a navigation provider shows for its
   * active item (whole line, plus the overview ruler). */
  #quickInputDecorate(state, range, description) {
    const decorations = range ? [
      {
        range,
        options: {
          description, className: 'rangeHighlight', isWholeLine: true,
        },
      },
      {
        range,
        options: {
          description: `${description}-overview`,
          overviewRuler: {
            color: { id: 'editorOverviewRuler.rangeHighlightForeground' },
            position: 7,
          },
        },
      },
    ] : [];
    state.decorationIds = this.deltaDecorations(
      state.decorationIds, decorations);
  }

  /** `gotoLocation`: select the range, reveal it in the centre,
   * focus unless accepting in the background. */
  #gotoLocation(range, preserveFocus) {
    this.setSelection(range, 'code.jump');
    this.revealRangeInCenter(range);
    if (!preserveFocus) this.focus();
  }

  /** A command's keybinding label parts, or null. */
  #quickInputKeybinding(commandId) {
    const binding = this.#actions.get(commandId)?.keybindings?.[0];
    if (!binding) return null;
    return quickAccessKeybindingLabel(binding, IS_MAC);
  }

  /** Set the active row; navigation providers reveal and
   * highlight it. */
  #quickInputSetActive(state, index, reveal = true) {
    state.active = index;
    state.hideActiveDescendant = false;
    const row = state.rows[index];
    if (state.provider === 'outline' && row?.item.symbol) {
      const symbol = row.item.symbol;
      if (reveal) this.revealRangeInCenter(symbol.selectionRange);
      this.#quickInputDecorate(
        state, symbol.range, 'quick-access-range-highlight');
    }
    // A label row (no symbols / no match) keeps the last range
    // highlight, as Monaco's provider does.
    // Keep the active row in the visible window.
    if (index >= 0) {
      const listHeight = this.#quickInputListHeight(state);
      let top = 0;
      for (let i = 0; i < index; i++) top += state.rows[i].height;
      const bottom = top + row.height;
      if (top < state.scrollTop) state.scrollTop = top;
      else if (bottom > state.scrollTop + listHeight) {
        state.scrollTop = bottom - listHeight;
      }
    } else {
      state.scrollTop = 0;
    }
  }

  /** The list height Monaco lays out: the content height, capped
   * at 40% of the editor height in 44px units plus 6. */
  #quickInputListHeight(state) {
    const rootRect = this.#root.getBoundingClientRect();
    const content = state.rows.reduce((sum, row) => sum + row.height, 0);
    const cap = Math.floor(rootRect.height * 0.4 / 44) * 44 + 6;
    return Math.min(content, cap);
  }

  /** The value changed by typing: switch providers when the
   * prefix now names another one, else refilter. */
  #quickInputValueChanged(state) {
    if (state.kind === 'input') {
      state.onChangeValue?.(state);
      this.#gotoSyncWidget();
      return;
    }
    if (QUICK_ACCESS_PROVIDERS.has(state.provider)) {
      const resolved = quickAccessProvider(state.value);
      if (resolved.id !== state.provider) {
        this.#showQuickAccess(state.value, { preserveValue: true });
        return;
      }
      if (state.provider === 'help' && state.value.startsWith('?')) {
        const inner = quickAccessProvider(state.value.slice(1));
        if (inner.prefix) {
          this.#showQuickAccess(inner.prefix, { preserveValue: true });
          return;
        }
      }
    }
    this.#quickInputUpdate(state, 'first');
    this.#gotoSyncWidget();
  }

  /** Accept the active row (Enter, a row click, or RightArrow in
   * the background where the provider supports it). */
  #quickInputAccept(state, inBackground = false, keyMods = {}) {
    if (inBackground && !state.canAcceptInBackground) return;
    const row = state.rows[state.active];
    const item = row?.item;
    if (state.kind === 'input') {
      state.onAccept?.(state);
      return;
    }
    switch (state.provider) {
      case 'help': {
        if (!item) return;
        state.accepted = true;
        this.#showQuickAccess(item.prefix, { preserveValue: true });
        return;
      }
      case 'commands': {
        if (!item) return;
        state.accepted = true;
        const history = this.#goto.commandsHistory;
        history.set(item.commandId, ++this.#goto.commandsHistoryCounter);
        if (history.size > 50) {
          let oldest = null;
          let oldestCount = Infinity;
          for (const [id, count] of history) {
            if (count < oldestCount) { oldest = id; oldestCount = count; }
          }
          history.delete(oldest);
        }
        const commandId = item.commandId;
        if (!inBackground) this.#quickInputHide({ restore: false });
        try {
          this.trigger('api', commandId);
        } catch (error) {
          setTimeout(() => { throw error; });
        }
        return;
      }
      case 'gotoLine':
      case 'gotoOffset': {
        if (!item?.lineNumber) {
          state.hideActiveDescendant = true;
          this.#gotoSyncWidget();
          return;
        }
        state.accepted = true;
        this.#goto.lastAccepted.set(state.provider, state.value);
        const range = new Range(
          item.lineNumber, item.column, item.lineNumber, item.column);
        if (inBackground) {
          this.#gotoLocation(range, true);
          state.hideActiveDescendant = true;
          this.#gotoSyncWidget();
        } else {
          this.#quickInputHide({ focusEditor: false, restore: false });
          this.#gotoLocation(range, false);
        }
        return;
      }
      case 'outline': {
        if (!item?.symbol) {
          state.hideActiveDescendant = true;
          this.#gotoSyncWidget();
          return;
        }
        state.accepted = true;
        this.#goto.lastAccepted.set(state.provider, state.value);
        const start = item.symbol.selectionRange;
        const range = new Range(
          start.startLineNumber, start.startColumn,
          start.startLineNumber, start.startColumn);
        if (inBackground) {
          this.#gotoLocation(range, true);
          state.hideActiveDescendant = true;
          this.#gotoSyncWidget();
        } else {
          this.#quickInputHide({ focusEditor: false, restore: false });
          this.#gotoLocation(range, false);
        }
        return;
      }
      case 'pick': {
        if (!item) return;
        state.accepted = true;
        this.#quickInputHide({ restore: false });
        state.onAccept?.(item);
        return;
      }
      default:
        return;
    }
  }

  /** Keys in the quick-input box (`quickInputActions.js`). */
  #quickInputKey(event) {
    const state = this.#goto.quickInput;
    if (!state) return false;
    const keyMods = {
      ctrlCmd: event.ctrl || event.meta, alt: event.alt, shift: event.shift,
    };
    if ((event.ctrl || event.meta) && event.key.toLowerCase() === 'a') {
      state.hideActiveDescendant = true;
      state.selectionStart = 0;
      state.selectionEnd = state.value.length;
      state.session = ++this.#goto.quickSession;
      this.#gotoSyncWidget();
      return true;
    }
    switch (event.key) {
      case 'Enter':
        this.#quickInputAccept(state, false, keyMods);
        return true;
      case 'Escape':
        this.#quickInputHide();
        return true;
      case 'ArrowRight':
        if (state.cursorAtEnd && state.canAcceptInBackground
          && state.kind === 'pick') {
          this.#quickInputAccept(state, true, keyMods);
          return true;
        }
        state.cursorAtEnd = true;
        return false;
      case 'ArrowLeft':
      case 'Home':
        state.cursorAtEnd = false;
        return false;
      case 'End':
        if (event.ctrl || event.meta) {
          this.#quickInputFocus(state, 'last');
          return true;
        }
        state.cursorAtEnd = true;
        return false;
      case 'ArrowDown':
      case 'ArrowUp': {
        if (state.kind !== 'pick') return false;
        const down = event.key === 'ArrowDown';
        const separator = !IS_MAC
          ? event.alt : event.meta;
        this.#quickInputFocus(state, separator
          ? (down ? 'nextSeparator' : 'previousSeparator')
          : (down ? 'next' : 'previous'));
        return true;
      }
      case 'PageDown':
      case 'PageUp':
        if (state.kind !== 'pick') return false;
        this.#quickInputFocus(
          state, event.key === 'PageDown' ? 'nextPage' : 'previousPage');
        return true;
      default:
        if ((event.ctrl || event.meta) && event.key === 'Home') {
          this.#quickInputFocus(state, 'first');
          return true;
        }
        return false;
    }
  }

  /** Move the active row (`QuickInputList.focus`). */
  #quickInputFocus(state, what) {
    if (!state.rows.length) return;
    const pageSize = Math.max(
      1, Math.floor(this.#quickInputListHeight(state) / 22) - 1);
    const index = quickAccessFocusIndex({
      count: state.rows.length,
      active: state.active,
      what,
      separators: state.rows.map((row) => !!row.separator),
      pageSize,
    });
    if (index >= 0 && index !== state.active) {
      this.#quickInputSetActive(state, index);
    } else if (index === state.active
      && (what === 'nextSeparator' || what === 'previousSeparator')) {
      state.hideActiveDescendant = true;
    }
    if (what === 'previousSeparator' && index === 0) {
      state.hideActiveDescendant = true;
    } else if (index === state.active
      && (what === 'next' || what === 'previous')) {
      // Focus did not move: Monaco refocuses the input.
      this.#rustView?.focusOutlineInput();
    }
    this.#gotoSyncWidget();
  }

  /** The quick-input sync data for the Rust widget. */
  #quickInputSyncData(rootRect) {
    const state = this.#goto.quickInput;
    if (!state) return { visible: false };
    const width = Math.min(rootRect.width * 0.62, 600);
    const ariaLabel = state.ariaLabel || state.placeholder
      || (state.kind === 'input' ? 'input' : 'Type to narrow down results.');
    return {
      visible: true,
      session: state.session,
      value: state.value,
      selectionStart: state.selectionStart,
      selectionEnd: state.selectionEnd,
      placeholder: state.placeholder,
      ariaLabel,
      listAriaLabel: state.kind === 'input' ? 'Quick Input' : ariaLabel,
      title: state.title,
      message: state.message,
      severity: state.severity,
      visibleCountText: state.kind === 'pick'
        ? `${state.rows.length} Results` : '',
      countText: '0 Selected',
      showCount: false,
      showCheckAll: false,
      showOk: false,
      busy: state.busy,
      listVisible: state.kind === 'pick',
      showActiveDescendant: !state.hideActiveDescendant,
      rows: state.rows.map((row, index) => ({
        ariaLabel: row.ariaLabel,
        id: row.id,
        icon: row.icon,
        label: row.label,
        description: row.description,
        detail: row.detail,
        keybinding: row.keybinding,
        keybindingAria: row.keybindingAria,
        deprecated: row.deprecated,
        tooltip: row.tooltip,
        separator: row.separator,
        active: index === state.active,
        selected: false,
        buttons: row.buttons,
        height: row.height,
      })),
      inputButtons: state.inputButtons ?? [],
      leftButtons: [],
      rightButtons: [],
      inlineButtons: [],
      left: Math.round(rootRect.width / 2 - width / 2),
      width,
      listHeight: this.#quickInputListHeight(state),
      scrollTop: state.scrollTop,
      background: 'var(--vscode-quickInput-background)',
      foreground: 'var(--vscode-quickInput-foreground)',
      border: 'var(--vscode-widget-border)',
      inputBackground: 'var(--vscode-input-background)',
      inputForeground: 'var(--vscode-input-foreground)',
      inputBorder: 'var(--vscode-input-border)',
    };
  }

  /** The definition-link trigger modifier: Ctrl on Windows/Linux,
   * Cmd on macOS (subject to the multi-cursor modifier). */
  #linkTriggerModifier(e) {
    return IS_MAC ? e.meta : e.ctrl;
  }

  #clearDefinitionLink() {
    const link = this.#goto.link;
    link.cts?.cancel();
    link.cts = null;
    link.wordKey = null;
    link.range = null;
    if (link.decorationIds.length && this.#model) {
      this.deltaDecorations(link.decorationIds, []);
    }
    link.decorationIds = [];
  }

  /** `GoToDefinitionAtPositionContribution.startFindDefinitionFromMouse`:
   * look the definition up at the mouse position and underline the
   * word, with the definition preview (or the count) as its hover. */
  async #definitionLinkAt(position, keyboard = false) {
    const model = this.#model;
    if (!model || !definitionProviders.has(model)) return;
    const word = model.getWordAtPosition(position);
    if (!word) {
      this.#clearDefinitionLink();
      return;
    }
    const wordKey = `${position.lineNumber}:${word.startColumn}:${word.endColumn}`;
    if (this.#goto.link.wordKey === wordKey) return;
    this.#clearDefinitionLink();
    this.#goto.link.wordKey = wordKey;
    this.#goto.link.keyboard = keyboard;
    const source = new CancellationTokenSource();
    this.#goto.link.cts = source;
    const links = await gotoCollect('definition', model, position, source.token);
    if (source.token.isCancellationRequested || this.#disposed
      || this.#model !== model || this.#goto.link.wordKey !== wordKey) {
      return;
    }
    if (!links.length) return;
    const wordRange = new Range(
      position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
    const range = Range.lift(gotoLinkRange(
      wordRange, links.map((link) => link.originSelectionRange ?? null)));
    let hoverMessage;
    if (links.length > 1) {
      hoverMessage = { value: gotoLinkHoverText(links.length) };
    } else {
      hoverMessage = this.#definitionPreviewMarkdown(links[0]);
    }
    this.#goto.link.range = range;
    this.#goto.link.decorationIds = this.deltaDecorations([], [{
      range,
      options: {
        description: 'goto-definition-link',
        inlineClassName: 'goto-definition-link',
        hoverMessage,
      },
    }]);
  }

  /** The single-definition link hover: a code block of the
   * definition's source, indentation stripped. */
  #definitionPreviewMarkdown(link) {
    const model = gotoModelForUri(link.resource);
    if (!model || model.isDisposed()) return undefined;
    const range = link.range;
    if (range.startLineNumber < 1
      || range.startLineNumber > model.getLineCount()) return undefined;
    let previewRange = range;
    if (range.endLineNumber - range.startLineNumber >= 8) {
      const indents = [];
      for (let line = range.startLineNumber;
        line <= Math.min(model.getLineCount(), range.startLineNumber + 8); line++) {
        indents.push(model.getLineFirstNonWhitespaceColumn(line));
      }
      previewRange = Range.lift(gotoPreviewRange(
        range.startLineNumber, model.getLineCount(), indents));
    }
    previewRange = model.validateRange(previewRange);
    const indents = [];
    for (let line = range.startLineNumber + 1;
      line < previewRange.endLineNumber; line++) {
      indents.push(model.getLineFirstNonWhitespaceColumn(line));
    }
    const value = model.getValueInRange(previewRange);
    const stripped = gotoStripPreview(
      value, model.getLineFirstNonWhitespaceColumn(range.startLineNumber), indents);
    if (!stripped) return undefined;
    const language = detectLanguage(link.path, model.getLineContent(1)) ?? '';
    // `MarkdownString.appendCodeblock`.
    return { value: `\n\`\`\`${language}\n${stripped}\n\`\`\`\n` };
  }

  /** Mouse move with the trigger modifier held starts (or moves)
   * the definition link; without it, the link goes away. */
  #definitionLinkMouseMove(e) {
    if (e.inGotoWidget || !this.#model) return;
    const enabled = gotoLinkEnabled({
      hasModel: true,
      isLeftClick: (e.buttons & 1) === 0 || (e.buttons & 1) === 1,
      isNoneOrSingleMouseDown: true,
      targetIsContentText: true,
      hasTriggerModifier: this.#linkTriggerModifier(e),
      triggerKey: false,
      hasProvider: definitionProviders.has(this.#model),
    });
    if (!enabled) {
      if (!this.#goto.link.keyboard) this.#clearDefinitionLink();
      return;
    }
    const pos = this.#positionFromPoint(e.x, e.y);
    if (pos && pos.target !== 'margin') {
      void this.#definitionLinkAt(pos);
    }
  }

  /** A mouse down with the trigger modifier (or a middle click
   * with `mouseMiddleClickAction: 'openLink'`) on a definition
   * link starts the click gesture. */
  #definitionLinkMouseDown(e) {
    if (!this.#model || !definitionProviders.has(this.#model)) return false;
    const middle = e.button === 1
      && this.#options.mouseMiddleClickAction === 'openLink';
    if (!middle && !(e.button === 0 && this.#linkTriggerModifier(e))) {
      return false;
    }
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos || pos.target === 'margin') return false;
    this.#goto.link.mouseDown = {
      position: pos,
      side: e.alt && this.#linkTriggerModifier(e),
    };
    void this.#definitionLinkAt(pos);
    return false;
  }

  /** The click gesture's mouse up: on the same line, go to the
   * definition (to the side with CtrlCmd+Alt, in the peek with
   * `definitionLinkOpensInPeek`). */
  #definitionLinkMouseUp(e) {
    const down = this.#goto.link.mouseDown;
    this.#goto.link.mouseDown = null;
    if (!down || !this.#model) return false;
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos || pos.lineNumber !== down.position.lineNumber) return false;
    this.setPosition(down.position, 'api');
    const openInPeek = !!this.getOption('definitionLinkOpensInPeek')
      && !down.side && !this.#goto.peek;
    void this.#navigate('definition', {
      peek: openInPeek,
      side: down.side,
      muteMessage: true,
      position: down.position,
    });
    this.#clearDefinitionLink();
    return true;
  }

  /** Sync the peek zone, quick outline and inline message DOM
   * from the controller state. */
  #gotoSyncWidget() {
    if (!this.#rustView) return;
    const state = this.#goto;
    if (!state.peek && !state.quickInput && !state.message
      && !this.#misc?.markerState && !state.widgetCreated) {
      return;
    }
    state.widgetCreated = true;
    const rootRect = this.#root.getBoundingClientRect();
    const lineHeight = this.#lineHeight();

    let peekSync = { visible: false };
    const peek = state.peek;
    if (peek) {
      const rows = this.#peekRows(peek);
      peek.rows = rows;
      const reference = peek.references.references[peek.selected];
      const names = reference
        ? gotoResourceNames(reference.link.path, reference.link.authority)
        : { basename: '', dirname: '' };
      const zone = peek.zoneWidget;
      if (zone) zone.layout();
      const height = zone ? zone.height : peekLayout.height * lineHeight;
      const containerHeight = zone ? zone.containerHeight : height - 14;
      const headHeight = 22;
      const width = Math.max(0, rootRect.width - 14);
      const bodyWidth = width;
      const previewWidth = Math.round(bodyWidth * peekLayout.ratio);
      const caret = this.#caretBox(peek.anchor.lineNumber, peek.anchor.column);
      const top = zone?.visible
        ? zone.top
        : caret ? caret.bottom - rootRect.top : 0;
      peekSync = {
        visible: true,
        resultsLoaded: true,
        empty: peek.references.references.length === 0,
        filename: names.basename,
        dirname: names.dirname,
        meta: peek.references.references.length
          ? `${peek.references.title} (${peek.references.references.length})`
          : '',
        top,
        left: 0,
        width,
        height,
        containerTop: zone ? zone.containerTop : 7,
        containerHeight,
        sashTop: height - (zone ? zone.decoratingHeight / 2 : 7),
        previewWidth,
        treeWidth: bodyWidth - previewWidth,
        headHeight,
        rows: rows.map((row, index) => {
          const sync = this.#peekRowSync(peek, row);
          sync.focused = index === peek.focusedRow;
          return sync;
        }),
        treeFocused: peek.treeFocused,
        fontFamily: this.#options.fontFamily,
        fontSize: this.#options.fontSize || 14,
        border: 'var(--vscode-peekView-border)',
        headBackground: 'var(--vscode-peekViewTitle-background)',
        headForeground: 'var(--vscode-peekViewTitle-foreground)',
        bodyBackground: 'var(--vscode-peekViewEditor-background)',
        arrowColor: 'var(--vscode-peekView-border)',
      };
    }

    const outlineSync = this.#quickInputSyncData(rootRect);

    let messageSync = { visible: false };
    const message = state.message;
    if (message) {
      const caret = this.#caretBox(
        message.position.lineNumber, message.position.column);
      messageSync = {
        visible: true,
        text: message.text,
        top: caret ? caret.bottom - rootRect.top : 0,
        left: caret ? caret.left - rootRect.left : 0,
        background: 'var(--vscode-editorHoverWidget-background)',
        border: 'var(--vscode-editorHoverWidget-border)',
        foreground: 'var(--vscode-editorHoverWidget-foreground)',
      };
    }

    this.#rustView.updateGotoWidget(JSON.stringify({
      peek: peekSync, outline: outlineSync, message: messageSync,
      marker: this.#markerSyncData(rootRect),
    }));
    // The preview editor fills the preview pane.
    if (peek?.previewEditor) {
      peek.previewEditor.layout();
    }
  }

  /** Semantic events from the Rust goto widget DOM. */
  #onGotoEvent(event) {
    const peek = this.#goto.peek;
    switch (event.type) {
      case 'gotoPeekClose':
        this.#closePeek(true);
        return true;
      case 'markerClose':
        this.#markerClose();
        return true;
      case 'markerRelated': {
        const related = this.#misc.markerState?.marker
          ?.relatedInformation?.[event.row];
        if (related) {
          this.#openCodeEditor(URI.revive(related.resource), {
            lineNumber: related.startLineNumber,
            column: related.startColumn,
          });
        }
        return true;
      }
      case 'gotoPeekTitle': {
        if (!peek) return true;
        this.#peekOpenReference(
          peek.selected, event.ctrl || event.meta || event.alt ? 'side' : 'open');
        return true;
      }
      case 'gotoPeekRow': {
        if (!peek) return true;
        const rows = this.#peekRows(peek);
        const row = rows[event.row];
        if (!row) return true;
        peek.focusedRow = event.row;
        peek.treeFocused = true;
        if (row.type === 'file') {
          this.#peekToggleGroup(row.group);
          this.#rustView?.focusPeekTree();
          return true;
        }
        if (event.detail >= 2) {
          this.#peekOpenReference(
            row.reference,
            event.ctrl || event.meta || event.alt ? 'side' : 'open');
        } else {
          this.#peekShowReference(row.reference);
          this.#gotoSyncWidget();
          this.#rustView?.focusPeekTree();
        }
        return true;
      }
      case 'gotoPeekKey':
        return this.#peekTreeKey(event);
      case 'gotoPeekSash': {
        const rootRect = this.#root.getBoundingClientRect();
        const width = Math.max(1, rootRect.width - 14);
        const move = (moveEvent) => {
          peekLayout.ratio = Math.min(0.9, Math.max(0.1,
            (moveEvent.clientX - rootRect.left) / width));
          this.#gotoSyncWidget();
        };
        const up = () => {
          document.removeEventListener('mousemove', move, true);
          document.removeEventListener('mouseup', up, true);
        };
        document.addEventListener('mousemove', move, true);
        document.addEventListener('mouseup', up, true);
        return true;
      }
      case 'gotoPeekResizeSash': {
        const zone = this.#goto.peek?.zoneWidget;
        if (!zone) return true;
        const startY = event.y;
        const startHeight = zone.heightInLines;
        const move = (moveEvent) => {
          zone.resize(moveEvent.clientY - startY, startHeight);
          peekLayout.height = zone.heightInLines;
        };
        const up = () => {
          document.removeEventListener('mousemove', move, true);
          document.removeEventListener('mouseup', up, true);
        };
        document.addEventListener('mousemove', move, true);
        document.addEventListener('mouseup', up, true);
        return true;
      }
      case 'quickInputInput': {
        const state = this.#goto.quickInput;
        if (!state) return true;
        state.value = event.value;
        state.cursorAtEnd = true;
        this.#quickInputValueChanged(state);
        return true;
      }
      case 'quickInputKey':
        return this.#quickInputKey(event);
      case 'quickInputRow': {
        const state = this.#goto.quickInput;
        if (!state || !state.rows[event.row]) return true;
        this.#quickInputSetActive(state, event.row);
        // A row mousedown selects and accepts; the middle button
        // accepts in the background.
        this.#quickInputAccept(state, event.button === 1, {
          ctrlCmd: event.ctrl || event.meta,
          alt: event.alt, shift: event.shift,
        });
        if (this.#goto.quickInput === state) this.#gotoSyncWidget();
        return true;
      }
      case 'quickInputHover': {
        const state = this.#goto.quickInput;
        if (!state || state.active === event.row) return true;
        this.#quickInputSetActive(state, event.row, false);
        this.#gotoSyncWidget();
        return true;
      }
      case 'quickInputItemButton': {
        const state = this.#goto.quickInput;
        const row = state?.rows[event.row];
        if (!row) return true;
        if (state.provider === 'commands' && row.item.recentlyUsed) {
          this.#goto.commandsHistory.delete(row.item.commandId);
          state.rows.splice(event.row, 1);
          state.active = -1;
          state.hideActiveDescendant = true;
          this.#gotoSyncWidget();
          this.#rustView?.focusOutlineInput();
        }
        return true;
      }
      case 'quickInputButton': {
        const state = this.#goto.quickInput;
        if (!state) return true;
        if ((state.provider === 'gotoLine' || state.provider === 'gotoOffset')
          && event.group === 'input') {
          this.#goto.zeroBasedOffset = !this.#goto.zeroBasedOffset;
          this.#quickInputUpdate(state, 'keep');
          this.#gotoSyncWidget();
          this.#rustView?.focusQuickInputButton();
        }
        return true;
      }
      case 'quickInputBlur':
        // The quick input hides when it loses focus.
        setTimeout(() => {
          if (this.#goto.quickInput
            && !document.activeElement?.closest?.('.quick-input-widget')) {
            this.#quickInputHide({ focusEditor: false });
          }
        }, 0);
        return true;
      default:
        return undefined;
    }
  }

  /** Keys in the peek reference tree: arrows move the focus,
   * Enter shows the focused reference, CtrlCmd+Enter opens it to
   * the side, F4/Shift+F4 navigate, Escape closes. */
  #peekTreeKey(event) {
    const peek = this.#goto.peek;
    if (!peek) return false;
    const rows = this.#peekRows(peek);
    const move = (delta) => {
      peek.focusedRow = Math.min(
        rows.length - 1, Math.max(0, peek.focusedRow + delta));
      this.#gotoSyncWidget();
      return true;
    };
    switch (event.key) {
      case 'ArrowDown': return move(1);
      case 'ArrowUp': return move(-1);
      case 'PageDown': return move(10);
      case 'PageUp': return move(-10);
      case 'Home': peek.focusedRow = 0; this.#gotoSyncWidget(); return true;
      case 'End':
        peek.focusedRow = rows.length - 1;
        this.#gotoSyncWidget();
        return true;
      case 'ArrowRight': {
        const row = rows[peek.focusedRow];
        if (row?.type === 'file' && !peek.expanded.has(row.group)) {
          peek.expanded.add(row.group);
          this.#gotoSyncWidget();
        }
        return true;
      }
      case 'ArrowLeft': {
        const row = rows[peek.focusedRow];
        if (row?.type === 'file' && peek.expanded.has(row.group)) {
          peek.expanded.delete(row.group);
          this.#gotoSyncWidget();
        } else if (row?.type === 'reference') {
          const fileRow = rows.findIndex(
            (candidate) => candidate.type === 'file'
              && candidate.group === row.group);
          if (fileRow >= 0) peek.focusedRow = fileRow;
          this.#gotoSyncWidget();
        }
        return true;
      }
      case 'Enter': {
        const row = rows[peek.focusedRow];
        if (!row) return true;
        if (event.ctrl || event.meta) {
          if (row.type === 'reference') {
            this.#peekOpenReference(row.reference, 'side');
          }
        } else if (row.type === 'file') {
          this.#peekToggleGroup(row.group);
        } else {
          this.#peekShowReference(row.reference);
          this.#gotoSyncWidget();
        }
        return true;
      }
      case 'F4':
        this.#peekNextReference(!event.shift);
        return true;
      case 'Escape':
        if (this.getOption('stablePeek')) return true;
        this.#closePeek(true);
        return true;
      default:
        return false;
    }
  }

  /** Whether a point is inside the peek zone or the quick-input
   * widget. The widget's own mouse handlers rebuild their rows, so
   * by the time the editor's mousedown handler runs the event
   * target may be detached and its `closest` checks fail; the
   * geometry does not lie. */
  #gotoWidgetContains(x, y) {
    if (!this.#goto.peek && !this.#goto.quickInput) return false;
    for (const selector of ['.zone-widget', '.quick-input-widget']) {
      const element = this.#root.querySelector(selector);
      if (!element) continue;
      const rect = element.getBoundingClientRect();
      if (rect.width && x >= rect.left && x <= rect.right
        && y >= rect.top && y <= rect.bottom) {
        return true;
      }
    }
    return false;
  }

  /** Clean the go-to state up with the model. */
  #gotoDetach() {
    this.#closePeek(false);
    this.#quickInputHide({ focusEditor: false, restore: false });
    this.#closeGotoMessage();
    this.#clearDefinitionLink();
    this.#goto.symbolNav = null;
    this.#goto.outlineCache = null;
    clearTimeout(this.#goto.stickyTimer);
  }

  // -- Parameter hints, inlay hints, code lens ------------------------------
  //
  // The controllers of `parameterHints.js`, `inlayHintsController.js`
  // and `codelensController.js` over the core's computation and the
  // Rust widget DOM / injected-text rendering.

  #registerHints() {
    this.#parameterHints = {
      state: 'default', // default | pending | active
      hints: null,
      previouslyActive: null,
      pendingTriggers: [],
      triggerId: 0,
      timer: 0,
      delayerTriggered: false,
      triggerChars: new Set(),
      retriggerChars: new Set(),
      triggerOnType: true,
      lastResult: null,
      requestToken: null,
      visible: false,
      showClass: false,
      showTimer: 0,
      announcedLabel: null,
      placement: null,
      widgetCreated: false,
    };
    this.#inlayHints = {
      items: [], // {hint, anchor:{range, direction}, provider, resolved, resolving}
      decorationIds: [],
      metadata: new Map(), // decoration id -> {item, part, whitespace, content, classRef}
      renderMode: 'normal', // normal | invisible
      schedulerTimer: 0,
      schedulerDelay: 25,
      scheduled: false,
      generation: 0,
      cursorInfo: null,
      cursorTimer: 0,
      activePart: null, // {item, index, hasTriggerModifier}
      ruleFactory: new DynamicCssRules(),
      watchedProviders: new Set(),
      providerSubscriptions: [],
      modifierListener: null,
      sessionModel: null,
      fragmentDispose: null,
      linkMouseDown: null,
    };
    this.#codeLens = {
      lenses: [], // groups: {line, items:[{symbol, provider}], children, fadeIn, decorationIds}
      model: null, // {lenses:[{symbol, provider}], dispose}
      oldModels: [],
      schedulerTimer: 0,
      provideDelay: 250,
      resolveTimer: 0,
      resolveDelay: 250,
      generation: 0,
      idPool: 0,
      providerSubscriptions: [],
      cacheTimer: 0,
      widgetCreated: false,
    };
    for (const [id, label, keybindings, precondition] of [
      ...PARAMETER_HINTS_ACTIONS, ...CODE_LENS_ACTIONS,
    ]) {
      this.#actions.set(id, {
        id, label, alias: label, keybindings, precondition: null,
        isSupported: () => this.#hintsActionSupported(id),
        run: (_editor, args) => this.#runHintsCommand(id, args),
      });
    }
    this.#contributions.set('editor.controller.parameterHints', {
      getId: () => 'editor.controller.parameterHints',
      cancel: () => this.#parameterHintsCancel(),
      previous: () => this.#parameterHintsNavigate(false),
      next: () => this.#parameterHintsNavigate(true),
      trigger: (context) => this.#parameterHintsTrigger(context, 0),
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.InlayHints', {
      getId: () => 'editor.contrib.InlayHints',
      dispose: () => {},
    });
    this.#contributions.set('css.editor.codeLens', {
      getId: () => 'css.editor.codeLens',
      getModel: () => this.#codeLensGetModel(),
      dispose: () => {},
    });
    this.#emitters.selection.event((e) => this.#parameterHintsCursorChanged(e));
    this.#emitters.content.event(() => {
      this.#parameterHintsContentChanged();
      this.#inlayHintsContentChanged();
      this.#codeLensContentChanged();
    });
    this.#emitters.blur.event(() => {
      // `onDidBlurEditorWidget`: focus leaving the editor widget.
      setTimeout(() => {
        if (!this.#disposed && !this.#root.contains(document.activeElement)) {
          this.#parameterHintsCancel();
        }
      }, 0);
      this.#codeLensBlurred();
    });
    this.#emitters.focus.event(() => this.#codeLensFocused());
    this.#emitters.scroll.event((e) => {
      this.#inlayHintsScrolled(e);
      this.#codeLensScrolled(e);
      if (this.#parameterHints.visible) this.#parameterHintsSyncWidget();
      if (this.#codeLens.lenses.length) this.#codeLensSyncWidget();
    });
    this.#parameterHintsConfigChanged();
  }

  #hintsActionSupported(id) {
    if (!this.#model) return false;
    if (id === 'editor.action.triggerParameterHints') {
      return signatureHelpProviders.has(this.#model);
    }
    if (id === 'codelens.showLensesInCurrentLine') {
      return codeLensProviders.has(this.#model);
    }
    return true;
  }

  /** Providers registered or disposed (`onDidChange` of the three
   * registries): parameter hints recompute their trigger characters,
   * inlay hints and code lens restart their sessions. */
  hintsProvidersChanged() {
    if (this.#disposed || !this.#parameterHints) return;
    this.#parameterHintsModelChanged();
    this.#inlayHintsUpdate();
    this.#codeLensModelChanged();
  }

  #hintsModelChanged() {
    if (!this.#parameterHints) return;
    this.#parameterHintsModelChanged();
    this.#inlayHintsUpdate();
    this.#codeLensModelChanged();
  }

  #hintsDetach() {
    if (!this.#parameterHints) return;
    this.#parameterHintsCancel();
    this.#inlayHintsTeardown(true);
    this.#codeLensTeardown(true);
  }

  #runHintsCommand(id, payload) {
    switch (id) {
      case 'editor.action.triggerParameterHints':
        this.#parameterHintsTrigger({ triggerKind: 1 }, 0);
        return true;
      case 'closeParameterHints':
        if (this.#parameterHints.visible || this.#parameterHintsIsTriggered()) {
          this.#parameterHintsCancel();
        }
        return true;
      case 'showPrevParameterHint':
        this.#parameterHintsNavigate(false);
        return true;
      case 'showNextParameterHint':
        this.#parameterHintsNavigate(true);
        return true;
      case 'codelens.showLensesInCurrentLine':
        void this.#codeLensShowCurrentLine();
        return true;
      case '_executeSignatureHelpProvider':
        return this.#executeSignatureHelpProvider(payload);
      case '_executeInlayHintProvider':
        return this.#executeInlayHintProvider(payload);
      case '_executeCodeLensProvider':
        return this.#executeCodeLensProvider(payload);
      default:
        return false;
    }
  }

  // -- Parameter hints (`parameterHintsModel.js`) --

  #parameterHintsOptions() {
    return parameterHintsValidateOptions(this.#options.parameterHints ?? null);
  }

  #parameterHintsConfigChanged() {
    const state = this.#parameterHints;
    if (!state) return;
    state.triggerOnType = this.#parameterHintsOptions().enabled;
    if (!state.triggerOnType) this.#parameterHintsCancel();
  }

  #parameterHintsModelChanged() {
    const state = this.#parameterHints;
    this.#parameterHintsCancel();
    state.triggerChars.clear();
    state.retriggerChars.clear();
    if (!this.#model) return;
    for (const provider of signatureHelpProviders.ordered(this.#model)) {
      for (const ch of provider.signatureHelpTriggerCharacters ?? []) {
        if (ch.length) {
          state.triggerChars.add(ch.charCodeAt(0));
          state.retriggerChars.add(ch.charCodeAt(0));
        }
      }
      for (const ch of provider.signatureHelpRetriggerCharacters ?? []) {
        if (ch.length) state.retriggerChars.add(ch.charCodeAt(0));
      }
    }
  }

  #parameterHintsIsTriggered() {
    const state = this.#parameterHints;
    return state.state === 'active' || state.state === 'pending'
      || state.delayerTriggered;
  }

  #parameterHintsCancel(silent = false) {
    const state = this.#parameterHints;
    if (!state) return;
    state.requestToken?.cancel();
    state.requestToken = null;
    state.state = 'default';
    state.hints = null;
    state.previouslyActive = null;
    clearTimeout(state.timer);
    state.timer = 0;
    state.delayerTriggered = false;
    if (!silent) this.#parameterHintsChanged(null);
  }

  #parameterHintsTrigger(context, delay = 120) {
    const state = this.#parameterHints;
    if (!this.#model || !signatureHelpProviders.has(this.#model)) return;
    const triggerId = ++state.triggerId;
    state.pendingTriggers.push(context);
    // The `Delayer`: each trigger resets the timeout, the latest
    // task runs.
    clearTimeout(state.timer);
    state.delayerTriggered = true;
    state.timer = setTimeout(() => {
      state.timer = 0;
      state.delayerTriggered = false;
      void this.#parameterHintsDoTrigger(triggerId);
    }, delay);
  }

  async #parameterHintsDoTrigger(triggerId) {
    const state = this.#parameterHints;
    const isRetrigger = state.state === 'active' || state.state === 'pending';
    const activeSignatureHelp = state.state === 'active'
      ? state.hints
      : state.state === 'pending' ? state.previouslyActive : undefined;
    this.#parameterHintsCancel(true);
    if (state.pendingTriggers.length === 0) return false;
    let context = state.pendingTriggers[0];
    for (const current of state.pendingTriggers.slice(1)) {
      if (parameterHintsMergeTrigger(context.triggerKind, current.triggerKind)) {
        context = current;
      }
    }
    state.pendingTriggers = [];
    const triggerContext = {
      triggerKind: context.triggerKind,
      triggerCharacter: context.triggerCharacter,
      isRetrigger,
      activeSignatureHelp,
    };
    if (!this.#model) return false;
    const model = this.#model;
    const position = this.getPosition();
    const tokenSource = new CancellationTokenSource();
    state.requestToken = tokenSource;
    state.state = 'pending';
    state.previouslyActive = activeSignatureHelp ?? null;
    let result;
    try {
      result = await this.#provideSignatureHelp(
        model, position, triggerContext, tokenSource.token);
    } catch {
      if (triggerId === state.triggerId) state.state = 'default';
      return false;
    }
    if (triggerId !== state.triggerId) {
      result?.dispose();
      return false;
    }
    if (!result || !result.value.signatures || result.value.signatures.length === 0) {
      result?.dispose();
      state.lastResult?.dispose();
      state.lastResult = null;
      this.#parameterHintsCancel();
      return false;
    }
    state.state = 'active';
    state.hints = result.value;
    state.lastResult?.dispose();
    state.lastResult = result;
    this.#parameterHintsChanged(state.hints);
    return true;
  }

  /** `provideSignatureHelp`: the first provider with a result wins. */
  async #provideSignatureHelp(model, position, context, token) {
    for (const provider of signatureHelpProviders.ordered(model)) {
      try {
        const result = await provider.provideSignatureHelp(model, position, token, context);
        if (result) return result;
      } catch {
        // `onUnexpectedExternalError`: no result from it.
      }
    }
    return undefined;
  }

  #parameterHintsNavigate(forward) {
    const state = this.#parameterHints;
    this.focus();
    if (state.state !== 'active') return;
    const length = state.hints.signatures.length;
    const next = parameterHintsNextSignature(
      state.hints.activeSignature, length,
      this.#parameterHintsOptions().cycle, forward);
    if (next < 0) {
      this.#parameterHintsCancel();
      return;
    }
    state.hints = { ...state.hints, activeSignature: next };
    this.#parameterHintsChanged(state.hints);
  }

  /** `onChangedHints`: show and render, or hide. */
  #parameterHintsChanged(hints) {
    const state = this.#parameterHints;
    if (hints) {
      if (!state.visible) {
        state.visible = true;
        state.showClass = false;
        clearTimeout(state.showTimer);
        state.showTimer = setTimeout(() => {
          state.showClass = true;
          this.#parameterHintsSyncWidget();
        }, 100);
      }
      this.#parameterHintsSyncWidget();
    } else if (state.visible) {
      state.visible = false;
      state.showClass = false;
      state.announcedLabel = null;
      clearTimeout(state.showTimer);
      this.#rustView?.updateParameterHintsWidget(JSON.stringify({ visible: false }));
      state.placement = null;
    }
  }

  #parameterHintsSyncWidget() {
    const state = this.#parameterHints;
    if (!state.visible || !state.hints || !this.#rustView) return;
    const plan = parameterHintsRender(state.hints);
    if (plan.announce && state.announcedLabel !== plan.announce) {
      ariaAlert(plan.announce);
      state.announcedLabel = plan.announce;
    }
    const position = this.getPosition();
    const root = this.#root.getBoundingClientRect();
    const caret = position
      ? this.#caretBox(position.lineNumber, position.column) : null;
    const docs = (plan.signature?.docs ?? []).map((doc) => {
      const documentation = doc.documentation;
      return typeof documentation === 'string'
        ? { kind: doc.kind, text: documentation }
        : { kind: doc.kind, markdown: markdownContentSync(documentation, this.#options.markdownImages?.allowedOrigins ?? []) };
    });
    state.widgetCreated = true;
    const placement = JSON.parse(this.#rustView.updateParameterHintsWidget(JSON.stringify({
      visible: true,
      showClass: state.showClass,
      multiple: plan.multiple,
      overloads: plan.overloads,
      before: plan.signature?.before ?? '',
      active: plan.signature?.active ?? '',
      after: plan.signature?.after ?? '',
      hasParameters: !!plan.signature?.hasParameters,
      hasDocs: !!plan.signature?.hasDocs,
      docs,
      anchorLeft: caret ? caret.left - root.left : 0,
      anchorTop: caret ? caret.top - root.top : 0,
      lineHeight: this.#lineHeight(),
      editorWidth: root.width,
      editorHeight: root.height,
      fontSize: this.#options.fontSize || 14,
      fontFamily: this.#options.fontFamily,
    })));
    state.placement = placement.width ? placement : null;
  }

  /** `onDidType`. */
  #parameterHintsTyped(text) {
    const state = this.#parameterHints;
    if (!state?.triggerOnType || !text) return;
    const lastCharIndex = text.length - 1;
    const code = text.charCodeAt(lastCharIndex);
    if (state.triggerChars.has(code)
      || (this.#parameterHintsIsTriggered() && state.retriggerChars.has(code))) {
      this.#parameterHintsTrigger({
        triggerKind: 2,
        triggerCharacter: text.charAt(lastCharIndex),
      });
    }
  }

  #parameterHintsCursorChanged(e) {
    if (e.source === 'mouse') {
      this.#parameterHintsCancel();
    } else if (this.#parameterHintsIsTriggered()) {
      this.#parameterHintsTrigger({ triggerKind: 3 });
      if (this.#parameterHints.visible) this.#parameterHintsSyncWidget();
    }
  }

  #parameterHintsContentChanged() {
    if (this.#parameterHintsIsTriggered()) {
      this.#parameterHintsTrigger({ triggerKind: 3 });
    }
  }

  /** The parameter hints keybindings: CtrlCmd+Shift+Space invokes;
   * while visible, Escape closes and Up/Down (Alt+Up/Down) cycle
   * the signatures when there are several. */
  #parameterHintsKey(e) {
    const state = this.#parameterHints;
    const ctrlCmd = IS_MAC ? e.meta && !e.ctrl : e.ctrl && !e.meta;
    if (ctrlCmd && e.shift && !e.alt && e.code === 'Space') {
      if (this.#model && signatureHelpProviders.has(this.#model)) {
        this.trigger('keyboard', 'editor.action.triggerParameterHints');
        return true;
      }
      return false;
    }
    if (!state.visible) return false;
    if (e.key === 'Escape' && !e.ctrl && !e.meta && !e.alt) {
      this.trigger('keyboard', 'closeParameterHints');
      return true;
    }
    const multiple = state.hints?.signatures.length > 1;
    if (multiple && !e.ctrl && !e.meta && !e.shift
      && (e.key === 'ArrowUp' || e.key === 'ArrowDown')) {
      this.trigger('keyboard',
        e.key === 'ArrowUp' ? 'showPrevParameterHint' : 'showNextParameterHint');
      return true;
    }
    return false;
  }

  async #executeSignatureHelpProvider(payload) {
    const [uri, position, triggerCharacter] = Array.isArray(payload) ? payload : [];
    const model = modelService.getModel(uri) ?? this.#model;
    if (!model || !position) return undefined;
    const result = await this.#provideSignatureHelp(
      model, Position.lift(position),
      { triggerKind: 1, isRetrigger: false, triggerCharacter },
      { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) });
    if (!result) return undefined;
    setTimeout(() => result.dispose(), 0);
    return result.value;
  }

  // -- Inlay hints (`inlayHintsController.js`) --

  #inlayHintsOptions() {
    return inlayHintsValidateOptions(this.#options.inlayHints ?? null);
  }

  /** `_update`: restart the session for the current model/options. */
  #inlayHintsUpdate() {
    const state = this.#inlayHints;
    if (!state) return;
    const previousModel = state.sessionModel;
    this.#inlayHintsTeardown(false);
    if (previousModel && !previousModel.isDisposed()) {
      this.#inlayHintsCacheStore(previousModel);
    }
    const options = this.#inlayHintsOptions();
    if (options.enabled === 'off') return;
    const model = this.#model;
    if (!model || !inlayHintsProviders.has(model)) return;
    state.sessionModel = model;
    if (options.enabled === 'on') {
      state.renderMode = 'normal';
    } else {
      const defaultMode = options.enabled === 'onUnlessPressed' ? 'normal' : 'invisible';
      const altMode = options.enabled === 'onUnlessPressed' ? 'invisible' : 'normal';
      state.renderMode = defaultMode;
      const onModifier = (e) => {
        if (!this.#model) return;
        const mode = e.altKey && e.ctrlKey && !(e.shiftKey || e.metaKey)
          ? altMode : defaultMode;
        if (mode !== state.renderMode) {
          state.renderMode = mode;
          const copies = this.#inlayHintsCopies(model);
          this.#inlayHintsDecorators([model.getFullModelRange()], copies);
          this.#inlayHintsSchedule(0);
        }
      };
      window.addEventListener('keydown', onModifier);
      window.addEventListener('keyup', onModifier);
      state.modifierListener = onModifier;
    }
    const cached = inlayHintsCache.get(
      `${model.uri.toString()}/${model.getVersionId()}`);
    if (cached) {
      this.#inlayHintsDecorators([model.getFullModelRange()], cached);
    }
    this.#inlayHintsSchedule(0);
  }

  #inlayHintsTeardown(detach) {
    const state = this.#inlayHints;
    state.generation++;
    clearTimeout(state.schedulerTimer);
    state.schedulerTimer = 0;
    state.scheduled = false;
    clearTimeout(state.cursorTimer);
    state.cursorTimer = 0;
    state.cursorInfo = null;
    state.activePart = null;
    for (const subscription of state.providerSubscriptions) subscription.dispose();
    state.providerSubscriptions = [];
    state.watchedProviders.clear();
    if (state.modifierListener) {
      window.removeEventListener('keydown', state.modifierListener);
      window.removeEventListener('keyup', state.modifierListener);
      state.modifierListener = null;
    }
    state.fragmentDispose?.();
    state.fragmentDispose = null;
    state.linkMouseDown = null;
    this.#inlayHintsRemoveDecorations();
    state.items = [];
    if (detach) state.sessionModel = null;
  }

  #inlayHintsRemoveDecorations() {
    const state = this.#inlayHints;
    if (state.decorationIds.length && this.#model) {
      this.removeDecorations(state.decorationIds);
    }
    state.decorationIds = [];
    state.metadata.clear();
  }

  #inlayHintsSchedule(delay = inlayHintsDebounce.get(this.#model)) {
    const state = this.#inlayHints;
    if (!state.sessionModel) return;
    clearTimeout(state.schedulerTimer);
    state.scheduled = true;
    const generation = state.generation;
    state.schedulerTimer = setTimeout(() => {
      state.scheduled = false;
      state.schedulerTimer = 0;
      if (generation === state.generation) void this.#inlayHintsFetch();
    }, delay);
  }

  #inlayHintsRanges() {
    const model = this.#model;
    const visible = this.getVisibleRangesPlusViewportAboveBelow();
    const lineCount = model.getLineCount();
    const maxColumns = [];
    for (let line = 1; line <= lineCount; line++) {
      maxColumns.push(model.getLineMaxColumn(line));
    }
    return inlayHintsRanges(
      visible.map((r) => [r.startLineNumber, r.startColumn, r.endLineNumber, r.endColumn]),
      lineCount, maxColumns)
      .map(([sl, sc, el, ec]) => new Range(sl, sc, el, ec));
  }

  /** `InlayHintsFragments.create` plus the scheduler's bookkeeping. */
  async #inlayHintsFetch() {
    const state = this.#inlayHints;
    const model = this.#model;
    if (!model || state.sessionModel !== model) return;
    const generation = state.generation;
    const started = Date.now();
    state.fragmentDispose?.();
    state.fragmentDispose = null;
    const tokenSource = new CancellationTokenSource();
    let fragments;
    try {
      fragments = await this.#inlayHintsFragments(
        model, this.#inlayHintsRanges(), tokenSource.token);
    } catch {
      return; // cancelled or the model went away
    }
    if (generation !== state.generation || this.#model !== model) {
      fragments.dispose();
      return;
    }
    state.schedulerDelay = inlayHintsDebounce.update(model, Date.now() - started);
    for (const provider of fragments.providers) {
      if (typeof provider.onDidChangeInlayHints === 'function'
        && !state.watchedProviders.has(provider)) {
        state.watchedProviders.add(provider);
        state.providerSubscriptions.push(provider.onDidChangeInlayHints(() => {
          if (!state.scheduled) this.#inlayHintsSchedule();
        }));
      }
    }
    state.items = fragments.items;
    state.fragmentDispose = fragments.dispose;
    this.#inlayHintsDecorators(fragments.ranges, fragments.items);
    this.#inlayHintsCacheStore(model);
  }

  async #inlayHintsFragments(model, ranges, token) {
    const data = [];
    const providers = inlayHintsProviders.ordered(model).reverse();
    await Promise.all(providers.flatMap((provider) => ranges.map(async (range) => {
      try {
        const result = await provider.provideInlayHints(model, range, token);
        if (result?.hints.length || provider.onDidChangeInlayHints) {
          data.push([result ?? { hints: [], dispose() {} }, provider]);
        }
      } catch {
        // `onUnexpectedExternalError`: no hints from it.
      }
    })));
    if (token.isCancellationRequested || model.isDisposed()) {
      for (const [list] of data) list.dispose?.();
      throw new Error('cancelled');
    }
    const items = [];
    const providerSet = new Set();
    for (const [list, provider] of data) {
      providerSet.add(provider);
      for (const hint of list.hints) {
        const position = model.validatePosition(hint.position);
        const word = model.getWordAtPosition(position);
        const tokens = this.#inlayLineTokens(model, position.lineNumber);
        const [startColumn, endColumn, direction] = inlayAnchor(
          position.column,
          word ? [word.startColumn, word.endColumn] : null,
          tokens);
        items.push({
          hint,
          anchor: {
            range: new Range(
              position.lineNumber, startColumn, position.lineNumber, endColumn),
            direction,
          },
          provider,
          resolved: false,
          resolving: null,
        });
      }
    }
    items.sort((a, b) => Position.compare(a.hint.position, b.hint.position));
    return {
      ranges,
      items,
      providers: providerSet,
      dispose: () => { for (const [list] of data) list.dispose?.(); },
    };
  }

  /** The line's token ranges as 0-based `[start, end]` offsets. */
  #inlayLineTokens(model, lineNumber) {
    model.core.tokenizeIfCheap(lineNumber);
    const encoded = model.core.currentEncodedLineTokens(lineNumber);
    const tokens = [];
    let start = 0;
    for (let i = 0; i + 1 < encoded.length; i += 2) {
      tokens.push([start, encoded[i]]);
      start = encoded[i];
    }
    if (tokens.length === 0) tokens.push([0, model.getLineLength(lineNumber)]);
    return tokens;
  }

  #inlayHintsCacheStore(model) {
    cacheSet(
      inlayHintsCache,
      `${model.uri.toString()}/${model.getVersionId()}`,
      this.#inlayHintsCopies(model),
      50);
  }

  /** `_copyInlayHintsWithCurrentAnchor`. */
  #inlayHintsCopies(model) {
    const state = this.#inlayHints;
    const items = new Map();
    for (const [id, data] of state.metadata) {
      if (items.has(data.item)) continue;
      const range = model.getDecorationRange(id);
      if (range) {
        items.set(data.item, {
          ...data.item,
          anchor: { range, direction: data.item.anchor.direction },
        });
      }
    }
    return [...items.values()];
  }

  /** `_updateHintsDecorators`: the core's plan becomes injected-text
   * decorations over the items' anchors. */
  #inlayHintsDecorators(ranges, items) {
    const state = this.#inlayHints;
    if (!this.#model) return;
    const options = this.#inlayHintsOptions();
    const editorFontSize = this.#options.fontSize || 14;
    const editorFontFamily = this.#options.fontFamily;
    const [fontSize, fontFamily, padding, isUniform] = inlayLayoutInfo(
      options, editorFontSize, editorFontFamily);
    this.#root.style.setProperty('--code-editorInlayHintsFontFamily', fontFamily);
    this.#root.parentElement?.style.setProperty('--code-editorInlayHintsFontFamily', fontFamily);
    // The fixed lengths while typing (cursor does not jump).
    const fixedLengths = new Map();
    if (state.cursorInfo && state.cursorInfo.notEarlierThan > Date.now()
      && ranges.some((range) => range.containsPosition(state.cursorInfo.position))) {
      const { position } = state.cursorInfo;
      state.cursorInfo = null;
      const lengths = new Map();
      for (const decoration of this.getLineDecorations(position.lineNumber) ?? []) {
        const data = state.metadata.get(decoration.id);
        if (!data || decoration.range.startColumn > position.column) continue;
        if (!data.whitespace) {
          lengths.set(data.item, (lengths.get(data.item) ?? 0) + data.content.length);
        }
      }
      const eligible = items.filter((item) => (
        item.anchor.range.startLineNumber === position.lineNumber
        && item.anchor.range.endColumn <= position.column));
      const matched = inlayFixedLengths([...lengths.values()], eligible.length);
      eligible.forEach((item, index) => fixedLengths.set(item, matched[index]));
    }
    const active = state.activePart
      ? {
        item: items.indexOf(state.activePart.item),
        index: state.activePart.index,
        hasTriggerModifier: state.activePart.hasTriggerModifier,
      }
      : null;
    const plan = inlayDecorationsPlan({
      items: items.map((item) => ({
        line: item.anchor.range.startLineNumber,
        kind: item.hint.kind ?? null,
        paddingLeft: !!item.hint.paddingLeft,
        paddingRight: !!item.hint.paddingRight,
        textEdits: item.hint.textEdits ?? null,
        label: item.hint.label,
        fixedLength: fixedLengths.get(item) ?? null,
      })),
      maximumLength: options.maximumLength,
      fontSize,
      editorFontSize,
      padding,
      isUniform,
      active: active && active.item >= 0 ? active : null,
    });
    const newDecorations = plan.map((entry) => {
      const item = items[entry.item];
      const classRef = state.ruleFactory.createClassNameRef(entry.css);
      const attachedData = entry.whitespace || entry.part === null
        ? { whitespace: entry.whitespace }
        : { item, index: entry.part, rustacoInlay: true };
      return {
        item,
        part: entry.part,
        whitespace: entry.whitespace,
        content: entry.content,
        classRef,
        decoration: {
          range: item.anchor.range,
          options: {
            description: 'InlayHint',
            showIfCollapsed: item.anchor.range.isEmpty(),
            collapseOnReplaceEdit: !item.anchor.range.isEmpty(),
            stickiness: TrackedRangeStickiness.AlwaysGrowsWhenTypingAtEdges,
            [item.anchor.direction]: state.renderMode === 'normal'
              ? {
                content: entry.content,
                inlineClassNameAffectsLetterSpacing: true,
                inlineClassName: classRef.className,
                cursorStops: entry.cursorStops,
                attachedData,
                widthInEm: entry.widthInEm ?? undefined,
              }
              : undefined,
          },
        },
      };
    });
    const idsToReplace = [];
    for (const [id, data] of state.metadata) {
      const range = this.#model.getDecorationRange(id);
      if (range && ranges.some((r) => r.containsRange(range))) {
        idsToReplace.push(id);
        data.classRef.dispose();
        state.metadata.delete(id);
      }
    }
    const newIds = this.deltaDecorations(
      idsToReplace, newDecorations.map((entry) => entry.decoration));
    newIds.forEach((id, index) => state.metadata.set(id, newDecorations[index]));
    state.decorationIds = [...state.metadata.keys()];
    this.#render();
  }

  #inlayHintsContentChanged() {
    const state = this.#inlayHints;
    if (!state?.sessionModel) return;
    const delay = Math.max(state.schedulerDelay, 800);
    state.cursorInfo = {
      position: this.getPosition(),
      notEarlierThan: Date.now() + delay,
    };
    clearTimeout(state.cursorTimer);
    state.cursorTimer = setTimeout(() => this.#inlayHintsSchedule(0), delay);
    this.#inlayHintsSchedule();
  }

  #inlayHintsScrolled(e) {
    const state = this.#inlayHints;
    if (!state?.sessionModel) return;
    if (e.scrollTopChanged || !state.scheduled) this.#inlayHintsSchedule();
  }

  /** The rendered part for a mouse event's inlay key, or null. */
  #inlayPartFromEvent(e) {
    if (!e.inlayHint) return null;
    const data = this.#inlayHints.metadata.get(e.inlayHint);
    if (!data || data.part === null) return null;
    return { item: data.item, index: data.part };
  }

  #inlayPartOf(rendered) {
    const label = rendered.item.hint.label;
    return typeof label === 'string' ? { label } : label[rendered.index];
  }

  async #inlayResolve(item, token) {
    if (typeof item.provider.resolveInlayHint !== 'function') return;
    if (item.resolving) {
      await item.resolving;
      if (token?.isCancellationRequested) return;
      return this.#inlayResolve(item, token);
    }
    if (!item.resolved) {
      item.resolving = (async () => {
        try {
          const newHint = await item.provider.resolveInlayHint(item.hint, token);
          item.hint.tooltip = newHint?.tooltip ?? item.hint.tooltip;
          item.hint.label = newHint?.label ?? item.hint.label;
          item.hint.textEdits = newHint?.textEdits ?? item.hint.textEdits;
          item.resolved = true;
        } catch {
          item.resolved = false;
        }
      })().finally(() => { item.resolving = null; });
    }
    await item.resolving;
  }

  /** The link gesture's mouse move: resolve, and underline the part
   * when it has a command or location. */
  #inlayHintsMouseMove(e) {
    const state = this.#inlayHints;
    if (!state?.sessionModel) return;
    const rendered = this.#inlayPartFromEvent(e);
    if (!rendered) {
      if (state.activePart) {
        const line = state.activePart.item.anchor.range.startLineNumber;
        state.activePart = null;
        this.#inlayHintsRefreshLine(line);
      }
      return;
    }
    void this.#inlayResolve(rendered.item, new CancellationTokenSource().token);
    const part = this.#inlayPartOf(rendered);
    const hasTriggerModifier = this.#multiCursorModifier() === 'altKey'
      ? (e.ctrl || e.meta) : e.alt;
    const next = part.command || part.location
      ? { item: rendered.item, index: rendered.index, hasTriggerModifier }
      : null;
    const previous = state.activePart;
    if (JSON.stringify([previous?.item === next?.item, previous?.index,
      previous?.hasTriggerModifier])
      !== JSON.stringify([true, next?.index, next?.hasTriggerModifier])
      || (previous === null) !== (next === null)) {
      state.activePart = next;
      this.#inlayHintsRefreshLine(rendered.item.anchor.range.startLineNumber);
    }
  }

  #inlayHintsRefreshLine(lineNumber) {
    if (!this.#model) return;
    const range = new Range(
      lineNumber, 1, lineNumber, this.#model.getLineMaxColumn(lineNumber));
    const lineItems = new Set();
    for (const data of this.#inlayHints.metadata.values()) {
      if (range.containsRange(data.item.anchor.range)) lineItems.add(data.item);
    }
    this.#inlayHintsDecorators([range], [...lineItems]);
  }

  /** The link gesture's execute (modifier click on a part), the
   * double-click text edits, and the context menu. Returns whether
   * the event was the inlay hints'. */
  #inlayHintsMouseDown(e) {
    const rendered = this.#inlayPartFromEvent(e);
    const hasTriggerModifier = this.#multiCursorModifier() === 'altKey'
      ? (e.ctrl || e.meta) : e.alt;
    this.#inlayHints.linkMouseDown = rendered && e.button === 0
      ? { rendered, hasTriggerModifier, line: rendered.item.anchor.range.startLineNumber }
      : null;
    return false;
  }

  #inlayHintsMouseUp(e) {
    const down = this.#inlayHints.linkMouseDown;
    this.#inlayHints.linkMouseDown = null;
    if (e.detail !== 2 && down?.hasTriggerModifier) {
      const rendered = this.#inlayPartFromEvent(e) ?? down.rendered;
      if (rendered.item.anchor.range.startLineNumber === down.line) {
        const part = this.#inlayPartOf(rendered);
        if (part.location) {
          void this.#inlayGoToLocation(e, part.location, rendered.item.anchor.range);
          return true;
        }
        if (part.command) {
          void this.#inlayInvokeCommand(part.command, rendered.item);
          return true;
        }
      }
    }
    if (e.detail !== 2) return false;
    const rendered = this.#inlayPartFromEvent(e);
    if (!rendered) return false;
    void (async () => {
      await this.#inlayResolve(rendered.item, undefined);
      const edits = rendered.item.hint.textEdits;
      if (Array.isArray(edits) && edits.length) {
        this.executeEdits('inlayHint.default', edits.map((edit) => ({
          range: Range.lift(edit.range),
          text: edit.text,
          forceMoveMarkers: false,
        })));
        this.#inlayHintsSchedule(0);
      }
    })();
    return true;
  }

  async #inlayGoToLocation(e, location, originRange) {
    const model = modelService.getModel(location.uri);
    const range = Range.lift(location.range);
    const openToSide = e.alt && (e.ctrl || e.meta);
    const canPeek = !openToSide && this.getOption('definitionLinkOpensInPeek')
      && !this.isPeekPreview();
    const link = gotoLink({ uri: location.uri, range });
    if (model === this.#model) {
      // `goToDefinitionWithLocation` runs the definition action at
      // the location, it does not jump to the location itself.
      await this.#navigate('definition', {
        position: range.getStartPosition(),
        peek: canPeek, side: openToSide, muteMessage: true,
      });
    } else if (link) {
      this.#jumpTo({ link, range }, openToSide);
    }
  }

  async #inlayInvokeCommand(command, item) {
    try {
      await this.#executeCommand(command.id, command.arguments ?? []);
    } catch {
      // The notification service is not ported; the error is dropped
      // as Monaco's notification would only report it.
      void item;
    }
  }

  /** The inlay context menu (`showGoToContextMenu`): the symbol
   * navigation entries plus the part's command, when the part has a
   * location. Returns whether it showed. */
  async #inlayHintsContextMenu(e) {
    const rendered = this.#inlayPartFromEvent(e);
    if (!rendered) return false;
    await this.#inlayResolve(rendered.item, undefined);
    const part = this.#inlayPartOf(rendered);
    if (!part.location) return false;
    const items = [];
    const navigation = [
      ['Go to Definition', 'editor.action.revealDefinition'],
      ['Go to Declaration', 'editor.action.revealDeclaration'],
      ['Go to Type Definition', 'editor.action.goToTypeDefinition'],
      ['Go to Implementations', 'editor.action.goToImplementation'],
      ['Go to References', 'editor.action.goToReferences'],
      ['Peek Definition', 'editor.action.peekDefinition'],
      ['Peek Declaration', 'editor.action.peekDeclaration'],
      ['Peek Type Definition', 'editor.action.peekTypeDefinition'],
      ['Peek Implementations', 'editor.action.peekImplementation'],
      ['Peek References', 'editor.action.referenceSearch.trigger'],
    ];
    for (const [label, id] of navigation) {
      items.push([label, () => {
        void this.#inlayNavigate(id, part.location, rendered.item.anchor.range);
      }]);
    }
    if (part.command) {
      items.push([part.command.title, () => {
        void this.#inlayInvokeCommand(part.command, rendered.item);
      }]);
    }
    this.#showHintsMenu(e, items);
    return true;
  }

  async #inlayNavigate(id, location, originRange) {
    const model = modelService.getModel(location.uri);
    if (!model) return;
    const range = Range.lift(location.range);
    const kinds = {
      'editor.action.revealDefinition': 'definition',
      'editor.action.peekDefinition': 'definition',
      'editor.action.revealDeclaration': 'declaration',
      'editor.action.peekDeclaration': 'declaration',
      'editor.action.goToTypeDefinition': 'typeDefinition',
      'editor.action.peekTypeDefinition': 'typeDefinition',
      'editor.action.goToImplementation': 'implementation',
      'editor.action.peekImplementation': 'implementation',
      'editor.action.goToReferences': 'references',
      'editor.action.referenceSearch.trigger': 'references',
    };
    if (model === this.#model && kinds[id]) {
      await this.#navigate(kinds[id], {
        position: range.getStartPosition(),
        peek: id.includes('peek') || id.includes('referenceSearch'),
        muteMessage: true,
      });
      return;
    }
    const link = gotoLink({ uri: location.uri, range });
    if (link) this.#jumpTo({ link, range }, false);
  }

  /** A small menu for the inlay/code-lens pickers, in the shell
   * context menu's shape. */
  #showHintsMenu(e, items, placeholder) {
    document.querySelector('.rustaco-context-menu')?.remove();
    const menu = document.createElement('div');
    menu.className = 'rustaco-context-menu monaco-menu-container';
    menu.style.cssText = `position:fixed;left:${e.x}px;top:${e.y}px;z-index:1000;background:var(--vscode-menu-background,#252526);color:var(--vscode-menu-foreground,#ccc);border:1px solid var(--vscode-menu-border,#454545);padding:4px 0;min-width:180px;font-size:13px;`;
    if (placeholder) {
      const head = document.createElement('div');
      head.className = 'monaco-menu-item';
      head.style.cssText = 'padding:4px 24px;opacity:0.7;';
      head.textContent = placeholder;
      menu.append(head);
    }
    for (const [label, run] of items) {
      const item = document.createElement('div');
      item.className = 'monaco-menu-item';
      item.style.cssText = 'padding:4px 24px;cursor:pointer;';
      const text = document.createElement('span');
      text.textContent = label;
      item.append(text);
      item.addEventListener('mouseenter', () => {
        item.style.background = 'var(--vscode-menu-selectionBackground,#04395e)';
      });
      item.addEventListener('mouseleave', () => { item.style.background = ''; });
      item.addEventListener('mousedown', (event) => {
        event.preventDefault();
        menu.remove();
        this.focus();
        run();
      });
      menu.append(item);
    }
    menu.tabIndex = -1;
    menu.addEventListener('mousedown', (event) => event.stopPropagation());
    menu.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        menu.remove();
        this.focus();
      }
    });
    this.#root.append(menu);
    menu.focus();
    const close = (event) => {
      if (!menu.contains(event.target)) {
        menu.remove();
        document.removeEventListener('mousedown', close, true);
      }
    };
    document.addEventListener('mousedown', close, true);
  }

  async #executeInlayHintProvider(payload) {
    const [uri, range] = Array.isArray(payload) ? payload : [];
    const model = modelService.getModel(uri) ?? this.#model;
    if (!model || !range) return undefined;
    const fragments = await this.#inlayHintsFragments(
      model, [Range.lift(range)],
      { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) });
    const result = fragments.items.map((item) => item.hint);
    setTimeout(() => fragments.dispose(), 0);
    return result;
  }

  // -- Code lens (`codelensController.js`) --

  #codeLensLayout() {
    const [fontSize, height] = codeLensLayout(
      this.getOption('codeLensFontSize') || 0,
      this.#options.fontSize || 14,
      this.#lineHeight());
    return { fontSize, height };
  }

  #codeLensStyleChanged() {
    const state = this.#codeLens;
    if (!state) return;
    const { fontSize, height } = this.#codeLensLayout();
    const fontFamily = this.getOption('codeLensFontFamily');
    for (const style of [this.#root.style, this.#root.parentElement?.style]) {
      if (!style) continue;
      style.setProperty('--vscode-editorCodeLens-lineHeight', `${height}px`);
      style.setProperty('--vscode-editorCodeLens-fontSize', `${fontSize}px`);
      style.setProperty('--vscode-editorCodeLens-fontFeatureSettings', '');
      if (fontFamily) {
        style.setProperty('--vscode-editorCodeLens-fontFamily', fontFamily);
        style.setProperty(
          '--vscode-editorCodeLens-fontFamilyDefault', '"Droid Sans Mono", monospace');
      }
    }
    this.#render();
    this.#codeLensSyncWidget();
  }

  /** `_onModelChange`: restart the session. */
  #codeLensModelChanged() {
    const state = this.#codeLens;
    if (!state) return;
    this.#codeLensTeardown(false);
    const model = this.#model;
    if (!model) return;
    this.#codeLensStyleChanged();
    if (!this.getOption('codeLens') || model.isTooLargeForTokenization?.()) return;
    const cached = codeLensCache.get(model.uri.toString());
    if (cached && cached.lineCount === model.getLineCount()) {
      this.#codeLensRender(cached.model);
    }
    if (!codeLensProviders.has(model)) {
      if (cached) {
        state.cacheTimer = setTimeout(() => {
          if (codeLensCache.get(model.uri.toString()) === cached) {
            codeLensCache.delete(model.uri.toString());
            this.#codeLensModelChanged();
          }
        }, 30 * 1000);
      }
      return;
    }
    state.sessionModel = model;
    for (const provider of codeLensProviders.ordered(model)) {
      if (typeof provider.onDidChange === 'function') {
        state.providerSubscriptions.push(
          provider.onDidChange(() => this.#codeLensSchedule()));
      }
    }
    this.#codeLensSchedule();
  }

  #codeLensTeardown(detach) {
    const state = this.#codeLens;
    state.generation++;
    clearTimeout(state.schedulerTimer);
    state.schedulerTimer = 0;
    clearTimeout(state.resolveTimer);
    state.resolveTimer = 0;
    clearTimeout(state.cacheTimer);
    state.cacheTimer = 0;
    for (const subscription of state.providerSubscriptions) subscription.dispose();
    state.providerSubscriptions = [];
    for (const old of state.oldModels) old.dispose?.();
    state.oldModels = [];
    state.model?.dispose?.();
    state.model = null;
    this.#codeLensDisposeLenses();
    if (detach) state.sessionModel = null;
  }

  #codeLensDisposeLenses() {
    const state = this.#codeLens;
    const ids = state.lenses.flatMap((group) => group.decorationIds);
    if (ids.length && this.#model) this.removeDecorations(ids);
    state.lenses = [];
    if (state.widgetCreated) {
      this.#rustView?.updateCodeLensWidget(JSON.stringify({ groups: [] }));
    }
    this.#render();
  }

  #codeLensSchedule(delay = codeLensDebounce.get(this.#model)) {
    const state = this.#codeLens;
    if (!state.sessionModel) return;
    clearTimeout(state.schedulerTimer);
    const generation = state.generation;
    state.schedulerTimer = setTimeout(() => {
      state.schedulerTimer = 0;
      if (generation === state.generation) void this.#codeLensFetch();
    }, delay);
  }

  /** `getCodeLensModel`: every provider, sorted by line, rank, column. */
  async #codeLensModelFor(model, token) {
    const providers = codeLensProviders.ordered(model);
    const ranks = new Map(providers.map((provider, i) => [provider, i]));
    const lenses = [];
    const disposables = [];
    await Promise.all(providers.map(async (provider) => {
      try {
        const list = await provider.provideCodeLenses(model, token);
        if (list) {
          if (typeof list.dispose === 'function') disposables.push(list);
          for (const symbol of list.lenses) lenses.push({ symbol, provider });
        }
      } catch {
        // `onUnexpectedExternalError`: no lenses from it.
      }
    }));
    if (token.isCancellationRequested) {
      for (const list of disposables) list.dispose();
      return { lenses: [], dispose() {} };
    }
    const order = codeLensSort(lenses.map(({ symbol, provider }) => [
      symbol.range.startLineNumber, symbol.range.startColumn, ranks.get(provider),
    ]));
    return {
      lenses: order.map((index) => lenses[index]),
      dispose: () => { for (const list of disposables) list.dispose(); },
    };
  }

  async #codeLensFetch() {
    const state = this.#codeLens;
    const model = this.#model;
    if (!model || state.sessionModel !== model) return;
    const generation = state.generation;
    const started = Date.now();
    const tokenSource = new CancellationTokenSource();
    state.fetchToken = tokenSource;
    const result = await this.#codeLensModelFor(model, tokenSource.token);
    if (generation !== state.generation || this.#model !== model
      || tokenSource.token.isCancellationRequested) {
      result.dispose();
      return;
    }
    if (state.model) state.oldModels.push(state.model);
    state.model = result;
    this.#codeLensCacheStore(model, result);
    state.provideDelay = codeLensDebounce.update(model, Date.now() - started);
    this.#codeLensRender(result);
    this.#codeLensResolveSoon();
  }

  #codeLensCacheStore(model, result) {
    const copy = {
      lenses: result.lenses.map((item) => ({
        symbol: {
          range: item.symbol.range,
          command: item.symbol.command
            ? { id: '', title: item.symbol.command.title } : undefined,
        },
        provider: null,
      })),
      dispose() {},
    };
    cacheSet(codeLensCache, model.uri.toString(),
      { lineCount: model.getLineCount(), model: copy }, 20);
  }

  /** `_renderCodeLensSymbols`: group by line, reuse widgets on the
   * same line, create/dispose the rest. The zone height above each
   * lens line is reserved by the view render. */
  #codeLensRender(symbols) {
    const state = this.#codeLens;
    if (!this.#model) return;
    const groups = codeLensGroups(
      symbols.lenses.map((item) => item.symbol.range.startLineNumber),
      this.#model.getLineCount())
      .map((indices) => indices.map((index) => symbols.lenses[index]));
    if (groups.length === 0 && state.lenses.length === 0) return;
    const next = [];
    let groupIndex = 0;
    let lensIndex = 0;
    const disposeGroup = (group) => {
      if (group.decorationIds.length) this.removeDecorations(group.decorationIds);
    };
    while (groupIndex < groups.length && lensIndex < state.lenses.length) {
      const groupLine = groups[groupIndex][0].symbol.range.startLineNumber;
      const lensLine = this.#codeLensGroupLine(state.lenses[lensIndex]);
      if (lensLine < groupLine) {
        disposeGroup(state.lenses[lensIndex]);
        lensIndex++;
      } else if (lensLine === groupLine) {
        const group = state.lenses[lensIndex];
        this.#codeLensUpdateGroup(group, groups[groupIndex]);
        next.push(group);
        groupIndex++;
        lensIndex++;
      } else {
        next.push(this.#codeLensCreateGroup(groups[groupIndex]));
        groupIndex++;
      }
    }
    while (lensIndex < state.lenses.length) {
      disposeGroup(state.lenses[lensIndex]);
      lensIndex++;
    }
    while (groupIndex < groups.length) {
      next.push(this.#codeLensCreateGroup(groups[groupIndex]));
      groupIndex++;
    }
    state.lenses = next;
    this.#render();
    this.#codeLensSyncWidget();
  }

  #codeLensGroupLine(group) {
    const range = group.decorationIds.length
      ? this.#model?.getDecorationRange(group.decorationIds[0]) : null;
    return range ? range.startLineNumber : group.line;
  }

  #codeLensCreateGroup(items) {
    const group = {
      line: items[0].symbol.range.startLineNumber,
      items,
      children: [],
      fadeIn: false,
      decorationIds: [],
      resolved: false,
    };
    group.decorationIds = this.deltaDecorations([], items.map((item) => ({
      range: item.symbol.range,
      options: { description: 'codelens', collapseOnReplaceEdit: true },
    })));
    const withCommands = items
      .filter((item) => item.symbol.command)
      .map((item) => item.symbol);
    if (withCommands.length) {
      this.#codeLensWithCommands(group, withCommands, false);
    }
    return group;
  }

  #codeLensUpdateGroup(group, items) {
    if (group.decorationIds.length) this.removeDecorations(group.decorationIds);
    group.items = items;
    group.line = items[0].symbol.range.startLineNumber;
    group.resolved = false;
    group.decorationIds = this.deltaDecorations([], items.map((item) => ({
      range: item.symbol.range,
      options: { description: 'codelens', collapseOnReplaceEdit: true },
    })));
  }

  #codeLensWithCommands(group, symbols, animate) {
    const plan = codeLensChildren(
      symbols.map((symbol) => symbol
        ? { command: symbol.command ?? null } : null),
      this.#codeLens.idPool);
    this.#codeLens.idPool = plan.idPool;
    group.children = plan.children;
    group.fadeIn = animate && group.wasEmpty !== false;
    group.wasEmpty = false;
    group.symbols = symbols;
  }

  /** The zone heights by line, for the view render. */
  #codeLensZoneHeights() {
    const zones = new Map();
    if (!this.#codeLens?.lenses.length) return zones;
    const { height } = this.#codeLensLayout();
    for (const group of this.#codeLens.lenses) {
      zones.set(this.#codeLensGroupLine(group), height);
    }
    return zones;
  }

  #codeLensSyncWidget() {
    const state = this.#codeLens;
    if (!state || !this.#rustView || !this.#model) return;
    if (!state.lenses.length && !state.widgetCreated) return;
    const root = this.#root.getBoundingClientRect();
    const { height } = this.#codeLensLayout();
    const groups = [];
    for (const group of state.lenses) {
      const line = this.#codeLensGroupLine(group);
      if (line < this.#firstModel || line > this.#lastModel) continue;
      const column = this.#model.getLineFirstNonWhitespaceColumn(line) || 1;
      const caret = this.#caretBox(line, column);
      if (!caret) continue;
      groups.push({
        line,
        left: caret.left - root.left,
        top: caret.top - root.top - (group.children.length ? height : 0),
        height: group.children.length ? height : 0,
        fadeIn: !!group.fadeIn,
        children: group.children,
      });
      group.fadeIn = false;
    }
    state.widgetCreated = true;
    this.#rustView.updateCodeLensWidget(JSON.stringify({
      groups,
      fontSize: this.#codeLensLayout().fontSize,
      fontFamily: this.getOption('codeLensFontFamily'),
      lineHeight: height,
    }));
  }

  #codeLensResolveSoon() {
    if (this.#model && this.#codeLens.sessionModel) {
      clearTimeout(this.#codeLens.resolveTimer);
      const generation = this.#codeLens.generation;
      this.#codeLens.resolveTimer = setTimeout(() => {
        this.#codeLens.resolveTimer = 0;
        if (generation === this.#codeLens.generation) {
          void this.#codeLensResolveViewport();
        }
      }, this.#codeLens.resolveDelay);
    }
  }

  /** `_resolveCodeLensesInViewport`: resolve the visible groups'
   * lenses without commands. Visibility is the rendered window here
   * (Monaco's view zone `isVisible`). */
  async #codeLensResolveViewport() {
    const state = this.#codeLens;
    const model = this.#model;
    if (!model) return;
    const generation = state.generation;
    const toResolve = [];
    for (const group of state.lenses) {
      const line = this.#codeLensGroupLine(group);
      if (line < this.#firstModel || line > this.#lastModel) continue;
      group.items.forEach((item, index) => {
        const range = model.getDecorationRange(group.decorationIds[index]);
        if (range) item.symbol.range = range;
      });
      toResolve.push(group);
    }
    if (toResolve.length === 0) {
      for (const old of state.oldModels) old.dispose?.();
      state.oldModels = [];
      return;
    }
    const started = Date.now();
    const tokenSource = new CancellationTokenSource();
    state.resolveToken = tokenSource;
    await Promise.all(toResolve.map(async (group) => {
      const resolved = new Array(group.items.length);
      await Promise.all(group.items.map(async (item, index) => {
        if (!item.symbol.command
          && typeof item.provider?.resolveCodeLens === 'function') {
          try {
            resolved[index] = await item.provider.resolveCodeLens(
              model, item.symbol, tokenSource.token);
          } catch {
            resolved[index] = undefined;
          }
        } else {
          resolved[index] = item.symbol;
        }
      }));
      if (!tokenSource.token.isCancellationRequested
        && generation === state.generation
        && state.lenses.includes(group)) {
        this.#codeLensWithCommands(group, resolved, true);
        resolved.forEach((symbol, index) => {
          if (symbol) {
            group.items[index].symbol.command =
              symbol.command || group.items[index].symbol.command;
          }
        });
        group.resolved = true;
      }
    }));
    if (generation !== state.generation) return;
    state.resolveDelay = codeLensDebounce.update(model, Date.now() - started);
    if (state.model) this.#codeLensCacheStore(model, state.model);
    for (const old of state.oldModels) old.dispose?.();
    state.oldModels = [];
    this.#codeLensSyncWidget();
  }

  #codeLensContentChanged() {
    const state = this.#codeLens;
    if (!state?.sessionModel) return;
    // Lenses whose anchor collapsed, or that landed on the same line
    // as the previous group, go; the rest follow their decorations.
    const kept = [];
    let lastLine = -1;
    for (const group of state.lenses) {
      const valid = group.decorationIds.some((id, index) => {
        const range = this.#model?.getDecorationRange(id);
        return !!range
          && Range.isEmpty(group.items[index].symbol.range) === range.isEmpty();
      });
      const line = this.#codeLensGroupLine(group);
      if (!valid || lastLine === line) {
        if (group.decorationIds.length) this.removeDecorations(group.decorationIds);
      } else {
        group.line = line;
        kept.push(group);
        lastLine = line;
      }
    }
    state.lenses = kept;
    this.#render();
    this.#codeLensSyncWidget();
    this.#codeLensSchedule();
    clearTimeout(state.resolveTimer);
    state.resolveToken?.cancel();
  }

  #codeLensFocused() {
    if (this.#codeLens?.sessionModel) this.#codeLensSchedule();
  }

  #codeLensBlurred() {
    if (this.#codeLens) {
      clearTimeout(this.#codeLens.schedulerTimer);
      this.#codeLens.schedulerTimer = 0;
    }
  }

  #codeLensScrolled(e) {
    if (e.scrollTopChanged && this.#codeLens?.lenses.length) {
      this.#codeLensResolveSoon();
    }
  }

  async #codeLensGetModel() {
    // Await the in-flight provide/resolve, as Monaco's does; the
    // shell's timers make this approximate.
    const state = this.#codeLens;
    for (let i = 0; i < 40 && (state.schedulerTimer || state.resolveTimer); i++) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return state.model && !state.model.isDisposed ? state.model : undefined;
  }

  /** `codelens.showLensesInCurrentLine`. */
  async #codeLensShowCurrentLine() {
    if (!this.#model) return;
    const lineNumber = this.getSelection().positionLineNumber;
    const model = await this.#codeLensGetModel();
    if (!model) return;
    const items = [];
    for (const lens of model.lenses) {
      if (lens.symbol.command && lens.symbol.range.startLineNumber === lineNumber) {
        items.push({
          label: lens.symbol.command.title,
          command: lens.symbol.command,
        });
      }
    }
    if (items.length === 0) return;
    const caret = this.#caretBox(lineNumber, 1);
    const root = this.#root.getBoundingClientRect();
    this.#showHintsMenu(
      { x: root.left + 40, y: caret ? caret.top : root.top },
      items.map((item) => [
        item.label.replace(/\\?\$\([A-Za-z0-9-]+(?:~[A-Za-z]+)?\)/g, '').trim(),
        () => {
          void this.#executeCommand(
            item.command.id, item.command.arguments ?? []).catch(() => {});
        },
      ]));
  }

  /** A code lens link mousedown: execute its command. */
  #codeLensClick(line, lensIndex) {
    const group = this.#codeLens.lenses.find(
      (candidate) => this.#codeLensGroupLine(candidate) === line);
    const symbol = group?.symbols?.[lensIndex] ?? group?.items[lensIndex]?.symbol;
    const command = symbol?.command;
    if (command?.id) {
      void this.#executeCommand(command.id, command.arguments ?? [])
        .catch(() => {});
    }
  }

  async #executeCodeLensProvider(payload) {
    const [uri, itemResolveCount] = Array.isArray(payload) ? payload : [];
    const model = modelService.getModel(uri) ?? this.#model;
    if (!model) throw new Error('Illegal argument');
    const value = await this.#codeLensModelFor(
      model,
      { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) });
    const result = [];
    const resolve = [];
    let count = itemResolveCount;
    for (const item of value.lenses) {
      if (count === undefined || count === null || item.symbol.command) {
        result.push(item.symbol);
      } else if (count-- > 0 && item.provider.resolveCodeLens) {
        resolve.push(Promise.resolve(item.provider.resolveCodeLens(
          model, item.symbol,
          { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) }))
          .then((symbol) => result.push(symbol || item.symbol)));
      }
    }
    await Promise.all(resolve);
    setTimeout(() => value.dispose(), 100);
    return result;
  }


  // -- Links (`editor/contrib/links`) ---------------------------------------
  //
  // The union, hover message, gesture modifiers and opener decision
  // are the core's (`links.rs`); this shell is `links.js` /
  // `getLinks.js`: the debounced recomputation (Monaco's adaptive
  // 1000-4000ms debounce at its minimum), the detected-link
  // decorations with their hover messages, the click-link gesture
  // (trigger modifier or middle click), resolving through
  // `resolveLink`, and opening through the contributed link openers,
  // then externally / as a command / in an editor. There is no
  // built-in URL detection in the standalone editor: links come
  // only from registered providers.

  #registerLinks() {
    this.#links = {
      timer: 0,
      generation: 0,
      occurrences: new Map(), // decoration id -> {link, provider, decorationId}
      activeId: null,
      listDispose: null,
      lastMouseEvent: null,
      hasTriggerOnMouseDown: false,
      lineOnMouseDown: 0,
    };
    this.#actions.set('editor.action.openLink', {
      id: 'editor.action.openLink', label: 'Open Link', alias: 'Open Link',
      keybindings: [], precondition: null, isSupported: () => true,
      run: (_editor, args) => this.#runLinksCommand('editor.action.openLink', args),
    });
    this.#contributions.set('editor.linkDetector', {
      getId: () => 'editor.linkDetector',
      dispose: () => {},
    });
    this.#emitters.content.event(() => {
      if (this.#model) this.#linksSchedule(linksDebounce.get(this.#model));
    });
    this.#emitters.selection.event((e) => {
      // ClickLinkGesture: a non-empty selection cancels the gesture.
      const selection = e.selection;
      if (selection && selection.startColumn !== selection.endColumn) {
        this.#linksGestureReset();
      }
    });
    this.#emitters.scroll.event((e) => {
      if (e.scrollTopChanged || e.scrollLeftChanged) this.#linksGestureReset();
    });
    this.#linksSchedule(0);
  }

  linksProvidersChanged() {
    if (this.#disposed || !this.#links) return;
    this.#linksStop();
    this.#linksSchedule(0);
  }

  #linksModelChanged() {
    if (!this.#links) return;
    this.#links.occurrences = new Map();
    this.#links.activeId = null;
    this.#linksGestureReset();
    this.#linksStop();
    this.#linksSchedule(0);
  }

  #linksDetach() {
    if (!this.#links) return;
    this.#linksStop();
    this.#links.occurrences = new Map();
    this.#links.activeId = null;
    this.#linksGestureReset();
  }

  #linksStop() {
    const state = this.#links;
    clearTimeout(state.timer);
    state.timer = 0;
    state.generation++;
    state.listDispose?.();
    state.listDispose = null;
  }

  #linksSchedule(delay) {
    const state = this.#links;
    clearTimeout(state.timer);
    state.timer = setTimeout(() => {
      state.timer = 0;
      void this.#linksCompute();
    }, delay);
  }

  #linksEnabled() {
    return this.getOption('links') !== false;
  }

  /** `getLinks`: ask the providers in reverse registry order in
   * parallel, then union their lists in that order, so a later /
   * higher-scored provider wins an intersecting link. */
  async #linksCollect(model, token) {
    const providers = linkProviders.ordered(model).reverse();
    const lists = new Array(providers.length).fill(null);
    await Promise.all(providers.map(async (provider, i) => {
      try {
        const result = await provider.provideLinks(model, token);
        if (result) lists[i] = [result, provider];
      } catch {
        // `onUnexpectedExternalError`: no links from it.
      }
    }));
    let links = [];
    const disposables = [];
    const rangeQuad = (range) => [range.startLineNumber, range.startColumn,
      range.endLineNumber, range.endColumn];
    for (const entry of lists) {
      if (!entry) continue;
      const [list, provider] = entry;
      const newLinks = (list.links ?? []).map((link) => ({ link, provider }));
      const merged = linksUnion(
        links.map(({ link }) => rangeQuad(link.range)),
        newLinks.map(({ link }) => rangeQuad(link.range)));
      links = merged.map(([source, index]) => (source === 0 ? links[index] : newLinks[index]));
      if (typeof list.dispose === 'function') disposables.push(list);
    }
    return {
      links,
      dispose: () => {
        for (const list of disposables) list.dispose();
        links.length = 0;
      },
    };
  }

  async #linksCompute() {
    const state = this.#links;
    if (!this.#model || !this.#linksEnabled()) return;
    const model = this.#model;
    if (model.getValueLength() > 50 * 1024 * 1024) return; // too large for syncing
    if (!linkProviders.has(model)) return;
    state.listDispose?.();
    state.listDispose = null;
    const generation = ++state.generation;
    const tokenSource = new CancellationTokenSource();
    const started = Date.now();
    let result;
    try {
      result = await this.#linksCollect(model, tokenSource.token);
    } catch {
      return;
    }
    if (generation !== state.generation || this.#disposed || this.#model !== model
      || model.isDisposed()) {
      result.dispose();
      return;
    }
    linksDebounce.update(model, Date.now() - started);
    state.listDispose = result.dispose;
    this.#linksUpdateDecorations(result.links);
  }

  #linkDecorationOptions(link, active) {
    const useMetaKey = this.#multiCursorModifier() === 'altKey';
    const url = link.url ? link.url.toString(true) : null;
    return {
      description: active ? 'detected-link-active' : 'detected-link',
      stickiness: TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
      collapseOnReplaceEdit: true,
      inlineClassName: active ? 'detected-link-active' : 'detected-link',
      hoverMessage: linkHoverMessage(url, link.tooltip ?? null, useMetaKey, IS_MAC),
    };
  }

  #linksUpdateDecorations(links) {
    const state = this.#links;
    const oldIds = [...state.occurrences.keys()];
    const decorations = links.map(({ link }) => ({
      range: link.range,
      options: this.#linkDecorationOptions(link, false),
    }));
    this.changeDecorations((accessor) => {
      const ids = accessor.deltaDecorations(oldIds, decorations);
      state.occurrences = new Map();
      state.activeId = null;
      ids.forEach((id, i) => {
        state.occurrences.set(id, { ...links[i], decorationId: id });
      });
    });
  }

  #linksCleanUpActive() {
    const state = this.#links;
    if (!state.activeId) return;
    const occurrence = state.occurrences.get(state.activeId);
    if (occurrence && this.#model) {
      this.changeDecorations((accessor) => {
        accessor.changeDecorationOptions(
          occurrence.decorationId, this.#linkDecorationOptions(occurrence.link, false));
      });
    }
    state.activeId = null;
  }

  #linkOccurrenceAt(position) {
    if (!this.#model || !position) return null;
    const decorations = this.#model.getDecorationsInRange(new Range(
      position.lineNumber, position.column, position.lineNumber, position.column), 0, true);
    for (const decoration of decorations) {
      const occurrence = this.#links.occurrences.get(decoration.id);
      if (occurrence) return occurrence;
    }
    return null;
  }

  /** The click-link gesture modifiers for the current options. */
  #linkGesture() {
    return linkGestureOptions(
      this.#multiCursorModifier(), IS_MAC);
  }

  #linkHasModifier(e, modifier) {
    return modifier === 'metaKey' ? !!e.meta
      : modifier === 'altKey' ? !!e.alt : !!e.ctrl;
  }

  /** Whether a mouse event enables link activation (`isEnabled`). */
  #linksIsEnabled(e, withKey) {
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos || pos.target === 'margin') return false;
    const { triggerModifier } = this.#linkGesture();
    const middle = e.button === 1
      && this.#options.mouseMiddleClickAction === 'openLink';
    return this.#linkHasModifier(e, triggerModifier) || !!withKey || middle;
  }

  #linksMouseMove(e) {
    const state = this.#links;
    state.lastMouseEvent = e;
    if (!this.#model || e.inHoverWidget) return;
    if (this.#linksIsEnabled(e, false)) {
      this.#linksCleanUpActive();
      const pos = this.#positionFromPoint(e.x, e.y);
      const occurrence = pos ? this.#linkOccurrenceAt(pos) : null;
      if (occurrence) {
        this.changeDecorations((accessor) => {
          accessor.changeDecorationOptions(
            occurrence.decorationId, this.#linkDecorationOptions(occurrence.link, true));
        });
        state.activeId = occurrence.decorationId;
      }
    } else {
      this.#linksCleanUpActive();
    }
  }

  #linksMouseDown(e) {
    const state = this.#links;
    const { triggerModifier } = this.#linkGesture();
    let hasTrigger = this.#linkHasModifier(e, triggerModifier);
    if (e.button === 1 && this.#options.mouseMiddleClickAction === 'ctrlLeftClick') {
      hasTrigger = true;
    }
    state.hasTriggerOnMouseDown = hasTrigger;
    const pos = this.#positionFromPoint(e.x, e.y);
    state.lineOnMouseDown = pos ? pos.lineNumber : 0;
  }

  #linksMouseUp(e) {
    const state = this.#links;
    const pos = this.#positionFromPoint(e.x, e.y);
    const lineCorrect = !!state.lineOnMouseDown && pos
      && state.lineOnMouseDown === pos.lineNumber;
    const middle = e.button === 1
      && this.#options.mouseMiddleClickAction === 'openLink';
    if (!lineCorrect || !(state.hasTriggerOnMouseDown || middle)) return false;
    if (!this.#linksIsEnabled(e, state.hasTriggerOnMouseDown)) return false;
    const occurrence = this.#linkOccurrenceAt(pos);
    if (!occurrence) return false;
    const { sideBySideModifier } = this.#linkGesture();
    void this.#openLinkOccurrence(
      occurrence, this.#linkHasModifier(e, sideBySideModifier), true);
    return true;
  }

  #linksGestureReset() {
    if (!this.#links) return;
    this.#links.lastMouseEvent = null;
    this.#links.hasTriggerOnMouseDown = false;
    this.#linksCleanUpActive();
  }

  /** Keydown/up for the gesture: pressing the trigger key while the
   * mouse rests on a link activates it; releasing cancels. */
  #linksKey(e, down) {
    const state = this.#links;
    if (!state) return;
    const { triggerModifier, sideBySideModifier } = this.#linkGesture();
    const keyFor = (modifier) => modifier === 'metaKey' ? 'Meta'
      : modifier === 'altKey' ? 'Alt' : 'Control';
    if (down) {
      if (!state.lastMouseEvent) return;
      if (e.key === keyFor(triggerModifier)
        || (e.key === keyFor(sideBySideModifier)
          && this.#linkHasModifier(e, triggerModifier))) {
        this.#linksMouseMove(state.lastMouseEvent);
      } else if (this.#linkHasModifier(e, triggerModifier)) {
        this.#linksCleanUpActive();
      }
    } else if (e.key === keyFor(triggerModifier)) {
      this.#linksCleanUpActive();
    }
  }

  /** `Link.resolve`: the url, resolving through the provider. */
  async #resolveLink(occurrence, token) {
    let { link } = occurrence;
    for (;;) {
      if (link.url) return link.url;
      if (typeof occurrence.provider.resolveLink !== 'function') {
        throw new Error('missing');
      }
      const value = await occurrence.provider.resolveLink(link, token);
      link = value || link;
      occurrence.link = link;
      if (!link.url) throw new Error('missing');
    }
  }

  async #openLinkOccurrence(occurrence, openToSide, fromUserGesture = false) {
    let uri;
    try {
      uri = await this.#resolveLink(
        occurrence, new CancellationTokenSource().token);
    } catch (err) {
      // Monaco warns through the notification service, which the
      // standalone editor does not render; the failure is recorded
      // on the contribution for tests and otherwise silent.
      const message = err instanceof Error ? err.message : String(err);
      this.#links.lastOpenError = message === 'invalid'
        ? `Failed to open this link because it is not well-formed: ${occurrence.link.url?.toString()}`
        : message === 'missing'
          ? 'Failed to open this link because its target is missing.'
          : message;
      return false;
    }
    // Relative file URIs: file://./relativeFile.txt
    if (typeof uri === 'string' && this.#model) {
      const modelUri = this.#model.uri;
      if (modelUri.scheme === 'file' && uri.startsWith('file:')) {
        const parsed = URI.parse(uri);
        const relative = linkRelativePath(modelUri.scheme, uri, parsed.fsPath);
        if (relative) {
          const dir = modelUri.with({
            path: modelUri.path.slice(0, modelUri.path.lastIndexOf('/') + 1) || '/',
          });
          uri = URI.joinPath(dir, relative.replace(/^\.\//, ''));
        }
      }
    }
    return this.#openUri(uri, { openToSide, fromUserGesture });
  }

  /** `OpenerService.open` with `allowContributedOpeners` and
   * `allowCommands`: contributed link openers first (last
   * registered first), then external / command / editor. */
  async #openUri(target, options = {}) {
    const targetUri = typeof target === 'string' ? URI.parse(target) : target;
    if (targetUri.scheme === 'internal') return false;
    for (let i = linkOpeners.length - 1; i >= 0; i--) {
      let handled = false;
      try {
        handled = await linkOpeners[i].open(targetUri);
      } catch {
        handled = false;
      }
      if (handled) return true;
    }
    const kind = linkOpenKind(targetUri.scheme);
    if (kind === 'external') {
      const href = typeof target === 'string' && URI.parse(target).toString() === targetUri.toString()
        ? target : encodeURI(targetUri.toString(true));
      if (targetUri.scheme === 'http' || targetUri.scheme === 'https') {
        window.open(href, '_blank', 'noopener');
      } else {
        window.location.href = href;
      }
      return true;
    }
    if (kind === 'command') {
      let args = [];
      try {
        args = JSON.parse(decodeURIComponent(targetUri.query));
      } catch {
        try { args = JSON.parse(targetUri.query); } catch { /* no args */ }
      }
      if (!Array.isArray(args)) args = [args];
      await this.#executeCommand(targetUri.path, args);
      return true;
    }
    // Editor opener: extract a `#L<line>,<column>` selection.
    let selection = undefined;
    let resource = targetUri;
    const match = /^L?(\d+)(?:,(\d+))?(-L?(\d+)(?:,(\d+))?)?/.exec(targetUri.fragment);
    if (match) {
      selection = {
        startLineNumber: parseInt(match[1], 10),
        startColumn: match[2] ? parseInt(match[2], 10) : 1,
        endLineNumber: match[4] ? parseInt(match[4], 10) : parseInt(match[1], 10),
        endColumn: match[4] ? (match[5] ? parseInt(match[5], 10) : 1)
          : (match[2] ? parseInt(match[2], 10) : 1),
      };
      resource = targetUri.with({ fragment: '' });
    }
    return !!this.#openCodeEditor(resource, selection, !!options.openToSide);
  }

  #runLinksCommand(id, payload) {
    switch (id) {
      case 'editor.action.openLink': {
        if (!this.#model) return true;
        for (const selection of this.getSelections() ?? []) {
          const occurrence = this.#linkOccurrenceAt(selection.getEndPosition());
          if (occurrence) void this.#openLinkOccurrence(occurrence, false);
        }
        return true;
      }
      case '_executeLinkProvider':
        return this.#executeLinkProvider(payload);
      default:
        return false;
    }
  }

  /** `_executeLinkProvider`: `[uri, resolveCount]`. */
  async #executeLinkProvider(payload) {
    const [uri, resolveCountArg] = Array.isArray(payload) ? payload : [payload];
    const resolveCount = typeof resolveCountArg === 'number' ? resolveCountArg : 0;
    const model = uri ? gotoModelForUri(uri) : null;
    if (!model) return [];
    const result = await this.#linksCollect(
      model, new CancellationTokenSource().token);
    const links = result.links.map(({ link, provider }) => ({
      link, provider,
      range: link.range,
      get url() { return this.link.url; },
      get tooltip() { return this.link.tooltip; },
      toJSON() { return { range: this.range, url: this.url, tooltip: this.tooltip }; },
    }));
    for (let i = 0; i < Math.min(resolveCount, links.length); i++) {
      await this.#resolveLink(links[i], new CancellationTokenSource().token);
    }
    const out = links.slice(0);
    result.dispose();
    return out;
  }


  // -- Color picker (`editor/contrib/colorPicker`) --------------------------
  //
  // Color conversions, CSS formats, the default provider's detection
  // and presentations, and the presentation guess are the core's
  // (`color_picker.rs`); the picker DOM is Rust (`color_widget.rs`).
  // This shell is `color.js` (provider collection with the default
  // provider's auto/always/never enablement), `colorDetector.js`
  // (tracking + decorator decorations), the hover participant and
  // click contribution, and the standalone picker controller/widget.

  #registerColor() {
    this.#color = {
      trackingIds: [],
      colorDatas: new Map(),
      decoratorCollection: null,
      ruleFactory: new DynamicCssRules(),
      generation: 0,
      contentTimer: 0,
      hasDecoratorSizeProperties: false,
      enabled: true,
      standalone: null, // {session, selections, position, foundInEditor, focused, suppressHide}
      sessionCounter: 0,
    };
    const actions = [
      ['editor.action.hideColorPicker', 'Hide the Color Picker',
        undefined, () => !!this.#color.standalone],
      ['editor.action.insertColorWithStandaloneColorPicker',
        'Insert Color with Standalone Color Picker',
        undefined, () => !!this.#color.standalone?.focused],
    ];
    for (const [id, label, precondition, isSupported] of actions) {
      this.#actions.set(id, {
        id, label, alias: label,
        keybindings: id === 'editor.action.hideColorPicker' ? [9]
          : id === 'editor.action.insertColorWithStandaloneColorPicker' ? [3] : [],
        precondition, isSupported,
        run: (_editor, args) => this.#runColorCommand(id, args),
      });
    }
    this.#contributions.set('editor.contrib.colorDetector', {
      getId: () => 'editor.contrib.colorDetector',
      getColorData: (position) => this.#colorDataAt(position),
      isColorDecoration: (decoration) => !!this.#color.decoratorCollection?.has(decoration),
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.colorContribution', {
      getId: () => 'editor.contrib.colorContribution',
      dispose: () => {},
    });
    this.#contributions.set('editor.contrib.standaloneColorPickerController', {
      getId: () => 'editor.contrib.standaloneColorPickerController',
      showOrFocus: () => this.#standaloneColorShowOrFocus(),
      hide: () => this.#standaloneColorHide(),
      insertColor: () => this.#standaloneColorInsert(),
      dispose: () => {},
    });
    this.#emitters.content.event(() => {
      // The hover picker hides on an external content change; the
      // standalone picker hides on any content change.
      const hoverSession = this.#colorHoverSession();
      if (hoverSession) {
        if (hoverSession.editorUpdatedByPicker) {
          hoverSession.editorUpdatedByPicker = false;
        } else {
          this.#hideContentHover();
          this.focus();
        }
      }
      if (this.#color.standalone && !this.#color.standalone.applyingEdit) {
        this.#standaloneColorHide();
      }
      // Detector recompute: the first change starts the timer,
      // later changes do not reset it (`colorDetector.js`).
      if (this.#model && this.#color.enabled && !this.#color.contentTimer) {
        this.#color.contentTimer = setTimeout(() => {
          this.#color.contentTimer = 0;
          void this.#colorCompute();
        }, colorDebounce.get(this.#model));
      }
    });
    this.#emitters.selection.event(() => {
      const standalone = this.#color.standalone;
      if (!standalone) return;
      if (standalone.suppressHide) {
        standalone.suppressHide = false;
      } else if (standalone.rendered) {
        this.#standaloneColorHide();
        return;
      }
      standalone.selections = this.getSelections() ?? [];
    });
    this.#root.addEventListener('keydown', (event) => {
      const standalone = this.#color.standalone;
      if (!standalone?.rendered
        || !event.target.closest?.('.standalone-colorpicker-body')) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        this.#standaloneColorHide();
      } else if (event.key === 'Enter' && standalone.focused) {
        event.preventDefault();
        this.#standaloneColorInsert();
      }
    });
    this.#root.addEventListener('focusin', (event) => {
      const standalone = this.#color.standalone;
      if (standalone && event.target.closest?.('.standalone-colorpicker-body')) {
        standalone.focused = true;
      }
    });
    this.#root.addEventListener('focusout', (event) => {
      const standalone = this.#color.standalone;
      if (standalone?.rendered
        && event.target.closest?.('.standalone-colorpicker-body')
        && !event.relatedTarget?.closest?.('.standalone-colorpicker-body')) {
        this.#standaloneColorHide();
      }
    });
    this.#colorUpdateColors();
  }

  colorsProvidersChanged() {
    if (this.#disposed || !this.#color) return;
    this.#colorUpdateColors();
  }

  // -- Semantic tokens: the viewport contribution ---------------------------

  #registerSemanticRange() {
    this.#semanticRange = {
      timer: 0,
      requests: new Set(),
      providerListeners: [],
    };
    this.#contributions.set('editor.contrib.viewportSemanticTokens', {
      getId: () => 'editor.contrib.viewportSemanticTokens',
      dispose: () => {},
    });
    this.#emitters.scroll.event(() => this.#semanticRangeSchedule());
    this.#emitters.content.event(() => {
      this.#semanticRangeCancelAll();
      this.#semanticRangeSchedule();
    });
    this.#semanticRangeBindProviders();
    this.#semanticRangeSchedule();
  }

  semanticTokensChanged(model) {
    if (this.#disposed || this.#model !== model) return;
    this.#spanCache.clear();
    this.#render();
  }

  semanticSettingOrThemeChanged() {
    if (this.#disposed || !this.#semanticRange) return;
    this.#semanticRangeCancelAll();
    this.#semanticRangeSchedule();
  }

  semanticRangeProvidersChanged() {
    if (this.#disposed || !this.#semanticRange) return;
    this.#semanticRangeBindProviders();
    this.#semanticRangeCancelAll();
    this.#semanticRangeSchedule();
  }

  #semanticRangeModelChanged() {
    if (!this.#semanticRange) return;
    this.#semanticRangeBindProviders();
    this.#semanticRangeCancelAll();
    this.#semanticRangeSchedule();
  }

  #semanticRangeDetach() {
    if (!this.#semanticRange) return;
    this.#semanticRangeCancelAll();
    clearTimeout(this.#semanticRange.timer);
  }

  #semanticRangeBindProviders() {
    const state = this.#semanticRange;
    for (const listener of state.providerListeners.splice(0)) listener.dispose();
    if (!this.#model) return;
    for (const provider of documentRangeSemanticTokensProviders.all(this.#model)) {
      const disposable = provider.onDidChange?.(() => {
        this.#semanticRangeCancelAll();
        this.#semanticRangeSchedule();
      });
      if (disposable) state.providerListeners.push(disposable);
    }
  }

  #semanticRangeCancelAll() {
    if (!this.#semanticRange) return;
    for (const tokenSource of this.#semanticRange.requests) tokenSource.cancel();
    this.#semanticRange.requests.clear();
  }

  #semanticRangeSchedule() {
    if (!this.#semanticRange || !this.#model) return;
    clearTimeout(this.#semanticRange.timer);
    this.#semanticRange.timer = setTimeout(() => this.#semanticRangeTokenize(),
      semanticRangeDebounce.get(this.#model));
  }

  #semanticRangeTokenize() {
    const model = this.#model;
    if (!model || this.#disposed) return;
    if (model.core.hasCompleteSemanticTokens()) return;
    if (!semanticColoringEnabled()
      || !documentRangeSemanticTokensProviders.has(model)) {
      if (model.core.hasSomeSemanticTokens()) {
        model.core.setSemanticTokens(null, '', false);
        semanticRenderModel(model);
      }
      return;
    }
    for (const range of this.getVisibleRangesPlusViewportAboveBelow()) {
      void this.#semanticRangeRequest(model, range);
    }
  }

  async #semanticRangeRequest(model, range) {
    const started = Date.now();
    const requestVersionId = model.getVersionId();
    const tokenSource = new CancellationTokenSource();
    this.#semanticRange.requests.add(tokenSource);
    try {
      const result = await getDocumentRangeSemanticTokens(
        model, range, tokenSource.token);
      if (!result || !result.tokens || model.isDisposed()
        || model.getVersionId() !== requestVersionId
        || tokenSource.token.isCancellationRequested) {
        return;
      }
      model.core.setPartialSemanticTokens(
        range.startLineNumber, range.startColumn,
        range.endLineNumber, range.endColumn,
        Array.from(result.tokens.data), semanticLegendJson(result.provider));
      semanticRenderModel(model);
    } finally {
      semanticRangeDebounce.update(model, Date.now() - started);
      this.#semanticRange.requests.delete(tokenSource);
    }
  }

  #colorModelChanged() {
    if (!this.#color) return;
    this.#color.enabled = this.#colorIsEnabled();
    this.#colorUpdateColors();
  }

  #colorDetach() {
    if (!this.#color) return;
    this.#colorStop();
    this.#colorRemoveAllDecorations();
    if (this.#color.standalone) this.#standaloneColorHide();
  }

  #colorIsEnabled() {
    return !!this.#model && this.getOption('colorDecorators') !== false;
  }

  #colorStop() {
    clearTimeout(this.#color.contentTimer);
    this.#color.contentTimer = 0;
    this.#color.generation++;
  }

  #colorUpdateColors() {
    const state = this.#color;
    this.#colorStop();
    if (!state.enabled) {
      this.#colorRemoveAllDecorations();
      return;
    }
    if (!this.#model || !colorProviders.has(this.#model)) return;
    void this.#colorCompute();
  }

  /** `_findColorData`: providers in reverse registry order, the
   * default provider held aside unless `always`, used as the
   * fallback unless `never` or a valid provider answered. */
  async #findColorData(model, collector, enablement) {
    let validFound = false;
    let defaultProvider = null;
    const colorData = [];
    const providers = colorProviders.ordered(model);
    for (let i = providers.length - 1; i >= 0; i--) {
      const provider = providers[i];
      if (enablement !== 'always' && provider.__isDefaultColorProvider) {
        defaultProvider = provider;
      } else {
        try {
          if (await collector(provider, colorData)) validFound = true;
        } catch {
          // `onUnexpectedExternalError`
        }
      }
    }
    if (validFound) return colorData;
    if (defaultProvider && enablement !== 'never') {
      await collector(defaultProvider, colorData);
      return colorData;
    }
    return [];
  }

  #getColors(model, enablement = 'auto') {
    return this.#findColorData(model, async (provider, colors) => {
      const documentColors = await provider.provideDocumentColors(
        model, new CancellationTokenSource().token);
      if (Array.isArray(documentColors)) {
        for (const colorInfo of documentColors) colors.push({ colorInfo, provider });
      }
      return Array.isArray(documentColors);
    }, enablement);
  }

  async #colorCompute() {
    const state = this.#color;
    const model = this.#model;
    if (!model) return;
    const generation = ++state.generation;
    const enablement = this.getOption('defaultColorDecorators') ?? 'auto';
    const started = Date.now();
    let colors;
    try {
      colors = await this.#getColors(model, enablement);
    } catch {
      return;
    }
    colorDebounce.update(model, Date.now() - started);
    if (generation !== state.generation || this.#disposed || this.#model !== model) return;
    this.#colorUpdateDecorations(colors);
    this.#colorUpdateDecorators(colors);
  }

  #colorUpdateDecorations(colorDatas) {
    const state = this.#color;
    const decorations = colorDatas.map((c) => ({
      range: { ...c.colorInfo.range },
      options: { description: 'empty' },
    }));
    this.changeDecorations((accessor) => {
      state.trackingIds = accessor.deltaDecorations(state.trackingIds, decorations);
      state.colorDatas = new Map();
      state.trackingIds.forEach((id, i) => state.colorDatas.set(id, colorDatas[i]));
    });
  }

  #colorUpdateDecorators(colorData) {
    const state = this.#color;
    if (!state.decoratorCollection) {
      state.decoratorCollection = this.createDecorationsCollection();
    }
    const decorations = [];
    const limit = this.getOption('colorDecoratorsLimit') ?? 500;
    for (let i = 0; i < colorData.length && decorations.length < limit; i++) {
      const { red, green, blue, alpha } = colorData[i].colorInfo.color;
      const color = `rgba(${Math.round(red * 255)}, ${Math.round(green * 255)}, `
        + `${Math.round(blue * 255)}, ${alpha})`;
      const ref = state.ruleFactory.createClassNameRef({ backgroundColor: color });
      decorations.push({
        range: { ...colorData[i].colorInfo.range },
        options: {
          description: 'colorDetector',
          before: {
            content: '\u00a0',
            inlineClassName: `${ref.className} colorpicker-color-decoration`,
            inlineClassNameAffectsLetterSpacing: true,
            attachedData: COLOR_DECORATION_MARKER,
            widthInEm: 0.8 + 2 * 0.2,
          },
        },
      });
    }
    if (decorations.length > 0 && !state.hasDecoratorSizeProperties) {
      state.hasDecoratorSizeProperties = true;
      const container = this.#root.parentElement ?? this.#root;
      container.style.setProperty('--vscode-colorPicker-colorDecoratorWidth', '0.8em');
      container.style.setProperty('--vscode-colorPicker-colorDecoratorMargin', '0.2em');
    }
    state.decoratorCollection.set(decorations);
  }

  #colorRemoveAllDecorations() {
    const state = this.#color;
    if (state.trackingIds.length) this.removeDecorations(state.trackingIds);
    state.trackingIds = [];
    state.colorDatas = new Map();
    state.decoratorCollection?.clear();
  }

  #colorDataAt(position) {
    if (!this.#model || !position) return null;
    const decorations = this.#model.getDecorationsInRange(new Range(
      position.lineNumber, position.column, position.lineNumber, position.column))
      .filter((d) => this.#color.colorDatas.has(d.id));
    if (!decorations.length) return null;
    return this.#color.colorDatas.get(decorations[0].id);
  }

  // -- Picker model (`colorPickerModel.js` + participant utils) ------

  /** `createColorHover`: original text, color, presentations, guess. */
  async #createColorSession(colorInfo, provider, standalone = false) {
    const model = this.#model;
    const originalText = model.getValueInRange(colorInfo.range);
    const { red, green, blue, alpha } = colorInfo.color;
    const color = colorFromRgba([
      Math.round(red * 255), Math.round(green * 255), Math.round(blue * 255), alpha,
    ]);
    const presentations = await provider.provideColorPresentations(
      model, colorInfo, new CancellationTokenSource().token) ?? [];
    const session = {
      id: `color-${++this.#color.sessionCounter}`,
      standalone,
      range: Range.lift(colorInfo.range),
      provider,
      originalColor: color,
      color,
      presentations,
      presentationIndex: 0,
      editorUpdatedByPicker: false,
      flushedColor: color,
    };
    const guessed = Number(guessColorPresentation(
      presentations.map((p) => p.label), originalText));
    if (guessed !== -1) session.presentationIndex = guessed;
    return session;
  }

  #colorSessionSync(session) {
    const presentation = session.presentations[session.presentationIndex];
    const background = currentThemeInfo().colors
      .find(([id]) => id === 'editorHoverWidget.background')?.[1];
    let backgroundLighter = false;
    if (background && /^#[0-9a-fA-F]{6}/.test(background)) {
      backgroundLighter = colorFromRgba([
        parseInt(background.slice(1, 3), 16),
        parseInt(background.slice(3, 5), 16),
        parseInt(background.slice(5, 7), 16), 1,
      ]).isLighter;
    }
    return {
      session: session.id,
      standalone: session.standalone,
      label: presentation ? presentation.label : '',
      pickedCss: session.color.css,
      originalCss: session.originalColor.css,
      light: session.color.rgba[3] < 0.5 ? backgroundLighter : session.color.isLighter,
      hsva: session.color.hsva,
      rgba: session.color.rgba,
      insertLabel: session.insertLabel ?? '',
    };
  }

  #colorEquals(a, b) {
    return JSON.stringify([a.rgba, a.hsla, a.hsva])
      === JSON.stringify([b.rgba, b.hsla, b.hsva]);
  }

  /** Setting the model color: update presentations (and, for the
   * standalone picker, nothing else until insert). */
  #colorSetColor(session, color) {
    if (this.#colorEquals(session.color, color)) return;
    session.color = color;
    void this.#colorUpdatePresentations(session);
    this.#colorSyncSession(session);
  }

  async #colorUpdatePresentations(session) {
    const model = this.#model;
    if (!model) return;
    const [r, g, b, a] = session.color.rgba;
    const presentations = await session.provider.provideColorPresentations(model, {
      range: session.range,
      color: { red: r / 255, green: g / 255, blue: b / 255, alpha: a },
    }, new CancellationTokenSource().token) ?? [];
    session.presentations = presentations;
    if (session.presentationIndex > presentations.length - 1) {
      session.presentationIndex = 0;
    }
    this.#colorSyncSession(session);
  }

  #colorSyncSession(session) {
    // In place: rebuilding the hover DOM would break a drag.
    this.#rustView?.updateColorPicker(
      JSON.stringify(this.#colorSessionSync(session)));
  }

  #colorHoverSession() {
    const parts = this.#hover?.currentResult?.parts ?? [];
    return parts.find((part) => part.kind === 'color')?.session ?? null;
  }

  /** `flushColor` in the hover: presentations, then the edit. In
   * the standalone picker it only records the color. */
  async #colorFlush(session) {
    session.flushedColor = session.color;
    if (session.standalone) return;
    await this.#colorUpdatePresentations(session);
    session.editorUpdatedByPicker = true;
    session.range = this.#colorUpdateEditorModel(session, session.range);
    this.#colorSyncSession(session);
  }

  /** `updateEditorModel`: presentation edit plus additional edits,
   * tracked range, undo stop. */
  #colorUpdateEditorModel(session, range, insertionRanges) {
    const presentation = session.presentations[session.presentationIndex];
    if (!presentation) return range;
    const textEdits = [];
    const edit = presentation.textEdit
      ?? { range, text: presentation.label, forceMoveMarkers: false };
    if (presentation.additionalTextEdits) {
      textEdits.push(...presentation.additionalTextEdits);
    }
    const replaceRange = Range.lift(edit.range);
    const tracked = this.deltaDecorations([], [{
      range: replaceRange,
      options: {
        description: 'colorpicker-tracked-range',
        stickiness: TrackedRangeStickiness.GrowsOnlyWhenTypingAfter,
      },
    }])[0];
    if (insertionRanges) {
      textEdits.push(...insertionRanges.map((insertionRange) => ({
        range: insertionRange, text: edit.text, forceMoveMarkers: false,
      })));
    } else {
      textEdits.push(edit);
    }
    this.executeEdits('colorpicker', textEdits);
    this.pushUndoStop();
    const trackedRange = this.#model?.getDecorationRange(tracked) ?? replaceRange;
    this.deltaDecorations([tracked], []);
    return trackedRange;
  }

  /** Widget events from the Rust picker DOM. */
  #colorPickerEvent(event) {
    const session = this.#color.standalone?.session.id === event.session
      ? this.#color.standalone.session
      : this.#colorHoverSession();
    if (!session || session.id !== event.session) return true;
    const hsva = session.color.hsva;
    switch (event.action) {
      case 'presentation':
        session.presentationIndex = session.presentations.length
          ? (session.presentationIndex + 1) % session.presentations.length : 0;
        void this.#colorFlush(session);
        this.#colorSyncSession(session);
        break;
      case 'original':
        this.#colorSetColor(session, session.originalColor);
        void this.#colorFlush(session);
        break;
      case 'saturation':
        this.#colorSetColor(session, colorFromHsva([hsva[0], event.s, event.v, hsva[3]]));
        break;
      case 'opacity':
        this.#colorSetColor(session, colorFromHsva([hsva[0], hsva[1], hsva[2], event.value]));
        break;
      case 'hue': {
        const h = (1 - event.value) * 360;
        this.#colorSetColor(session, colorFromHsva([
          h === 360 ? 0 : h, hsva[1], hsva[2], hsva[3],
        ]));
        break;
      }
      case 'flush':
        void this.#colorFlush(session);
        break;
      case 'close':
        this.#standaloneColorHide();
        break;
      case 'insert':
        this.#standaloneColorInsert();
        break;
      default:
        break;
    }
    return true;
  }

  /** Click on a decorator (`hoverColorPickerContribution.js`). */
  #colorMouseDown(event) {
    if (!event.colorDecorator) return;
    const activatedOn = this.getOption('colorDecoratorsActivatedOn');
    if (activatedOn !== 'click' && activatedOn !== 'clickAndHover') return;
    if (this.#colorHoverSession()) return;
    const range = this.#model?.getDecorationRange(event.colorDecorator);
    if (!range) return;
    const anchor = new Range(
      range.startLineNumber, range.startColumn + 1,
      range.endLineNumber, range.endColumn + 1);
    this.#showContentHover(anchor, 1, 1, false);
  }

  /** The hover participant (ordinal 2): a color decoration on the
   * anchor line whose range contains the anchor. */
  async #colorHoverAsync(operation) {
    const anchor = operation.options.anchor;
    if (!this.#model || anchor.type !== 'range' || anchor.inlayPart) return;
    const activatedOn = this.getOption('colorDecoratorsActivatedOn');
    const source = operation.options.source;
    const valid = source === 0
      ? activatedOn === 'hover' || activatedOn === 'clickAndHover'
      : source === 1
        ? activatedOn === 'click' || activatedOn === 'clickAndHover'
        : true;
    if (!valid) return;
    const lineNumber = anchor.range.startLineNumber;
    const lineDecorations = this.getLineDecorations(lineNumber) ?? [];
    for (const decoration of lineDecorations) {
      if (!this.#color.decoratorCollection?.has(decoration)) continue;
      const colorData = this.#colorDataAt(decoration.range.getStartPosition());
      if (!colorData) continue;
      const range = Range.lift(colorData.colorInfo.range);
      const contained = range.startLineNumber === lineNumber
        && range.startColumn <= anchor.range.startColumn
        && range.endColumn >= anchor.range.endColumn;
      // The click anchor is shifted one column past the range end.
      const clickContained = source === 1
        && range.startColumn + 1 === anchor.range.startColumn;
      if (!contained && !clickContained) continue;
      const session = await this.#createColorSession(
        colorData.colorInfo, colorData.provider);
      if (this.#hover.operation !== operation) return;
      operation.asyncParts.push({
        kind: 'color', owner: 'color', ordinal: -1,
        range, forceShowAtRange: true, isBeforeContent: false,
        source: null, session,
      });
      this.#hoverFireResult(operation);
      return;
    }
  }

  // -- Standalone picker ----------------------------------------------

  #standaloneColorShowOrFocus() {
    if (!this.#model) return;
    const state = this.#color;
    if (!state.standalone) {
      const selection = this.getSelection();
      const range = selection ? {
        startLineNumber: selection.startLineNumber,
        startColumn: selection.startColumn,
        endLineNumber: selection.endLineNumber,
        endColumn: selection.endColumn,
      } : { startLineNumber: 0, startColumn: 0, endLineNumber: 0, endColumn: 0 };
      state.standalone = {
        session: null,
        selections: this.getSelections() ?? [],
        position: this.getPosition(),
        range,
        foundInEditor: false,
        focused: false,
        rendered: false,
        suppressHide: false,
        applyingEdit: false,
      };
      void this.#standaloneColorStart(range);
    } else if (!state.standalone.focused) {
      state.standalone.focused = true;
      this.#standaloneColorSync(true);
    }
  }

  async #standaloneColorStart(range) {
    const state = this.#color;
    const standalone = state.standalone;
    if (!standalone || !this.#model) return;
    const colors = await this.#getColors(this.#model, 'auto');
    if (state.standalone !== standalone) return;
    let found = null;
    for (const colorData of colors) {
      if (Range.containsRange(colorData.colorInfo.range, range)) found = colorData;
    }
    const colorInfo = found ? found.colorInfo : {
      range, color: { red: 0, green: 0, blue: 0, alpha: 1 },
    };
    const provider = found ? found.provider : defaultColorProvider;
    const session = await this.#createColorSession(colorInfo, provider, true);
    if (state.standalone !== standalone) return;
    standalone.session = session;
    standalone.foundInEditor = !!found;
    session.insertLabel = found ? 'Replace' : 'Insert';
    standalone.rendered = true;
    // Rendered parts update presentations once on creation.
    void this.#colorUpdatePresentations(session);
    this.#standaloneColorSync();
    if (found) {
      standalone.suppressHide = true;
      this.setSelection(session.range);
    }
  }

  #standaloneColorSync(focus = false) {
    const standalone = this.#color.standalone;
    if (!standalone?.session || !this.#rustView) return;
    const rootRect = this.#root.getBoundingClientRect();
    const box = this.#caretBox(
      standalone.position.lineNumber, standalone.position.column);
    this.#rustView.updateStandaloneColorPicker(JSON.stringify({
      visible: true,
      color: this.#colorSessionSync(standalone.session),
      anchorLeft: box ? box.left - rootRect.left : 0,
      anchorTop: box ? box.top - rootRect.top : 0,
      lineHeight: this.#lineHeight(),
      editorWidth: rootRect.width,
      editorHeight: rootRect.height,
      above: this.#hoverOptions().above,
      focus,
    }));
  }

  #standaloneColorHide() {
    const state = this.#color;
    if (!state.standalone) return;
    state.standalone = null;
    this.#rustView?.updateStandaloneColorPicker(JSON.stringify({ visible: false }));
    if (!this.#disposed) this.focus();
  }

  #standaloneColorInsert() {
    const standalone = this.#color.standalone;
    if (!standalone?.session) {
      this.#standaloneColorHide();
      return;
    }
    const session = standalone.session;
    standalone.applyingEdit = true;
    void (async () => {
      session.color = session.flushedColor;
      await this.#colorUpdatePresentations(session);
      this.#colorUpdateEditorModel(session, session.range, standalone.selections);
      this.#standaloneColorHide();
    })();
  }

  #runColorCommand(id, payload) {
    switch (id) {
      case 'editor.action.showOrFocusStandaloneColorPicker':
        this.#standaloneColorShowOrFocus();
        return true;
      case 'editor.action.hideColorPicker':
        this.#standaloneColorHide();
        return true;
      case 'editor.action.insertColorWithStandaloneColorPicker':
        this.#standaloneColorInsert();
        return true;
      case '_executeDocumentColorProvider':
        return this.#executeDocumentColorProvider(payload);
      case '_executeColorPresentationProvider':
        return this.#executeColorPresentationProvider(payload);
      default:
        return false;
    }
  }

  async #executeDocumentColorProvider(payload) {
    const [resource] = Array.isArray(payload) ? payload : [payload];
    const model = resource ? gotoModelForUri(resource) : null;
    if (!model) throw new Error('Illegal argument');
    const enablement = this.getOption('defaultColorDecorators') ?? 'auto';
    return this.#findColorData(model, async (provider, colors) => {
      const documentColors = await provider.provideDocumentColors(
        model, new CancellationTokenSource().token);
      if (Array.isArray(documentColors)) {
        for (const colorInfo of documentColors) {
          colors.push({
            range: colorInfo.range,
            color: [colorInfo.color.red, colorInfo.color.green,
              colorInfo.color.blue, colorInfo.color.alpha],
          });
        }
      }
      return Array.isArray(documentColors);
    }, enablement);
  }

  async #executeColorPresentationProvider(payload) {
    const [color, context] = Array.isArray(payload) ? payload : [];
    if (!context) return undefined;
    const { uri, range } = context;
    if (!uri || !Array.isArray(color) || color.length !== 4 || !range) {
      throw new Error('Illegal argument');
    }
    const model = gotoModelForUri(uri);
    if (!model) throw new Error('Illegal argument');
    const [red, green, blue, alpha] = color;
    const colorInfo = { range, color: { red, green, blue, alpha } };
    const enablement = this.getOption('defaultColorDecorators') ?? 'auto';
    return this.#findColorData(model, async (provider, colors) => {
      const presentations = await provider.provideColorPresentations(
        model, colorInfo, new CancellationTokenSource().token);
      if (Array.isArray(presentations)) colors.push(...presentations);
      return Array.isArray(presentations);
    }, enablement);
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
    if (event.type === 'colorPicker') return this.#colorPickerEvent(event);
    switch (event.type) {
      case 'focus':
        if (this.#hover) this.#hover.hoverFocused = false;
        this.#core.textFocused();
        this.#emitters.focus?.fire?.();
        return undefined;
      case 'blur':
        this.#dndBlur();
        this.#core.textBlurred();
        this.#emitters.blur?.fire?.();
        if (this.#composedLength !== null) this.#endComposition();
        return undefined;
      case 'keydown':
        this.#mouseOpKeyDown(event);
        this.#middleCancel();
        if ((this.#rustView?.focusedStickyLine() ?? -1) >= 0) {
          if (event.key === 'ArrowDown') {
            return this.#stickyCommand('editor.action.selectNextStickyScrollLine');
          }
          if (event.key === 'ArrowUp') {
            return this.#stickyCommand('editor.action.selectPreviousStickyScrollLine');
          }
          if (event.key === 'Enter') {
            return this.#stickyCommand('editor.action.goToFocusedStickyScrollLine');
          }
          if (event.key === 'Escape') {
            return this.#stickyCommand('editor.action.selectEditor');
          }
        }
        if (this.#color?.standalone?.rendered && event.key === 'Escape') {
          this.#standaloneColorHide();
          return true;
        }
        if (this.#color?.standalone?.focused && event.key === 'Enter') {
          this.#standaloneColorInsert();
          return true;
        }
        this.#core.contributionsReady();
        this.#model?.flushEvents();
        this.#linksKey(event, true);
        this.#hoverEditorKeyDown(event);
        return this.#onKeyDown(event);
      case 'keyup':
        this.#dndKey(event, false);
        if (event.key === 'Shift' && this.#sticky.showEndForLine !== -1) {
          this.#sticky.showEndForLine = -1;
          this.#render();
        }
        this.#linksKey(event, false);
        // Releasing the definition-link trigger key cancels the link.
        if ((event.key === 'Control' && !IS_MAC)
          || (event.key === 'Meta' && IS_MAC)) {
          if (!this.#goto.link.keyboard) this.#clearDefinitionLink();
        }
        if (['Control', 'Meta', 'Alt'].includes(event.key)
          && this.#inlayHints?.activePart) {
          const line = this.#inlayHints.activePart.item.anchor.range.startLineNumber;
          this.#inlayHints.activePart = null;
          this.#inlayHintsRefreshLine(line);
        }
        return undefined;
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
        if (this.#middleMouseDown(event)) return true;
        if (event.inStickyWidget || event.inFloatingMenu
          || event.inInlineProgress) {
          return true;
        }
        if (event.viewZoneId
          && this.#viewZones.get(event.viewZoneId)?.zone.suppressMouseDown) {
          return true;
        }
        if (event.inStandaloneColorPicker) return undefined;
        this.#formatContributionsReady();
        if (event.inFindWidget || event.inSuggestWidget) return undefined;
        if (event.inCodeActionWidget) return undefined;
        if (event.inRenameWidget) return undefined;
        if (event.inParameterHintsWidget || event.inCodeLensWidget) return undefined;
        this.#inlayHintsMouseDown(event);
        this.#linksMouseDown(event);
        if (event.inGotoWidget || this.#gotoWidgetContains(event.x, event.y)) {
          return undefined;
        }
        if (this.#definitionLinkMouseDown(event)) return true;
        if (this.#codeActionGutterMouseDown(event)) return true;
        this.#hoverMouseDown(event);
        this.#colorMouseDown(event);
        if (event.inHoverWidget) return undefined;
        this.#core.contributionsReady();
        this.#model?.flushEvents();
        // Monaco's mouse handler starts the mouse-down operation
        // (placing the cursor / starting drag-and-drop) before it
        // emits `onMouseDown`.
        const handled = this.#onMouseDown(event);
        this.#dnd.mouseDown = true;
        this.#emitters.mouseDown?.fire?.(this.#mouseEvent(event));
        return handled;
      case 'click':
        if (event.inInlineProgress) {
          for (const manager of this.#contrib2.inlineProgress.values()) {
            manager.current?.delegate?.cancel();
          }
          return true;
        }
        if (event.inStickyWidget) {
          this.#stickyClick(event);
          return true;
        }
        return undefined;
      case 'mousemove': {
        const middle = this.#contrib2?.middleSession;
        if (middle) middle.current = { x: event.x, y: event.y };
        const hoverIndex = event.inStickyWidget ? event.stickyLineIndex : -1;
        const showEnd = event.inStickyWidget && event.shift
          ? event.stickyLineIndex : -1;
        if (hoverIndex !== this.#sticky.hoverIndex
          || showEnd !== this.#sticky.showEndForLine) {
          this.#sticky.hoverIndex = hoverIndex;
          this.#sticky.showEndForLine = showEnd;
          this.#render();
        }
        if (event.inLightBulb && (event.buttons & 1) === 1
          && this.#codeActions?.bulb?.placement === 'content') {
          this.#hideLightbulb();
        }
        this.#inlayHintsMouseMove(event);
        this.#linksMouseMove(event);
        if (event.colorDecorator && this.#color.standalone) {
          this.#standaloneColorHide();
        }
        this.#hoverMouseMove(event);
        this.#definitionLinkMouseMove(event);
        // Monaco emits `onMouseMove` only for moves over the editor
        // and never while a mouse-down operation (drag selection or
        // drag-and-drop) is active; those moves go to the operation.
        if (!this.#mouseOp && !this.#dragAnchor && this.#insideEditor(event.x, event.y)) {
          this.#emitters.mouseMove?.fire?.(this.#mouseEvent(event));
        }
        return this.#onMouseMove(event);
      }
      case 'mouseup': {
        if (this.#contrib2?.middleSession?.didScroll) this.#middleCancel();
        const linkOpened = this.#linksMouseUp(event);
        if (!linkOpened && this.#inlayHintsMouseUp(event)) return true;
        this.#hoverMouseUp();
        this.#foldingMouseUp(event);
        if (!linkOpened && this.#definitionLinkMouseUp(event)) return true;
        this.#onMouseUp(event);
        return linkOpened ? true : undefined;
      }
      case 'contextmenu': {
        this.#hideContentHover();
        this.#hideGlyphHover();
        this.#emitters.contextMenu?.fire?.(this.#mouseEvent(event));
        // ContextMenuController: focus the editor and put the
        // cursor at the click when it is outside every selection.
        this.focus();
        const pos = this.#positionFromPoint(event.x, event.y);
        if (pos && !(this.getSelections() ?? [])
          .some((selection) => selection.containsPosition(pos))) {
          this.setPosition(pos);
        }
        if (this.#options.contextmenu !== false) {
          void this.#inlayHintsContextMenu(event).then((shown) => {
            if (!shown && !this.#disposed) this.#showContextMenu(event);
          });
        }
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
      case 'scroll': {
        const hover = this.#hover;
        const scrollTopChanged = !hover || hover.lastScrollTop !== event.scrollTop;
        const scrollLeftChanged = !hover || hover.lastScrollLeft !== event.scrollLeft;
        if (hover && (hover.lastScrollTop !== event.scrollTop
          || hover.lastScrollLeft !== event.scrollLeft)) {
          if (hover.currentResult) this.#hideContentHover();
          if (this.#glyphHover.visible) this.#hideGlyphHover();
        }
        if (hover) {
          hover.lastScrollTop = event.scrollTop;
          hover.lastScrollLeft = event.scrollLeft;
        }
        this.#codeActionRelayout();
        if (this.#rename.visible) this.#renameSyncWidget();
        if (this.#goto.peek || this.#goto.message) this.#gotoSyncWidget();
        this.#scrolled();
        if (!this.#scrollPending) {
          this.#scrollPending = true;
          requestAnimationFrame(() => {
            this.#scrollPending = false;
            this.#syncWindow();
            this.#updateViewportStart();
          });
        }
        const scrollWidth = this.getScrollWidth();
        const scrollHeight = this.getScrollHeight();
        this.#emitters.scroll?.fire?.({
          kind: 3,
          _oldScrollTop: this.#lastScrollTop ?? 0,
          _oldScrollLeft: this.#lastScrollLeft ?? 0,
          _oldScrollWidth: this.#lastScrollWidth,
          _oldScrollHeight: this.#lastScrollHeight,
          scrollTop: event.scrollTop, scrollLeft: event.scrollLeft,
          scrollWidth, scrollHeight,
          scrollTopChanged, scrollLeftChanged,
          scrollWidthChanged: scrollWidth !== this.#lastScrollWidth,
          scrollHeightChanged: scrollHeight !== this.#lastScrollHeight,
        });
        this.#lastScrollWidth = scrollWidth;
        this.#lastScrollHeight = scrollHeight;
        this.#lastScrollTop = event.scrollTop;
        this.#lastScrollLeft = event.scrollLeft;
        return undefined;
      }
      case 'resize':
        this.#hideCodeActionMenu(false);
        this.#syncWindow(true);
        this.#emitters.layout.fire(this.getLayoutInfo());
        this.#codeActionRelayout();
        this.#codeLensResolveSoon();
        if (this.#parameterHints?.visible) this.#parameterHintsSyncWidget();
        if (this.#codeLens?.lenses.length) this.#codeLensSyncWidget();
        if (this.#inline?.ghost) this.#inlineUpdateGhost();
        return undefined;
      case 'dragover':
        return true;
      case 'drop':
        return this.#onDrop(event);
      default:
        if (event.type.startsWith('find')) return this.#onFindEvent(event);
        if (event.type.startsWith('suggest')) return this.#onSuggestEvent(event);
        if (event.type.startsWith('hover')) return this.#onHoverEvent(event);
        if (event.type.startsWith('codeAction')) return this.#onCodeActionEvent(event);
        if (event.type.startsWith('rename')) return this.#onRenameEvent(event);
        if (event.type.startsWith('goto') || event.type.startsWith('quickInput')
          || event.type.startsWith('marker')) return this.#onGotoEvent(event);
        if (event.type === 'parameterHintsPrev') {
          this.#parameterHintsNavigate(false); return true;
        }
        if (event.type === 'parameterHintsNext') {
          this.#parameterHintsNavigate(true); return true;
        }
        if (event.type === 'codeLensClick') {
          this.#codeLensClick(event.line, event.lens); return true;
        }
        if (event.type.startsWith('inline')) return this.#onInlineEvent(event);
        return undefined;
    }
  }

  #mouseEvent(event) {
    const browserEvent = this.#lastMouseEvent
      && Math.abs(this.#lastMouseEvent.clientX - event.x) < 2
      && Math.abs(this.#lastMouseEvent.clientY - event.y) < 2
      ? this.#lastMouseEvent
      : new MouseEvent(event.type, {
        clientX: event.x, clientY: event.y, button: event.button ?? 0,
        buttons: event.buttons ?? 0, detail: event.detail ?? 0,
        ctrlKey: !!event.ctrl, shiftKey: !!event.shift,
        altKey: !!event.alt, metaKey: !!event.meta, bubbles: true,
      });
    const target = this.getTargetAtClientPoint(event.x, event.y)
      ?? { type: 0, element: null, position: null, mouseColumn: 0, range: null };
    return { event: new EditorMouseEvent(browserEvent, this.#root), target };
  }

  #showContextMenu(event) {
    document.querySelector('.rustaco-context-menu')?.remove();
    const menu = document.createElement('div');
    menu.className = 'rustaco-context-menu monaco-menu-container';
    menu.style.cssText = `position:fixed;left:${event.x}px;top:${event.y}px;z-index:1000;background:var(--vscode-menu-background,#252526);color:var(--vscode-menu-foreground,#ccc);border:1px solid var(--vscode-menu-border,#454545);padding:4px 0;min-width:180px;font-size:13px;`;
    // The navigation group (`goToCommands.js`): each entry only
    // with its provider, the peek entries in their submenu.
    const gotoItems = [];
    if (this.#gotoSupported('definition')) {
      gotoItems.push(['Go to Definition', 'editor.action.revealDefinition',
        IS_MAC ? '⌘F12' : 'Ctrl+F12']);
    }
    if (this.#gotoSupported('declaration')) {
      gotoItems.push(['Go to Declaration', 'editor.action.revealDeclaration']);
    }
    if (this.#gotoSupported('typeDefinition')) {
      gotoItems.push(['Go to Type Definition', 'editor.action.goToTypeDefinition']);
    }
    if (this.#gotoSupported('implementation')) {
      gotoItems.push(['Go to Implementations', 'editor.action.goToImplementation',
        IS_MAC ? '⌘F12' : 'Ctrl+F12']);
    }
    if (this.#gotoSupported('references')) {
      gotoItems.push(['Go to References', 'editor.action.goToReferences', 'Shift+F12']);
    }
    if (this.#model && documentSymbolProviders.has(this.#model)) {
      gotoItems.push(['Go to Symbol...', 'editor.action.quickOutline',
        IS_MAC ? '⌘⇧O' : 'Ctrl+Shift+O']);
    }
    const peekItems = [];
    if (this.#gotoSupported('definition')) {
      peekItems.push(['Peek Definition', 'editor.action.peekDefinition']);
    }
    if (this.#gotoSupported('declaration')) {
      peekItems.push(['Peek Declaration', 'editor.action.peekDeclaration']);
    }
    if (this.#gotoSupported('typeDefinition')) {
      peekItems.push(['Peek Type Definition', 'editor.action.peekTypeDefinition']);
    }
    if (this.#gotoSupported('implementation')) {
      peekItems.push(['Peek Implementations', 'editor.action.peekImplementation']);
    }
    if (this.#gotoSupported('references')) {
      peekItems.push(['Peek References', 'editor.action.referenceSearch.trigger']);
    }
    const items = [
      ...gotoItems,
      ...(peekItems.length ? [['Peek', null, null, peekItems]] : []),
      ...(!this.#options.readOnly && this.#model && renameProviders.has(this.#model)
        ? [['Rename Symbol', 'editor.action.rename']] : []),
      ...(!this.#options.readOnly
        ? [['Change All Occurrences', 'editor.action.changeAll']] : []),
      ...(this.#formatSupported('editor.action.formatDocument')
        ? [['Format Document', 'editor.action.formatDocument']] : []),
      ...(this.#formatSupported('editor.action.formatSelection')
        && this.getSelections()?.some((selection) => !selection.isEmpty())
        ? [['Format Selection', 'editor.action.formatSelection']] : []),
      ...(!this.#options.readOnly && this.#model
        && this.#codeActionProvidersFor(this.#model).length > 0
        ? [['Refactor...', 'editor.action.refactor'],
           ['Source Action...', 'editor.action.sourceAction']] : []),
      ['Cut', 'cut'], ['Copy', 'copy'], ['Paste', 'paste'],
      ['Command Palette', 'editor.action.quickCommand'],
    ];
    const renderItem = (parent, [label, id, keybinding, submenu]) => {
      const item = document.createElement('div');
      item.className = 'monaco-menu-item';
      item.style.cssText = 'padding:4px 24px;cursor:pointer;display:flex;justify-content:space-between;gap:24px;position:relative;';
      const text = document.createElement('span');
      text.textContent = label;
      item.append(text);
      if (keybinding) {
        const keys = document.createElement('span');
        keys.className = 'monaco-keybinding';
        keys.textContent = keybinding;
        item.append(keys);
      }
      if (submenu) {
        const arrow = document.createElement('span');
        arrow.textContent = '›';
        item.append(arrow);
        const sub = document.createElement('div');
        sub.className = 'rustaco-context-submenu monaco-menu-container';
        sub.style.cssText = 'position:absolute;left:100%;top:0;z-index:1001;background:var(--vscode-menu-background,#252526);color:var(--vscode-menu-foreground,#ccc);border:1px solid var(--vscode-menu-border,#454545);padding:4px 0;min-width:180px;display:none;';
        for (const subItem of submenu) renderItem(sub, subItem);
        item.append(sub);
        item.addEventListener('mouseenter', () => { sub.style.display = 'block'; });
        item.addEventListener('mouseleave', () => { sub.style.display = 'none'; });
      }
      item.addEventListener('mouseenter', () => { item.style.background = 'var(--vscode-menu-selectionBackground,#04395e)'; });
      item.addEventListener('mouseleave', () => { item.style.background = ''; });
      item.addEventListener('mousedown', (e) => {
        if (submenu) return;
        e.preventDefault();
        menu.remove();
        this.focus();
        if (id === 'cut' || id === 'copy' || id === 'paste') document.execCommand(id);
        else this.trigger('contextmenu', id);
      });
      parent.append(item);
    };
    for (const item of items) renderItem(menu, item);
    menu.tabIndex = -1;
    menu.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        menu.remove();
        this.focus();
      }
    });
    document.body.append(menu);
    menu.focus();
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
    // Monaco's `extraEditorClassName` on the editor root (the diff
    // editor's original/modified markers).
    if (this.#root) {
      for (const cls of [...this.#root.classList]) {
        if (cls.endsWith('-in-monaco-diff-editor')) this.#root.classList.remove(cls);
      }
      if (o.extraEditorClassName) this.#root.classList.add(o.extraEditorClassName);
    }
    this.#core.setFindOptions(o.find ?? {});
    this.#applyFoldingOptions();
    for (const name of CORE_OPTIONS) {
      if (o[name] !== undefined) this.#core[`set${name[0].toUpperCase()}${name.slice(1)}`](o[name]);
    }
  }

  #applyTabSize() {
    this.#tabSize = this.#core.getModelOptions().tabSize;
  }

  #bindEvents() {
    // The Rust view owns input handling; the shell only observes the
    // DOM events it needs for the public event payloads
    // (`IKeyboardEvent`/`IMouseEvent` carry the browser event).
    const root = this.#root;
    const on = (type, handler, options) => {
      root.addEventListener(type, handler, options);
      this.#listenerCleanup.push(
        () => root.removeEventListener(type, handler, options));
    };
    const isEditorInput = (event) => event.target === this.#input
      || event.target?.classList?.contains('inputarea');
    on('keydown', (event) => {
      if (isEditorInput(event)) {
        this.#emitters.keyDown.fire(new StandardKeyboardEvent(event));
      }
    }, true);
    on('keyup', (event) => {
      if (isEditorInput(event)) {
        this.#emitters.keyUp.fire(new StandardKeyboardEvent(event));
      }
    }, true);
    for (const type of ['mousedown', 'mousemove', 'mouseup', 'contextmenu']) {
      on(type, (event) => { this.#lastMouseEvent = event; }, true);
    }
    on('mouseleave', (event) => {
      // Monaco's pointer capture keeps a drag inside the editor:
      // no leave while a mouse-down operation is active (the leave
      // follows the mouse-up outside, in `#onMouseUp`), and the
      // leave target is always null.
      // A synthetic dispatch bypasses pointer capture in Monaco
      // too, and its leave listener still fires.
      if (this.#mouseOp && event.isTrusted) return;
      this.#emitters.mouseLeave.fire({
        event: new EditorMouseEvent(event, root),
        target: null,
      });
    });
  }

  #lastMouseEvent = null;
  #lastScrollWidth = 0;
  #lastScrollHeight = 0;
  #lastScrollTop = 0;
  #lastScrollLeft = 0;
  #lastContentHeight = 0;

  // -- Rendering --------------------------------------------------------------

  #zoomedFontSize() {
    return (this.#options.fontSize || 14) * (1 + EditorZoom.getZoomLevel() * 0.1);
  }

  #lineHeight() {
    const o = this.#options;
    const lh = o.lineHeight || 0;
    const zoom = 1 + EditorZoom.getZoomLevel() * 0.1;
    if (!lh) return Math.round((IS_MAC ? 1.5 : 1.35) * (o.fontSize || 14) * zoom);
    return Math.round((lh < 8 ? lh * (o.fontSize || 14) : lh) * zoom);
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


  /** Minimap + overview ruler paint data (milestone 8), cached by
   * model/theme/decorations version so a render does not rescan the
   * document. Segments are [text, colour] token runs. */
  #minimapRenderData(info, colors) {
    const o = this.#options;
    if (!this.#model) return null;
    const key = [
      this.#model.uri.toString(), this.#model.getVersionId(),
      this.#model.core.tokenEpoch(), info.base, this.#themeVersion,
      this.#decorationsVersion, JSON.stringify(o.minimap ?? {}),
    ].join('|');
    if (this.#minimapCache.key === key) return this.#minimapCache.data;
    const resolve = (color) => {
      if (!color) return '';
      if (typeof color === 'object') return colors.get(color.id) || '';
      const themed = colors.get(color);
      if (themed) return themed;
      // A dotted string is a theme colour id with no resolved
      // colour (e.g. a null default), not a CSS colour.
      return /^[a-zA-Z][\w-]*(\.[\w-]+)+$/.test(color) ? '' : color;
    };
    const dark = info.base === 'vs-dark' || info.base === 'hc-black';
    // Only decorations that paint in the minimap/overview: reading
    // every decoration (bracket pairs alone are ~100k on a large
    // file) on each version change taxed typing badly.
    const byId = new Map();
    for (const d of this.#model.getOverviewRulerDecorations(this.#id)) byId.set(d.id, d);
    if (o.minimap?.enabled !== false) {
      const full = new Range(1, 1, this.#core.getLineCount(), 1);
      for (const d of this.#model.getDecorationsInRange(full, this.#id, false, false, true)) {
        byId.set(d.id, d);
      }
    }
    const decorations = [...byId.values()];
    const sectionByLine = new Map();
    const minimapDecorations = [];
    const overview = [];
    for (const d of decorations) {
      const opts = d.options;
      if (opts.minimap?.sectionHeaderText) {
        sectionByLine.set(d.range.startLineNumber, {
          text: opts.minimap.sectionHeaderText,
          style: opts.minimap.sectionHeaderStyle || 1,
        });
      } else if (opts.minimap) {
        minimapDecorations.push({
          startLine: d.range.startLineNumber, endLine: d.range.endLineNumber,
          startColumn: d.range.startColumn, endColumn: d.range.endColumn,
          color: resolve(dark && opts.minimap.darkColor ? opts.minimap.darkColor : opts.minimap.color),
          position: opts.minimap.position ?? 1,
        });
      }
      if (opts.overviewRuler) {
        const lineCount = this.#core.getLineCount();
        const startLine = Math.min(d.range.startLineNumber, lineCount);
        const endLine = Math.min(d.range.endLineNumber, lineCount);
        overview.push({
          startLine, endLine,
          // Content-coordinate tops, for Monaco's overview-ruler
          // scaling by scroll height.
          top: this.#lineTop(startLine),
          bottom: this.#lineTop(endLine) + this.#lineHeight(),
          color: resolve(dark && opts.overviewRuler.darkColor
            ? opts.overviewRuler.darkColor : opts.overviewRuler.color),
          position: opts.overviewRuler.position ?? 2,
        });
      }
    }
    const colorMap = info.colorMap || [];
    const foreground = colors.get('editor.foreground') || '';
    const lines = [];
    // The overview ruler needs only decorations; scanning every
    // line's tokens when the minimap is off would tax large files
    // for nothing (the bench caught exactly that).
    const count = o.minimap?.enabled === false ? 0 : this.#core.getLineCount();
    const maxColumn = o.minimap?.maxColumn || 120;
    for (let n = 1; n <= count; n++) {
      const text = this.#core.getLineContent(n).slice(0, maxColumn);
      const raw = this.#model.core.currentEncodedLineTokens(n);
      const segments = [];
      let start = 0;
      if (raw?.length) {
        for (let i = 0; i + 1 < raw.length; i += 2) {
          const end = Math.min(raw[i], text.length);
          if (end > start) {
            segments.push([text.slice(start, end),
              colorMap[(raw[i + 1] >> 15) & 0x1ff] || foreground]);
          }
          start = end;
        }
      }
      if (start < text.length) segments.push([text.slice(start), foreground]);
      lines.push({ segments, section: sectionByLine.get(n) || null });
    }
    const dedupe = (list) => list.filter((item, index, all) => all.findIndex(
      (other) => JSON.stringify(other) === JSON.stringify(item)) === index);
    const data = {
      lines,
      decorations: dedupe(minimapDecorations),
      overview: dedupe(overview),
      background: colors.get('minimap.background') || colors.get('editor.background') || '',
      selection: colors.get('minimap.selectionHighlight') || '',
      sliderBackground: colors.get('minimapSlider.background') || '',
      sliderHover: colors.get('minimapSlider.hoverBackground') || '',
      sliderActive: colors.get('minimapSlider.activeBackground') || '',
      sectionHeader: colors.get('minimap.sectionHeaderForeground') || foreground,
      overviewBorder: (() => {
        // Monaco paints the border at half its colour's opacity,
        // as a colour string (alpha to two decimals), not with
        // canvas globalAlpha: the two quantize differently.
        const rgba = (info.colorRgba || []).find(
          ([id]) => id === 'editorOverviewRuler.border');
        return rgba
          ? `rgba(${rgba[1]}, ${rgba[2]}, ${rgba[3]}, ${Math.round(rgba[4] / 2 * 100) / 100})`
          : '';
      })(),
      overviewBackground: resolve('editorOverviewRuler.background'),
    };
    this.#minimapCache = { key, data };
    return data;
  }

  // `force` is an internal request from the decorations or tokens frame: it renders unless everything the render
  // reads is as it was at the last one. `bypass` is the public `render(true)`, which redraws regardless.
  #render(force = false, bypass = false) {
    if (this.#disposed || !this.#rustView) return;
    const selections = this.#model ? this.#core.getSelections() : [];
    if (this.#model) this.#refreshHiddenRanges();
    if (this.#model && !bypass) {
      // One edit typically requests several renders (content, selections, reveal), and the frame after it one
      // more for the decorations and tokens: skip a render whose observable state is identical to the last.
      // The key holds everything the render below reads: the text and token versions, the decorations cache
      // version, the scroll and viewport, the selections, the theme, and the options it consults.
      const o = this.#options;
      const key = [
        this.#model.getVersionId(), this.#model.core.tokenEpoch(),
        this.#decorationsVersion, this.#decorationsWindow,
        JSON.stringify(this.#hiddenRanges),
        this.#scroller.scrollTop, this.#scroller.scrollLeft,
        this.#scroller.clientHeight, this.#scroller.clientWidth,
        this.#bannerHeight, this.#root.clientWidth, this.#root.clientHeight,
        [...this.#glyphMarginWidgets.keys()].join(','),
        this.hasTextFocus(), this.#themeVersion, this.#themeInfo?.base, this.#tabSize,
        JSON.stringify(selections),
        JSON.stringify([
          o.fontSize, o.lineHeight, o.lineNumbers, o.wordWrap, o.wordWrapColumn, o.renderWhitespace,
          o.glyphMargin, o.minimap, o.scrollbar, o.lineNumbersMinChars,
          o.lineDecorationsWidth, o.padding, o.folding, o.showFoldingControls, o.cursorStyle, o.cursorBlinking,
          o.fontFamily, o.letterSpacing, o.ariaLabel, o.readOnly, o.domReadOnly, o.stickyScroll,
          o.renderLineHighlight, o.renderLineHighlightOnlyWhenFocus,
          o.contextMenu, o.scrollBeyondLastLine,
          o.inlayHints, o.parameterHints, o.codeLens, o.codeLensFontSize,
          o.codeLensFontFamily,
        ]),
        this.#inlayHints?.decorationIds.join(',') ?? '',
        this.#codeLens?.lenses.map((g) => `${g.line}:${g.children.length}`).join(',') ?? '',
        this.#inline?.ghost ? `${this.#inline.ghost.line}:${this.#inline.ghost.parts.map((p) => p.text).join('')}` : '',
        this.#viewZonesVersion, this.#sticky.treeVersion,
        this.#sticky.showEndForLine, this.#sticky.hoverIndex,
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
    const viewCount = this.#visibleLineCount(count);
    const zoneLayout = this.#zoneLayout();
    const totalZoneHeight = zoneLayout.total;
    let wrapExtraHeight = 0;
    if (this.#options.wordWrap && this.#options.wordWrap !== 'off' && this.#model) {
      for (let n = 1; n <= count; n++) {
        if (this.#isHiddenLine(n)) continue;
        wrapExtraHeight += (this.#wrapSegments(
          this.#core.getLineContent(n)).length - 1) * lh;
      }
    }
    const height = viewCount * lh + wrapExtraHeight + totalZoneHeight
      + heightBeyondLastLine({ ...this.#options, lineHeight: lh }, viewportHeight);
    if (height !== this.#contentHeight) {
      this.#contentHeight = height;
      this.#scrollTo(this.#wantedScrollTop);
      this.#emitters.contentSize?.fire({
        kind: 0,
        _oldContentWidth: this.#contentWidth,
        _oldContentHeight: this.#lastContentHeight ?? 0,
        contentHeight: height,
        contentWidth: this.#contentWidth,
        contentHeightChanged: true,
        contentWidthChanged: false,
      });
      this.#lastContentHeight = height;
    }
    const { first, last } = count ? this.#windowFor(viewCount, this.#scroller.scrollTop) : { first: 1, last: 0 };
    this.#first = first;
    this.#last = last;
    const firstModel = count ? this.#viewToModelLine(first) : 1;
    const lastModel = count ? this.#viewToModelLine(last) : 0;
    this.#firstModel = firstModel;
    this.#lastModel = lastModel;
    const zoneBefore = this.#zoneHeightAbove(firstModel - 1);
    let zoneOffset = 0;
    let zoneEntryIndex = 0;
    const zoneEntries = zoneLayout.entries;
    while (zoneEntryIndex < zoneEntries.length
      && zoneEntries[zoneEntryIndex].key < firstModel) {
      zoneEntryIndex++;
    }

    // Decorations are read asynchronously (see #readDecorations): reading
    // them synchronously here would flush decoration-change events at the
    // wrong time relative to model/editor events.
    const decorations = this.#decorationsCache.filter(
      (d) => d.range.endLineNumber >= firstModel && d.range.startLineNumber <= lastModel);
    const byLine = new Map();
    for (const d of decorations) {
      for (let ln = d.range.startLineNumber; ln <= d.range.endLineNumber; ln++) {
        if (!byLine.has(ln)) byLine.set(ln, []);
        byLine.get(ln).push(d);
      }
    }
    // Monaco's current-line highlight renders on every cursor's
    // line (the view line it maps to: the nearest visible line
    // when it is hidden), and only an empty selection gets the
    // exact (content) highlight; a non-empty selection keeps at
    // most the margin highlight (`renderLineHighlight`).
    const currentLines = new Map();
    const activeLines = new Set();
    for (const [selectionIndex, selection] of selections.entries()) {
      const line = selection.positionLineNumber;
      // Only the primary cursor's line number is active.
      if (selectionIndex === 0) activeLines.add(line);
      let effective = line;
      for (const [hs, he] of this.#hiddenRanges) {
        if (line >= hs && line <= he) {
          effective = he + 1 <= count ? he + 1 : hs - 1;
          break;
        }
      }
      const empty = selection.startLineNumber === selection.endLineNumber
        && selection.startColumn === selection.endColumn;
      currentLines.set(effective, (currentLines.get(effective) ?? false) || empty);
    }
    const colorMap = currentThemeInfo().colorMap;
    const lines = [];
    const texts = [];
    let maxWidth = 0;
    for (let viewLine = first; viewLine <= last; viewLine++) {
      const n = this.#viewToModelLine(viewLine);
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
      let linesDecorationsTooltip = '';
      const inline = [];
      const overlays = [];
      const injected = [];
      for (const d of byLine.get(n) || []) {
        const opts = d.options;
        // `hideInCommentTokens` / `hideInStringTokens`: the
        // decoration does not render over those tokens.
        if (opts.hideInCommentTokens || opts.hideInStringTokens) {
          const offset = d.range.startLineNumber === n
            ? d.range.startColumn - 1 : 0;
          let tokenType = 0;
          if (raw) {
            for (let i = 0; i + 1 < raw.length; i += 2) {
              if (raw[i] > offset) {
                tokenType = (raw[i + 1] >> 8) & 3;
                break;
              }
            }
          }
          if ((opts.hideInCommentTokens && tokenType === 1)
            || (opts.hideInStringTokens && tokenType === 2)) {
            continue;
          }
        }
        // Monaco renders a decoration's `className` as a `cdr`
        // overlay box over its range (core decorations rendering),
        // never as a class on the line element: a background class
        // there would paint the whole line (word highlighting did),
        // and a border class would shift the text. Whole-line
        // decorations span the content width; a range continuing
        // past the line end fills to the end of the line's text,
        // or to the content width when `shouldFillLineOnLineBreak`
        // (and for the diff editor's char boxes, as Monaco's diff
        // decorations set it).
        if (opts.className) {
          overlays.push([
            opts.isWholeLine ? 0
              : d.range.startLineNumber === n ? d.range.startColumn - 1 : 0,
            opts.isWholeLine ? text.length
              : d.range.endLineNumber === n ? d.range.endColumn - 1 : text.length,
            `cdr ${opts.className}`,
            opts.isWholeLine ? 1
              : (d.range.endLineNumber > n
                && (opts.shouldFillLineOnLineBreak
                  || DIFF_DECORATION_CLASSES.has(opts.className)) ? 2 : 0),
            opts.zIndex ?? 0,
          ]);
        }
        if (opts.marginClassName) marginClasses.push(`cmdr ${opts.marginClassName}`);
        if (opts.glyphMarginClassName) {
          const lane = opts.glyphMargin?.position ?? 2;
          glyphClasses.push([opts.glyphMarginClassName,
            Math.max(0, this.#glyphLanesAtLine(n).indexOf(lane))]);
        }
        if (opts.linesDecorationsClassName) {
          linesDecorationsClasses.push(`cldr ${opts.linesDecorationsClassName}`);
        }
        if (opts.firstLineDecorationClassName && d.range.startLineNumber === n) {
          linesDecorationsClasses.push(`cldr ${opts.firstLineDecorationClassName}`);
          if (opts.linesDecorationsTooltip) linesDecorationsTooltip = opts.linesDecorationsTooltip;
        }
        if (opts.inlineClassName) {
          inline.push([
            d.range.startLineNumber === n ? d.range.startColumn - 1 : 0,
            d.range.endLineNumber === n ? d.range.endColumn - 1 : text.length,
            opts.inlineClassName,
          ]);
        }
        if (opts.beforeContentClassName && d.range.startLineNumber === n) {
          inline.push([d.range.startColumn - 1, d.range.startColumn - 1, opts.beforeContentClassName]);
        }
        for (const direction of ['before', 'after']) {
          const textOptions = opts[direction];
          if (!textOptions) continue;
          const atStart = direction === 'before';
          if (atStart ? d.range.startLineNumber !== n : d.range.endLineNumber !== n) continue;
          const column = atStart ? d.range.startColumn : d.range.endColumn;
          const tokenClass = (spans.find(([end]) => end > column - 1)
            ?? spans[spans.length - 1])?.[1] ?? '';
          injected.push({
            offset: column - 1,
            text: textOptions.content ?? '',
            className: [tokenClass, textOptions.inlineClassName].filter(Boolean).join(' '),
            style: textOptions.widthInEm
              && !textOptions.inlineClassName?.includes('colorpicker-color-decoration')
              ? `display:inline-block;width:${textOptions.widthInEm}em;` : '',
            key: opts.description === 'InlayHint' ? d.id
              : opts.description === 'colorDetector' ? `color:${d.id}` : '',
            column,
            order: Number(String(d.id).replace(/\D/g, '')) || 0,
          });
        }
        if (opts.afterContentClassName) {
          if (d.range.endLineNumber === n) {
            inline.push([d.range.endColumn - 1, d.range.endColumn - 1, opts.afterContentClassName]);
          } else if (d.range.startLineNumber === n && this.#isHiddenLine(n + 1)) {
            // A collapsed region: the after content (the ellipsis) renders
            // at the end of its first, visible line.
            inline.push([text.length, text.length, opts.afterContentClassName]);
          }
        }
      }
      injected.sort((a, b) => a.offset - b.offset || a.order - b.order);
      while (zoneEntryIndex < zoneEntries.length
        && zoneEntries[zoneEntryIndex].key <= n) {
        zoneOffset += zoneEntries[zoneEntryIndex].height;
        zoneEntryIndex++;
      }
      const segments = this.#wrapSegments(text);
      segments.forEach(([segStart, segEnd], segIndex) => {
        lines.push({
          injected: injected
            .filter((span) => span.offset >= segStart && span.offset <= segEnd)
            .map(({ order, ...span }) => ({ ...span, offset: span.offset - segStart })),
          topOffset: zoneOffset,
          n,
          spans: spans.filter(([end]) => end > segStart).map(([end, cls, bg]) => [Math.min(end, segEnd) - segStart, cls, bg]),
          lineClasses, marginClasses, glyphClasses, linesDecorationsClasses, linesDecorationsTooltip,
          indent: (text.match(/^[ \t]*/)[0].replace(/\t/g, ' '.repeat(this.#tabSize || 4))).length,
          inline: inline
            .filter(([a, b, cls], index, all) => all.findIndex((other) => other[0] === a
              && other[1] === b && other[2] === cls) === index)
            .map(([a, b, cls]) => [Math.max(0, a - segStart), Math.max(0, b - segStart), cls]),
          overlays: overlays
            .filter(([a, b, , whole], index, all) => (whole || (b > segStart && a < segEnd)
              || (a === b && a >= segStart && a <= segEnd))
              && all.findIndex((other) => other[0] === a && other[1] === b
                && other[2] === all[index][2] && other[3] === whole
                && other[4] === all[index][4]) === index)
            .sort(([a1, b1, c1, w1, z1], [a2, b2, c2, w2, z2]) => {
              // Monaco's overlay order: by decoration zIndex, with
              // the diff editor's whole-line char boxes first, then
              // line boxes, then char boxes.
              const rank = (cls, whole) => cls.includes('char-') && whole === 1 ? 0
                : cls.includes('line-') ? 1 : cls.includes('char-') ? 2 : 3;
              return (z1 - z2) || (rank(c1, w1) - rank(c2, w2));
            })
            .map(([a, b, cls, whole, zIndex]) => [
              Math.max(0, a - segStart), Math.max(0, b - segStart), cls,
              whole || 0, zIndex || 0,
            ]),
          current: currentLines.has(n) && (selections.some((selection) => {
            if (selection.positionLineNumber !== n) return false;
            const offset = selection.positionColumn - 1;
            return offset >= segStart
              && (offset < segEnd || (offset === segEnd && segEnd === text.length));
          }) || (segIndex === 0
            && !selections.some((s2) => s2.positionLineNumber === n))),
          currentExact: currentLines.get(n) ?? false,
          active: activeLines.has(n),
          finalNewline: n === count && text.length === 0
            ? (this.#options.renderFinalNewline === 'off' ? 2
              : this.#options.renderFinalNewline === 'on' ? 0 : 1)
            : 0,
          continuation: segIndex > 0,
        });
        texts.push(text.slice(segStart, segEnd));
      });
    }

    const info = this.#themeInfo || currentThemeInfo();
    const colors = new Map(info.colors);
    const o = this.#options;
    const layout = this.getLayoutInfo();
    const sticky = this.#model ? this.#stickyRenderData(texts) : null;
    const zoneMinWidth = Math.max(0,
      ...[...this.#viewZones.values()].map((r) => r.zone.minWidthInPx ?? 0));
    this.#rustView.render(JSON.stringify({
      lines,
      firstLine: first,
      lineCount: count,
      lineHeight: lh,
      contentHeight: height,
      contentWidth: (this.#contentWidth = Math.max(
        maxWidth * (o.fontSize || 14) * 0.6 + 50, zoneMinWidth)),
      scrollTop: this.#scroller.scrollTop,
      scrollLeft: this.#scroller.scrollLeft,
      selections: selections.map((s) => [s.startLineNumber, s.startColumn, s.endLineNumber, s.endColumn, s.positionLineNumber, s.positionColumn]),
      focused: this.hasTextFocus(),
      lineNumbers: typeof o.lineNumbers === 'string' ? o.lineNumbers : 'on',
      glyphMargin: o.glyphMargin !== false,
      glyphLanes: layout.glyphMarginDecorationLaneCount,
      // The layout info the view places margin, content and minimap
      // by, and the banner's reserved height.
      layout,
      bannerHeight: this.#bannerHeight || 0,
      folding: o.folding !== false && o.showFoldingControls !== 'never',
      minimap: o.minimap?.enabled !== false,
      minimapSide: o.minimap?.side || 'right',
      minimapScale: o.minimap?.scale || 1,
      minimapMaxColumn: o.minimap?.maxColumn || 120,
      minimapShowSlider: o.minimap?.showSlider || 'mouseover',
      minimapRenderCharacters: o.minimap?.renderCharacters !== false,
      minimapData: this.#minimapRenderData(info, colors),
      visibleFirst: firstModel,
      visibleLast: lastModel,
      renderWhitespace: o.renderWhitespace || 'selection',
      renderLineHighlight: o.renderLineHighlight || 'line',
      renderLineHighlightOnlyWhenFocus: !!o.renderLineHighlightOnlyWhenFocus,
      // The overview ruler's cursor marker: the primary cursor's
      // line top in content coordinates and its colour (Monaco
      // paints it at 70% opacity across the ruler).
      overviewCursorTop: selections.length
        ? this.#lineTop(selections[0].positionLineNumber) : -1,
      overviewCursorTops: selections.map(
        (s) => this.#lineTop(s.positionLineNumber)),
      overviewCursorColor: (() => {
        const rgba = (info.colorRgba || []).find(([id]) => id === 'editorCursor.foreground');
        return rgba ? `rgba(${rgba[1]}, ${rgba[2]}, ${rgba[3]}, ${rgba[4]})`
          : colors.get('editorCursor.foreground') || '';
      })(),
      // The active indent-guide level: the primary cursor's
      // visual column within its line's indent, in tab stops.
      activeIndentLevel: (() => {
        if (!selections.length || !this.#model) return -1;
        const selection = selections[0];
        const text = this.#core.getLineContent(selection.positionLineNumber);
        const tabSize = this.#tabSize || o.tabSize || 4;
        let visual = 0;
        for (const ch of text.slice(0, selection.positionColumn - 1)) {
          if (ch === '\t') visual += tabSize - (visual % tabSize);
          else if (ch === ' ') visual += 1;
          else break;
        }
        return visual === 0 ? -1 : Math.floor(visual / tabSize);
      })(),
      cursorStyle: o.cursorStyle || 'line',
      cursorBlinking: o.cursorBlinking || 'blink',
      themeBase: info.base,
      background: colors.get('editor.background') || '',
      foreground: colors.get('editor.foreground') || '',
      fontFamily: o.fontFamily,
      fontSize: this.#zoomedFontSize(),
      letterSpacing: o.letterSpacing || 0,
      tabSize: this.#tabSize || o.tabSize || 4,
      ariaLabel: o.ariaLabel === undefined ? 'Editor content' : o.ariaLabel,
      readOnly: !!o.readOnly,
      domReadOnly: !!o.domReadOnly,
      sticky,
      contextMenu: o.contextmenu !== false,
      zoneBefore,
    }), texts);
    this.#syncViewZones();
    this.#readDecorations();
    if (this.#codeLens?.lenses.length || this.#codeLens?.widgetCreated) {
      this.#codeLensSyncWidget();
    }
    if (this.#parameterHints?.visible) this.#parameterHintsSyncWidget();
  }

  #readDecorations() {
    if (!this.#model) return;
    const windowKey = `${this.#firstModel}-${this.#lastModel}`;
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
      const windowKey = `${this.#firstModel}-${this.#lastModel}`;
      if (readsDecorations || this.#decorationsDirty || this.#decorationsWindow !== windowKey) {
        this.#updateViewportStart();
        this.#decorationsCache = this.#model.getLinesDecorations(this.#firstModel, this.#lastModel, this.#id);
        // Sticky lines render their inline decorations too, and they
        // sit above the window.
        const stickyLines = this.#sticky.state?.startLineNumbers ?? [];
        const seen = new Set(this.#decorationsCache.map((d) => d.id));
        for (const line of stickyLines) {
          if (line >= this.#firstModel && line <= this.#lastModel) continue;
          for (const d of this.#model.getLineDecorations(line, this.#id)) {
            if (!seen.has(d.id)) this.#decorationsCache.push(d);
          }
        }
        this.#decorationsWindow = windowKey;
        this.#decorationsDirty = false;
        this.#decorationsVersion++;
      }
      this.#render(true);
    });
  }

  #windowFor(count, scrollTop) {
    const viewport = this.#scroller.clientHeight || 600;
    const O = StandaloneEditor.OVERSCAN;
    const first = Math.max(1, this.#firstViewLineBelow(scrollTop) - O);
    const last = Math.min(count, this.#lastViewLineBefore(scrollTop + viewport) + O);
    return { first: Math.min(first, count), last: Math.max(last, Math.min(first, count)) };
  }

  #syncWindow(force = false) {
    if (this.#disposed) return;
    if (force) { this.#render(); return; }
    const count = this.#model ? this.#visibleLineCount(this.#core.getLineCount()) : 0;
    const top = this.#scroller.scrollTop;
    const visFirst = this.#firstViewLineBelow(top);
    const visLast = this.#lastViewLineBefore(top + (this.#scroller.clientHeight || 600));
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

  #insideEditor(x, y) {
    const rect = this.#root.getBoundingClientRect();
    return x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom;
  }

  /** Monaco's `_getMouseColumn` for a client x. */
  #mouseColumnAt(x) {
    const rect = this.#root.getBoundingClientRect();
    const layout = this.getLayoutInfo();
    const offset = this.#scroller.scrollLeft + (x - rect.left) - layout.contentLeft;
    if (offset < 0) return 1;
    const charWidth = Math.max(1, this.getFontInfo().typicalHalfwidthCharacterWidth);
    return Math.round(offset / charWidth) + 1;
  }

  /** The model line at a vertical content offset. */
  #lineAtVerticalOffset(offset) {
    const count = this.#core.getLineCount();
    const viewLine = Math.floor(Math.max(0, offset) / this.#lineHeight()) + 1;
    return Math.min(count, Math.max(1, this.#viewToModelLine(viewLine)));
  }

  /**
   * Monaco's `MouseDownOperation._getPositionOutsideEditor`: the
   * OUTSIDE_EDITOR target for a drag point outside the content area
   * (above/below the editor, in the margin, or over the
   * minimap/scrollbar), or null inside it. View-zone jumping and
   * RTL lines are not ported here; the position is the edge line's
   * start (above/left) or end (below/right), as Monaco's is for
   * left-to-right text.
   */
  #outsideEditorTarget(e) {
    if (!this.#model) return null;
    const rect = this.#root.getBoundingClientRect();
    const relX = e.x - rect.left;
    const relY = e.y - rect.top;
    const layout = this.getLayoutInfo();
    const mouseColumn = this.#mouseColumnAt(e.x);
    const make = (position, outsidePosition, outsideDistance) => ({
      type: enums.MouseTargetType.OUTSIDE_EDITOR,
      element: null,
      mouseColumn,
      position,
      range: new Range(position.lineNumber, position.column,
        position.lineNumber, position.column),
      outsidePosition,
      outsideDistance,
    });
    if (relY < 0) {
      const outsideDistance = -relY;
      const offset = Math.max(this.#scroller.scrollTop - outsideDistance, 0);
      return make(new Position(this.#lineAtVerticalOffset(offset), 1),
        'above', outsideDistance);
    }
    if (relY > rect.height) {
      const outsideDistance = relY - rect.height;
      const line = this.#lineAtVerticalOffset(this.#scroller.scrollTop + relY);
      return make(new Position(line, this.#core.getLineMaxColumn(line)),
        'below', outsideDistance);
    }
    const possibleLine = this.#lineAtVerticalOffset(this.#scroller.scrollTop + relY);
    if (relX <= layout.contentLeft) {
      return make(new Position(possibleLine, 1), 'left', layout.contentLeft - relX);
    }
    const contentRight = layout.minimap.minimapLeft === 0
      ? layout.width - layout.verticalScrollbarWidth
      : layout.minimap.minimapLeft;
    if (relX >= contentRight) {
      return make(new Position(possibleLine,
        this.#core.getLineMaxColumn(possibleLine)), 'right', relX - contentRight);
    }
    return null;
  }

  /**
   * The mouse target Monaco's hit test answers for a point outside
   * the editor while pointer capture retargets the event to the
   * editor (mouse-up / drop): the target at the clamped point, with
   * the mouse column of the real point.
   */
  #clampedMouseTarget(e) {
    const rect = this.#root.getBoundingClientRect();
    const relY = e.y - rect.top;
    if ((relY < 0 || relY > rect.height) && this.#model
      && e.x - rect.left > this.getLayoutInfo().contentLeft) {
      // Monaco's hit test is geometric: the position clamps to the
      // first/last visible line, keeping the column under the mouse.
      const startLine = this.#lineAtVerticalOffset(this.#scroller.scrollTop);
      const endLine = this.#lineAtVerticalOffset(
        this.#scroller.scrollTop + rect.height - 1);
      const count = this.#core.getLineCount();
      if (this.#scroller.scrollTop + relY > count * this.#lineHeight()) {
        // Below the last line: Monaco's hit test answers empty
        // content after the lines, at the document end.
        const maxColumn = this.#core.getLineMaxColumn(count);
        return {
          type: enums.MouseTargetType.CONTENT_EMPTY,
          element: this.#root.querySelector('.view-lines'),
          mouseColumn: this.#mouseColumnAt(e.x),
          position: new Position(count, maxColumn),
          range: new Range(count, maxColumn, count, maxColumn),
          detail: { isAfterLines: true },
        };
      }
      const line = Math.min(endLine, Math.max(startLine,
        this.#lineAtVerticalOffset(this.#scroller.scrollTop + relY)));
      const maxColumn = this.#core.getLineMaxColumn(line);
      const mouseColumn = this.#mouseColumnAt(e.x);
      const column = Math.min(mouseColumn, maxColumn);
      const T = enums.MouseTargetType;
      const type = column < maxColumn ? T.CONTENT_TEXT : T.CONTENT_EMPTY;
      return {
        type,
        element: this.#root.querySelector('.view-lines'),
        mouseColumn,
        position: new Position(line, column),
        range: type === T.CONTENT_TEXT
          ? new Range(line, Math.max(1, column - 1), line, column)
          : new Range(line, column, line, column),
        detail: type === T.CONTENT_TEXT
          ? { mightBeForeignElement: false, injectedText: null }
          : {
            isAfterLines: false,
            horizontalDistanceToText: Math.max(0, Math.round(
              e.x - rect.left - this.getLayoutInfo().contentLeft
              - this.getWidthOfLine(line))),
          },
      };
    }
    const x = Math.min(rect.right - 1, Math.max(rect.left, e.x));
    const y = Math.min(rect.bottom - 1, Math.max(rect.top, e.y));
    const target = this.getTargetAtClientPoint(x, y);
    if (target) target.mouseColumn = this.#mouseColumnAt(e.x);
    return target;
  }

  #mouseEventWithTarget(event, target) {
    const browserEvent = this.#lastMouseEvent
      && Math.abs(this.#lastMouseEvent.clientX - event.x) < 2
      && Math.abs(this.#lastMouseEvent.clientY - event.y) < 2
      ? this.#lastMouseEvent
      : new MouseEvent(event.type ?? 'mousemove', {
        clientX: event.x, clientY: event.y, button: event.button ?? 0,
        buttons: event.buttons ?? 0, detail: event.detail ?? 0,
        ctrlKey: !!event.ctrl, shiftKey: !!event.shift,
        altKey: !!event.alt, metaKey: !!event.meta, bubbles: true,
      });
    return { event: new EditorMouseEvent(browserEvent, this.#root), target };
  }

  #stopDragScrolling(op) {
    if (op?.scroll) {
      cancelAnimationFrame(op.scroll.raf);
      op.scroll = null;
    }
  }

  /**
   * Monaco's `dragScrolling.js`: while a drag selection is held
   * outside the editor, scroll towards it on animation frames and
   * keep extending the selection to the edge line.
   */
  #dragScroll(op, target, event) {
    if (op.scroll) {
      op.scroll.target = target;
      op.scroll.event = event;
      return;
    }
    const state = { target, event, lastTime: Date.now(), raf: 0 };
    op.scroll = state;
    const execute = () => {
      if (this.#mouseOp !== op || op.scroll !== state || this.#disposed) return;
      const now = Date.now();
      const elapsed = now - state.lastTime;
      state.lastTime = now;
      const t = state.target;
      const lineHeight = this.#lineHeight();
      const layout = this.getLayoutInfo();
      if (t.outsidePosition === 'above' || t.outsidePosition === 'below') {
        const viewportInLines = layout.height / lineHeight;
        const outsideInLines = t.outsideDistance / lineHeight;
        const speed = outsideInLines <= 1.5
          ? Math.max(30, viewportInLines * (1 + outsideInLines))
          : outsideInLines <= 3
            ? Math.max(60, viewportInLines * (2 + outsideInLines))
            : Math.max(200, viewportInLines * (7 + outsideInLines));
        const pixels = speed * (elapsed / 1000) * lineHeight;
        this.setScrollTop(this.getScrollTop()
          + (t.outsidePosition === 'above' ? -pixels : pixels));
        const scrollTop = this.getScrollTop();
        const startLine = this.#lineAtVerticalOffset(scrollTop);
        const endLine = this.#lineAtVerticalOffset(scrollTop + layout.height - 1);
        const count = this.#core.getLineCount();
        let position;
        if (t.outsidePosition === 'above') {
          position = new Position(startLine, 1);
        } else if (endLine >= count) {
          position = new Position(count, this.#core.getLineMaxColumn(count));
        } else {
          // Monaco hit-tests the bottom edge, keeping the column
          // under the mouse on the edge line.
          position = new Position(endLine, Math.min(
            this.#mouseColumnAt(state.event.x),
            this.#core.getLineMaxColumn(endLine)));
        }
        this.#dispatchMouseSelect(op, position);
      } else {
        const charWidth = Math.max(1,
          this.getFontInfo().typicalFullwidthCharacterWidth);
        const viewportInChars = layout.contentWidth / charWidth;
        const outsideInChars = t.outsideDistance / charWidth;
        const speed = outsideInChars <= 1.5
          ? Math.max(30, viewportInChars * (1 + outsideInChars))
          : outsideInChars <= 3
            ? Math.max(60, viewportInChars * (2 + outsideInChars))
            : Math.max(200, viewportInChars * (7 + outsideInChars));
        const pixels = speed * (elapsed / 1000) * charWidth * 0.5;
        this.setScrollLeft(this.getScrollLeft()
          + (t.outsidePosition === 'left' ? -pixels : pixels));
        const line = t.position.lineNumber;
        const position = t.outsidePosition === 'right'
          ? new Position(line, this.#core.getLineMaxColumn(line))
          : new Position(line, 1);
        this.#dispatchMouseSelect(op, position);
      }
      state.raf = requestAnimationFrame(execute);
    };
    state.raf = requestAnimationFrame(execute);
  }

  /** Selection dispatch for a drag (`ViewController.dispatchMouse`). */
  #dispatchMouseSelect(op, pos) {
    if (!this.#model || !pos) return;
    const count = this.#core.getLineCount();
    if (op.count >= 4) {
      this.#select(1, 1, count, this.#core.getLineMaxColumn(count));
      return;
    }
    if (op.startedOnLineNumbers || op.count === 3) {
      const anchorLine = op.anchorLine ?? op.anchor.lineNumber;
      if (pos.lineNumber >= anchorLine) {
        const end = Math.min(count, pos.lineNumber + 1);
        this.#select(anchorLine, 1, end,
          end === pos.lineNumber ? this.#core.getLineMaxColumn(end) : 1);
      } else {
        const start = Math.min(count, anchorLine + 1);
        this.#select(start, start === anchorLine
          ? this.#core.getLineMaxColumn(start) : 1, pos.lineNumber, 1);
      }
      return;
    }
    if (op.count === 2 && op.wordAnchor) {
      const word = this.#model.getWordAtPosition(pos);
      const range = word
        ? [pos.lineNumber, word.startColumn, word.endColumn]
        : [pos.lineNumber, pos.column, pos.column];
      const [aLine, aStart, aEnd] = op.wordAnchor;
      if (range[0] > aLine || (range[0] === aLine && range[1] >= aStart)) {
        this.#select(aLine, aStart, range[0], range[2]);
      } else {
        this.#select(aLine, aEnd, range[0], range[1]);
      }
      return;
    }
    if (op.multi) {
      const sels = this.getSelections() ?? [];
      if (sels.length) {
        sels[sels.length - 1] = new Selection(
          op.anchor.lineNumber, op.anchor.column, pos.lineNumber, pos.column);
        this.setSelections(sels, 'mouse', CursorChangeReason.Explicit);
        return;
      }
    }
    this.#select(op.anchor.lineNumber, op.anchor.column, pos.lineNumber, pos.column);
  }

  #startMouseOp(op) {
    this.#mouseOp = op;
    this.#dragAnchor = op.kind === 'select' ? op.anchor : null;
  }

  #stopMouseOp() {
    this.#stopDragScrolling(this.#mouseOp);
    this.#mouseOp = null;
    this.#dragAnchor = null;
  }

  /**
   * A non-modifier key during a drag stops Monaco's global pointer
   * monitor: drag-and-drop is cancelled, a drag selection just ends.
   */
  #mouseOpKeyDown(event) {
    this.#dndKey(event, true);
    if (!this.#mouseOp) return;
    if (['Shift', 'Control', 'Alt', 'Meta'].includes(event.key)) return;
    const op = this.#mouseOp;
    this.#stopMouseOp();
    if (op.kind === 'dnd') {
      this.#dndDropCanceled();
      this.#emitters.mouseDropCanceled.fire();
    }
    // Releasing pointer capture with the mouse outside the editor
    // leaves it.
    if (op.lastEvent && !this.#insideEditor(op.lastEvent.x, op.lastEvent.y)) {
      this.#emitters.mouseLeave.fire({
        event: new EditorMouseEvent(new MouseEvent('mouseleave', {
          clientX: op.lastEvent.x, clientY: op.lastEvent.y, bubbles: true,
        }), this.#root),
        target: null,
      });
    }
  }

  #dndKey(event, down) {
    if (this.getOption('dragAndDrop') === false || this.getOption('columnSelection')) return;
    const trigger = IS_MAC ? event.alt : event.ctrl;
    const triggerKey = IS_MAC ? 'Alt' : 'Control';
    if (down) {
      if (trigger) this.#dnd.modifierPressed = true;
      if (this.#dnd.mouseDown && trigger) this.updateOptions({ mouseStyle: 'copy' });
    } else {
      if (trigger) this.#dnd.modifierPressed = false;
      if (this.#dnd.mouseDown && event.key === triggerKey) {
        this.updateOptions({ mouseStyle: 'default' });
      }
    }
  }

  #dndRemoveDecoration() {
    this.#dnd.deco?.clear();
  }

  #dndDropCanceled() {
    this.updateOptions({ mouseStyle: 'text' });
    this.#dndRemoveDecoration();
    this.#dnd.dragSelection = null;
    this.#dnd.mouseDown = false;
  }

  #dndBlur() {
    this.#dndRemoveDecoration();
    this.#dnd.dragSelection = null;
    this.#dnd.mouseDown = false;
    this.#dnd.modifierPressed = false;
  }

  /** `DragAndDropController._onEditorMouseDrag`. */
  #dndDrag(event, target) {
    const dnd = this.#dnd;
    if (dnd.dragSelection === null) {
      const possible = (this.getSelections() ?? [])
        .filter((selection) => target.position
          && selection.containsPosition(target.position));
      if (possible.length === 1) dnd.dragSelection = possible[0];
      else return;
    }
    const copy = IS_MAC ? event.alt : event.ctrl;
    this.updateOptions({ mouseStyle: copy ? 'copy' : 'default' });
    if (target.position) {
      if (dnd.dragSelection.containsPosition(target.position)) {
        this.#dndRemoveDecoration();
      } else {
        dnd.deco ??= this.createDecorationsCollection();
        dnd.deco.set([{
          range: new Range(target.position.lineNumber, target.position.column,
            target.position.lineNumber, target.position.column),
          options: { description: 'dnd-target', className: 'dnd-target' },
        }]);
        this.revealPosition(target.position);
      }
    }
  }

  /** `DragAndDropController._onEditorMouseDrop` + `DragAndDropCommand`. */
  #dndDrop(event, target) {
    const dnd = this.#dnd;
    const T = enums.MouseTargetType;
    const hit = target && target.position
      && [T.CONTENT_TEXT, T.CONTENT_EMPTY, T.GUTTER_GLYPH_MARGIN,
        T.GUTTER_LINE_NUMBERS, T.GUTTER_LINE_DECORATIONS].includes(target.type);
    if (hit) {
      const drop = new Position(target.position.lineNumber, target.position.column);
      if (dnd.dragSelection === null) {
        let selections;
        if (event.shift) {
          const primary = this.getSelection();
          if (primary) {
            selections = [new Selection(primary.selectionStartLineNumber,
              primary.selectionStartColumn, drop.lineNumber, drop.column)];
          }
        } else {
          selections = (this.getSelections() ?? []).map((selection) => (
            selection.containsPosition(drop)
              ? new Selection(drop.lineNumber, drop.column, drop.lineNumber, drop.column)
              : selection));
        }
        if (selections?.length) {
          this.setSelections(selections, 'mouse', CursorChangeReason.Explicit);
        }
      } else {
        const copy = (IS_MAC ? event.alt : event.ctrl) || dnd.modifierPressed;
        const sel = dnd.dragSelection;
        const beside = sel.getEndPosition().equals(drop)
          || sel.getStartPosition().equals(drop);
        if (!sel.containsPosition(drop) || (copy && beside)) {
          const text = this.#model.getValueInRange(sel);
          let targetSelection;
          if (sel.containsPosition(drop) && !(copy && beside)) {
            targetSelection = sel;
          } else if (copy) {
            targetSelection = new Selection(drop.lineNumber, drop.column,
              sel.endLineNumber - sel.startLineNumber + drop.lineNumber,
              sel.startLineNumber === sel.endLineNumber
                ? drop.column + sel.endColumn - sel.startColumn
                : sel.endColumn);
          } else if (drop.lineNumber > sel.endLineNumber) {
            targetSelection = new Selection(
              drop.lineNumber - sel.endLineNumber + sel.startLineNumber, drop.column,
              drop.lineNumber,
              sel.startLineNumber === sel.endLineNumber
                ? drop.column + sel.endColumn - sel.startColumn
                : sel.endColumn);
          } else if (drop.lineNumber < sel.endLineNumber) {
            targetSelection = new Selection(drop.lineNumber, drop.column,
              drop.lineNumber + sel.endLineNumber - sel.startLineNumber,
              sel.startLineNumber === sel.endLineNumber
                ? drop.column + sel.endColumn - sel.startColumn
                : sel.endColumn);
          } else if (sel.endColumn <= drop.column) {
            targetSelection = new Selection(
              drop.lineNumber - sel.endLineNumber + sel.startLineNumber,
              drop.column - sel.endColumn + sel.startColumn,
              drop.lineNumber,
              sel.startLineNumber === sel.endLineNumber ? drop.column : sel.endColumn);
          } else {
            targetSelection = new Selection(
              drop.lineNumber - sel.endLineNumber + sel.startLineNumber, drop.column,
              drop.lineNumber, drop.column + sel.endColumn - sel.startColumn);
          }
          const edits = [];
          if (!copy) edits.push({ range: sel, text: null });
          edits.push({
            range: new Range(drop.lineNumber, drop.column, drop.lineNumber, drop.column),
            text,
          });
          this.pushUndoStop();
          this.executeEdits('editor.contrib.dragAndDrop', edits, () => [targetSelection]);
          this.pushUndoStop();
        }
      }
    }
    this.updateOptions({ mouseStyle: 'text' });
    this.#dndRemoveDecoration();
    dnd.dragSelection = null;
    dnd.mouseDown = false;
  }

  #onMouseDown(e) {
    if (!this.#model) return undefined;
    if (e.button === 1) {
      this.focus();
      const pos = this.#positionFromPoint(e.x, e.y);
      if (pos) {
        this.#foldingMouseDown(e, pos);
        // With middle-scroll off, a middle click still places the
        // cursor, as in Monaco, and drag selection continues.
        if (pos.target === 'contentText' || pos.target === 'contentEmpty') {
          this.#select(pos.lineNumber, pos.column, pos.lineNumber, pos.column);
          this.#startMouseOp({
            kind: 'select', anchor: pos, count: 1, lastEvent: e, scroll: null,
          });
        }
      }
      return true;
    }
    if (e.button !== 0) return undefined;
    this.focus();
    const pos = this.#positionFromPoint(e.x, e.y);
    if (!pos) return undefined;
    this.#foldingMouseDown(e, pos);
    if (pos.target === 'gutterLineDecorations') return true;
    if (pos.target === 'margin') {
      if (pos.marginKind === 'glyph'
        || this.getOption('selectOnLineNumbers') === false) {
        // Glyph margin (or line numbers with selection off): Monaco
        // starts no operation and does not steal the selection.
        return true;
      }
      const op = {
        kind: 'select', anchor: { lineNumber: pos.lineNumber, column: 1 },
        anchorLine: pos.lineNumber, startedOnLineNumbers: true,
        count: e.detail || 1, lastEvent: e, scroll: null,
      };
      this.#startMouseOp(op);
      if (e.shift) {
        const cur = this.#primary();
        op.anchorLine = cur.selectionStartLineNumber;
        op.anchor = { lineNumber: op.anchorLine, column: 1 };
      }
      this.#dispatchMouseSelect(op, pos);
      return true;
    }
    const multiModifier = this.#multiCursorModifier();
    const hasMultiModifier = multiModifier === 'altKey' ? e.alt
      : multiModifier === 'metaKey' ? e.meta : e.ctrl;
    // Monaco's drag-and-drop of a selection: a single click on a
    // non-empty selection (not read-only, no column selection, no
    // Alt) starts it instead of collapsing the cursor.
    const current = this.getSelection();
    if (!this.#options.readOnly && this.getOption('dragAndDrop') !== false
      && !this.getOption('columnSelection') && !e.alt && (e.detail || 1) < 2
      && !this.#mouseOp && current && !current.isEmpty()
      && pos.target === 'contentText' && current.containsPosition(pos)) {
      this.#startMouseOp({ kind: 'dnd', anchor: pos, count: 1, lastEvent: e, scroll: null });
      return true;
    }
    if (e.detail >= 4) {
      const op = {
        kind: 'select', anchor: pos, count: e.detail, lastEvent: e, scroll: null,
      };
      this.#startMouseOp(op);
      this.#dispatchMouseSelect(op, pos);
      return true;
    }
    if (e.detail === 3) {
      const op = {
        kind: 'select', anchor: { lineNumber: pos.lineNumber, column: 1 },
        anchorLine: pos.lineNumber, count: 3, lastEvent: e, scroll: null,
      };
      this.#startMouseOp(op);
      this.#dispatchMouseSelect(op, pos);
      return true;
    }
    if (e.detail === 2) {
      const word = this.#model.getWordAtPosition(pos);
      const op = {
        kind: 'select', anchor: pos, count: 2, lastEvent: e, scroll: null,
        wordAnchor: word
          ? [pos.lineNumber, word.startColumn, word.endColumn]
          : [pos.lineNumber, pos.column, pos.column],
      };
      this.#startMouseOp(op);
      this.#dispatchMouseSelect(op, pos);
      return true;
    }
    if (hasMultiModifier && !e.shift) {
      // Multi-cursor modifier (Alt by default): add a cursor.
      const sels = this.getSelections();
      sels.push(new Selection(pos.lineNumber, pos.column, pos.lineNumber, pos.column));
      this.setSelections(sels, 'mouse', CursorChangeReason.Explicit);
      this.#startMouseOp({
        kind: 'select', anchor: pos, count: 1, multi: true, lastEvent: e, scroll: null,
      });
      return true;
    }
    const anchor = e.shift
      ? (() => {
        const cur = this.#primary();
        return {
          lineNumber: cur.selectionStartLineNumber,
          column: cur.selectionStartColumn,
        };
      })()
      : pos;
    const op = {
      kind: 'select', anchor, count: 1, lastEvent: e, scroll: null,
    };
    this.#startMouseOp(op);
    this.#dispatchMouseSelect(op, pos);
    return true;
  }

  #select(...ends) {
    this.setSelections([new Selection(...ends)], 'mouse', CursorChangeReason.Explicit);
  }

  #onMouseMove(e) {
    const op = this.#mouseOp;
    if (!op) {
      // The middle-scroll session's drag anchor.
      if (!this.#dragAnchor || !this.#model) return undefined;
      const pos = this.#positionFromPoint(e.x, e.y);
      if (!pos) return undefined;
      this.#select(this.#dragAnchor.lineNumber, this.#dragAnchor.column, pos.lineNumber, pos.column);
      return undefined;
    }
    if (!this.#model) return undefined;
    op.lastEvent = e;
    const outside = this.#outsideEditorTarget(e);
    if (op.kind === 'dnd') {
      const target = outside ?? this.getTargetAtClientPoint(e.x, e.y);
      if (target) {
        this.#emitters.mouseDrag.fire(this.#mouseEventWithTarget(e, target));
        this.#dndDrag(e, target);
      }
      return undefined;
    }
    if (outside) {
      this.#dragScroll(op, outside, e);
      return undefined;
    }
    this.#stopDragScrolling(op);
    const pos = this.#positionFromPoint(e.x, e.y);
    if (pos) this.#dispatchMouseSelect(op, pos);
    return undefined;
  }

  #onMouseUp(e) {
    const op = this.#mouseOp;
    const inside = this.#insideEditor(e.x, e.y);
    this.#stopMouseOp();
    // Monaco's pointer capture delivers the mouse-up outside the
    // editor when a drag was active, then the leave; without a
    // drag, an outside mouse-up is not the editor's.
    if (!inside && !op) {
      this.#dnd.mouseDown = false;
      return;
    }
    if (op?.kind === 'dnd') {
      const dropTarget = this.#insideEditor(op.lastEvent.x, op.lastEvent.y)
        ? this.getTargetAtClientPoint(op.lastEvent.x, op.lastEvent.y)
        : this.#clampedMouseTarget(op.lastEvent);
      this.#emitters.mouseDrop.fire(this.#mouseEventWithTarget(e, dropTarget));
      this.#dndDrop(e, dropTarget);
    }
    const target = inside
      ? this.getTargetAtClientPoint(e.x, e.y)
      : this.#clampedMouseTarget(e);
    this.#emitters.mouseUp.fire(this.#mouseEventWithTarget(e, target));
    // `DragAndDropController._onEditorMouseUp`.
    this.#dnd.mouseDown = false;
    this.updateOptions({ mouseStyle: 'text' });
    if (!inside) {
      this.#emitters.mouseLeave.fire({
        event: new EditorMouseEvent(
          new MouseEvent('mouseleave', { clientX: e.x, clientY: e.y, bubbles: true }),
          this.#root),
        target: null,
      });
    }
  }

  #positionFromPoint(x, y) {
    let pos = this.#rustView?.positionFromPoint(x, y);
    if (!pos) return null;
    // View-zone nodes are pointer-transparent, so resolve a zone
    // hit geometrically, as Monaco's mouse target does.
    if (pos.target !== 'contentViewZone' && pos.target !== 'gutterViewZone'
      && this.#viewZones.size) {
      const rect = this.#root.getBoundingClientRect();
      const contentY = y - rect.top + this.#scroller.scrollTop;
      const contentLeft = this.getLayoutInfo().contentLeft;
      for (const entry of this.#zoneLayout().entries) {
        if (!entry.record || entry.height <= 0) continue;
        const top = this.#zoneEntryTop(entry);
        if (contentY >= top && contentY < top + entry.height) {
          pos = {
            ...pos,
            target: x - rect.left < contentLeft
              ? 'gutterViewZone' : 'contentViewZone',
            viewZoneId: entry.record.id,
          };
          break;
        }
      }
    }
    if (pos.target === 'contentViewZone' || pos.target === 'gutterViewZone') {
      const record = this.#viewZones.get(pos.viewZoneId);
      const count = this.#core.getLineCount();
      const after = Math.max(0, Math.min(record?.afterLineNumber ?? 0, count));
      const before = after === 0
        ? new Position(1, 1)
        : new Position(after, record?.afterColumn
          ?? this.#core.getLineMaxColumn(after));
      const afterPosition = after >= count
        ? new Position(count, this.#core.getLineMaxColumn(count))
        : new Position(after + 1, 1);
      const result = new Position(afterPosition.lineNumber, afterPosition.column);
      result.target = pos.target;
      result.viewZoneId = pos.viewZoneId;
      result.positionBefore = before;
      result.positionAfter = afterPosition;
      result.afterLineNumber = after;
      return result;
    }
    const count = this.#core.getLineCount();
    let line = pos.lineNumber;
    if (pos.viewLine !== undefined && pos.target === 'contentEmpty') {
      line = this.#viewToModelLine(pos.viewLine);
    }
    const lineNumber = Math.min(count, Math.max(1, line));
    let column = Math.min(this.#core.getLineMaxColumn(lineNumber), Math.max(1, pos.column));
    // The view's caret hit test fails over the horizontal
    // scrollbar strip at the bottom edge, answering column 1;
    // Monaco's hit test is geometric there and keeps the column
    // under the mouse on the edge line.
    if (pos.target === 'contentEmpty' && column === 1 && this.#model
      && this.#insideEditor(x, y)
      && x - this.#root.getBoundingClientRect().left
        > this.getLayoutInfo().contentLeft
      && this.#scroller.scrollTop + y
        - this.#root.getBoundingClientRect().top
        < count * this.#lineHeight()) {
      column = Math.min(this.#mouseColumnAt(x),
        this.#core.getLineMaxColumn(lineNumber));
      if (column < this.#core.getLineMaxColumn(lineNumber)) {
        pos = { ...pos, target: 'contentText' };
      }
    }
    const result = new Position(lineNumber, column);
    result.target = pos.target;
    result.offsetX = pos.offsetX;
    result.marginKind = pos.marginKind;
    result.marginOffset = pos.marginOffset;
    result.glyphWidth = pos.glyphWidth;
    result.lineNumbersWidth = pos.lineNumbersWidth;
    result.marginWidth = pos.marginWidth;
    return result;
  }

  /** The code-action keybindings (`codeActionCommands.js`). */
  #codeActionKey(e) {
    const ctrlCmd = IS_MAC ? e.meta && !e.ctrl : e.ctrl && !e.meta;
    if (e.code === 'Period' && ctrlCmd && !e.shift && !e.alt) {
      return this.#runCodeActionCommand('editor.action.quickFix');
    }
    if (e.code === 'Period' && e.alt && !e.ctrl
      && (IS_MAC ? e.meta && !e.shift : e.shift && !e.meta)) {
      return this.#runCodeActionCommand('editor.action.autoFix');
    }
    if (e.code === 'KeyR' && e.shift && !e.alt
      && (IS_MAC ? e.ctrl && !e.meta : ctrlCmd)) {
      return this.#runCodeActionCommand('editor.action.refactor');
    }
    if (e.code === 'KeyO' && e.shift && e.alt && !e.ctrl && !e.meta) {
      return this.#runCodeActionCommand('editor.action.organizeImports');
    }
    return false;
  }

  /** The go-to keybindings (`goToCommands.js`,
   * `referencesController.js`, the quick outline). A command whose
   * provider precondition fails does not run and the key falls
   * through, as Monaco's keybinding service leaves it. */
  #gotoKey(e) {
    const ctrlCmd = IS_MAC ? e.meta && !e.ctrl : e.ctrl && !e.meta;
    const peek = this.#goto.peek ?? this.#previewOf?.#goto.peek;
    // Reference navigation while the peek widget is open (also
    // from the preview editor, whose keys reach its own handler).
    if (peek) {
      if (e.code === 'F4' && !ctrlCmd && !e.alt) {
        this.trigger('keyboard', e.shift ? 'goToPreviousReference' : 'goToNextReference');
        return true;
      }
      if (e.code === 'F12' && !ctrlCmd && !e.alt) {
        this.trigger('keyboard', e.shift ? 'goToPreviousReference' : 'goToNextReference');
        return true;
      }
      if (e.key === 'Escape' && !this.getOption('stablePeek')) {
        this.trigger('keyboard', 'closeReferenceSearch');
        return true;
      }
    }
    if (e.code === 'F12' && !e.alt) {
      if (ctrlCmd && e.shift) {
        if (this.#gotoSupported('implementation')) {
          this.trigger('keyboard', 'editor.action.peekImplementation');
          return true;
        }
        return false;
      }
      if (ctrlCmd) {
        // CtrlCmd+F12 is both Go to Implementations and (on the
        // web) Go to Definition; implementations win when their
        // provider exists.
        if (this.#gotoSupported('implementation')) {
          this.trigger('keyboard', 'editor.action.goToImplementation');
          return true;
        }
        if (this.#gotoSupported('definition')) {
          this.trigger('keyboard', 'editor.action.revealDefinition');
          return true;
        }
        return false;
      }
      if (e.shift) {
        if (this.#gotoSupported('references')) {
          this.trigger('keyboard', 'editor.action.goToReferences');
          return true;
        }
        return false;
      }
      if (this.#goto.symbolNav) {
        this.trigger('keyboard', 'editor.gotoNextSymbolFromResult');
        return true;
      }
      if (this.#gotoSupported('definition')) {
        this.trigger('keyboard', 'editor.action.revealDefinition');
        return true;
      }
      return false;
    }
    // Peek Definition: Alt+F12, CtrlCmd+Shift+F10 on Linux.
    if (IS_LINUX
      ? e.code === 'F10' && ctrlCmd && e.shift && !e.alt
      : e.code === 'F12' && e.alt && !ctrlCmd && !e.shift) {
      if (this.#gotoSupported('definition')) {
        this.trigger('keyboard', 'editor.action.peekDefinition');
        return true;
      }
      return false;
    }
    if (e.code === 'F1' && !ctrlCmd && !e.alt && !e.shift) {
      this.trigger('keyboard', 'editor.action.quickCommand');
      return true;
    }
    if (e.code === 'KeyG' && !e.shift && !e.alt
      && (IS_MAC ? e.ctrl && !e.meta : ctrlCmd)) {
      this.trigger('keyboard', 'editor.action.gotoLine');
      return true;
    }
    if (ctrlCmd && e.shift && !e.alt && e.code === 'KeyO') {
      if (this.#model && documentSymbolProviders.has(this.#model)) {
        this.trigger('keyboard', 'editor.action.quickOutline');
        return true;
      }
      return false;
    }
    if (e.key === 'Escape') {
      if (this.#goto.symbolNav) {
        this.#symbolNavCancel();
        return true;
      }
      if (this.#goto.message && !this.#goto.message.sticky) {
        this.#closeGotoMessage();
        return true;
      }
    }
    return false;
  }

  #onKeyDown(e) {
    this.#formatContributionsReady();
    if (e.composing) return false;
    if (this.#pasteDrop.postPaste || this.#pasteDrop.postDrop) {
      const typeId = this.#pasteDrop.postPaste ? 'pasteIntoEditor' : 'dropIntoEditor';
      if ((e.ctrl || e.meta) && !e.shift && !e.alt && e.code === 'Period') {
        this.#showPostEditSelector(typeId);
        return true;
      }
      if (e.key === 'Escape' && !e.ctrl && !e.meta && !e.alt) {
        this.#clearPostEditWidget(typeId);
        return true;
      }
    }
    if (this.#codeActions?.menu && this.#codeActionMenuKey(e)) return true;
    const mod = e.ctrl || e.meta;
    const shift = e.shift;
    // Folding keybindings: CtrlCmd+Shift+[ / ] (Alt on macOS), and the
    // CtrlCmd+K chords.
    if (this.#chordPending) {
      if (['Control', 'Meta', 'Shift', 'Alt'].includes(e.key)) return false;
      this.#chordPending = false;
      if (mod) {
        const id = {
          BracketLeft: 'editor.foldRecursively',
          BracketRight: 'editor.unfoldRecursively',
          KeyL: shift ? 'editor.toggleFoldRecursively' : 'editor.toggleFold',
          KeyI: 'editor.action.showHover',
          KeyF: 'editor.action.formatSelection',
          F12: 'editor.action.revealDefinitionAside',
          F2: 'togglePeekWidgetFocus',
          Slash: 'editor.foldAllBlockComments',
          Digit8: 'editor.foldAllMarkerRegions',
          Digit9: 'editor.unfoldAllMarkerRegions',
          Minus: 'editor.foldAllExcept',
          Equal: 'editor.unfoldAllExcept',
          Digit0: 'editor.foldAll',
          KeyJ: 'editor.unfoldAll',
          Comma: 'editor.createFoldingRangeFromSelection',
          Period: 'editor.removeManualFoldingRanges',
          KeyC: 'editor.action.addCommentLine',
          KeyU: 'editor.action.removeCommentLine',
          Digit1: 'editor.foldLevel1', Digit2: 'editor.foldLevel2',
          Digit3: 'editor.foldLevel3', Digit4: 'editor.foldLevel4',
          Digit5: 'editor.foldLevel5', Digit6: 'editor.foldLevel6',
          Digit7: 'editor.foldLevel7',
        }[e.code];
        if (id) { this.trigger('keyboard', id); return true; }
      }
    }
    if (mod && !shift && !e.alt && e.code === 'KeyK') {
      this.#chordPending = true;
      return true;
    }
    if (mod && (IS_MAC ? e.alt && !shift : shift && !e.alt)
      && (e.code === 'BracketLeft' || e.code === 'BracketRight')) {
      this.trigger('keyboard', e.code === 'BracketLeft' ? 'editor.fold' : 'editor.unfold');
      return true;
    }
    // Registered commands / keybindings first.
    const binding = keybindingFor(e);
    if (binding && this.#commands?.has(binding.command)) {
      this.#commands.get(binding.command)(this, ...(binding.commandArgs ? [binding.commandArgs] : []));
      return true;
    }
    if (binding && (hasCommand(binding.command) || this.#actions.has(binding.command))) {
      void this.#executeCommand(binding.command,
        binding.commandArgs !== undefined ? [binding.commandArgs] : []);
      return true;
    }
    if (this.#codeActionKey(e)) return true;
    if (this.#gotoKey(e)) return true;
    if (e.code === 'F2' && !e.alt) {
      if (mod && shift) { this.trigger('keyboard', 'editor.action.linkedEditing'); return true; }
      if (!mod && !shift) { this.trigger('keyboard', 'editor.action.rename'); return true; }
    }
    if (e.code === 'F7' && !mod && !e.alt && this.#wordHighlight.decorationIds.length) {
      this.trigger('keyboard', shift
        ? 'editor.action.wordHighlight.prev' : 'editor.action.wordHighlight.next');
      return true;
    }
    if (this.#miscKey(e)) return true;
    if (this.#parameterHintsKey(e)) return true;
    if (this.#inlineKey(e)) return true;
    if (this.#suggestKey(e)) return true;
    if (this.#snippet && !mod && !e.alt) {
      if (e.key === 'Tab' && shift && this.#suggest.widgetState === 'details') {
        if (this.#snippetMove(-1)) return true;
      }
      if (e.key === 'Tab' && !shift && this.#suggest.widgetState === 'hidden') {
        if (this.#snippetMove(1)) return true;
      }
      if (e.key === 'Escape' && this.#suggest.widgetState === 'hidden') {
        this.#snippetCancel(false);
        return true;
      }
    }
    if (this.#findEditorKey(e)) return true;
    if (IS_LINUX && mod && shift && !e.alt && e.code === 'KeyI') {
      if (this.#formatSupported('editor.action.formatDocument')) {
        this.trigger('keyboard', 'editor.action.formatDocument');
        return true;
      }
      return false;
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
    if (!IS_LINUX && e.alt && !mod && shift && e.code === 'KeyF') {
      if (this.#formatSupported('editor.action.formatDocument')) {
        this.trigger('keyboard', 'editor.action.formatDocument');
        return true;
      }
      return false;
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
        this.#formatTyped('\n');
        return true;
      case 'Tab':
        if (!this.#options.readOnly) {
          this.#run(() => (shift ? this.#core.outdent() : this.#core.tab()), shift ? 'outdent' : 'tab');
          this.#inlineTriggerAutomatic();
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
        if (this.#linked.visible) {
          this.#linkedClearRanges();
          return true;
        }
        if (this.#codeActions?.message) {
          this.#closeCodeActionMessage();
          return true;
        }
        this.trigger('keyboard', 'cancelSelection');
        return true;
      default:
        return false;
    }
  }

  #onInput(text) {
    if (this.#composedLength !== null) return undefined;
    if (text && this.#options.readOnly) {
      this.#emitters.attemptReadOnlyEdit.fire();
      // As above: `onDidType` still fires read-only.
      this.#formatTyped(text);
      return undefined;
    }
    if (text) {
      this.#captureOvertyping();
      this.#suggestWillType(text);
      this.#run(() => this.#core.typeKeyboard(text), 'keyboard');
      this.#suggestTyped(text);
      this.#formatTyped(text);
      this.#parameterHintsTyped(text);
      this.#inlineTriggerAutomatic();
    }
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
    if (this.#suggest?.state !== 'idle') this.#suggestNewContext();
    else this.#suggestScheduleQuick();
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
    const copyMetadata = this.#pasteAsEnabled() ? JSON.stringify({
      defaultPastePayload: {
        multicursorText: copied.multicursorText ?? null,
        pasteOnNewLine: !!copied.isFromEmptySelection,
        isBlock: !!copied.isBlock,
        mode: null,
      },
    }) : '';
    return { text, html, metadata: JSON.stringify(metadata), copyMetadata };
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

  // -- dropOrPasteInto (`copyPasteController.js`,
  // `dropIntoEditorController.js`, `postEditWidget.js`) --

  #pasteAsEnabled() {
    return this.getOption('pasteAs')?.enabled !== false;
  }

  #providerMatchesPreference(provider, preference) {
    if ('only' in preference) return kindContains(preference.only, provider.kind);
    if ('preferences' in preference) {
      return preference.preferences.some((kind) => kindContains(kind, provider.kind));
    }
    return provider.id === preference.providerId;
  }

  #pasteEdits(providers, data, triggerKind, only) {
    const edits = [];
    for (const provider of providers) {
      const edit = provider.getEdit(data, triggerKind, only);
      if (edit && (!only || kindContains(only, edit.kind))) {
        edits.push({ ...edit, provider });
      }
    }
    return sortEditsByYieldTo(edits);
  }

  #showPasteAsNoEditMessage(preference) {
    const kindLabel = 'only' in preference
      ? preference.only
      : 'preferences' in preference
        ? (preference.preferences.length
          ? preference.preferences.join(', ') : 'empty')
        : preference.providerId;
    const selection = this.getSelection();
    if (selection) {
      this.#showMessage(
        `No paste edits for '${kindLabel}' found`,
        { lineNumber: selection.startLineNumber, column: selection.startColumn });
    }
  }

  /** The combined workspace edit of `createCombinedWorkspaceEdit`:
   * the insert text at each range, one undo stop, cursor after. */
  #applyPasteDropEdit(ranges, edit) {
    const model = this.#model;
    if (!model || edit.insertText === '') return false;
    // Monaco's combined edit is a snippet edit
    // (`SnippetParser.escape(insertText) + '$0'`, insertAsSnippet),
    // and the standalone bulk-edit service applies snippet edits
    // literally, `$0` included — the oracle inserts it verbatim.
    const insertText = edit.insertText.replace(/\$|}|\\/g, '\\$&') + '$0';
    const tracking = model.deltaDecorations([], [{
      range: ranges[0],
      options: { description: 'paste-line-suffix', stickiness: 0 },
    }]);
    this.focus();
    const offsets = ranges.map((range) => model.getOffsetAt({
      lineNumber: range.startLineNumber, column: range.startColumn,
    }));
    const removed = ranges.map((range, i) => model.getOffsetAt({
      lineNumber: range.endLineNumber, column: range.endColumn,
    }) - offsets[i]);
    model.pushStackElement();
    const applied = this.executeEdits('paste', ranges.map((range) => ({
      range, text: insertText, forceMoveMarkers: true,
    })), () => {
      let delta = 0;
      return ranges.map((range, i) => {
        const end = model.getPositionAt(offsets[i] + delta + insertText.length);
        delta += insertText.length - removed[i];
        return new Selection(end.lineNumber, end.column, end.lineNumber, end.column);
      });
    });
    model.pushStackElement();
    const editRange = model.getDecorationRange(tracking[0]);
    model.deltaDecorations(tracking, []);
    return applied ? (editRange ?? ranges[0]) : false;
  }

  #clearPostEditWidget(typeId) {
    const key = typeId === 'pasteIntoEditor' ? 'postPaste' : 'postDrop';
    const state = this.#pasteDrop[key];
    if (!state) return;
    this.#pasteDrop[key] = null;
    state.dispose();
    setContextValue(
      typeId === 'pasteIntoEditor' ? 'pasteWidgetVisible' : 'dropWidgetVisible',
      false);
    if (this.#pasteDrop.selector?.typeId === typeId) this.#hidePostEditSelector();
  }

  /** `PostEditWidgetManager.applyEditAndShowIfNeeded`. */
  #applyEditAndShowIfNeeded(typeId, ranges, edits, activeIndex, canShowWidget) {
    const edit = edits[activeIndex];
    if (!edit || !ranges.length || !this.#model) return false;
    const editRange = this.#applyPasteDropEdit(ranges, edit);
    if (!editRange) return false;
    if (canShowWidget && edits.length > 1) {
      this.#showPostEditWidget(typeId, editRange, ranges, edits, activeIndex, canShowWidget);
    }
    return true;
  }

  #showPostEditWidget(typeId, range, ranges, edits, activeIndex, canShowWidget) {
    this.#clearPostEditWidget(typeId);
    const node = document.createElement('div');
    node.className = 'post-edit-widget';
    const button = document.createElement('a');
    button.className = 'monaco-button';
    button.setAttribute('role', 'button');
    const label = typeId === 'pasteIntoEditor'
      ? 'Show paste options...' : 'Show drop options...';
    button.title = `${label} (${IS_MAC ? '⌘.' : 'Ctrl+.'})`;
    const icon = document.createElement('span');
    icon.className = 'codicon codicon-insert';
    button.append(icon);
    node.append(button);
    const widget = {
      getId: () => `editor.widget.postEditWidget.${typeId}`,
      getDomNode: () => node,
      getPosition: () => ({
        position: { lineNumber: range.endLineNumber, column: range.endColumn },
        preference: [2],
      }),
      allowEditorOverflow: true,
      suppressMouseDown: true,
    };
    node.addEventListener('click', () => this.#showPostEditSelector(typeId));
    const key = typeId === 'pasteIntoEditor' ? 'postPaste' : 'postDrop';
    const subscriptions = [
      this.onDidChangeCursorPosition(() => this.#clearPostEditWidget(typeId)),
      this.onDidChangeModelContent(() => this.#clearPostEditWidget(typeId)),
      this.onDidChangeModel(() => this.#clearPostEditWidget(typeId)),
    ];
    this.#pasteDrop[key] = {
      edits, activeIndex, ranges, canShowWidget, widget,
      dispose: () => {
        for (const sub of subscriptions) sub.dispose();
        this.removeContentWidget(widget);
      },
    };
    setContextValue(
      typeId === 'pasteIntoEditor' ? 'pasteWidgetVisible' : 'dropWidgetVisible',
      true);
    this.addContentWidget(widget);
    this.layoutContentWidget(widget);
  }

  #hidePostEditSelector() {
    this.#pasteDrop.selector?.node.remove();
    this.#pasteDrop.selector = null;
  }

  /** The action-widget selector over the post-edit edits. With
   * only the default providers standalone, no paste or drop
   * yields more than one edit (the HTML provider yields to plain
   * text and only runs for paste-as; relative paths need a
   * workspace), so the widget and selector are not reachable
   * through the public API; they are Monaco's for when they are. */
  #showPostEditSelector(typeId) {
    const key = typeId === 'pasteIntoEditor' ? 'postPaste' : 'postDrop';
    const state = this.#pasteDrop[key];
    if (!state) return;
    this.#hidePostEditSelector();
    const node = document.createElement('div');
    node.className = 'action-widget';
    state.edits.forEach((edit, i) => {
      const row = document.createElement('div');
      row.className = 'monaco-list-row';
      const check = document.createElement('span');
      check.className = `codicon codicon-${i === state.activeIndex ? 'check' : 'blank'}`;
      const label = document.createElement('span');
      label.textContent = edit.title;
      row.append(check, label);
      row.addEventListener('click', () => {
        this.#hidePostEditSelector();
        if (i === state.activeIndex) return;
        const { ranges, edits, canShowWidget } = state;
        this.#clearPostEditWidget(typeId);
        this.#model?.undo();
        this.#applyEditAndShowIfNeeded(typeId, ranges, edits, i, canShowWidget);
        this.focus();
      });
      node.append(row);
    });
    const buttonRect = state.widget.getDomNode().getBoundingClientRect();
    const rootRect = this.#root.getBoundingClientRect();
    node.style.position = 'absolute';
    node.style.left = `${buttonRect.right - rootRect.left}px`;
    node.style.top = `${buttonRect.bottom - rootRect.top}px`;
    node.style.zIndex = '100';
    this.#root.append(node);
    this.#pasteDrop.selector = { typeId, node };
  }

  /** `CopyPasteController.handlePaste` over the default providers. */
  #onPaste(event) {
    if (!this.#model) return undefined;
    const data = dataTransferOf(event);
    data.types = data.types.filter((t) => t !== 'application/vnd.code.copymetadata');
    const selections = this.getSelections();
    if (!selections?.length) return undefined;
    let metadata = null;
    try { metadata = JSON.parse(event.copyMetadata); } catch { /* not ours */ }
    if (!metadata?.defaultPastePayload) {
      let legacy = null;
      try { legacy = JSON.parse(event.metadata); } catch { /* not from an editor */ }
      if (!legacy && lastCopy?.text === event.text) legacy = lastCopy.metadata;
      if (legacy) {
        metadata = {
          defaultPastePayload: {
            mode: legacy.mode ?? null,
            multicursorText: legacy.multicursorText ?? null,
            pasteOnNewLine: !!legacy.isFromEmptySelection,
            isBlock: !!legacy.isBlock,
          },
        };
      }
    }
    const defaultPaste = () => {
      const payload = metadata?.defaultPastePayload;
      this.#paste({
        text: data.get('text/plain') ?? '',
        pasteOnNewLine: payload?.pasteOnNewLine ?? false,
        multicursorText: payload?.multicursorText ?? null,
        isBlock: !!payload?.isBlock,
        mode: null,
      }, 'keyboard');
    };
    if (!this.hasTextFocus() || this.#options.readOnly
      || (!this.#pasteAsEnabled() && !this.#pasteDrop.pasteAsContext)) {
      defaultPaste();
      return undefined;
    }
    const preference = this.#pasteDrop.pasteAsContext?.preferred;
    const potential = [...data.types, 'text/uri-list'];
    const providers = pasteDropProviders.filter((provider) => {
      if (preference && !this.#providerMatchesPreference(provider, preference)) {
        return false;
      }
      return provider.pasteMimeTypes.some((type) => potential.includes(type));
    });
    if (!providers.length) {
      if (preference) this.#showPasteAsNoEditMessage(preference);
      else defaultPaste();
      return undefined;
    }
    if (this.#pasteDrop.pasteAsContext) {
      void this.#showPasteAsPick(preference, providers, data, selections);
      return undefined;
    }
    const supported = providers.filter((provider) =>
      provider.pasteMimeTypes.some((type) => data.has(type)));
    const operation = (async () => {
      if (!supported.length
        || (supported.length === 1 && supported[0].id === 'text')) {
        defaultPaste();
        return true;
      }
      const edits = this.#pasteEdits(supported, data, 'automatic', undefined);
      if (edits.length === 1 && edits[0].provider.id === 'text') {
        defaultPaste();
        return true;
      }
      if (edits.length) {
        const canShowWidget = this.getOption('pasteAs')?.showPasteSelector === 'afterPaste';
        return this.#applyEditAndShowIfNeeded(
          'pasteIntoEditor', selections, edits, 0, canShowWidget);
      }
      defaultPaste();
      return true;
    })();
    const end = selections[0].getEndPosition();
    void this.#inlineProgressManager('pasteIntoEditor').showWhile(
      end, 'Running paste handlers. Click to cancel and do basic paste',
      operation, { cancel: () => defaultPaste() });
    return undefined;
  }

  async #showPasteAsPick(preference, providers, data, selections) {
    const supported = providers.filter((provider) =>
      provider.pasteMimeTypes.some((type) => data.has(type))
      && (!preference || this.#providerMatchesPreference(provider, preference)));
    const only = preference && 'only' in preference ? preference.only : undefined;
    let edits = this.#pasteEdits(supported, data, 'pasteAs', only);
    if (preference) {
      edits = edits.filter((edit) => {
        if ('only' in preference) return kindContains(preference.only, edit.kind);
        if ('preferences' in preference) {
          return preference.preferences.some((kind) => kindContains(kind, edit.kind));
        }
        return preference.providerId === edit.provider.id;
      });
    }
    if (!edits.length) {
      if (preference) this.#showPasteAsNoEditMessage(preference);
      return false;
    }
    let picked = preference ? edits[0] : undefined;
    if (!picked) {
      picked = await new Promise((resolve) => {
        this.#quickPick(edits.map((edit) => ({
          label: edit.title, description: edit.kind, edit,
        })), {
          placeholder: 'Select Paste Action',
          onAccept: (item) => resolve(item.edit),
          onHide: () => resolve(undefined),
        });
      });
    }
    if (!picked) return false;
    return !!this.#applyPasteDropEdit(selections, picked);
  }

  /** `CopyPasteController.pasteAs`: on the web the clipboard paste
   * action reads text only and triggers the paste handler
   * directly, so no pick shows; a real paste event (Ctrl+V) is
   * what runs the providers above. */
  async #pasteAs(preference) {
    this.focus();
    this.#pasteDrop.pasteAsContext = { preferred: preference };
    try {
      let text = '';
      try { text = await navigator.clipboard.readText(); } catch { return; }
      if (text !== '') {
        const metadata = lastCopy?.text === text ? lastCopy.metadata : null;
        this.#paste({
          text,
          pasteOnNewLine: this.#options.emptySelectionClipboard !== false
            && !!metadata?.isFromEmptySelection,
          multicursorText: metadata?.multicursorText ?? null,
          isBlock: !!metadata?.isBlock,
          mode: metadata?.mode ?? null,
        }, 'keyboard');
      }
    } finally {
      this.#pasteDrop.pasteAsContext = null;
    }
  }

  /** `DropIntoEditorController.onDropIntoEditor`. */
  #onDrop(event) {
    const position = this.#positionFromPoint(event.x, event.y);
    if (!position || !this.#model) return true;
    this.focus();
    this.setPosition(position);
    const data = dataTransferOf(event);
    if (!data.types.length) return true;
    const operation = (async () => {
      const providers = pasteDropProviders.filter((provider) =>
        provider.dropMimeTypes?.some((type) => data.has(type)));
      const edits = sortEditsByYieldTo(providers.flatMap((provider) => {
        const edit = provider.getEdit(data, 'automatic', undefined);
        return edit ? [{ ...edit, provider }] : [];
      }));
      if (edits.length) {
        const canShowWidget = this.getOption('dropIntoEditor')?.showDropSelector === 'afterDrop';
        this.#applyEditAndShowIfNeeded(
          'dropIntoEditor',
          [new Range(position.lineNumber, position.column,
            position.lineNumber, position.column)],
          edits, 0, canShowWidget);
      }
    })();
    void this.#inlineProgressManager('dropIntoEditor').showWhile(
      position, 'Running drop handlers. Click to cancel',
      operation, { cancel: () => {} });
    return true;
  }

}

/**
 * Creates an editor inside `container`. Mirrors `monaco.editor.create`, but
 * requires `ready()` to have resolved first, because WebAssembly loads asynchronously.
 */
export function create(container, options, overrideServices) {
  initializeServices(overrideServices);
  return new StandaloneEditor(container, options, overrideServices);
}

function createDiffEditorWithOverride(domElement, options, override) {
  initializeServices(override);
  return createDiffEditor(domElement, options, override);
}

function createMultiFileDiffEditorWithOverride(domElement, override) {
  initializeServices(override);
  return createMultiFileDiffEditor(domElement, override);
}

// The diff editor's inner editors are ordinary standalone editors.
// Its hide-unchanged breadcrumbs read the outline model of the
// modified model (`diffEditorBreadcrumbs` over
// `documentSymbols/outlineModel`): the ordered document-symbol
// providers are asked, errors count as empty groups, and the
// flattened symbols are cached by model version.
const breadcrumbOutlineCache = new Map();
function symbolSync(symbol) {
  return {
    name: symbol.name,
    detail: symbol.detail ?? '',
    kind: symbol.kind,
    tags: symbol.tags ?? [],
    containerName: symbol.containerName ?? '',
    range: symbol.range,
    selectionRange: symbol.selectionRange,
    children: (symbol.children ?? []).map(symbolSync),
  };
}
async function outlineSymbols(model) {
  const key = model.uri.toString();
  const cached = breadcrumbOutlineCache.get(key);
  if (cached && cached.versionId === model.getVersionId()) {
    return cached.symbols;
  }
  const token = new CancellationTokenSource().token;
  const groups = [];
  for (const provider of documentSymbolProviders.ordered(model)) {
    let symbols = [];
    try {
      symbols = await provider.provideDocumentSymbols(model, token) ?? [];
    } catch (error) {
      setTimeout(() => { throw error; });
    }
    groups.push({
      displayName: provider.displayName ?? null,
      symbols: symbols.map(symbolSync),
    });
  }
  const symbols = gotoOutlineModel(groups).flat;
  breadcrumbOutlineCache.set(key, {
    versionId: model.getVersionId(), symbols,
  });
  return symbols;
}
initDiffEditor(
  (container, options) => new StandaloneEditor(container, options),
  {
    symbols: outlineSymbols,
    icon: (kind) => gotoSymbolKindInfo(kind).icon,
    onDidChange: (listener) => documentSymbolProviders.onDidChange(listener),
  });

// `structuralDiff`: the internal `_executeStructuralDiffProvider`
// command. No public registration for structural-diff providers
// exists standalone, so with two model URIs it answers undefined;
// anything else fails Monaco's `assertType(URI.isUri(...))`, and a
// URI with no model fails the model-reference lookup. Through
// `trigger` the payload is a single argument, so it always throws
// there; spread arguments (a code-action command) reach the model
// lookup.
registerCommandService(
  '_executeStructuralDiffProvider',
  async (accessor, originalResource, modifiedResource) => {
    if (!URI.isUri(originalResource) || !URI.isUri(modifiedResource)) {
      throw new Error('Unexpected type');
    }
    if (!modelService.getModel(originalResource)
      || !modelService.getModel(modifiedResource)) {
      throw new Error('Model not found');
    }
    return undefined;
  });

/** A `monaco`-shaped namespace, so `import { monaco } from './rustaco.js'` reads like Monaco. */
export const monaco = {
  editor: {
    create,
    getEditors: () => { initializeServices({}); return [...editors]; },
    onDidCreateEditor: (listener) => {
      initializeServices({});
      return editorAdded.event((editor) => listener(editor));
    },
    // Monaco's model/theme APIs touch `StandaloneServices.get`,
    // which initializes the services (locking out later overrides).
    createModel: (value, language, uri) => {
      initializeServices({});
      return modelApi.createModel(value, language, uri);
    },
    setModelLanguage: (model, languageId) => {
      initializeServices({});
      return modelApi.setModelLanguage(model, languageId);
    },
    getModel: (uri) => { initializeServices({}); return modelApi.getModel(uri); },
    getModels: () => { initializeServices({}); return modelApi.getModels(); },
    onDidCreateModel: (listener) => {
      initializeServices({});
      return modelApi.onDidCreateModel(listener);
    },
    onWillDisposeModel: (listener) => {
      initializeServices({});
      return modelApi.onWillDisposeModel(listener);
    },
    onDidChangeModelLanguage: (listener) => {
      initializeServices({});
      return modelApi.onDidChangeModelLanguage(listener);
    },
    setModelMarkers: (model, owner, markers) => {
      initializeServices({});
      return modelApi.setModelMarkers(model, owner, markers);
    },
    removeAllMarkers: (owner) => {
      initializeServices({});
      return modelApi.removeAllMarkers(owner);
    },
    getModelMarkers: (filter) => {
      initializeServices({});
      return modelApi.getModelMarkers(filter);
    },
    onDidChangeMarkers: (listener) => {
      initializeServices({});
      return modelApi.onDidChangeMarkers(listener);
    },
    defineTheme: (themeName, themeData) => {
      initializeServices({});
      return defineTheme(themeName, themeData);
    },
    setTheme: (themeName) => {
      initializeServices({});
      return setTheme(themeName);
    },
    remeasureFonts: () => { for (const editor of editors) editor.render(true); },
    addCommand: (descriptor) => registerCommandService(descriptor.id, descriptor),
    addEditorAction: (descriptor) => { globalActions.push(descriptor); for (const editor of editors) editor.addAction(descriptor); return { dispose: () => { const i = globalActions.indexOf(descriptor); if (i >= 0) globalActions.splice(i, 1); } }; },
    addKeybindingRule: (rule) => addKeybindingRuleService(rule),
    addKeybindingRules: (rules) => addKeybindingRulesService(rules),
    registerCommand: (id, handler) => registerCommandService(id, handler),
    registerLinkOpener: (opener) => { linkOpeners.push(opener); return { dispose: () => { const i = linkOpeners.indexOf(opener); if (i >= 0) linkOpeners.splice(i, 1); } }; },
    registerEditorOpener: (opener) => { editorOpeners.push(opener); return { dispose: () => { const i = editorOpeners.indexOf(opener); if (i >= 0) editorOpeners.splice(i, 1); } }; },
    createDiffEditor: createDiffEditorWithOverride,
    createMultiFileDiffEditor: createMultiFileDiffEditorWithOverride,
    getDiffEditors,
    onDidCreateDiffEditor,
    createWebWorker,
    EditorOption,
    EditorOptions,
    EditorZoom,
    FontInfo,
    BareFontInfo,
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
    tokenize: (text, languageId) => {
      // Monaco asks the factory to resolve but does not wait for it.
      queueFactory(String(languageId));
      try {
        return monarchTokenize(String(languageId), String(text))
          .map((line) => line.map((t) => new Token(t.offset, t.type, t.language)));
      } finally {
        drainLanguageEvents();
      }
    },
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
  languages: {
    register: registerLanguageApi,
    getLanguages,
    getEncodedLanguageId,
    score: languageScoreApi,
    onLanguage,
    onLanguageEncountered,
    setLanguageConfiguration,
    setColorMap,
    registerTokensProviderFactory,
    setTokensProvider,
    setMonarchTokensProvider,
    IndentAction: enums.IndentAction,
    registerFoldingRangeProvider,
    FoldingRangeKind,
    registerCompletionItemProvider,
    registerInlineCompletionsProvider,
    registerSelectionRangeProvider: (selector, provider) =>
      selectionRangeProviders.register(selector, provider),
    InlineCompletionTriggerKind: enums.InlineCompletionTriggerKind,
    InlineCompletionHintStyle: enums.InlineCompletionHintStyle,
    InlineCompletionEndOfLifeReasonKind: enums.InlineCompletionEndOfLifeReasonKind,
    PartialAcceptTriggerKind: enums.PartialAcceptTriggerKind,
    SelectedSuggestionInfo,
    EditDeltaInfo,
    registerHoverProvider,
    HoverVerbosityAction,
    registerCodeActionProvider,
    CodeActionTriggerType: enums.CodeActionTriggerType,
    registerRenameProvider: (selector, provider) => renameProviders.register(selector, provider),
    registerNewSymbolNameProvider: (selector, provider) => newSymbolNameProviders.register(selector, provider),
    NewSymbolNameTag: enums.NewSymbolNameTag,
    NewSymbolNameTriggerKind: enums.NewSymbolNameTriggerKind,
    registerDocumentHighlightProvider: (selector, provider) => documentHighlightProviders.register(selector, provider),
    DocumentHighlightKind: enums.DocumentHighlightKind,
    registerLinkedEditingRangeProvider: (selector, provider) => linkedEditingProviders.register(selector, provider),
    registerDocumentFormattingEditProvider: (selector, provider) => documentFormattingProviders.register(selector, provider),
    registerDocumentRangeFormattingEditProvider: (selector, provider) => documentRangeFormattingProviders.register(selector, provider),
    registerOnTypeFormattingEditProvider: (selector, provider) => onTypeFormattingProviders.register(selector, provider),
    registerDefinitionProvider: (selector, provider) => definitionProviders.register(selector, provider),
    registerDeclarationProvider: (selector, provider) => declarationProviders.register(selector, provider),
    registerTypeDefinitionProvider: (selector, provider) => typeDefinitionProviders.register(selector, provider),
    registerImplementationProvider: (selector, provider) => implementationProviders.register(selector, provider),
    registerReferenceProvider: (selector, provider) => referenceProviders.register(selector, provider),
    registerDocumentSymbolProvider: (selector, provider) => documentSymbolProviders.register(selector, provider),
    registerSignatureHelpProvider: (selector, provider) => signatureHelpProviders.register(selector, provider),
    SignatureHelpTriggerKind: enums.SignatureHelpTriggerKind,
    registerInlayHintsProvider: (selector, provider) => inlayHintsProviders.register(selector, provider),
    InlayHintKind: enums.InlayHintKind,
    registerCodeLensProvider: (selector, provider) => codeLensProviders.register(selector, provider),
    registerLinkProvider: (selector, provider) => linkProviders.register(selector, provider),
    registerColorProvider: (selector, provider) => colorProviders.register(selector, provider),
    registerDocumentSemanticTokensProvider: (selector, provider) =>
      documentSemanticTokensProviders.register(selector, provider),
    registerDocumentRangeSemanticTokensProvider: (selector, provider) =>
      documentRangeSemanticTokensProviders.register(selector, provider),
    SymbolKind: enums.SymbolKind,
    SymbolTag: enums.SymbolTag,
    CompletionItemKind: enums.CompletionItemKind,
    CompletionItemTag: enums.CompletionItemTag,
    CompletionItemInsertTextRule: enums.CompletionItemInsertTextRule,
    CompletionTriggerKind: enums.CompletionTriggerKind,
    css: cssLanguage,
    html: htmlLanguage,
    json: jsonLanguage,
    typescript: typescriptLanguage,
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
  css: cssLanguage,
  html: htmlLanguage,
  json: jsonLanguage,
  typescript: typescriptLanguage,
};

// Mode setup for the bundled languages: providers backed by the
// pinned workers register on first language encounter, as
// Monaco's do (web/language-providers.js).
initLanguageProviders(monaco.languages);

// `MonacoEnvironment.globalAPI`: define the global `monaco` symbol,
// as Monaco's editor.api.js does when the host asks for it.
if (globalThis.MonacoEnvironment?.globalAPI) {
  globalThis.monaco = monaco;
}
