// Exports the language registrations of monaco-editor 0.58.0 for the Rust Monarch port: one entry per registered
// language id, with its aliases, MIME types and its Monarch definition (the module export its loader returns).
// Regular expressions are written as {"$re": source, "flags": flags}. Each entry is
// { id, aliases, mimetypes, extensions, filenames, firstLine, language, conf }. `language` is null for a registered id
// that has no Monarch tokenizer. The entries are in the order that Monaco registers them, which decides which of two
// languages a file extension belongs to.
//
//   node scripts/gen-monarch-definitions.cjs
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const esm = path.join(__dirname, '../node_modules/monaco-editor/esm/vs');
const definitionsRoot = path.join(esm, 'languages/definitions');
const out = path.join(__dirname, '../crates/rustaco-core/data/monarch-definitions.json');

function walk(dir, found = []) {
  for (const f of fs.readdirSync(dir)) {
    const p = path.join(dir, f);
    if (fs.statSync(p).isDirectory()) walk(p, found);
    else if (p.endsWith('.js')) found.push(p);
  }
  return found;
}

function encode(value, where, problems) {
  // The definitions run in a separate VM realm, so a RegExp there fails `instanceof RegExp`.
  if (Object.prototype.toString.call(value) === '[object RegExp]') return { $re: value.source, flags: value.flags };
  if (typeof value === 'function') {
    problems.push(where);
    return null;
  }
  if (Array.isArray(value)) return value.map((v, i) => encode(v, `${where}[${i}]`, problems));
  if (value && typeof value === 'object') {
    const o = {};
    for (const k of Object.keys(value)) {
      if (value[k] === undefined) continue;
      o[k] = encode(value[k], `${where}.${k}`, problems);
    }
    return o;
  }
  return value;
}

// Evaluates a definition module once, and returns the values it exports, encoded as plain objects.
// Imports of sibling modules are bound to those modules' exports; the editor and contribution imports are dropped
// (they register providers, not tokens). The `languages` API is a no-op stand-in.
const moduleCache = new Map();
function loadModule(file) {
  if (moduleCache.has(file)) return moduleCache.get(file);
  let src = fs.readFileSync(file, 'utf8');
  const imports = {};
  const bindings = [];
  src = src.replace(/^import\s+\{([^}]*)\}\s+from\s+'([^']+)';?\s*$/gm, (line, names, from) => {
    if (!from.startsWith('.') || from.endsWith('_.contribution.js') || from.includes('editor.api')) return '';
    const target = loadModule(path.join(path.dirname(file), from));
    for (const part of names.split(',').map((x) => x.trim()).filter(Boolean)) {
      const [orig, local] = part.split(/\s+as\s+/);
      imports[local || orig] = target[orig];
      bindings.push(`const ${local || orig} = __imports[${JSON.stringify(local || orig)}];`);
    }
    return '';
  });
  // The names an `export { ... }` line lists, and the `language`/`conf` a module defines, are read back.
  const names = new Set();
  for (const m of src.matchAll(/^export\s+\{([^}]*)\};?\s*$/gm)) {
    for (const part of m[1].split(',').map((x) => x.trim()).filter(Boolean)) names.add(part.split(/\s+as\s+/)[0]);
  }
  src = src.replace(/^export\s+\{[^}]*\};?\s*$/gm, '').replace(/^export\s+/gm, '');
  for (const n of ['language', 'conf']) {
    if (new RegExp(`(const|let|var)\\s+${n}\\b`).test(src)) names.add(n);
  }
  const sandbox = { __imports: imports, __exports: null };
  const body = [...names].map((n) => `${JSON.stringify(n)}: typeof ${n} !== 'undefined' ? ${n} : undefined`).join(', ');
  const code = 'const languages = new Proxy({ IndentAction: { None: 0, Indent: 1, IndentOutdent: 2, Outdent: 3 } }, { get: (t, k) => (k in t ? t[k] : () => undefined) });\n' + bindings.join('\n') + '\n' + src +
    `\n__exports = { ${body} };`;
  vm.runInNewContext(code, sandbox);
  moduleCache.set(file, sandbox.__exports);
  return sandbox.__exports;
}

