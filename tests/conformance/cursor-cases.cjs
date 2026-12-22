// Cursor conformance cases. Each case is a document, then steps that either set selections or run a
// cursor command by its Monaco command id. Selections are [anchorLine, anchorColumn, activeLine, activeColumn].
//
// Documents avoid grapheme clusters (combining marks, ZWJ sequences, variation selectors): Monaco's
// GraphemeIterator groups them, and that grouping is not yet ported. Surrogate pairs, full-width
// characters, emoji and tabs are included.

const MOVES = ['cursorPageUp', 'cursorPageDown', 'cursorLeft', 'cursorRight', 'cursorUp', 'cursorDown', 'cursorHome', 'cursorLineStart',
  'cursorEnd', 'cursorLineEnd', 'cursorTop', 'cursorBottom',
  'cursorWordStartLeft', 'cursorWordEndLeft', 'cursorWordLeft', 'cursorWordAccessibilityLeft',
  'cursorWordStartRight', 'cursorWordEndRight', 'cursorWordRight', 'cursorWordAccessibilityRight',
  'cursorWordPartLeft', 'cursorWordPartRight'];
const OTHERS = ['cursorColumnSelectLeft', 'cursorColumnSelectRight', 'cursorColumnSelectUp', 'cursorColumnSelectDown',
  'cursorColumnSelectPageUp', 'cursorColumnSelectPageDown', 'tab', 'outdent', 'undo', 'redo', 'editor.action.selectAll', 'cancelSelection', 'removeSecondaryCursors',
  'editor.action.insertCursorAbove', 'editor.action.insertCursorBelow'];

// Small deterministic PRNG (mulberry32), so every run generates the same cases.
function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const TOKENS = ['a', 'b', 'xyz', ' ', '  ', '\t', '\t\t', 'é', '中', '文字', '😀', 'a😀b', '中a', '    ',
  'foo', 'bar_baz', 'camelCase', 'XMLHttp', 'a-b', '(x)', '.', '--', 'x1', '123', 'Hello', '__', '"q"', '=>', '/*',
  'e\u0301', 'a\u0308b', '\u{1F468}\u200D\u{1F469}\u200D\u{1F467}', '\u{1F1FA}\u{1F1F8}', '\u1100\u1161\u11A8', '\u0915\u094D\u0937'];

function randomDocument(r) {
  const lineCount = 1 + Math.floor(r() * 8);
  const eol = r() < 0.2 ? '\r\n' : '\n';
  const lines = [];
  for (let i = 0; i < lineCount; i++) {
    const n = Math.floor(r() * 6);
    let s = '';
    for (let j = 0; j < n; j++) s += TOKENS[Math.floor(r() * TOKENS.length)];
    lines.push(s);
  }
  return lines.join(eol);
}

// Line and column of every valid position, for picking selections from a document.
function validPositions(text) {
  const lines = text.split(/\r\n|\n/);
  const out = [];
  lines.forEach((l, i) => {
    for (let c = 1; c <= l.length + 1; c++) {
      // Do not start a selection inside a surrogate pair: that is a validation case, covered elsewhere.
      if (c > 1 && c <= l.length && /[\uD800-\uDBFF]/.test(l[c - 2])) continue;
      out.push([i + 1, c]);
    }
  });
  return out;
}

function randomSelections(r, text) {
  const positions = validPositions(text);
  const n = 1 + Math.floor(r() * 3);
  const out = [];
  for (let i = 0; i < n; i++) {
    const a = positions[Math.floor(r() * positions.length)];
    const b = r() < 0.5 ? a : positions[Math.floor(r() * positions.length)];
    out.push([a[0], a[1], b[0], b[1]]);
  }
  return out;
}

// Typed text and deletions. Monaco's electric characters, auto-closing, surround and auto-indent are fixed off.
const TYPED = ['a', 'b', 'x', ' ', '  ', '\t', '\n', '\n', 'é', '中', '😀', '(', ')', '"', '{', '}', '=>', '-', '.', '_', 'e\u0301', '\u{1F1FA}\u{1F1F8}', '\u{1F468}\u200D\u{1F469}'];
const DELETES = ['left', 'right'];

function randomCase(seed) {
  const r = rng(seed);
  const initial = randomDocument(r);
  const steps = [];
  if (r() < 0.6) steps.push({ do: 'select', selections: randomSelections(r, initial) });
  const count = 1 + Math.floor(r() * 25);
  for (let i = 0; i < count; i++) {
    const roll = r();
    if (roll < 0.08) {
      steps.push({ do: 'select', selections: randomSelections(r, initial) });
    } else if (roll < 0.2) {
      const n = 1 + Math.floor(r() * 4);
      let text = '';
      for (let j = 0; j < n; j++) text += TYPED[Math.floor(r() * TYPED.length)];
      steps.push({ do: 'type', text });
    } else if (roll < 0.3) {
      steps.push({ do: 'delete', dir: DELETES[Math.floor(r() * DELETES.length)] });
    } else if (roll < 0.78) {
      const id = MOVES[Math.floor(r() * MOVES.length)];
      steps.push({ do: 'cmd', id, select: r() < 0.35 });
    } else if (roll < 0.84) {
      const n = 1 + Math.floor(r() * 4);
      let text = '';
      for (let j = 0; j < n; j++) text += TYPED[Math.floor(r() * TYPED.length)];
      const step = { do: 'paste', text, pasteOnNewLine: r() < 0.25, isBlock: r() < 0.25 };
      if (r() < 0.2) step.multicursorText = [TOKENS[Math.floor(r() * TOKENS.length)], 'q'];
      steps.push(step);
    } else if (roll < 0.86) {
      steps.push({ do: 'mouse', line: 1 + Math.floor(r() * initial.split('\n').length), mouseColumn: 1 + Math.floor(r() * 8),
        doColumnSelect: r() < 0.5 });
    } else if (roll < 0.93) {
      // Only the directions that need no viewport state. `value` covers unset, zero, negative and large counts.
      const step = { do: 'move', to: MOVE_DIRECTIONS[Math.floor(r() * MOVE_DIRECTIONS.length)], select: r() < 0.35 };
      const by = MOVE_UNITS[Math.floor(r() * MOVE_UNITS.length)];
      if (by !== undefined) step.by = by;
      const value = MOVE_VALUES[Math.floor(r() * MOVE_VALUES.length)];
      if (value !== undefined) step.value = value;
      steps.push(step);
    } else {
      const id = OTHERS[Math.floor(r() * OTHERS.length)];
      steps.push({ do: 'cmd', id, select: false });
    }
  }
  return { name: `random cursor ${seed}`, initial, steps };
}

