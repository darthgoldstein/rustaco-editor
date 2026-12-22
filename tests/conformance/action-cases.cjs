// Editor action cases: Monaco's line, caret, indentation, word deletion, multi-cursor, selection anchor and cursor undo
// actions. Each case runs a series of steps in a real editor.
const { LANGUAGES, DEFAULTS, VALUES, COMMON, PIECES, KEYS, mulberry32 } = require('./type-cases.cjs');

const E = 'editor.action.';
const LINE_ACTIONS = ['copyLinesUpAction', 'copyLinesDownAction', 'duplicateSelection', 'moveLinesUpAction',
  'moveLinesDownAction', 'sortLinesAscending', 'sortLinesDescending', 'removeDuplicateLines', 'reverseLines',
  'trimTrailingWhitespace', 'deleteLines', 'indentLines', 'outdentLines', 'insertLineBefore', 'insertLineAfter',
  'joinLines', 'transpose', 'transposeLetters', 'moveCarretLeftAction', 'moveCarretRightAction']
  .map((id) => E + id).concat(['deleteAllLeft', 'deleteAllRight']);
const CASE_ACTIONS = ['Uppercase', 'Lowercase', 'Titlecase', 'Snakecase', 'Camelcase', 'Pascalcase', 'Kebabcase']
  .map((id) => `${E}transformTo${id}`);
const INDENT_ACTIONS = ['reindentlines', 'reindentselectedlines', 'indentationToSpaces', 'indentationToTabs',
  'moveLinesUpAction', 'moveLinesDownAction', 'insertLineBefore', 'insertLineAfter', 'detectIndentation'].map((id) => E + id);
const WORD_ACTIONS = ['deleteWordStartLeft', 'deleteWordEndLeft', 'deleteWordLeft', 'deleteWordStartRight',
  'deleteWordEndRight', 'deleteWordRight', 'deleteWordPartLeft', 'deleteWordPartRight', 'deleteInsideWord'];
const CURSOR_ACTIONS = ['insertCursorAtEndOfEachLineSelected', 'addCursorsToBottom', 'addCursorsToTop', 'focusNextCursor',
  'focusPreviousCursor', 'addSelectionToNextFindMatch', 'addSelectionToPreviousFindMatch', 'moveSelectionToNextFindMatch',
  'moveSelectionToPreviousFindMatch', 'selectHighlights', 'changeAll', 'setSelectionAnchor', 'goToSelectionAnchor',
  'selectFromAnchorToCursor', 'cancelSelectionAnchor'].map((id) => E + id)
  .concat(['cursorUndo', 'cursorUndo', 'cursorRedo', 'expandLineSelection']);
const ALL_ACTIONS = [...LINE_ACTIONS, ...CASE_ACTIONS, ...INDENT_ACTIONS, ...WORD_ACTIONS, ...CURSOR_ACTIONS];
const GROUPS = [LINE_ACTIONS, LINE_ACTIONS, CASE_ACTIONS, INDENT_ACTIONS, INDENT_ACTIONS, WORD_ACTIONS, CURSOR_ACTIONS,
  CURSOR_ACTIONS, ALL_ACTIONS];

const caret = (line, column) => [line, column, line, column];
const act = (id, args) => ({ do: 'action', id: ALL_ACTIONS.includes(E + id) ? E + id : id, args });
const type = (text) => ({ do: 'type', text });
const paste = (text) => ({ do: 'paste', text });
const cmd = (id) => ({ do: id });
const select = (...selections) => ({ do: 'select', selections });
const idle = { do: 'idle' };
// A change of any option makes Monaco's paste indentation listen, once the page has been idle.
const setOptions = (o) => ({ do: 'options', options: o || { renderWhitespace: 'all' } });
const FOUR = { tabSize: 4, indentSize: 4, insertSpaces: true };

