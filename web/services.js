// Standalone services (milestone 8): context keys and `when`
// expressions, the command registry, keybinding rules, and Monaco's
// standalone notification/dialog services
// (editor/standalone/browser/standaloneServices.js). Monaco
// standalone has no notification widget and no bulk-edit preview:
// notifications go to the console by severity and dialogs are
// window.confirm, exactly as here.

import { Emitter } from './events.js';
import { renderMarkdownPlainText } from './markdown.js';

// -- Context keys -----------------------------------------------------------

const contextValues = new Map();

export function getContextValue(key) {
  return contextValues.get(key);
}

export function setContextValue(key, value) {
  if (value === undefined) contextValues.delete(key);
  else contextValues.set(key, value);
}

/** Monaco's `editor.createContextKey(key, defaultValue)`. */
export function createContextKey(key, defaultValue) {
  let value = defaultValue;
  setContextValue(key, value);
  return {
    set(newValue) {
      value = newValue;
      setContextValue(key, value);
    },
    reset() {
      value = defaultValue;
      setContextValue(key, value);
    },
    get() {
      return value;
    },
  };
}

// -- When expressions -------------------------------------------------------
// Monaco's ContextKeyExpr grammar (platform/contextkey/common/
// contextkey.js): keys, !key, key == value, key != value, key =~ /re/,
// key in list, comparisons, &&, ||, parentheses, true/false.

export function parseWhen(serialized) {
  if (serialized === undefined || serialized === null) return null;
  if (typeof serialized !== 'string') return serialized;
  const tokens = [];
  let i = 0;
  const text = serialized;
  while (i < text.length) {
    const c = text[i];
    if (/\s/.test(c)) { i++; continue; }
    if (text.startsWith('&&', i) || text.startsWith('||', i)
      || text.startsWith('==', i) || text.startsWith('!=', i)
      || text.startsWith('=~', i) || text.startsWith('>=', i)
      || text.startsWith('<=', i)) {
      tokens.push(text.slice(i, i + 2));
      i += 2;
      continue;
    }
    if ('()!<>'.includes(c)) {
      tokens.push(c);
      i++;
      continue;
    }
    if (c === "'") {
      let j = i + 1;
      let value = '';
      while (j < text.length && text[j] !== "'") {
        if (text[j] === '\\' && j + 1 < text.length) j++;
        value += text[j++];
      }
      tokens.push({ string: value });
      i = j + 1;
      continue;
    }
    if (c === '/') {
      const end = text.lastIndexOf('/');
      // A regex literal only where a value is expected; the parser
      // decides by position, so scan to the closing slash that is
      // followed by an operator, ')' or the end.
      let j = i + 1;
      let found = -1;
      while (j < text.length) {
        if (text[j] === '\\') { j += 2; continue; }
        if (text[j] === '/') {
          const rest = text.slice(j + 1).trimStart();
          if (!rest || rest.startsWith('&&') || rest.startsWith('||')
            || rest.startsWith(')') || rest.startsWith('i')) {
            found = j;
            break;
          }
        }
        j++;
      }
      if (found > i) {
        const flags = text[found + 1] === 'i' ? 'i' : '';
        tokens.push({ regex: text.slice(i + 1, found), flags });
        i = found + 1 + flags.length;
        continue;
      }
      void end;
    }
    const match = /^[A-Za-z0-9_.\-:$]+/.exec(text.slice(i));
    if (!match) throw new Error(`Unexpected token in when expression: ${text.slice(i)}`);
    tokens.push(match[0]);
    i += match[0].length;
  }

  let pos = 0;
  const peek = () => tokens[pos];
  const next = () => tokens[pos++];

  function parseOr() {
    let left = parseAnd();
    while (peek() === '||') {
      next();
      left = { op: 'or', left, right: parseAnd() };
    }
    return left;
  }
  function parseAnd() {
    let left = parseUnary();
    while (peek() === '&&') {
      next();
      left = { op: 'and', left, right: parseUnary() };
    }
    return left;
  }
  function parseUnary() {
    if (peek() === '!') {
      next();
      return { op: 'not', expr: parseUnary() };
    }
    if (peek() === '(') {
      next();
      const expr = parseOr();
      if (next() !== ')') throw new Error('Expected ) in when expression');
      return expr;
    }
    return parseLeaf();
  }
  function parseValue() {
    const token = next();
    if (token && typeof token === 'object') {
      if ('string' in token) return token.string;
      if ('regex' in token) return token;
    }
    if (token === 'true') return true;
    if (token === 'false') return false;
    if (token === 'null') return null;
    const num = Number(token);
    return Number.isNaN(num) ? token : num;
  }
  function parseLeaf() {
    const key = next();
    if (key === 'true') return { op: 'true' };
    if (key === 'false') return { op: 'false' };
    const operator = peek();
    if (['==', '!=', '=~', '>', '<', '>=', '<='].includes(operator)) {
      next();
      return { op: 'compare', key, operator, value: parseValue() };
    }
    if (operator === 'in') {
      next();
      return { op: 'in', key, list: next() };
    }
    if (operator === 'not') {
      next();
      if (next() !== 'in') throw new Error('Expected in after not in when expression');
      return { op: 'notin', key, list: next() };
    }
    return { op: 'key', key };
  }

  const expr = parseOr();
  if (pos !== tokens.length) {
    throw new Error(`Unexpected token in when expression: ${serialized}`);
  }
  return expr;
}

