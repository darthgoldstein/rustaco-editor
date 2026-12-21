// Operation scripts shared by the Monaco and Rustaco sides of the conformance harness.
//
// A case is { name, initial, steps }. Each step is one of:
//   { do: 'setValue', text }
//   { do: 'edits', edits: [[startLine, startCol, endLine, endCol, text], ...] }
//   { do: 'undo' } | { do: 'redo' }
//
// After every step both sides record: the returned/emitted content changes, the
// document value, EOL, line count, every line's content and max column, and a
// sample of offset<->position conversions (including out-of-range inputs).
// Positions are 1-based lines and UTF-16 columns, as in Monaco.

const cases = [
  // ---- Basic text model -------------------------------------------------
  { name: 'empty document', initial: '', steps: [{ do: 'setValue', text: 'x' }, { do: 'setValue', text: '' }] },
  { name: 'single line set and read', initial: 'hello', steps: [{ do: 'setValue', text: 'hello world' }] },
  { name: 'multi-line LF initial', initial: 'a\nbb\nccc', steps: [] },
  {
    name: 'CRLF detected from first break',
    initial: 'a\r\nb\r\nc',
    steps: [{ do: 'edits', edits: [[2, 1, 2, 1, 'X']] }],
  },
  { name: 'trailing newline counts an empty last line', initial: 'a\n', steps: [] },

  // ---- Single edits ----------------------------------------------------
  { name: 'insert at start', initial: 'abc', steps: [{ do: 'edits', edits: [[1, 1, 1, 1, 'X']] }] },
  { name: 'insert at end', initial: 'abc', steps: [{ do: 'edits', edits: [[1, 4, 1, 4, 'X']] }] },
  { name: 'replace middle', initial: 'abcdef', steps: [{ do: 'edits', edits: [[1, 2, 1, 4, 'ZZZ']] }] },
  { name: 'delete whole line content', initial: 'abc\ndef', steps: [{ do: 'edits', edits: [[1, 1, 1, 4, '']] }] },
  { name: 'delete across a line break', initial: 'abc\ndef\nghi', steps: [{ do: 'edits', edits: [[1, 2, 3, 2, '']] }] },
  { name: 'insert newline splits a line', initial: 'abcdef', steps: [{ do: 'edits', edits: [[1, 4, 1, 4, '\n']] }] },
  {
    name: 'insert text with LF into CRLF document',
    initial: 'a\r\nb',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 2, '\nX']] }],
  },

  // ---- Unicode: UTF-16 columns and surrogate pairs ---------------------
  { name: 'astral character occupies two columns', initial: 'a😀b', steps: [{ do: 'edits', edits: [[1, 4, 1, 4, 'X']] }] },
  { name: 'replace across astral character', initial: 'a😀b', steps: [{ do: 'edits', edits: [[1, 2, 1, 4, '']] }] },
  { name: 'combining marks are separate code units', initial: 'e\u0301x', steps: [{ do: 'edits', edits: [[1, 3, 1, 3, 'Y']] }] },
  { name: 'accented text on several lines', initial: 'héllo\nwörld', steps: [{ do: 'edits', edits: [[2, 2, 2, 3, 'O']] }] },

  // ---- Multiple edits in one call --------------------------------------
  {
    name: 'several non-overlapping edits in one call',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'edits', edits: [[1, 1, 1, 1, '>'], [2, 2, 2, 3, 'WO'], [3, 6, 3, 6, '!']] }],
  },
  {
    name: 'adjacent edits touching at one position',
    initial: 'abcd',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 3, 'X'], [1, 3, 1, 4, 'Y']] }],
  },
  {
    name: 'edits given in ascending order',
    initial: 'a\nb\nc',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 2, '1'], [3, 2, 3, 2, '3']] }],
  },

  // ---- Out-of-range input is clamped or rejected identically -----------
  { name: 'edit with column past line end', initial: 'ab\ncd', steps: [{ do: 'edits', edits: [[1, 99, 1, 99, 'Z']] }] },
  { name: 'edit with line past document end', initial: 'ab', steps: [{ do: 'edits', edits: [[5, 1, 5, 1, 'Z']] }] },
  { name: 'reversed range is normalised', initial: 'abcdef', steps: [{ do: 'edits', edits: [[1, 5, 1, 2, '-']] }] },

  // ---- Lone surrogates: JavaScript strings may hold them; a Rust String cannot. Open item. -----
  { name: 'lone high surrogate is kept as a code unit', initial: 'a\uD83Db', steps: [{ do: 'edits', edits: [[1, 3, 1, 3, 'X']] }] },

  // ---- Errors -----------------------------------------------------------
  {
    name: 'overlapping edits are rejected',
    initial: 'abcdef',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 4, 'x'], [1, 3, 1, 5, 'y']] }, { do: 'setValue', text: 'after' }],
  },

  // ---- Undo and redo ----------------------------------------------------
  {
    name: 'undo and redo a single edit',
    initial: 'abc',
    steps: [{ do: 'edits', edits: [[1, 4, 1, 4, 'd']] }, { do: 'undo' }, { do: 'redo' }],
  },
  {
    name: 'undo with nothing to undo',
    initial: 'abc',
    steps: [{ do: 'undo' }, { do: 'redo' }],
  },
  {
    name: 'undo two edits in order',
    initial: 'a',
    steps: [
      { do: 'edits', edits: [[1, 2, 1, 2, 'b']] },
      { do: 'edits', edits: [[1, 3, 1, 3, 'c']] },
      { do: 'undo' },
      { do: 'undo' },
    ],
  },
  {
    name: 'new edit after undo drops the redo branch',
    initial: 'a',
    steps: [
      { do: 'edits', edits: [[1, 2, 1, 2, 'b']] },
      { do: 'undo' },
      { do: 'edits', edits: [[1, 2, 1, 2, 'c']] },
      { do: 'redo' },
    ],
  },
  {
    name: 'undo restores multi-line delete',
    initial: 'abc\ndef\nghi',
    steps: [{ do: 'edits', edits: [[1, 2, 3, 2, '']] }, { do: 'undo' }],
  },
  {
    name: 'undo of setValue restores the previous document',
    initial: 'old',
    steps: [{ do: 'setValue', text: 'new text' }, { do: 'undo' }],
  },
  {
    name: 'undo after setValue (Monaco is the reference)',
    initial: 'a',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 2, 'b']] }, { do: 'setValue', text: 'x' }, { do: 'undo' }],
  },

  // ---- Batches of 1,000 or more operations (Monaco's _reduceOperations) -------
  {
    name: 'batch of 1100 insertions at line starts',
    initial: Array.from({ length: 1200 }, () => 'x').join('\n'),
    steps: [
      { do: 'edits', edits: Array.from({ length: 1100 }, (_, i) => [i + 1, 1, i + 1, 1, 'y']) },
      { do: 'undo' },
      { do: 'redo' },
    ],
  },
  {
    name: 'batch of 1100 touching replacements',
    initial: Array.from({ length: 600 }, () => 'xyz').join('\n'),
    steps: [
      {
        do: 'edits',
        edits: [
          ...Array.from({ length: 550 }, (_, i) => [i + 1, 1, i + 1, 2, 'A']),
          ...Array.from({ length: 550 }, (_, i) => [i + 1, 2, i + 1, 3, 'B']),
        ],
      },
      { do: 'undo' },
    ],
  },

  // ---- Documents beyond one piece tree chunk (65,535 units) -------------------
  {
    name: 'document beyond one chunk, with a large insert that crosses the chunk size',
    initial: Array.from({ length: 700 }, () => 'abcdefghij'.repeat(10)).join('\n'),
    steps: [
      { do: 'edits', edits: [[350, 5, 350, 5, 'Q'.repeat(20000) + '\n' + 'R'.repeat(50000)]] },
      { do: 'edits', edits: [[10, 1, 10, 3, '']] },
      { do: 'undo' },
      { do: 'undo' },
      { do: 'redo' },
    ],
  },

  // ---- Lone surrogates at every kind of position ------------------------------
  { name: 'lone low surrogate inserted in the middle', initial: 'ab', steps: [{ do: 'edits', edits: [[1, 2, 1, 2, '\uDC00']] }, { do: 'undo' }, { do: 'redo' }] },
  { name: 'lone high surrogate at a line end', initial: 'ab\ncd', steps: [{ do: 'edits', edits: [[1, 3, 1, 3, '\uD83D']] }, { do: 'edits', edits: [[2, 1, 2, 3, '\uDE00x']] }] },
  { name: 'range ends between a lone high surrogate and its neighbour', initial: 'a\uD83Db\nc', steps: [{ do: 'edits', edits: [[1, 2, 1, 3, 'Z']] }, { do: 'undo' }] },
  { name: 'lone surrogates from setValue read back', initial: '', steps: [{ do: 'setValue', text: '\uD800\uDC00\uDC00\uD800\n\uDBFF' }] },
  { name: 'edit deletes a lone surrogate', initial: 'x\uDBFFy\uDC00z', steps: [{ do: 'edits', edits: [[1, 2, 1, 3, '']] }, { do: 'undo' }] },

  // ---- Model options (milestone 4: TextModelResolvedOptions) -------------
  { name: 'model options default to detected indentation (spaces, width 2)', initial: 'if x:\n  a\n  b\n    c\n', steps: [] },
  { name: 'model options default to tabs when the text is tab-indented', initial: 'a\n\tb\n\tc\n\t\td\n', steps: [] },
  { name: 'model options with no indentation keep the defaults', initial: 'plain\ntext\n', steps: [] },
  { name: 'model options report 4 spaces for a 4-space document', initial: 'x\n    y\n    z\n        w\n', steps: [] },
  { name: 'model options prefer 2 over 4 at two thirds of the occurrences', initial: 'a\n  b\n    c\n  d\n  e\n    f\n  g\n', steps: [] },
  { name: 'model options ignore empty and blank lines when guessing', initial: 'a\n\n   \n  b\n\n  c\n', steps: [] },
  { name: 'model options: alignment continuation lines are not hints', initial: 'call(a,\n     b)\nx\n  y\n', steps: [] },
  {
    name: 'updateOptions changes tab size and fires an event',
    initial: 'a\nb',
    steps: [{ do: 'updateOptions', options: { tabSize: 2 } }, { do: 'options' }],
  },
  {
    name: 'updateOptions with no real change fires nothing',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { tabSize: 4, insertSpaces: true } }],
  },
  {
    name: 'updateOptions: indentSize follows tabSize when given the string',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { indentSize: 3 } }, { do: 'updateOptions', options: { tabSize: 6, indentSize: 'tabSize' } }],
  },
  {
    name: 'updateOptions: indentSize string keeps following tabSize on later updates',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { indentSize: 'tabSize' } }, { do: 'updateOptions', options: { tabSize: 8 } }],
  },
  {
    name: 'updateOptions: trimAutoWhitespace and insertSpaces change independently',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { trimAutoWhitespace: false } }, { do: 'updateOptions', options: { insertSpaces: false } }],
  },
  {
    name: 'updateOptions: bracket colorization options are replaced',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { bracketColorizationOptions: { enabled: false, independentColorPoolPerBracketType: true } } }],
  },
  {
    name: 'updateOptions: an edit after an options change keeps the options',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { tabSize: 3 } }, { do: 'edits', edits: [[1, 2, 1, 2, '\tx']] }],
  },
  {
    name: 'detectIndentation applies the guess as an update',
    initial: 'a\n\tb\n\tc\n',
    steps: [{ do: 'detectIndentation', insertSpaces: true, tabSize: 4 }],
  },
  {
    name: 'detectIndentation on a flat document uses the defaults',
    initial: 'a\nb\n',
    steps: [{ do: 'detectIndentation', insertSpaces: false, tabSize: 6 }],
  },
  {
    name: 'updateOptions with a non-positive tab size clamps to 1',
    initial: 'a',
    steps: [{ do: 'updateOptions', options: { tabSize: 0 } }],
  },


  // ---- Marker change events (onDidChangeMarkers) ------------------------
  {
    name: 'marker change event fires when markers are set and when they are cleared',
    initial: 'abc',
    steps: [
      { do: 'setMarkers', owner: 'ev', markers: [({ owner: 'ev', message: 'a', severity: 8, ...{ startLineNumber: 1, startColumn: 1 } })] },
      { do: 'setMarkers', owner: 'ev', markers: [] },
      { do: 'setMarkers', owner: 'ev', markers: [] },
    ],
  },
  {
    name: 'removeAllMarkers reports the resource only when the owner had markers',
    initial: 'abc',
    steps: [
      { do: 'removeAllMarkers', owner: 'none' },
      { do: 'setMarkers', owner: 'own', markers: [({ owner: 'own', message: 'a', severity: 8, ...{ startLineNumber: 1, startColumn: 1 } })] },
      { do: 'removeAllMarkers', owner: 'own' },
    ],
  },
  {
    name: 'marker change events for another owner do not hide this one',
    initial: 'abc',
    steps: [
      { do: 'setMarkers', owner: 'p', markers: [({ owner: 'p', message: 'x', severity: 4, ...{ startLineNumber: 1, startColumn: 1 } })] },
      { do: 'setMarkers', owner: 'q', markers: [({ owner: 'q', message: 'y', severity: 4, ...{ startLineNumber: 1, startColumn: 2 } })] },
      { do: 'readMarkers' },
    ],
  },


  // ---- Model registry (createModel, getModels, dispose events) ----------
  {
    name: 'registry: create two models, values and creation order are reported',
    initial: 'x',
    steps: [
      { do: 'registryCreate', uri: 'a', text: 'alpha' },
      { do: 'registryCreate', uri: 'b', text: 'beta\ngamma' },
    ],
  },
  {
    name: 'registry: a duplicate URI throws and changes nothing',
    initial: 'x',
    steps: [
      { do: 'registryCreate', uri: 'a', text: 'one' },
      { do: 'registryCreate', uri: 'a', text: 'two' },
    ],
  },
  {
    name: 'registry: dispose fires willDispose and removes the model in order',
    initial: 'x',
    steps: [
      { do: 'registryCreate', uri: 'a', text: '1' },
      { do: 'registryCreate', uri: 'b', text: '2' },
      { do: 'registryCreate', uri: 'c', text: '3' },
      { do: 'registryDispose', uri: 'b' },
      { do: 'registryDispose', uri: 'missing' },
      { do: 'registryCreate', uri: 'b', text: 'again' },
    ],
  },

];

