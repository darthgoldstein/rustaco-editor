// Run after `scripts/build-wasm.sh`: node --test tests/js/
const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const sel = (sl, sc, pl, pc) => ({
  selectionStartLineNumber: sl,
  selectionStartColumn: sc,
  positionLineNumber: pl,
  positionColumn: pc,
});
const rng = (sl, sc, el, ec) => ({ startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec });

test('reads lines and reports Monaco-style columns', () => {
  const e = new RustacoEditor('hello\nworld');
  assert.equal(e.getLineCount(), 2);
  assert.equal(e.getLineMaxColumn(2), 6);
  assert.equal(e.getLineContent(3), undefined);
});

test('typing returns Monaco-shaped content changes', () => {
  const e = new RustacoEditor('abc');
  e.setSelections([sel(1, 2, 1, 2)]);
  const changes = e.typeText('XY');
  assert.equal(e.getValue(), 'aXYbc');
  assert.deepEqual(changes, [
    { range: rng(1, 2, 1, 2), rangeOffset: 1, rangeLength: 0, text: 'XY', forceMoveMarkers: false },
  ]);
  assert.deepEqual(e.getSelections()[0].positionColumn, 4);
});

test('keyboard typing is one edit per character, and a line break is Enter', () => {
  const e = new RustacoEditor('abc');
  e.setSelections([sel(1, 2, 1, 2)]);
  const changes = e.typeKeyboard('XY');
  assert.equal(e.getValue(), 'aXYbc');
  assert.equal(changes.length, 2);
  e.typeKeyboard('\n');
  assert.equal(e.getValue(), 'aXY\nbc');
});

test('executeEdits accepts Monaco edit operations and end cursor state', () => {
  const e = new RustacoEditor('one\ntwo');
  e.executeEdits(
    [{ range: rng(1, 1, 1, 4), text: 'ONE' }, { range: rng(2, 1, 2, 4), text: 'TWO' }],
    [sel(2, 4, 2, 4)],
    false,
  );
  assert.equal(e.getValue(), 'ONE\nTWO');
  assert.deepEqual(e.getSelections()[0].positionLineNumber, 2);
});

test('undo and redo return change lists and return undefined when empty', () => {
  const e = new RustacoEditor('');
  assert.equal(e.undo(), undefined);
  e.typeText('a');
  e.pushUndoStop();
  e.typeText('b');
  e.undo();
  assert.equal(e.getValue(), 'a');
  e.redo();
  assert.equal(e.getValue(), 'ab');
  assert.equal(e.canRedo(), false);
});

test('read-only editors reject edits with an error', () => {
  const e = new RustacoEditor('x');
  e.setReadOnly(true);
  assert.throws(() => e.typeText('y'), /read-only/);
  assert.equal(e.getValue(), 'x');
});

test('offsets and positions convert in UTF-16 units', () => {
  const e = new RustacoEditor('a😀b\nc');
  assert.equal(e.getLineMaxColumn(1), 5);
  assert.equal(e.getOffsetAt({ lineNumber: 1, column: 4 }), 3);
  assert.deepEqual(e.getPositionAt(5), { lineNumber: 2, column: 1 });
});

test('setValue replaces the document and clears undo history', () => {
  const e = new RustacoEditor('a');
  e.typeText('b');
  e.setValue('fresh');
  assert.equal(e.getValue(), 'fresh');
  assert.equal(e.canUndo(), false);
});

test('tab indents a multi-line selection and outdent reverses it', () => {
  const e = new RustacoEditor('one\ntwo');
  e.setSelections([sel(1, 1, 2, 4)]);
  const changes = e.tab();
  assert.equal(e.getValue(), '    one\n    two');
  assert.equal(changes.length, 2);
  e.outdent();
  assert.equal(e.getValue(), 'one\ntwo');
});

test('cursorMove takes Monaco arguments, ignores unknown directions, and refuses viewport moves', () => {
  const e = new RustacoEditor('abcdefghij\nxy\nlast');
  e.setSelections([sel(1, 8, 1, 8)]);
  e.cursorMove({ to: 'right', value: 5 });
  assert.equal(e.getSelections()[0].positionLineNumber, 2);
  assert.equal(e.getSelections()[0].positionColumn, 1);
  // No `to`, or an unknown one, does nothing, as in Monaco.
  e.cursorMove({ value: 2 });
  e.cursorMove({ to: 'sideways' });
  assert.equal(e.getSelections()[0].positionLineNumber, 2);
  // Viewport directions need the scroll position, which is not ported, so they throw.
  assert.throws(() => e.cursorMove({ to: 'viewPortTop' }));
});

test('cursorMove with select keeps the anchor and moves the position', () => {
  const e = new RustacoEditor('abcdef');
  e.setSelections([sel(1, 2, 1, 2)]);
  e.cursorMove({ to: 'right', by: 'character', value: 3, select: true });
  const [s] = e.getSelections();
  assert.equal(s.selectionStartColumn, 2);
  assert.equal(s.positionColumn, 5);
});
