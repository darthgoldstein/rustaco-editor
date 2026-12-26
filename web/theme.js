// Monaco's standalone theme service and colorizer (`standaloneThemeService.js` and `colorizer.js` of
// monaco-editor 0.58.0), over the core. The theme is global: every editor and colorized element shares it.
//
// The `.monaco-colors` stylesheet holds, in Monaco's order, the
// theming participants' rules, every registered colour resolved for
// the theme (registered defaults included, milestone 8) as
// `--vscode-…` variables, the token classes, and the
// forced-color-adjust rule.

import { awaitFactory } from './languages.js';
import { trustedHtml } from './trusted-types.js';
import { modelService } from './model.js';
import {
  colorize as coreColorize,
  currentTheme,
  defineTheme as coreDefineTheme,
  languageOfMimeType,
  osSchemeChanged,
  setAutoDetectHighContrast as coreSetAutoDetectHighContrast,
  setColorMap as coreSetColorMap,
  setTheme as coreSetTheme,
  tokenizeToString as coreTokenizeToString,
} from './pkg/rustaco_wasm.js';

const styleElements = new Set();
const listeners = new Set();
let globalStyle = null;
let current = null;
let media = null;

const variableName = (id) => `--vscode-${id.replaceAll('.', '-')}`;

/** A theme colour by id (registered defaults included). */
export function themeColor(id) {
  return new Map(currentThemeInfo().colors).get(id) ?? null;
}


// -- Theming participants -------------------------------------------------
//
// Monaco's `registerThemingParticipant` callbacks, in registration
// (module load) order: editorColorRegistry, currentLineHighlight,
// indentGuides, lineNumbers, selections, viewCursors, the bracket
// pair colourizer, codeEditorWidget (squigglies), the platform hover
// service, bracketMatching, codeActionController, findWidget,
// hoverContribution and wordHighlighter. `theme.getColor` resolves
// registered defaults; `theme.defines` only the theme's own and
// inherited colours. Rules are deduplicated by exact string, as
// Monaco's collector does.

class ParticipantColor {
  constructor(r, g, b, a = 1) {
    this.r = Math.min(255, Math.max(0, r)) | 0;
    this.g = Math.min(255, Math.max(0, g)) | 0;
    this.b = Math.min(255, Math.max(0, b)) | 0;
    this.a = Math.round(Math.max(Math.min(1, a), 0) * 1000) / 1000;
  }

  transparent(factor) {
    return new ParticipantColor(this.r, this.g, this.b, this.a * factor);
  }

  isTransparent() { return this.a === 0; }

  opposite() {
    return new ParticipantColor(255 - this.r, 255 - this.g, 255 - this.b, this.a);
  }

  toString() {
    if (this.a === 1) {
      const hex = (n) => n.toString(16).padStart(2, '0');
      return `#${hex(this.r)}${hex(this.g)}${hex(this.b)}`;
    }
    return `rgba(${this.r}, ${this.g}, ${this.b}, ${+(this.a).toFixed(2)})`;
  }
}

