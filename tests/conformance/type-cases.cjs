// Typing cases: keystrokes, Tab, Shift+Tab, deletes, moves and undo in many languages and with every setting of the
// typing options. Hand-written ones, plus a seeded random set (the same generator on every run).

const LANGUAGES = ['javascript', 'typescript', 'python', 'html', 'css', 'scss', 'json', 'markdown', 'mdx', 'xml', 'lua',
  'ruby', 'go', 'java', 'csharp', 'cpp', 'php', 'yaml', 'sql', 'shell', 'rust', 'plaintext', 'bicep', 'elixir',
  'graphql', 'twig', 'dart', 'pascal', 'sb', 'st', 'vb', 'm3', 'cameligo', 'julia', 'razor', 'handlebars',
  'freemarker2', 'powershell', 'r', 'proto', 'coffeescript', 'systemverilog', 'typespec', 'kotlin', 'swift', 'liquid'];

const DEFAULTS = {
  autoIndent: 'full', autoClosingBrackets: 'languageDefined', autoClosingComments: 'languageDefined',
  autoClosingQuotes: 'languageDefined', autoClosingDelete: 'auto', autoClosingOvertype: 'auto',
  autoSurround: 'languageDefined', useTabStops: true,
};
const CLOSE = ['always', 'languageDefined', 'languageDefined', 'languageDefined', 'beforeWhitespace', 'never'];
const EDIT = ['always', 'auto', 'auto', 'auto', 'never'];
const VALUES = {
  autoIndent: ['none', 'keep', 'brackets', 'advanced', 'full', 'full', 'full', 'full'],
  autoClosingBrackets: CLOSE, autoClosingComments: CLOSE, autoClosingQuotes: CLOSE,
  autoClosingDelete: EDIT, autoClosingOvertype: EDIT,
  autoSurround: ['languageDefined', 'languageDefined', 'quotes', 'brackets', 'never'],
  useTabStops: [true, true, true, false],
};

const caret = (line, column) => [line, column, line, column];
const t = (text) => ({ do: 'type', text });
const keys = (text) => [...text].map(t);
const cmd = (id) => ({ do: id });