export function evaluateWhen(expr, getValue = getContextValue) {
  if (!expr) return true;
  switch (expr.op) {
    case 'true': return true;
    case 'false': return false;
    case 'key': return Boolean(getValue(expr.key));
    case 'not': return !evaluateWhen(expr.expr, getValue);
    case 'and': return evaluateWhen(expr.left, getValue) && evaluateWhen(expr.right, getValue);
    case 'or': return evaluateWhen(expr.left, getValue) || evaluateWhen(expr.right, getValue);
    case 'in': {
      const list = getValue(expr.list);
      return Array.isArray(list) && list.includes(getValue(expr.key));
    }
    case 'notin': {
      const list = getValue(expr.list);
      return !(Array.isArray(list) && list.includes(getValue(expr.key)));
    }
    case 'compare': {
      const value = getValue(expr.key);
      const expected = expr.value;
      switch (expr.operator) {
        case '==': return value === expected;
        case '!=': return value !== expected;
        case '=~': {
          if (typeof value !== 'string') return false;
          const regex = expected && typeof expected === 'object'
            ? new RegExp(expected.regex, expected.flags)
            : new RegExp(String(expected));
          return regex.test(value);
        }
        case '>': return value > expected;
        case '<': return value < expected;
        case '>=': return value >= expected;
        case '<=': return value <= expected;
        default: return false;
      }
    }
    default: return false;
  }
}

// -- Commands ---------------------------------------------------------------
// Monaco's CommandsRegistry: a stack of handlers per id; the most
// recently registered wins, disposing reveals the previous.

const commandStacks = new Map();
const willExecute = new Emitter();
const didExecute = new Emitter();
export const onWillExecuteCommand = willExecute.event;
export const onDidExecuteCommand = didExecute.event;

export function registerCommand(id, handler) {
  const entry = typeof handler === 'function' ? { handler } : handler;
  let stack = commandStacks.get(id);
  if (!stack) {
    stack = [];
    commandStacks.set(id, stack);
  }
  stack.push(entry);
  return {
    dispose() {
      const index = stack.indexOf(entry);
      if (index >= 0) stack.splice(index, 1);
      if (!stack.length) commandStacks.delete(id);
    },
  };
}

export function getCommand(id) {
  const stack = commandStacks.get(id);
  return stack && stack.length ? stack[stack.length - 1] : undefined;
}

export function hasCommand(id) {
  return getCommand(id) !== undefined;
}

/** Monaco's StandaloneCommandService.executeCommand. */
export async function executeCommand(id, ...args) {
  const command = getCommand(id);
  if (!command) throw new Error(`command '${id}' not found`);
  willExecute.fire({ commandId: id, args });
  const accessor = () => undefined;
  accessor.get = accessor;
  const result = typeof command.handler === 'function'
    ? command.handler(accessor, ...args)
    : command.run(accessor, ...args);
  const resolved = await result;
  didExecute.fire({ commandId: id, args });
  return resolved;
}