function themingParticipantRules(info) {
  const colors = new Map(info.colorRgba.map(
    ([id, r, g, b, a]) => [id, new ParticipantColor(r, g, b, a)]));
  const defined = new Set(info.definedColors);
  const getColor = (id) => colors.get(id) ?? null;
  const isHighContrast = info.scheme === 'hcDark' || info.scheme === 'hcLight';
  const rules = [];
  const addRule = (rule) => rules.push(rule);
  const transparentToUndefined = (color) => (
    color && color.isTransparent() ? undefined : color);

  // editorColorRegistry: the IME input background.
  {
    const background = getColor('editor.background');
    const lineHighlight = getColor('editor.lineHighlightBackground');
    const imeBackground = (lineHighlight && !lineHighlight.isTransparent()
      ? lineHighlight : background);
    if (imeBackground) {
      addRule(`.monaco-editor .inputarea.ime-input { background-color: ${imeBackground}; }`);
    }
  }

  // currentLineHighlight.
  {
    const lineHighlight = getColor('editor.lineHighlightBackground');
    const inactiveLineHighlight = getColor('editor.inactiveLineHighlightBackground');
    if (lineHighlight) {
      addRule(`.monaco-editor.focused .view-overlays .current-line { background-color: ${lineHighlight}; }`);
      addRule(`.monaco-editor.focused .margin-view-overlays .current-line-margin { background-color: ${lineHighlight}; border: none; }`);
    }
    if (inactiveLineHighlight) {
      addRule(`.monaco-editor .view-overlays .current-line { background-color: ${inactiveLineHighlight}; }`);
      addRule(`.monaco-editor .margin-view-overlays .current-line-margin { background-color: ${inactiveLineHighlight}; border: none; }`);
    }
    if (!lineHighlight || lineHighlight.isTransparent()
      || defined.has('editor.lineHighlightBorder')) {
      const lineHighlightBorder = getColor('editor.lineHighlightBorder');
      if (lineHighlightBorder) {
        addRule(`.monaco-editor .view-overlays .current-line-exact { border: 2px solid ${lineHighlightBorder}; }`);
        addRule(`.monaco-editor .margin-view-overlays .current-line-exact-margin { border: 2px solid ${lineHighlightBorder}; }`);
        if (isHighContrast) {
          addRule('.monaco-editor .view-overlays .current-line-exact { border-width: 1px; }');
          addRule('.monaco-editor .margin-view-overlays .current-line-exact-margin { border-width: 1px; }');
        }
      }
    }
  }

  // indentGuides: bracket pair guides, then core indent guides.
  {
    const guideValues = [];
    for (let i = 1; i <= 6; i++) {
      const bracketColor = getColor(`editorBracketHighlight.foreground${i}`);
      const guideColor = getColor(`editorBracketPairGuide.background${i}`);
      const guideColorActive = getColor(`editorBracketPairGuide.activeBackground${i}`);
      const effectiveGuideColor = transparentToUndefined(
        transparentToUndefined(guideColor) ?? bracketColor?.transparent(0.3));
      const effectiveGuideColorActive = transparentToUndefined(
        transparentToUndefined(guideColorActive) ?? bracketColor);
      if (effectiveGuideColor && effectiveGuideColorActive) {
        guideValues.push({
          guideColor: effectiveGuideColor,
          guideColorActive: effectiveGuideColorActive,
        });
      }
    }
    const indentValues = [];
    for (let i = 1; i <= 6; i++) {
      const indentColor = transparentToUndefined(
        getColor(`editorIndentGuide.background${i}`));
      const indentColorActive = transparentToUndefined(
        getColor(`editorIndentGuide.activeBackground${i}`));
      if (indentColor && indentColorActive) {
        indentValues.push({ indentColor, indentColorActive });
      }
    }
    if (guideValues.length > 0) {
      for (let level = 0; level < 30; level++) {
        const c = guideValues[level % guideValues.length];
        addRule(`.monaco-editor .bracket-indent-guide.lvl-${level} { --guide-color: ${c.guideColor}; --guide-color-active: ${c.guideColorActive}; }`);
      }
      addRule('.monaco-editor .vertical { box-shadow: 1px 0 0 0 var(--guide-color) inset; }');
      addRule('.monaco-editor .horizontal-top { border-top: 1px solid var(--guide-color); }');
      addRule('.monaco-editor .horizontal-bottom { border-bottom: 1px solid var(--guide-color); }');
      addRule('.monaco-editor .vertical.indent-active { box-shadow: 1px 0 0 0 var(--guide-color-active) inset; }');
      addRule('.monaco-editor .horizontal-top.indent-active { border-top: 1px solid var(--guide-color-active); }');
      addRule('.monaco-editor .horizontal-bottom.indent-active { border-bottom: 1px solid var(--guide-color-active); }');
    }
    if (indentValues.length > 0) {
      for (let level = 0; level < 30; level++) {
        const c = indentValues[level % indentValues.length];
        addRule(`.monaco-editor .lines-content .core-guide-indent.lvl-${level} { --indent-color: ${c.indentColor}; --indent-color-active: ${c.indentColorActive}; }`);
      }
      addRule('.monaco-editor .lines-content .core-guide-indent { box-shadow: 1px 0 0 0 var(--indent-color) inset; }');
      addRule('.monaco-editor .lines-content .core-guide-indent.indent-active { box-shadow: 1px 0 0 0 var(--indent-color-active) inset; }');
    }
  }

  // lineNumbers: the dimmed final line number.
  {
    const lineNumbers = getColor('editorLineNumber.foreground');
    const dimmed = getColor('editorLineNumber.dimmedForeground');
    if (dimmed) {
      addRule(`.monaco-editor .line-numbers.dimmed-line-number { color: ${dimmed}; }`);
    } else if (lineNumbers) {
      addRule(`.monaco-editor .line-numbers.dimmed-line-number { color: ${lineNumbers.transparent(0.4)}; }`);
    }
  }

  // selections: inline selected text.
  {
    const selectionForeground = getColor('editor.selectionForeground');
    if (selectionForeground && !selectionForeground.isTransparent()) {
      addRule(`.monaco-editor .view-line span.inline-selected-text { color: ${selectionForeground}; }`);
    }
  }

  // viewCursors.
  for (const [cls, foreground, background] of [
    ['.cursor', 'editorCursor.foreground', 'editorCursor.background'],
    ['.cursor-primary', 'editorMultiCursor.primary.foreground', 'editorMultiCursor.primary.background'],
    ['.cursor-secondary', 'editorMultiCursor.secondary.foreground', 'editorMultiCursor.secondary.background'],
  ]) {
    const caret = getColor(foreground);
    if (caret) {
      const caretBackground = getColor(background) ?? caret.opposite();
      addRule(`.monaco-editor .cursors-layer ${cls} { background-color: ${caret}; border-color: ${caret}; color: ${caretBackground}; }`);
      if (isHighContrast) {
        addRule(`.monaco-editor .cursors-layer.has-selection ${cls} { border-left: 1px solid ${caretBackground}; border-right: 1px solid ${caretBackground}; }`);
      }
    }
  }

  // Bracket pair colourization.
  {
    addRule(`.monaco-editor .unexpected-closing-bracket { color: ${getColor('editorBracketHighlight.unexpectedBracket.foreground')}; }`);
    const values = [];
    for (let i = 1; i <= 6; i++) {
      const color = getColor(`editorBracketHighlight.foreground${i}`);
      if (color && !color.isTransparent()) values.push(color);
    }
    for (let level = 0; level < 30; level++) {
      addRule(`.monaco-editor .bracket-highlighting-${level} { color: ${values[level % values.length]}; }`);
    }
  }

  // codeEditorWidget: squigglies and unnecessary code.
  {
    const squigglyStart = encodeURIComponent("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 6 3' enable-background='new 0 0 6 3' height='3' width='6'><g fill='");
    const squigglyEnd = encodeURIComponent("'><polygon points='5.5,0 2.5,3 1.1,3 4.1,0'/><polygon points='4,0 6,2 6,0.6 5.4,0'/><polygon points='0,2 1,3 2.4,3 0,0.6'/></g></svg>");
    const squiggly = (color) => squigglyStart
      + encodeURIComponent(color.toString()) + squigglyEnd;
    const dotStart = encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" height="3" width="12"><g fill="');
    const dotEnd = encodeURIComponent('"><circle cx="1" cy="1" r="1"/><circle cx="5" cy="1" r="1"/><circle cx="9" cy="1" r="1"/></g></svg>');
    const dotDotDot = (color) => dotStart
      + encodeURIComponent(color.toString()) + dotEnd;
    for (const [id, cls, variable] of [
      ['editorError.foreground', 'squiggly-error', '--monaco-editor-error-decoration'],
      ['editorWarning.foreground', 'squiggly-warning', '--monaco-editor-warning-decoration'],
      ['editorInfo.foreground', 'squiggly-info', '--monaco-editor-info-decoration'],
    ]) {
      const foreground = getColor(id);
      if (foreground) {
        addRule(`.monaco-editor .${cls} { background: url("data:image/svg+xml,${squiggly(foreground)}") repeat-x bottom left; }`);
        addRule(`:root { ${variable}: url("data:image/svg+xml,${squiggly(foreground)}"); }`);
      }
    }
    const hintForeground = getColor('editorHint.foreground');
    if (hintForeground) {
      addRule(`.monaco-editor .squiggly-hint { background: url("data:image/svg+xml,${dotDotDot(hintForeground)}") no-repeat bottom left; }`);
      addRule(`:root { --monaco-editor-hint-decoration: url("data:image/svg+xml,${dotDotDot(hintForeground)}"); }`);
    }
    const unnecessary = getColor('editorUnnecessaryCode.opacity');
    if (unnecessary) {
      addRule(`.monaco-editor.showUnused .squiggly-inline-unnecessary { opacity: ${unnecessary.a}; }`);
      addRule(`:root { --monaco-editor-unnecessary-decoration-opacity: ${unnecessary.a}; }`);
    }
  }

  // Platform hover service.
  {
    const hoverBorder = getColor('editorHoverWidget.border');
    if (hoverBorder) {
      addRule(`.monaco-hover.workbench-hover .hover-row:not(:first-child):not(:empty) { border-top: 1px solid ${hoverBorder.transparent(0.5)}; }`);
      addRule(`.monaco-hover.workbench-hover hr { border-top: 1px solid ${hoverBorder.transparent(0.5)}; }`);
    }
  }

  // bracketMatching.
  {
    const bracketMatchForeground = getColor('editorBracketMatch.foreground');
    if (bracketMatchForeground) {
      addRule(`.monaco-editor .bracket-match-inline { color: ${bracketMatchForeground} !important; }`);
    }
  }

  // codeActionController: quickfix edit highlight.
  {
    const highlight = getColor('editor.findMatchHighlightBackground');
    if (highlight) {
      addRule(`.monaco-editor .quickfix-edit-highlight { background-color: ${highlight}; }`);
    }
    const border = getColor('editor.findMatchHighlightBorder');
    if (border) {
      addRule(`.monaco-editor .quickfix-edit-highlight { border: 1px ${isHighContrast ? 'dotted' : 'solid'} ${border}; box-sizing: border-box; }`);
    }
  }

  // findWidget.
  {
    const findMatchHighlightBorder = getColor('editor.findMatchHighlightBorder');
    if (findMatchHighlightBorder) {
      addRule(`.monaco-editor .findMatch { border: 1px ${isHighContrast ? 'dotted' : 'solid'} ${findMatchHighlightBorder}; box-sizing: border-box; }`);
    }
    const findRangeHighlightBorder = getColor('editor.findRangeHighlightBorder');
    if (findRangeHighlightBorder) {
      addRule(`.monaco-editor .findScope { border: 1px ${isHighContrast ? 'dashed' : 'solid'} ${findRangeHighlightBorder}; }`);
    }
    const hcBorder = getColor('contrastBorder');
    if (hcBorder) {
      addRule(`.monaco-editor .find-widget { border: 1px solid ${hcBorder}; }`);
    }
    const findMatchHighlightForeground = getColor('editor.findMatchHighlightForeground');
    if (findMatchHighlightForeground) {
      addRule(`.monaco-editor .findMatchInline { color: ${findMatchHighlightForeground}; }`);
    }
    const findMatchForeground = getColor('editor.findMatchForeground');
    if (findMatchForeground) {
      addRule(`.monaco-editor .currentFindMatchInline { color: ${findMatchForeground}; }`);
    }
  }

  // hoverContribution.
  {
    const hoverBorder = getColor('editorHoverWidget.border');
    if (hoverBorder) {
      addRule(`.monaco-editor .monaco-hover .hover-row:not(:first-child):not(:empty) { border-top: 1px solid ${hoverBorder.transparent(0.5)}; }`);
      addRule(`.monaco-editor .monaco-hover hr { border-top: 1px solid ${hoverBorder.transparent(0.5)}; }`);
      addRule(`.monaco-editor .monaco-hover hr { border-bottom: 0px solid ${hoverBorder.transparent(0.5)}; }`);
    }
  }

  // wordHighlighter.
  {
    const selectionHighlight = getColor('editor.selectionHighlightBackground');
    if (selectionHighlight) {
      addRule(`.monaco-editor .selectionHighlight { background-color: ${selectionHighlight.transparent(0.5)}; }`);
    }
  }

  return [...new Set(rules)];
}