const JS_BLOCK = 'function f() {\n    if (a) {\n        b();\n    }\n    c();\n}\n';
// [language, text, selections, steps, options, modelOptions]
const handCases = [
  // Lines.
  ['plaintext', 'a\nb\nc', [caret(2, 1)], [act('copyLinesUpAction'), act('copyLinesDownAction'), cmd('undo'), cmd('undo'), cmd('redo')]],
  ['plaintext', 'a\nb\nc', [[3, 1, 1, 1]], [act('copyLinesDownAction'), act('copyLinesUpAction')]],
  ['plaintext', 'a\n\nc', [caret(2, 1)], [act('copyLinesDownAction'), act('copyLinesUpAction')]],
  ['plaintext', 'abc def', [[1, 6, 1, 2], caret(1, 1)], [act('copyLinesDownAction'), cmd('undo'), act('copyLinesUpAction')]],
  ['plaintext', 'abc\ndef', [[1, 1, 1, 3], caret(2, 2)], [act('duplicateSelection'), act('duplicateSelection')]],
  ['plaintext', '\n\n\n', [caret(2, 1)], [act('moveLinesDownAction'), act('moveLinesUpAction'), cmd('cursorUndo'), cmd('undo'), cmd('undo')]],
  ['plaintext', 'a\n\nb', [caret(2, 1)], [act('moveLinesDownAction'), act('moveLinesUpAction'), act('moveLinesUpAction')]],
  ['plaintext', 'b\na\nC\nÄ\nä\nz\n10\n9', [[1, 1, 8, 2]], [act('sortLinesAscending'), act('sortLinesDescending'), cmd('undo')]],
  ['plaintext', 'b\na\nb\na', [caret(1, 2)], [act('removeDuplicateLines'), act('sortLinesAscending'), cmd('undo'), cmd('undo')]],
  ['plaintext', '', [caret(1, 1)], LINE_ACTIONS.filter((id) => !id.includes('insert') && !id.includes('copy')).map((id) => act(id))],
  ['plaintext', 'a\nb\n', [caret(3, 1)], [act('reverseLines'), cmd('undo'), select([3, 1, 2, 1]), act('reverseLines')]],
  ['plaintext', 'a  \n  \nb\t\n c ', [caret(1, 3), caret(4, 3)], [act('trimTrailingWhitespace', { reason: 'auto-save' }), act('trimTrailingWhitespace')]],
  ['javascript', 'x = `a  \n  b`  \n"c  ', [caret(1, 1)], [act('trimTrailingWhitespace')]],
  ['plaintext', 'a\nb\nc\nd', [caret(1, 2), caret(3, 1), [4, 1, 4, 2]], [act('deleteLines'), cmd('undo')]],
  ['plaintext', 'abc\n  def\n\n\tx', [caret(1, 2)], [act('joinLines'), act('joinLines'), act('joinLines'), act('joinLines')]],
  ['plaintext', 'abc \n  def\n\n\tx\ny', [[1, 2, 2, 3], caret(4, 1)], [act('joinLines'), cmd('undo')]],
  ['plaintext', 'abc\nde', [caret(1, 4), caret(2, 2)], [act('transpose'), act('transposeLetters'), cmd('undo')]],
  ['plaintext', 'abcd\nef', [[1, 1, 1, 2], caret(1, 3), caret(2, 2)], [act('transpose'), cmd('undo'), act('transposeLetters')]],
  ['plaintext', 'a😀b😀', [caret(1, 4)], [act('transpose'), cmd('undo'), act('transposeLetters')]],
  ['plaintext', 'abcdef', [[1, 5, 1, 3]], [act('moveCarretLeftAction'), act('moveCarretLeftAction'), act('moveCarretLeftAction'), act('moveCarretRightAction')]],
  ['plaintext', 'ab\ncd\nef', [caret(1, 2), caret(2, 1), caret(3, 1)], [act('deleteAllLeft'), cmd('undo'), act('deleteAllRight'), act('deleteAllRight')]],
  ['plaintext', 'foo bar foo', [caret(1, 2), caret(1, 3)], [act('transformToUppercase'), type('x'), cmd('undo'), cmd('undo'), cmd('undo')]],
  ['plaintext', 'foo', [caret(1, 4)], [act('transformToUppercase'), type('x'), cmd('undo'), cmd('redo')]],
  ['plaintext', ' . ', [caret(1, 2)], [type('a'), act('transformToUppercase'), select(caret(1, 1)), act('transformToUppercase'), cmd('undo'), cmd('undo')]],
  ['plaintext', "it's the FOO_bar-baz.quxQuux ß ŉ İ ΑΣ'a 'b", [[1, 1, 1, 43]],
    CASE_ACTIONS.flatMap((id) => [act(id), cmd('undo')])],
  ['plaintext', 'parseHTMLString URL_ID x1Y2z\nsecond line', [[1, 1, 2, 12]], CASE_ACTIONS.flatMap((id) => [act(id), cmd('undo')])],
  // Moving lines by the indentation rules.
  ['javascript', JS_BLOCK, [caret(5, 3)], [act('moveLinesUpAction'), act('moveLinesUpAction'), act('moveLinesUpAction'), act('moveLinesDownAction'), act('moveLinesDownAction')]],
  ['javascript', JS_BLOCK, [[2, 1, 5, 1]], [act('moveLinesUpAction'), act('moveLinesDownAction'), act('moveLinesDownAction')]],
  ['javascript', JS_BLOCK, [caret(3, 9)], [act('moveLinesDownAction'), act('moveLinesDownAction'), act('moveLinesDownAction')], { autoIndent: 'brackets' }],
  ['javascript', JS_BLOCK, [caret(3, 9)], [act('insertLineAfter'), act('insertLineBefore'), cmd('undo'), cmd('undo')]],
  ['javascript', 'a();\n        b();\nif (x) {\nc();\n}', [caret(1, 1)], [act('reindentlines'), cmd('undo'), select([3, 1, 5, 1], caret(2, 1)), act('reindentselectedlines')]],
  ['javascript', 'if (x) {\nc();\n}\nd', [[2, 1, 2, 3], [2, 4, 4, 1]], [act('reindentselectedlines'), cmd('undo'), cmd('undo')]],
  ['javascript', '\ta\n\t  b\n    \t', [[1, 1, 2, 3]], [act('indentationToSpaces'), act('indentationToTabs'), type('\n'), cmd('tab')], {}, { tabSize: 4, indentSize: 4, insertSpaces: false }],
  ['plaintext', 'a\n  b\n    c\n  d', [caret(1, 1)], [act('detectIndentation'), cmd('tab')]],
  // Paste. Only languages with indentation rules indent.
  ...[[], [idle], [setOptions()], [idle, setOptions()], [type('q'), setOptions()], [idle, { do: 'language', language: 'bicep' }],
    [idle, { do: 'language', language: 'ruby' }], [paste('p'), setOptions()], [idle, setOptions({ autoIndentOnPaste: false })],
    [idle, setOptions({ autoIndent: 'brackets' })], [idle, setOptions(), setOptions({ autoIndent: 'brackets' })]]
    .map((before) => ['bicep', 'a {\n\n}', [caret(2, 1)], [...before, paste('x1\ny'), cmd('undo'), cmd('undo')], { autoIndentOnPaste: true }]),
  ['javascript', 'function f() {\n\n}', [caret(2, 1)], [paste('if (a) {\nb();\n}'), cmd('undo'), cmd('undo')], { autoIndentOnPaste: true }],
  ['javascript', 'function f() {\n    \n}', [caret(2, 5)], [paste('x'), paste('\n'), paste('  y();\nz();')], { autoIndentOnPaste: true }],
  ['javascript', 'x = `\n\n`', [caret(2, 1)], [paste('a {\nb')], { autoIndentOnPaste: true, autoIndentOnPasteWithinString: false }],
  // Words.
  ['plaintext', 'foo   bar-baz fooBar_baz', [caret(1, 25)], WORD_ACTIONS.slice(0, 3).map((id) => act(id))],
  ['plaintext', 'foo   bar-baz fooBar_baz', [caret(1, 4)], WORD_ACTIONS.slice(3, 6).map((id) => act(id))],
  ['plaintext', 'fooBar_baz QuxQuux', [caret(1, 19)], Array(8).fill(act('deleteWordPartLeft'))],
  ['plaintext', 'fooBar_baz QuxQuux\n x', [caret(1, 1)], Array(8).fill(act('deleteWordPartRight'))],
  ['plaintext', 'foo  bar baz.\n\nq', [caret(1, 7)], [act('deleteInsideWord'), cmd('undo'), act('deleteInsideWord', { onlyWord: true }), act('deleteInsideWord'), act('deleteInsideWord'), act('deleteInsideWord'), act('deleteInsideWord'), act('deleteInsideWord')]],
  ['javascript', 'f', [caret(1, 2)], [type('('), act('deleteWordLeft'), type('('), type('"'), act('deleteWordPartLeft'), act('deleteWordStartLeft')]],
  // Several cursors.
  ['plaintext', 'foo Foo foobar foo\nfoo', [caret(1, 2)], [...Array(6).fill(act('addSelectionToNextFindMatch')), cmd('cursorUndo'), cmd('cursorUndo'), type('x')]],
  ['plaintext', 'foo Foo foobar foo\nfoo', [[1, 1, 1, 4]], [...Array(6).fill(act('addSelectionToNextFindMatch')), type('x')]],
  ['plaintext', 'foo Foo foobar foo\nfoo', [[1, 1, 1, 4]], Array(5).fill(act('addSelectionToPreviousFindMatch')), { selectedTextMatchMode: 'caseSensitive' }],
  ['plaintext', 'foo Foo foobar foo\nfoo', [[1, 5, 1, 8]], [act('moveSelectionToNextFindMatch'), act('moveSelectionToNextFindMatch'), act('moveSelectionToPreviousFindMatch'), act('addSelectionToNextFindMatch'), act('moveSelectionToNextFindMatch')]],
  ['plaintext', 'foo bar\nbar foo', [caret(1, 2), caret(2, 2)], [act('addSelectionToNextFindMatch'), act('addSelectionToNextFindMatch')]],
  ['plaintext', 'foo Foo foobar foo\nfoo', [caret(1, 17)], [act('selectHighlights'), type('q'), cmd('undo'), act('changeAll'), type('z')]],
  ['plaintext', 'foo Foo\nfoo', [[1, 1, 1, 4]], [act('selectHighlights'), type('q')]],
  ['plaintext', 'abc\nde\nfghi', [[1, 2, 3, 3]], [act('insertCursorAtEndOfEachLineSelected'), act('focusNextCursor'), act('focusPreviousCursor'), act('focusPreviousCursor'), type('x')]],
  ['plaintext', 'abc\nde\nfghi', [[2, 1, 2, 2]], [act('addCursorsToBottom'), cmd('cursorUndo'), act('addCursorsToTop'), cmd('cursorUndo'), cmd('cursorRedo')]],
  ['plaintext', 'abc\nde\nfghi', [caret(2, 2)], [act('setSelectionAnchor'), select(caret(3, 3)), act('goToSelectionAnchor'), select(caret(1, 1)), type('xy\n'), act('selectFromAnchorToCursor'), act('goToSelectionAnchor')]],
  ['plaintext', 'abc\nde\nfghi', [caret(2, 2)], [act('expandLineSelection'), act('expandLineSelection'), act('expandLineSelection'), act('expandLineSelection')]],
  ['plaintext', 'foo foo\nfoo', [caret(1, 1)], ALL_ACTIONS.map((id) => act(id)), { readOnly: true }],
];