const MOVE_DIRECTIONS = ['left', 'right', 'up', 'down', 'prevBlankLine', 'nextBlankLine', 'wrappedLineStart',
  'wrappedLineFirstNonWhitespaceCharacter', 'wrappedLineColumnCenter', 'wrappedLineEnd', 'wrappedLineLastNonWhitespaceCharacter'];
const MOVE_UNITS = [undefined, 'line', 'wrappedLine', 'character', 'halfLine', 'foldedLine'];
const MOVE_VALUES = [undefined, 1, 1, 2, 3, 5, 0, -1, -3, 40];

const fixed = [
  {
    name: 'left and right cross lines',
    initial: 'abc\ndef',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'cmd', id: 'cursorRight' },
      { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft', select: true }],
  },
  {
    name: 'up keeps the leftover column across a short line',
    initial: 'abcdef\nx\nabcdef',
    steps: [{ do: 'select', selections: [[3, 5, 3, 5]] }, { do: 'cmd', id: 'cursorUp' },
      { do: 'cmd', id: 'cursorUp' }, { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorDown' }],
  },
  {
    name: 'smart home toggles between first non-blank and column one',
    initial: '    indented\n\t\ttab\n   ',
    steps: [{ do: 'select', selections: [[1, 9, 1, 9]] }, { do: 'cmd', id: 'cursorHome' },
      { do: 'cmd', id: 'cursorHome' }, { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorHome' },
      { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorHome', select: true }],
  },
  {
    name: 'tab stops for vertical moves',
    initial: '\tab\nabcdefgh\n\tz',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'cursorDown' },
      { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorUp' }],
  },
  {
    name: 'surrogate pairs and full-width characters move as one unit',
    initial: '😀中a\n😀b',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorRight' },
      { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorDown' },
      { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorUp' }],
  },
  {
    name: 'select all, then cancel, then remove secondary cursors',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'cmd', id: 'editor.action.selectAll' }, { do: 'cmd', id: 'cancelSelection' },
      { do: 'select', selections: [[1, 1, 1, 1], [2, 2, 2, 2]] }, { do: 'cmd', id: 'removeSecondaryCursors' }],
  },
  {
    name: 'add cursor below and then move all cursors',
    initial: 'abcdef\nab\nabcdef\n',
    steps: [{ do: 'select', selections: [[1, 5, 1, 5]] }, { do: 'cmd', id: 'editor.action.insertCursorBelow' },
      { do: 'cmd', id: 'editor.action.insertCursorBelow' }, { do: 'cmd', id: 'cursorRight', select: true },
      { do: 'cmd', id: 'cursorUp' }],
  },
  {
    name: 'overlapping selections merge',
    initial: 'abcdefgh',
    steps: [{ do: 'select', selections: [[1, 1, 1, 4], [1, 3, 1, 6], [1, 8, 1, 8]] }],
  },
  {
    name: 'touching collapsed cursors merge',
    initial: 'abcdef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2], [1, 2, 1, 2], [1, 4, 1, 4]] }],
  },
  {
    name: 'touching non-empty selections do not merge',
    initial: 'abcdef',
    steps: [{ do: 'select', selections: [[1, 1, 1, 3], [1, 3, 1, 5]] }],
  },
  {
    name: 'selection direction survives a merge when the last added cursor loses',
    initial: 'abcdefgh',
    steps: [{ do: 'select', selections: [[1, 2, 1, 5]] }, { do: 'cmd', id: 'editor.action.insertCursorBelow' },
      { do: 'select', selections: [[1, 6, 1, 3], [1, 5, 1, 7]] }],
  },
  {
    name: 'bottom and top with select',
    initial: 'ab\ncd\nef',
    steps: [{ do: 'select', selections: [[2, 2, 2, 2]] }, { do: 'cmd', id: 'cursorBottom', select: true },
      { do: 'cmd', id: 'cursorTop', select: true }],
  },
  {
    name: 'word left and right stop at word starts, ends and separators',
    initial: 'foo bar_baz.qux(x1) camelCase',
    steps: [{ do: 'select', selections: [[1, 30, 1, 30]] }, { do: 'cmd', id: 'cursorWordLeft' },
      { do: 'cmd', id: 'cursorWordLeft' }, { do: 'cmd', id: 'cursorWordLeft' }, { do: 'cmd', id: 'cursorWordEndRight' },
      { do: 'cmd', id: 'cursorWordStartRight' }, { do: 'cmd', id: 'cursorWordRight' },
      { do: 'cmd', id: 'cursorWordAccessibilityLeft' }, { do: 'cmd', id: 'cursorWordAccessibilityRight' },
      { do: 'cmd', id: 'cursorWordLeft', select: true }],
  },
  {
    name: 'word moves cross line breaks',
    initial: 'one two\n  three\n\nfour',
    steps: [{ do: 'select', selections: [[2, 1, 2, 1]] }, { do: 'cmd', id: 'cursorWordLeft' },
      { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordRight' },
      { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordStartRight', select: true }],
  },
  {
    name: 'word part moves split underscores, dashes and camel case',
    initial: 'fooBarBaz_qux-XMLHttp1x',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorWordPartRight' },
      { do: 'cmd', id: 'cursorWordPartRight' }, { do: 'cmd', id: 'cursorWordPartRight' },
      { do: 'cmd', id: 'cursorWordPartRight' }, { do: 'cmd', id: 'cursorWordPartRight' },
      { do: 'cmd', id: 'cursorWordPartLeft' }, { do: 'cmd', id: 'cursorWordPartLeft', select: true }],
  },
  {
    name: 'word moves with several cursors',
    initial: 'alpha beta\ngamma delta\nx',
    steps: [{ do: 'select', selections: [[1, 8, 1, 8], [2, 7, 2, 7]] }, { do: 'cmd', id: 'cursorWordLeft' },
      { do: 'cmd', id: 'cursorWordRight', select: true }],
  },
  {
    name: 'line end and line start',
    initial: '  ab  \n\ncd',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'cursorLineEnd' },
      { do: 'cmd', id: 'cursorLineStart' }, { do: 'cmd', id: 'cursorEnd', select: true }],
  },
];

const typingCases = [
  {
    name: 'typing at several cursors, with a newline',
    initial: 'abc\ndef\nghi',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2], [2, 3, 2, 3], [3, 4, 3, 4]] }, { do: 'type', text: 'X\nY' }],
  },
  {
    name: 'typing replaces selections',
    initial: 'hello world',
    steps: [{ do: 'select', selections: [[1, 1, 1, 6], [1, 7, 1, 12]] }, { do: 'type', text: 'bye' }],
  },
  {
    name: 'backspace in indentation deletes to the previous indent stop',
    initial: '        x\n      y\n\tz',
    steps: [{ do: 'select', selections: [[1, 9, 1, 9], [2, 7, 2, 7], [3, 2, 3, 2]] }, { do: 'delete', dir: 'left' },
      { do: 'delete', dir: 'left' }, { do: 'delete', dir: 'left' }],
  },
  {
    name: 'delete joins lines and delete right joins lines',
    initial: 'ab\ncd\nef',
    steps: [{ do: 'select', selections: [[2, 1, 2, 1]] }, { do: 'delete', dir: 'left' },
      { do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'delete', dir: 'right' }],
  },
  {
    name: 'overlapping cursors: the later one loses',
    initial: 'abcdef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 5], [1, 4, 1, 6]] }, { do: 'delete', dir: 'left' }],
  },
  {
    name: 'delete removes a surrogate pair as one unit',
    initial: 'a😀b',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'delete', dir: 'left' }, { do: 'delete', dir: 'right' }],
  },
  {
    name: 'typing a surrogate pair and a full-width character',
    initial: 'x',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'type', text: '😀中' }, { do: 'cmd', id: 'cursorLeft' }],
  },
];

