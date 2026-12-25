// Vendors pinned Monaco 0.58.0 ESM dependency closures into web/pinned/vs/.
//
// Milestone 8 ruling: pinned components (marked, DOMPurify, language
// workers, the diff engine) run unchanged, not reimplemented. Their ESM
// files use relative imports, so copying the transitive closure with the
// same layout under web/pinned/vs/ lets the browser load them exactly as
// shipped. Every copied file is byte-identical to the installed
// monaco-editor package; web/pinned/MANIFEST.json records sha256 per file.
//
// Usage: node scripts/vendor-pinned.cjs <entry> [<entry>...]
//   entries are paths under esm/vs, e.g. base/browser/markdownRenderer.js
// Existing vendored files are kept; the manifest is rewritten to cover the
// union of the requested closures and whatever is already vendored.
//
// Split storage: typescriptServices.js (9,075,748 bytes) exceeds the
// GitHub connector's per-file push limit (7,657,983 bytes), so it is
// stored as three byte-slice parts plus a small loader module at the
// original path. The loader fetches the parts, concatenates them
// byte-identically, and imports the result from a Blob URL, re-exporting
// the original module's exports. Storage-only: the worker runs exactly
// Monaco's code. The manifest's `split` section records the original
// file's sha256 and each part's path/bytes/sha256 in order.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const VS = path.join(ROOT, 'node_modules/monaco-editor/esm/vs');
const OUT = path.join(ROOT, 'web/pinned');
const entries = process.argv.slice(2);
if (!entries.length) {
  console.error('usage: node scripts/vendor-pinned.cjs <entry under esm/vs> [...]');
  process.exit(1);
}

const closure = new Set();
const stack = [...entries];
while (stack.length) {
  const rel = stack.pop();
  if (closure.has(rel)) continue;
  const full = path.join(VS, rel);
  if (!fs.existsSync(full)) {
    console.error(`missing pinned file: ${rel}`);
    process.exit(1);
  }
  closure.add(rel);
  if (!rel.endsWith('.js')) continue;
  const text = fs.readFileSync(full, 'utf8');
  for (const match of text.matchAll(/(?:from\s+|import\s+)['"](\.[^'"]+)['"]/g)) {
    stack.push(path.posix.normalize(path.posix.join(path.posix.dirname(rel), match[1])));
  }
}

let copied = 0;
for (const rel of closure) {
  const src = path.join(VS, rel);
  const dst = path.join(OUT, 'vs', rel);
  const bytes = fs.readFileSync(src);
  if (fs.existsSync(dst) && fs.readFileSync(dst).equals(bytes)) continue;
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.writeFileSync(dst, bytes);
  copied++;
}

// Split typescriptServices.js into parts + loader (see header). Runs
// whenever the file is vendored or already present in split form.
const SPLIT_REL = 'languages/features/typescript/lib/typescriptServices.js';
const SPLIT_PARTS = 3;
const split = {};
{
  const src = path.join(VS, SPLIT_REL);
  const dst = path.join(OUT, 'vs', SPLIT_REL);
  if (fs.existsSync(src) && (closure.has(SPLIT_REL) || fs.existsSync(dst))) {
    const bytes = fs.readFileSync(src);
    const partSize = Math.ceil(bytes.length / SPLIT_PARTS);
    const parts = [];
    for (let i = 0; i < SPLIT_PARTS; i++) {
      const slice = bytes.subarray(i * partSize, (i + 1) * partSize);
      const partRel = SPLIT_REL.replace(/\.js$/, `.part${i + 1}.js`);
      const partDst = path.join(OUT, 'vs', partRel);
      fs.mkdirSync(path.dirname(partDst), { recursive: true });
      if (!fs.existsSync(partDst) || !fs.readFileSync(partDst).equals(slice)) {
        fs.writeFileSync(partDst, slice);
        copied++;
      }
      parts.push({
        path: `vs/${partRel}`,
        bytes: slice.length,
        sha256: crypto.createHash('sha256').update(slice).digest('hex'),
      });
    }
    const loader = `// Loader for the split pinned typescriptServices.js (see
// scripts/vendor-pinned.cjs). The original Monaco 0.58.0 module is
// stored as ${SPLIT_PARTS} byte-slice parts because the single file exceeds
// the GitHub connector's per-file push limit; this module fetches the
// parts, concatenates them byte-identically (sha256 recorded in
// web/pinned/MANIFEST.json), imports the result from a Blob URL, and
// re-exports the original exports. The worker runs Monaco's code
// unchanged.
const partUrls = [${parts.map((p) => `'./${path.posix.basename(p.path)}'`).join(', ')}]
  .map((name) => new URL(name, import.meta.url));
const chunks = await Promise.all(partUrls.map(async (url) => {
  const response = await fetch(url);
  if (!response.ok) throw new Error(\`failed to load \${url}: \${response.status}\`);
  return response.arrayBuffer();
}));
const blobUrl = URL.createObjectURL(
  new Blob(chunks, { type: 'application/javascript' }));
const mod = await import(blobUrl);
URL.revokeObjectURL(blobUrl);
export const EndOfLineState = mod.EndOfLineState;
export const IndentStyle = mod.IndentStyle;
export const ScriptKind = mod.ScriptKind;
export const ScriptTarget = mod.ScriptTarget;
export const TokenClass = mod.TokenClass;
export const createClassifier = mod.createClassifier;
export const createLanguageService = mod.createLanguageService;
export const displayPartsToString = mod.displayPartsToString;
export const flattenDiagnosticMessageText = mod.flattenDiagnosticMessageText;
export const typescript = mod.typescript;
`;
    if (!fs.existsSync(dst) || fs.readFileSync(dst, 'utf8') !== loader) {
      fs.writeFileSync(dst, loader);
      copied++;
    }
    split[`vs/${SPLIT_REL}`] = {
      bytes: bytes.length,
      sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
      parts,
    };
  }
}

// Manifest over everything vendored so far.
const files = {};
let totalBytes = 0;
function walk(dir, prefix) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const full = path.join(dir, entry.name);
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) walk(full, rel);
    else {
      const bytes = fs.readFileSync(full);
      files[rel] = {
        bytes: bytes.length,
        sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
      };
      totalBytes += bytes.length;
    }
  }
}
walk(path.join(OUT, 'vs'), 'vs');
// The diff engine (`@vscode/diff`) lives outside esm/vs, at
// esm/external/...; its closure lands in web/pinned/external/ by the
// same relative layout.
if (fs.existsSync(path.join(OUT, 'external'))) walk(path.join(OUT, 'external'), 'external');
const license = fs.readFileSync(path.join(ROOT, 'node_modules/monaco-editor/LICENSE'), 'utf8');
fs.writeFileSync(path.join(OUT, 'LICENSE.monaco'), license);
fs.writeFileSync(path.join(OUT, 'MANIFEST.json'), JSON.stringify({
  version: '0.58.0',
  source: 'node_modules/monaco-editor/esm/vs (pinned monaco-editor package)',
  fileCount: Object.keys(files).length,
  totalBytes,
  split,
  files,
}, null, 2) + '\n');
console.log(`vendored ${closure.size} files in closure (${copied} copied/updated); ${Object.keys(files).length} files total, ${totalBytes} bytes`);