// [language, initial, selections, steps, options]
const handCases = [
  ['javascript', '', [caret(1, 1)], [...keys('f(a[1])'), cmd('undo'), cmd('undo'), cmd('redo')]],
  ['javascript', '', [caret(1, 1)], [...keys("x = 'a'"), ...keys('"'), cmd('deleteLeft')]],
  ['javascript', '', [caret(1, 1)], [t('('), cmd('cursorLeft'), cmd('cursorRight'), t(')')]],
  ['javascript', '', [caret(1, 1)], [t('('), t('a'), t(')'), cmd('undo')]],
  ['javascript', '', [caret(1, 1)], [t('('), cmd('deleteLeft')]],
  ['javascript', '', [caret(1, 1)], [t('f("a", [1, 2]) {\nx\n}')]],
  ['javascript', '', [caret(1, 1)], [t('/'), t('*'), t('*'), cmd('undo')]],
  ['javascript', '', [caret(1, 1)], [...keys('/** a */ (')]],
  ['javascript', 'a )', [caret(1, 2)], [t('(')]],
  ['javascript', 'a )', [caret(1, 2)], [t('(')], { autoClosingBrackets: 'always' }],
  ['javascript', 'function f() {\n    if (x) {\n        a\n        ', [caret(4, 9)], [t('}')]],
  ['javascript', 'function f() {\n    if (x) {\n        a\n        ', [caret(4, 9)], [t('}'), t('\n'), t('}')], { autoIndent: 'advanced' }],
  ['javascript', 'if (x)\n    ', [caret(2, 5)], [t('{')]],
  ['javascript', 'if (x)\n    ', [caret(2, 5)], [t('{'), cmd('undo')], { autoClosingBrackets: 'never' }],
  ['javascript', 'abc def', [[1, 1, 1, 4]], [t('('), t('"'), cmd('undo')]],
  ['javascript', 'abc def', [[1, 4, 1, 1], [1, 8, 1, 5]], [t('`'), t('{')]],
  ['javascript', "'a'", [[1, 1, 1, 2]], [t('"')]],
  ['javascript', 'a\nb', [caret(1, 2), caret(2, 2)], [t('('), t('x'), t(')'), t('['), cmd('deleteLeft')]],
  ['javascript', '"\\"', [caret(1, 4)], [t('"')], { autoClosingOvertype: 'always' }],
  ['javascript', 'switch (x) {\n    case 1:\n        a\n        ', [caret(4, 9)], keys('default:')],
  ['javascript', '/**\n * a\n */', [[1, 1, 3, 4]], [cmd('tab'), cmd('outdent'), cmd('outdent')]],
  ['javascript', 'x = [\n  `a`,\n', [caret(3, 1)], [cmd('tab'), cmd('tab'), cmd('outdent')]],
  ['javascript', 'if (a) {\n\n', [caret(2, 1)], [cmd('tab')]],
  ['javascript', 'a // it', [caret(1, 8)], [t("'"), t('('), t('"')]],
  ['typescript', 'a: ', [caret(1, 4)], keys('Array<{ a: "b" }>')],
  ['html', '', [caret(1, 1)], keys('<div class="a">')],
  ['html', '<script>\nif (a) {\n  \n</script>', [caret(3, 3)], [t('}'), t('('), t("'")]],
  ['html', '<style>\na {\n  \n</style>', [caret(3, 3)], [t('}'), t('[')]],
  ['json', '{"a": [1, "b"]}', [caret(1, 12)], [t('"'), t('['), t('{')]],
  ['json', '{\n  "a": [\n    1\n    ', [caret(4, 5)], [t(']'), t(','), t('"')]],
  ['plaintext', '', [caret(1, 1)], keys('(["a\'')],
  ['plaintext', '{\n    ', [caret(2, 5)], [t('}')]],
  ['python', '', [caret(1, 1)], keys('f("""a""")')],
  ['ruby', 'def x\n  y\n  en', [caret(3, 5)], [t('d')]],
  ['lua', 'if x then\n  y\n  en', [caret(3, 5)], [t('d')]],
  ['pascal', 'begin\n  a\n  en', [caret(3, 5)], [t('d')]],
  ['sb', 'If x\n  y\n  EndI', [caret(3, 7)], [t('f')]],
  ['bicep', '', [caret(1, 1)], [...keys("'''"), cmd('undo'), cmd('undo')]],
  ['m3', '', [caret(1, 1)], [...keys('(*'), cmd('undo'), cmd('undo')]],
  ['cameligo', '', [caret(1, 1)], [...keys('(* a'), cmd('undo')]],
  ['graphql', '', [caret(1, 1)], keys('"""a')],
  ['dart', '', [caret(1, 1)], keys('/** a')],
  ['st', '', [caret(1, 1)], [...keys('var_input'), cmd('undo')]],
  ['twig', '', [caret(1, 1)], [...keys('{# a'), ...keys('{% x')]],
  ['mdx', '', [caret(1, 1)], keys('**a**')],
  ['elixir', '', [caret(1, 1)], keys('"""a')],
  ['systemverilog', 'module a;\nbegin\n  x\n  en', [caret(4, 5)], [t('d')]],
  ['javascript', 'e\u0301\ud83d\ude00', [caret(1, 5)], [t('e\u0301(\ud83d\ude00')]],
];

const COMMON = ['', '  ', '\t', 'a', 'x = 1', 'if (x) {', '}', '{', '(', ')', '[', ']', ':', '"', "'", '`', '<', '>', "'s'",
  '"s ("', '"s', ', ', ';', '\\', 'begin', 'end', '/*', '*/', '// c (', '# d {'];
const PIECES = {
  javascript: ['/**', ' * x', ' */', 'case 1:', 'else', 'if (a)', 'for (;;)', '`${a', '/re(/', '=> {'],
  html: ['<div>', '</div>', '<script>', '</script>', '<style>', '</style>', '<!--', '-->', '<a b="'],
  python: ['def f():', '"""', 'else:', 'elif x:', 'class A:'],
  ruby: ['def x', 'if x', 'else', 'when 1', 'do |x|'],
  lua: ['function f()', 'then', 'else', 'do', '--[['],
  css: ['a {', 'color: red;', '@media x {', '#id'],
  json: ['"a": ', '[1, 2', '{"k":', 'null', '// c'],
  php: ['<?php', '?>', '$a = ', 'function f() {', '/**'],
  markdown: ['# h', '- a', '```js', '```json', '```', '*b*', '[a](b)'],
  pascal: ['begin', 'end', 'if x then', '(*', '*)'],
  sb: ['If x', 'EndIf', 'While y', 'EndWhile', 'Sub f', 'EndSub'],
  vb: ['If x Then', 'End If', 'Class A', 'End Class', 'Sub f', 'End Sub'],
  st: ['var_input', 'end_var', 'if x then', 'end_if', 'case', 'end_case', '(*'],
  systemverilog: ['module a;', 'endmodule', 'begin', 'case (x)', 'endcase', 'function f;', 'endfunction'],
  bicep: ["'''", '${a'],
  razor: ['@{', '<div>', '@if (x) {', '</div>'],
  julia: ['function f()', 'for i in', 'end', '"""'],
  shell: ['if x; then', 'fi', 'done', '$(', '${a'],
  xml: ['<a>', '</a>', '<![CDATA[', ']]>', '<!--', '<a b="'],
  freemarker2: ['<#if x>', '</#if>', '<#--', '${a'],
};
const KEYS = ['(', ')', '[', ']', '{', '}', '"', "'", '`', '<', '>', '*', '/', '#', '%', ':', ';', ',', ' ', 'a', 'b', 'd',
  'f', 'e', 'n', '1', '\n', '\n', '\\', '$', '-', '='];