// Seeded random cases, so coverage is not limited to hand-written scripts.
// Positions are drawn from a range that includes invalid lines and columns.
const ALPHABET = ['a', 'b', ' ', '\n', '\r\n', '\r', 'é', '😀', '\u0301'];

function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function randomCases(seed, count) {
  const rnd = mulberry32(seed);
  const int = (lo, hi) => lo + Math.floor(rnd() * (hi - lo + 1));
  const pick = (xs) => xs[int(0, xs.length - 1)];
  const text = (maxParts) => Array.from({ length: int(0, maxParts) }, () => pick(ALPHABET)).join('');
  const out = [];
  for (let i = 0; i < count; i++) {
    const steps = [];
    const n = int(1, 4);
    for (let s = 0; s < n; s++) {
      const kind = rnd();
      if (kind < 0.1) {
        steps.push({ do: 'setValue', text: text(8) });
      } else if (kind < 0.2) {
        steps.push({ do: pick(['undo', 'redo']) });
      } else {
        const edits = Array.from({ length: int(1, 3) }, () => {
          const a = [int(0, 3), int(0, 6)];
          const b = [int(0, 3), int(0, 6)];
          return [a[0], a[1], b[0], b[1], text(2)];
        });
        steps.push({ do: 'edits', edits });
      }
    }
    out.push({ name: `random ${seed}/${i}`, initial: text(8), steps });
  }
  return out;
}

