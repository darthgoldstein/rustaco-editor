// The diff editor (`createDiffEditor`, `createMultiFileDiffEditor`),
// Monaco 0.58.0's `DiffEditorWidget` and friends ported to plain JS
// glue around two Rustaco editors. The diff computation itself is the
// pinned Monaco code vendored unchanged in `web/pinned/` (legacy,
// default, and the external `@vscode/diff` engine), loaded lazily on
// first use the way Monaco loads it in the editor worker; everything
// observable here — DOM structure and classes, layout arithmetic,
// decorations, view zones, events — follows the Monaco sources
// (`editor/browser/widget/diffEditor/*`).
//
// Recorded gaps (docs/PORT_PLAN.md): diff-editor breadcrumbs need the
// document-symbol outline model, structural diff needs its provider
// registry, and the multi-file editor's model-setting API is an
// extension (Monaco's standalone wrapper exposes none).

import { Emitter } from './events.js';
import { Position, Range } from './types.js';
import { applyThemeOptions, onDidChangeTheme, registerEditorContainer, themeColor } from './theme.js';

// The inner-editor factory, injected by `web/rustaco.js` to avoid a
// circular import: `(container, options) => StandaloneEditor`.
let createInnerEditor = null;
export function initDiffEditor(factory) {
  createInnerEditor = factory;
}

// ---------------------------------------------------------------------
// Pinned diff computation, loaded on first use.

let pinnedPromise = null;
let pinned = null;
function loadPinned() {
  pinnedPromise ??= Promise.all([
    import('./pinned/vs/editor/common/diff/linesDiffComputers.js'),
    import('./pinned/vs/editor/common/diff/linesDiffWithFallback.js'),
    import('./pinned/vs/editor/common/diff/rangeMapping.js'),
    import('./pinned/vs/editor/common/core/ranges/lineRange.js'),
    import('./pinned/vs/editor/common/core/range.js'),
  ]).then(([computers, fallback, rangeMapping, lineRange, range]) => {
    pinned = {
      computers: computers.linesDiffComputers,
      resolveWithFallback: fallback.resolveLinesDiffComputerWithFallback,
      DetailedLineRangeMapping: rangeMapping.DetailedLineRangeMapping,
      LineRangeMapping: rangeMapping.LineRangeMapping,
      RangeMapping: rangeMapping.RangeMapping,
      LineRange: lineRange.LineRange,
      LineRangeSet: lineRange.LineRangeSet,
      PinnedRange: range.Range,
    };
    return pinned;
  });
  return pinnedPromise;
}

function resolveComputer(algorithm) {
  const c = pinned.computers;
  switch (algorithm) {
    case 'legacy': return c.getLegacy();
    case 'advanced-external': return c.getAdvancedExternal();
    case 'advanced-wasm': return c.getAdvancedWasm();
    default: return c.getDefault();
  }
}

// ---------------------------------------------------------------------
// Options (`diffEditorOptions.js`, `editor/common/config/diffEditor.js`).

export const diffEditorDefaultOptions = {
  enableSplitViewResizing: true,
  splitViewDefaultRatio: 0.5,
  renderSideBySide: true,
  renderMarginRevertIcon: true,
  renderGutterMenu: true,
  maxComputationTime: 5000,
  maxFileSize: 50,
  ignoreTrimWhitespace: true,
  renderIndicators: true,
  originalEditable: false,
  diffCodeLens: false,
  renderOverviewRuler: true,
  diffWordWrap: 'inherit',
  diffAlgorithm: 'advanced',
  accessibilityVerbose: false,
  experimental: {
    showMoves: false,
    showEmptyDecorations: true,
    useTrueInlineView: false,
  },
  hideUnchangedRegions: {
    enabled: false,
    contextLineCount: 3,
    minimumLineCount: 3,
    revealLineCount: 20,
  },
  isInEmbeddedEditor: false,
  onlyShowAccessibleDiffViewer: false,
  renderSideBySideInlineBreakpoint: 900,
  useInlineViewWhenSpaceIsLimited: true,
  compactMode: false,
  hideOriginalLineNumbers: false,
};

function booleanOption(value, defaultValue) {
  if (typeof value === 'undefined') return defaultValue;
  if (value === 'false') return false;
  return Boolean(value);
}
function clampedInt(value, defaultValue, minimum, maximum) {
  if (typeof value === 'string') value = parseInt(value, 10);
  if (typeof value !== 'number' || Number.isNaN(value)) return defaultValue;
  return Math.min(maximum, Math.max(minimum, value)) | 0;
}
function clampedFloat(value, defaultValue, minimum, maximum) {
  if (typeof value === 'undefined') return defaultValue;
  const r = typeof value === 'number' && !Number.isNaN(value) ? value : defaultValue;
  return Math.min(maximum, Math.max(minimum, r));
}
function stringSet(value, defaultValue, allowedValues, renamedValues) {
  if (typeof value !== 'string') return defaultValue;
  if (renamedValues && value in renamedValues) return renamedValues[value];
  return allowedValues.includes(value) ? value : defaultValue;
}

function validateDiffEditorOptions(options, defaults) {
  const MAX = 1073741824;
  return {
    enableSplitViewResizing: booleanOption(options.enableSplitViewResizing, defaults.enableSplitViewResizing),
    splitViewDefaultRatio: clampedFloat(options.splitViewDefaultRatio, 0.5, 0.1, 0.9),
    renderSideBySide: booleanOption(options.renderSideBySide, defaults.renderSideBySide),
    renderMarginRevertIcon: booleanOption(options.renderMarginRevertIcon, defaults.renderMarginRevertIcon),
    maxComputationTime: clampedInt(options.maxComputationTime, defaults.maxComputationTime, 0, MAX),
    maxFileSize: clampedInt(options.maxFileSize, defaults.maxFileSize, 0, MAX),
    ignoreTrimWhitespace: booleanOption(options.ignoreTrimWhitespace, defaults.ignoreTrimWhitespace),
    renderIndicators: booleanOption(options.renderIndicators, defaults.renderIndicators),
    originalEditable: booleanOption(options.originalEditable, defaults.originalEditable),
    diffCodeLens: booleanOption(options.diffCodeLens, defaults.diffCodeLens),
    renderOverviewRuler: booleanOption(options.renderOverviewRuler, defaults.renderOverviewRuler),
    diffWordWrap: stringSet(options.diffWordWrap, defaults.diffWordWrap, ['off', 'on', 'inherit']),
    diffAlgorithm: stringSet(options.diffAlgorithm, defaults.diffAlgorithm,
      ['legacy', 'advanced', 'advanced-external', 'advanced-wasm'],
      { smart: 'legacy', experimental: 'advanced' }),
    accessibilityVerbose: booleanOption(options.accessibilityVerbose, defaults.accessibilityVerbose),
    experimental: {
      showMoves: booleanOption(options.experimental?.showMoves, defaults.experimental.showMoves),
      showEmptyDecorations: booleanOption(options.experimental?.showEmptyDecorations, defaults.experimental.showEmptyDecorations),
      useTrueInlineView: booleanOption(options.experimental?.useTrueInlineView, defaults.experimental.useTrueInlineView),
    },
    hideUnchangedRegions: {
      enabled: booleanOption(
        options.hideUnchangedRegions?.enabled ?? options.experimental?.collapseUnchangedRegions,
        defaults.hideUnchangedRegions.enabled),
      contextLineCount: clampedInt(options.hideUnchangedRegions?.contextLineCount, defaults.hideUnchangedRegions.contextLineCount, 0, MAX),
      minimumLineCount: clampedInt(options.hideUnchangedRegions?.minimumLineCount, defaults.hideUnchangedRegions.minimumLineCount, 0, MAX),
      revealLineCount: clampedInt(options.hideUnchangedRegions?.revealLineCount, defaults.hideUnchangedRegions.revealLineCount, 0, MAX),
    },
    isInEmbeddedEditor: booleanOption(options.isInEmbeddedEditor, defaults.isInEmbeddedEditor),
    onlyShowAccessibleDiffViewer: booleanOption(options.onlyShowAccessibleDiffViewer, defaults.onlyShowAccessibleDiffViewer),
    renderSideBySideInlineBreakpoint: clampedInt(options.renderSideBySideInlineBreakpoint, defaults.renderSideBySideInlineBreakpoint, 0, MAX),
    useInlineViewWhenSpaceIsLimited: booleanOption(options.useInlineViewWhenSpaceIsLimited, defaults.useInlineViewWhenSpaceIsLimited),
    renderGutterMenu: booleanOption(options.renderGutterMenu, defaults.renderGutterMenu),
    compactMode: booleanOption(options.compactMode, defaults.compactMode),
    hideOriginalLineNumbers: booleanOption(options.hideOriginalLineNumbers, defaults.hideOriginalLineNumbers),
  };
}

/**
 * `DiffEditorOptions`: the validated options plus the derived
 * side-by-side state. `onChange` fires after any update that can
 * change rendering; the widget re-renders from it.
 */
class DiffEditorOptions {
  constructor(options, onChange) {
    this._onChange = onChange;
    this._widthBasedLayout = 'auto';
    this._width = 0;
    this._model = null;
    this.options = { ...options, ...validateDiffEditorOptions(options, diffEditorDefaultOptions) };
  }

  updateOptions(changedOptions) {
    const current = this.options;
    const validated = validateDiffEditorOptions(changedOptions, current);
    // Monaco merges nested option objects through the configuration
    // service; the validated diff options replace their groups.
    const merged = { ...current, ...changedOptions, ...validated };
    if (current.renderSideBySide !== merged.renderSideBySide
      || current.useInlineViewWhenSpaceIsLimited !== merged.useInlineViewWhenSpaceIsLimited
      || current.renderSideBySideInlineBreakpoint !== merged.renderSideBySideInlineBreakpoint) {
      this._widthBasedLayout = 'auto';
    }
    this.options = merged;
    this._onChange(changedOptions);
  }

  setWidth(width, smoothResizeStartWidth) {
    const options = this.options;
    const before = this.renderSideBySide;
    this._width = width;
    if (width <= options.renderSideBySideInlineBreakpoint) {
      this._widthBasedLayout = 'auto';
    } else if (smoothResizeStartWidth !== undefined
      && this._widthBasedLayout === 'auto'
      && options.renderSideBySide
      && options.useInlineViewWhenSpaceIsLimited
      && smoothResizeStartWidth <= options.renderSideBySideInlineBreakpoint
      && width > options.renderSideBySideInlineBreakpoint
      && !(this.compactMode && this.shouldRenderInlineViewInSmartMode)) {
      this._widthBasedLayout = 'inline';
    }
    if (this.renderSideBySide !== before) this._onChange({});
  }

  resetWidthBasedLayout() {
    this._widthBasedLayout = 'auto';
  }

  setModel(model) {
    this._model = model;
  }

  get width() { return this._width; }
  get temporaryInlineMode() { return this._widthBasedLayout === 'inline'; }
  get compactMode() { return this.options.compactMode; }
  get couldShowInlineViewBecauseOfSize() {
    return this.options.renderSideBySide
      && this._width <= this.options.renderSideBySideInlineBreakpoint;
  }
  get shouldRenderInlineViewInSmartMode() {
    const diff = this._model?.diff;
    if (!diff) return false;
    return diff.mappings.every((m) => {
      const mapping = m.lineRangeMapping;
      return mapping.original.length === 0 || mapping.modified.length === 0
        || (this.trueInlineDiffRenderingEnabled && allowsTrueInlineDiffRendering(mapping));
    });
  }
  get renderSideBySideInAutomaticMode() {
    if (this.compactMode && this.shouldRenderInlineViewInSmartMode) return false;
    return this._width > this.options.renderSideBySideInlineBreakpoint;
  }
  get renderSideBySide() {
    if (this.compactMode && this.shouldRenderInlineViewInSmartMode) return false;
    return this.options.renderSideBySide
      && this._widthBasedLayout === 'auto'
      && !(this.options.useInlineViewWhenSpaceIsLimited
        && this.couldShowInlineViewBecauseOfSize);
  }
  get readOnly() { return this.options.readOnly; }
  get shouldRenderGutterMenu() { return this.options.renderGutterMenu; }
  get shouldRenderOldRevertArrows() {
    return this.options.renderMarginRevertIcon
      && this.renderSideBySide
      && !this.readOnly
      && !this.shouldRenderGutterMenu;
  }
  get renderIndicators() { return this.options.renderIndicators; }
  get enableSplitViewResizing() { return this.options.enableSplitViewResizing; }
  get splitViewDefaultRatio() { return this.options.splitViewDefaultRatio; }
  get ignoreTrimWhitespace() { return this.options.ignoreTrimWhitespace; }
  get maxComputationTimeMs() { return this.options.maxComputationTime; }
  get showMoves() { return this.options.experimental.showMoves && this.renderSideBySide; }
  get isInEmbeddedEditor() { return this.options.isInEmbeddedEditor; }
  get diffWordWrap() { return this.options.diffWordWrap; }
  get originalEditable() { return this.options.originalEditable; }
  get diffCodeLens() { return this.options.diffCodeLens; }
  get accessibilityVerbose() { return this.options.accessibilityVerbose; }
  get diffAlgorithm() { return this.options.diffAlgorithm; }
  get showEmptyDecorations() { return this.options.experimental.showEmptyDecorations; }
  get onlyShowAccessibleDiffViewer() { return this.options.onlyShowAccessibleDiffViewer; }
  get trueInlineDiffRenderingEnabled() { return this.options.experimental.useTrueInlineView; }
  get useTrueInlineDiffRendering() {
    return !this.renderSideBySide && this.trueInlineDiffRenderingEnabled;
  }
  get hideUnchangedRegions() { return this.options.hideUnchangedRegions.enabled; }
  get hideUnchangedRegionsRevealLineCount() { return this.options.hideUnchangedRegions.revealLineCount; }
  get hideUnchangedRegionsContextLineCount() { return this.options.hideUnchangedRegions.contextLineCount; }
  get hideUnchangedRegionsMinimumLineCount() { return this.options.hideUnchangedRegions.minimumLineCount; }
  get inlineViewHideOriginalLineNumbers() {
    return this.options.hideOriginalLineNumbers || this.compactMode;
  }
}

function allowsTrueInlineDiffRendering(mapping) {
  if (!mapping.innerChanges) return false;
  return mapping.innerChanges.every((c) =>
    (c.modifiedRange.startLineNumber === c.modifiedRange.endLineNumber
      && c.originalRange.startLineNumber === c.originalRange.endLineNumber)
    || (c.originalRange.startLineNumber === 1 && c.originalRange.startColumn === 1
      && c.originalRange.endLineNumber === 1 && c.originalRange.endColumn === 1));
}

// ---------------------------------------------------------------------
// Unchanged regions (`UnchangedRegion` in diffEditorViewModel.js).

class UnchangedRegion {
  static fromDiffs(changes, originalLineCount, modifiedLineCount, minHiddenLineCount, minContext) {
    const { DetailedLineRangeMapping } = pinned;
    const inversed = DetailedLineRangeMapping.inverse(changes, originalLineCount, modifiedLineCount);
    const result = [];
    for (const mapping of inversed) {
      let origStart = mapping.original.startLineNumber;
      let modStart = mapping.modified.startLineNumber;
      let length = mapping.original.length;
      const atStart = origStart === 1 && modStart === 1;
      const atEnd = origStart + length === originalLineCount + 1
        && modStart + length === modifiedLineCount + 1;
      if ((atStart || atEnd) && length >= minContext + minHiddenLineCount) {
        if (atStart && !atEnd) length -= minContext;
        if (atEnd && !atStart) {
          origStart += minContext;
          modStart += minContext;
          length -= minContext;
        }
        result.push(new UnchangedRegion(origStart, modStart, length, 0, 0));
      } else if (length >= minContext * 2 + minHiddenLineCount) {
        origStart += minContext;
        modStart += minContext;
        length -= minContext * 2;
        result.push(new UnchangedRegion(origStart, modStart, length, 0, 0));
      }
    }
    return result;
  }

  constructor(originalLineNumber, modifiedLineNumber, lineCount, visibleTop, visibleBottom) {
    this.originalLineNumber = originalLineNumber;
    this.modifiedLineNumber = modifiedLineNumber;
    this.lineCount = lineCount;
    this.visibleLineCountTop = Math.max(Math.min(visibleTop, lineCount), 0);
    this.visibleLineCountBottom = Math.max(
      Math.min(visibleBottom, lineCount - this.visibleLineCountTop), 0);
    this.isDragged = undefined;
    // Set by the view model: called after visible counts change.
    this.onChange = null;
  }