function mulberry32(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let v = a;
    v = Math.imul(v ^ (v >>> 15), v | 1);
    v ^= v + Math.imul(v ^ (v >>> 7), v | 61);
    return ((v ^ (v >>> 14)) >>> 0) / 4294967296;
  };
}

function randomCases(seed, count) {
  const rnd = mulberry32(seed);
  const pick = (list) => list[Math.floor(rnd() * list.length)];
  const cases = [];
  for (let i = 0; i < count; i++) {
    const language = rnd() < 0.3 ? 'javascript' : pick(LANGUAGES);
    const own = PIECES[language] || (rnd() < 0.5 ? PIECES.javascript : []);
    const pieces = [...COMMON, ...own, ...own, ...own];
    const options = { ...DEFAULTS };
    if (rnd() < 0.6) {
      for (const key of Object.keys(VALUES)) if (rnd() < 0.5) options[key] = pick(VALUES[key]);
    }
    const lineCount = 1 + Math.floor(rnd() * 6);
    const lines = [];
    for (let l = 0; l < lineCount; l++) {
      let line = pick(['', '', ' ', '  ', '   ', '\t', '    ', '\t\t', '        ']);
      const n = Math.floor(rnd() * 4);
      for (let k = 0; k < n; k++) line += pick(pieces);
      lines.push(line);
    }
    const randomSelections = () => {
      const selections = [];
      const used = new Set();
      const carets = rnd() < 0.25 ? 2 : 1;
      for (let k = 0; k < carets; k++) {
        const line = 1 + Math.floor(rnd() * lineCount);
        if (used.has(line)) continue;
        used.add(line);
        const len = lines[line - 1].length;
        const col = rnd() < 0.5 ? len + 1 : 1 + Math.floor(rnd() * (len + 1));
        const kind = rnd();
        if (kind < 0.2 && len > 0) {
          const other = 1 + Math.floor(rnd() * (len + 1));
          selections.push([line, col, line, other]);
        } else if (kind < 0.27 && carets === 1) {
          const last = 1 + Math.floor(rnd() * lineCount);
          selections.push([line, col, last, 1 + Math.floor(rnd() * (lines[last - 1].length + 1))]);
        } else {
          selections.push(caret(line, col));
        }
      }
      return selections;
    };
    const steps = [];
    const stepCount = 1 + Math.floor(rnd() * 8);
    for (let k = 0; k < stepCount; k++) {
      const kind = rnd();
      if (kind < 0.62) steps.push(t(pick(KEYS)));
      else if (kind < 0.68) steps.push(t(pick(own.length ? own : COMMON) || 'x'));
      else if (kind < 0.71) steps.push(t(pick(KEYS) + pick(pieces) + pick(KEYS)));
      else if (kind < 0.8) steps.push(cmd('deleteLeft'));
      else if (kind < 0.86) steps.push(cmd('tab'));
      else if (kind < 0.89) steps.push(cmd('outdent'));
      else if (kind < 0.93) steps.push(cmd(pick(['cursorLeft', 'cursorRight', 'cursorEnd'])));
      else if (kind < 0.97) steps.push(cmd('undo'));
      else steps.push(cmd('redo'));
    }
    cases.push({
      name: `random ${i}`, language, options, initial: lines.join('\n'), selections: randomSelections(), steps,
      modelOptions: rnd() < 0.75 ? { tabSize: 4, indentSize: 4, insertSpaces: true }
        : { tabSize: pick([2, 4, 8]), indentSize: pick([2, 4]), insertSpaces: rnd() < 0.5 },
    });
  }
  return cases;
}

// Input-method steps. A composition types its text over the text it typed before.
const start = { do: 'compositionStart' };
const end = { do: 'compositionEnd' };
const compose = (text, previous = 0, next = 0, delta = 0) => ({
  do: 'compositionType', text, replacePrevCharCnt: previous, replaceNextCharCnt: next, positionDelta: delta,
});
const composed = (...texts) => [
  start, ...texts.map((text, i) => (i && texts[i - 1] ? compose(text, texts[i - 1].length) : t(text))), end,
];