// `pasting` cases have the paste indentation on, in languages with indentation rules.
function randomCases(seed, count, pasting = false) {
  const rnd = mulberry32(seed);
  const pick = (list) => list[Math.floor(rnd() * list.length)];
  const words = ['foo', 'Foo', 'fooBar', 'foo_bar', 'FOO', "it's", 'ß', 'éa', 'x1', 'HTMLText', '😀', '\u00a0', '.', '-', '   ', 'İ'];
  const cases = [];
  for (let i = 0; i < count; i++) {
    const kind = rnd();
    const language = pasting ? pick(['bicep', 'elixir', 'proto', 'ruby', 'typespec']) : kind < 0.35 ? 'javascript' : kind < 0.5 ? 'plaintext' : pick(LANGUAGES);
    const own = PIECES[language] || (rnd() < 0.5 ? PIECES.javascript : []);
    const pieces = rnd() < 0.4 ? words : [...COMMON, ...own, ...own, ...own, ...words];
    const options = { ...DEFAULTS };
    if (rnd() < 0.3) for (const key of Object.keys(VALUES)) if (rnd() < 0.3) options[key] = pick(VALUES[key]);
    if (pasting || rnd() < 0.3) options.autoIndentOnPaste = true;
    if (rnd() < 0.1) options.autoIndentOnPasteWithinString = false;
    if (rnd() < 0.2) options.selectedTextMatchMode = pick(['findOptions', 'caseSensitive', 'caseInsensitive']);
    const eol = rnd() < 0.15 ? '\r\n' : '\n';
    const lines = [];
    const lineCount = 1 + Math.floor(rnd() * 9);
    for (let l = 0; l < lineCount; l++) {
      if (l && rnd() < 0.2) {
        lines.push(pick(lines));
        continue;
      }
      let line = pick(['', '', '', '  ', '   ', '\t', '    ', '\t\t', '        ', ' \t']);
      const n = Math.floor(rnd() * 4);
      for (let k = 0; k < n; k++) line += pick(pieces) + (rnd() < 0.3 ? ' ' : '');
      lines.push(line);
    }
    const randomSelections = () => {
      const carets = rnd() < 0.5 ? 1 : 1 + Math.floor(rnd() * 4);
      return Array.from({ length: carets }, () => {
        const line = 1 + Math.floor(rnd() * lineCount);
        const column = (l) => (rnd() < 0.25 ? 1 : 1 + Math.floor(rnd() * (lines[l - 1].length + 1)));
        const start = column(line);
        const k = rnd();
        if (k < 0.45) return caret(line, start);
        const last = k < 0.7 ? line : Math.max(1, Math.min(lineCount, line + Math.floor(rnd() * 5) - 2));
        return [line, start, last, column(last)];
      });
    };
    const group = pick(GROUPS);
    const steps = pasting ? [idle, setOptions()] : [];

    const stepCount = 1 + Math.floor(rnd() * 7);
    for (let k = 0; k < stepCount; k++) {
      const r = pasting && rnd() < 0.5 ? 0.75 : rnd();
      if (r < 0.68) {
        const id = pick(rnd() < 0.15 ? ALL_ACTIONS : group);
        const args = id === 'deleteInsideWord' && rnd() < 0.4 ? { onlyWord: true }
          : id.endsWith('trimTrailingWhitespace') && rnd() < 0.5 ? { reason: 'auto-save' } : undefined;
        steps.push(act(id, args));
      } else if (r < 0.74) steps.push(type(pick(KEYS)));
      else if (r < 0.78) steps.push(paste(Array.from({ length: 1 + Math.floor(rnd() * 4) }, () => pick(['', '  ', '\t']) + pick(pieces)).join('\n') || 'x'));
      else if (r < 0.84) steps.push(select(...randomSelections()));
      else if (r < 0.87) steps.push(cmd(pick(['cursorLeft', 'cursorRight', 'cursorDown', 'cursorEnd'])));
      else if (r < 0.95) steps.push(cmd('undo'));
      else steps.push(cmd('redo'));
    }
    cases.push({
      name: `${pasting ? 'paste' : 'random'} ${i}`, language, options, initial: lines.join(eol), selections: randomSelections(), steps,
      modelOptions: rnd() < 0.7 ? FOUR
        : { tabSize: pick([2, 3, 4, 8]), indentSize: pick([2, 4]), insertSpaces: rnd() < 0.5 },
    });
  }
  return cases;
}

