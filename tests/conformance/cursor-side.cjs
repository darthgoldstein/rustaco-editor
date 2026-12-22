// Runs cursor cases against the Rustaco WASM editor (Node build), in the same result shape as cursor-page.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const selectionsOf = (e) => (e.isAttachedToEditor() ? e.getSelections().map((s) => [
  s.selectionStartLineNumber, s.selectionStartColumn, s.positionLineNumber, s.positionColumn,
]) : null);

const moveLabel = (step) => `cursorMove ${step.to}${step.by ? ' by ' + step.by : ''}${step.value !== undefined ? ' value ' + step.value : ''}${step.select ? ' (select)' : ''}`;

/** What a copy would put on the clipboard, for either kind of line break. */
const copyOf = (e) => (e.isAttachedToEditor() ? [false, true].map((crlf) => {
  const { text, multicursorText, isFromEmptySelection, isBlock } = e.getCopyData(crlf);
  return { text, multicursorText, isFromEmptySelection, isBlock };
}) : null);

function runCursorCase(c) {
  const e = new RustacoEditor(c.initial);
  if (!c.detectOptions) e.updateModelOptions({ tabSize: 4, insertSpaces: true, ...(c.modelOptions || {}) });
  // The layout the Monaco harness page uses: a 600 px high editor with a 19 px line height.
  e.setLayout(600, 19);
  // The Monaco page switches the typing interceptors off (cursor-page.html), so the Rust side does too.
  e.setAutoIndent('none');
  e.setAutoClosingBrackets('never');
  e.setAutoClosingQuotes('never');
  e.setAutoClosingOvertype('never');
  e.setAutoSurround('never');
  if (c.stickyTabStops) e.setStickyTabStops(true);
  if (c.trimWhitespaceOnDelete) e.setTrimWhitespaceOnDelete(true);
  if (c.wordSeparators !== undefined) e.setWordSeparators(c.wordSeparators);
  if (c.wordSegmenterLocales !== undefined) e.setWordSegmenterLocales(c.wordSegmenterLocales);
  if (c.multiCursorPaste !== undefined) e.setMultiCursorPaste(c.multiCursorPaste);
  if (c.emptySelectionClipboard !== undefined) e.setEmptySelectionClipboard(c.emptySelectionClipboard);
  // The editor shows the model from the start, as the Monaco page's setModel does.
  e.attachModel(c.resource);
  const modelChanges = () => e.takeModelChanges().map((ch) => [ch.oldModelUrl ?? null, ch.newModelUrl ?? null]);
  const attachedEvents = () => {
    const raw = e.takeModelEvents();
    return raw.filter((ev) => ev.kind === 'attached').map((ev) => ev.attached);
  };
  const initial = { selections: selectionsOf(e), value: e.isAttachedToEditor() ? e.getValue() : null, attachEvents: attachedEvents(), attached: e.isAttachedToEditor(), modelChanges: modelChanges() };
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
      } else if (step.do === 'action') {
        e.runAction(step.id, { textFocus: false });
      } else if (step.do === 'cut') {
        e.cut();
      } else if (step.do === 'move') {
        e.cursorMove({ to: step.to, by: step.by, value: step.value, select: !!step.select });
      } else if (step.do === 'attach') {
        e.attachModel(c.resource);
      } else if (step.do === 'detach') {
        e.detachModel();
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
      : step.do === 'action' ? step.id : step.do === 'type' ? `type ${JSON.stringify(step.text)}` : step.do === 'paste' ? `paste ${JSON.stringify(step.text)}`
        : step.do === 'delete' ? `delete ${step.dir}` : step.do === 'mouse' ? `mouse column ${step.mouseColumn} line ${step.line}`
        : step.do === 'move' ? moveLabel(step)
        : step.do === 'attach' || step.do === 'detach' || step.do === 'cut' ? step.do
        : 'select';
    steps.push({ step: label, threw, copy: copyOf(e), selections: selectionsOf(e), value: e.isAttachedToEditor() ? e.getValue() : null, attachEvents: attachedEvents(), attached: e.isAttachedToEditor(), modelChanges: modelChanges() });
  }
  // The page disposes the editor (which detaches) and then the model, which fires one WillDispose.
  e.detachModel();
  e.takeModelEvents();
  e.disposeModel();
  const willDispose = e.takeModelEvents().filter((ev) => ev.kind === 'willDispose').length;
  return { name: c.name, initial, steps, willDispose };
}

module.exports = { runCursorCase };