const entries = [];
const skipped = [];
const registrations = [];
for (const file of walk(esm).sort()) {
  const text = fs.readFileSync(file, 'utf8');
  if (!/registerLanguage\(\{|languages\.register\(\{/.test(text)) continue;
  // `registerLanguage` in the definitions, and `languages.register` for the languages that have a worker (JSON).
  for (const block of text.matchAll(/(?:registerLanguage|languages\.register)\(\{([\s\S]*?)\n\}\);/g)) {
    registrations.push({ file, body: block[1] });
  }
}

const seen = new Set();
for (const { file, body } of registrations) {
  const idMatch = /id:\s*["']([^"']+)["']/.exec(body);
  // Calls that are not a registration of a literal id (the API's own helper, for one) are not languages.
  if (!idMatch) continue;
  const id = idMatch[1];
  if (seen.has(id)) continue;
  seen.add(id);
  const aliases = literal(body, 'aliases');
  const mimetypes = literal(body, 'mimetypes');
  const loader = /import\('\.\/([^']+)'\)(\.then\(\(m\) => m\.(\w+)\))?/.exec(body);
  let language = null;
  let conf = null;
  if (loader && file.startsWith(definitionsRoot)) {
    const target = path.join(path.dirname(file), loader[1]);
    const exports = loadModule(target);
    // The loader returns either the module's `language` or, for some variants, a `{conf, language}` pair.
    const picked = loader[3] ? exports[loader[3]] : exports.language;
    const value = picked && picked.tokenizer ? picked : picked && picked.language;
    const pairConf = picked && picked.language ? picked.conf : exports.conf;
    if (value && value.tokenizer) {
      const problems = [];
      language = encode(value, id, problems);
      if (problems.length) {
        skipped.push(`${id}: functions at ${problems.join(', ')}`);
        language = null;
      }
      conf = pairConf ? encode(pairConf, id, []) : null;
    } else {
      skipped.push(`${id}: no Monarch tokenizer`);
    }
  }
  entries.push({
    id,
    aliases,
    mimetypes,
    extensions: literal(body, 'extensions'),
    filenames: literal(body, 'filenames'),
    firstLine: firstLine(body),
    language,
    conf,
    file,
  });
}

function firstLine(body) {
  const m = /firstLine:\s*("(?:[^"\\]|\\.)*")/.exec(body);
  return m ? vm.runInNewContext(m[1]) : undefined;
}

function literal(body, key) {
  const m = new RegExp(key + ':\\s*(\\[[^\\]]*\\])').exec(body);
  return m ? vm.runInNewContext(m[1]) : [];
}

// Two configurations are not the export of a language module, so they are read from their source. json's
// `richEditConfiguration` is a constant of its mode module, which Monaco registers when the language is first
// used. plaintext's is the first argument of the language configuration registry's constructor, and plaintext
// has no definition module at all.
function sourceLiteral(file, from, to, keep) {
  const text = fs.readFileSync(file, 'utf8');
  const start = text.indexOf(from);
  if (start < 0) throw new Error(`marker ${JSON.stringify(from)} not found in ${file}`);
  const open = text.indexOf('{', start);
  const end = text.indexOf(to, open);
  if (end < 0) throw new Error(`end ${JSON.stringify(to)} not found in ${file}`);
  return vm.runInNewContext('(' + text.slice(open, end + keep) + ')');
}

const jsonConf = sourceLiteral(
  path.join(esm, 'languages/features/json/jsonMode.js'),
  'const richEditConfiguration = ',
  '\n};',
  2,
);
const plaintextConf = sourceLiteral(
  path.join(esm, 'editor/common/languages/languageConfigurationRegistry.js'),
  'this._register(this.register(PLAINTEXT_LANGUAGE_ID, {',
  '}, 0));',
  1,
);
const jsonEntry = entries.find((e) => e.id === 'json');
if (!jsonEntry) throw new Error('json is not a registered language');
jsonEntry.conf = encode(jsonConf, 'json', []);
if (!entries.some((e) => e.id === 'plaintext')) {
  entries.push({
    id: 'plaintext',
    aliases: ['Plain Text', 'text'],
    mimetypes: ['text/plain'],
    extensions: ['.txt'],
    filenames: [],
    language: null,
    conf: encode(plaintextConf, 'plaintext', []),
  });
}

// plaintext comes first, then the languages of `register.all.js`, then JSON.
const order = [...fs.readFileSync(path.join(definitionsRoot, 'register.all.js'), 'utf8').matchAll(/import '\.\/(.*)'/g)]
  .map((m) => path.join(definitionsRoot, m[1]));
const rank = ({ id, file }) => (id === 'plaintext' ? -1 : order.includes(file) ? order.indexOf(file) : order.length);
entries.sort((a, b) => rank(a) - rank(b));
for (const entry of entries) delete entry.file;

fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, JSON.stringify(entries) + '\n');
const withTokens = entries.filter((e) => e.language).length;
console.log(`wrote ${entries.length} registered languages (${withTokens} with Monarch tokenizers) to ${out}`);
for (const s of skipped) console.log(`skipped ${s}`);