// Edits pushed without a stop after them: consecutive pushes share one undo element, and undo reverts them together.
cases.push(
  { name: 'pushed edits with no stop between them undo together', initial: 'abc\ndef',
    steps: [{ do: 'editsNoStop', edits: [[1, 1, 1, 1, 'X']] }, { do: 'editsNoStop', edits: [[2, 2, 2, 2, 'Y']] }, { do: 'undo' }] },
  { name: 'pushed edits with no stop, then a stop, then more edits', initial: 'abc',
    steps: [{ do: 'editsNoStop', edits: [[1, 1, 1, 1, 'X']] }, { do: 'edits', edits: [[1, 4, 1, 4, 'Z']] },
      { do: 'editsNoStop', edits: [[1, 1, 1, 1, 'Q']] }, { do: 'undo' }, { do: 'undo' }] },
  { name: 'a run of no-stop pushes, redone after undo', initial: 'one',
    steps: [{ do: 'editsNoStop', edits: [[1, 4, 1, 4, ' two']] }, { do: 'editsNoStop', edits: [[1, 1, 1, 1, '>']] },
      { do: 'undo' }, { do: 'redo' }] },
);

cases.push(
  {
    name: 'setEOL to CRLF rewrites every break and keeps the undo stack',
    initial: 'a\nb\rc\r\nd',
    steps: [{ do: 'edits', edits: [[1, 2, 1, 2, 'X']] }, { do: 'setEOL', sequence: 1 }, { do: 'undo' }, { do: 'redo' }],
  },
  {
    name: 'setEOL to LF from CRLF, then an edit uses the new break',
    initial: 'a\r\nb\r\nc',
    steps: [{ do: 'setEOL', sequence: 0 }, { do: 'edits', edits: [[2, 1, 2, 1, 'Q\nR']] }, { do: 'undo' }],
  },
  {
    name: 'setEOL to the current EOL changes nothing',
    initial: 'a\nb',
    steps: [{ do: 'setEOL', sequence: 0 }, { do: 'setEOL', sequence: 1 }, { do: 'setEOL', sequence: 1 }],
  },
  {
    name: 'setEOL on a single line document with no breaks',
    initial: 'abc',
    steps: [{ do: 'setEOL', sequence: 1 }, { do: 'edits', edits: [[1, 4, 1, 4, '\n']] }],
  },
);