function themeCss(info) {
  const variables = info.colors
    .map(([id, color]) => `\t${variableName(id)}: ${color};`).join('\n');
  return [
    ...themingParticipantRules(info),
    `.monaco-editor, .monaco-diff-editor, .monaco-component {\n${variables}\n}`,  
    info.tokenCss,
    '.monaco-editor, .monaco-diff-editor, .monaco-component { forced-color-adjust: none; }',
  ].join('\n');
}

/** The current theme, as the core reports it. */
export function currentThemeInfo() {
  current ??= currentTheme();
  return current;
}

/** Listens for a change of theme. The listener gets the new theme. */
export function onDidChangeTheme(listener) {
  listeners.add(listener);
  return { dispose: () => listeners.delete(listener) };
}

function apply(info) {
  current = info;
  if (!info.changed) return;
  const css = themeCss(info);
  for (const style of styleElements) style.textContent = css;
  // Encoded tokens hold colour-map indices, so every model tokenizes again.
  for (const model of modelService.getModels()) {
    model.core.resetTokenization();
    model.flushEvents();
  }
  for (const listener of [...listeners]) listener(info);
}

/**
 * Monaco's `registerEditorContainer`: one global `.monaco-colors` style element in the document head, or
 * one inside the container when the container is in a shadow root.
 */