// Tab and outdent: a caret, a blank line, a selection within a line, and selections over several lines.
const indentCases = [
  {
    name: 'tab at a caret inserts spaces to the next indent stop',
    initial: 'ab\ncd',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'cmd', id: 'tab' }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'tab on a whitespace-only line sets one indent',
    initial: 'x\n  \ny',
    steps: [{ do: 'select', selections: [[2, 3, 2, 3]] }, { do: 'cmd', id: 'tab' }, { do: 'type', text: 'z' }],
  },
  {
    name: 'tab on an empty line replaces it with an indent',
    initial: 'x\n\ny',
    steps: [{ do: 'select', selections: [[2, 1, 2, 1]] }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'tab replaces a single-line selection that is not the whole line',
    initial: 'hello world',
    steps: [{ do: 'select', selections: [[1, 3, 1, 6]] }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'tab indents every line of a multi-line selection',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 2, 3, 3]] }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'tab with a selection ending at column 1 leaves its last line alone',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 1, 3, 1]] }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'outdent removes one level from each line of a selection',
    initial: '    one\n  two\n\tthree\nfour',
    steps: [{ do: 'select', selections: [[1, 1, 4, 5]] }, { do: 'cmd', id: 'outdent' }, { do: 'cmd', id: 'outdent' }],
  },
  {
    name: 'outdent on a caret in an indented line',
    initial: '      six',
    steps: [{ do: 'select', selections: [[1, 5, 1, 5]] }, { do: 'cmd', id: 'outdent' }],
  },
  {
    name: 'tab and outdent with tab-character indentation at several cursors',
    initial: '\tone\n   two\n\t\tthree',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1], [2, 2, 2, 2], [3, 4, 3, 4]] }, { do: 'cmd', id: 'tab' },
      { do: 'cmd', id: 'outdent' }],
  },
  {
    name: 'tab on a selection after multi-byte characters',
    initial: '中文 text\nmore',
    steps: [{ do: 'select', selections: [[1, 3, 2, 3]] }, { do: 'cmd', id: 'tab' }, { do: 'cmd', id: 'cursorLeft', select: true }],
  },
];

