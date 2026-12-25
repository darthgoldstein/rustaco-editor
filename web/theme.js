// Monaco's standalone theme service and colorizer (`standaloneThemeService.js` and `colorizer.js` of
// monaco-editor 0.58.0), over the core. The theme is global: every editor and colorized element shares it.
//
// The `.monaco-colors` stylesheet holds every registered colour resolved
// for the theme (registered defaults included, milestone 8), as
// `--vscode-…` variables, and the token classes. The theming
// participants' extra rules are not ported yet (see docs/PORT_PLAN.md).

import { awaitFactory } from './languages.js';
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

function themeCss(info) {
  const variables = info.colors
    .map(([id, color]) => `\t${variableName(id)}: ${color};`).join('\n');
  return [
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
export async function colorizeElement(domNode, options = {}) {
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
    domNode.innerHTML = html;
  } catch (error) {
    console.error(error);
  }
  return undefined;
}
