// Model token cases: a text in a language, then steps that change it. Lines are 1-based, columns are 1-based.
const modelTokenCases = [
  {
    name: 'html embedded script and style, then edited across lines',
    language: 'html',
    text: '<div>\n<script>\nvar x = 1;\n</script>\n<style>\np { color: red; }\n</style>\n</div>',
    steps: [
      { type: 'edit', range: [2, 9, 2, 9], text: '"' },
      { type: 'edit', range: [3, 1, 3, 1], text: '/* ' },
      { type: 'setValue', text: '<script>\nlet s = `a\nb`;\n</script>\n<p>' },
      { type: 'setLanguage', language: 'javascript' },
      { type: 'edit', range: [1, 1, 1, 1], text: '// hi\n' },
      { type: 'setLanguage', language: 'plaintext' },
    ],
  },
  {
    name: 'javascript block comment opened on line one, closed later',
    language: 'javascript',
    text: 'const a = 1;\nconst b = "two";\n/* not yet\nclosed\n*/ const c = 3;',
    steps: [
      { type: 'edit', range: [1, 1, 1, 1], text: '/* ' },
      { type: 'edit', range: [1, 4, 1, 4], text: '*/' },
      { type: 'edit', range: [3, 1, 3, 1], text: '\n' },
      { type: 'edit', range: [1, 1, 5, 1], text: '' },
    ],
  },
  {
    name: 'markdown with a fenced block whose language is named in the fence',
    language: 'markdown',
    text: '# Title\n\n```js\nconst x = 1;\n```\n\nText `code` here.',
    steps: [
      { type: 'edit', range: [3, 4, 3, 6], text: 'css' },
      { type: 'edit', range: [4, 1, 4, 1], text: 'color: red;\n' },
      { type: 'setLanguage', language: 'html' },
      { type: 'setLanguage', language: 'markdown' },
    ],
  },
  {
    name: 'python triple-quoted string spanning lines',
    language: 'python',
    text: 'def f():\n    """doc\n    more"""\n    return 1\n',
    steps: [
      { type: 'edit', range: [2, 8, 2, 8], text: '"' },
      { type: 'edit', range: [3, 1, 3, 1], text: '# ' },
      { type: 'edit', range: [1, 1, 5, 1], text: '' },
    ],
  },
  {
    name: 'unknown language gives null tokens, then a real one',
    language: 'no-such-language',
    text: 'abc\ndef',
    steps: [
      { type: 'setLanguage', language: 'json' },
      { type: 'edit', range: [1, 1, 1, 1], text: '{"a": [1, true]}\n' },
    ],
  },
  {
    name: 'empty model, typed into',
    language: 'typescript',
    text: '',
    steps: [
      { type: 'edit', range: [1, 1, 1, 1], text: 'function f(a: string) {' },
      { type: 'edit', range: [1, 25, 1, 25], text: ' return `x${a}`; }' },
      { type: 'setValue', text: '' },
      { type: 'edit', range: [1, 1, 1, 1], text: 'class A {}' },
    ],
  },
];

module.exports = { modelTokenCases };