const compositionCases = [
  ['javascript', '', [caret(1, 1)], [...composed('n', 'ni', '\u4f60'), ...composed('\u597d'), cmd('undo'), cmd('undo'), cmd('redo')]],
  ['javascript', '', [caret(1, 1)], [...composed('('), t('a'), ...composed(')'), cmd('undo'), cmd('undo')]],
  ['javascript', '', [caret(1, 1)], [...composed('"', '"'), ...composed('"'), cmd('deleteLeft')]],
  ['javascript', 'abc def', [[1, 1, 1, 4]], [...composed('('), t('x'), cmd('undo'), cmd('undo')]],
  ['javascript', 'abc def', [[1, 1, 1, 4], [1, 8, 1, 5]], composed('`', '"')],
  ['javascript', "'a' '", [[1, 1, 1, 2]], composed('"')],
  ['javascript', 'a   b', [[1, 2, 1, 5]], composed('"')],
  ['javascript', 'ab\ncd', [[1, 1, 2, 2]], composed('(')],
  ['javascript', 'ab\ncd', [caret(1, 3), caret(2, 3)], [...composed('['), ...composed(']')]],
  ['javascript', 'if (a) {\n    ', [caret(2, 5)], [...composed('}'), t('\n')]],
  ['javascript', 'abcdef', [caret(1, 4)], [compose('X', 2, 1, -1), compose('', 0, 0, 2), compose('', 0, 0, -9), compose('', 1, 0, 0), compose('Y', 9, 9, 0)]],
  ['javascript', 'abcdef', [[1, 2, 1, 4]], [compose('X', 1), { do: 'replacePreviousChar', text: 'Y', replaceCharCnt: 1 }]],
  ['javascript', 'x', [caret(1, 2)], [start, t('('), t('{'), t('\n'), t('}'), end, t('(')]],
  ['javascript', 'x', [caret(1, 2)], [start, t('('), { ...end, source: 'api' }, end, t('(')]],
  ['javascript', '/', [caret(1, 2)], [...composed('*'), t('a')]],
  ['pascal', 'begi', [caret(1, 5)], composed('n')],
];

/** Random typing cases with compositions between their steps. */
function randomCompositionCases(seed, count) {
  const rnd = mulberry32(seed + 77);
  const pick = (list) => list[Math.floor(rnd() * list.length)];
  return randomCases(seed + 77, count).map((c, i) => {
    const steps = [];
    for (const step of c.steps) {
      const kind = rnd();
      if (kind < 0.35) {
        const texts = [];
        while (rnd() < 0.4) texts.push(pick(['a', 'ab', '\u304b', '\u4f60\u597d', '`', '\u00b4', '']));
        texts.push(rnd() < 0.8 ? pick(KEYS) : pick(['\u4f60', '\u00e9', 'ab', '']));
        const steps2 = composed(...texts);
        if (rnd() < 0.1) steps2.splice(1 + Math.floor(rnd() * (steps2.length - 1)), 0, cmd(pick(['cursorLeft', 'cursorRight', 'deleteLeft', 'undo'])));
        if (rnd() < 0.05) steps2.pop();
        if (rnd() < 0.05) steps2[steps2.length - 1] = { ...end, source: 'api' };
        steps.push(...steps2);
        if (rnd() < 0.4) continue;
      } else if (kind < 0.4) {
        steps.push(compose(pick(['', 'x', '(', 'ab']), Math.floor(rnd() * 4), Math.floor(rnd() * 3), Math.floor(rnd() * 5) - 2));
      }
      steps.push(step);
    }
    return { ...c, name: `composition ${i}`, steps };
  });
}

const cases = [
  ...[...handCases, ...compositionCases].map(([language, initial, selections, steps, options], i) => ({
    name: `hand ${i}`, language, options: { ...DEFAULTS, ...(options || {}) }, initial, selections, steps,
    modelOptions: { tabSize: 4, indentSize: 4, insertSpaces: true },
  })),
  ...randomCases(Number(process.env.TYPE_SEED || 20250117), Number(process.env.TYPE_COUNT || 600)),
  ...randomCompositionCases(Number(process.env.TYPE_SEED || 20250117), Number(process.env.TYPE_COUNT || 600)),
];

module.exports = { cases, LANGUAGES, DEFAULTS, VALUES, COMMON, PIECES, KEYS, mulberry32 };