// -- Keybinding rules -------------------------------------------------------
// Dynamic rules (addKeybindingRule(s), addCommand, addAction) in
// registration order; resolution prefers the last rule whose `when`
// holds, as Monaco's resolver does for equal weights. A rule with
// command '-id' removes bindings for that command.

const keybindingRules = [];

export function addKeybindingRule(rule) {
  return addKeybindingRules([rule]);
}

export function addKeybindingRules(rules) {
  const added = rules.map((rule) => ({
    keybinding: rule.keybinding,
    command: rule.command,
    commandArgs: rule.commandArgs,
    when: parseWhen(rule.when),
    whenText: rule.when,
  }));
  keybindingRules.push(...added);
  return {
    dispose() {
      for (const rule of added) {
        const index = keybindingRules.indexOf(rule);
        if (index >= 0) keybindingRules.splice(index, 1);
      }
    },
  };
}

/** The rule a keybinding resolves to now, or null. */
export function resolveKeybinding(keybinding) {
  let resolved = null;
  for (const rule of keybindingRules) {
    if (rule.keybinding !== keybinding) continue;
    if (typeof rule.command === 'string' && rule.command.startsWith('-')) {
      if (resolved && resolved.command === rule.command.slice(1)) resolved = null;
      continue;
    }
    if (!evaluateWhen(rule.when)) continue;
    resolved = rule;
  }
  return resolved;
}

// -- Service overrides (`IEditorOverrideServices`) --------------------------
//
// Monaco's `StandaloneServices.initialize(overrides)` runs once:
// the first create (or other API call that touches the services)
// fixes the overrides, later ones are ignored. Each override
// replaces the standalone service of that id where Rustaco has a
// service to replace (dialog, notification); unknown ids are
// accepted and ignored, as Monaco accepts them.

let serviceOverrides = null;

export function initializeServices(overrides) {
  if (serviceOverrides) return;
  serviceOverrides = { ...(overrides ?? {}) };
}

export function getServiceOverride(id) {
  return serviceOverrides?.[id];
}

// -- Notification and dialog (standalone semantics) -------------------------

const NO_OP_NOTIFICATION = {
  progress: { infinite() {}, total() {}, worked() {}, done() {} },
  updateMessage() {},
  updateActions() {},
  updateSeverity() {},
  close() {},
  onDidClose: () => ({ dispose() {} }),
};

const standaloneNotificationService = {
  info(message) {
    return this.notify({ severity: 2, message });
  },
  warn(message) {
    return this.notify({ severity: 4, message });
  },
  error(error) {
    return this.notify({ severity: 8, message: error });
  },
  notify(notification) {
    switch (notification.severity) {
      case 8:
        console.error(notification.message);
        break;
      case 4:
        console.warn(notification.message);
        break;
      default:
        console.log(notification.message);
        break;
    }
    return NO_OP_NOTIFICATION;
  },
  prompt() {
    return NO_OP_NOTIFICATION;
  },
  status() {
    return { close() {} };
  },
};

function confirmText(message, detail) {
  let text = message;
  if (detail) {
    text += `\n\n${typeof detail === 'object'
      ? (renderMarkdownPlainText(detail) ?? detail.value ?? '')
      : detail}`;
  }
  return window.confirm(text);
}

const standaloneDialogService = {
  async confirm(confirmation) {
    return {
      confirmed: confirmText(confirmation.message, confirmation.detail),
      checkboxChecked: false,
    };
  },
  async prompt(prompt) {
    let result;
    if (confirmText(prompt.message, prompt.detail)) {
      const buttons = [...(prompt.buttons ?? [])];
      if (prompt.cancelButton && typeof prompt.cancelButton !== 'string'
        && typeof prompt.cancelButton !== 'boolean') {
        buttons.push(prompt.cancelButton);
      }
      result = await buttons[0]?.run({ checkboxChecked: false });
    }
    return { result };
  },
  async error(message, detail) {
    await this.prompt({ type: 8, message, detail });
  },
};

/** The notification service, honouring an override. */
export function getNotificationService() {
  return getServiceOverride('notificationService')
    ?? standaloneNotificationService;
}

/** The dialog service, honouring an override. */
export function getDialogService() {
  return getServiceOverride('dialogService') ?? standaloneDialogService;
}