// Decorations. Stickiness: 0 always grows, 1 never grows, 2 grows only before, 3 grows only after.
cases.push(
  {
    name: 'decoration moves with an insert before it, then undo and redo',
    initial: 'hello world',
    steps: [{ do: 'delta', old: [], add: [[1, 7, 1, 10, 1]] }, { do: 'edits', edits: [[1, 1, 1, 1, 'XX']] }, { do: 'undo' }, { do: 'redo' }],
  },
  {
    name: 'decoration grows with an insert inside it when always-grows',
    initial: 'hello world',
    steps: [{ do: 'delta', old: [], add: [[1, 7, 1, 10, 0]] }, { do: 'edits', edits: [[1, 8, 1, 8, 'ZZ']] }],
  },
  {
    name: 'stickiness decides edge inserts for each mode',
    initial: 'hello world',
    steps: [
      { do: 'delta', old: [], add: [[1, 7, 1, 10, 0], [1, 7, 1, 10, 1], [1, 7, 1, 10, 2], [1, 7, 1, 10, 3]] },
      { do: 'edits', edits: [[1, 7, 1, 7, 'A']] },
      { do: 'edits', edits: [[1, 12, 1, 12, 'B']] },
      { do: 'edits', edits: [[1, 1, 1, 1, 'C']] },
    ],
  },
  {
    name: 'deleting the decorated text collapses the decoration',
    initial: 'abcdefgh',
    steps: [{ do: 'delta', old: [], add: [[1, 3, 1, 6, 1]] }, { do: 'edits', edits: [[1, 2, 1, 7, '']] }, { do: 'undo' }],
  },
  {
    name: 'delta reuses the id at the same index and removes surplus',
    initial: 'abcdef',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 2, 1], [1, 3, 1, 4, 1]] },
      { do: 'delta', old: [0], add: [[1, 5, 1, 6, 1]] },
      { do: 'delta', old: [1, 2], add: [] },
    ],
  },
  {
    name: 'decorations on multi-line text move across line breaks',
    initial: 'ab\ncd\nef',
    steps: [{ do: 'delta', old: [], add: [[1, 2, 3, 2, 1]] }, { do: 'edits', edits: [[2, 1, 2, 1, 'X\nY']] }, { do: 'undo' }],
  },
  {
    name: 'out-of-document and reversed decoration ranges are clamped and normalised',
    initial: 'abc',
    steps: [{ do: 'delta', old: [], add: [[1, 50, 1, 60, 1], [1, 3, 1, 1, 1]], owner: 2 }],
  },
);

