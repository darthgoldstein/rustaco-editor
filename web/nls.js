// Monaco's `vs/nls.js` (0.58.0), ported: message lookup against
// the table a locale file installs on
// `globalThis._VSCODE_NLS_MESSAGES` (the 13 `vs/nls/lang/*.js`
// tables are vendored byte-identically under
// web/pinned/vs/nls/lang/), `{0}` formatting and
// pseudo-localisation. `localizeString` is the shell's bridge
// for its hardcoded English strings: it finds the string's index
// in the generated English table (web/nls/messages.js) and
// localizes by index, falling back to the English text.
import { ENGLISH_INDEX } from './nls/messages.js';

export function getNLSMessages() {
  return globalThis._VSCODE_NLS_MESSAGES;
}

export function getNLSLanguage() {
  return globalThis._VSCODE_NLS_LANGUAGE;
}

const isPseudo = getNLSLanguage() === 'pseudo'
  || (typeof document !== 'undefined' && document.location
    && typeof document.location.hash === 'string'
    && document.location.hash.indexOf('pseudo=true') >= 0);

function format(message, args) {
  let result;
  if (args.length === 0) {
    result = message;
  } else {
    result = message.replace(/\{(\d+)\}/g, (match, rest) => {
      const index = parseInt(rest, 10);
      const arg = args[index];
      let replacement = match;
      if (typeof arg === 'string') {
        replacement = arg;
      } else if (typeof arg === 'number' || typeof arg === 'boolean'
        || arg === undefined || arg === null) {
        replacement = String(arg);
      }
      return replacement;
    });
  }
  if (isPseudo) {
    // FF3B and FF3D is the Unicode zenkaku representation for [ and ]
    result = '\uFF3B' + result.replace(/[aouei]/g, '$&$&') + '\uFF3D';
  }
  return result;
}

function lookupMessage(index, fallback) {
  const message = getNLSMessages()?.[index];
  if (typeof message !== 'string') {
    if (typeof fallback === 'string') {
      return fallback;
    }
    throw new Error(`!!! NLS MISSING: ${index} !!!`);
  }
  return message;
}

export function localize(data, message, ...args) {
  if (typeof data === 'number') {
    return format(lookupMessage(data, message), args);
  }
  return format(message, args);
}

export function localize2(data, originalMessage, ...args) {
  let message;
  if (typeof data === 'number') {
    message = lookupMessage(data, originalMessage);
  } else {
    message = originalMessage;
  }
  const value = format(message, args);
  return {
    value,
    original: originalMessage === message
      ? value : format(originalMessage, args),
  };
}

/** Localizes a hardcoded English string by its NLS index when
 * the English table knows it; otherwise returns it formatted. */
export function localizeString(english, ...args) {
  const index = ENGLISH_INDEX[english];
  if (index !== undefined) return localize(index, english, ...args);
  // A trailing number may be a formatted argument in Monaco's
  // call site (`Fold Level {0}`).
  const numbered = /^(.*\D)(\d+)$/.exec(english);
  if (numbered && args.length === 0) {
    const template = `${numbered[1]}{0}`;
    const templateIndex = ENGLISH_INDEX[template];
    if (templateIndex !== undefined) {
      return localize(templateIndex, template, Number(numbered[2]));
    }
  }
  return format(english, args);
}