// Undo and redo restore the selections from before the edit and from after it, as Monaco's edit stack does.
const historyCases = [
  {
    name: 'undo and redo restore the cursor after coalesced typing',
    initial: 'abc',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'type', text: 'xy' }, { do: 'type', text: ' ' },
      { do: 'type', text: 'z' }, { do: 'cmd', id: 'undo' }, { do: 'cmd', id: 'redo' }, { do: 'cmd', id: 'undo' }],
  },
  {
    name: 'undo restores several cursors after a multi-cursor delete',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2], [2, 3, 2, 3], [3, 1, 3, 4]] }, { do: 'delete', dir: 'left' },
      { do: 'cmd', id: 'undo' }, { do: 'cmd', id: 'redo' }],
  },
  {
    name: 'undo after tab and redo after undo of a selection',
    initial: 'one\ntwo',
    steps: [{ do: 'select', selections: [[1, 1, 2, 4]] }, { do: 'cmd', id: 'tab' }, { do: 'cmd', id: 'undo' },
      { do: 'cmd', id: 'redo' }],
  },
  {
    name: 'undo with nothing to undo leaves the cursor alone',
    initial: 'abc',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'undo' }, { do: 'cmd', id: 'redo' }],
  },
];

const pasteCases = [
  {
    name: 'paste at a caret, and the caret follows the text',
    initial: 'abc\ndef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'paste', text: 'XY' }, { do: 'type', text: 'z' }],
  },
  {
    name: 'paste over a selection replaces it',
    initial: 'one two three',
    steps: [{ do: 'select', selections: [[1, 5, 1, 8]] }, { do: 'paste', text: 'Q' }],
  },
  {
    name: 'paste several lines, and undo removes them',
    initial: 'start\nend',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'paste', text: 'a\nbb\nccc' },
      { do: 'cmd', id: 'undo' }, { do: 'cmd', id: 'redo' }],
  },
  {
    name: 'paste with a CRLF text',
    initial: 'x y',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'paste', text: 'a\r\nb' }],
  },
  {
    name: 'spread paste gives each cursor one line',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4], [2, 4, 2, 4], [3, 6, 3, 6]] },
      { do: 'paste', text: 'A\nB\nC' }],
  },
  {
    name: 'spread paste ignores one trailing line break',
    initial: 'one\ntwo',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4], [2, 4, 2, 4]] }, { do: 'paste', text: 'A\nB\n' }],
  },
  {
    name: 'paste whose line count differs from the cursor count goes to every cursor',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4], [2, 4, 2, 4], [3, 6, 3, 6]] }, { do: 'paste', text: 'x\ny' }],
  },
  {
    name: 'multi-cursor clipboard text is used per cursor',
    initial: 'one\ntwo',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4], [2, 4, 2, 4]] },
      { do: 'paste', text: 'ignored', multicursorText: ['P', 'Q'] }],
  },
  {
    name: 'paste on a new line goes to the start of the line, and the caret follows the text',
    initial: 'alpha\nbeta\ngamma',
    steps: [{ do: 'select', selections: [[2, 3, 2, 3]] }, { do: 'paste', text: 'line\n', pasteOnNewLine: true }],
  },
  {
    name: 'paste on a new line is not used for a selection',
    initial: 'alpha\nbeta',
    steps: [{ do: 'select', selections: [[2, 1, 2, 3]] }, { do: 'paste', text: 'z\n', pasteOnNewLine: true }],
  },
  {
    name: 'paste on a new line is not used when the text does not end in one line break',
    initial: 'alpha\nbeta',
    steps: [{ do: 'select', selections: [[2, 3, 2, 3]] }, { do: 'paste', text: 'a\nb', pasteOnNewLine: true }],
  },
  {
    name: 'block paste puts each line on the line below',
    initial: 'aaaa\nbbbb\ncccc',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'paste', text: 'X\nYY\nZ', isBlock: true }],
  },
  {
    name: 'block paste past the end of the document appends lines',
    initial: 'one\ntwo',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'paste', text: 'a\nb\nc\nd', isBlock: true }],
  },
  {
    name: 'block paste pads a short line to the block width',
    initial: 'ab\nc\nlonger line',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'paste', text: 'XXXX\ny', isBlock: true }],
  },
  {
    name: 'block paste past a short line pads the gap',
    initial: 'a\n\nmore',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'paste', text: 'P\nQ', isBlock: true }],
  },
  {
    name: 'block paste with tab characters keeps visible columns',
    initial: '\tabc\nxy\n\t\tzz',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'paste', text: 'DD\nE', isBlock: true }],
  },
  {
    name: 'block paste is ignored by several cursors and pastes per cursor',
    initial: 'one\ntwo',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2], [2, 2, 2, 2]] }, { do: 'paste', text: 'a\nb', isBlock: true }],
  },
];

const longDocument = Array.from({ length: 70 }, (_, i) => `line ${i + 1}`).join('\n');

