// Theme conformance runner: defineTheme, setTheme, colorize, colorizeModelLine, colorizeElement, the encoded
// line tokens of models, the token CSS and the drawn token spans, Monaco against Rustaco. The same steps run
// in both pages, in the same order, because the theme is global and the JSON tokenizer arrives with the first
// JSON model.
//
//   node tests/conformance/theme-run.cjs
//
// Requires scripts/build-wasm.sh (web/pkg) and the monaco-editor devDependency.
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8775);

// The steps, as a function of the page's `monaco` and `encodedTokens`. Each result is compared as JSON.
const steps = async () => {
  await window.ready;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const results = [];
  const record = (name, value) => results.push([name, value]);
  const attempt = async (name, run) => {
    try {
      record(name, { value: await run() });
    } catch (e) {
      record(name, { threw: String(e && e.message !== undefined ? e.message : e) });
    }
  };
  const colorize = (name, text, language, options) =>
    attempt(name, () => monaco.editor.colorize(text, language, options));

  // Monaco loads a language's tokenizer asynchronously; the first calls start the load.
  for (let round = 0; round < 3; round++) {
    for (const id of ['javascript', 'html', 'rust', 'python', 'css']) {
      monaco.editor.tokenize('warm up\n', id);
    }
    await sleep(300);
  }

  // Before any JSON model there is no JSON tokenizer.
  await colorize('colorize json before a json model', '{"a": 1, "b": [true, null]}', 'json', {});
  await colorize('colorize javascript', 'const x = 1; // hi\n\tlet s = "a b";', 'javascript', { tabSize: 4 });
  await colorize('colorize javascript tabSize 2', '\tx\n  \ty', 'javascript', { tabSize: 2 });
  await colorize('colorize javascript tabSize 0', '\tx', 'javascript', { tabSize: 0 });
  await colorize('colorize rust', 'fn main() { let x: i32 = 42; }', 'rust', {});
  await colorize('colorize python', 'def f(x):\n    return x + 1 # one', 'python', {});
  await colorize('colorize html', '<p class="a">hi<script>const x = 1;</' + 'script></p>', 'html', {});
  await colorize('colorize plaintext', 'just some text\nsecond line', 'plaintext', {});
  await colorize('colorize unknown language', 'just some text', 'no-such-language', {});
  await colorize('colorize empty', '', 'javascript', {});
  await colorize('colorize bom and crlf', '﻿const x = 1;\r\nconst y = 2;\rconst z = 3;\n', 'javascript', {});
  await colorize('colorize escapes', 'a < b && c > d "e" \'f\'', 'plaintext', {});
  await colorize('colorize nul and separators', 'a\u0000b\ufeffc\u2028d\u2029e\u0085f', 'plaintext', {});
  await colorize('colorize rtl', '  אבג abc אבג', 'plaintext', {});
  await colorize('colorize long token', 'x'.repeat(120), 'plaintext', {});
  await colorize('colorize long non-basic', `${'é'.repeat(30)} ${'é'.repeat(30)} ${'é'.repeat(30)}`, 'plaintext', {});
  await colorize('colorize no options', 'const x = 1;', 'javascript', undefined);

  for (const theme of ['vs', 'vs-dark', 'hc-black', 'hc-light']) {
    monaco.editor.setTheme(theme);
    await colorize(`colorize in ${theme}`, 'const x = 1; // hi\nlet s = "str";', 'javascript', {});
    record(`token css in ${theme}`, [...document.querySelectorAll('style.monaco-colors')]
      .flatMap((style) => style.textContent.split('\n').filter((line) => line.startsWith('.mtk'))));
    // Theming participants' rules (milestone 9): every rule of the
    // `.monaco-colors` sheet except the colour variables, the token
    // classes and the codicon rules, in order.
    record(`participant rules in ${theme}`, [...document.querySelectorAll('style.monaco-colors')]
      .flatMap((style) => style.textContent.split('}').map((r) => r.trim())
        .filter(Boolean).map((r) => `${r}}`)
        .filter((r) => !/--vscode-/.test(r) && !/^\.mtk\d/.test(r) && !/codicon/.test(r))));
    // Registered colour defaults (milestone 8): every --vscode-*
    // variable the theme service writes, as a sorted map.
    record(`colour variables in ${theme}`, Object.fromEntries(
      [...document.querySelectorAll('style.monaco-colors')]
        .flatMap((style) => [...style.textContent.matchAll(/(--vscode-[a-zA-Z0-9-]+):\s*([^;]+);/g)]
          .map((m) => [m[1], m[2].trim()]).filter(([name]) => !name.startsWith('--vscode-icon-')))
        .sort(([a], [b]) => a.localeCompare(b))));
  }

  // A custom theme defining every colour the conditional
  // participants read, so their rules and order are compared too.
  monaco.editor.defineTheme('probe-all', {
    base: 'vs-dark', inherit: true, rules: [], colors: {
      'editor.lineHighlightBackground': '#112233',
      'editor.inactiveLineHighlightBackground': '#223344',
      'editor.selectionForeground': '#aabbcc',
      'editorBracketMatch.foreground': '#ddeeff',
      'editor.findMatchHighlightBorder': '#101010',
      'editor.findRangeHighlightBorder': '#202020',
      contrastBorder: '#303030',
      'editor.findMatchHighlightForeground': '#404040',
      'editor.findMatchForeground': '#505050',
      'editorLineNumber.dimmedForeground': '#606060',
      'editorCursor.background': '#707070',
    },
  });
  monaco.editor.setTheme('probe-all');
  record('participant rules in probe-all', [...document.querySelectorAll('style.monaco-colors')]
    .flatMap((style) => style.textContent.split('}').map((r) => r.trim())
      .filter(Boolean).map((r) => `${r}}`)
      .filter((r) => !/--vscode-/.test(r) && !/^\.mtk\d/.test(r) && !/codicon/.test(r))));

  monaco.editor.setTheme('no-such-theme');
  await colorize('colorize after unknown theme', 'const x = 1;', 'javascript', {});

  await attempt('defineTheme illegal name', () => monaco.editor.defineTheme('bad name!', {
    base: 'vs', inherit: true, rules: [], colors: {},
  }));
  await attempt('defineTheme illegal base', () => monaco.editor.defineTheme('mine', {
    base: 'nope', inherit: true, rules: [], colors: {},
  }));
  monaco.editor.defineTheme('mine', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: 'FF0000', fontStyle: 'italic bold' },
      { token: 'string', foreground: '00FF00', background: '0000FF', fontStyle: 'underline strikethrough' },
      { token: '', foreground: '123456' },
    ],
    colors: { 'editor.background': '#101010', 'editor.foreground': '#EEEEEE' },
  });
  await colorize('colorize before setting the defined theme', 'const x = "s";', 'javascript', {});
  monaco.editor.setTheme('mine');
  await colorize('colorize in a defined theme', 'const x = "s"; // c', 'javascript', {});
  record('token css in a defined theme', [...document.querySelectorAll('style.monaco-colors')]
    .flatMap((style) => style.textContent.split('\n').filter((line) => line.startsWith('.mtk'))));

  // Redefining the current theme refreshes it.
  monaco.editor.defineTheme('mine', {
    base: 'vs', inherit: false,
    rules: [{ token: 'keyword', foreground: 'ABCDEF' }],
    colors: { 'editor.background': '#FFFFFF', 'editor.foreground': '#000000' },
  });
  await colorize('colorize after redefining the current theme', 'const x = "s";', 'javascript', {});

  monaco.editor.defineTheme('encoded', {
    base: 'vs', inherit: true, rules: [],
    encodedTokensColors: ['#111111', '#222222'],
    colors: {},
  });
  monaco.editor.setTheme('encoded');
  await colorize('colorize with encodedTokensColors', 'const x = 1;', 'javascript', {});

  monaco.editor.defineTheme('illegal-colour', {
    base: 'vs', inherit: true,
    rules: [{ token: 'keyword', foreground: 'not-a-colour' }],
    colors: {},
  });
  await attempt('setTheme with an illegal token colour', () => monaco.editor.setTheme('illegal-colour'));
  monaco.editor.setTheme('vs');
  await colorize('colorize after recovering from an illegal theme', 'const x = 1;', 'javascript', {});

  // Encoded line tokens of models, and a theme change resetting them.
  const jsModel = monaco.editor.createModel('const x = 1;\n// comment\nlet s = `t ${x}`;', 'javascript');
  for (const line of [1, 2, 3]) record(`encoded javascript line ${line}`, window.encodedTokens(jsModel, line));
  record('colorizeModelLine', monaco.editor.colorizeModelLine(jsModel, 1, 4));
  record('colorizeModelLine default tabSize', monaco.editor.colorizeModelLine(jsModel, 3));
  await attempt('colorizeModelLine past the end', () => monaco.editor.colorizeModelLine(jsModel, 99, 4));
  monaco.editor.setTheme('vs-dark');
  record('encoded javascript after setTheme', window.encodedTokens(jsModel, 1));
  record('colorizeModelLine after setTheme', monaco.editor.colorizeModelLine(jsModel, 1, 4));
  monaco.editor.setTheme('vs');

  const htmlModel = monaco.editor.createModel('<p>hi<script>const x = 1;</' + 'script></p>\n<style>.a { color: red; }</style>', 'html');
  record('encoded html line 1', window.encodedTokens(htmlModel, 1));
  record('encoded html line 2', window.encodedTokens(htmlModel, 2));
  const plainModel = monaco.editor.createModel('hello world\n\nthird', 'plaintext');
  record('encoded plaintext line 1', window.encodedTokens(plainModel, 1));
  record('encoded plaintext empty line', window.encodedTokens(plainModel, 2));
  const rustModel = monaco.editor.createModel('fn main() { println!("hi"); }', 'rust');
  record('encoded rust line 1', window.encodedTokens(rustModel, 1));
  const longModel = monaco.editor.createModel(`// ${'x'.repeat(20010)}`, 'javascript');
  record('encoded too-long line', window.encodedTokens(longModel, 1));

  const jsonModel = monaco.editor.createModel('{"a": 1, "b": [true, null]}', 'json');
  for (let i = 0; i < 50 && !monaco.editor.tokenize('1', 'json')[0][0].type; i++) await sleep(50);
  await colorize('colorize json after a json model', '{"a": 1, "b": [true, null]}', 'json', {});
  record('encoded json line 1', window.encodedTokens(jsonModel, 1));

  // colorizeElement.
  const element = async (name, attributes, text, options) => {
    const el = document.createElement('div');
    for (const [key, value] of Object.entries(attributes)) el.setAttribute(key, value);
    el.textContent = text;
    document.body.append(el);
    await attempt(name, async () => {
      await monaco.editor.colorizeElement(el, options);
      return { className: el.className, html: el.innerHTML };
    });
    el.remove();
  };
  await element('colorizeElement javascript', { 'data-lang': 'text/javascript' }, 'const y = 2;', { theme: 'vs-dark' });
  await element('colorizeElement default theme', { lang: 'text/javascript' }, 'const y = 2;', {});
  await element('colorizeElement no mode', {}, 'const y = 2;', {});
  await element('colorizeElement mimeType option', {}, 'const y = 2;', { mimeType: 'text/javascript', theme: 'hc-black' });
  monaco.editor.setTheme('vs');

  // The drawn editor: root theme class, background, and the token spans of the first line.
  const container = document.createElement('div');
  container.style.cssText = 'width:600px;height:200px;';
  document.body.append(container);
  const editor = monaco.editor.create(container, {
    value: 'const x = 1; // hi\nlet s = "str";',
    language: 'javascript',
    theme: 'vs-dark',
  });
  const drawn = () => {
    const root = editor.getDomNode();
    const spans = [...container.querySelectorAll('span[class*="mtk"]')]
      .map((span) => [span.className, span.textContent.replaceAll('\u00a0', ' ')])
      .filter(([, text]) => text.length);
    const merged = [];
    for (const [className, text] of spans) {
      if (merged.length && merged[merged.length - 1][0] === className) merged[merged.length - 1][1] += text;
      else merged.push([className, text]);
    }
    return {
      // The rest of the root class is the view's, which is milestone 6.
      rootClass: root.className.split(' ').filter((name) =>
        ['vs', 'vs-dark', 'hc-black', 'hc-light', 'showUnused', 'showDeprecated'].includes(name)).join(' '),
      background: getComputedStyle(root).backgroundColor,
      spans: merged,
    };
  };
  // Tokenization of the visible lines is asynchronous in Monaco; wait for the drawn spans to settle.
  const settled = async () => {
    let previous = '';
    for (let i = 0; i < 100; i++) {
      await sleep(100);
      const now = JSON.stringify(drawn());
      if (now === previous && drawn().spans.length > 2) return drawn();
      previous = now;
    }
    return drawn();
  };
  record('editor drawn in vs-dark', await settled());
  editor.updateOptions({ theme: 'vs' });
  record('editor drawn after updateOptions theme vs', await settled());
  editor.dispose();
  container.remove();

  return results;
};

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  try {
    const pages = {};
    for (const [side, file] of [['monaco', 'theme-page.html'], ['rustaco', 'theme-rustaco-page.html']]) {
      const page = await browser.newPage();
      page.on('pageerror', (e) => console.error(`${side} page error:`, e.message));
      await page.goto(`http://localhost:${PORT}/tests/conformance/${file}`);
      pages[side] = await page.evaluate(steps);
      await page.close();
    }
    const rustaco = new Map(pages.rustaco);
    for (const [name, expected] of pages.monaco) {
      compared++;
      const actual = rustaco.get(name);
      if (JSON.stringify(actual) !== JSON.stringify(expected)) {
        failed++;
        console.log(`FAIL ${name}\n  monaco:  ${JSON.stringify(expected).slice(0, 3000)}\n  rustaco: ${JSON.stringify(actual).slice(0, 3000)}`);
      }
    }
    for (const [name] of pages.rustaco) {
      if (!pages.monaco.some(([other]) => other === name)) {
        failed++;
        console.log(`FAIL ${name}: only on the rustaco side`);
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`theme conformance: ${compared - failed} of ${compared} cases match Monaco`);
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
