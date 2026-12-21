// Runs conformance cases against the Rustaco WASM editor (Node build).
// The probe must stay identical in shape to probe() in monaco.html.
const path = require('node:path');
const { RustacoEditor, RustacoModelRegistry } = require(path.join(__dirname, '../../target/pkg-node/rustaco_wasm.js'));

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
    // Small documents: every column up to the longest line. Large documents: the edges and midpoint of
    // each line, so a single very long line does not multiply the work. Both sides use the same rule.
    const lineMax = l >= 1 && l <= lineCount ? lines[l - 1].maxColumn : maxCol;
    const columns = value.length <= 2000
      ? Array.from({ length: maxCol + 3 }, (_, c) => c)
      : [0, 1, 2, 3, Math.floor(lineMax / 2), lineMax, lineMax + 1, lineMax + 2];
    for (const c of columns) {
      positions.push({ input: [l, c], offset: safe(() => e.getOffsetAt({ lineNumber: l, column: c })) });
    }
  }
  const valid = [];
  for (let l = 1; l <= lineCount; l++) {
    for (let c = 1; c <= lines[l - 1].maxColumn; c++) valid.push([l, c]);
  }
  const ranges = [];
  const pushRange = (a, b) => {
    if (a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1])) {
      ranges.push({ range: [a[0], a[1], b[0], b[1]], text: e.getValueInRange(range([a[0], a[1], b[0], b[1]])) });
    }
  };
  if (value.length <= 2000) {
    for (const a of valid) for (const b of valid) pushRange(a, b);
  } else {
    // Large documents: a fixed sample of pairs, the same on both sides.
    const n = valid.length;
    const step = Math.floor(n / 400) || 1;
    for (let i = 0; i < n; i += step) {
      // Short ranges near each sampled position, plus a few that span the document.
      pushRange(valid[i], valid[Math.min(n - 1, i + ((i * 7 + 13) % 40))]);
      if (i % (step * 20) === 0) pushRange(valid[0], valid[i]);
    }
  }
  return { value, eol: e.getEOL(), lineCount, lines, offsets, positions, ranges };
}

// Absent fields come back as undefined; the Monaco side reports them as null, at every level.
function deepNull(v) {
  if (v === undefined || v === null) return null;
  if (Array.isArray(v)) return v.map(deepNull);
  if (typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, deepNull(x)]));
  return v;
}

// The same normalisation as the Monaco side: missing optional fields become null, and the resource is a string.
function normaliseMarker(m) {
  return {
    owner: m.owner,
    resource: m.resource,
    code: m.code ?? null,
    severity: m.severity,
    message: m.message,
    source: m.source ?? null,
    startLineNumber: m.startLineNumber,
    startColumn: m.startColumn,
    endLineNumber: m.endLineNumber,
    endColumn: m.endColumn,
  };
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
  // Decoration ids are per side; each slot keeps the id of a decoration the case has added, in order.
  const slots = [];
  // The model registry, with the same URI prefix as the Monaco side.
  const regPrefix = c.resource + '/reg/';
  const reg = new RustacoModelRegistry();
  for (const step of c.steps) {
    let result;
    let threw = false;
    let query = null;
    let markerRead = null;
    let optionsRead = null;
    try {
      switch (step.do) {
        case 'delta': {
          const oldIds = step.old.map((i) => slots[i]);
          const added = step.add.map(([sl, sc, el, ec, stickiness, extra = {}]) => ({
            range: range([sl, sc, el, ec]),
            ...(stickiness === undefined ? {} : { stickiness }),
            ...extra,
          }));
          for (const id of e.deltaDecorations(step.owner || 0, oldIds, added)) slots.push(id);
          break;
        }
        case 'changeOptions':
          e.changeDecorationOptions(slots[step.slot], { ...step.options });
          break;
        case 'registryCreate':
          reg.createModel(regPrefix + step.uri, step.text);
          break;
        case 'registryDispose':
          reg.disposeModel(regPrefix + step.uri);
          break;
        case 'updateOptions':
          e.updateModelOptions(step.options);
          break;
        case 'detectIndentation':
          e.detectModelIndentation(step.insertSpaces, step.tabSize);
          break;
        case 'setMarkers':
          e.setModelMarkers(step.owner, c.resource, step.markers);
          break;
        case 'removeAllMarkers':
          e.removeAllMarkers(step.owner);
          break;
        case 'readMarkers':
          markerRead = Array.from(e.getModelMarkers({ resource: c.resource, owner: step.owner, severities: step.severities, take: step.take }), normaliseMarker);
          break;
        case 'options':
          optionsRead = slots.map((id) => {
            const o = e.getDecorationOptions(id);
            // Absent fields come back as undefined; the Monaco side reports them as null.
            return o ? deepNull(o) : null;
          });
          break;
        case 'query':
          query = Array.from(e.decorationsInRange(range(step.range), step.owner || 0, !!step.filterOut, !!step.filterFont, !!step.filterMargin), (id) => slots.indexOf(id));
          break;
        case 'setValue':
          result = e.setValue(step.text);
          break;
        case 'setEOL':
          result = e.setEOL(step.sequence);
          break;
        case 'edits':
          // Joins the open undo element, then closes it, as the Monaco side does.
          result = e.executeEdits(
            step.edits.map(([sl, sc, el, ec, text]) => ({ range: range([sl, sc, el, ec]), text })),
            undefined,
            true,
          );
          e.pushUndoStop();
          break;
        case 'editsNoStop':
          result = e.executeEdits(
            step.edits.map(([sl, sc, el, ec, text]) => ({ range: range([sl, sc, el, ec]), text })),
            undefined,
            true,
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
    // The same shape as the Monaco side: decoration ids mapped to slots, and the events in firing order.
    const raw = e.takeModelEvents();
    const markerChanges = e.takeMarkerChanges();
    const regRaw = reg.takeRegistryEvents();
    const uris = reg.getModels();
    const registry = { models: uris, values: uris.map((u) => reg.modelValue(u)) };
    const events = {
      markerChanges: markerChanges.length ? [markerChanges] : [],
      registry: regRaw.map((ev) => ({ kind: ev.kind, uri: ev.uri })),
      decorations: step.do === 'query' ? [] : raw.filter((ev) => ev.kind === 'decorations').map((ev) => [ev.affectsMinimap, ev.affectsOverviewRuler, ev.affectsGlyphMargin, ev.affectsLineNumber]),
      lineHeight: raw.filter((ev) => ev.kind === 'lineHeight').map((ev) => ev.changes.map((c) => [slots.indexOf(c.decorationId), c.ownerId, c.lineNumber, c.lineHeight ?? null])),
      font: raw.filter((ev) => ev.kind === 'font').map((ev) => ev.changes.map((c) => [c.ownerId, c.lineNumber])),
      options: raw.filter((ev) => ev.kind === 'options').map((ev) => [ev.tabSize, ev.indentSize, ev.insertSpaces, ev.trimAutoWhitespace]),
    };
    const decorations = slots.map((id) => {
      const r = e.getDecorationRange(id);
      return r ? [r.startLineNumber, r.startColumn, r.endLineNumber, r.endColumn] : null;
    });
    steps.push({ step: step.do, threw, changes: normaliseChanges(result), state: { ...probe(e), decorations, query, markers: markerRead, events, options: optionsRead, modelOptions: e.getModelOptions(), registry } });
  }
  return { name: c.name, initial, steps };
}

module.exports = { runCase, probe };