const columnCases = [
  {
    name: 'column select down from a caret, then type at each cursor',
    initial: 'abcdef\nabcdef\nabcdef',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectRight' }, { do: 'type', text: 'X' }],
  },
  {
    name: 'column select up and left back across the lines',
    initial: 'one\ntwo\nthree\nfour',
    steps: [{ do: 'select', selections: [[4, 4, 4, 4]] }, { do: 'cmd', id: 'cursorColumnSelectUp' },
      { do: 'cmd', id: 'cursorColumnSelectUp' }, { do: 'cmd', id: 'cursorColumnSelectLeft' },
      { do: 'cmd', id: 'cursorColumnSelectLeft' }],
  },
  {
    name: 'column select from a non-empty selection keeps its anchor column',
    initial: 'abcdef\nabcdef\nabcdef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 4]] }, { do: 'cmd', id: 'cursorColumnSelectDown' }],
  },
  {
    name: 'column select past short lines and lines too short for the column',
    initial: 'a\nabcdef\nab',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectRight' }],
  },
  {
    name: 'column select stops at the last line, and an empty rectangle is a caret per line',
    initial: 'x\ny',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectRight' }, { do: 'cmd', id: 'cursorColumnSelectRight' }],
  },
  {
    name: 'column select with tab characters works on visible columns',
    initial: '\tab\nabcdef\n\t\tx',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectRight' }],
  },
  {
    name: 'column select past the first line stops there',
    initial: 'abc\ndef\nghi',
    steps: [{ do: 'select', selections: [[2, 2, 2, 2]] }, { do: 'cmd', id: 'cursorColumnSelectUp' },
      { do: 'cmd', id: 'cursorColumnSelectUp' }, { do: 'cmd', id: 'cursorColumnSelectUp' },
      { do: 'cmd', id: 'cursorColumnSelectLeft' }],
  },
  {
    name: 'column page moves go by a page of lines',
    initial: longDocument,
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'cmd', id: 'cursorColumnSelectPageDown' },
      { do: 'cmd', id: 'cursorColumnSelectPageDown' }, { do: 'cmd', id: 'cursorColumnSelectPageUp' },
      { do: 'cmd', id: 'cursorColumnSelectPageDown' }, { do: 'cmd', id: 'cursorColumnSelectPageDown' },
      { do: 'cmd', id: 'cursorColumnSelectPageDown' }],
  },
  {
    name: 'column select records an undo stop, so undo removes the typed text only',
    initial: 'abc\nabc',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'type', text: 'a' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'type', text: 'b' }, { do: 'cmd', id: 'undo' }],
  },
  {
    name: 'mouse column select continues from an anchor with shift',
    initial: 'abcdef\nabcdef\nabc',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'mouse', line: 3, mouseColumn: 4, doColumnSelect: false },
      { do: 'mouse', line: 1, mouseColumn: 2, doColumnSelect: true }],
  },
  {
    name: 'mouse column select past the end of short lines',
    initial: 'a\nbbbbb\nccc',
    steps: [{ do: 'mouse', line: 1, mouseColumn: 4, doColumnSelect: false }, { do: 'mouse', line: 3, mouseColumn: 6, doColumnSelect: true }],
  },
  {
    name: 'page moves go by a page, and select forms extend the selection',
    initial: longDocument,
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorPageDown' },
      { do: 'cmd', id: 'cursorPageDown' }, { do: 'cmd', id: 'cursorPageUp' }, { do: 'cmd', id: 'cursorPageDown', select: true },
      { do: 'cmd', id: 'cursorPageUp', select: true }, { do: 'cmd', id: 'cursorPageUp', select: true }],
  },
  {
    name: 'page moves clamp at the ends of the document',
    initial: longDocument,
    steps: [{ do: 'select', selections: [[70, 3, 70, 3]] }, { do: 'cmd', id: 'cursorPageDown' },
      { do: 'cmd', id: 'cursorPageUp' }, { do: 'cmd', id: 'cursorPageUp' }, { do: 'cmd', id: 'cursorPageUp' }],
  },
  {
    name: 'page moves for several cursors',
    initial: longDocument,
    steps: [{ do: 'select', selections: [[2, 2, 2, 2], [40, 5, 40, 5]] }, { do: 'cmd', id: 'cursorPageDown' },
      { do: 'cmd', id: 'cursorPageUp', select: true }],
  },
];

