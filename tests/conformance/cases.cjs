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

// Monaco's getPositionAt maps an offset that falls on the \n of a CRLF to a column past the
// line's max column (for 'a\r\nb', offset 2 is (1,3)). Rustaco clamps it to (1,2). Not yet matched.
const CRLF_OFFSET = 'getPositionAt inside a CRLF pair: Monaco returns a column past the line end';

const cases = [
  // ---- Basic text model -------------------------------------------------
  { name: 'empty document', initial: '', steps: [{ do: 'setValue', text: 'x' }, { do: 'setValue', text: '' }] },
  { name: 'single line set and read', initial: 'hello', steps: [{ do: 'setValue', text: 'hello world' }] },
  { name: 'multi-line LF initial', initial: 'a\nbb\nccc', steps: [] },
  {
    name: 'CRLF detected from first break',
    initial: 'a\r\nb\r\nc',
    steps: [{ do: 'edits', edits: [[2, 1, 2, 1, 'X']] }],
    known: CRLF_OFFSET,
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
    known: CRLF_OFFSET,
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
];

module.exports = { cases };
