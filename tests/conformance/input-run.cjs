// Browser input conformance runner: real keyboard, input-method and clipboard events, sent to Monaco and to Rustaco
// on one page. It checks the browser layer (web/rustaco.js); the other runners check the core.
//
//   node tests/conformance/input-run.cjs              # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8781);

const caret = (line, column) => [line, column, line, column];
const type = (text) => ({ do: 'type', text });
const key = (name) => ({ do: 'key', name });
/** An input method that shows `texts` one after the other. It then commits the last one, or cancels. */
const compose = (texts, commit = texts.at(-1)) => ({ do: 'compose', texts, commit });
const COPY = key('Control+c');
const CUT = key('Control+x');
const PASTE = key('Control+v');

const cases = [
  { name: 'compose', value: 'ab', selections: [caret(1, 2)], steps: [compose(['n', 'ni', '你']), type('x'), compose(['好'])] },
  { name: 'compose and cancel', value: 'ab', selections: [caret(1, 2)], steps: [compose(['n', 'ni'], ''), type('x')] },
  { name: 'compose at two carets', value: 'ab\ncd', selections: [caret(1, 2), caret(2, 2)], steps: [compose(['か', 'かん', '漢'])] },
  { name: 'compose over a selection', value: 'abc def', selections: [[1, 1, 1, 4]], steps: [compose(['か', '蚊'])] },
  { name: 'compose a quote', value: '', language: 'javascript', selections: [caret(1, 1)], steps: [compose(['´', '"']), type('a'), compose(['"'])] },
  { name: 'compose a quote around a selection', value: 'abc def', language: 'javascript', selections: [[1, 1, 1, 4]], steps: [compose(['`']), type('x')] },
  { name: 'compose and undo', value: 'ab', selections: [caret(1, 2)], steps: [type('x'), compose(['か', '蚊']), key('Control+z'), key('Control+z')] },
  { name: 'compose, read-only', value: 'ab', selections: [caret(1, 2)], options: { readOnly: true }, steps: [compose(['か', '蚊'])] },
  { name: 'copy and paste a selection', value: 'abc def', selections: [[1, 1, 1, 4]], steps: [COPY, key('End'), PASTE] },
  { name: 'copy and paste a line', value: 'one\ntwo', selections: [caret(1, 2)], steps: [COPY, key('ArrowDown'), PASTE, PASTE] },
  { name: 'copy and paste a line over a selection', value: 'one\ntwo', selections: [caret(1, 2)], steps: [COPY, key('Shift+ArrowRight'), PASTE] },
  { name: 'copy a line without emptySelectionClipboard', value: 'one\ntwo', selections: [[1, 1, 1, 3]], options: { emptySelectionClipboard: false }, steps: [COPY, key('ArrowDown'), COPY, PASTE] },
  { name: 'cut a line', value: 'one\ntwo\nthree', selections: [caret(2, 2)], steps: [CUT, PASTE, key('Control+z'), CUT, CUT, PASTE] },
  { name: 'cut a selection', value: 'one\ntwo\nthree', selections: [[1, 2, 2, 2]], steps: [CUT, key('End'), PASTE] },
  { name: 'cut at several carets', value: 'one\ntwo\nthree', selections: [caret(3, 2), caret(1, 2), [2, 1, 2, 3]], steps: [CUT, PASTE] },
  { name: 'copy at several carets', value: 'one\ntwo\nthree', selections: [[3, 1, 3, 3], [1, 1, 1, 2]], steps: [COPY, key('End'), PASTE] },
  { name: 'copy at several carets, multiCursorPaste full', value: 'one\ntwo', selections: [[2, 1, 2, 3], [1, 1, 1, 2]], options: { multiCursorPaste: 'full' }, steps: [COPY, key('End'), PASTE] },
  { name: 'copy, read-only', value: 'one\ntwo', selections: [[1, 1, 1, 3]], options: { readOnly: true }, steps: [COPY, CUT, PASTE] },
  { name: 'type an emoji', value: '', selections: [caret(1, 1)], steps: [{ do: 'insert', text: '😀' }, { do: 'insert', text: 'e\u0301' }, key('Backspace')] },
];

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  try {
    const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'] });
    const page = await context.newPage();
    const cdp = await context.newCDPSession(page);
    page.on('pageerror', (e) => { failed++; console.error('page error:', e.message); });
    await page.goto(`http://localhost:${PORT}/tests/conformance/input-page.html`);
    await page.waitForFunction(() => window.open && window.ready);
    // Loads the languages, so that the first case has their configuration.
    await page.evaluate(() => window.open('monaco', { value: 'x', language: 'javascript', selections: [[1, 1, 1, 1]] }));
    await page.waitForTimeout(1500);

    const perform = async (step) => {
      if (step.do === 'type') await page.keyboard.type(step.text);
      else if (step.do === 'key') await page.keyboard.press(step.name);
      else if (step.do === 'insert') await cdp.send('Input.insertText', { text: step.text });
      else {
        for (const text of step.texts) {
          await cdp.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length });
        }
        if (step.commit) await cdp.send('Input.insertText', { text: step.commit });
        else await cdp.send('Input.imeSetComposition', { text: '', selectionStart: 0, selectionEnd: 0 });
      }
      // A cut takes its text away in a later task.
      await page.waitForTimeout(30);
    };
    const run = async (side, c) => {
      await page.evaluate(([s, cc]) => window.open(s, cc), [side, c]);
      await page.waitForTimeout(100);
      const states = [];
      for (const step of c.steps) {
        await perform(step);
        states.push(await page.evaluate((s) => window.state(s), side));
      }
      return states;
    };

    for (const c of cases) {
      const monaco = await run('monaco', c);
      const rustaco = await run('rustaco', c);
      const at = monaco.findIndex((m, i) => JSON.stringify(m) !== JSON.stringify(rustaco[i]));
      if (at < 0) continue;
      failed++;
      console.log(`FAIL ${c.name}, step ${at + 1} ${JSON.stringify(c.steps[at])}\n  monaco:  ${JSON.stringify(monaco[at])}\n  rustaco: ${JSON.stringify(rustaco[at])}`);
    }
    console.log(`${cases.length - failed} of ${cases.length} input cases match Monaco`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
