// Sources for the parser conformance run: the pinned lib files, Monaco's own sources, hand-written
// snippets for the awkward corners of the grammar, and seeded mutations of them for error recovery.
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');

function libFiles() {
  const text = fs.readFileSync(path.join(ROOT, 'web/pinned/vs/languages/features/typescript/lib/lib.js'), 'utf8');
  const body = text.slice(0, text.lastIndexOf('export'));
  const map = new Function(`${body}; return libFileMap;`)();
  return Object.entries(map).map(([name, source]) => ({ name: `lib:${name}`, fileName: `/${name}`, source }));
}

function walk(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

function monacoFiles() {
  const base = path.join(ROOT, 'node_modules/monaco-editor');
  const files = [path.join(base, 'monaco.d.ts'), path.join(base, 'esm/vs/editor/editor.api.d.ts')];
  files.push(...walk(path.join(base, 'esm')).filter((f) => f.endsWith('.js')));
  return files.map((f) => ({ name: `monaco:${path.relative(base, f)}`, fileName: f.slice(ROOT.length), source: fs.readFileSync(f, 'utf8') }));
}

// The pinned compiler's own source: 9 MB of JavaScript.
function compilerSource() {
  const { source } = require('../../scripts/ts-pinned.cjs');
  return [{ name: 'pinned:typescriptServices.js', fileName: '/typescriptServices.js', source: source() }];
}

// [extension, source]
const SNIPPETS = require('./ts-parse-snippets.cjs');

function snippets() {
  return SNIPPETS.map(([ext, source], i) => ({ name: `snippet:${i}.${ext}`, fileName: `/s${i}.${ext}`, source }));
}

const PIECES = [
  '{', '}', '(', ')', '[', ']', '<', '>', ';', ',', ':', '.', '?', '?.', '=>', '=', '+', '-', '*', '/', '|', '&', '!', '@', '#',
  '`', '${', '"', "'", '...', '/**', '*/', '//', '\n', ' ', 'a', 'b', '0', '1n', 'const ', 'let ', 'class ', 'function ',
  'interface ', 'type ', 'enum ', 'namespace ', 'module ', 'declare ', 'import ', 'export ', 'from ', 'as ', 'async ', 'await ',
  'yield ', 'return ', 'if ', 'else ', 'for ', 'of ', 'in ', 'new ', 'this', 'super', 'static ', 'get ', 'set ', 'public ',
  'readonly ', 'abstract ', 'extends ', 'implements ', 'keyof ', 'typeof ', 'infer ', 'asserts ', 'is ', 'satisfies ',
  '@param ', '@type ', '@typedef ', '@template ', '@returns ', '{@link ', '\\u0041', '\u{1F600}', '\uD800', '\u2028', '<<<<<<< ',
  '=======\n', '>>>>>>> ', '</', '/>',
];

function mutations(samples, seed, count) {
  let state = seed >>> 0;
  const next = (n) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return Math.floor((state / 4294967296) * n);
  };
  const out = [];
  for (let i = 0; i < count; i++) {
    const base = samples[next(samples.length)];
    let source = base.source;
    if (source.length > 1500) {
      const start = next(source.length - 1500);
      source = source.slice(start, start + 1500);
    }
    for (let edits = 1 + next(4); edits > 0; edits--) {
      const at = next(source.length + 1);
      const remove = next(3) === 0 ? next(12) : 0;
      const insert = next(5) === 0 ? '' : PIECES[next(PIECES.length)];
      source = source.slice(0, at) + insert + source.slice(at + remove);
      if (next(10) === 0) source = source.slice(0, next(source.length + 1));
    }
    const ext = base.fileName.slice(base.fileName.lastIndexOf('.') + 1);
    out.push({ name: `mutation:${i} of ${base.name}`, fileName: `/m${i}.${ext}`, source });
  }
  return out;
}

// TypeScript 5.9.3 never returns from a JSDoc tag name that ends with `-` where its comment ends:
// `scanJsDocToken` loops on `pos < end && isIdentifierPart(char) || char === '-'`. The port stops at
// the comment's end, so there is nothing to compare these with (PORT_PLAN section 7, item 11).
function hangsTypeScript(source) {
  return /@[\p{ID_Continue}$\u200c\u200d-]*-\*\//u.test(source);
}

module.exports = { libFiles, monacoFiles, compilerSource, snippets, mutations, hangsTypeScript };