const moveCases = [
  {
    name: 'counted left and right, clipped to the line and then crossing lines',
    initial: 'abcdefghij\nxy\nlast',
    steps: [{ do: 'select', selections: [[1, 8, 1, 8]] }, { do: 'move', to: 'left', value: 3 },
      { do: 'move', to: 'right', value: 5 }, { do: 'move', to: 'right', value: 4 }, { do: 'move', to: 'left', value: 20 },
      { do: 'move', to: 'right', by: 'character', value: 30 }],
  },
  {
    name: 'counted moves keep the selection anchor in select mode',
    initial: 'abcdefgh\nijkl',
    steps: [{ do: 'select', selections: [[1, 2, 1, 4]] }, { do: 'move', to: 'right', value: 2, select: true },
      { do: 'move', to: 'left', value: 3, select: true }, { do: 'move', to: 'down', select: true }],
  },
  {
    name: 'a selection collapses to its start or end before a counted move',
    initial: 'abcdefgh\nijkl',
    steps: [{ do: 'select', selections: [[1, 5, 1, 2]] }, { do: 'move', to: 'left', value: 3 },
      { do: 'select', selections: [[1, 2, 1, 5]] }, { do: 'move', to: 'right', value: 3 }],
  },
  {
    name: 'half-line moves use half the length of the cursor line, rounded',
    initial: 'abcdefghijklmnopq\nab\n\nxyz',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'move', to: 'right', by: 'halfLine' },
      { do: 'move', to: 'right', by: 'halfLine' }, { do: 'move', to: 'left', by: 'halfLine' },
      { do: 'move', to: 'down' }, { do: 'move', to: 'right', by: 'halfLine' }, { do: 'move', to: 'down' },
      { do: 'move', to: 'left', by: 'halfLine' }, { do: 'move', to: 'left', by: 'halfLine' }],
  },
  {
    name: 'up and down by value keep the column, and a negative value reverses direction',
    initial: 'alpha\nbe\ngamma delta\nx\nlong line here\nq',
    steps: [{ do: 'select', selections: [[1, 5, 1, 5]] }, { do: 'move', to: 'down', value: 3 },
      { do: 'move', to: 'up', value: 2 }, { do: 'move', to: 'down', value: -2 }, { do: 'move', to: 'up', value: -1 },
      { do: 'move', to: 'down', value: 40 }, { do: 'move', to: 'up', value: 40 }],
  },
  {
    name: 'folded-line moves with no folds, which move by model lines and clamp at the ends',
    initial: 'one\ntwo\nthree\nfour\nfive',
    steps: [{ do: 'select', selections: [[2, 2, 2, 2]] }, { do: 'move', to: 'down', by: 'foldedLine', value: 2 },
      { do: 'move', to: 'up', by: 'foldedLine', value: 10 }, { do: 'move', to: 'down', by: 'foldedLine', value: 9 },
      { do: 'move', to: 'down', by: 'foldedLine' }],
  },
  {
    name: 'a folded-line move that does not move keeps the selection as it is',
    initial: 'one\ntwo\nthree',
    steps: [{ do: 'select', selections: [[1, 2, 1, 3]] }, { do: 'move', to: 'up', by: 'foldedLine', value: 2 },
      { do: 'select', selections: [[3, 1, 3, 4]] }, { do: 'move', to: 'down', by: 'foldedLine' }],
  },
  {
    name: 'blank-line moves ignore the value and land on column 1',
    initial: 'a\nb\n\nc\n   \nd\n\ne',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'move', to: 'nextBlankLine', value: 5 },
      { do: 'move', to: 'nextBlankLine' }, { do: 'move', to: 'nextBlankLine' }, { do: 'move', to: 'prevBlankLine', value: 7 },
      { do: 'move', to: 'prevBlankLine', select: true }, { do: 'move', to: 'nextBlankLine', select: true }],
  },
  {
    name: 'wrapped-line column moves on a line with text, a blank line and surrounding spaces',
    initial: 'abc\n   \n  x y  \n\tz',
    steps: [{ do: 'select', selections: [[3, 2, 3, 2]] }, { do: 'move', to: 'wrappedLineFirstNonWhitespaceCharacter' },
      { do: 'move', to: 'wrappedLineColumnCenter' }, { do: 'move', to: 'wrappedLineEnd' },
      { do: 'move', to: 'wrappedLineLastNonWhitespaceCharacter' }, { do: 'move', to: 'wrappedLineStart' },
      { do: 'move', to: 'wrappedLineEnd', select: true }, { do: 'select', selections: [[2, 3, 2, 3]] },
      { do: 'move', to: 'wrappedLineFirstNonWhitespaceCharacter' }, { do: 'move', to: 'wrappedLineLastNonWhitespaceCharacter' },
      { do: 'move', to: 'wrappedLineColumnCenter' }, { do: 'select', selections: [[4, 2, 4, 2]] },
      { do: 'move', to: 'wrappedLineFirstNonWhitespaceCharacter' }],
  },
  {
    name: 'several cursors each move from their own positions, with a merge when they meet',
    initial: 'abcdef\nabcdef\nabcdef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2], [2, 6, 2, 6], [3, 4, 3, 4]] }, { do: 'move', to: 'right', value: 3 },
      { do: 'move', to: 'left', value: 2, select: true }],
  },
];

// A centre move can leave the cursor between the two halves of a surrogate pair. Monaco keeps that view
// position for the view-coordinate commands that follow, and the model position for model-coordinate ones.
const surrogateCases = [
  {
    name: 'a centre move into a surrogate pair, then a left move from the view position',
    initial: 'a\u{1F600}b\n\u{1F600}\u{1F600}x',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'move', to: 'wrappedLineColumnCenter' },
      { do: 'move', to: 'left' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' }],
  },
  {
    name: 'a centre move into a surrogate pair, then up, down, home and end from the view position',
    initial: 'a\u{1F600}b\n\u{1F600}\u{1F600}x\nqq',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'move', to: 'wrappedLineColumnCenter' },
      { do: 'cmd', id: 'cursorDown' }, { do: 'move', to: 'wrappedLineColumnCenter' }, { do: 'cmd', id: 'cursorUp' },
      { do: 'cmd', id: 'cursorHome' }, { do: 'cmd', id: 'cursorEnd' }, { do: 'move', to: 'wrappedLineColumnCenter' },
      { do: 'cmd', id: 'cursorEnd', select: true }, { do: 'cmd', id: 'cursorPageUp' }],
  },
  {
    name: 'a centre move into a surrogate pair, then a column select and a counted move',
    initial: 'a\u{1F600}b\n\u{1F600}\u{1F600}x\nabc',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'move', to: 'wrappedLineColumnCenter' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectRight' },
      { do: 'move', to: 'right', value: 2, select: true }, { do: 'move', to: 'left', value: 3 }],
  },
];

