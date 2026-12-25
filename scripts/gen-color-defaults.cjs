// Generates crates/rustaco-core/data/color-defaults.json from the pinned
// monaco-editor 0.58.0 ESM tree: every registerColor(id, defaults, ...)
// in the modules the standalone editor loads, with the defaults expression
// evaluated against stubs for Monaco's colour-transform helpers
// (transparent/darken/lighten/lessProminent/oneOf/ifDefinedThenElse/
// withOpacity) and Color. Identifiers that hold a registered colour id
// (registerColor returns the id) resolve to that id, including imports.
//
// Output: [{ id, defaults }] in registration order (standalone theme
// service colour modules first, in its import order, then the remaining
// registering modules by path). A defaults value is one of:
//   null | "#hex" | "colorId" | { op, ... } | { light, dark, hcDark, hcLight }
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const VS = path.join(ROOT, 'node_modules/monaco-editor/esm/vs');
const OUT = path.join(ROOT, 'crates/rustaco-core/data/color-defaults.json');

const COLOR_MODULES = [
  'baseColors', 'chartsColors', 'confettiColors', 'editorColors',
  'inputColors', 'listColors', 'menuColors', 'minimapColors',
  'miscColors', 'quickpickColors', 'searchColors',
].map((name) => `platform/theme/common/colors/${name}.js`);

function jsFiles(dir, prefix = '') {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) out.push(...jsFiles(path.join(dir, entry.name), rel));
    else if (entry.name.endsWith('.js')) out.push(rel);
  }
  return out;
}

const allFiles = jsFiles(VS);
const registering = allFiles.filter((rel) =>
  fs.readFileSync(path.join(VS, rel), 'utf8').includes("registerColor('"));
const ordered = [
  ...COLOR_MODULES,
  ...registering.filter((rel) => !COLOR_MODULES.includes(rel)),
];

// Split a call's argument list starting just after '('; returns the
// argument source texts and the index just past ')'.
function splitArgs(text, start) {
  const args = [];
  let depth = 0;
  let argStart = start;
  let i = start;
  while (i < text.length) {
    const c = text[i];
    if (c === "'" || c === '"' || c === '`') {
      i++;
      while (i < text.length && text[i] !== c) {
        if (text[i] === '\\') i++;
        i++;
      }
    } else if (c === '/' && text[i + 1] === '/') {
      while (i < text.length && text[i] !== '\n') i++;
      continue;
    } else if (c === '/' && text[i + 1] === '*') {
      i = text.indexOf('*/', i) + 1;
    } else if ('([{'.includes(c)) depth++;
    else if (')]}'.includes(c)) {
      if (depth === 0) {
        args.push(text.slice(argStart, i));
        return { args, end: i + 1 };
      }
      depth--;
    } else if (c === ',' && depth === 0) {
      args.push(text.slice(argStart, i));
      argStart = i + 1;
    }
    i++;
  }
  throw new Error('unterminated call');
}

