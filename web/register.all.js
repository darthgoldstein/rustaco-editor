// Monaco's `vs/languages/register.all.js` aggregate: importing
// it registers every basic language definition and the css/html/
// json/typescript language features, and re-exports their
// namespaces. Rustaco's shell (rustaco.js) is that aggregate —
// its language definitions and feature providers register there —
// so this entry re-exports the namespaces from it.
import { monaco } from './rustaco.js';

export const css = monaco.css;
export const html = monaco.html;
export const json = monaco.json;
export const typescript = monaco.typescript;