  get originalUnchangedRange() {
    return pinned.LineRange.ofLength(this.originalLineNumber, this.lineCount);
  }
  get modifiedUnchangedRange() {
    return pinned.LineRange.ofLength(this.modifiedLineNumber, this.lineCount);
  }
  shouldHideControls() {
    return this.visibleLineCountTop + this.visibleLineCountBottom === this.lineCount
      && !this.isDragged;
  }
  getHiddenOriginalRange() {
    return pinned.LineRange.ofLength(
      this.originalLineNumber + this.visibleLineCountTop,
      this.lineCount - this.visibleLineCountTop - this.visibleLineCountBottom);
  }
  getHiddenModifiedRange() {
    return pinned.LineRange.ofLength(
      this.modifiedLineNumber + this.visibleLineCountTop,
      this.lineCount - this.visibleLineCountTop - this.visibleLineCountBottom);
  }
  setHiddenModifiedRange(range) {
    this.setState(
      range.startLineNumber - this.modifiedLineNumber,
      (this.modifiedLineNumber + this.lineCount) - range.endLineNumberExclusive);
  }
  getMaxVisibleLineCountTop() { return this.lineCount - this.visibleLineCountBottom; }
  getMaxVisibleLineCountBottom() { return this.lineCount - this.visibleLineCountTop; }
  _changed() { this.onChange?.(); }
  showMoreAbove(count = 10) {
    this.visibleLineCountTop = Math.min(
      this.visibleLineCountTop + count, this.getMaxVisibleLineCountTop());
    this._changed();
  }
  showMoreBelow(count = 10) {
    this.visibleLineCountBottom = Math.min(
      this.visibleLineCountBottom + count, this.getMaxVisibleLineCountBottom());
    this._changed();
  }
  showAll() {
    this.visibleLineCountBottom = this.lineCount - this.visibleLineCountTop;
    this._changed();
  }
  showModifiedLine(lineNumber, preference) {
    const top = lineNumber + 1 - (this.modifiedLineNumber + this.visibleLineCountTop);
    const bottom = (this.modifiedLineNumber - this.visibleLineCountBottom + this.lineCount) - lineNumber;
    if ((preference === 0 && top < bottom) || preference === 1) {
      this.visibleLineCountTop += top;
    } else {
      this.visibleLineCountBottom += bottom;
    }
    this._changed();
  }
  showOriginalLine(lineNumber, preference) {
    const top = lineNumber - this.originalLineNumber;
    const bottom = (this.originalLineNumber + this.lineCount) - lineNumber;
    if ((preference === 0 && top < bottom) || preference === 1) {
      this.visibleLineCountTop = Math.min(
        this.visibleLineCountTop + bottom - top, this.getMaxVisibleLineCountTop());
    } else {
      this.visibleLineCountBottom = Math.min(
        this.visibleLineCountBottom + top - bottom, this.getMaxVisibleLineCountBottom());
    }
    this._changed();
  }
  collapseAll() {
    this.visibleLineCountTop = 0;
    this.visibleLineCountBottom = 0;
    this._changed();
  }
  setState(visibleTop, visibleBottom) {
    this.visibleLineCountTop = Math.max(Math.min(visibleTop, this.lineCount), 0);
    this.visibleLineCountBottom = Math.max(
      Math.min(visibleBottom, this.lineCount - this.visibleLineCountTop), 0);
    this._changed();
  }
  setVisibleRanges(visibleRanges) {
    const { LineRangeSet } = pinned;
    const result = [];
    const hiddenModified = new LineRangeSet(visibleRanges.map((r) => r.modified))
      .subtractFrom(this.modifiedUnchangedRange);
    let originalStart = this.originalLineNumber;
    let modifiedStart = this.modifiedLineNumber;
    const modifiedEndEx = this.modifiedLineNumber + this.lineCount;
    if (hiddenModified.ranges.length === 0) {
      this.showAll();
      result.push(this);
    } else {
      hiddenModified.ranges.forEach((r, i) => {
        const isLast = i === hiddenModified.ranges.length - 1;
        const length = (isLast ? modifiedEndEx : r.endLineNumberExclusive) - modifiedStart;
        const region = new UnchangedRegion(originalStart, modifiedStart, length, 0, 0);
        region.setHiddenModifiedRange(r);
        result.push(region);
        originalStart = region.originalUnchangedRange.endLineNumberExclusive;
        modifiedStart = region.modifiedUnchangedRange.endLineNumberExclusive;
      });
    }
    return result;
  }
}

// ---------------------------------------------------------------------
// The view model (`DiffEditorViewModel`): diff computation over the
// pinned computers, unchanged regions, moved-text state.

class DiffEditorViewModel {
  constructor(model, options, onUpdate) {
    this.model = model;
    this._options = options;
    this._onUpdate = onUpdate;
    this.diff = undefined;
    this.isDiffUpToDate = false;
    this._regions = [];
    this._originalDecorationIds = [];
    this._modifiedDecorationIds = [];
    this.movedTextToCompare = undefined;
    this._activeMovedText = undefined;
    this._hoveredMovedText = undefined;
    this._disposed = false;
    this._generation = 0;
    this._debounceTimer = 0;
    this._waiters = [];
    this._listeners = [];
    const onContent = () => {
      this.isDiffUpToDate = false;
      clearTimeout(this._debounceTimer);
      this._debounceTimer = setTimeout(() => this._compute(), 200);
    };
    this._listeners.push(model.original.onDidChangeContent(onContent));
    this._listeners.push(model.modified.onDidChangeContent(onContent));
    this._compute();
  }

  get activeMovedText() {
    return this.movedTextToCompare ?? this._hoveredMovedText ?? this._activeMovedText;
  }
  setActiveMovedText(movedText) {
    this._activeMovedText = movedText;
    this._onRender?.();
  }

  /** Regions exposed to the hide feature (empty unless enabled). */
  get unchangedRegions() {
    if (this._options.hideUnchangedRegions) return this._regions;
    for (const region of this._regions) {
      region.visibleLineCountTop = 0;
      region.visibleLineCountBottom = 0;
    }
    return [];
  }

  /** Recompute when a computation option changed. */
  optionsChanged() {
    clearTimeout(this._debounceTimer);
    this._compute();
  }

  async _compute() {
    const generation = ++this._generation;
    this.isDiffUpToDate = false;
    const options = this._options;
    let result;
    try {
      await loadPinned();
      if (this._disposed || generation !== this._generation) return;
      result = await computeDocumentDiff(this.model.original, this.model.modified, {
        diffAlgorithm: options.diffAlgorithm,
        ignoreTrimWhitespace: options.ignoreTrimWhitespace,
        maxComputationTimeMs: options.maxComputationTimeMs,
        computeMoves: options.showMoves,
      });
    } catch {
      return;
    }
    if (this._disposed || generation !== this._generation) return;
    if (this.model.original.isDisposed() || this.model.modified.isDisposed()) return;
    result = normalizeDocumentDiff(result, this.model.original, this.model.modified);
    this._updateUnchangedRegions(result);
    this.diff = {
      mappings: result.changes.map((c) => ({ lineRangeMapping: c })),
      movedTexts: result.moves || [],
      identical: result.identical,
      quitEarly: result.quitEarly,
    };
    this.isDiffUpToDate = true;
    if (this.movedTextToCompare) {
      this.movedTextToCompare = this.diff.movedTexts.find((m) =>
        m.lineRangeMapping.modified.intersect(this.movedTextToCompare.lineRangeMapping.modified));
    }
    const waiters = this._waiters.splice(0);
    for (const resolve of waiters) resolve();
    this._onUpdate();
  }

  _updateUnchangedRegions(result) {
    const { LineRange, LineRangeMapping } = pinned;
    const model = this.model;
    const fresh = UnchangedRegion.fromDiffs(
      result.changes,
      model.original.getLineCount(),
      model.modified.getLineCount(),
      this._options.hideUnchangedRegionsMinimumLineCount,
      this._options.hideUnchangedRegionsContextLineCount);
    // Transfer the visible state from the previous regions, tracked
    // through model decorations so edits move them (Monaco's way).
    let visibleRegions;
    if (this._regions.length || this._originalDecorationIds.length) {
      const origRanges = this._originalDecorationIds
        .map((id) => model.original.getDecorationRange(id))
        .map((r) => (r ? LineRange.fromRangeInclusive(r) : undefined));
      const modRanges = this._modifiedDecorationIds
        .map((id) => model.modified.getDecorationRange(id))
        .map((r) => (r ? LineRange.fromRangeInclusive(r) : undefined));
      const updated = [];
      this._regions.forEach((r, idx) => {
        if (!origRanges[idx] || !modRanges[idx]) return;
        const length = origRanges[idx].length;
        const candidate = new UnchangedRegion(
          origRanges[idx].startLineNumber, modRanges[idx].startLineNumber, length,
          Math.min(r.visibleLineCountTop, length),
          Math.min(r.visibleLineCountBottom, length - r.visibleLineCountTop));
        const prev = updated[updated.length - 1];
        if (!prev
          || (candidate.modifiedLineNumber >= prev.modifiedLineNumber + prev.lineCount
            && candidate.originalLineNumber >= prev.originalLineNumber + prev.lineCount)) {
          updated.push(candidate);
        }
      });
      let hidden = updated.map((r) => new LineRangeMapping(
        r.getHiddenOriginalRange(), r.getHiddenModifiedRange()));
      hidden = LineRangeMapping.clip(
        hidden,
        LineRange.ofLength(1, model.original.getLineCount()),
        LineRange.ofLength(1, model.modified.getLineCount()));
      visibleRegions = LineRangeMapping.inverse(
        hidden, model.original.getLineCount(), model.modified.getLineCount());
    }
    const regions = [];
    if (visibleRegions) {
      for (const r of fresh) {
        const intersecting = visibleRegions.filter((f) =>
          f.original.intersectsStrict(r.originalUnchangedRange)
          && f.modified.intersectsStrict(r.modifiedUnchangedRange));
        regions.push(...r.setVisibleRanges(intersecting));
      }
    } else {
      regions.push(...fresh);
    }
    this._regions = regions;
    for (const region of regions) region.onChange = () => this._onRender?.();
    this._originalDecorationIds = model.original.deltaDecorations(
      this._originalDecorationIds,
      regions.map((r) => ({
        range: r.originalUnchangedRange.toInclusiveRange(),
        options: { description: 'unchanged' },
      })));
    this._modifiedDecorationIds = model.modified.deltaDecorations(
      this._modifiedDecorationIds,
      regions.map((r) => ({
        range: r.modifiedUnchangedRange.toInclusiveRange(),
        options: { description: 'unchanged' },
      })));
  }

  ensureModifiedLineIsVisible(lineNumber, preference) {
    if (this.diff?.mappings.length === 0) return;
    for (const r of this._regions) {
      if (r.getHiddenModifiedRange().contains(lineNumber)) {
        r.showModifiedLine(lineNumber, preference);
        return;
      }
    }
  }
  ensureOriginalLineIsVisible(lineNumber, preference) {
    if (this.diff?.mappings.length === 0) return;
    for (const r of this._regions) {
      if (r.getHiddenOriginalRange().contains(lineNumber)) {
        r.showOriginalLine(lineNumber, preference);
        return;
      }
    }
  }

  waitForDiff() {
    if (this.isDiffUpToDate || this._disposed) return Promise.resolve();
    return new Promise((resolve) => this._waiters.push(resolve));
  }

  serializeState() {
    return {
      collapsedRegions: this._regions.map((r) => ({
        range: r.getHiddenModifiedRange().serialize(),
      })),
    };
  }
  restoreSerializedState(state) {
    const ranges = state.collapsedRegions?.map((r) => pinned.LineRange.deserialize(r.range));
    if (!ranges) return;
    for (const r of this._regions) {
      for (const range of ranges) {
        if (r.modifiedUnchangedRange.intersect(range)) {
          r.setHiddenModifiedRange(range);
          break;
        }
      }
    }
  }

  dispose() {
    this._disposed = true;
    clearTimeout(this._debounceTimer);
    for (const listener of this._listeners) listener.dispose();
    if (!this.model.original.isDisposed()) {
      this.model.original.deltaDecorations(this._originalDecorationIds, []);
    }
    if (!this.model.modified.isDisposed()) {
      this.model.modified.deltaDecorations(this._modifiedDecorationIds, []);
    }
    const waiters = this._waiters.splice(0);
    for (const resolve of waiters) resolve();
  }
}

/**
 * Monaco's document diff provider: the empty-original special case,
 * then the pinned computer for the algorithm (with the pinned
 * fallback wrapper for the external engine).
 */
async function computeDocumentDiff(original, modified, options) {
  const { DetailedLineRangeMapping, LineRange, RangeMapping, PinnedRange } = pinned;
  if (original.getLineCount() === 1 && original.getLineContent(1) === '') {
    if (modified.getLineCount() === 1 && modified.getLineContent(1) === '') {
      return { changes: [], moves: [], identical: true, quitEarly: false };
    }
    const modifiedRange = new PinnedRange(
      1, 1, modified.getLineCount(), modified.getLineMaxColumn(modified.getLineCount()));
    return {
      changes: [new DetailedLineRangeMapping(
        new LineRange(1, 2),
        new LineRange(1, modified.getLineCount() + 1),
        [new RangeMapping(new PinnedRange(1, 1, 1, 1), modifiedRange)])],
      moves: [],
      identical: false,
      quitEarly: false,
    };
  }
  const compute = await pinned.resolveWithFallback(
    options.diffAlgorithm, (algorithm) => resolveComputer(algorithm));
  const originalLines = original.getLinesContent();
  const modifiedLines = modified.getLinesContent();
  const { result } = compute(originalLines, modifiedLines, {
    ignoreTrimWhitespace: options.ignoreTrimWhitespace,
    maxComputationTimeMs: options.maxComputationTimeMs,
    computeMoves: options.computeMoves,
  }, false);
  let identical = false;
  if (result.changes.length === 0) {
    identical = originalLines.length === modifiedLines.length
      && originalLines.every((line, i) => line === modifiedLines[i]);
  }
  return {
    changes: result.changes,
    moves: result.movedTexts || [],
    identical,
    quitEarly: result.hitTimeout,
  };
}

function normalizeDocumentDiff(diff, original, modified) {
  const { DetailedLineRangeMapping, RangeMapping } = pinned;
  return {
    changes: diff.changes.map((c) => new DetailedLineRangeMapping(
      c.original, c.modified,
      c.innerChanges
        ? c.innerChanges.map((i) => normalizeRangeMapping(i, original, modified))
        : undefined)),
    moves: diff.moves,
    identical: diff.identical,
    quitEarly: diff.quitEarly,
  };
}

function normalizeRangeMapping(rangeMapping, original, modified) {
  const { RangeMapping } = pinned;
  let { originalRange, modifiedRange } = rangeMapping;
  if (originalRange.startColumn === 1 && modifiedRange.startColumn === 1
    && (originalRange.endColumn !== 1 || modifiedRange.endColumn !== 1)
    && originalRange.endColumn === original.getLineMaxColumn(originalRange.endLineNumber)
    && modifiedRange.endColumn === modified.getLineMaxColumn(modifiedRange.endLineNumber)
    && originalRange.endLineNumber < original.getLineCount()
    && modifiedRange.endLineNumber < modified.getLineCount()) {
    originalRange = originalRange.setEndPosition(originalRange.endLineNumber + 1, 1);
    modifiedRange = modifiedRange.setEndPosition(modifiedRange.endLineNumber + 1, 1);
  }
  return new RangeMapping(originalRange, modifiedRange);
}

function toLineChanges(state) {
  return state.mappings.map(({ lineRangeMapping: m }) => {
    let originalStartLineNumber;
    let originalEndLineNumber;
    let modifiedStartLineNumber;
    let modifiedEndLineNumber;
    let innerChanges = m.innerChanges;
    if (m.original.isEmpty) {
      originalStartLineNumber = m.original.startLineNumber - 1;
      originalEndLineNumber = 0;
      innerChanges = undefined;
    } else {
      originalStartLineNumber = m.original.startLineNumber;
      originalEndLineNumber = m.original.endLineNumberExclusive - 1;
    }
    if (m.modified.isEmpty) {
      modifiedStartLineNumber = m.modified.startLineNumber - 1;
      modifiedEndLineNumber = 0;
      innerChanges = undefined;
    } else {
      modifiedStartLineNumber = m.modified.startLineNumber;
      modifiedEndLineNumber = m.modified.endLineNumberExclusive - 1;
    }
    return {
      originalStartLineNumber,
      originalEndLineNumber,
      modifiedStartLineNumber,
      modifiedEndLineNumber,
      charChanges: innerChanges?.map((c) => ({
        originalStartLineNumber: c.originalRange.startLineNumber,
        originalStartColumn: c.originalRange.startColumn,
        originalEndLineNumber: c.originalRange.endLineNumber,
        originalEndColumn: c.originalRange.endColumn,
        modifiedStartLineNumber: c.modifiedRange.startLineNumber,
        modifiedStartColumn: c.modifiedRange.startColumn,
        modifiedEndLineNumber: c.modifiedRange.endLineNumber,
        modifiedEndColumn: c.modifiedRange.endColumn,
      })),
    };
  });
}

// ---------------------------------------------------------------------
// Decorations (`diffEditorDecorations.js`, registrations).

const DECORATIONS = {
  lineAddWithIndicator: {
    className: 'line-insert', description: 'line-insert', isWholeLine: true,
    linesDecorationsClassName: 'insert-sign codicon codicon-diff-insert',
    marginClassName: 'gutter-insert',
  },
  lineDeleteWithIndicator: {
    className: 'line-delete', description: 'line-delete', isWholeLine: true,
    linesDecorationsClassName: 'delete-sign codicon codicon-diff-remove',
    marginClassName: 'gutter-delete',
  },
  lineAdd: {
    className: 'line-insert', description: 'line-insert', isWholeLine: true,
    marginClassName: 'gutter-insert',
  },
  lineDelete: {
    className: 'line-delete', description: 'line-delete', isWholeLine: true,
    marginClassName: 'gutter-delete',
  },
  charAdd: { className: 'char-insert', description: 'char-insert', shouldFillLineOnLineBreak: true },
  wholeLineAdd: { className: 'char-insert', description: 'char-insert', isWholeLine: true },
  charAddEmpty: { className: 'char-insert diff-range-empty', description: 'char-insert diff-range-empty' },
  charDelete: { className: 'char-delete', description: 'char-delete', shouldFillLineOnLineBreak: true },
  wholeLineDelete: { className: 'char-delete', description: 'char-delete', isWholeLine: true },
  charDeleteEmpty: { className: 'char-delete diff-range-empty', description: 'char-delete diff-range-empty' },
};