cases.push(
  {
    name: 'decorations without stickiness use always-grows at edges',
    initial: 'hello world',
    steps: [
      { do: 'delta', old: [], add: [[1, 7, 1, 10]] },
      { do: 'edits', edits: [[1, 7, 1, 7, 'A']] },
      { do: 'edits', edits: [[1, 13, 1, 13, 'B']] },
    ],
  },
  {
    name: 'queries filter by owner, validation, and font, and list overview-ruler decorations last',
    initial: 'abcdefghijklmnop',
    steps: [
      { do: 'delta', owner: 1, old: [], add: [[1, 1, 1, 5, 1, { className: 'squiggly-error' }], [1, 2, 1, 6, 1, { overviewRuler: { color: 'red' } }], [1, 3, 1, 7, 1]] },
      { do: 'delta', owner: 2, old: [], add: [[1, 4, 1, 8, 1, { fontSize: '12px' }], [1, 1, 1, 9, 1, { glyphMarginClassName: 'g' }]] },
      { do: 'query', range: [1, 1, 1, 17] },
      { do: 'query', range: [1, 1, 1, 17], owner: 1 },
      { do: 'query', range: [1, 1, 1, 17], filterOut: true },
      { do: 'query', range: [1, 1, 1, 17], filterFont: true },
      { do: 'query', range: [1, 6, 1, 6] },
      { do: 'query', range: [1, 9, 1, 12] },
      { do: 'query', range: [1, 1, 1, 17], filterMargin: true },
    ],
  },
  {
    name: 'changing options moves a decoration between trees when overview membership changes',
    initial: 'abcdefghijklmnop',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 5, 1], [1, 2, 1, 6, 1]] },
      { do: 'query', range: [1, 1, 1, 17] },
      { do: 'changeOptions', slot: 0, options: { overviewRuler: { color: 'blue' } } },
      { do: 'query', range: [1, 1, 1, 17] },
      { do: 'changeOptions', slot: 1, options: { className: 'squiggly-info' } },
      { do: 'query', range: [1, 1, 1, 17], filterOut: true },
      { do: 'changeOptions', slot: 0, options: {} },
      { do: 'query', range: [1, 1, 1, 17] },
    ],
  },
);

