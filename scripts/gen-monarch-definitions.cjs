// Exports the Monarch language definitions shipped in monaco-editor 0.58.0 (esm/vs/languages/definitions) to JSON,
// for the Rust Monarch port. Regular expressions are written as {"$re": source, "flags": flags}. Each entry is
// { id, aliases, mimetypes, language, conf }, read from the definition module named by the register.js loader.
//
//   node scripts/gen-monarch-definitions.cjs
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.join(__dirname, '../node_modules/monaco-editor/esm/vs/languages/definitions');
const out = path.join(__dirname, '../crates/rustaco-core/data/monarch-definitions.json');
const folders = fs.readdirSync(root).filter((f) => fs.existsSync(path.join(root, f, 'register.js')));
const entries = [];
const skipped = [];

function encode(value, where, problems) {
  // The definitions run in a separate VM realm, so a RegExp there fails `instanceof RegExp`.
  if (Object.prototype.toString.call(value) === '[object RegExp]') return { $re: value.source, flags: value.flags };
  if (typeof value === 'function') { problems.push(where); return null; }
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

// The module's source with its imports resolved: an import of conf or language from a sibling module becomes the
// sibling's value, and the editor and contribution imports are dropped (they register providers, not tokens).
function moduleSource(file, sandbox) {
  let src = fs.readFileSync(file, 'utf8');
  const bindings = [];
  src = src.replace(/^import\s+\{([^}]*)\}\s+from\s+'([^']+)';?\s*$/gm, (line, names, from) => {
    if (!from.startsWith('.') || from.endsWith('_.contribution.js') || from.includes('editor.api')) return '';
    const target = path.join(path.dirname(file), from);
    const targetSandbox = { __out: null };
    vm.runInNewContext(moduleSource(target, targetSandbox) + '\n__out = { conf: typeof conf !== "undefined" ? conf : undefined, language: typeof language !== "undefined" ? language : undefined };', targetSandbox);
    for (const part of names.split(',').map((x) => x.trim()).filter(Boolean)) {
      const [orig, local] = part.split(/\s+as\s+/);
      bindings.push(`const ${local || orig} = __imports[${JSON.stringify(orig)}];`);
      sandbox.__imports = sandbox.__imports || {};
      sandbox.__imports[orig] = targetSandbox.__out[orig];
    }
    return '';
  });
  src = src.replace(/^export\s+\{[^}]*\};?\s*$/gm, '').replace(/^export\s+/gm, '');
  // The editor's languages API registers providers; a no-op stands in for it.
  return 'const languages = new Proxy({}, { get: () => () => undefined });\n' + bindings.join('\n') + '\n' + src;
}

for (const folder of folders.sort()) {
  const reg = fs.readFileSync(path.join(root, folder, 'register.js'), 'utf8');
  const id = /id:\s*["']([^"']+)["']/.exec(reg)[1];
  const loader = /import\('\.\/([^']+)'\)/.exec(reg);
  const file = path.join(root, folder, loader[1]);
  const sandbox = { __out: null };
  try {
    vm.runInNewContext(moduleSource(file, sandbox) + '\n__out = { language: typeof language !== "undefined" ? language : undefined, conf: typeof conf !== "undefined" ? conf : undefined };', sandbox);
  } catch (e) {
    skipped.push(`${id}: ${e.message}`);
    continue;
  }
  if (!sandbox.__out.language || !sandbox.__out.language.tokenizer) {
    skipped.push(`${id}: no Monarch tokenizer`);
    continue;
  }
  const problems = [];
  const language = encode(sandbox.__out.language, id, problems);
  if (problems.length) {
    skipped.push(`${id}: functions at ${problems.join(', ')}`);
    continue;
  }
  // The registration's names: `aliases` match a language by name, `mimetypes` by MIME type (see languagesRegistry).
  const literal = (key) => {
    const m = new RegExp(key + ':\\s*(\\[[^\\]]*\\])').exec(reg);
    return m ? vm.runInNewContext(m[1]) : [];
  };
  entries.push({
    id,
    aliases: literal('aliases'),
    mimetypes: literal('mimetypes'),
    language,
    conf: sandbox.__out.conf ? encode(sandbox.__out.conf, id, []) : null,
  });
}

fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, JSON.stringify(entries) + '\n');
console.log(`wrote ${entries.length} Monarch definitions to ${out}`);
for (const s of skipped) console.log(`skipped ${s}`);