function computeDiffDecorations(viewModel, options) {
  const originalDecorations = [];
  const modifiedDecorations = [];
  const diff = viewModel?.diff;
  if (!diff) return { originalDecorations, modifiedDecorations };
  const renderIndicators = options.renderIndicators;
  const showEmptyDecorations = options.showEmptyDecorations;
  const movedTextToCompare = viewModel.movedTextToCompare;
  if (!movedTextToCompare) {
    for (const { lineRangeMapping: m } of diff.mappings) {
      if (!m.original.isEmpty) {
        originalDecorations.push({
          range: m.original.toInclusiveRange(),
          options: renderIndicators ? DECORATIONS.lineDeleteWithIndicator : DECORATIONS.lineDelete,
        });
      }
      if (!m.modified.isEmpty) {
        modifiedDecorations.push({
          range: m.modified.toInclusiveRange(),
          options: renderIndicators ? DECORATIONS.lineAddWithIndicator : DECORATIONS.lineAdd,
        });
      }
      if (m.modified.isEmpty || m.original.isEmpty) {
        if (!m.original.isEmpty) {
          originalDecorations.push({ range: m.original.toInclusiveRange(), options: DECORATIONS.wholeLineDelete });
        }
        if (!m.modified.isEmpty) {
          modifiedDecorations.push({ range: m.modified.toInclusiveRange(), options: DECORATIONS.wholeLineAdd });
        }
      } else {
        const useInlineDiff = options.useTrueInlineDiffRendering
          && allowsTrueInlineDiffRendering(m);
        for (const i of m.innerChanges || []) {
          if (m.original.contains(i.originalRange.startLineNumber)) {
            originalDecorations.push({
              range: i.originalRange,
              options: i.originalRange.isEmpty() && showEmptyDecorations
                ? DECORATIONS.charDeleteEmpty : DECORATIONS.charDelete,
            });
          }
          if (m.modified.contains(i.modifiedRange.startLineNumber)) {
            modifiedDecorations.push({
              range: i.modifiedRange,
              options: i.modifiedRange.isEmpty() && showEmptyDecorations && !useInlineDiff
                ? DECORATIONS.charAddEmpty : DECORATIONS.charAdd,
            });
          }
          if (useInlineDiff) {
            modifiedDecorations.push({
              range: i.modifiedRange,
              options: {
                description: 'deleted-text',
                before: {
                  content: viewModel.model.original.getValueInRange(i.originalRange),
                  inlineClassName: 'inline-deleted-text',
                },
                zIndex: 100000,
                showIfCollapsed: true,
              },
            });
          }
        }
      }
    }
  } else {
    for (const m of movedTextToCompare.changes) {
      const fullOriginal = m.original.toInclusiveRange();
      if (fullOriginal) {
        originalDecorations.push({
          range: fullOriginal,
          options: renderIndicators ? DECORATIONS.lineDeleteWithIndicator : DECORATIONS.lineDelete,
        });
      }
      const fullModified = m.modified.toInclusiveRange();
      if (fullModified) {
        modifiedDecorations.push({
          range: fullModified,
          options: renderIndicators ? DECORATIONS.lineAddWithIndicator : DECORATIONS.lineAdd,
        });
      }
      for (const i of m.innerChanges || []) {
        originalDecorations.push({ range: i.originalRange, options: DECORATIONS.charDelete });
        modifiedDecorations.push({ range: i.modifiedRange, options: DECORATIONS.charAdd });
      }
    }
  }
  const activeMovedText = viewModel.activeMovedText;
  for (const m of diff.movedTexts) {
    originalDecorations.push({
      range: m.lineRangeMapping.original.toInclusiveRange(),
      options: {
        description: 'moved',
        blockClassName: 'movedOriginal' + (m === activeMovedText ? ' currentMove' : ''),
        blockPadding: [4, 0, 4, 4],
      },
    });
    modifiedDecorations.push({
      range: m.lineRangeMapping.modified.toInclusiveRange(),
      options: {
        description: 'moved',
        blockClassName: 'movedModified' + (m === activeMovedText ? ' currentMove' : ''),
        blockPadding: [4, 0, 4, 4],
      },
    });
  }
  return { originalDecorations, modifiedDecorations };
}

// ---------------------------------------------------------------------
// Alignment view zones (`diffEditorViewZones.js`): both editors the
// same height; inline mode shows deleted code in the modified editor.

function additionalLineHeights(editor, ignoreZoneIds) {
  const heights = new Map();
  const add = (lineNumber, heightInPx) => {
    heights.set(lineNumber, (heights.get(lineNumber) || 0) + heightInPx);
  };
  const lineHeight = editor.getOption('lineHeight') || 20;
  const model = editor.getModel();
  if (model && editor.getOption('wordWrap') && editor.getOption('wordWrap') !== 'off') {
    for (let i = 1; i <= model.getLineCount(); i++) {
      const count = editor._modelLineViewLineCount(i);
      if (count > 1) add(i, lineHeight * (count - 1));
    }
  }
  for (const zone of editor.getWhitespaces()) {
    if (ignoreZoneIds.has(zone.id)) continue;
    add(zone.afterLineNumber, zone.height);
  }
  return [...heights.entries()]
    .map(([lineNumber, heightInPx]) => ({ lineNumber, heightInPx }))
    .sort((a, b) => a.lineNumber - b.lineNumber);
}

function computeRangeAlignment(originalEditor, modifiedEditor, diffs, origIgnore, modIgnore, innerHunkAlignment) {
  const { LineRange } = pinned;
  const origOverrides = additionalLineHeights(originalEditor, origIgnore);
  const modOverrides = additionalLineHeights(modifiedEditor, modIgnore);
  let origIndex = 0;
  let modIndex = 0;
  const origLineHeight = originalEditor.getOption('lineHeight') || 20;
  const modLineHeight = modifiedEditor.getOption('lineHeight') || 20;
  const result = [];
  let lastOriginalLineNumber = 0;
  let lastModifiedLineNumber = 0;

  function handleOutside(untilOriginal, untilModified) {
    for (;;) {
      let origNext = origOverrides[origIndex];
      let modNext = modOverrides[modIndex];
      if (origNext && origNext.lineNumber >= untilOriginal) origNext = undefined;
      if (modNext && modNext.lineNumber >= untilModified) modNext = undefined;
      if (!origNext && !modNext) break;
      const distOrig = origNext ? origNext.lineNumber - lastOriginalLineNumber : Number.MAX_VALUE;
      const distMod = modNext ? modNext.lineNumber - lastModifiedLineNumber : Number.MAX_VALUE;
      if (distOrig < distMod) {
        origIndex++;
        modNext = {
          lineNumber: origNext.lineNumber - lastOriginalLineNumber + lastModifiedLineNumber,
          heightInPx: 0,
        };
      } else if (distOrig > distMod) {
        modIndex++;
        origNext = {
          lineNumber: modNext.lineNumber - lastModifiedLineNumber + lastOriginalLineNumber,
          heightInPx: 0,
        };
      } else {
        origIndex++;
        modIndex++;
      }
      result.push({
        originalRange: LineRange.ofLength(origNext.lineNumber, 1),
        modifiedRange: LineRange.ofLength(modNext.lineNumber, 1),
        originalHeightInPx: origLineHeight + origNext.heightInPx,
        modifiedHeightInPx: modLineHeight + modNext.heightInPx,
        diff: undefined,
      });
    }
  }

  for (const { lineRangeMapping: c } of diffs) {
    handleOutside(c.original.startLineNumber, c.modified.startLineNumber);
    let first = true;
    let lastModLineNumber = c.modified.startLineNumber;
    let lastOrigLineNumber = c.original.startLineNumber;
    const emit = (origExclusive, modExclusive, force = false) => {
      if (origExclusive < lastOrigLineNumber || modExclusive < lastModLineNumber) return;
      if (first) {
        first = false;
      } else if (!force
        && (origExclusive === lastOrigLineNumber || modExclusive === lastModLineNumber)) {
        return;
      }
      const originalRange = new LineRange(lastOrigLineNumber, origExclusive);
      const modifiedRange = new LineRange(lastModLineNumber, modExclusive);
      if (originalRange.isEmpty && modifiedRange.isEmpty) return;
      let originalAdditional = 0;
      while (origIndex < origOverrides.length
        && origOverrides[origIndex].lineNumber < origExclusive) {
        originalAdditional += origOverrides[origIndex++].heightInPx;
      }
      let modifiedAdditional = 0;
      while (modIndex < modOverrides.length
        && modOverrides[modIndex].lineNumber < modExclusive) {
        modifiedAdditional += modOverrides[modIndex++].heightInPx;
      }
      result.push({
        originalRange,
        modifiedRange,
        originalHeightInPx: originalRange.length * origLineHeight + originalAdditional,
        modifiedHeightInPx: modifiedRange.length * modLineHeight + modifiedAdditional,
        diff: c,
      });
      lastOrigLineNumber = origExclusive;
      lastModLineNumber = modExclusive;
    };
    if (innerHunkAlignment) {
      for (const i of c.innerChanges || []) {
        if (i.originalRange.startColumn > 1 && i.modifiedRange.startColumn > 1) {
          emit(i.originalRange.startLineNumber, i.modifiedRange.startLineNumber);
        }
        const originalModel = originalEditor.getModel();
        const maxColumn = originalModel && i.originalRange.endLineNumber <= originalModel.getLineCount()
          ? originalModel.getLineMaxColumn(i.originalRange.endLineNumber)
          : Number.MAX_SAFE_INTEGER;
        if (i.originalRange.endColumn < maxColumn) {
          emit(i.originalRange.endLineNumber, i.modifiedRange.endLineNumber);
        }
      }
    }
    emit(c.original.endLineNumberExclusive, c.modified.endLineNumberExclusive, true);
    lastOriginalLineNumber = c.original.endLineNumberExclusive;
    lastModifiedLineNumber = c.modified.endLineNumberExclusive;
  }
  handleOutside(Number.MAX_VALUE, Number.MAX_VALUE);
  return result;
}

function fakeLinesDiv() {
  const div = document.createElement('div');
  div.className = 'diagonal-fill';
  return div;
}

/**
 * The deleted-code view zone content for inline mode: the original
 * lines rendered as view lines with char-delete spans. Token classes
 * come from the original editor's rendered lines when available.
 */
function deletedCodeDomNode(originalEditor, alignment, lineHeight) {
  const model = originalEditor.getModel();
  const node = document.createElement('div');
  node.classList.add('view-lines', 'line-delete', 'line-delete-selectable', 'monaco-mouse-cursor-text');
  const innerChanges = alignment.diff?.innerChanges || [];
  let minWidth = 0;
  const charWidth = (originalEditor.getOption('fontSize') || 14) * 0.602;
  for (let line = alignment.originalRange.startLineNumber;
    line < alignment.originalRange.endLineNumberExclusive; line++) {
    const text = model.getLineContent(line);
    minWidth = Math.max(minWidth, text.length * charWidth);
    const viewLine = document.createElement('div');
    viewLine.className = 'view-line';
    const top = (line - alignment.originalRange.startLineNumber) * lineHeight;
    viewLine.style.cssText = `top:${top}px;width:1000000px;`;
    const outer = document.createElement('span');
    // Segments split at char-delete ranges on this line.
    const cuts = new Set([0, text.length]);
    for (const change of innerChanges) {
      const r = change.originalRange;
      if (r.startLineNumber === line) cuts.add(Math.min(r.startColumn - 1, text.length));
      if (r.endLineNumber === line) cuts.add(Math.min(r.endColumn - 1, text.length));
    }
    const points = [...cuts].sort((a, b) => a - b);
    for (let i = 0; i + 1 < points.length; i++) {
      const [start, end] = [points[i], points[i + 1]];
      if (end <= start) continue;
      const deleted = innerChanges.some((change) => {
        const r = change.originalRange;
        const rangeStart = r.startLineNumber < line ? 0
          : r.startLineNumber === line ? r.startColumn - 1 : Infinity;
        const rangeEnd = r.endLineNumber > line ? text.length
          : r.endLineNumber === line ? r.endColumn - 1 : -Infinity;
        return start >= rangeStart && end <= rangeEnd;
      });
      const span = document.createElement('span');
      span.className = deleted ? 'mtk1 char-delete' : 'mtk1';
      span.textContent = text.slice(start, end).replaceAll(' ', '\u00a0');
      outer.append(span);
    }
    if (!outer.children.length) {
      const span = document.createElement('span');
      span.className = 'mtk1';
      span.textContent = '\u00a0';
      outer.append(span);
    }
    viewLine.append(outer);
    node.append(viewLine);
  }
  return { node, minWidthInPx: Math.ceil(minWidth) };
}

// ---------------------------------------------------------------------
// Sash (`diffEditorSash.js` + Monaco's `Sash` DOM).

class SashLayout {
  constructor(options, dimensions) {
    this._options = options;
    this.dimensions = dimensions;
    this._ratio = undefined;
  }
  resetSash() { this._ratio = undefined; }
  get sashLeft() {
    const ratio = this._ratio ?? this._options.splitViewDefaultRatio;
    return this._computeSashLeft(ratio);
  }
  setSashLeft(value) {
    this._ratio = value / this.dimensions.width();
  }
  _computeSashLeft(desiredRatio) {
    const contentWidth = this.dimensions.width();
    const midPoint = Math.floor(this._options.splitViewDefaultRatio * contentWidth);
    const sashLeft = this._options.enableSplitViewResizing
      ? Math.floor(desiredRatio * contentWidth) : midPoint;
    const MINIMUM_EDITOR_WIDTH = 100;
    if (contentWidth <= MINIMUM_EDITOR_WIDTH * 2) return midPoint;
    if (sashLeft < MINIMUM_EDITOR_WIDTH) return MINIMUM_EDITOR_WIDTH;
    if (sashLeft > contentWidth - MINIMUM_EDITOR_WIDTH) {
      return contentWidth - MINIMUM_EDITOR_WIDTH;
    }
    return sashLeft;
  }
}

/** A vertical sash: drag to resize, double-click to reset. */
class DiffSash {
  constructor(root, getLeft, getHeight, enabled, onDrag, onReset) {
    this._getLeft = getLeft;
    this._getHeight = getHeight;
    this.element = document.createElement('div');
    this.element.className = 'monaco-sash vertical';
    root.append(this.element);
    this._enabled = enabled;
    this.layout();
    this.element.addEventListener('mousedown', (e) => {
      if (!this._enabled() || e.button !== 0) return;
      e.preventDefault();
      const startX = e.clientX;
      const startLeft = getLeft();
      this.element.classList.add('active');
      const move = (event) => onDrag(startLeft + (event.clientX - startX));
      const up = () => {
        this.element.classList.remove('active');
        window.removeEventListener('mousemove', move);
        window.removeEventListener('mouseup', up);
        this.layout();
      };
      window.addEventListener('mousemove', move);
      window.addEventListener('mouseup', up);
    });
    this.element.addEventListener('dblclick', () => onReset());
  }
  layout() {
    const left = this._getLeft();
    this.element.style.cssText = `left:${left - 2}px;top:0px;height:${this._getHeight()}px;`;
    this.element.classList.toggle('disabled', !this._enabled());
  }
  dispose() { this.element.remove(); }
}

// ---------------------------------------------------------------------
// Gutter (`gutterFeature.js`, `editorGutter.js`): the revert toolbar
// between the editors.

const GUTTER_WIDTH = 35;

class DiffGutter {
  constructor(root, widget) {
    this._widget = widget;
    this.element = document.createElement('div');
    this.element.className = 'gutter monaco-editor';
    this.element.style.cssText = `position:absolute;height:100%;width:${GUTTER_WIDTH}px;`;
    this._scrollDecoration = document.createElement('div');
    this._scrollDecoration.className = 'scroll-decoration';
    this._scrollDecoration.setAttribute('role', 'presentation');
    this._scrollDecoration.setAttribute('aria-hidden', 'true');
    this._scrollDecoration.style.width = '100%';
    this.element.append(this._scrollDecoration);
    root.prepend(this.element);
    this.element.addEventListener('click', () => widget.getModifiedEditor().focus());
    this.element.addEventListener('wheel', (e) => {
      const modified = widget.getModifiedEditor();
      if (modified.getOption('scrollbar')?.handleMouseWheel !== false) {
        e.preventDefault();
        modified.setScrollTop(modified.getScrollTop() + e.deltaY);
      }
    }, { passive: false });
    this._items = new Map();
  }

  get width() {
    return this._widget._options.readOnly ? 0 : GUTTER_WIDTH;
  }

  layout(left) {
    this.element.style.left = `${left}px`;
    this.element.style.display = this.width ? 'block' : 'none';
  }

