// Font measurement types and the global editor zoom
// (`editor/common/config/fontInfo.js` and `editorZoom.js` of
// monaco-editor 0.58.0). `FontInfo` and `BareFontInfo` are exported
// classes of `monaco.editor`; `EditorZoom` is the exported const.

import { Emitter } from './events.js';

const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
const IS_WINDOWS = navigator.userAgent.includes('Windows');

/** Monaco's `EditorZoom`: the global zoom level, clamped to -5..20. */
export const EditorZoom = new class {
  constructor() {
    this._zoomLevel = 0;
    this._onDidChangeZoomLevel = new Emitter();
    this.onDidChangeZoomLevel = this._onDidChangeZoomLevel.event;
  }

  getZoomLevel() {
    return this._zoomLevel;
  }

  setZoomLevel(zoomLevel) {
    zoomLevel = Math.min(Math.max(-5, zoomLevel), 20);
    if (this._zoomLevel === zoomLevel) return;
    this._zoomLevel = zoomLevel;
    this._onDidChangeZoomLevel.fire(this._zoomLevel);
  }
}();

const GOLDEN_LINE_HEIGHT_RATIO = IS_MAC ? 1.5 : 1.35;
const MINIMUM_LINE_HEIGHT = 8;
const FONT_VARIATION_OFF = 'normal';
const FONT_VARIATION_TRANSLATE = 'translate';

export const EDITOR_FONT_DEFAULTS = {
  fontFamily: IS_MAC
    ? "Menlo, Monaco, 'Courier New', monospace"
    : IS_WINDOWS
      ? "Consolas, 'Courier New', monospace"
      : "'Droid Sans Mono', monospace",
  fontWeight: 'normal',
  fontSize: IS_MAC ? 12 : 14,
  lineHeight: 0,
  letterSpacing: 0,
};

export class BareFontInfo {
  /** Monaco's `BareFontInfo._create`. */
  static _create(fontFamily, fontWeight, fontSize, fontFeatureSettings,
    fontVariationSettings, lineHeight, letterSpacing, pixelRatio,
    ignoreEditorZoom) {
    if (lineHeight === 0) {
      lineHeight = GOLDEN_LINE_HEIGHT_RATIO * fontSize;
    } else if (lineHeight < MINIMUM_LINE_HEIGHT) {
      lineHeight = lineHeight * fontSize;
    }
    lineHeight = Math.round(lineHeight);
    if (lineHeight < MINIMUM_LINE_HEIGHT) lineHeight = MINIMUM_LINE_HEIGHT;
    const editorZoomLevelMultiplier =
      1 + (ignoreEditorZoom ? 0 : EditorZoom.getZoomLevel() * 0.1);
    fontSize *= editorZoomLevelMultiplier;
    lineHeight *= editorZoomLevelMultiplier;
    if (fontVariationSettings === FONT_VARIATION_TRANSLATE) {
      if (fontWeight === 'normal' || fontWeight === 'bold') {
        fontVariationSettings = FONT_VARIATION_OFF;
      } else {
        fontVariationSettings = `'wght' ${parseInt(fontWeight, 10)}`;
        fontWeight = 'normal';
      }
    }
    return new BareFontInfo({
      pixelRatio, fontFamily, fontWeight, fontSize, fontFeatureSettings,
      fontVariationSettings, lineHeight, letterSpacing,
    });
  }

  constructor(opts) {
    this._bareFontInfoBrand = undefined;
    this.pixelRatio = opts.pixelRatio;
    this.fontFamily = String(opts.fontFamily);
    this.fontWeight = String(opts.fontWeight);
    this.fontSize = opts.fontSize;
    this.fontFeatureSettings = opts.fontFeatureSettings;
    this.fontVariationSettings = opts.fontVariationSettings;
    this.lineHeight = opts.lineHeight | 0;
    this.letterSpacing = opts.letterSpacing;
  }

  getId() {
    return `${this.pixelRatio}-${this.fontFamily}-${this.fontWeight}-${this.fontSize}-${this.fontFeatureSettings}-${this.fontVariationSettings}-${this.lineHeight}-${this.letterSpacing}`;
  }

  getMassagedFontFamily() {
    const fallbackFontFamily = EDITOR_FONT_DEFAULTS.fontFamily;
    const fontFamily = BareFontInfo._wrapInQuotes(this.fontFamily);
    if (this.fontFamily !== fallbackFontFamily) {
      return `${fontFamily}, ${fallbackFontFamily}`;
    }
    return fontFamily;
  }

  static _wrapInQuotes(fontFamily) {
    if (/[,"']/.test(fontFamily)) return fontFamily;
    if (/[+ ]/.test(fontFamily)) return `"${fontFamily}"`;
    return fontFamily;
  }
}

const SERIALIZED_FONT_INFO_VERSION = 2;

export class FontInfo extends BareFontInfo {
  constructor(opts, isTrusted) {
    super(opts);
    this._editorStylingBrand = undefined;
    this.version = SERIALIZED_FONT_INFO_VERSION;
    this.isTrusted = isTrusted;
    this.isMonospace = opts.isMonospace;
    this.typicalHalfwidthCharacterWidth = opts.typicalHalfwidthCharacterWidth;
    this.typicalFullwidthCharacterWidth = opts.typicalFullwidthCharacterWidth;
    this.canUseHalfwidthRightwardsArrow = opts.canUseHalfwidthRightwardsArrow;
    this.spaceWidth = opts.spaceWidth;
    this.middotWidth = opts.middotWidth;
    this.wsmiddotWidth = opts.wsmiddotWidth;
    this.maxDigitWidth = opts.maxDigitWidth;
  }

  equals(other) {
    return this.fontFamily === other.fontFamily
      && this.fontWeight === other.fontWeight
      && this.fontSize === other.fontSize
      && this.fontFeatureSettings === other.fontFeatureSettings
      && this.fontVariationSettings === other.fontVariationSettings
      && this.lineHeight === other.lineHeight
      && this.letterSpacing === other.letterSpacing
      && this.typicalHalfwidthCharacterWidth
        === other.typicalHalfwidthCharacterWidth
      && this.typicalFullwidthCharacterWidth
        === other.typicalFullwidthCharacterWidth
      && this.canUseHalfwidthRightwardsArrow
        === other.canUseHalfwidthRightwardsArrow
      && this.spaceWidth === other.spaceWidth
      && this.middotWidth === other.middotWidth
      && this.wsmiddotWidth === other.wsmiddotWidth
      && this.maxDigitWidth === other.maxDigitWidth;
  }
}

/** Monaco's `applyFontInfo` (`editor/browser/config/domFontInfo.js`). */
export function applyFontInfoTo(domNode, fontInfo) {
  domNode.style.fontFamily = fontInfo.getMassagedFontFamily();
  domNode.style.fontWeight = fontInfo.fontWeight;
  domNode.style.fontSize = `${fontInfo.fontSize}px`;
  domNode.style.fontFeatureSettings = fontInfo.fontFeatureSettings;
  domNode.style.fontVariationSettings = fontInfo.fontVariationSettings;
  domNode.style.lineHeight = `${fontInfo.lineHeight}px`;
  domNode.style.letterSpacing = `${fontInfo.letterSpacing}px`;
}
