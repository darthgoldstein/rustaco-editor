// Runs conformance cases against the Rustaco WASM editor (Node build).
// The probe must stay identical in shape to probe() in monaco.html.
const path = require('node:path');
const { RustacoEditor } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

const range = ([sl, sc, el, ec]) => ({ startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec });
const safe = (fn) => {
  try {
    return fn();
  } catch {
    return 'threw';
  }
};

// Exhaustive probe: every offset (including past the end), every position (valid and invalid),
// and getValueInRange for every ordered pair of valid positions.
function probe(e) {
  const value = e.getValue();
  const lineCount = e.getLineCount();
  const lines = [];
  for (let l = 1; l <= lineCount; l++) {
    lines.push({ content: e.getLineContent(l), maxColumn: e.getLineMaxColumn(l) });
  }
  const offsets = [];
  for (let o = 0; o <= value.length + 2; o++) {
    const p = e.getPositionAt(o);
    offsets.push([p.lineNumber, p.column]);
  }
  const maxCol = Math.max(...lines.map((l) => l.maxColumn));
  const positions = [];
  for (let l = 0; l <= lineCount + 1; l++) {
    for (let c = 0; c <= maxCol + 2; c++) {
      positions.push({ input: [l, c], offset: safe(() => e.getOffsetAt({ lineNumber: l, column: c })) });
    }
  }
  const valid = [];
  for (let l = 1; l <= lineCount; l++) {
    for (let c = 1; c <= lines[l - 1].maxColumn; c++) valid.push([l, c]);
  }
  const ranges = [];
  for (const a of valid) {
    for (const b of valid) {
      if (a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1])) {
        ranges.push({ range: [a[0], a[1], b[0], b[1]], text: e.getValueInRange(range([a[0], a[1], b[0], b[1]])) });
      }
    }
  }
  return { value, eol: e.getEOL(), lineCount, lines, offsets, positions, ranges };
}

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
  const initial = probe(e);
  const steps = [];
  for (const step of c.steps) {
    let result;
    let threw = false;
    try {
      switch (step.do) {
        case 'setValue':
          result = e.setValue(step.text);
          break;
        case 'edits':
          result = e.executeEdits(
            step.edits.map(([sl, sc, el, ec, text]) => ({ range: range([sl, sc, el, ec]), text })),
            undefined,
            false,
          );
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
    } catch {
      threw = true;
    }
    steps.push({ step: step.do, threw, changes: normaliseChanges(result), state: probe(e) });
  }
  return { name: c.name, initial, steps };
}

module.exports = { runCase, probe };
