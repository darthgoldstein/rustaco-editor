// Runs action cases against the Rustaco WASM editor (Node build), in the same result shape as action-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const upper = (name) => name[0].toUpperCase() + name.slice(1);
const selectionInput = ([al, ac, pl, pc]) => ({
  selectionStartLineNumber: al, selectionStartColumn: ac, positionLineNumber: pl, positionColumn: pc,
});
const ALL = { startLineNumber: 1, startColumn: 1, endLineNumber: 1e6, endColumn: 1 };

const decorationsOf = (e) => [...e.decorationsInRange(ALL, 0, false, false, false)]
  .map((id) => {
    const r = e.getDecorationRange(id);
    return [e.getDecorationOptions(id).className, r.startLineNumber, r.startColumn, r.endLineNumber, r.endColumn];
  })
  .filter(([name]) => /^(selectionHighlight|selection-anchor)$/.test(name || ''))
  .sort((a, b) => (JSON.stringify(a) < JSON.stringify(b) ? -1 : 1));

function runStep(e, step) {
  if (step.do === 'select') return e.setSelections(step.selections.map(selectionInput));
  if (step.do === 'type') return e.typeKeyboard(step.text);
  if (step.do === 'action') return e.runAction(step.id, { ...step.args, textFocus: true });
  if (step.do === 'paste') {
    // As `#paste` of web/rustaco.js.
    const start = e.getSelections()[0];
    e.paste(step.text, false, null, false);
    const end = e.getSelections()[0];
    return e.indentPasted({
      startLineNumber: start.startLineNumber, startColumn: start.startColumn,
      endLineNumber: end.startLineNumber, endColumn: end.startColumn,
    });
  }
  if (step.do === 'idle') return e.contributionsReady();
  if (step.do === 'language') return e.setLanguage(step.language);
  if (step.do === 'options') {
    // The cases change every option that they name.
    for (const [name, value] of Object.entries(step.options)) e[`set${upper(name)}`]?.(value);
    return e.configurationChanged();
  }
  if (step.do.startsWith('cursor')) return e.runCursorCommand(step.do, false);
  return e[step.do]();
}

function runActionCase(c) {
  const e = new RustacoEditor(c.initial, { detectIndentation: false });
  e.setLayout(600, 19);
  e.setLanguage(c.language);
  e.updateModelOptions(c.modelOptions);
  e.attachModel(c.resource || 'inmemory://action/0');
  for (const [name, value] of Object.entries(c.options)) e[`set${upper(name)}`](value);
  e.setSelections(c.selections.map(selectionInput));
  const version = e.getVersionId();
  const steps = [];
  for (const step of c.steps) {
    let threw = false;
    try {
      runStep(e, step);
    } catch (err) {
      // A trap is a bug of the port, not an error that Monaco has too.
      if (err instanceof WebAssembly.RuntimeError) {
        console.error(`${c.name}: ${JSON.stringify({ ...step, language: c.language })} trapped: ${err.stack.split('\n').slice(0, 6).join('\n')}`);
        steps.push({ trapped: true });
        return steps;
      }
      // An edit in a read-only editor does nothing in Monaco.
      threw = !c.options.readOnly;
    }
    const { tabSize, indentSize, insertSpaces } = e.getModelOptions();
    const result = {
      value: e.getValue(),
      selections: e.getSelections().map((s) => [
        s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
      ]),
      threw, version: e.getVersionId() - version, options: [tabSize, indentSize, insertSpaces],
      history: [e.canUndo(), e.canRedo()],
    };
    if (c.highlights) {
      const now = decorationsOf(e);
      if (e.takeHighlightTimer() !== undefined) e.updateSelectionHighlights();
      result.decorations = [now, decorationsOf(e)];
    }
    steps.push(result);
  }
  e.free();
  return steps;
}

module.exports = { runActionCase };