// Markers. Each case has its own resource, so the page's global marker service is not shared between cases.
const m = (owner, message, severity, extra = {}) => ({ owner, message, severity, ...extra });
cases.push(
  {
    name: 'markers are read back with their positions made consistent',
    initial: 'hello\nworld',
    steps: [
      {
        do: 'setMarkers',
        owner: 'lint',
        markers: [
          m('lint', 'a', 8, { startLineNumber: 1, startColumn: 2, endLineNumber: 1, endColumn: 4, code: 'E1', source: 'src' }),
          m('lint', 'b', 4, { startLineNumber: 0, startColumn: 0, endLineNumber: -1, endColumn: 0 }),
          m('lint', '', 8, { startLineNumber: 1, startColumn: 1 }),
          m('lint', 'c', 2, { startLineNumber: 2, startColumn: 3, endLineNumber: 1, endColumn: 9 }),
        ],
      },
      { do: 'readMarkers', owner: 'lint' },
    ],
  },
  {
    name: 'severity mask keeps only the marked severities',
    initial: 'hello',
    steps: [
      {
        do: 'setMarkers',
        owner: 'lint',
        markers: [m('lint', 'e', 8, { startLineNumber: 1, startColumn: 1 }), m('lint', 'w', 4, { startLineNumber: 1, startColumn: 2 }), m('lint', 'i', 2, { startLineNumber: 1, startColumn: 3 })],
      },
      { do: 'readMarkers', owner: 'lint', severities: 12 },
      { do: 'readMarkers', owner: 'lint', severities: 2 },
      { do: 'readMarkers', owner: 'lint', take: 2 },
    ],
  },
  {
    name: 'setting an empty list removes the owner, and removeAllMarkers clears the rest',
    initial: 'hello',
    steps: [
      { do: 'setMarkers', owner: 'a', markers: [m('a', 'x', 8, { startLineNumber: 1, startColumn: 1 })] },
      { do: 'setMarkers', owner: 'b', markers: [m('b', 'y', 4, { startLineNumber: 1, startColumn: 2 })] },
      { do: 'readMarkers' },
      { do: 'setMarkers', owner: 'a', markers: [] },
      { do: 'readMarkers' },
      { do: 'removeAllMarkers', owner: 'b' },
      { do: 'readMarkers' },
    ],
  },
  {
    name: 'resource reads list owners in first-insertion order, and a re-set keeps its place',
    initial: 'hello',
    steps: [
      { do: 'setMarkers', owner: 'b', markers: [m('b', 'b1', 8, { startLineNumber: 1, startColumn: 1 })] },
      { do: 'setMarkers', owner: 'a', markers: [m('a', 'a1', 8, { startLineNumber: 1, startColumn: 2 })] },
      { do: 'setMarkers', owner: 'b', markers: [m('b', 'b2', 8, { startLineNumber: 1, startColumn: 3 })] },
      { do: 'readMarkers' },
      { do: 'setMarkers', owner: 'b', markers: [] },
      { do: 'setMarkers', owner: 'b', markers: [m('b', 'b3', 8, { startLineNumber: 1, startColumn: 4 })] },
      { do: 'readMarkers' },
      { do: 'readMarkers', owner: 'a' },
    ],
  },
);

