// Milestone 7 hover conformance: Monaco vs Rustaco on one page
// (hover-page.html). Each case registers the same hover providers,
// markers and decorations, opens both editors with the same value,
// selections and options, runs the same scripted steps (keyboard
// show/focus/scroll/escape, mouse dwell and moves, actions) and
// compares the hover widget DOM (classes, rows, text, status bar,
// geometry), the highlight decoration, focus, the actions, the hover
// option and the provider/event trace after every step.
//
//   node tests/conformance/hover-run.cjs [filter]   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8796);
const FILTER = process.argv[2] || '';

const show = { trigger: ['editor.action.showHover'] };
const range = (sl, sc, el, ec) => ({
  startLineNumber: sl, startColumn: sc, endLineNumber: el, endColumn: ec,
});
const hover = (value, r) => ({ hover: { contents: [{ value }], ...(r ? { range: r } : {}) } });
const MANY_LINES = Array.from({ length: 14 }, (_, i) => `line${i + 1} alpha beta`).join('\n');
const LONG_HOVER = Array.from({ length: 30 }, (_, i) => `Paragraph ${i + 1} of the hover.`).join('\n\n');

const cases = [
  { name: 'keyboard show focus escape', value: 'alpha beta gamma',
    providers: [hover('Hello **alpha** world', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show, show, { key: 'Escape' }] },
  { name: 'show hover chord', value: 'alpha beta',
    providers: [hover('Chord hover', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [{ key: 'Control+k' }, { key: 'Control+i' }, { key: 'Escape' }] },
  { name: 'codeblock and paragraphs', value: 'alpha beta',
    providers: [{ hover: { range: range(1, 1, 1, 6), contents: [
      { value: '```js\nconst x = 1;\n```' },
      { value: 'Second para\n\nwith break' },
    ] } }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'no range defaults to word', value: 'alpha beta',
    providers: [hover('No range')],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'multiple providers order and empty', value: 'alpha beta',
    providers: [
      hover('First provider', range(1, 1, 1, 6)),
      { empty: true },
      hover('Third provider', range(1, 1, 1, 6)),
      { hover: { contents: [{ value: '' }], range: range(1, 1, 1, 6) } },
    ],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'provider throws other still shows', value: 'alpha beta',
    providers: [{ throws: true }, hover('Survivor', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'empty hover shows nothing', value: 'alpha beta',
    providers: [{ empty: true }],
    selections: [[1, 2, 1, 2]],
    steps: [show, { mouseAt: [1, 2] }] },
  { name: 'selector mismatch and star', value: 'alpha beta',
    providers: [
      { selector: 'javascript', ...hover('Wrong language', range(1, 1, 1, 6)) },
      { selector: '*', ...hover('Star selector', range(1, 1, 1, 6)) },
    ],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'decoration hover message', value: 'alpha beta gamma',
    decorations: [{ range: range(1, 7, 1, 11),
      options: { hoverMessage: { value: 'Decoration *msg*' } } }],
    selections: [[1, 8, 1, 8]],
    steps: [show] },
  { name: 'marker error warning status bar', value: 'alpha beta gamma',
    markers: [
      { severity: 8, message: 'Bad thing', source: 'test', code: 'E1', ...range(1, 1, 1, 6) },
      { severity: 4, message: 'Warn thing', ...range(1, 1, 1, 6) },
    ],
    selections: [[1, 2, 1, 2]],
    steps: [show, show, { key: 'Escape' }] },
  { name: 'marker provider decoration order', value: 'alpha beta gamma',
    providers: [hover('Provider msg', range(1, 1, 1, 6))],
    markers: [{ severity: 2, message: 'Info thing', ...range(1, 1, 1, 6) }],
    decorations: [{ range: range(1, 1, 1, 6),
      options: { hoverMessage: { value: 'Decoration msg' } } }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'marker readonly filtered', value: 'alpha beta',
    options: { readOnly: true },
    markers: [{ severity: 8, message: 'Bad thing', ...range(1, 1, 1, 6) }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'marker readonly status bar', value: 'alpha beta',
    options: { readOnly: true, renderValidationDecorations: 'on' },
    markers: [{ severity: 8, message: 'Bad thing', ...range(1, 1, 1, 6) }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'mouse dwell and move away', value: 'alpha beta gamma',
    providers: [hover('Mouse hover', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseAt: [1, 2] },
      { mouseAt: [1, 4] },
      { mouseRoot: [400, 250] },
      { mouseRoot: [400, 250], wait: 500 },
    ] },
  { name: 'mouse delay timing', value: 'alpha beta',
    options: { hover: { delay: 600 } },
    providers: [hover('Delayed hover', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseAt: [1, 2], wait: 250 },
      { wait: 700 },
    ] },
  { name: 'loading message then result', value: 'alpha beta',
    options: { hover: { delay: 100 } },
    providers: [{ delayMs: 900, ...hover('Slow hover', range(1, 1, 1, 6)) }],
    selections: [[1, 2, 1, 2]],
    steps: [show, { wait: 450 }, { wait: 800 }] },
  { name: 'hover disabled mouse but keyboard shows', value: 'alpha beta',
    options: { hover: { enabled: 'off' } },
    providers: [hover('Disabled hover', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [{ mouseAt: [1, 2] }, show] },
  { name: 'on keyboard modifier', value: 'alpha beta',
    options: { hover: { enabled: 'onKeyboardModifier' } },
    providers: [hover('Modifier hover', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseAt: [1, 2] },
      { keyDown: 'Control', wait: 600 },
      { mouseAt: [1, 3] },
      { keyUp: 'Control', wait: 100 },
    ] },
  { name: 'sticky hover move onto widget', value: 'alpha beta gamma',
    providers: [hover('Sticky hover text here', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseAt: [1, 2] },
      { mouseHover: [40, 14], wait: 600 },
      { mouseRoot: [500, 280], wait: 100 },
      { wait: 600 },
    ] },
  { name: 'not sticky move onto widget hides', value: 'alpha beta gamma',
    options: { hover: { sticky: false } },
    providers: [hover('Not sticky hover text', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseAt: [1, 2] },
      { mouseHover: [40, 14], wait: 500 },
    ] },
  { name: 'above and below positioning', value: MANY_LINES,
    providers: [hover('Positioned hover', range(10, 8, 10, 13))],
    selections: [[10, 9, 10, 9]],
    steps: [
      show,
      { eval: "editor.updateOptions({ hover: { above: false } })", wait: 100 },
      { trigger: ['editor.action.hideHover'], wait: 100 },
      show,
    ] },
  { name: 'focus scroll page home end escape', value: 'alpha beta',
    providers: [hover(LONG_HOVER, range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [
      show, show,
      { key: 'ArrowDown', wait: 150 },
      { key: 'ArrowDown', wait: 150 },
      { key: 'PageDown', wait: 150 },
      { key: 'Home', wait: 150 },
      { key: 'End', wait: 150 },
      { key: 'Escape', wait: 150 },
    ] },
  { name: 'scroll actions', value: 'alpha beta',
    providers: [hover(LONG_HOVER, range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [
      show,
      { trigger: ['editor.action.scrollDownHover'], wait: 150 },
      show,
      { trigger: ['editor.action.pageDownHover'], wait: 150 },
      { trigger: ['editor.action.goToTopHover'], wait: 150 },
      { trigger: ['editor.action.hideHover'], wait: 150 },
    ] },
  { name: 'glyph margin hover', value: 'alpha beta\ngamma delta',
    options: { glyphMargin: true },
    decorations: [{ range: range(1, 1, 1, 1), options: {
      glyphMarginClassName: 'test-glyph',
      glyphMarginHoverMessage: { value: 'Glyph msg' },
      lineNumberHoverMessage: { value: 'Line msg' },
    } }],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseRoot: [8, 10] },
      { mouseRoot: [500, 280], wait: 600 },
    ] },
  { name: 'line number hover', value: 'alpha beta\ngamma delta',
    options: { glyphMargin: true },
    decorations: [{ range: range(1, 1, 1, 1), options: {
      glyphMarginClassName: 'test-glyph',
      glyphMarginHoverMessage: { value: 'Glyph msg' },
      lineNumberHoverMessage: { value: 'Line msg' },
    } }],
    selections: [[1, 1, 1, 1]],
    steps: [
      { mouseRoot: [35, 10] },
      { mouseRoot: [500, 280], wait: 600 },
    ] },
  { name: 'trusted links and command', value: 'alpha beta',
    providers: [{ hover: { range: range(1, 1, 1, 6), contents: [
      { value: '[link](https://example.com) and [cmd](command:editor.action.hideHover)',
        isTrusted: true },
      { value: '[cmd](command:editor.action.hideHover)' },
    ] } }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'support html flag', value: 'alpha beta',
    providers: [{ hover: { range: range(1, 1, 1, 6), contents: [
      { value: '<b>bold html</b> plain', supportHtml: true },
      { value: '<i>not html</i>' },
    ] } }],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'markdown inline subset', value: 'alpha beta',
    providers: [hover('`code` ~~gone~~ [text](https://example.com) **bold _em_**',
      range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'verbosity increase', value: 'alpha beta',
    providers: [{ hover: { contents: [{ value: 'Short' }], range: range(1, 1, 1, 6),
        canIncreaseVerbosity: true },
      verbosityHover: { contents: [{ value: 'Much longer hover text' }],
        canIncreaseVerbosity: false, canDecreaseVerbosity: true } }],
    selections: [[1, 2, 1, 2]],
    steps: [
      show,
      { trigger: ['editor.action.increaseHoverVerbosityLevel', { index: 0 }] },
    ] },
  { name: 'definition preview shows hover', value: 'alpha beta',
    providers: [hover('Preview hover', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [{ trigger: ['editor.action.showDefinitionPreviewHover'] }] },
  { name: 'hover option validation', value: 'alpha beta',
    options: { hover: { enabled: 'bogus', delay: -5, hidingDelay: 99999999,
      sticky: 'yes', above: false } },
    providers: [hover('Options hover', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show] },
  { name: 'async providers resolve out of order', value: 'alpha beta',
    providers: [
      { delayMs: 250, ...hover('Slow first', range(1, 1, 1, 6)) },
      { delayMs: 50, ...hover('Fast second', range(1, 1, 1, 6)) },
    ],
    selections: [[1, 2, 1, 2]],
    steps: [{ ...show, wait: 900 }] },
  { name: 'typing hides hover', value: 'alpha beta',
    providers: [hover('Type hover', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show, { type: 'x', wait: 300 }] },
  { name: 'copy button copies hover text', value: 'alpha beta',
    providers: [hover('Copy **this** text', range(1, 1, 1, 6))],
    selections: [[1, 2, 1, 2]],
    steps: [show, { copyHover: 0, wait: 300 }] },
  { name: 'mouse down hides hover', value: 'alpha beta gamma',
    providers: [hover('Click hover', range(1, 1, 1, 6))],
    selections: [[1, 1, 1, 1]],
    steps: [{ mouseAt: [1, 2] }, { clickAt: [1, 9], wait: 300 }] },
];

function diff(a, b, where, out) {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const key of keys) diff(a[key], b[key], `${where}.${key}`, out);
    return;
  }
  out.push(`${where}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
}

async function runCase(page, side, c) {
  await page.evaluate(([s, cc]) => window.open(s, cc), [side, c]);
  await page.mouse.move(0, 0);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps) {
    if (step.key) await page.keyboard.press(step.key);
    else if (step.keyDown) await page.keyboard.down(step.keyDown);
    else if (step.keyUp) await page.keyboard.up(step.keyUp);
    else if (step.type) await page.keyboard.type(step.type);
    else if (step.mouseAt) {
      const point = await page.evaluate(
        ([s, [line, column]]) => window.pointAt(s, line, column), [side, step.mouseAt]);
      await page.mouse.move(point[0], point[1]);
    } else if (step.mouseRoot) {
      const point = await page.evaluate(
        ([s, [dx, dy]]) => window.rootPoint(s, dx, dy), [side, step.mouseRoot]);
      await page.mouse.move(point[0], point[1]);
    } else if (step.mouseHover) {
      const point = await page.evaluate(
        ([s, [dx, dy]]) => window.hoverPoint(s, dx, dy), [side, step.mouseHover]);
      if (point) await page.mouse.move(point[0], point[1]);
    } else if (step.copyHover !== undefined) {
      const point = await page.evaluate(
        ([s, i]) => window.copyPoint(s, i), [side, step.copyHover]);
      if (point) await page.mouse.click(point[0], point[1]);
      await page.waitForTimeout(150);
      await page.evaluate(() => window.clipboardTrace());
    } else if (step.clickAt) {
      const point = await page.evaluate(
        ([s, [line, column]]) => window.pointAt(s, line, column), [side, step.clickAt]);
      await page.mouse.click(point[0], point[1]);
    } else if (step.trigger) {
      await page.evaluate(([s, [id, payload]]) => window.editor(s).trigger('test', id, payload),
        [side, step.trigger]);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        const editor = window.editor(s);
        // eslint-disable-next-line no-eval
        eval(code);
      }, [side, step.eval]);
    }
    await page.waitForTimeout(step.wait ?? 450);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
    await page.evaluate(() => window.clearTrace());
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT],
    { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let ran = 0;
  try {
    const context = await browser.newContext({
      viewport: { width: 700, height: 700 },
      permissions: ['clipboard-read', 'clipboard-write'],
    });
    const page = await context.newPage();
    page.on('console', (m) => { if (m.type() === 'error') console.log('console:', m.text()); });
    page.on('pageerror', (e) => console.log('page error:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/hover-page.html`);
    await page.evaluate(() => window.ready);
    for (const c of cases) {
      if (FILTER && !c.name.includes(FILTER)) continue;
      ran++;
      const monaco = await runCase(page, 'monaco', c);
      const rustaco = await runCase(page, 'rustaco', c);
      const out = [];
      monaco.forEach((snap, i) => diff(snap, rustaco[i], `step${i}`, out));
      if (out.length) {
        failed++;
        console.log(`FAIL ${c.name}`);
        for (const line of out.slice(0, 30)) console.log(`  ${line}`);
      } else {
        console.log(`ok ${c.name}`);
      }
    }
  } finally {
    await browser.close();
    server.kill();
  }
  console.log(`hover: ${ran - failed}/${ran} cases passed`);
  process.exit(failed ? 1 : 0);
}

main();
