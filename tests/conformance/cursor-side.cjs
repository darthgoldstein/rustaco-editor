// Runs cursor cases against the Rustaco WASM editor (Node build), in the same result shape as cursor-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const selectionsOf = (e) => e.getSelections().map((s) => [
  s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
]);

const moveLabel = (step) => `cursorMove ${step.to}${step.by ? ' by ' + step.by : ''}${step.value !== undefined ? ' value ' + step.value : ''}${step.select ? ' (select)' : ''}`;

function runCursorCase(c) {
  const e = new RustacoEditor(c.initial);
  if (!c.detectOptions) e.updateModelOptions({ tabSize: 4, insertSpaces: true, ...(c.modelOptions || {}) });
  // The layout the Monaco harness page uses: a 600 px high editor with a 19 px line height.
  e.setLayout(600, 19);
  if (c.stickyTabStops) e.setStickyTabStops(true);
  if (c.trimWhitespaceOnDelete) e.setTrimWhitespaceOnDelete(true);
  if (c.wordSeparators !== undefined) e.setWordSeparators(c.wordSeparators);
  const initial = { selections: selectionsOf(e), value: e.getValue() };
  const steps = [];
  for (const step of c.steps) {
    let threw = false;
    try {
      if (step.do === 'select') {
        e.setSelections(step.selections.map(([al, ac, pl, pc]) => ({
          selectionStartLineNumber: al, selectionStartColumn: ac, positionLineNumber: pl, positionColumn: pc,
        })));
      } else if (step.do === 'type') {
        e.typeKeyboard(step.text);
      } else if (step.do === 'mouse') {
        e.columnSelect(step.line, step.mouseColumn, !!step.doColumnSelect);
      } else if (step.do === 'paste') {
        e.paste(step.text, !!step.pasteOnNewLine, step.multicursorText || null, !!step.isBlock);
      } else if (step.do === 'move') {
        e.cursorMove({ to: step.to, by: step.by, value: step.value, select: !!step.select });
      } else if (step.do === 'delete') {
        if (step.dir === 'left') e.deleteLeft();
        else e.deleteRight();
      } else {
        e.runCursorCommand(step.id, !!step.select);
      }
    } catch {
      threw = true;
    }
    const label = step.do === 'cmd' ? step.id + (step.select ? ' (select)' : '')
      : step.do === 'type' ? `type ${JSON.stringify(step.text)}` : step.do === 'paste' ? `paste ${JSON.stringify(step.text)}`
        : step.do === 'delete' ? `delete ${step.dir}` : step.do === 'mouse' ? `mouse column ${step.mouseColumn} line ${step.line}`
        : step.do === 'move' ? moveLabel(step)
        : 'select';
    steps.push({ step: label, threw, selections: selectionsOf(e), value: e.getValue() });
  }
  return { name: c.name, initial, steps };
}

module.exports = { runCursorCase };
