// Runs cursor cases against the Rustaco WASM editor (Node build), in the same result shape as cursor-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const selectionsOf = (e) => e.getSelections().map((s) => [
  s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
]);

function runCursorCase(c) {
  const e = new RustacoEditor(c.initial);
  const initial = selectionsOf(e);
  const steps = [];
  for (const step of c.steps) {
    let threw = false;
    try {
      if (step.do === 'select') {
        e.setSelections(step.selections.map(([al, ac, pl, pc]) => ({
          selectionStartLineNumber: al, selectionStartColumn: ac, positionLineNumber: pl, positionColumn: pc,
        })));
      } else {
        e.runCursorCommand(step.id, !!step.select);
      }
    } catch {
      threw = true;
    }
    steps.push({ step: step.do === 'cmd' ? step.id + (step.select ? ' (select)' : '') : 'select', threw, selections: selectionsOf(e) });
  }
  return { name: c.name, initial, steps };
}

module.exports = { runCursorCase };
