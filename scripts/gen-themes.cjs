// Exports the built-in themes of monaco-editor 0.58.0 (`editor/standalone/common/themes.js`) for the Rust
// theme port: one entry per theme, in registration order, as
// { name, base, inherit, rules: [{token, foreground?, background?, fontStyle?}], colors: [[id, value], ...] }.
// The colour ids are the strings the imported constants hold.
//
//   node scripts/gen-themes.cjs
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const esm = path.join(__dirname, '../node_modules/monaco-editor/esm/vs');
const out = path.join(__dirname, '../crates/rustaco-core/data/themes.json');

// The constants themes.js imports, with the colour id each one registers. Read from the modules that
// register them, so a renamed id is picked up rather than copied by hand.
const COLOR_IDS = {};
for (const file of [
  'editor/common/core/editorColorRegistry.js',
  'platform/theme/common/colors/editorColors.js',
]) {
  const src = fs.readFileSync(path.join(esm, file), 'utf8');
  for (const m of src.matchAll(/const (\w+) = registerColor\('([^']+)'/g)) COLOR_IDS[m[1]] = m[2];
}

let src = fs.readFileSync(path.join(esm, 'editor/standalone/common/themes.js'), 'utf8');
const bindings = [];
src = src.replace(/^import\s+(?:\{([^}]*)\}\s+from\s+)?'[^']+';?$/gm, (line, names) => {
  for (const part of (names ?? '').split(',').map((x) => x.trim()).filter(Boolean)) {
    const [orig, local] = part.split(/\s+as\s+/);
    const id = COLOR_IDS[orig];
    if (!id) throw new Error(`no colour id known for ${orig}`);
    bindings.push(`const ${local || orig} = ${JSON.stringify(id)};`);
  }
  return '';
});
src = src.replace(/^export\s+\{[^}]*\};?$/gm, '');
const sandbox = { __exports: null };
vm.runInNewContext(
  `${bindings.join('\n')}\n${src}\n__exports = { vs, vs_dark, hc_black, hc_light };`,
  sandbox,
);

const themes = [
  ['vs', sandbox.__exports.vs],
  ['vs-dark', sandbox.__exports.vs_dark],
  ['hc-black', sandbox.__exports.hc_black],
  ['hc-light', sandbox.__exports.hc_light],
].map(([name, data]) => ({
  name,
  base: data.base,
  inherit: data.inherit,
  rules: data.rules,
  colors: Object.entries(data.colors),
}));

fs.writeFileSync(out, `${JSON.stringify(themes, null, 1)}\n`);
console.log(`wrote ${themes.length} themes to ${path.relative(process.cwd(), out)}`);