const cases = [
  ...handCases.map(([language, initial, selections, steps, options, modelOptions], i) => ({
    name: `hand ${i}`, language, options: { ...DEFAULTS, ...(options || {}) }, initial, selections, steps,
    modelOptions: modelOptions || FOUR,
  })),
  // The marks of the other occurrences of the selection, whose updates wait for 300 ms.
  ...handCases.filter((c) => c[1].includes('foo')).map(([language, initial, selections, steps, options], i) => ({
    name: `highlight ${i}`, language, options: { ...DEFAULTS, ...(options || {}) }, initial, selections, modelOptions: FOUR,
    steps: [select([1, 1, 1, 4]), ...steps.slice(0, 6)], highlights: true,
  })),
  ...randomCases(Number(process.env.ACTION_SEED || 20250117), Number(process.env.ACTION_COUNT || 1500)),
  ...randomCases(Number(process.env.ACTION_SEED || 20250117) + 1, Number(process.env.ACTION_COUNT || 1500) / 5, true),
];
// `cursorUndo` and `cursorRedo` are actions, not cursor commands of the core.
for (const c of cases) c.steps = c.steps.map((s) => (/^cursor(Undo|Redo)$/.test(s.do) ? act(s.do) : s));

module.exports = { cases, LANGUAGES };
