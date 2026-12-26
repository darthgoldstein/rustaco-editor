// Extracts Monaco 0.58.0 editor CSS verbatim into crates/rustaco-wasm/css/.
// Owner ruling (2026-12-24): copy Monaco's editor CSS verbatim as pinned
// assets (MIT). Each file keeps its Microsoft copyright header; the
// concatenation order follows editor.main.js import order for the files
// the view uses. GPU CSS is excluded (dropped in M6); diff editor CSS joined in M8.
const fs = require('node:fs');
const path = require('node:path');
const ROOT = path.resolve(__dirname, '..');
const SRC = path.join(ROOT, 'node_modules/monaco-editor/esm/vs');
const OUT = path.join(ROOT, 'crates/rustaco-wasm/css');
const FILES = [
  'base/browser/ui/aria/aria.css',
  'base/browser/ui/scrollbar/media/scrollbars.css',
  'base/browser/ui/contextview/contextview.css',
  'base/browser/ui/dnd/dnd.css',
  'editor/browser/widget/codeEditor/editor.css',
  'editor/browser/controller/editContext/textArea/textAreaEditContext.css',
  'editor/browser/controller/editContext/native/nativeEditContext.css',
  'editor/browser/viewParts/viewLines/viewLines.css',
  'editor/browser/viewParts/viewCursors/viewCursors.css',
  'editor/browser/viewParts/selections/selections.css',
  'editor/browser/viewParts/currentLineHighlight/currentLineHighlight.css',
  'editor/browser/viewParts/lineNumbers/lineNumbers.css',
  'editor/browser/viewParts/margin/margin.css',
  'editor/browser/viewParts/glyphMargin/glyphMargin.css',
  'editor/browser/viewParts/linesDecorations/linesDecorations.css',
  'editor/browser/viewParts/marginDecorations/marginDecorations.css',
  'editor/browser/viewParts/decorations/decorations.css',
  'editor/browser/viewParts/blockDecorations/blockDecorations.css',
  'editor/browser/viewParts/indentGuides/indentGuides.css',
  'editor/browser/viewParts/whitespace/whitespace.css',
  'editor/browser/viewParts/rulers/rulers.css',
  'editor/browser/viewParts/scrollDecoration/scrollDecoration.css',
  'editor/browser/viewParts/overlayWidgets/overlayWidgets.css',
  'editor/browser/viewParts/wordWrapIndicator/wordWrapIndicator.css',
  'editor/browser/viewParts/minimap/minimap.css',
  'editor/contrib/dnd/browser/dnd.css',
  'editor/contrib/stickyScroll/browser/stickyScroll.css',
  'base/browser/ui/inputbox/inputBox.css',
  'base/browser/ui/toggle/toggle.css',
  'base/browser/ui/findinput/findInput.css',
  'base/browser/ui/sash/sash.css',
  'editor/contrib/find/browser/findWidget.css',
  'editor/contrib/find/browser/findOptionsWidget.css',
  'editor/contrib/folding/browser/folding.css',
  'base/browser/ui/list/list.css',
  'base/browser/ui/iconLabel/iconlabel.css',
  'base/browser/ui/actionbar/actionbar.css',
  'editor/contrib/symbolIcons/browser/symbolIcons.css',
  'editor/contrib/suggest/browser/media/suggest.css',
  'editor/contrib/snippet/browser/snippetSession.css',
  'base/browser/ui/hover/hoverWidget.css',
  'editor/contrib/hover/browser/hover.css',
  'editor/browser/widget/markdownRenderer/browser/renderedMarkdown.css',
  'base/browser/ui/severityIcon/media/severityIcon.css',
  'editor/contrib/codeAction/browser/lightBulbWidget.css',
  'platform/actionWidget/browser/actionWidget.css',
  'editor/contrib/message/browser/messageController.css',
  'editor/contrib/rename/browser/renameWidget.css',
  'editor/contrib/linkedEditing/browser/linkedEditing.css',
  'editor/contrib/wordHighlighter/browser/highlightDecorations.css',
  'base/browser/ui/tree/media/tree.css',
  'base/browser/ui/splitview/splitview.css',
  'platform/quickinput/browser/media/quickInput.css',
  'editor/standalone/browser/quickInput/standaloneQuickInput.css',
  'editor/contrib/zoneWidget/browser/zoneWidget.css',
  'editor/contrib/peekView/browser/media/peekViewWidget.css',
  'editor/contrib/gotoSymbol/browser/peek/referencesWidget.css',
  'editor/contrib/gotoSymbol/browser/link/goToDefinitionAtPosition.css',
  'editor/contrib/parameterHints/browser/parameterHints.css',
  'editor/contrib/codelens/browser/codelensWidget.css',
  'editor/contrib/links/browser/links.css',
  'editor/contrib/colorPicker/browser/colorPicker.css',
  'editor/contrib/inlineCompletions/browser/view/ghostText/ghostTextView.css',
  'editor/contrib/inlineCompletions/browser/hintsWidget/inlineCompletionsHintsWidget.css',
  'editor/contrib/inlineCompletions/browser/view/inlineEdits/view.css',
  'editor/contrib/bracketMatching/browser/bracketMatching.css',
  'editor/contrib/inPlaceReplace/browser/inPlaceReplace.css',
  'editor/contrib/message/browser/messageController.css',
  'editor/contrib/placeholderText/browser/placeholderText.css',
  'editor/contrib/unicodeHighlighter/browser/unicodeHighlighter.css',
  'editor/contrib/unicodeHighlighter/browser/bannerController.css',
  'editor/contrib/gotoError/browser/media/gotoErrorWidget.css',
  'editor/contrib/floatingMenu/browser/floatingMenu.css',
  'editor/contrib/middleScroll/browser/middleScroll.css',
  'editor/contrib/inlineProgress/browser/inlineProgressWidget.css',
  'base/browser/ui/button/button.css',
  'editor/contrib/dropOrPasteInto/browser/postEditWidget.css',
  'editor/browser/widget/diffEditor/style.css',
  'editor/browser/widget/diffEditor/components/accessibleDiffViewer.css',
  'editor/browser/widget/multiDiffEditor/style.css',
  'editor/standalone/browser/standalone-tokens.css',
];
fs.mkdirSync(OUT, { recursive: true });
let bundle = '/* Monaco 0.58.0 editor CSS, copied verbatim (MIT, Microsoft). ' +
  'Generated by scripts/gen-monaco-css.cjs; do not edit. */\n';
const manifest = [];
for (const rel of FILES) {
  const src = path.join(SRC, rel);
  if (!fs.existsSync(src)) { console.error('missing', rel); process.exit(1); }
  const text = fs.readFileSync(src, 'utf8');
  bundle += `\n/* ---- vs/${rel} ---- */\n` + text;
  manifest.push(rel);
}
fs.writeFileSync(path.join(OUT, 'monaco-editor.css'), bundle);
fs.writeFileSync(path.join(OUT, 'MANIFEST.json'), JSON.stringify({ version: '0.58.0', files: manifest }, null, 2) + '\n');
const license = fs.readFileSync(path.join(ROOT, 'node_modules/monaco-editor/LICENSE'), 'utf8');
fs.writeFileSync(path.join(OUT, 'LICENSE.monaco'), license);
console.log(`wrote ${manifest.length} files, ${bundle.length} bytes`);
