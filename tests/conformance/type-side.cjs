// Runs typing cases against the Rustaco WASM editor (Node build), in the same result shape as type-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const upper = (name) => name[0].toUpperCase() + name.slice(1);

function runTypeCase(c) {
  const e = new RustacoEditor(c.initial);
  e.setLayout(600, 19);
  e.setLanguage(c.language);
  e.updateModelOptions(c.modelOptions);
  e.attachModel(c.resource || 'inmemory://type/0');
  for (const [name, value] of Object.entries(c.options)) e[`set${upper(name)}`](value);
  e.setSelections(c.selections.map(([al, ac, pl, pc]) => ({
    selectionStartLineNumber: al, selectionStartColumn: ac, positionLineNumber: pl, positionColumn: pc,
  })));
  const steps = [];
  for (const step of c.steps) {
    let threw = false;
    try {
      if (step.do === 'type') e.typeKeyboard(step.text);
      else if (step.do === 'compositionType') {
        e.compositionType(step.text, step.replacePrevCharCnt, step.replaceNextCharCnt, step.positionDelta);
      } else if (step.do === 'replacePreviousChar') e.compositionType(step.text, step.replaceCharCnt, 0, 0);
      else if (step.do === 'compositionEnd') e.compositionEnd(!step.source);
      else if (step.do.startsWith('cursor')) e.runCursorCommand(step.do, false);
      else e[step.do]();
    } catch (err) {
      threw = String(err && (err.message || err));
    }
    steps.push({
      value: e.getValue(),
      selections: e.getSelections().map((s) => [
        s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
      ]),
      threw,
    });
    if (threw) break;
  }
  e.free();
  return steps;
}

module.exports = { runTypeCase };
