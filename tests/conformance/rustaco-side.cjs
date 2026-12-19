// Runs conformance cases against the Rustaco WASM editor (Node build).
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const range = ([sl, sc, el, ec]) => ({ startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec });

function probe(e) {
  const value = e.getValue();
  const lineCount = e.getLineCount();
  const lines = [];
  for (let l = 1; l <= lineCount; l++) {
    lines.push({ content: e.getLineContent(l), maxColumn: e.getLineMaxColumn(l) });
  }
  const offsets = [];
  for (let o = 0; o <= value.length; o++) {
    offsets.push(normalisePos(e.getPositionAt(o)));
  }
  // Valid positions: every line and every column from 1 to max column.
  const positions = [];
  for (let l = 1; l <= lineCount; l++) {
    for (let c = 1; c <= e.getLineMaxColumn(l); c++) {
      positions.push({ input: [l, c], offset: safe(() => e.getOffsetAt({ lineNumber: l, column: c })) });
    }
  }
  // Invalid positions: line 0, past the last line, column 0, past the line end. Monaco clamps these.
  const invalidPositions = [];
  for (const l of [0, lineCount + 1]) {
    for (const c of [0, 1, 3]) {
      invalidPositions.push({ input: [l, c], offset: safe(() => e.getOffsetAt({ lineNumber: l, column: c })) });
    }
  }
  for (let l = 1; l <= lineCount; l++) {
    for (const c of [0, e.getLineMaxColumn(l) + 2]) {
      invalidPositions.push({ input: [l, c], offset: safe(() => e.getOffsetAt({ lineNumber: l, column: c })) });
    }
  }
  return { value, eol: e.getEOL(), lineCount, lines, offsets, positions, invalidPositions };
}

const safe = (fn) => {
  try {
    return fn();
  } catch {
    return 'threw';
  }
};

const normalisePos = (p) => [p.lineNumber, p.column];

function normaliseChanges(changes) {
  if (!changes) return [];
  return changes.map((c) => ({
    range: [c.range.startLineNumber, c.range.startColumn, c.range.endLineNumber, c.range.endColumn],
    rangeOffset: c.rangeOffset,
    rangeLength: c.rangeLength,
    text: c.text,
  }));
}

function runCase(c) {
  const e = new RustacoEditor(c.initial);
  const steps = [];
  for (const step of c.steps) {
    let result;
    try {
      switch (step.do) {
        case 'setValue':
          result = e.setValue(step.text);
          break;
        case 'edits':
          result = e.executeEdits(step.edits.map(([sl, sc, el, ec, text]) => ({ range: range([sl, sc, el, ec]), text })), undefined, false);
          break;
        case 'undo':
          result = e.undo();
          break;
        case 'redo':
          result = e.redo();
          break;
        default:
          throw new Error(`unknown step ${step.do}`);
      }
      steps.push({ step: step.do, threw: false, changes: normaliseChanges(result), state: probe(e) });
    } catch (err) {
      steps.push({ step: step.do, threw: true, changes: [], state: probe(e) });
    }
  }
  return { name: c.name, initial: probe(new RustacoEditor(c.initial)), steps };
}

module.exports = { runCase, probe };
