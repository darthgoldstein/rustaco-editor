// The options of decorations as Monaco keeps them (`ModelDecorationOptions` in `textModel.js`).

import { GlyphMarginLane, OverviewRulerLane } from './enums.js';

const LINE_HEIGHT_CEILING = 300;

const cleanClassName = (className) => className.replace(/[^a-z0-9\-_]/gi, ' ');
const cleaned = (className) => (className ? cleanClassName(className) : null);

const ATTRIBUTE_ESCAPES = { '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;', '&': '&amp;' };
const attributeValue = (text) => text.replace(/[<>"'&]/g, (c) => ATTRIBUTE_ESCAPES[c]);

class DecorationColors {
  constructor(options) {
    this.color = options.color || '';
    this.darkColor = options.darkColor || '';
  }
}

class ModelDecorationOverviewRulerOptions extends DecorationColors {
  constructor(options) {
    super(options);
    this._resolvedColor = null;
    this.position = typeof options.position === 'number' ? options.position : OverviewRulerLane.Center;
  }
}

class ModelDecorationMinimapOptions extends DecorationColors {
  constructor(options) {
    super(options);
    this.position = options.position;
    this.sectionHeaderStyle = options.sectionHeaderStyle ?? null;
    this.sectionHeaderText = options.sectionHeaderText ?? null;
  }
}

class ModelDecorationGlyphMarginOptions {
  constructor(options) {
    this.position = options?.position ?? GlyphMarginLane.Center;
    this.persistLane = options?.persistLane;
  }
}

class ModelDecorationInjectedTextOptions {
  static from(options) {
    return options instanceof this ? options : new this(options);
  }

  constructor(options) {
    this.content = options.content || '';
    this.tokens = options.tokens ?? null;
    this.inlineClassName = options.inlineClassName || null;
    this.inlineClassNameAffectsLetterSpacing = options.inlineClassNameAffectsLetterSpacing || false;
    this.widthInEm = Number.isFinite(options.widthInEm) && options.widthInEm >= 0 ? options.widthInEm : undefined;
    this.attachedData = options.attachedData || null;
    this.cursorStops = options.cursorStops || null;
  }
}

export class ModelDecorationOptions {
  static from(options) {
    return options instanceof this ? options : new this(options);
  }

  constructor(options) {
    this.description = options.description;
    this.blockClassName = cleaned(options.blockClassName);
    this.blockDoesNotCollapse = options.blockDoesNotCollapse ?? null;
    this.blockIsAfterEnd = options.blockIsAfterEnd ?? null;
    this.blockPadding = options.blockPadding ?? null;
    this.stickiness = options.stickiness || 0;
    this.zIndex = options.zIndex || 0;
    this.className = cleaned(options.className);
    this.shouldFillLineOnLineBreak = options.shouldFillLineOnLineBreak ?? null;
    this.hoverMessage = options.hoverMessage || null;
    this.glyphMarginHoverMessage = options.glyphMarginHoverMessage || null;
    this.lineNumberHoverMessage = options.lineNumberHoverMessage || null;
    this.isWholeLine = options.isWholeLine || false;
    this.lineHeight = options.lineHeight ? Math.min(options.lineHeight, LINE_HEIGHT_CEILING) : null;
    this.fontSize = options.fontSize || null;
    this.affectsFont = !!options.fontSize || !!options.fontFamily || !!options.fontWeight || !!options.fontStyle;
    this.showIfCollapsed = options.showIfCollapsed || false;
    this.collapseOnReplaceEdit = options.collapseOnReplaceEdit || false;
    this.overviewRuler = options.overviewRuler ? new ModelDecorationOverviewRulerOptions(options.overviewRuler) : null;
    this.minimap = options.minimap ? new ModelDecorationMinimapOptions(options.minimap) : null;
    this.glyphMargin = options.glyphMarginClassName ? new ModelDecorationGlyphMarginOptions(options.glyphMargin) : null;
    this.glyphMarginClassName = cleaned(options.glyphMarginClassName);
    this.linesDecorationsClassName = cleaned(options.linesDecorationsClassName);
    this.lineNumberClassName = cleaned(options.lineNumberClassName);
    this.linesDecorationsTooltip = options.linesDecorationsTooltip
      ? attributeValue(options.linesDecorationsTooltip)
      : null;
    this.firstLineDecorationClassName = cleaned(options.firstLineDecorationClassName);
    this.marginClassName = cleaned(options.marginClassName);
    this.inlineClassName = cleaned(options.inlineClassName);
    this.inlineClassNameAffectsLetterSpacing = options.inlineClassNameAffectsLetterSpacing || false;
    this.beforeContentClassName = cleaned(options.beforeContentClassName);
    this.afterContentClassName = cleaned(options.afterContentClassName);
    this.after = options.after ? ModelDecorationInjectedTextOptions.from(options.after) : null;
    this.before = options.before ? ModelDecorationInjectedTextOptions.from(options.before) : null;
    this.hideInCommentTokens = options.hideInCommentTokens ?? false;
    this.hideInStringTokens = options.hideInStringTokens ?? false;
    this.textDirection = options.textDirection ?? null;
  }
}

/** A color for the core, which only asks whether there is one. A theme color is an object with an id. */
const coreColor = (color) => (typeof color === 'object' && color ? String(color.id) : String(color));
const coreNumber = (value) => (Number.isFinite(value) ? value : undefined);

function coreText(text) {
  if (!text) return undefined;
  return {
    content: String(text.content),
    inlineClassName: text.inlineClassName,
    inlineClassNameAffectsLetterSpacing: !!text.inlineClassNameAffectsLetterSpacing,
    widthInEm: text.widthInEm,
    cursorStops: coreNumber(text.cursorStops),
  };
}

/** What the core needs to know of the options: all that decides which events, trees and filters a decoration is in. */
export function coreOptions(options) {
  const { overviewRuler, minimap } = options;
  return {
    description: options.description === undefined ? undefined : String(options.description),
    stickiness: options.stickiness,
    zIndex: Math.trunc(coreNumber(options.zIndex) ?? 0),
    className: options.className,
    isWholeLine: !!options.isWholeLine,
    showIfCollapsed: !!options.showIfCollapsed,
    collapseOnReplaceEdit: !!options.collapseOnReplaceEdit,
    lineHeight: coreNumber(options.lineHeight),
    fontSize: options.affectsFont ? String(options.fontSize ?? 'inherit') : undefined,
    glyphMarginClassName: options.glyphMarginClassName,
    linesDecorationsClassName: options.linesDecorationsClassName,
    linesDecorationsTooltip: options.linesDecorationsTooltip,
    lineNumberClassName: options.lineNumberClassName,
    firstLineDecorationClassName: options.firstLineDecorationClassName,
    marginClassName: options.marginClassName,
    inlineClassName: options.inlineClassName,
    beforeContentClassName: options.beforeContentClassName,
    afterContentClassName: options.afterContentClassName,
    blockClassName: options.blockClassName,
    overviewRuler: overviewRuler && {
      color: coreColor(overviewRuler.color),
      darkColor: coreColor(overviewRuler.darkColor),
      position: coreNumber(overviewRuler.position),
    },
    minimap: minimap && {
      color: coreColor(minimap.color),
      darkColor: coreColor(minimap.darkColor),
      position: coreNumber(minimap.position),
    },
    after: coreText(options.after),
    before: coreText(options.before),
  };
}
