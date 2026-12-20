// Assigns each base and platform file the editor reaches (from the import graph of esm/vs, starting at the
// editor and worker entry points) to the milestone in docs/PORT_PLAN.md that first needs it. Output: JSON.
// Usage: NODE_PATH=$(npm root -g) node scripts/assign-base-platform.cjs > docs/base-platform-assignments.json
const fs = require('node:fs');
const path = require('node:path');
const root = path.join(__dirname, '../node_modules/monaco-editor/esm');
const all = [];
(function walk(d) {
  for (const f of fs.readdirSync(d)) {
    const p = path.join(d, f);
    if (fs.statSync(p).isDirectory()) walk(p); else if (p.endsWith('.js')) all.push(p);
  }
})(path.join(root, 'vs'));
const set = new Set(all);
const re = /(?:import|export)\s[^'"]*?from\s*['"](\.[^'"]+)['"]|import\s*\(\s*['"](\.[^'"]+)['"]\s*\)|import\s*['"](\.[^'"]+)['"]/g;
const deps = new Map();
for (const f of all) {
  const s = fs.readFileSync(f, 'utf8');
  const out = [];
  let m;
  re.lastIndex = 0;
  while ((m = re.exec(s))) {
    const r = path.resolve(path.dirname(f), m[1] || m[2] || m[3]);
    for (const c of [r, r + '.js', path.join(r, 'index.js')]) if (set.has(c)) { out.push(c); break; }
  }
  deps.set(f, out);
}
const entries = ['vs/editor/editor.api.js', 'vs/editor/editor.main.js', 'vs/editor/editor.worker.js', 'vs/editor/editor.worker.start.js'].map((e) => path.join(root, e));
const seen = new Set();
const q = [...entries];
while (q.length) { const f = q.pop(); if (seen.has(f)) continue; seen.add(f); for (const d of deps.get(f) || []) q.push(d); }

// First matching rule wins. Milestone numbers follow docs/PORT_PLAN.md section 4.
const RULES = [
  [/\/base\/common\/(marked|dompurify)|\/base\/browser\/dompurify|\/base\/common\/codicons|\/base\/browser\/ui\/codicons/, 8, 'pinned component'],
  [/\/base\/browser\/(markdownRenderer|formattedTextRenderer|domSanitize|trustedTypes)\.js$/, 8, 'markdown and sanitising'],
  [/\/base\/common\/worker\//, 8, 'worker infrastructure'],
  [/\/base\/common\/diff\//, 7, 'diff editor'],
  [/\/base\/common\/observableInternal\//, 4, 'observable state used by models'],
  [/\/platform\/(instantiation|configuration|contextkey|keybinding|actions|action|commands|registry|observable|undoRedo|markers|editor|log|telemetry|product|environment|storage|files|label|jsonschemas|extensions|webWorker|window|layout|theme|defaultAccount|dataChannel|accessibilitySignal|accessibility|notification|dialogs|workspace|clipboard|dnd|history|userInteraction|progress|opener|markdown)\//, 4, 'editor services'],
  [/\/platform\/(quickinput|actionWidget|hover|contextview|list|contextmenu|dnd)\//, 7, 'contrib UI services'],
  [/\/base\/browser\//, 6, 'view and input'],
  [/\/base\/common\//, 1, 'base utilities'],
  [/\/base\/parts\//, 4, 'storage parts'],
];
const assign = (f) => {
  const r = path.relative(root, f);
  for (const [re2, m, why] of RULES) if (re2.test('/' + r)) return { milestone: m, why };
  return { milestone: 9, why: 'unmatched' };
};
const rows = [];
for (const f of seen) {
  if (!/\/vs\/(base|platform)\//.test(f)) continue;
  const a = assign(f);
  rows.push({ file: path.relative(root, f), ...a });
}
rows.sort((a, b) => a.file.localeCompare(b.file));
const counts = {};
for (const r of rows) counts[r.milestone] = (counts[r.milestone] || 0) + 1;
process.stdout.write(JSON.stringify({ source: 'monaco-editor 0.58.0 esm/vs, reached from editor and worker entries', total: rows.length, byMilestone: counts, files: rows }, null, 1) + '\n');
