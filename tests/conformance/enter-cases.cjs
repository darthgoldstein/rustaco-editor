// Enter cases: hand-written ones for the enter rules, indentation rules and bracket behaviour of several
// languages, plus a seeded random set (the same generator on every run).

const LANGUAGES = ['javascript', 'typescript', 'python', 'html', 'css', 'json', 'markdown', 'xml', 'lua', 'ruby',
  'go', 'java', 'csharp', 'cpp', 'php', 'yaml', 'sql', 'shell', 'rust', 'plaintext'];
const LEVELS = ['keep', 'brackets', 'advanced', 'full'];

const handCases = [
  ['javascript', 'full', 'function f() {\n  return 1;\n}', [[1, 15, 1, 15]]],
  ['javascript', 'full', 'if (x) {', [[1, 10, 1, 10]]],
  ['javascript', 'full', 'if (x) {}', [[1, 9, 1, 9]]],
  ['javascript', 'brackets', '  foo(', [[1, 7, 1, 7]]],
  ['javascript', 'advanced', '/**', [[1, 4, 1, 4]]],
  ['javascript', 'advanced', '/** x */', [[1, 5, 1, 5]]],
  ['javascript', 'full', '/**\n * a\n */', [[1, 4, 1, 4]]],
  ['javascript', 'full', '\tconst a = [\n\t\t1,', [[2, 4, 2, 4]]],
  ['javascript', 'full', 'x = "a (b"', [[1, 8, 1, 8]]],
  ['javascript', 'full', 'a // {', [[1, 8, 1, 8]]],
  ['python', 'full', 'def f():', [[1, 9, 1, 9]]],
  ['python', 'full', 'if a:\n    b = 1\n    c = 2', [[3, 10, 3, 10]]],
  ['python', 'full', 'x = 1', [[1, 3, 1, 3]]],
  ['html', 'full', '<div>', [[1, 6, 1, 6]]],
  ['html', 'full', '<div></div>', [[1, 6, 1, 6]]],
  ['html', 'advanced', '<!-- note', [[1, 9, 1, 9]]],
  ['ruby', 'full', 'def x', [[1, 6, 1, 6]]],
  ['ruby', 'full', 'if x\n  y\nend', [[2, 2, 2, 2]]],
  ['lua', 'full', 'function f()', [[1, 12, 1, 12]]],
  ['markdown', 'full', '- item', [[1, 7, 1, 7]]],
  ['yaml', 'full', 'key:', [[1, 5, 1, 5]]],
  ['css', 'full', 'a {', [[1, 4, 1, 4]]],
  ['css', 'full', 'a { color: red; }', [[1, 10, 1, 10]]],
  ['go', 'full', 'func f() {', [[1, 11, 1, 11]]],
  ['rust', 'full', 'fn f() {', [[1, 9, 1, 9]]],
  ['java', 'full', 'class A {', [[1, 10, 1, 10]]],
  ['plaintext', 'full', '    abc', [[1, 8, 1, 8]]],
  ['plaintext', 'keep', '  x', [[1, 2, 1, 2]]],
  ['plaintext', 'none', '  x', [[1, 2, 1, 2]]],
  ['javascript', 'full', 'a {', [[1, 3, 1, 4]]],
  ['javascript', 'full', 'foo {\n}', [[2, 1, 2, 1]]],
  ['javascript', 'full', 'x {\n    y\n}', [[1, 5, 3, 1]]],
];

const PIECES = ['', '  ', '\t', 'if (x) {', '}', '{', '(', ')', '[', ']', 'begin', 'end', 'def f():', ':', '/**',
  ' * x', ' */', '// c', "'s'", '"s (', '<div>', '</div>', 'x = 1', 'do', 'then', 'else:', 'case 1:', 'fn() {',
  '  return x;', '/*', '*/', '<!--', '-->', 'x: ', '- item', '# head', '*', 'a', 'function f() {', 'class A {',
  'end)', '(a, b) => {', '<span>', '  }', 'when x do', '  "string {"', '  // a ('];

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
  const pick = (list) => list[Math.floor(rnd() * list.length)];
  const cases = [];
  for (let i = 0; i < count; i++) {
    const language = pick(LANGUAGES);
    const autoIndent = pick(LEVELS);
    const lineCount = 1 + Math.floor(rnd() * 5);
    const lines = [];
    for (let l = 0; l < lineCount; l++) {
      const indent = pick(['', '', ' ', '  ', '\t', '    ', '\t\t']);
      lines.push(indent + pick(PIECES) + (rnd() < 0.4 ? pick(PIECES) : ''));
    }
    const initial = lines.join('\n');
    const selections = [];
    const caretCount = rnd() < 0.2 ? 2 : 1;
    const used = new Set();
    for (let k = 0; k < caretCount; k++) {
      const line = 1 + Math.floor(rnd() * lineCount);
      if (used.has(line)) continue;
      used.add(line);
      const len = lines[line - 1].length;
      const col = 1 + Math.floor(rnd() * (len + 1));
      if (rnd() < 0.15 && len > 0) {
        selections.push([line, col, line, Math.min(len + 1, col + 1 + Math.floor(rnd() * 3))]);
      } else {
        selections.push([line, col, line, col]);
      }
    }
    cases.push({ name: `random ${i}`, language, autoIndent, initial, selections, text: '\n' });
  }
  return cases;
}

const cases = [
  ...handCases.map(([language, autoIndent, initial, selections], i) => ({
    name: `hand ${i} ${language} ${autoIndent}`, language, autoIndent, initial, selections, text: '\n',
  })),
  ...randomCases(20240901, Number(process.env.ENTER_COUNT || 300)),
];

module.exports = { cases, LANGUAGES };
