// Lists every declaration in Monaco's editor.api.d.ts with its path, kind and owning milestone, as JSON.
// Usage: NODE_PATH=$(npm root -g) node scripts/api-declarations.cjs > docs/api-declarations.json
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');

const file = path.join(__dirname, '../node_modules/monaco-editor/esm/vs/editor/editor.api.d.ts');
const src = ts.createSourceFile(file, fs.readFileSync(file, 'utf8'), ts.ScriptTarget.Latest, true);

// Owning milestone (docs/PORT_PLAN.md section 4), by declaration path. Rules are checked in order.
const RULES = [
  [/^editor\.(createModel|getModel|getModels|onDidCreateModel|onWillDisposeModel|onDidChangeModelLanguage|setModelLanguage|setModelMarkers|getModelMarkers|removeAllMarkers|onDidChangeMarkers|setModelMarkers|TrackedRangeStickiness|EndOfLineSequence|DefaultEndOfLine|EndOfLinePreference|ITextModel|IModelDecoration|IModelDeltaDecoration|IModelDecorationOptions|IModelOptionsChangedEvent|ITextModelUpdateOptions|ITextModelChangeEvent|ModelDecorationOptions|IIdentifiedSingleEditOperation|ISingleEditOperation|IValidEditOperation|IModelContentChange|IModelContentChangedEvent|IModelChangedEvent|IModelLanguageChangedEvent|IModelLanguageSelector|IModelOptionsChangedEvent|IModelDecorationsChangedEvent|IModelOptionsChangedEvent|IStringBuilder|IReadOnlyModel|ITextModelOptions|IModelContentChange|IMarker|IMarkerData|IMarkerDataData)/, 4],
  [/^editor\.(setTheme|defineTheme|getTheme|onDidChangeTheme|remeasureFonts|setModelLanguage|colorize|colorizeElement|colorizeModelLine|tokenize|IStandaloneThemeData|IStandaloneEditorConstructionOptions|IStandaloneDiffEditorConstructionOptions|ITokenThemeRule|IColors|IStandaloneTheme)/, 5],
  [/^languages\.(register|setLanguageConfiguration|setMonarchTokensProvider|getLanguages|getEncodedLanguageId|onLanguage|ITokenizationSupport|IMonarchLanguage|TokenizationRegistry|EncodedTokenizationSupport|getLanguages|IState|ILanguageExtensionPoint|LanguageConfiguration|CompletionItem|Hover|Location|DocumentSymbol|CodeAction|Diagnostics|Formatting|Signature)/, 7],
  [/^languages\./, 7],
  [/^worker\./, 8],
  [/^editor\./, 6],
  [/^(Uri|Position|Range|Selection|SelectionDirection|Token|Emitter|CancellationTokenSource|MarkerSeverity|MarkerTag|KeyCode|KeyMod)\b/, 1],
  [/^global\./, 9],
];
const ownerOf = (p) => { for (const [re, m] of RULES) if (re.test(p)) return m; return 9; };

const out = [];
function nameOf(n) { return n.name ? n.name.getText(src) : '<anonymous>'; }
function kindOf(n) {
  if (ts.isClassDeclaration(n)) return 'class';
  if (ts.isInterfaceDeclaration(n)) return 'interface';
  if (ts.isEnumDeclaration(n)) return 'enum';
  if (ts.isTypeAliasDeclaration(n)) return 'type';
  if (ts.isFunctionDeclaration(n)) return 'function';
  if (ts.isModuleDeclaration(n)) return 'namespace';
  if (ts.isVariableStatement(n)) return 'const';
  return 'other';
}
function walk(nodes, prefix) {
  for (const n of nodes) {
    if (ts.isModuleDeclaration(n) && n.body && ts.isModuleBlock(n.body)) {
      const isGlobal = (n.flags & ts.NodeFlags.GlobalAugmentation) !== 0 || n.name.getText(src) === 'global';
      const p = isGlobal ? 'global' : (prefix ? prefix + '.' : '') + nameOf(n);
      if (!isGlobal) out.push({ path: p, kind: 'namespace', owner: ownerOf(p) });
      walk(n.body.statements, isGlobal ? 'global' : p);
    } else if (ts.isVariableStatement(n)) {
      for (const d of n.declarationList.declarations) {
        const p = (prefix ? prefix + '.' : '') + d.name.getText(src);
        out.push({ path: p, kind: 'const', owner: ownerOf(p) });
      }
    } else if (ts.isClassDeclaration(n) || ts.isInterfaceDeclaration(n) || ts.isEnumDeclaration(n) ||
               ts.isTypeAliasDeclaration(n) || ts.isFunctionDeclaration(n)) {
      const name = nameOf(n);
      if (!name || name === '<anonymous>') continue;
      const p = (prefix ? prefix + '.' : '') + name;
      out.push({ path: p, kind: kindOf(n), owner: ownerOf(p) });
    }
  }
}
walk(src.statements, '');
const seen = new Set();
const list = out.filter((d) => (seen.has(d.path) ? false : seen.add(d.path)));
const counts = {};
for (const d of list) counts[d.owner] = (counts[d.owner] || 0) + 1;
process.stdout.write(JSON.stringify({ source: 'monaco-editor 0.58.0 vs/editor/editor.api.d.ts', total: list.length, byMilestone: counts, declarations: list.map((d) => ({ ...d, status: 'not ported' })) }, null, 1) + '\n');