export function registerEditorContainer(container) {
  const inShadow = typeof ShadowRoot !== 'undefined' && container.getRootNode() instanceof ShadowRoot;
  if (!inShadow && globalStyle) return { dispose() {} };
  const style = document.createElement('style');
  style.type = 'text/css';
  style.media = 'screen';
  style.className = 'monaco-colors';
  style.textContent = themeCss(currentThemeInfo());
  (inShadow ? container : document.head).append(style);
  styleElements.add(style);
  if (!inShadow) globalStyle = style;
  return {
    dispose() {
      // Monaco stops updating the element; it does not remove it.
      styleElements.delete(style);
      if (globalStyle === style) globalStyle = null;
    },
  };
}

function watchForcedColors() {
  if (media || typeof matchMedia !== 'function') return;
  media = matchMedia('(forced-colors: active)');
  const changed = () => apply(osSchemeChanged(media.matches));
  if (media.addEventListener) media.addEventListener('change', changed);
  else media.addListener?.(changed);
}

const wantsHighContrast = () => typeof matchMedia === 'function' && matchMedia('(forced-colors: active)').matches;

/** Monaco's `editor.defineTheme(themeName, themeData)`. */
export function defineTheme(themeName, themeData) {
  const info = coreDefineTheme(String(themeName), themeData);
  if (info) apply(info);
}

