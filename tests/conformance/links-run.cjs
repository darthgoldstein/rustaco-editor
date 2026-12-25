#!/usr/bin/env node
// Milestone 7 links gate: same providers/openers and scripted steps
// in Monaco and Rustaco (links-page.html); DOM, decorations, model
// and trace must match. Exit 1 on any mismatch.
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const PORT = process.env.PORT || 8347;
const ROOT = path.resolve(__dirname, '..', '..');
const link = (range, url, extra = {}) => ({ range, url, ...extra });

const CASES = [
  {
    name: 'detected links, hover and ctrl-click',
    value: 'see https://example.com/docs now\nrun the command here\njump to line two',
    selections: [[1, 1, 1, 1]],
    providers: { link: [{ links: [
      link([1, 5, 1, 28], 'https://example.com/docs', { tooltip: 'Example docs' }),
      link([2, 5, 2, 16], 'command:example.hello?["a"]'),
      link([3, 1, 3, 5], 'file:///src/main.ts#L2,3'),
    ] }] },
    commands: ['example.hello'],
    steps: [
      { hoverPoint: [1, 10], wait: 900 },
      { move: [1, 35] },
      { ctrlHover: [1, 10], wait: 900 },
      { ctrlClick: [1, 10], wait: 300 },
      { move: [1, 35] },
      { ctrlClick: [2, 8], wait: 300 },
      { ctrlClick: [3, 3], wait: 300 },
    ],
  },
  {
    name: 'union: later provider wins overlaps and touches',
    value: 'alpha beta gamma delta\nepsilon zeta eta theta',
    providers: { link: [
      { links: [
        link([1, 1, 1, 11], 'https://a.example/'),
        link([1, 12, 1, 17], 'https://b.example/'),
        link([2, 1, 2, 8], 'https://c.example/'),
      ] },
      { selector: '*', links: [
        link([1, 7, 1, 17], 'https://d.example/'),
        link([1, 18, 1, 23], 'https://e.example/'),
        link([2, 9, 2, 13], 'https://f.example/'),
      ] },
      { selector: 'typescript', links: [link([2, 14, 2, 19], 'https://g.example/')] },
    ] },
  },
  {
    name: 'resolveLink and openLink action',
    value: 'open resolved link\nopen missing link',
    selections: [[1, 6, 1, 6]],
    providers: { link: [{
      links: [link([1, 6, 1, 14]), link([2, 6, 2, 13])],
      resolve: { '1,6-1,14': 'https://resolved.example/', '2,6-2,13': 'missing' },
    }] },
    steps: [
      { hoverPoint: [1, 8], wait: 900 },
      { trigger: 'editor.action.openLink', wait: 400 },
      { eval: "editor.setPosition({lineNumber:2,column:8})" },
      { trigger: 'editor.action.openLink', wait: 400 },
    ],
  },
  {
    name: 'links option off and on',
    value: 'a https://example.com link',
    options: { links: false },
    providers: { link: [{ links: [link([1, 3, 1, 22], 'https://example.com')] }] },
    steps: [
      { updateOptions: { links: true }, wait: 600 },
      { updateOptions: { links: false }, wait: 600 },
      { updateOptions: { links: true }, wait: 600 },
    ],
  },
  {
    name: 'content edit recomputes',
    value: 'plain text here',
    selections: [[1, 16, 1, 16]],
    providers: { link: [{ links: [link([1, 7, 1, 11], 'https://example.com/text')] }] },
    steps: [
      { type: ' more', wait: 1400 },
    ],
  },
  {
    name: 'provider disposal',
    value: 'a https://example.com link',
    registerBefore: true,
    providers: { link: [{ links: [link([1, 3, 1, 22], 'https://example.com')] }] },
    steps: [
      { eval: 'disposeProviders', wait: 700 },
    ],
  },
  {
    name: 'throwing, empty, null and async providers',
    value: 'one two three four',
    providers: { link: [
      { throws: 'boom' },
      { links: [] },
      { result: 'null' },
      { delayMs: 50, links: [link([1, 9, 1, 14], 'https://example.com/three')] },
    ] },
  },
  {
    name: 'link opener intercepts, editor opener and relative file',
    value: 'go other place\nrel file link',
    providers: { link: [{ links: [
      link([1, 4, 1, 9], 'file:///src/other.ts#L1,2'),
      link([2, 1, 2, 4], 'file://./relative.ts#L3'),
    ] }] },
    linkOpener: false,
    editorOpener: true,
    steps: [
      { ctrlClick: [1, 6], wait: 400 },
      { ctrlClick: [2, 2], wait: 400 },
    ],
  },
  {
    name: 'link opener handles the target',
    value: 'go https://example.com now',
    providers: { link: [{ links: [link([1, 4, 1, 23], 'https://example.com')] }] },
    linkOpener: true,
    steps: [{ ctrlClick: [1, 8], wait: 400 }],
  },
  {
    name: 'ctrlCmd multi-cursor modifier makes alt the trigger',
    value: 'go https://example.com now',
    options: { multiCursorModifier: 'ctrlCmd' },
    providers: { link: [{ links: [link([1, 4, 1, 23], 'https://example.com')] }] },
    steps: [
      { hoverPoint: [1, 8], wait: 900 },
      { ctrlClick: [1, 8], wait: 300 },
      { altClick: [1, 8], wait: 400 },
    ],
  },
  {
    name: 'middle click opens, plain click does not',
    value: 'go https://example.com now',
    options: { mouseMiddleClickAction: 'openLink' },
    providers: { link: [{ links: [link([1, 4, 1, 23], 'https://example.com')] }] },
    steps: [
      { click: [1, 8], wait: 300 },
      { middleClick: [1, 8], wait: 400 },
    ],
  },
  {
    name: 'no provider, no built-in detection',
    value: 'visit https://example.com or mail a@example.com today',
    steps: [{ hoverPoint: [1, 10], wait: 900 }],
  },
  {
    name: 'uri url and internal scheme',
    value: 'one link two link',
    providers: { link: [{ links: [
      link([1, 1, 1, 4], 'https://example.com/uri', { urlUri: true }),
      link([1, 10, 1, 13], 'internal:whatever'),
    ] }] },
    steps: [
      { ctrlClick: [1, 2], wait: 400 },
      { ctrlClick: [1, 11], wait: 400 },
    ],
  },
];

