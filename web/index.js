// Monaco's `vs/index.js` aggregate entry: importing it registers
// every basic language, the css/html/json/typescript features and
// every editor contribution, and exports the standalone API
// namespaces. Rustaco's shell (rustaco.js) registers all of
// those; this entry re-exports the API in Monaco's shape. The
// `lsp` export is Monaco's AMD-only extra (the pinned
// monaco-lsp-client), not part of the editor API port.
import './register.all.js';
import { monaco, ready } from './rustaco.js';

export { ready };
export const editor = monaco.editor;
export const languages = monaco.languages;
export const css = monaco.css;
export const html = monaco.html;
export const json = monaco.json;
export const typescript = monaco.typescript;
export const CancellationTokenSource = monaco.CancellationTokenSource;
export const Emitter = monaco.Emitter;
export const KeyCode = monaco.KeyCode;
export const KeyMod = monaco.KeyMod;
export const MarkerSeverity = monaco.MarkerSeverity;
export const MarkerTag = monaco.MarkerTag;
export const Position = monaco.Position;
export const Range = monaco.Range;
export const Selection = monaco.Selection;
export const SelectionDirection = monaco.SelectionDirection;
export const Token = monaco.Token;
export const Uri = monaco.Uri;