  render() {
    const widget = this._widget;
    const modified = widget.getModifiedEditor();
    const viewModel = widget._viewModel;
    const scrollTop = modified.getScrollTop();
    this._scrollDecoration.className = scrollTop === 0 ? '' : 'scroll-decoration';
    const items = [];
    if (viewModel?.diff && modified.hasModel() && this.width) {
      const selected = widget._selectedDiffs();
      if (selected.length) {
        const mapping = pinned.DetailedLineRangeMapping.fromRangeMappings(
          selected.flatMap((s) => s.rangeMappings));
        items.push({ mapping, showAlways: true, selection: true });
      } else {
        const cursorLine = modified.getPosition()?.lineNumber;
        for (const { lineRangeMapping } of viewModel.diff.mappings) {
          items.push({
            mapping: lineRangeMapping.withInnerChangesFromLineRanges(),
            showAlways: lineRangeMapping.modified.contains(cursorLine),
            selection: false,
          });
        }
      }
    }
    const visibleRanges = modified.getVisibleRanges();
    const unused = new Set(this._items.keys());
    for (const item of items) {
      const range = item.mapping.modified;
      const intersects = visibleRanges.some((visible) =>
        range.startLineNumber <= visible.endLineNumber
        && range.endLineNumberExclusive > visible.startLineNumber);
      if (!intersects) continue;
      const id = `${item.selection ? 'selection' : 'hunk'}:${range.toString()}`;
      unused.delete(id);
      let view = this._items.get(id);
      if (!view) {
        view = this._createItem(item);
        this._items.set(id, view);
        this.element.append(view.wrapper);
      }
      view.item = item;
      view.root.classList.toggle('showAlways', item.showAlways);
      const model = modified.getModel();
      const top = range.startLineNumber <= model.getLineCount()
        ? modified.getTopForLineNumber(range.startLineNumber, true) - scrollTop
        : range.startLineNumber > 1
          ? modified.getBottomForLineNumber(range.startLineNumber - 1, false) - scrollTop
          : 0;
      const bottom = range.endLineNumberExclusive === 1
        ? Math.max(top, modified.getTopForLineNumber(range.startLineNumber, false) - scrollTop)
        : Math.max(top, modified.getBottomForLineNumber(range.endLineNumberExclusive - 1, true) - scrollTop);
      const height = bottom - top;
      // Monaco's gutter sits 1px lower when the modified editor
      // has no positive-height view zone (its scroll sync offset).
      const zoneHeight = (modified.getWhitespaces?.() || [])
        .reduce((sum, zone) => sum + zone.height, 0);
      view.wrapper.style.top = `${top + (zoneHeight > 0 ? 0 : 1)}px`;
      view.wrapper.style.height = `${height}px`;
      // DiffToolBar.layout: centre the buttons in the item range,
      // clipped to the viewport and the range.
      const itemHeight = view.buttons.clientHeight || 20;
      const middleHeight = height / 2 - itemHeight / 2;
      let effectiveTop = top + middleHeight;
      const viewHeight = this.element.clientHeight;
      const preferredView = [itemHeight, viewHeight - itemHeight - itemHeight];
      const preferredParent = [top + itemHeight, top + height - itemHeight - itemHeight];
      if (preferredParent[0] < preferredParent[1]
        && preferredView[0] < preferredView[1]) {
        effectiveTop = Math.min(Math.max(effectiveTop, preferredView[0]), preferredView[1]);
        effectiveTop = Math.min(Math.max(effectiveTop, preferredParent[0]), preferredParent[1]);
      }
      view.buttons.style.top = `${effectiveTop - top}px`;
      const label = view.wrapper.querySelector('.action-label');
      if (label) {
        const inline = !widget._options.renderSideBySide;
        label.className = `action-label codicon codicon-${inline ? 'discard' : 'arrow-right'}`;
        label.setAttribute('aria-label', item.selection ? 'Revert Selection' : 'Revert Block');
      }
    }
    for (const id of unused) {
      this._items.get(id).wrapper.remove();
      this._items.delete(id);
    }
  }

  _createItem(item) {
    const wrapper = document.createElement('div');
    const root = document.createElement('div');
    root.className = 'gutterItem';
    root.style.cssText = 'height:20px;width:34px;';
    const background = document.createElement('div');
    background.className = 'background';
    const buttons = document.createElement('div');
    buttons.className = 'buttons';
    const toolbar = document.createElement('div');
    toolbar.className = 'monaco-toolbar';
    const actionBar = document.createElement('div');
    actionBar.className = 'monaco-action-bar vertical';
    const actions = document.createElement('ul');
    actions.className = 'actions-container';
    actions.setAttribute('role', 'toolbar');
    const actionItem = document.createElement('li');
    actionItem.className = 'action-item menu-entry';
    actionItem.setAttribute('role', 'presentation');
    actionItem.setAttribute('custom-hover', 'true');
    const label = document.createElement('a');
    label.className = 'action-label codicon codicon-arrow-right';
    label.setAttribute('role', 'button');
    label.setAttribute('aria-label', item.selection ? 'Revert Selection' : 'Revert Block');
    label.tabIndex = 0;
    label.addEventListener('click', (e) => {
      e.stopPropagation();
      const current = this._items.get(
        [...this._items.entries()].find(([, v]) => v.wrapper === wrapper)?.[0]);
      const mapping = current?.item.mapping ?? item.mapping;
      this._widget.revertRangeMappings(mapping.innerChanges ?? []);
    });
    actionItem.append(label);
    actions.append(actionItem);
    actionBar.append(actions);
    toolbar.append(actionBar);
    buttons.append(toolbar);
    root.append(background, buttons);
    wrapper.append(root);
    requestAnimationFrame(() => root.classList.remove('noTransition'));
    return { wrapper, root, buttons, item };
  }

  dispose() {
    this.element.remove();
  }
}

// ---------------------------------------------------------------------
// Overview ruler (`overviewRulerFeature.js`): two 15px rulers.

const OVERVIEW_WIDTH = 30;
const ONE_OVERVIEW_WIDTH = 15;

function transparentColor(color, factor) {
  const match = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i.exec(color || '');
  if (match) {
    const alpha = match[2] ? parseInt(match[2], 16) / 255 : 1;
    const [r, g, b] = [0, 2, 4].map((i) => parseInt(match[1].slice(i, i + 2), 16));
    return `rgba(${r}, ${g}, ${b}, ${alpha / factor})`;
  }
  const rgba = /^rgba?\(([^)]+)\)$/.exec(color || '');
  if (rgba) {
    const parts = rgba[1].split(',').map((p) => parseFloat(p));
    const alpha = parts.length > 3 ? parts[3] : 1;
    return `rgba(${parts[0]}, ${parts[1]}, ${parts[2]}, ${alpha / factor})`;
  }
  return color;
}

class DiffOverviewRuler {
  constructor(root, widget) {
    this._widget = widget;
    this.width = OVERVIEW_WIDTH;
    root.classList.add('has-diff-overview');
    this.element = document.createElement('div');
    this.element.className = 'diffOverview';
    this.element.style.cssText = `position:absolute;top:0px;width:${OVERVIEW_WIDTH}px;`;
    this._viewport = document.createElement('div');
    this._viewport.className = 'diffViewport';
    this._viewport.style.position = 'absolute';
    this._originalCanvas = document.createElement('canvas');
    this._originalCanvas.className = 'original diffOverviewRuler';
    this._modifiedCanvas = document.createElement('canvas');
    this._modifiedCanvas.className = 'modified diffOverviewRuler';
    this.element.append(this._viewport, this._originalCanvas, this._modifiedCanvas);
    root.append(this.element);
    this.element.addEventListener('pointerdown', (e) => {
      const modified = widget.getModifiedEditor();
      const rect = this.element.getBoundingClientRect();
      const ratio = (e.clientY - rect.top) / Math.max(1, rect.height);
      modified.setScrollTop(ratio * modified.getScrollHeight() - rect.height / 2);
    });
    this.element.addEventListener('wheel', (e) => {
      e.preventDefault();
      const modified = widget.getModifiedEditor();
      modified.setScrollTop(modified.getScrollTop() + e.deltaY);
    }, { passive: false });
  }

  layout(width, height) {
    this.element.style.height = `${height}px`;
    this.element.style.left = `${width - OVERVIEW_WIDTH}px`;
    for (const [canvas, right] of [
      [this._originalCanvas, ONE_OVERVIEW_WIDTH],
      [this._modifiedCanvas, 0],
    ]) {
      canvas.style.cssText = `position:absolute;top:0px;right:${right}px;width:${ONE_OVERVIEW_WIDTH}px;height:${height}px;`;
      const ratio = window.devicePixelRatio || 1;
      canvas.width = ONE_OVERVIEW_WIDTH * ratio;
      canvas.height = Math.max(1, height * ratio);
    }
    this._viewport.style.width = `${OVERVIEW_WIDTH}px`;
    this.render();
  }

  render() {
    const widget = this._widget;
    const modified = widget.getModifiedEditor();
    const height = widget._height;
    // Viewport slider (ScrollbarState arithmetic).
    const scrollHeight = modified.getScrollHeight();
    const scrollTop = modified.getScrollTop();
    const sliderSize = scrollHeight > 0
      ? Math.max(20, Math.floor(height * height / scrollHeight)) : height;
    const sliderPosition = scrollHeight > height
      ? Math.floor((height - sliderSize) * scrollTop / (scrollHeight - height)) : 0;
    this._viewport.style.top = `${sliderPosition}px`;
    this._viewport.style.height = `${Math.min(sliderSize, height)}px`;
    // Zones.
    const insertColor = themeColor('diffEditorOverview.insertedForeground')
      || transparentColor(themeColor('diffEditor.insertedTextBackground')
        || 'rgba(155, 185, 85, 0.2)', 2);
    const removeColor = themeColor('diffEditorOverview.removedForeground')
      || transparentColor(themeColor('diffEditor.removedTextBackground')
        || 'rgba(255, 0, 0, 0.2)', 2);
    const mappings = widget._viewModel?.diff?.mappings || [];
    this._paint(this._originalCanvas, mappings.map((m) => m.lineRangeMapping.original),
      removeColor, widget.getOriginalEditor());
    this._paint(this._modifiedCanvas, mappings.map((m) => m.lineRangeMapping.modified),
      insertColor, modified);
  }

  _paint(canvas, ranges, color, editor) {
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const ratio = window.devicePixelRatio || 1;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const model = editor.getModel();
    if (!model) return;
    const lineHeight = editor.getOption('lineHeight') || 20;
    const contentHeight = Math.max(editor.getContentHeight(), 1);
    ctx.fillStyle = color;
    for (const range of ranges) {
      if (range.length === 0) continue;
      const top = editor.getTopForLineNumber(
        Math.min(range.startLineNumber, model.getLineCount()), true);
      const bottom = editor.getBottomForLineNumber(
        Math.min(range.endLineNumberExclusive - 1, model.getLineCount()), true);
      const y = top / contentHeight * canvas.height;
      const h = Math.max(2 * ratio, (bottom - top) / contentHeight * canvas.height);
      ctx.fillRect(0, y, canvas.width, h);
      void lineHeight;
    }
  }

  dispose() {
    this.element.remove();
  }
}

// ---------------------------------------------------------------------
// Hide unchanged regions widget (`CollapsedCodeOverlayWidget`).
// Breadcrumbs need the document-symbol outline model, which is not
// ported; the widget shows the hidden-lines label only (recorded gap).

class CollapsedCodeWidget {
  constructor(editor, region, range, hide, options, onRevealLine) {
    this._editor = editor;
    this._region = region;
    this._range = range;
    this._hide = hide;
    this._options = options;
    this._onRevealLine = onRevealLine;
    const root = document.createElement('div');
    root.className = 'diff-hidden-lines-widget';
    root.style.position = 'absolute';
    this.element = root;
    const nodes = document.createElement('div');
    nodes.className = 'diff-hidden-lines';
    this._nodes = nodes;
    this._top = document.createElement('div');
    this._top.className = 'top';
    this._top.title = 'Click or drag to show more above';
    const center = document.createElement('div');
    center.className = 'center';
    center.style.display = 'flex';
    const toggle = document.createElement('div');
    toggle.className = 'disclosure-toggle';
    this._first = document.createElement('div');
    this._first.className = 'first';
    this._first.style.cssText = 'display:flex;align-items:center;flex-shrink:0;';
    const lineNumberControl = document.createElement('span');
    lineNumberControl.className = 'line-number-control';
    lineNumberControl.setAttribute('aria-hidden', 'true');
    const control = document.createElement('a');
    control.className = 'default-control';
    control.title = 'Show Unchanged Region';
    control.setAttribute('role', 'button');
    const icon = document.createElement('span');
    icon.className = 'codicon codicon-unfold';
    control.append(icon);
    control.addEventListener('click', () => region.showAll());
    this._first.append(lineNumberControl, control);
    this._others = document.createElement('div');
    this._others.className = 'content-row';
    this._others.style.cssText = 'display:flex;justify-content:center;align-items:center;';
    center.append(toggle, this._first, this._others);
    this._bottom = document.createElement('div');
    this._bottom.className = 'bottom';
    this._bottom.title = 'Click or drag to show more below';
    this._bottom.setAttribute('role', 'button');
    nodes.append(this._top, center, this._bottom);
    root.append(nodes);
    if (hide) {
      this._first.replaceChildren();
    }
    this._bindDrag(this._top, 'top');
    this._bindDrag(this._bottom, 'bottom');
    this.update();
  }

  _bindDrag(node, side) {
    node.addEventListener('mousedown', (e) => {
      if (e.button !== 0) return;
      node.classList.add('dragging');
      this._nodes.classList.add('dragging');
      e.preventDefault();
      const startY = e.clientY;
      let didMove = false;
      const region = this._region;
      const current = side === 'top'
        ? region.visibleLineCountTop : region.visibleLineCountBottom;
      region.isDragged = side;
      const move = (event) => {
        const delta = event.clientY - startY;
        didMove = didMove || Math.abs(delta) > 2;
        const lineDelta = Math.round(delta / (this._editor.getOption('lineHeight') || 20));
        if (side === 'top') {
          region.setState(
            Math.max(0, Math.min(current + lineDelta, region.getMaxVisibleLineCountTop())),
            region.visibleLineCountBottom);
        } else {
          const next = Math.max(
            0, Math.min(current - lineDelta, region.getMaxVisibleLineCountBottom()));
          if (next !== region.visibleLineCountBottom) {
            this._runWithLowerScrollAnchor(() => region.setState(
              region.visibleLineCountTop, next));
          }
        }
      };
      const up = () => {
        region.isDragged = undefined;
        if (!didMove) {
          if (side === 'top') {
            region.showMoreAbove(this._options.hideUnchangedRegionsRevealLineCount);
          } else {
            this._runWithLowerScrollAnchor(() => region.showMoreBelow(
              this._options.hideUnchangedRegionsRevealLineCount));
          }
        }
        node.classList.remove('dragging');
        this._nodes.classList.remove('dragging');
        window.removeEventListener('mousemove', move);
        window.removeEventListener('mouseup', up);
        this.update();
      };
      window.addEventListener('mousemove', move);
      window.addEventListener('mouseup', up);
    });
  }

  _runWithLowerScrollAnchor(update) {
    const anchorLine = this._range.endLineNumberExclusive;
    const editor = this._editor;
    const scrollTop = editor.getScrollTop();
    const top = this._topForLine(anchorLine);
    update();
    editor.setScrollTop(scrollTop + this._topForLine(anchorLine) - top);
  }
  _topForLine(lineNumber) {
    const editor = this._editor;
    return lineNumber > editor.getModel().getLineCount()
      ? editor.getContentHeight()
      : editor.getTopForLineNumber(lineNumber);
  }

  update() {
    const region = this._region;
    const fullyRevealed = region.visibleLineCountTop + region.visibleLineCountBottom
      === region.lineCount;
    this._bottom.classList.toggle('canMoveTop', !fullyRevealed);
    this._bottom.classList.toggle('canMoveBottom', region.visibleLineCountBottom > 0);
    this._top.classList.toggle('canMoveTop', region.visibleLineCountTop > 0);
    this._top.classList.toggle('canMoveBottom', !fullyRevealed);
    const domNode = this._editor.getDomNode();
    if (domNode) {
      domNode.classList.toggle('draggingUnchangedRegion', !!region.isDragged);
      if (region.isDragged === 'top') {
        domNode.classList.toggle('canMoveTop', region.visibleLineCountTop > 0);
        domNode.classList.toggle('canMoveBottom', !fullyRevealed);
      } else if (region.isDragged === 'bottom') {
        domNode.classList.toggle('canMoveTop', !fullyRevealed);
        domNode.classList.toggle('canMoveBottom', region.visibleLineCountBottom > 0);
      } else {
        domNode.classList.toggle('canMoveTop', false);
        domNode.classList.toggle('canMoveBottom', false);
      }
    }
    if (!this._hide) {
      this._first.style.width = `${this._editor.getLayoutInfo().contentLeft}px`;
      const lineCount = region.getHiddenModifiedRange().length;
      const span = document.createElement('span');
      span.title = 'Double click to unfold';
      span.textContent = `${lineCount} hidden lines`;
      span.addEventListener('dblclick', (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        region.showAll();
      });
      this._others.replaceChildren(span);
    } else {
      this._others.replaceChildren();
    }
  }

  dispose() {
    this.element.remove();
  }
}

class CompactCollapsedWidget {
  constructor(editor, region, hide) {
    this._region = region;
    this._hide = hide;
    const root = document.createElement('div');
    root.className = 'diff-hidden-lines-widget';
    root.style.position = 'absolute';
    this.element = root;
    const nodes = document.createElement('div');
    nodes.className = 'diff-hidden-lines-compact';
    const left = document.createElement('div');
    left.className = 'line-left';
    this._text = document.createElement('div');
    this._text.className = 'text';
    const right = document.createElement('div');
    right.className = 'line-right';
    nodes.append(left, this._text, right);
    if (hide) nodes.replaceChildren();
    root.append(nodes);
    this.update();
  }
  update() {
    if (!this._hide) {
      this._text.textContent = `${this._region.getHiddenModifiedRange().length} hidden lines`;
    }
  }
  dispose() { this.element.remove(); }
}

// ---------------------------------------------------------------------
// Moved blocks lines (`movedBlocksLinesFeature.js`), basic rendering.

class MovedBlocksLines {
  constructor(root, widget) {
    this._widget = widget;
    this.width = 0;
    this.element = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    this.element.setAttribute('class', 'moved-blocks-lines');
    root.append(this.element);
  }

  layout(originalLayout, modifiedLayout) {
    if (!originalLayout || !modifiedLayout) return;
    this.element.style.left = `${originalLayout.width - originalLayout.verticalScrollbarWidth}px`;
    this.element.style.height = `${originalLayout.height}px`;
    this.element.style.width = `${originalLayout.verticalScrollbarWidth
      + originalLayout.contentLeft - 4 + this.width}px`;
    void modifiedLayout;
  }