// Per-file: imports (local name -> [file, exported name]), const
// assignments (name -> expression source), registerColor calls in order
// ({ id, defaultsSource, assignedName }).
const files = new Map();
for (const rel of ordered) {
  const text = fs.readFileSync(path.join(VS, rel), 'utf8');
  const imports = new Map();
  for (const match of text.matchAll(/import\s*\{([^}]*)\}\s*from\s*'([^']+)'/g)) {
    const target = path.posix.normalize(path.posix.join(path.posix.dirname(rel), match[2]));
    for (const part of match[1].split(',')) {
      const [name, alias] = part.trim().split(/\s+as\s+/);
      if (name) imports.set(alias || name, [target, name]);
    }
  }
  const consts = new Map();
  for (const match of text.matchAll(/^(?:export\s+)?(?:const|let)\s+([A-Za-z_$][\w$]*)\s*=\s*/gm)) {
    const start = match.index + match[0].length;
    // Expression runs to the semicolon at depth 0.
    let depth = 0;
    let i = start;
    while (i < text.length) {
      const c = text[i];
      if (c === "'" || c === '"' || c === '`') {
        i++;
        while (i < text.length && text[i] !== c) {
          if (text[i] === '\\') i++;
          i++;
        }
      } else if ('([{'.includes(c)) depth++;
      else if (')]}'.includes(c)) depth--;
      else if (c === ';' && depth === 0) break;
      i++;
    }
    consts.set(match[1], text.slice(start, i));
  }
  const calls = [];
  const pattern = /registerColor\(/g;
  let match;
  while ((match = pattern.exec(text))) {
    // Skip the definition/import mentions: a call's first argument is a string.
    const rest = text.slice(match.index + match[0].length);
    if (!/^\s*'/.test(rest)) continue;
    const { args } = splitArgs(text, match.index + match[0].length);
    const id = JSON.parse(args[0].trim().replace(/'/g, '"'));
    calls.push({ id, defaultsSource: args[1] });
  }
  files.set(rel, { imports, consts, calls });
}

// Evaluate a defaults expression. Colour values are represented as:
//   null, '#hex' string, 'colorId' string, { rgba: [r,g,b,a] },
//   { op: 'transparent'|'darken'|'lighten'|'opacity', value, factor },
//   { op: 'lessProminent', value, background, factor, transparency },
//   { op: 'oneOf', values }, { op: 'ifDefinedThenElse', if, then, else },
//   { light, dark, hcDark, hcLight }
const rgbaHex = (r, g, b, a) => a >= 1
  ? `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`
  : { rgba: [r, g, b, a] };

function makeColor(value) {
  // A Color instance expression: wraps a colour value with methods.
  return {
    __color: value,
    transparent: (factor) => ({ op: 'transparent', value, factor }),
    darken: (factor) => ({ op: 'darken', value, factor }),
    lighten: (factor) => ({ op: 'lighten', value, factor }),
  };
}
const Color = {
  black: makeColor('#000000'),
  white: makeColor('#ffffff'),
  red: makeColor('#ff0000'),
  blue: makeColor('#0000ff'),
  green: makeColor('#008000'),
  cyan: makeColor('#00ffff'),
  lightgrey: makeColor('#d3d3d3'),
  transparent: makeColor({ rgba: [0, 0, 0, 0] }),
  fromHex: (hex) => makeColor(hex),
};
function RGBA(r, g, b, a = 1) {
  return { rgba: [r, g, b, a] };
}
function ColorCtor(value) {
  return makeColor(value);
}

const helpers = {
  transparent: (value, factor) => ({ op: 'transparent', value: unwrap(value), factor }),
  darken: (value, factor) => ({ op: 'darken', value: unwrap(value), factor }),
  lighten: (value, factor) => ({ op: 'lighten', value: unwrap(value), factor }),
  withOpacity: (value, opacity) => ({ op: 'opacity', value: unwrap(value), factor: opacity }),
  lessProminent: (value, background, factor, transparency) => ({
    op: 'lessProminent', value: unwrap(value), background: unwrap(background), factor, transparency,
  }),
  oneOf: (...values) => ({ op: 'oneOf', values: values.map(unwrap) }),
  ifDefinedThenElse: (id, then, els) => ({
    op: 'ifDefinedThenElse', if: unwrap(id), then: unwrap(then), else: unwrap(els),
  }),
  Color: Object.assign(ColorCtor, Color),
  RGBA,
};
function unwrap(value) {
  if (value && typeof value === 'object' && '__color' in value) return unwrap(value.__color);
  if (value && typeof value === 'object' && Array.isArray(value.rgba)) {
    const [r, g, b, a] = value.rgba;
    return rgbaHex(r, g, b, a);
  }
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    const out = {};
    for (const [key, v] of Object.entries(value)) out[key] = unwrap(v);
    return out;
  }
  return value;
}

const evaluatedConsts = new Map(); // `${rel}:${name}` -> value
function evaluate(rel, source, depth = 0) {
  if (depth > 20) throw new Error(`too deep evaluating ${source} in ${rel}`);
  const file = files.get(rel);
  const scope = { ...helpers };
  const identifiers = new Set(source.match(/[A-Za-z_$][\w$]*/g) || []);
  for (const name of identifiers) {
    if (name in helpers) continue;
    if (file && file.consts.has(name)) {
      scope[name] = constValue(rel, name, depth + 1);
    } else if (file && file.imports.has(name)) {
      const [target, exported] = file.imports.get(name);
      if (files.has(target) && files.get(target).consts.has(exported)) {
        scope[name] = constValue(target, exported, depth + 1);
      }
    }
  }
  const names = Object.keys(scope);
  // eslint-disable-next-line no-new-func
  const fn = new Function(...names, `'use strict'; return (${source});`);
  return unwrap(fn(...names.map((name) => scope[name])));
}
function constValue(rel, name, depth) {
  const key = `${rel}:${name}`;
  if (evaluatedConsts.has(key)) return evaluatedConsts.get(key);
  const source = files.get(rel).consts.get(name);
  let value;
  const register = source.match(/^registerColor\(\s*'([^']+)'/);
  if (register) value = register[1];
  else value = evaluate(rel, source, depth);
  evaluatedConsts.set(key, value);
  return value;
}

const byId = new Map();
for (const rel of ordered) {
  for (const call of files.get(rel).calls) {
    const defaults = evaluate(rel, call.defaultsSource);
    // Re-registering keeps the original position, replaces defaults.
    byId.set(call.id, { id: call.id, defaults });
  }
}

const out = [...byId.values()];
fs.mkdirSync(path.dirname(OUT), { recursive: true });
fs.writeFileSync(OUT, `${JSON.stringify(out, null, 1)}\n`);
console.log(`wrote ${out.length} colour defaults to ${path.relative(ROOT, OUT)}`);