const graphemeCases = [
  {
    name: 'combining marks move as one cluster, left and right',
    initial: 'ae\u0301b\nx\u0308\u0308y',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' },
      { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight', select: true }, { do: 'cmd', id: 'cursorRight' }],
  },
  {
    name: 'a ZWJ family and a flag move as one cluster each',
    initial: 'a\u{1F468}\u200D\u{1F469}\u200D\u{1F467}b\u{1F1FA}\u{1F1F8}\u{1F1EB}c',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' },
      { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft', select: true }],
  },
  {
    name: 'Hangul jamo and a Devanagari conjunct move by cluster',
    initial: '\u1100\u1161\u11A8x\n\u0915\u094D\u0937y',
    steps: [{ do: 'select', selections: [[1, 4, 1, 4]] }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' },
      { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' }],
  },
  {
    name: 'column select across lines of combining marks',
    initial: 'e\u0301e\u0301e\u0301\nabcdef\ngh\u0308ij',
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'cmd', id: 'cursorColumnSelectDown' },
      { do: 'cmd', id: 'cursorColumnSelectDown' }, { do: 'cmd', id: 'cursorColumnSelectRight' }],
  },
];

const stickyCases = [
  {
    name: 'sticky tab stops: left through partial and full indentation',
    initial: '      foo\n\t\tbar\n  x', stickyTabStops: true,
    steps: [{ do: 'select', selections: [[1, 7, 1, 7]] }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' },
      { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' }],
  },
  {
    name: 'sticky tab stops: right through mixed tabs and spaces',
    initial: '\t  a\n  \tb\n    c', stickyTabStops: true,
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' },
      { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorLeft' }],
  },
  {
    name: 'sticky tab stops: selection extension inside indentation',
    initial: '        foo\n    bar', stickyTabStops: true,
    steps: [{ do: 'select', selections: [[2, 6, 2, 6]] }, { do: 'cmd', id: 'cursorLeft', select: true },
      { do: 'cmd', id: 'cursorRight', select: true }, { do: 'cmd', id: 'cursorRight', select: true }],
  },
  {
    name: 'sticky tab stops off: the same left moves step one column',
    initial: '      foo\n\t\tbar', stickyTabStops: false,
    steps: [{ do: 'select', selections: [[1, 7, 1, 7]] }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' }],
  },
];

stickyCases.push({
  name: 'sticky tab stops: right across a run of spaces to the next stop, then left back',
  initial: '        foo\n\t  \t  bar', stickyTabStops: true,
  steps: [{ do: 'select', selections: [[1, 6, 1, 6]] }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'cursorLeft' },
    { do: 'cmd', id: 'cursorLeft' }, { do: 'select', selections: [[2, 3, 2, 3]] }, { do: 'cmd', id: 'cursorRight' },
    { do: 'cmd', id: 'cursorRight', select: true }, { do: 'cmd', id: 'cursorRight' }],
});

stickyCases.push(
  {
    name: 'trimWhitespaceOnDelete: delete at a line end removes the next line indentation',
    initial: 'foo   \n    bar\n  baz', trimWhitespaceOnDelete: true,
    steps: [{ do: 'select', selections: [[1, 7, 1, 7]] }, { do: 'delete', dir: 'right' }, { do: 'delete', dir: 'right' }],
  },
  {
    name: 'trimWhitespaceOnDelete off: the same delete joins the lines',
    initial: 'foo   \n    bar', trimWhitespaceOnDelete: false,
    steps: [{ do: 'select', selections: [[1, 7, 1, 7]] }, { do: 'delete', dir: 'right' }],
  },
  {
    name: 'trimWhitespaceOnDelete: next line with no content is joined normally',
    initial: 'a\n   \nb', trimWhitespaceOnDelete: true,
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'delete', dir: 'right' }],
  },
  {
    name: 'trimWhitespaceOnDelete: a whitespace-only current line is joined normally',
    initial: '  \n    x', trimWhitespaceOnDelete: true,
    steps: [{ do: 'select', selections: [[1, 3, 1, 3]] }, { do: 'delete', dir: 'right' }],
  },
);

stickyCases.push(
  {
    name: 'wordSeparators: underscore only, word moves across it',
    initial: 'foo_bar-baz qux', wordSeparators: '_',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorWordEndRight' }, { do: 'cmd', id: 'cursorWordEndRight' },
      { do: 'cmd', id: 'cursorWordEndRight' }, { do: 'cmd', id: 'cursorWordStartLeft' }, { do: 'cmd', id: 'cursorWordStartLeft' }],
  },
  {
    name: 'wordSeparators: dash only, and the default set for comparison',
    initial: 'foo_bar-baz qux', wordSeparators: '-',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordRight' },
      { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordLeft' }],
  },
  {
    name: 'wordSeparators: default, the same word moves',
    initial: 'foo_bar-baz qux',
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordRight' },
      { do: 'cmd', id: 'cursorWordRight' }, { do: 'cmd', id: 'cursorWordLeft' }],
  },
);

stickyCases.push({
  name: 'wordSeparators: the accessibility word moves ignore the option and use the default set',
  initial: 'a"q"b cd', wordSeparators: '_',
  steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'cursorWordAccessibilityRight' },
    { do: 'cmd', id: 'cursorWordAccessibilityRight' }, { do: 'cmd', id: 'cursorWordAccessibilityLeft' }],
});