  render() {
    const widget = this._widget;
    const moves = widget._viewModel?.diff?.movedTexts || [];
    this.element.replaceChildren();
    if (!moves.length) {
      if (this.width !== 0) {
        this.width = 0;
        widget._layout();
      }
      return;
    }
    const original = widget.getOriginalEditor();
    const modified = widget.getModifiedEditor();
    const modifiedLayout = modified.getLayoutInfo();
    const lineAreaLeft = 14;
    const padding = 10;
    const lineAreaWidth = padding * 2;
    const width = lineAreaLeft + lineAreaWidth + (modifiedLayout.contentLeft - 4);
    const lines = moves.map((move) => {
      const centre = (range, editor) => (
        editor.getTopForLineNumber(range.startLineNumber, true)
        + editor.getTopForLineNumber(range.endLineNumberExclusive, true)) / 2;
      return {
        move,
        from: centre(move.lineRangeMapping.original, original) - original.getScrollTop(),
        to: centre(move.lineRangeMapping.modified, modified) - modified.getScrollTop(),
      };
    });
    for (const line of lines) {
      const verticalY = lineAreaLeft + padding;
      const arrowHeight = 15;
      const arrowWidth = 15;
      const rectWidth = modifiedLayout.glyphMarginWidth + modifiedLayout.lineNumbersWidth;
      const rectHeight = 18;
      const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
      rect.classList.add('arrow-rectangle');
      rect.setAttribute('x', `${width - rectWidth}`);
      rect.setAttribute('y', `${line.to - rectHeight / 2}`);
      rect.setAttribute('width', `${rectWidth}`);
      rect.setAttribute('height', `${rectHeight}`);
      this.element.append(rect);
      const g = document.createElementNS('http://www.w3.org/2000/svg', 'g');
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.setAttribute('d',
        `M 0 ${line.from} L ${verticalY} ${line.from} L ${verticalY} ${line.to} L ${width - arrowWidth} ${line.to}`);
      path.setAttribute('fill', 'none');
      if (line.move === widget._viewModel.activeMovedText) path.classList.add('currentMove');
      g.append(path);
      const arrow = document.createElementNS('http://www.w3.org/2000/svg', 'polygon');
      arrow.classList.add('arrow');
      if (line.move === widget._viewModel.activeMovedText) arrow.classList.add('currentMove');
      arrow.setAttribute('points',
        `${width - arrowWidth},${line.to - arrowHeight / 2} ${width},${line.to} ${width - arrowWidth},${line.to + arrowHeight / 2}`);
      g.append(arrow);
      this.element.append(g);
    }
    if (this.width !== lineAreaWidth) {
      this.width = lineAreaWidth;
      widget._layout();
    }
  }

  dispose() { this.element.remove(); }
}

// ---------------------------------------------------------------------
// Accessible diff viewer (`accessibleDiffViewer.js`), basic port:
// groups of differences with context, arrow-key navigation, close.

function computeAccessibleGroups(diffs, originalLineCount, modifiedLineCount) {
  const margin = 3;
  const groups = [];
  let current = [];
  for (const diff of diffs) {
    const last = current[current.length - 1];
    if (last && diff.modified.startLineNumber - last.modified.endLineNumberExclusive >= 2 * margin) {
      groups.push(current);
      current = [];
    }
    current.push(diff);
  }
  if (current.length) groups.push(current);
  return groups.map((g) => {
    const lines = [{ type: 'header' }];
    const origFullStart = Math.max(1, g[0].original.startLineNumber - margin);
    const origFullEnd = Math.min(
      g[g.length - 1].original.endLineNumberExclusive + margin, originalLineCount + 1);
    const modFullStart = Math.max(1, g[0].modified.startLineNumber - margin);
    const modFullEnd = Math.min(
      g[g.length - 1].modified.endLineNumberExclusive + margin, modifiedLineCount + 1);
    let origCursor = origFullStart;
    let modCursor = modFullStart;
    for (const diff of g) {
      while (origCursor < diff.original.startLineNumber) {
        lines.push({
          type: 'unchanged',
          originalLineNumber: origCursor,
          modifiedLineNumber: modCursor + (origCursor - origCursor),
        });
        origCursor++;
        modCursor++;
      }
      for (let line = diff.original.startLineNumber;
        line < diff.original.endLineNumberExclusive; line++) {
        lines.push({ type: 'deleted', diff, originalLineNumber: line });
      }
      for (let line = diff.modified.startLineNumber;
        line < diff.modified.endLineNumberExclusive; line++) {
        lines.push({ type: 'added', diff, modifiedLineNumber: line });
      }
      origCursor = diff.original.endLineNumberExclusive;
      modCursor = diff.modified.endLineNumberExclusive;
    }
    while (origCursor < origFullEnd) {
      lines.push({
        type: 'unchanged', originalLineNumber: origCursor, modifiedLineNumber: modCursor,
      });
      origCursor++;
      modCursor++;
    }
    void modFullEnd;
    const modifiedRange = g[0].modified.join(g[g.length - 1].modified);
    const originalRange = g[0].original.join(g[g.length - 1].original);
    // Monaco swaps the ranges here; the header reads them swapped.
    return { range: { original: modifiedRange, modified: originalRange }, lines };
  });
}

class AccessibleDiffViewer {
  constructor(container, widget) {
    this._container = container;
    this._widget = widget;
    this.visible = false;
    this._groups = [];
    this._groupIndex = 0;
    this._elementIndex = 0;
    container.style.visibility = 'hidden';
    container.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        this._goToLineDelta(1);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        this._goToLineDelta(-1);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        this.close();
      } else if (e.key === ' ' || e.key === 'Enter') {
        e.preventDefault();
        this._revealCurrent();
      }
    });
  }

  get _canClose() { return !this._widget._options.onlyShowAccessibleDiffViewer; }

  next() {
    if (!this.visible) this._show();
    else this._goToGroupDelta(1);
  }
  prev() {
    this._show();
    this._goToGroupDelta(-1);
  }
  close() {
    if (!this.visible) return;
    this.visible = false;
    this._container.style.visibility = 'hidden';
    this._container.replaceChildren();
    this._widget._accessibleVisibilityChanged();
  }

  _show() {
    if (this.visible) return;
    this.visible = true;
    this._updateGroups(true);
    this._render();
    this._widget._accessibleVisibilityChanged();
  }

  refresh() {
    if (!this.visible) return;
    this._updateGroups(false);
    this._render();
  }

  _updateGroups(fromPosition) {
    const viewModel = this._widget._viewModel;
    const diffs = viewModel?.diff?.mappings.map((m) => m.lineRangeMapping);
    if (!diffs) {
      this._groups = [];
      return;
    }
    this._groups = computeAccessibleGroups(
      diffs,
      viewModel.model.original.getLineCount(),
      viewModel.model.modified.getLineCount());
    if (fromPosition) {
      const position = this._widget.getModifiedEditor().getPosition();
      if (position) {
        const next = this._groups.findIndex(
          (g) => position.lineNumber < g.range.original.endLineNumberExclusive);
        if (next !== -1) this._groupIndex = next;
      }
    }
    this._groupIndex = Math.min(this._groupIndex, Math.max(0, this._groups.length - 1));
    this._elementIndex = 0;
  }

  _goToGroupDelta(delta) {
    if (this._groups.length <= 1) return;
    const length = this._groups.length;
    this._groupIndex = ((this._groupIndex + delta) % length + length) % length;
    this._elementIndex = 0;
    this._render();
  }
  _goToLineDelta(delta) {
    const group = this._groups[this._groupIndex];
    if (!group || group.lines.length <= 1) return;
    this._elementIndex = Math.min(
      Math.max(0, this._elementIndex + delta), group.lines.length - 1);
    this._render();
  }
  _currentElement() {
    return this._groups[this._groupIndex]?.lines[this._elementIndex];
  }
  _revealCurrent() {
    if (!this._canClose) return;
    const element = this._currentElement();
    this.close();
    if (!element) return;
    if (element.type === 'deleted') {
      const editor = this._widget.getOriginalEditor();
      const range = new Range(element.originalLineNumber, 1, element.originalLineNumber, 1);
      editor.revealRange(range);
      editor.setSelection(range);
      editor.focus();
    } else {
      const editor = this._widget.getModifiedEditor();
      if (element.type !== 'header') {
        const range = new Range(element.modifiedLineNumber, 1, element.modifiedLineNumber, 1);
        editor.revealRange(range);
        editor.setSelection(range);
      }
      editor.focus();
    }
  }

  _render() {
    const widget = this._widget;
    const container = this._container;
    container.className = 'monaco-component diff-review monaco-editor-background';
    container.style.visibility = 'visible';
    container.style.width = `${widget._width}px`;
    container.style.height = `${widget._height}px`;
    const scrollable = document.createElement('div');
    scrollable.setAttribute('class', 'monaco-scrollable-element ');
    scrollable.setAttribute('role', 'presentation');
    scrollable.style.cssText = 'position:relative;overflow:hidden;';
    const content = document.createElement('div');
    content.className = 'diff-review-content';
    content.setAttribute('role', 'code');
    content.style.cssText = `overflow:hidden;width:${widget._width}px;height:${widget._height}px;`;
    const table = document.createElement('div');
    table.className = 'diff-review-table';
    table.setAttribute('role', 'list');
    table.setAttribute('aria-label', 'Accessible Diff Viewer. Use arrow up and down to navigate.');
    const modified = widget.getModifiedEditor();
    const fontInfo = modified.getFontInfo();
    table.style.cssText = `font-family:${fontInfo.fontFamily};font-weight:${fontInfo.fontWeight};`
      + `font-size:${fontInfo.fontSize}px;font-feature-settings:${fontInfo.fontFeatureSettings};`
      + `line-height:${fontInfo.lineHeight}px;letter-spacing:${fontInfo.letterSpacing}px;`;
    content.append(table);
    scrollable.append(content);
    const actions = document.createElement('div');
    actions.className = 'diff-review-actions';
    if (this._canClose) {
      const actionBar = document.createElement('div');
      actionBar.className = 'monaco-action-bar';
      const actionsContainer = document.createElement('ul');
      actionsContainer.className = 'actions-container';
      actionsContainer.setAttribute('role', 'toolbar');
      const item = document.createElement('li');
      item.className = 'action-item';
      item.setAttribute('role', 'presentation');
      const label = document.createElement('a');
      label.className = 'action-label close-diff-review codicon codicon-close';
      label.setAttribute('role', 'button');
      label.setAttribute('aria-label', 'Close');
      label.tabIndex = 0;
      label.addEventListener('click', () => {
        this.close();
        modified.focus();
      });
      item.append(label);
      actionsContainer.append(item);
      actionBar.append(actionsContainer);
      actions.append(actionBar);
    }
    container.replaceChildren(scrollable, actions);

    const viewModel = widget._viewModel;
    if (!viewModel) return;
    const group = this._groups[this._groupIndex];
    if (!group) return;
    const lineHeight = modified.getOption('lineHeight') || 20;
    group.lines.forEach((element, index) => {
      const row = element.type === 'header'
        ? this._headerRow(group)
        : this._lineRow(element, lineHeight);
      row.tabIndex = index === this._elementIndex ? 0 : -1;
      row.addEventListener('focus', () => {
        if (this._elementIndex !== index) {
          this._elementIndex = index;
          this._selectCurrent();
        }
      });
      table.append(row);
      if (index === this._elementIndex) row.focus();
    });
    this._selectCurrent();
  }

  _selectCurrent() {
    const element = this._currentElement();
    if (element && element.type !== 'header') {
      const lineNumber = element.modifiedLineNumber ?? element.diff.modified.startLineNumber;
      this._widget.getModifiedEditor().setSelection(
        new Range(lineNumber, 1, lineNumber, 1));
    }
  }

  _headerRow(group) {
    const header = document.createElement('div');
    header.className = 'diff-review-row';
    header.setAttribute('role', 'listitem');
    const r = group.range;
    const ariaLines = (lines) => lines === 0 ? 'no lines changed'
      : lines === 1 ? '1 line changed' : `${lines} lines changed`;
    header.setAttribute('aria-label',
      `Difference ${this._groupIndex + 1} of ${this._groups.length}: `
      + `original line ${r.original.startLineNumber}, ${ariaLines(r.original.length)}, `
      + `modified line ${r.modified.startLineNumber}, ${ariaLines(r.modified.length)}`);
    const cell = document.createElement('div');
    cell.className = 'diff-review-cell diff-review-summary';
    cell.textContent = `${this._groupIndex + 1}/${this._groups.length}: `
      + `@@ -${r.original.startLineNumber},${r.original.length} `
      + `+${r.modified.startLineNumber},${r.modified.length} @@`;
    header.append(cell);
    return header;
  }

  _lineRow(element, lineHeight) {
    const widget = this._widget;
    const originalLayout = widget.getOriginalEditor().getLayoutInfo();
    const modifiedLayout = widget.getModifiedEditor().getLayoutInfo();
    const originalWidth = originalLayout.glyphMarginWidth + originalLayout.lineNumbersWidth;
    const modifiedWidth = 10 + modifiedLayout.glyphMarginWidth + modifiedLayout.lineNumbersWidth;
    let rowClass = 'diff-review-row';
    let extraClass = '';
    let iconClass = null;
    if (element.type === 'added') {
      rowClass += ' line-insert';
      extraClass = ' char-insert';
      iconClass = 'codicon codicon-diff-review-insert';
    } else if (element.type === 'deleted') {
      rowClass += ' line-delete';
      extraClass = ' char-delete';
      iconClass = 'codicon codicon-diff-review-remove';
    }
    const row = document.createElement('div');
    row.style.minWidth = `${widget._width}px`;
    row.className = rowClass;
    row.setAttribute('role', 'listitem');
    const cell = document.createElement('div');
    cell.className = 'diff-review-cell';
    cell.style.height = `${lineHeight}px`;
    row.append(cell);
    const originalNumber = document.createElement('span');
    originalNumber.style.cssText = `width:${originalWidth}px;min-width:${originalWidth}px;`;
    originalNumber.className = `diff-review-line-number${extraClass}`;
    originalNumber.textContent = element.originalLineNumber !== undefined
      ? String(element.originalLineNumber) : '\u00a0';
    cell.append(originalNumber);
    const modifiedNumber = document.createElement('span');
    modifiedNumber.style.cssText = `width:${modifiedWidth}px;min-width:${modifiedWidth}px;padding-right:10px;`;
    modifiedNumber.className = `diff-review-line-number${extraClass}`;
    modifiedNumber.textContent = element.modifiedLineNumber !== undefined
      ? String(element.modifiedLineNumber) : '\u00a0';
    cell.append(modifiedNumber);
    const spacer = document.createElement('span');
    spacer.className = 'diff-review-spacer';
    if (iconClass) {
      const icon = document.createElement('span');
      icon.className = iconClass;
      icon.textContent = '\u00a0\u00a0';
      spacer.append(icon);
    } else {
      spacer.textContent = '\u00a0\u00a0';
    }
    cell.append(spacer);
    const model = element.modifiedLineNumber !== undefined
      ? widget._viewModel.model.modified : widget._viewModel.model.original;
    const lineNumber = element.modifiedLineNumber ?? element.originalLineNumber;
    const text = model.getLineContent(lineNumber);
    const span = document.createElement('span');
    span.className = 'mtk1';
    span.textContent = text.replaceAll(' ', '\u00a0');
    cell.append(span);
    const content = text.length === 0 ? 'blank' : text;
    let ariaLabel = '';
    if (element.type === 'unchanged') {
      ariaLabel = element.originalLineNumber === element.modifiedLineNumber
        ? `${content} unchanged line ${element.originalLineNumber}`
        : `${content} original line ${element.originalLineNumber} modified line ${element.modifiedLineNumber}`;
    } else if (element.type === 'added') {
      ariaLabel = `+ ${content} modified line ${element.modifiedLineNumber}`;
    } else if (element.type === 'deleted') {
      ariaLabel = `- ${content} original line ${element.originalLineNumber}`;
    }
    row.setAttribute('aria-label', ariaLabel);
    return row;
  }
}

// ---------------------------------------------------------------------
// The widget (`DiffEditorWidget` + `DelegatingEditor` +
// `StandaloneDiffEditor2`).

const DIFF_ONLY_OPTIONS = new Set([
  'enableSplitViewResizing', 'splitViewDefaultRatio', 'renderSideBySide',
  'renderMarginRevertIcon', 'renderGutterMenu', 'maxComputationTime',
  'maxFileSize', 'ignoreTrimWhitespace', 'renderIndicators',
  'originalEditable', 'diffCodeLens', 'renderOverviewRuler',
  'diffWordWrap', 'diffAlgorithm', 'accessibilityVerbose', 'experimental',
  'hideUnchangedRegions', 'isInEmbeddedEditor', 'onlyShowAccessibleDiffViewer',
  'renderSideBySideInlineBreakpoint', 'useInlineViewWhenSpaceIsLimited',
  'compactMode', 'hideOriginalLineNumbers', 'originalAriaLabel',
  'modifiedAriaLabel', 'dimension', 'automaticLayout', 'model', 'value',
  'language',
]);

let diffEditorCounter = 0;
const diffEditors = new Set();
const diffEditorAdded = new Emitter();

export function getDiffEditors() {
  return [...diffEditors];
}
export function onDidCreateDiffEditor(listener, thisArgs, disposables) {
  return diffEditorAdded.event(listener, thisArgs, disposables);
}