// Decoration events, as Monaco raises them: onDidChangeDecorations, onDidChangeLineHeight and onDidChangeFont.
cases.push(
  {
    name: 'a delta raises one decorations event, and an edit raises one per change',
    initial: 'hello world',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 3, 1], [1, 4, 1, 6, 1]] },
      { do: 'delta', old: [], add: [] },
      { do: 'edits', edits: [[1, 1, 1, 1, 'X']] },
      { do: 'delta', old: [0], add: [] },
    ],
  },
  {
    name: 'line height and font events follow the decorations that set them',
    initial: 'abc\ndef\nghi',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 2, 2, 1, { lineHeight: 2 }], [2, 1, 3, 2, 1, { fontSize: '12px' }]] },
      { do: 'changeOptions', slot: 0, options: { lineHeight: 0 } },
      { do: 'changeOptions', slot: 1, options: { fontSize: '' } },
      { do: 'changeOptions', slot: 1, options: { fontSize: '9px' } },
      { do: 'delta', old: [0], add: [[2, 1, 3, 1, 1, { lineHeight: 500 }]] },
    ],
  },
  {
    name: 'line number and minimap flags are raised with the event, and line number is not reset',
    initial: 'abc\ndef',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 2, 1, { lineNumberClassName: 'ln' }]] },
      { do: 'delta', old: [], add: [[1, 2, 1, 3, 1, { minimap: { position: 1 } }]] },
      { do: 'delta', old: [], add: [[1, 2, 1, 3, 1, { minimap: { position: 0 } }]] },
    ],
  },
  {
    name: 'injected text decorations are routed and report their lines',
    initial: 'hello world',
    steps: [
      { do: 'delta', old: [], add: [[1, 6, 1, 6, 1, { after: { content: '>' } }], [1, 2, 1, 4, 1, { overviewRuler: { color: 'red' } }]] },
      { do: 'query', range: [1, 1, 1, 12] },
      { do: 'changeOptions', slot: 0, options: {} },
      { do: 'query', range: [1, 1, 1, 12] },
    ],
  },
  {
    name: 'a range change on a line-height decoration reports the old and new lines',
    initial: 'abc\ndef',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 2, 1, { lineHeight: 3 }]] },
      { do: 'delta', old: [], add: [] },
    ],
  },
);

