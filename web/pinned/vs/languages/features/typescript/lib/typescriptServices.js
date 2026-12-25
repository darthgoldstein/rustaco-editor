// Loader for the split pinned typescriptServices.js (see
// scripts/vendor-pinned.cjs). The original Monaco 0.58.0 module is
// stored as 3 byte-slice parts because the single file exceeds
// the GitHub connector's per-file push limit; this module fetches the
// parts, concatenates them byte-identically (sha256 recorded in
// web/pinned/MANIFEST.json), imports the result from a Blob URL, and
// re-exports the original exports. The worker runs Monaco's code
// unchanged.
const partUrls = ['./typescriptServices.part1.js', './typescriptServices.part2.js', './typescriptServices.part3.js']
  .map((name) => new URL(name, import.meta.url));
const chunks = await Promise.all(partUrls.map(async (url) => {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`failed to load ${url}: ${response.status}`);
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