/** Monaco's `editor.setTheme(themeName)`. An unknown name falls back to `vs`. */
export function setTheme(themeName) {
  watchForcedColors();
  apply(coreSetTheme(String(themeName)));
}

/** Monaco's `languages.setColorMap`: the token colours by id, or null for the theme's own. */
export function setColorMap(colorMap) {
  apply(coreSetColorMap(colorMap || null));
}

/** `setAutoDetectHighContrast` of the theme service, from an editor's option. */
export function setAutoDetectHighContrast(autoDetect) {
  watchForcedColors();
  apply(coreSetAutoDetectHighContrast(Boolean(autoDetect), wantsHighContrast()));
}

/** The theme options of an editor, as Monaco applies them when it is created or updated. */
export function applyThemeOptions(options) {
  if (typeof options.theme === 'string') setTheme(options.theme);
  if (typeof options.autoDetectHighContrast !== 'undefined') {
    setAutoDetectHighContrast(Boolean(options.autoDetectHighContrast));
  }
}

const tabSizeOf = (options) => (typeof options?.tabSize === 'number' ? options.tabSize : 4);

/** Monaco's `editor.colorize(text, languageId, options)`. */
export async function colorize(text, languageId, options) {
  registerEditorContainer(document.body);
  // Monaco waits for the language's tokens provider factory.
  await awaitFactory(String(languageId));
  return coreColorize(String(text), String(languageId), tabSizeOf(options));
}

/** Synchronous colorize for markdown code blocks (the pinned markdown
 * renderer's sync code-block hook); the factory wait is the caller's. */
export function colorizeSync(text, languageId, tabSize = 4) {
  registerEditorContainer(document.body);
  return coreColorize(String(text), String(languageId), tabSize);
}

/** Monaco's `tokenizeToString` (markdown code blocks). */
export function tokenizeToString(text, languageId) {
  registerEditorContainer(document.body);
  return coreTokenizeToString(String(text), String(languageId));
}

/** Monaco's `editor.colorizeModelLine(model, lineNumber, tabSize)`. */
export function colorizeModelLine(model, lineNumber, tabSize = 4) {
  registerEditorContainer(document.body);
  // Monaco reads the line first, which throws for a line the model does not have.
  model.getLineContent(lineNumber);
  return model.core.colorizeLine(lineNumber, tabSize);
}

/** Monaco's `editor.colorizeElement(domNode, options)`. */
export async function colorizeElement(domNode, options) {
  options ??= {};
  const theme = options.theme || 'vs';
  const mimeType = options.mimeType || domNode.getAttribute('lang') || domNode.getAttribute('data-lang');
  if (!mimeType) {
    console.error('Mode not detected');
    return undefined;
  }
  const languageId = languageOfMimeType(mimeType) || mimeType;
  setTheme(theme);
  const text = domNode.firstChild?.nodeValue || '';
  domNode.className += ` ${theme}`;
  try {
    const html = await colorize(text, languageId, options);
    registerEditorContainer(domNode);
    domNode.innerHTML = trustedHtml('standaloneColorizer', html);
  } catch (error) {
    console.error(error);
  }
  return undefined;
}