// View-only decoration options, read back through getDecorationOptions.
cases.push(
  {
    name: 'view-only options are stored, class names are cleaned, and line height is clamped',
    initial: 'abcdef',
    steps: [
      {
        do: 'delta',
        old: [],
        add: [
          [1, 1, 1, 3, 1, { inlineClassName: 'a b!c', blockClassName: 'blk.x', isWholeLine: true, zIndex: 7, showIfCollapsed: true }],
          [1, 2, 1, 5, 0, { lineHeight: 999, collapseOnReplaceEdit: true, inlineClassNameAffectsLetterSpacing: true, marginClassName: 'm', linesDecorationsClassName: 'ld', firstLineDecorationClassName: 'fl', beforeContentClassName: 'bc', afterContentClassName: 'ac' }],
          [1, 3, 1, 4, 2, { lineNumberClassName: 'ln-1', glyphMarginClassName: 'g', fontSize: '10px' }],
        ],
      },
      { do: 'options' },
    ],
  },
  {
    name: 'changing options replaces them, including the view-only fields',
    initial: 'abcdef',
    steps: [
      { do: 'delta', old: [], add: [[1, 1, 1, 3, 3, { className: 'one', zIndex: 2 }]] },
      { do: 'changeOptions', slot: 0, options: { className: 'two', isWholeLine: true, lineHeight: 4 } },
      { do: 'options' },
      { do: 'changeOptions', slot: 0, options: {} },
      { do: 'options' },
    ],
  },
);

cases.push(
  {
    name: 'plain descriptive options are stored and reported',
    initial: 'abcdef',
    steps: [
      {
        do: 'delta',
        old: [],
        add: [
          [1, 1, 1, 3, 1, { description: 'd1', hoverMessage: 'hover', glyphMarginHoverMessage: 'gh', lineNumberHoverMessage: 'lh', hideInCommentTokens: true, textDirection: 'rtl', shouldFillLineOnLineBreak: true }],
          [1, 2, 1, 5, 1, { blockDoesNotCollapse: true, blockIsAfterEnd: false, blockPadding: 4, fontSize: '11px', hideInStringTokens: true }],
        ],
      },
      { do: 'options' },
      { do: 'changeOptions', slot: 1, options: { description: '', hoverMessage: '' } },
      { do: 'options' },
    ],
  },
);

cases.push(
  {
    name: 'object-valued options: lanes, injected text fields, and their defaults are reported',
    initial: 'abcdef',
    steps: [
      { do: 'delta', old: [], add: [
        [1, 1, 1, 3, 1, { glyphMarginClassName: 'g', glyphMargin: {} }],
        [1, 2, 1, 4, 1, { overviewRuler: { color: '', darkColor: 'x', position: 1 }, minimap: { color: 'c' } }],
        [1, 3, 1, 5, 1, { after: { content: '!', inlineClassName: 'i c', inlineClassNameAffectsLetterSpacing: true, widthInEm: 2, cursorStops: 0 } }],
        [1, 4, 1, 6, 1, { before: { content: '?', widthInEm: -1, cursorStops: 2 }, overviewRuler: { color: 'red' } }],
      ] },
      { do: 'options' },
      { do: 'query', range: [1, 1, 1, 7] },
    ],
  },
);

module.exports = { cases, randomCases };
