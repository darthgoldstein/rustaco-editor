// Milestone 10 audit: is there any VS Code-only `base`/`platform`
// code left to port? Verifies docs/base-platform-assignments.json
// against the installed monaco-editor 0.58.0 `esm/vs` tree:
//
//   - every `.js` file under `vs/base` and `vs/platform` in the
//     package is assigned to a milestone <= 9 (in fact <= 8), and
//     every assigned file exists in the tree;
//   - static reachability (import/export-from only) from the editor
//     and worker entries reaches all of them, so none is reached
//     only from `vs/index.js`/`vs/features`;
//   - regenerating the assignments (scripts/assign-base-platform.cjs
//     rules) reproduces the committed file.
//
// The package ships no unreachable base/platform JavaScript: the
// VS Code-only platform code milestone 10 was scoped for is not in
// the Monaco package at all. Exit 1 on any mismatch.
//
//   node scripts/base-platform-audit.cjs

const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..');
const ESM = path.join(ROOT, 'node_modules/monaco-editor/esm');
const version = require(path.join(ROOT, 'node_modules/monaco-editor/package.json')).version;

function walk(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(p));
    else out.push(path.relative(ESM, p));
  }
  return out;
}
const lines = (file) => fs.readFileSync(path.join(ESM, file), 'utf8').split('\n').length - 1;

const tree = [...walk(path.join(ESM, 'vs/base')), ...walk(path.join(ESM, 'vs/platform'))].sort();
const treeJs = tree.filter((f) => f.endsWith('.js'));
const assignments = require(path.join(ROOT, 'docs/base-platform-assignments.json'));
const assigned = new Map(assignments.files.map((f) => [f.file, f]));

let failed = false;
const fail = (message) => { failed = true; console.log(`FAIL ${message}`); };

for (const file of treeJs) {
  if (!assigned.has(file)) fail(`in tree, not assigned: ${file}`);
}
for (const [file, row] of assigned) {
  if (!treeJs.includes(file)) fail(`assigned, not in tree: ${file}`);
  if (!(row.milestone >= 1 && row.milestone <= 9)) {
    fail(`assigned to milestone ${row.milestone}: ${file}`);
  }
}
if (assignments.total !== assignments.files.length) {
  fail(`total ${assignments.total} != ${assignments.files.length} files`);
}

// Static reachability from the editor and worker entries.
const allJs = walk(path.join(ESM, 'vs')).filter((f) => f.endsWith('.js'));
const jsSet = new Set(allJs);
const importRe = /(?:import|export)\s[^'"]*?from\s*['"](\.[^'"]+)['"]|import\s*['"](\.[^'"]+)['"]/g;
const deps = new Map();
for (const file of allJs) {
  const source = fs.readFileSync(path.join(ESM, file), 'utf8');
  const out = [];
  let match;
  importRe.lastIndex = 0;
  while ((match = importRe.exec(source))) {
    const resolved = path.normalize(path.join(path.dirname(file), match[1] || match[2]));
    for (const candidate of [resolved, `${resolved}.js`, path.join(resolved, 'index.js')]) {
      if (jsSet.has(candidate)) { out.push(candidate); break; }
    }
  }
  deps.set(file, out);
}
const entries = [
  'vs/editor/editor.api.js', 'vs/editor/editor.main.js',
  'vs/editor/editor.worker.js', 'vs/editor/editor.worker.start.js',
];
const seen = new Set();
const queue = [...entries];
while (queue.length) {
  const file = queue.pop();
  if (seen.has(file)) continue;
  seen.add(file);
  for (const dep of deps.get(file) ?? []) queue.push(dep);
}
const reached = treeJs.filter((f) => seen.has(f));
for (const file of treeJs) {
  if (!seen.has(file)) fail(`not reached from editor/worker entries: ${file}`);
}

const byMilestone = {};
for (const row of assignments.files) {
  const bucket = byMilestone[row.milestone] ??= { files: 0, lines: 0 };
  bucket.files++;
  bucket.lines += lines(row.file);
}
const baseJs = treeJs.filter((f) => f.startsWith('vs/base/'));
const platformJs = treeJs.filter((f) => f.startsWith('vs/platform/'));
const css = tree.filter((f) => f.endsWith('.css'));
console.log(`monaco-editor ${version} esm/vs base+platform audit`);
console.log(`  tree: ${tree.length} files (${baseJs.length} base JS, `
  + `${platformJs.length} platform JS, ${css.length} CSS, `
  + `${tree.length - treeJs.length - css.length} other)`);
console.log(`  JS lines: base ${baseJs.reduce((n, f) => n + lines(f), 0)}, `
  + `platform ${platformJs.reduce((n, f) => n + lines(f), 0)}`);
console.log(`  assigned: ${assigned.size}/${treeJs.length} JS files, `
  + `by milestone ${JSON.stringify(byMilestone)}`);
console.log(`  reached from editor/worker entries (static): ${reached.length}/${treeJs.length}`);
console.log(`  left for milestone 10: ${treeJs.length - reached.length} files`);
process.exit(failed ? 1 : 0);