class DiffEditorWidget {
  constructor(container, options = {}) {
    this._id = ++diffEditorCounter;
    this._container = container;
    this._disposed = false;
    this._viewModel = null;
    this._viewModelOwned = false;
    this._emitters = {
      updateDiff: new Emitter(),
      changeModel: new Emitter(),
      dispose: new Emitter(),
      contentSize: new Emitter(),
    };
    this.onDidUpdateDiff = this._emitters.updateDiff.event;
    this.onDidChangeModel = this._emitters.changeModel.event;
    // Monaco creates this emitter but never fires it.
    this.onDidDispose = this._emitters.dispose.event;
    this.onDidContentSizeChange = this._emitters.contentSize.event;

    this._options = new DiffEditorOptions(options, (changed) => this._optionsChanged(changed));
    this._automaticLayout = !!options.automaticLayout;

    const root = document.createElement('div');
    root.className = 'monaco-diff-editor side-by-side';
    root.style.cssText = 'position:relative;height:100%;';
    this._root = root;
    this._originalElement = document.createElement('div');
    this._originalElement.className = 'editor original';
    this._originalElement.style.cssText = 'position:absolute;height:100%;';
    this._modifiedElement = document.createElement('div');
    this._modifiedElement.className = 'editor modified';
    this._modifiedElement.style.cssText = 'position:absolute;height:100%;';
    this._accessibleElement = document.createElement('div');
    this._accessibleElement.className = 'accessibleDiffViewer';
    this._accessibleElement.style.cssText = 'position:absolute;height:100%;';
    root.append(this._originalElement, this._modifiedElement, this._accessibleElement);
    container.append(root);
    this._themeRegistration = registerEditorContainer(container);
    applyThemeOptions(options);

    const dimension = options.dimension;
    this._width = Math.max(5, dimension?.width ?? root.clientWidth);
    this._height = Math.max(5, dimension?.height ?? root.clientHeight);
    this._options._width = this._width;

    this._sashLayout = new SashLayout(this._options, {
      width: () => this._width - (this._overview ? OVERVIEW_WIDTH : 0),
      height: () => this._height,
    });
    this._gutter = null;
    this._overview = null;
    this._sash = null;
    this._gutterSash = null;
    this._movedLines = null;
    this._zoneIds = { original: [], modified: [] };
    this._hideWidgets = [];
    this._revertButtons = [];
    this._ignoreScrollSync = false;
    this._layingOut = false;
    this._listeners = [];

    this._original = createInnerEditor(
      this._originalElement, this._adjustOriginal(options));
    this._modified = createInnerEditor(
      this._modifiedElement, this._adjustModified(options));
    this._diffDecorations = {
      original: this._original.createDecorationsCollection(),
      modified: this._modified.createDecorationsCollection(),
    };
    this._hideDecorations = {
      original: this._original.createDecorationsCollection(),
      modified: this._modified.createDecorationsCollection(),
    };
    this._accessible = new AccessibleDiffViewer(this._accessibleElement, this);
    // Monaco's options autorun runs once with no changed options,
    // which resets the inner aria labels (construction-time
    // original/modified aria labels do not survive it).
    this._modified.updateOptions(this._adjustModified({}));
    this._original.updateOptions(this._adjustOriginal({}));

    this._syncFeatures();
    this._movedLines = new MovedBlocksLines(root, this);
    this._bindEditorEvents();
    this._setupSmoothResize();
    this._setupAutomaticLayout();
    this._layout();
    if (this._options.onlyShowAccessibleDiffViewer) this._accessible._show();

    diffEditors.add(this);
    diffEditorAdded.fire(this);
  }

  // -- identity ------------------------------------------------------
  getId() { return `vs.editor.IDiffEditor:v2:${this._id}`; }
  getEditorType() { return 'vs.editor.IDiffEditor'; }
  getContainerDomNode() { return this._container; }
  getOriginalEditor() { return this._original; }
  getModifiedEditor() { return this._modified; }
  get renderSideBySideInAutomaticMode() { return this._options.renderSideBySideInAutomaticMode; }
  get temporaryInlineMode() { return this._options.temporaryInlineMode; }
  get allUnchangedRegionsShown() {
    const regions = this._viewModel?.unchangedRegions ?? [];
    return regions.every((r) => r.visibleLineCountTop + r.visibleLineCountBottom >= r.lineCount);
  }

  // -- inner editor options -------------------------------------------
  _adjustSubEditor(changedOptions) {
    const result = {};
    for (const [key, value] of Object.entries(changedOptions || {})) {
      if (!DIFF_ONLY_OPTIONS.has(key)) result[key] = value;
    }
    result.model = null;
    result.inDiffEditor = true;
    result.automaticLayout = false;
    result.allowVariableLineHeights = false;
    result.allowVariableFonts = false;
    result.allowVariableFontsInAccessibilityMode = false;
    result.scrollbar = { ...(result.scrollbar || {}) };
    result.folding = false;
    result.codeLens = this._options.diffCodeLens;
    result.fixedOverflowWidgets = true;
    result.minimap = { ...(result.minimap || {}), enabled: false };
    result.stickyScroll = this._options.hideUnchangedRegions
      ? { enabled: false }
      : this._options.options.stickyScroll;
    return result;
  }

  _updateAriaLabel(ariaLabel) {
    // Standalone Monaco has no accessibility-help keybinding, so
    // the tip reads `use undefined ...` there; match it.
    const tip = ' use undefined to open the accessibility help.';
    if (!ariaLabel) ariaLabel = '';
    if (this._options.accessibilityVerbose) return ariaLabel + tip;
    if (ariaLabel) return ariaLabel.replaceAll(tip, '');
    return '';
  }

  _adjustOriginal(changedOptions) {
    const result = this._adjustSubEditor(changedOptions);
    const sideBySide = this._options.renderSideBySide;
    if (!sideBySide) {
      result.wordWrapOverride1 = 'off';
      result.wordWrapOverride2 = 'off';
      result.wordWrap = 'off';
      result.stickyScroll = { enabled: false };
      result.unicodeHighlight = {
        nonBasicASCII: false, ambiguousCharacters: false, invisibleCharacters: false,
      };
    } else {
      result.unicodeHighlight = this._options.options.unicodeHighlight || {};
      result.wordWrapOverride1 = this._options.diffWordWrap;
      result.wordWrapOverride2 = 'inherit';
      result.wordWrap = this._options.diffWordWrap === 'inherit'
        ? (this._options.options.wordWrap ?? 'off') : this._options.diffWordWrap;
    }
    result.glyphMargin = sideBySide;
    if (changedOptions?.originalAriaLabel) result.ariaLabel = changedOptions.originalAriaLabel;
    result.ariaLabel = this._updateAriaLabel(result.ariaLabel);
    result.readOnly = !this._options.originalEditable;
    result.dropIntoEditor = { enabled: !result.readOnly };
    result.revealHorizontalRightPadding = 15;
    result.extraEditorClassName = 'original-in-monaco-diff-editor';
    return result;
  }

  _adjustModified(changedOptions) {
    const result = this._adjustSubEditor(changedOptions);
    if (changedOptions?.modifiedAriaLabel) result.ariaLabel = changedOptions.modifiedAriaLabel;
    result.ariaLabel = this._updateAriaLabel(result.ariaLabel);
    result.wordWrapOverride1 = this._options.diffWordWrap;
    result.wordWrapOverride2 = 'inherit';
    result.wordWrap = this._options.diffWordWrap === 'inherit'
      ? (this._options.options.wordWrap ?? 'off') : this._options.diffWordWrap;
    result.glyphMargin = this._options.options.glyphMargin === true;
    result.revealHorizontalRightPadding = 15 + OVERVIEW_WIDTH;
    result.scrollbar.verticalHasArrows = false;
    if (result.dropIntoEditor === undefined) result.dropIntoEditor = { enabled: true };
    result.extraEditorClassName = 'modified-in-monaco-diff-editor';
    return result;
  }

  // -- options ---------------------------------------------------------
  updateOptions(newOptions) {
    applyThemeOptions(newOptions);
    if (typeof newOptions.automaticLayout !== 'undefined') {
      this._automaticLayout = !!newOptions.automaticLayout;
      this._setupAutomaticLayout();
    }
    this._options.updateOptions(newOptions);
  }

  _optionsChanged(changedOptions) {
    if (this._disposed || !this._original) return;
    this._modified.updateOptions(this._adjustModified(changedOptions));
    this._original.updateOptions(this._adjustOriginal(changedOptions));
    const computationKeys = [
      'diffAlgorithm', 'ignoreTrimWhitespace', 'maxComputationTime',
      'experimental', 'hideUnchangedRegions',
    ];
    if (computationKeys.some((key) => key in changedOptions)
      || ('renderSideBySide' in changedOptions
        && this._options.options.experimental.showMoves)) {
      this._viewModel?.optionsChanged();
    }
    if ('onlyShowAccessibleDiffViewer' in changedOptions) {
      if (this._options.onlyShowAccessibleDiffViewer) this._accessible._show();
      else this._accessible.close();
    }
    this._syncFeatures();
    this._layout();
    this._renderAll();
  }

  /** Gutter, overview, and sashes follow their options. */
  _syncFeatures() {
    const wantGutter = this._options.shouldRenderGutterMenu;
    if (wantGutter && !this._gutter) {
      this._gutter = new DiffGutter(this._root, this);
    } else if (!wantGutter && this._gutter) {
      this._gutter.dispose();
      this._gutter = null;
    }
    const wantOverview = this._options.options.renderOverviewRuler;
    if (wantOverview && !this._overview) {
      this._overview = new DiffOverviewRuler(this._root, this);
    } else if (!wantOverview && this._overview) {
      this._overview.dispose();
      this._root.classList.remove('has-diff-overview');
      this._overview = null;
    }
    const sideBySide = this._options.renderSideBySide;
    if (sideBySide && !this._sash) {
      this._sash = new DiffSash(
        this._root,
        () => this._sashLayout.sashLeft,
        () => this._height,
        () => this._options.enableSplitViewResizing,
        (left) => {
          this._sashLayout.setSashLeft(left);
          this._layout();
        },
        () => {
          this._sashLayout.resetSash();
          this._layout();
        });
    } else if (!sideBySide && this._sash) {
      this._sash.dispose();
      this._sash = null;
    }
    const wantGutterSash = sideBySide && !!this._gutter && this._gutter.width > 0;
    if (wantGutterSash && !this._gutterSash) {
      this._gutterSash = new DiffSash(
        this._root,
        () => this._sashLayout.sashLeft - GUTTER_WIDTH,
        () => this._height,
        () => this._options.enableSplitViewResizing,
        (left) => {
          this._sashLayout.setSashLeft(left + GUTTER_WIDTH);
          this._layout();
        },
        () => {
          this._sashLayout.resetSash();
          this._layout();
        });
    } else if (!wantGutterSash && this._gutterSash) {
      this._gutterSash.dispose();
      this._gutterSash = null;
    }
  }

  // -- layout ------------------------------------------------------------
  layout(dimension) {
    if (dimension) {
      this._width = Math.max(5, dimension.width);
      this._height = Math.max(5, dimension.height);
    } else {
      this._width = Math.max(5, this._root.clientWidth);
      this._height = Math.max(5, this._root.clientHeight);
    }
    this._layout();
  }

  _layout() {
    if (this._disposed || this._layingOut) return;
    this._layingOut = true;
    try {
      const fullWidth = this._width;
      const fullHeight = this._height;
      this._root.style.height = this._automaticLayout ? '100%' : `${fullHeight}px`;
      const showMovesBefore = this._options.showMoves;
      this._noteWidthForSmoothResize?.(fullWidth);
      this._options.setWidth(fullWidth, this._smoothResizeStartWidth);
      if (this._options.showMoves !== showMovesBefore) {
        this._viewModel?.optionsChanged();
      }
      this._syncFeatures();
      const sideBySide = this._options.renderSideBySide;
      this._root.classList.toggle('side-by-side', sideBySide);
      const gutterWidth = this._gutter?.width ?? 0;
      const overviewWidth = this._overview ? OVERVIEW_WIDTH : 0;
      let originalLeft;
      let originalWidth;
      let modifiedLeft;
      let modifiedWidth;
      let gutterLeft;
      if (sideBySide) {
        const sashLeft = this._sashLayout.sashLeft;
        const movedWidth = this._movedLines?.width ?? 0;
        originalLeft = 0;
        originalWidth = sashLeft - gutterWidth - movedWidth;
        gutterLeft = sashLeft - gutterWidth;
        modifiedLeft = sashLeft;
        modifiedWidth = fullWidth - modifiedLeft - overviewWidth;
      } else {
        gutterLeft = 0;
        originalLeft = gutterWidth;
        originalWidth = this._options.inlineViewHideOriginalLineNumbers
          ? 0
          : Math.max(5, this._original.getLayoutInfo().decorationsLeft);
        modifiedLeft = gutterWidth + originalWidth;
        modifiedWidth = fullWidth - modifiedLeft - overviewWidth;
      }
      this._originalElement.style.left = `${originalLeft}px`;
      this._originalElement.style.width = `${originalWidth}px`;
      this._original.layout({ width: originalWidth, height: fullHeight }, true);
      this._gutter?.layout(gutterLeft);
      this._modifiedElement.style.left = `${modifiedLeft}px`;
      this._modifiedElement.style.width = `${modifiedWidth}px`;
      this._modified.layout({ width: modifiedWidth, height: fullHeight }, true);
      const visibility = this._accessible?.visible ? 'hidden' : 'visible';
      this._originalElement.style.visibility = visibility;
      this._modifiedElement.style.visibility = visibility;
      this._sash?.layout();
      this._gutterSash?.layout();
      this._overview?.layout(fullWidth, fullHeight);
      this._movedLines?.layout(
        this._original.getLayoutInfo(), this._modified.getLayoutInfo());
      this._gutter?.render();
      if (this._accessible?.visible) this._accessible._render();
    } finally {
      this._layingOut = false;
    }
  }

