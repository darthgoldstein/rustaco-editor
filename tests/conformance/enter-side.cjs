// Runs Enter cases against the Rustaco WASM editor (Node build), in the same result shape as enter-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

function runEnterCase(c) {
  const e = new RustacoEditor(c.initial);
  e.setLayout(600, 19);
  e.setLanguage(c.language);
  e.updateModelOptions({ tabSize: 4, indentSize: 4, insertSpaces: true });
  e.setAutoIndent(c.autoIndent);
  e.setAutoClosingBrackets('never');
  e.setAutoClosingQuotes('never');
  e.setAutoClosingOvertype('never');
  e.setAutoSurround('never');
  e.setSelections(c.selections.map(([al, ac, pl, pc]) => ({
    selectionStartLineNumber: al, selectionStartColumn: ac, positionLineNumber: pl, positionColumn: pc,
  })));
  let threw = false;
  try {
    e.typeKeyboard(c.text);
  } catch (err) {
    threw = String(err && (err.message || err));
  }
  const selections = e.getSelections().map((s) => [
    s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
  ]);
  return { value: e.getValue(), selections, threw: !!threw, error: threw || null };
}

module.exports = { runEnterCase };