const modelOptionCases = [
  {
    name: 'detected tab indentation drives tab and outdent',
    initial: 'a\n\tb\n\t\tc',
    detectOptions: true,
    steps: [{ do: 'select', selections: [[2, 2, 2, 2]] }, { do: 'cmd', id: 'tab' }, { do: 'cmd', id: 'outdent' }, { do: 'cmd', id: 'tab' }, { do: 'type', text: 'x' }],
  },
  {
    name: 'detected two-space indentation drives typing a tab',
    initial: 'if a:\n  b\n  c\n    d',
    detectOptions: true,
    steps: [{ do: 'select', selections: [[2, 4, 2, 4]] }, { do: 'cmd', id: 'tab' }, { do: 'select', selections: [[4, 1, 4, 1]] }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'explicit tab size 2 with insert spaces off changes tab stops',
    initial: 'ab\ncd',
    modelOptions: { tabSize: 2, insertSpaces: false },
    steps: [{ do: 'select', selections: [[1, 1, 1, 1]] }, { do: 'cmd', id: 'tab' }, { do: 'cmd', id: 'cursorRight' }, { do: 'cmd', id: 'tab' }],
  },
  {
    name: 'explicit tab size 3 moves over soft tab stops',
    initial: 'x\n      y',
    modelOptions: { tabSize: 3, insertSpaces: true },
    steps: [{ do: 'select', selections: [[2, 7, 2, 7]] }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'cursorLeft' }, { do: 'cmd', id: 'tab' }],
  },
];

const attachCases = [
  {
    name: 'detach and attach keep the document and report attachment',
    initial: 'abc\ndef',
    steps: [{ do: 'select', selections: [[1, 2, 1, 2]] }, { do: 'detach' }, { do: 'detach' }, { do: 'attach' }, { do: 'attach' }, { do: 'type', text: 'x' }],
  },
  {
    name: 'attach after detach keeps the selections and can move',
    initial: 'one\ntwo',
    steps: [{ do: 'detach' }, { do: 'attach' }, { do: 'cmd', id: 'cursorDown' }, { do: 'cmd', id: 'cursorRight' }],
  },
];

const cursorCases = [...fixed, ...attachCases, ...modelOptionCases, ...typingCases, ...indentCases, ...historyCases, ...pasteCases, ...columnCases, ...moveCases, ...surrogateCases, ...graphemeCases, ...stickyCases];
function randomCursorCases(seed, count) {
  const out = [];
  for (let i = 0; i < count; i++) {
    const c = randomCase(seed + i);
    // A deterministic third of the cases run with stickyTabStops on.
    c.stickyTabStops = (seed + i) % 3 === 0;
    // A deterministic third of the cases run with trimWhitespaceOnDelete on.
    c.trimWhitespaceOnDelete = (seed + i) % 3 === 1;
    // A deterministic fifth of the cases use a custom wordSeparators.
    if ((seed + i) % 5 === 2) c.wordSeparators = ['_', '._-', '.:', '()', '-x'][(seed + i) % 4];
    // The clipboard options, and a cut in place of some steps.
    if ((seed + i) % 4 === 1) c.multiCursorPaste = 'full';
    if ((seed + i) % 4 === 2) c.emptySelectionClipboard = false;
    c.steps.forEach((step, k) => {
      if ((seed + i * 7 + k * 5) % 23 === 0 && step.do !== 'select') c.steps[k] = { do: 'cut' };
    });
    out.push(c);
  }
  return out;
}

// Word commands with the words of `Intl.Segmenter`. Node and Chromium do not agree on a single dot or colon between
// letters (`a.b` is one word or three), so the documents have none.
const SEGMENTED = ['\u79c1\u306f\u65e5\u672c\u8a9e\u3092\u8a71\u3057\u307e\u3059', '\u3053\u3093\u306b\u3061\u306f\u4e16\u754c', '\u6211\u4eec\u559c\u6b22\u7f16\u7a0b', '\u0e09\u0e31\u0e19\u0e23\u0e31\u0e01\u0e40\u0e02\u0e32',
  'foo', "don't", 'a-b', 'x_y', '3.14', 'camelCase', ' ', '  ', '\t', '(', ')', '...', ', ', '\u3002', '\u{1F600}', 'e\u0301', '=>'];
const WORD_ACTIONS = ['deleteWordStartLeft', 'deleteWordEndLeft', 'deleteWordLeft', 'deleteWordStartRight', 'deleteWordEndRight',
  'deleteWordRight', 'deleteWordPartLeft', 'deleteWordPartRight', 'deleteInsideWord', 'editor.action.addSelectionToNextFindMatch',
  'editor.action.transformToUppercase'];
const WORD_COMMANDS = MOVES.filter((id) => id.includes('Word'));
function randomSegmenterCases(seed, count) {
  const out = [];
  for (let i = 0; i < count; i++) {
    const r = rng(seed + 31 * i + 5);
    const pick = (list) => list[Math.floor(r() * list.length)];
    const lines = Array.from({ length: 1 + Math.floor(r() * 3) }, () => Array.from({ length: Math.floor(r() * 8) }, () => pick(SEGMENTED)).join(''));
    const initial = lines.join('\n');
    const steps = [{ do: 'select', selections: randomSelections(r, initial) }];
    for (let k = 0; k < 15; k++) {
      const kind = r();
      if (kind < 0.1) steps.push({ do: 'select', selections: randomSelections(r, initial) });
      else if (kind < 0.15) steps.push({ do: 'type', text: pick(SEGMENTED) });
      else if (kind < 0.35) steps.push({ do: 'action', id: pick(WORD_ACTIONS) });
      else steps.push({ do: 'cmd', id: pick(WORD_COMMANDS), select: r() < 0.3 });
    }
    out.push({
      name: `segmenter ${i}`, initial, steps, wordSegmenterLocales: pick(['ja', ['ja'], ['zh-CN', 'en'], ['th'], 'en', ['xx-invalid-locale!', 'ja'], ['!'], []]),
      ...(r() < 0.3 ? { wordSeparators: pick(['_', '-', '\u3002.']) } : {}),
    });
  }
  return out;
}

module.exports = { cursorCases, randomCursorCases, randomSegmenterCases };