  _setupAutomaticLayout() {
    this._resizeObserver?.disconnect();
    this._resizeObserver = null;
    if (!this._automaticLayout || typeof ResizeObserver === 'undefined') return;
    let first = true;
    this._resizeObserver = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (!rect) return;
      const width = Math.max(5, rect.width);
      const height = Math.max(5, rect.height);
      if (!first && width === this._width && height === this._height) return;
      first = false;
      this._width = width;
      this._height = height;
      this._layout();
    });
    this._resizeObserver.observe(this._container);
  }

  _setupSmoothResize() {
    // Monaco's temporary inline mode while a pointer-driven resize
    // crosses the breakpoint.
    let lastWidth;
    let resizeStartWidth;
    let windowResizeCount = 0;
    let pointerDriven = false;
    let pointerDown = false;
    let timer = 0;
    const finish = () => {
      if (pointerDown) {
        timer = setTimeout(finish, 200);
        return;
      }
      resizeStartWidth = undefined;
      this._smoothResizeStartWidth = undefined;
      windowResizeCount = 0;
      pointerDriven = false;
    };
    const schedule = () => {
      clearTimeout(timer);
      timer = setTimeout(finish, 200);
    };
    const onResize = () => {
      windowResizeCount++;
      schedule();
    };
    const onPointerDown = () => { pointerDown = true; };
    const onPointerUp = () => {
      if (!pointerDown) return;
      pointerDown = false;
      clearTimeout(timer);
      finish();
    };
    window.addEventListener('resize', onResize);
    window.addEventListener('mousedown', onPointerDown, true);
    window.addEventListener('mouseup', onPointerUp, true);
    window.addEventListener('touchstart', onPointerDown, true);
    window.addEventListener('touchend', onPointerUp, true);
    window.addEventListener('touchcancel', onPointerUp, true);
    this._listeners.push({
      dispose: () => {
        clearTimeout(timer);
        window.removeEventListener('resize', onResize);
        window.removeEventListener('mousedown', onPointerDown, true);
        window.removeEventListener('mouseup', onPointerUp, true);
        window.removeEventListener('touchstart', onPointerDown, true);
        window.removeEventListener('touchend', onPointerUp, true);
        window.removeEventListener('touchcancel', onPointerUp, true);
      },
    });
    this._noteWidthForSmoothResize = (width) => {
      if (lastWidth !== undefined && width !== lastWidth) {
        if (resizeStartWidth === undefined) resizeStartWidth = lastWidth;
        pointerDriven = pointerDriven || pointerDown;
        this._smoothResizeStartWidth = resizeStartWidth !== undefined
          && (pointerDriven || windowResizeCount > 1)
          ? resizeStartWidth : undefined;
        schedule();
      }
      lastWidth = width;
    };
  }

  // -- model -------------------------------------------------------------
  createViewModel(model) {
    const viewModel = new DiffEditorViewModel(model, this._options, () => {
      if (this._viewModel === viewModel) this._diffUpdated();
    });
    return viewModel;
  }

  getModel() {
    return this._viewModel?.model ?? null;
  }

  setModel(model) {
    const viewModel = !model ? null
      : 'model' in model ? model : this.createViewModel(model);
    this._setViewModel(viewModel, !!model && !('model' in model));
  }

  _setViewModel(viewModel, owned) {
    if (this._viewModel === viewModel) return;
    const previous = this._viewModel;
    const previousOwned = this._viewModelOwned;
    if (!viewModel && previous) this._accessible.close();
    if (previous?.model.original !== viewModel?.model.original
      || previous?.model.modified !== viewModel?.model.modified) {
      this._options.resetWidthBasedLayout();
    }
    this._viewModel = viewModel;
    this._viewModelOwned = owned;
    if (viewModel) viewModel._onRender = () => this._renderAll();
    this._options.setModel(viewModel);
    this._original.setModel(viewModel ? viewModel.model.original : null);
    this._modified.setModel(viewModel ? viewModel.model.modified : null);
    this._bindModelDispose(viewModel);
    if (!viewModel) {
      // Monaco fires onDidUpdateDiff before onDidChangeModel here.
      this._renderAll();
      this._emitters.updateDiff.fire();
      this._emitters.changeModel.fire();
    } else {
      this._renderAll();
      if (viewModel.diff) this._diffUpdated();
      this._emitters.changeModel.fire();
    }
    if (previous && previousOwned) {
      setTimeout(() => previous.dispose(), 0);
    }
    this._layout();
  }

  _bindModelDispose(viewModel) {
    for (const listener of this._modelDisposeListeners || []) listener.dispose();
    this._modelDisposeListeners = [];
    if (!viewModel) return;
    for (const model of [viewModel.model.original, viewModel.model.modified]) {
      this._modelDisposeListeners.push(model.onWillDispose(() => {
        console.error(new Error(
          'TextModel got disposed before DiffEditorWidget model got reset'));
        this.setModel(null);
      }));
    }
  }

  _diffUpdated() {
    if (this._disposed) return;
    this._renderAll();
    this._emitters.updateDiff.fire();
  }

  getLineChanges() {
    const diff = this._viewModel?.diff;
    if (!diff) return null;
    return toLineChanges(diff);
  }

  getDiffComputationResult() {
    const diff = this._viewModel?.diff;
    if (!diff) return null;
    return {
      changes: this.getLineChanges(),
      changes2: diff.mappings.map((m) => m.lineRangeMapping),
      identical: diff.identical,
      quitEarly: diff.quitEarly,
    };
  }

  async waitForDiff() {
    await this._viewModel?.waitForDiff();
  }

  getContentHeight() {
    return Math.max(this._modified.getContentHeight(), this._original.getContentHeight());
  }

  // -- rendering -----------------------------------------------------------
  _renderAll() {
    if (this._disposed || !this._original) return;
    const viewModel = this._viewModel;
    const decorations = computeDiffDecorations(viewModel, this._options);
    this._diffDecorations.original.set(decorations.originalDecorations);
    this._diffDecorations.modified.set(decorations.modifiedDecorations);
    this._updateHiddenAreasAndDecorations();
    this._updateViewZones();
    this._updateRevertButtons();
    this._gutter?.render();
    this._overview?.render();
    this._movedLines?.render();
    this._accessible?.refresh();
  }

  _visibleUnchangedRegions() {
    const regions = this._viewModel?.unchangedRegions ?? [];
    if (regions.length === 1
      && regions[0].modifiedLineNumber === 1
      && regions[0].lineCount === this._modified.getModel()?.getLineCount()) {
      return [];
    }
    return regions;
  }

  _updateHiddenAreasAndDecorations() {
    const regions = this._visibleUnchangedRegions();
    const unchangedLines = {
      description: 'unchanged lines',
      className: 'diff-unchanged-lines',
      isWholeLine: true,
    };
    const foldDecoration = {
      description: 'Fold Unchanged',
      glyphMarginHoverMessage: { value: 'Fold Unchanged Region' },
      glyphMarginClassName: 'fold-unchanged codicon codicon-fold',
      zIndex: 10001,
    };
    for (const side of ['original', 'modified']) {
      const editor = side === 'original' ? this._original : this._modified;
      const decorations = regions.map((r) => ({
        range: (side === 'original' ? r.originalUnchangedRange : r.modifiedUnchangedRange)
          .toInclusiveRange(),
        options: unchangedLines,
      }));
      for (const r of regions) {
        if (r.shouldHideControls()) {
          const line = side === 'original' ? r.originalLineNumber : r.modifiedLineNumber;
          decorations.push({
            range: new Range(line, 1, line, 1),
            options: foldDecoration,
          });
        }
      }
      this._hideDecorations[side].set(decorations);
      editor.setHiddenAreas(regions
        .map((r) => (side === 'original'
          ? r.getHiddenOriginalRange() : r.getHiddenModifiedRange()).toInclusiveRange())
        .filter(Boolean));
    }
  }

  _updateViewZones() {
    const viewModel = this._viewModel;
    const origZones = [];
    const modZones = [];
    for (const widget of this._hideWidgets) widget.dispose();
    this._hideWidgets = [];
    if (viewModel?.diff) {
      const sideBySide = this._options.renderSideBySide;
      const alignments = computeRangeAlignment(
        this._original, this._modified, viewModel.diff.mappings,
        new Set(this._zoneIds.original), new Set(this._zoneIds.modified),
        sideBySide);
      const lineHeight = this._modified.getOption('lineHeight') || 20;
      for (const alignment of alignments) {
        if (alignment.diff && !sideBySide
          && (!this._options.useTrueInlineDiffRendering
            || !allowsTrueInlineDiffRendering(alignment.diff))) {
          if (!alignment.originalRange.isEmpty) {
            const { node, minWidthInPx } = deletedCodeDomNode(
              this._original, alignment, lineHeight);
            const marginDomNode = document.createElement('div');
            marginDomNode.className = 'inline-deleted-margin-view-zone';
            const fontInfo = this._modified.getFontInfo();
            marginDomNode.style.cssText = `font-family:${fontInfo.fontFamily};`
              + `font-size:${fontInfo.fontSize}px;line-height:${fontInfo.lineHeight}px;`;
            if (this._options.renderIndicators) {
              const count = alignment.originalRange.length;
              for (let i = 0; i < count; i++) {
                const sign = document.createElement('div');
                sign.className = 'delete-sign codicon codicon-diff-remove';
                sign.setAttribute('style',
                  `position:absolute;top:${i * lineHeight}px;width:10px;height:${lineHeight}px;right:0;`);
                marginDomNode.append(sign);
              }
            }
            const lightbulb = document.createElement('div');
            lightbulb.className = 'codicon codicon-light-bulb lightbulb-glyph';
            lightbulb.style.visibility = 'hidden';
            marginDomNode.append(lightbulb);
            modZones.push({
              afterLineNumber: alignment.modifiedRange.startLineNumber - 1,
              domNode: node,
              heightInPx: alignment.originalRange.length * lineHeight,
              minWidthInPx,
              marginDomNode,
              showInHiddenAreas: true,
              suppressMouseDown: false,
            });
          }
          const marginDomNode = document.createElement('div');
          marginDomNode.className = 'gutter-delete';
          origZones.push({
            afterLineNumber: alignment.originalRange.endLineNumberExclusive - 1,
            domNode: fakeLinesDiv(),
            heightInPx: alignment.modifiedHeightInPx,
            marginDomNode,
            showInHiddenAreas: true,
            suppressMouseDown: true,
          });
        } else {
          const delta = alignment.modifiedHeightInPx - alignment.originalHeightInPx;
          if (delta > 0) {
            origZones.push({
              afterLineNumber: alignment.originalRange.endLineNumberExclusive - 1,
              domNode: fakeLinesDiv(),
              heightInPx: delta,
              showInHiddenAreas: true,
              suppressMouseDown: true,
            });
          } else {
            let marginDomNode;
            if (alignment.diff && alignment.diff.modified.isEmpty
              && this._options.shouldRenderOldRevertArrows) {
              const arrow = document.createElement('div');
              arrow.className = 'arrow-revert-change codicon codicon-arrow-right';
              arrow.addEventListener('mousedown', (e) => e.stopPropagation());
              const diff = alignment.diff;
              arrow.addEventListener('click', (e) => {
                e.stopPropagation();
                this.revert(diff);
              });
              marginDomNode = document.createElement('div');
              marginDomNode.append(arrow);
            }
            modZones.push({
              afterLineNumber: alignment.modifiedRange.endLineNumberExclusive - 1,
              domNode: fakeLinesDiv(),
              heightInPx: -delta,
              marginDomNode,
              showInHiddenAreas: true,
              suppressMouseDown: true,
            });
          }
        }
      }
      // Hide-unchanged placeholder zones with their overlay widgets.
      const regions = this._visibleUnchangedRegions();
      const compactMode = this._options.compactMode;
      regions.forEach((region, index) => {
        if (region.shouldHideControls()) return;
        if (compactMode && (index === 0 || index === regions.length - 1)) return;
        for (const side of ['original', 'modified']) {
          const editor = side === 'original' ? this._original : this._modified;
          const range = side === 'original'
            ? region.originalUnchangedRange : region.modifiedUnchangedRange;
          const hidden = side === 'original'
            ? region.getHiddenOriginalRange() : region.getHiddenModifiedRange();
          const height = compactMode ? 12 : 24;
          const widget = compactMode
            ? new CompactCollapsedWidget(editor, region, side === 'original' && !sideBySide)
            : new CollapsedCodeWidget(
              editor, region, range, side === 'original' && !sideBySide, this._options,
              (line) => viewModel.ensureModifiedLineIsVisible(line, 2));
          this._hideWidgets.push(widget);
          const overlay = editor.getDomNode().querySelector('.overlayWidgets')
            || editor.getDomNode();
          overlay.append(widget.element);
          const zone = {
            afterLineNumber: hidden.startLineNumber - 1,
            domNode: document.createElement('div'),
            heightInPx: height,
            showInHiddenAreas: true,
            onDomNodeTop: (top) => {
              widget.element.style.top = `${top}px`;
            },
            onComputedHeight: (computed) => {
              widget.element.style.height = `${computed}px`;
            },
          };
          (side === 'original' ? origZones : modZones).push(zone);
        }
      });
    }
    this._applyZones(this._original, 'original', origZones);
    this._applyZones(this._modified, 'modified', modZones);
    for (const widget of this._hideWidgets) widget.update();
  }

  _applyZones(editor, side, zones) {
    const oldIds = this._zoneIds[side];
    const newIds = [];
    editor.changeViewZones((accessor) => {
      for (const id of oldIds) accessor.removeZone(id);
      for (const zone of zones) newIds.push(accessor.addZone(zone));
    });
    this._zoneIds[side] = newIds;
  }

  _selectedDiffs() {
    const viewModel = this._viewModel;
    if (!viewModel?.diff) return [];
    const selections = this._modified.getSelections() || [];
    if (selections.every((s) => s.isEmpty())) return [];
    const selected = new pinned.LineRangeSet(
      selections.map((s) => pinned.LineRange.fromRangeInclusive(s)));
    const result = [];
    for (const { lineRangeMapping } of viewModel.diff.mappings) {
      if (!lineRangeMapping.innerChanges) continue;
      if (!selected.intersects(lineRangeMapping.modified)) continue;
      const rangeMappings = lineRangeMapping.innerChanges.filter((c) =>
        selections.some((s) => Range.areIntersecting(c.modifiedRange, s)));
      result.push({ mapping: lineRangeMapping, rangeMappings });
    }
    if (!result.length || result.every((r) => r.rangeMappings.length === 0)) return [];
    return result;
  }

  _updateRevertButtons() {
    for (const button of this._revertButtons) {
      this._modified.removeGlyphMarginWidget(button);
    }
    this._revertButtons = [];
    if (!this._options.shouldRenderOldRevertArrows) return;
    const viewModel = this._viewModel;
    if (!viewModel?.diff || viewModel.movedTextToCompare) return;
    const selected = this._selectedDiffs();
    const selectedMappings = new Set(selected.map((s) => s.mapping));
    const makeButton = (lineNumber, diffs, revertSelection) => {
      const domNode = document.createElement('div');
      domNode.className = 'revertButton';
      domNode.style.position = 'absolute';
      if (!this._modified.getOption('glyphMargin')) {
        domNode.style.display = 'none';
      } else {
        domNode.style.left = '0px';
        domNode.style.top = `${this._modified.getTopForLineNumber(lineNumber)
          - this._modified.getScrollTop()}px`;
      }
      domNode.title = revertSelection ? 'Revert Selected Changes' : 'Revert Change';
      const icon = document.createElement('span');
      icon.className = 'codicon codicon-arrow-right';
      domNode.append(icon);
      domNode.addEventListener('mousedown', (e) => {
        if (e.button !== 2) {
          e.stopPropagation();
          e.preventDefault();
        }
      });
      domNode.addEventListener('mouseup', (e) => {
        e.stopPropagation();
        e.preventDefault();
      });
      domNode.addEventListener('click', (e) => {
        if (Array.isArray(diffs)) this.revertRangeMappings(diffs);
        else this.revert(diffs);
        e.stopPropagation();
        e.preventDefault();
      });
      const button = {
        getId: () => `revertButton${lineNumber}-${revertSelection ? 'sel' : 'hunk'}`,
        getDomNode: () => domNode,
        getPosition: () => ({
          lane: 2,
          range: new Range(lineNumber, 1, lineNumber, 1),
          zIndex: 10001,
        }),
      };
      this._modified.addGlyphMarginWidget(button);
      this._revertButtons.push(button);
    };
    if (selected.length) {
      const selections = this._modified.getSelections();
      makeButton(
        selections[selections.length - 1].positionLineNumber,
        selected.flatMap((s) => s.rangeMappings), true);
    }
    for (const { lineRangeMapping } of viewModel.diff.mappings) {
      if (selectedMappings.has(lineRangeMapping)) continue;
      if (!lineRangeMapping.modified.isEmpty && lineRangeMapping.innerChanges) {
        makeButton(lineRangeMapping.modified.startLineNumber, lineRangeMapping, false);
      }
    }
  }

  _bindEditorEvents() {
    const syncScroll = (source, target) => (e) => {
      if (this._ignoreScrollSync) return;
      this._ignoreScrollSync = true;
      try {
        if (e.scrollLeftChanged) target.setScrollLeft(e.scrollLeft);
        if (e.scrollTopChanged) target.setScrollTop(e.scrollTop);
      } finally {
        this._ignoreScrollSync = false;
      }
      this._gutter?.render();
      this._overview?.render();
      this._movedLines?.render();
    };
    this._listeners.push(
      this._original.onDidScrollChange(syncScroll(this._original, this._modified)),
      this._modified.onDidScrollChange(syncScroll(this._modified, this._original)),
      this._modified.onDidChangeCursorPosition((e) => {
        if (e.reason !== 1) {
          for (const s of this._modified.getSelections() || []) {
            this._viewModel?.ensureModifiedLineIsVisible(s.getStartPosition().lineNumber, 0);
            this._viewModel?.ensureModifiedLineIsVisible(s.getEndPosition().lineNumber, 0);
          }
        }
        this._gutter?.render();
      }),
      this._original.onDidChangeCursorPosition((e) => {
        if (e.reason !== 1) {
          for (const s of this._original.getSelections() || []) {
            this._viewModel?.ensureOriginalLineIsVisible(s.getStartPosition().lineNumber, 0);
            this._viewModel?.ensureOriginalLineIsVisible(s.getEndPosition().lineNumber, 0);
          }
        }
      }),
      this._modified.onDidChangeCursorSelection(() => {
        this._gutter?.render();
        this._updateRevertButtons();
      }),
      this._modified.onMouseUp((event) => this._foldUnchangedMouseUp(event, 'modified')),
      this._original.onMouseUp((event) => this._foldUnchangedMouseUp(event, 'original')),
      onDidChangeTheme(() => this._overview?.render()),
    );
    for (const editor of [this._original, this._modified]) {
      this._listeners.push(editor.onDidContentSizeChange((e) => {
        this._emitters.contentSize.fire({
          contentHeight: this.getContentHeight(),
          contentWidth: this._original.getContentWidth()
            + this._modified.getContentWidth() + OVERVIEW_WIDTH,
          contentHeightChanged: e.contentHeightChanged,
          contentWidthChanged: e.contentWidthChanged,
        });
      }));
    }
  }

  _foldUnchangedMouseUp(event, side) {
    if (event.event?.rightButton || !event.target?.position) return;
    if (!event.target.element?.className?.includes?.('fold-unchanged')) return;
    const lineNumber = event.target.position.lineNumber;
    const region = this._viewModel?.unchangedRegions.find((r) =>
      (side === 'modified' ? r.modifiedUnchangedRange : r.originalUnchangedRange)
        .contains(lineNumber));
    if (!region) return;
    region.collapseAll();
    event.event.stopPropagation?.();
    event.event.preventDefault?.();
  }

  _accessibleVisibilityChanged() {
    this._layout();
  }

  // -- navigation / revert -------------------------------------------------
  _goTo(diff) {
    this._modified.setPosition(
      new Position(diff.lineRangeMapping.modified.startLineNumber, 1));
    this._modified.revealRangeInCenter(
      diff.lineRangeMapping.modified.toExclusiveRange());
  }

  goToDiff(target) {
    const diffs = this._viewModel?.diff?.mappings;
    if (!diffs || diffs.length === 0) return;
    const curLineNumber = this._modified.getPosition().lineNumber;
    let diff;
    if (target === 'next') {
      const modifiedLineCount = this._modified.getModel().getLineCount();
      diff = modifiedLineCount === curLineNumber
        ? diffs[0]
        : diffs.find((d) => d.lineRangeMapping.modified.startLineNumber > curLineNumber)
          ?? diffs[0];
    } else {
      diff = [...diffs].reverse()
        .find((d) => d.lineRangeMapping.modified.startLineNumber < curLineNumber)
        ?? diffs[diffs.length - 1];
    }
    this._goTo(diff);
  }

  revealFirstDiff() {
    const viewModel = this._viewModel;
    if (!viewModel) return;
    this.waitForDiff().then(() => {
      const diffs = viewModel.diff?.mappings;
      if (!diffs || diffs.length === 0) return;
      this._goTo(diffs[0]);
    });
  }

  accessibleDiffViewerNext() { this._accessible.next(); }
  accessibleDiffViewerPrev() { this._accessible.prev(); }

  revert(diff) {
    const viewModel = this._viewModel;
    if (!viewModel || !viewModel.isDiffUpToDate) return;
    this._modified.pushUndoStop();
    this._modified.executeEdits('diffEditor', [{
      range: diff.modified.toExclusiveRange(),
      text: viewModel.model.original.getValueInRange(diff.original.toExclusiveRange()),
    }]);
    this._modified.pushUndoStop();
  }

  revertRangeMappings(diffs) {
    const viewModel = this._viewModel;
    if (!viewModel || !viewModel.isDiffUpToDate) return;
    const changes = diffs.map((c) => ({
      range: c.modifiedRange,
      text: viewModel.model.original.getValueInRange(c.originalRange),
    }));
    this._modified.pushUndoStop();
    this._modified.executeEdits('diffEditor', changes);
    this._modified.pushUndoStop();
  }

  revertFocusedRangeMappings() {
    const viewModel = this._viewModel;
    if (!viewModel || !viewModel.isDiffUpToDate) return;
    const diffs = viewModel.diff?.mappings;
    if (!diffs || diffs.length === 0) return;
    if (!this._modified.hasTextFocus()) return;
    const curLineNumber = this._modified.getPosition().lineNumber;
    const selection = this._modified.getSelection();
    const selectedRange = pinned.LineRange.fromRange(
      selection || new Range(curLineNumber, 0, curLineNumber, 0));
    const diffsToRevert = diffs.filter((d) =>
      d.lineRangeMapping.modified.intersect(selectedRange));
    this._modified.pushUndoStop();
    this._modified.executeEdits('diffEditor', diffsToRevert.map((d) => ({
      range: d.lineRangeMapping.modified.toExclusiveRange(),
      text: viewModel.model.original.getValueInRange(
        d.lineRangeMapping.original.toExclusiveRange()),
    })));
    this._modified.pushUndoStop();
  }

  mapToOtherSide() {
    const isModifiedFocus = this._modified.hasWidgetFocus();
    const source = isModifiedFocus ? this._modified : this._original;
    const destination = isModifiedFocus ? this._original : this._modified;
    let destinationSelection;
    const sourceSelection = source.getSelection();
    if (sourceSelection && pinned) {
      const mappings = this._viewModel?.diff?.mappings.map((m) =>
        isModifiedFocus ? m.lineRangeMapping.flip() : m.lineRangeMapping);
      if (mappings) {
        const start = translatePosition(sourceSelection.getStartPosition(), mappings);
        const end = translatePosition(sourceSelection.getEndPosition(), mappings);
        destinationSelection = Range.plusRange(start, end);
      }
    }
    return { destination, destinationSelection };
  }

  switchSide() {
    const { destination, destinationSelection } = this.mapToOtherSide();
    destination.focus();
    if (destinationSelection) destination.setSelection(destinationSelection);
  }

  exitCompareMove() {
    if (!this._viewModel) return;
    this._viewModel.movedTextToCompare = undefined;
    this._renderAll();
  }

  collapseAllUnchangedRegions() {
    for (const region of this._viewModel?.unchangedRegions ?? []) region.collapseAll();
  }
  showAllUnchangedRegions() {
    for (const region of this._viewModel?.unchangedRegions ?? []) region.showAll();
  }

  handleInitialized() {
    this._original.handleInitialized?.();
    this._modified.handleInitialized?.();
  }

  // -- view state -------------------------------------------------------------
  saveViewState() {
    return {
      original: this._original.saveViewState(),
      modified: this._modified.saveViewState(),
      modelState: this._viewModel?.serializeState(),
    };
  }
  restoreViewState(state) {
    if (state && state.original && state.modified) {
      this._original.restoreViewState(state.original);
      this._modified.restoreViewState(state.modified);
      if (state.modelState) this._viewModel?.restoreSerializedState(state.modelState);
    }
  }

  // -- delegating to the modified editor ---------------------------------------
  getVisibleColumnFromPosition(position) {
    return this._modified.getVisibleColumnFromPosition(position);
  }
  getPosition() { return this._modified.getPosition(); }
  setPosition(position, source = 'api') { this._modified.setPosition(position, source); }
  revealLine(lineNumber, scrollType) { this._modified.revealLine(lineNumber, scrollType); }
  revealLineInCenter(lineNumber, scrollType) {
    this._modified.revealLineInCenter(lineNumber, scrollType);
  }
  revealLineInCenterIfOutsideViewport(lineNumber, scrollType) {
    this._modified.revealLineInCenterIfOutsideViewport(lineNumber, scrollType);
  }
  revealLineNearTop(lineNumber, scrollType) {
    this._modified.revealLineNearTop(lineNumber, scrollType);
  }
  revealPosition(position, scrollType) { this._modified.revealPosition(position, scrollType); }
  revealPositionInCenter(position, scrollType) {
    this._modified.revealPositionInCenter(position, scrollType);
  }
  revealPositionInCenterIfOutsideViewport(position, scrollType) {
    this._modified.revealPositionInCenterIfOutsideViewport(position, scrollType);
  }
  revealPositionNearTop(position, scrollType) {
    this._modified.revealPositionNearTop(position, scrollType);
  }
  getSelection() { return this._modified.getSelection(); }
  getSelections() { return this._modified.getSelections(); }
  setSelection(something, source = 'api') { this._modified.setSelection(something, source); }
  setSelections(ranges, source = 'api') { this._modified.setSelections(ranges, source); }
  revealLines(start, end, scrollType) { this._modified.revealLines(start, end, scrollType); }
  revealLinesInCenter(start, end, scrollType) {
    this._modified.revealLinesInCenter(start, end, scrollType);
  }
  revealLinesInCenterIfOutsideViewport(start, end, scrollType) {
    this._modified.revealLinesInCenterIfOutsideViewport(start, end, scrollType);
  }
  revealLinesNearTop(start, end, scrollType) {
    this._modified.revealLinesNearTop(start, end, scrollType);
  }
  revealRange(range, scrollType, revealVerticalInCenter, revealHorizontal) {
    this._modified.revealRange(range, scrollType, revealVerticalInCenter, revealHorizontal);
  }
  revealRangeInCenter(range, scrollType) {
    this._modified.revealRangeInCenter(range, scrollType);
  }
  revealRangeInCenterIfOutsideViewport(range, scrollType) {
    this._modified.revealRangeInCenterIfOutsideViewport(range, scrollType);
  }
  revealRangeNearTop(range, scrollType) { this._modified.revealRangeNearTop(range, scrollType); }
  revealRangeNearTopIfOutsideViewport(range, scrollType) {
    this._modified.revealRangeNearTopIfOutsideViewport(range, scrollType);
  }
  revealRangeAtTop(range, scrollType) { this._modified.revealRangeAtTop(range, scrollType); }
  getSupportedActions() { return this._modified.getSupportedActions(); }
  focus() { this._modified.focus(); }
  hasTextFocus() {
    return this._original.hasTextFocus() || this._modified.hasTextFocus();
  }
  trigger(source, handlerId, payload) {
    switch (handlerId) {
      case 'diffEditor.revert':
        this.revertFocusedRangeMappings();
        return;
      case 'diffEditor.switchSide':
        this.switchSide();
        return;
      case 'diffEditor.exitCompareMove':
        this.exitCompareMove();
        return;
      case 'diffEditor.collapseAllUnchangedRegions':
        this.collapseAllUnchangedRegions();
        return;
      case 'diffEditor.showAllUnchangedRegions':
        this.showAllUnchangedRegions();
        return;
      case 'diffEditor.toggleCollapseUnchangedRegions':
        this.updateOptions({
          hideUnchangedRegions: { enabled: !this._options.hideUnchangedRegions },
        });
        return;
      case 'diffEditor.toggleShowMovedCodeBlocks':
        this.updateOptions({
          experimental: { showMoves: !this._options.options.experimental.showMoves },
        });
        return;
      case 'diffEditor.toggleUseInlineViewWhenSpaceIsLimited':
        this.updateOptions({
          useInlineViewWhenSpaceIsLimited:
            !this._options.options.useInlineViewWhenSpaceIsLimited,
        });
        return;
      case 'editor.action.accessibleDiffViewer.next':
      case 'editor.action.diffReview.next':
        this.accessibleDiffViewerNext();
        return;
      case 'editor.action.accessibleDiffViewer.prev':
      case 'editor.action.diffReview.prev':
        this.accessibleDiffViewerPrev();
        return;
      default:
        this._modified.trigger(source, handlerId, payload);
    }
  }
  createDecorationsCollection(decorations) {
    return this._modified.createDecorationsCollection(decorations);
  }
  changeDecorations(callback) { return this._modified.changeDecorations(callback); }
  addCommand(keybinding, handler, context) {
    return this._modified.addCommand(keybinding, handler, context);
  }
  createContextKey(key, defaultValue) {
    return this._modified.createContextKey(key, defaultValue);
  }
  addAction(descriptor) { return this._modified.addAction(descriptor); }

  dispose() {
    if (this._disposed) return;
    this._disposed = true;
    diffEditors.delete(this);
    this._resizeObserver?.disconnect();
    for (const listener of this._listeners) listener.dispose();
    for (const listener of this._modelDisposeListeners || []) listener.dispose();
    if (this._viewModel && this._viewModelOwned) this._viewModel.dispose();
    this._viewModel = null;
    for (const widget of this._hideWidgets) widget.dispose();
    this._gutter?.dispose();
    this._overview?.dispose();
    this._sash?.dispose();
    this._gutterSash?.dispose();
    this._movedLines?.dispose();
    this._original.dispose();
    this._modified.dispose();
    this._themeRegistration?.dispose();
    this._root.remove();
  }
}