function diff(a, b, at = '') {
  const out = [];
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      out.push(...diff(a[key], b[key], at ? `${at}.${key}` : key));
    }
    return out;
  }
  out.push(`${at}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
  return out;
}

async function runCase(page, side, c) {
  await page.evaluate(([s, cc]) => window.openCase(s, cc), [side, c]);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps ?? []) {
    await page.evaluate(() => window.clearTrace());
    const point = async ([line, col]) =>
      page.evaluate(([s, l, cc]) => window.pointAt(s, l, cc), [side, line, col]);
    if (step.hoverPoint || step.move) {
      const [x, y] = await point(step.hoverPoint ?? step.move);
      await page.mouse.move(x, y);
    } else if (step.ctrlHover) {
      const [x, y] = await point(step.ctrlHover);
      await page.keyboard.down('Control');
      await page.mouse.move(x + 3, y);
      await page.mouse.move(x, y);
    } else if (step.ctrlClick || step.altClick || step.click || step.middleClick) {
      const [x, y] = await point(step.ctrlClick ?? step.altClick ?? step.click ?? step.middleClick);
      if (step.ctrlClick) await page.keyboard.down('Control');
      if (step.altClick) await page.keyboard.down('Alt');
      await page.mouse.move(x, y);
      await page.mouse.click(x, y, { button: step.middleClick ? 'middle' : 'left' });
      if (step.ctrlClick) await page.keyboard.up('Control');
      if (step.altClick) await page.keyboard.up('Alt');
    } else if (step.key) {
      await page.keyboard.press(step.key);
    } else if (step.type) {
      await page.keyboard.type(step.type);
    } else if (step.updateOptions) {
      await page.evaluate(([s, o]) => window.editor(s).updateOptions(o), [side, step.updateOptions]);
    } else if (step.trigger) {
      await page.evaluate(([s, id]) => window.editor(s).trigger('test', id), [side, step.trigger]);
    } else if (step.eval === 'disposeProviders') {
      await page.evaluate((s) => window.disposeProviders(s), side);
    } else if (step.eval) {
      await page.evaluate(([s, code]) => {
        const editor = window.editor(s);
        // eslint-disable-next-line no-new-func
        new Function('editor', code)(editor);
      }, [side, step.eval]);
    }
    await page.waitForTimeout(step.wait ?? 650);
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  try {
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage({ viewport: { width: 900, height: 700 } });
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/links-page.html`);
    await page.evaluate(() => window.ready);
    let failures = 0;
    const only = process.argv[2];
    for (const c of CASES) {
      if (only && !c.name.includes(only)) continue;
      const monaco = await runCase(page, 'monaco', c);
      const rustaco = await runCase(page, 'rustaco', c);
      const diffs = diff(monaco, rustaco);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${c.name}`);
        for (const d of diffs.slice(0, 14)) console.log(' ', d.slice(0, 400));
      } else {
        console.log(`ok ${c.name}`);
      }
    }
    await browser.close();
    console.log(`${CASES.length} cases, ${failures} failing`);
    process.exit(failures ? 1 : 0);
  } finally {
    server.kill();
  }
}

main().catch((e) => { console.error(e); process.exit(1); });