function translatePosition(position, mappings) {
  // `translatePosition` from diffEditor/utils.js, simplified to the
  // line mapping arithmetic.
  let lineDelta = 0;
  for (const mapping of mappings) {
    if (position.lineNumber < mapping.original.startLineNumber) break;
    if (position.lineNumber < mapping.original.endLineNumberExclusive) {
      const inner = mapping.innerChanges?.find((c) =>
        position.lineNumber >= c.originalRange.startLineNumber
        && position.lineNumber <= c.originalRange.endLineNumber);
      if (inner) {
        return new Range(
          inner.modifiedRange.startLineNumber, inner.modifiedRange.startColumn,
          inner.modifiedRange.endLineNumber, inner.modifiedRange.endColumn);
      }
      const line = mapping.modified.startLineNumber
        + Math.min(position.lineNumber - mapping.original.startLineNumber,
          Math.max(0, mapping.modified.length - 1));
      return new Range(line, position.column, line, position.column);
    }
    lineDelta += mapping.modified.length - mapping.original.length;
  }
  const line = position.lineNumber + lineDelta;
  return new Range(line, position.column, line, position.column);
}

export function createDiffEditor(domElement, options, override) {
  void override;
  return new DiffEditorWidget(domElement, options || {});
}

// ---------------------------------------------------------------------
// Multi-file diff editor (`MultiDiffEditorWidget`, variant
// `noCardsNonCompact`). Monaco's standalone wrapper exposes no way to
// set models — it renders the loading placeholder forever — so the
// initial DOM matches Monaco and `setViewModel`/`setModel` are a
// Rustaco extension rendering one diff editor per file entry.

class MultiFileDiffEditor {
  constructor(container, options = {}) {
    this._container = container;
    this._options = options;
    this._disposed = false;
    this._entries = [];
    this._viewModel = undefined;
    this._themeRegistration = registerEditorContainer(container);
    applyThemeOptions(options);
    const root = document.createElement('div');
    root.className = 'monaco-component multiDiffEditor multiDiffEditor-standard';
    this._root = root;
    const scrollWrapper = document.createElement('div');
    const scrollable = document.createElement('div');
    scrollable.setAttribute('class', 'monaco-scrollable-element ');
    scrollable.setAttribute('role', 'presentation');
    scrollable.style.cssText = 'position:relative;overflow:hidden;';
    this._scrollContent = document.createElement('div');
    this._scrollContent.className = 'scrollContent';
    const height = container.clientHeight || 400;
    this._scrollContent.style.cssText = `overflow:hidden;height:${height}px;overflow-y:auto;`;
    const spacer = document.createElement('div');
    spacer.style.cssText = 'overflow:hidden;position:relative;height:0px;transform:translateY(0px);';
    const editorPlaceholder = document.createElement('div');
    editorPlaceholder.className = 'monaco-editor';
    this._entriesElement = document.createElement('div');
    this._scrollContent.append(spacer, editorPlaceholder);
    scrollable.append(this._scrollContent);
    for (const orientation of ['horizontal', 'vertical']) {
      const scrollbar = document.createElement('div');
      scrollbar.setAttribute('role', 'presentation');
      scrollbar.setAttribute('aria-hidden', 'true');
      scrollbar.className = `invisible scrollbar ${orientation}`;
      scrollbar.style.cssText = orientation === 'horizontal'
        ? 'position:absolute;width:100%;height:10px;left:0px;bottom:0px;'
        : 'position:absolute;width:14px;height:100%;right:0px;top:0px;';
      const slider = document.createElement('div');
      slider.className = 'slider';
      slider.style.cssText = orientation === 'horizontal'
        ? 'position:absolute;top:0px;left:0px;height:10px;transform:translate3d(0px, 0px, 0px);'
        : 'position:absolute;top:0px;left:0px;width:14px;transform:translate3d(0px, 0px, 0px);';
      scrollbar.append(slider);
      scrollable.append(scrollbar);
    }
    scrollWrapper.append(scrollable);
    this._placeholder = document.createElement('div');
    this._placeholder.className = 'placeholder visible';
    this._placeholder.textContent = 'Loading...';
    root.append(scrollWrapper, this._placeholder);
    container.append(root);
  }

  getContainerDomNode() { return this._container; }
  getViewModel() { return this._viewModel; }
  getDiffEditors() { return this._entries.map((entry) => entry.diffEditor); }
  get activeControl() { return this._entries[0]?.diffEditor; }

  /**
   * Extension API: `items` is an array of
   * `{ original, modified, originalUri?, modifiedUri?, label?,
   *    collapsed?, diffEditorOptions? }` (text models), or
   * `{ model: { original, modified }, ... }`.
   */
  setViewModel(viewModel) {
    this._viewModel = viewModel;
    const items = Array.isArray(viewModel) ? viewModel : viewModel?.items || [];
    this._setItems(items);
  }
  setModel(model) {
    this.setViewModel(model);
  }

  _setItems(items) {
    for (const entry of this._entries) entry.diffEditor.dispose();
    this._entries = [];
    if (!this._entriesElement.parentElement) {
      this._scrollContent.append(this._entriesElement);
    }
    this._entriesElement.replaceChildren();
    this._placeholder.classList.toggle('visible', items.length === 0);
    this._placeholder.textContent = items.length === 0 ? 'Loading...' : '';
    const width = this._container.clientWidth || 1000;
    for (const item of items) {
      const model = item.model || item;
      const originalUri = item.originalUri || model.original?.uri;
      const modifiedUri = item.modifiedUri || model.modified?.uri;
      const label = item.label
        || modifiedUri?.path?.split('/').pop()
        || originalUri?.path?.split('/').pop()
        || '';
      const entryElement = document.createElement('div');
      entryElement.className = 'multiDiffEntry';
      const header = document.createElement('div');
      header.className = 'header';
      header.style.height = '40px';
      const headerContent = document.createElement('div');
      headerContent.className = 'header-content';
      const collapseButton = document.createElement('div');
      collapseButton.className = 'collapse-button';
      const collapseIcon = document.createElement('span');
      collapseIcon.className = `codicon codicon-${item.collapsed ? 'chevron-right' : 'chevron-down'}`;
      collapseButton.append(collapseIcon);
      const filePath = document.createElement('div');
      filePath.className = 'file-path';
      const modifiedTitle = document.createElement('div');
      modifiedTitle.className = 'title modified show-file-icons';
      modifiedTitle.textContent = label;
      const status = document.createElement('div');
      const statusLetter = !model.original ? 'A' : !model.modified ? 'D' : 'M';
      status.className = `status ${statusLetter === 'A' ? 'added' : statusLetter === 'D' ? 'deleted' : 'modified'}`;
      status.textContent = statusLetter;
      const originalTitle = document.createElement('div');
      originalTitle.className = 'title original show-file-icons';
      const originalLabel = originalUri?.path?.split('/').pop() || '';
      if (originalLabel && originalLabel !== label) originalTitle.textContent = originalLabel;
      filePath.append(modifiedTitle, status, originalTitle);
      const actions = document.createElement('div');
      actions.className = 'actions';
      headerContent.append(collapseButton, filePath, actions);
      header.append(headerContent);
      const editorParent = document.createElement('div');
      editorParent.className = 'editorParent';
      const editorContainer = document.createElement('div');
      editorContainer.className = 'editorContainer';
      const lineCount = Math.max(
        model.original?.getLineCount() || 0, model.modified?.getLineCount() || 0);
      const editorHeight = Math.min(400, Math.max(100, lineCount * 20 + 40));
      editorContainer.style.cssText = `width:${Math.max(0, width - 18)}px;height:${editorHeight}px;`;
      const binaryPlaceholder = document.createElement('div');
      binaryPlaceholder.className = 'binary-file-placeholder';
      binaryPlaceholder.setAttribute('role', 'group');
      binaryPlaceholder.setAttribute('aria-label', 'Binary file changed');
      binaryPlaceholder.style.display = 'none';
      const binaryContent = document.createElement('span');
      binaryContent.textContent = 'Binary file changed';
      const binaryActions = document.createElement('div');
      binaryActions.className = 'actions';
      binaryPlaceholder.append(binaryContent, binaryActions);
      editorParent.append(editorContainer, binaryPlaceholder);
      entryElement.append(header, editorParent);
      this._entriesElement.append(entryElement);
      const diffEditor = createDiffEditor(editorContainer, {
        ...this._options,
        ...(item.diffEditorOptions || {}),
        dimension: { width: Math.max(0, width - 18), height: editorHeight },
      });
      if (model.original && model.modified) {
        diffEditor.setModel({ original: model.original, modified: model.modified });
      }
      const entry = { item, diffEditor, element: entryElement, editorContainer, collapsed: !!item.collapsed };
      if (entry.collapsed) editorParent.style.display = 'none';
      collapseButton.addEventListener('click', () => {
        entry.collapsed = !entry.collapsed;
        editorParent.style.display = entry.collapsed ? 'none' : '';
        collapseIcon.className = `codicon codicon-${entry.collapsed ? 'chevron-right' : 'chevron-down'}`;
        if (!entry.collapsed) diffEditor.layout();
      });
      this._entries.push(entry);
    }
  }

  layout(dimension) {
    const width = dimension?.width ?? this._container.clientWidth;
    const height = dimension?.height ?? this._container.clientHeight;
    if (height) this._scrollContent.style.height = `${height}px`;
    for (const entry of this._entries) {
      const editorHeight = entry.editorContainer.clientHeight;
      entry.editorContainer.style.width = `${Math.max(0, width - 18)}px`;
      entry.diffEditor.layout({ width: Math.max(0, width - 18), height: editorHeight });
    }
  }

  updateOptions(options) {
    this._options = { ...this._options, ...options };
    applyThemeOptions(options);
    for (const entry of this._entries) entry.diffEditor.updateOptions(options);
  }

  dispose() {
    if (this._disposed) return;
    this._disposed = true;
    for (const entry of this._entries) entry.diffEditor.dispose();
    this._entries = [];
    this._themeRegistration?.dispose();
    this._root.remove();
  }
}

export function createMultiFileDiffEditor(domElement, override) {
  void override;
  return new MultiFileDiffEditor(domElement, {});
}
