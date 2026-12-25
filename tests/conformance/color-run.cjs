#!/usr/bin/env node
// Milestone 7 color picker gate: same providers and scripted steps
// in Monaco and Rustaco (color-page.html); DOM, decorations, model
// after color edits, and trace must match. Exit 1 on any mismatch.
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const PORT = process.env.PORT || 8348;
const ROOT = path.resolve(__dirname, '..', '..');
const color = (range, rgba) => ({ range, color: rgba });

const CASES = [
  {
    name: 'default detection varieties',
    value: [
      'a { color: #f00; background: #ff000080; border: #00ff00; }',
      'b { color: rgb(1, 2, 3); background: rgba(4 5 6 / 0.25); }',
      'c { color: hsl(120, 100%, 50%); background: hsla(240 100% 50% / .5); }',
      'd { color: rgb(300, 0, 0); background: #12345; outline: x#123456; }',
    ].join('\n'),
  },
  {
    name: 'custom provider suppresses default, always and never',
    value: 'x #ff0000 y custom',
    providers: { color: [{
      colors: [color([1, 13, 1, 19], [0, 0, 1, 1])],
      presentations: 'rgb',
    }] },
    steps: [
      { updateOptions: { defaultColorDecorators: 'always' }, wait: 600 },
      { updateOptions: { defaultColorDecorators: 'never' }, wait: 600 },
      { updateOptions: { defaultColorDecorators: 'auto' }, wait: 600 },
    ],
  },
  {
    name: 'empty and throwing providers',
    value: 'x #ff0000 y',
    providers: { color: [{ throws: 'boom' }, { colors: [], presentations: 'rgb' }] },
  },
  {
    name: 'limit and decorators off/on',
    value: '#111111 #222222 #333333 #444444',
    options: { colorDecoratorsLimit: 2 },
    steps: [
      { updateOptions: { colorDecorators: false }, wait: 500 },
      { updateOptions: { colorDecorators: true }, wait: 600 },
      { updateOptions: { colorDecoratorsLimit: 10 }, wait: 600 },
    ],
  },
  {
    name: 'hover picker, cycle presentation, original reset',
    value: 'a { color: #ff0000; }',
    steps: [
      { elementHover: '.colorpicker-color-decoration', wait: 1000 },
      { elementClick: '.picked-color', wait: 500 },
      { elementClick: '.picked-color', wait: 500 },
      { elementClick: '.picked-color', wait: 500 },
      { elementClick: '.original-color', wait: 500 },
    ],
  },
  {
    name: 'click decorator opens, hover-only and click-only',
    value: 'a { color: #00ff00; }',
    steps: [
      { elementClick: '.colorpicker-color-decoration', wait: 800 },
      { key: 'Escape', wait: 300 },
      { updateOptions: { colorDecoratorsActivatedOn: 'hover' }, wait: 300 },
      { elementClick: '.colorpicker-color-decoration', wait: 800 },
      { move: [1, 20], wait: 300 },
      { updateOptions: { colorDecoratorsActivatedOn: 'click' }, wait: 300 },
      { elementHover: '.colorpicker-color-decoration', wait: 1000 },
      { elementClick: '.colorpicker-color-decoration', wait: 800 },
    ],
  },
  {
    name: 'drag saturation, hue and opacity',
    value: 'a { color: rgb(255, 0, 0); }',
    steps: [
      { elementHover: '.colorpicker-color-decoration', wait: 1000 },
      { elementDrag: ['.saturation-wrap', 63, 42], wait: 500 },
      { elementDrag: ['.hue-strip', 12, 117], wait: 500 },
      { elementDrag: ['.opacity-strip', 12, 80], wait: 500 },
    ],
  },
  {
    name: 'custom presentations with additional edits',
    value: 'paint custom here\nsecond line',
    providers: { color: [{
      colors: [color([1, 7, 1, 13], [1, 0, 0, 1])],
      presentations: [
        { label: 'custom', textEdit: { range: [1, 7, 1, 13], text: 'crimson' },
          additionalTextEdits: [{ range: [2, 1, 2, 7], text: 'SECOND' }] },
        { label: 'scarlet' },
      ],
    }] },
    steps: [
      { elementHover: '.colorpicker-color-decoration', wait: 1000 },
      { elementClick: '.picked-color', wait: 600 },
    ],
  },
  {
    name: 'standalone insert at cursor',
    value: 'color: ;',
    selections: [[1, 8, 1, 8]],
    steps: [
      { trigger: 'editor.action.showOrFocusStandaloneColorPicker', wait: 800 },
      { elementClick: '.picked-color', wait: 400 },
      { elementClick: '.insert-button', wait: 500 },
    ],
  },
  {
    name: 'standalone replace existing, escape hides',
    value: 'a { color: #0000ff; }',
    selections: [[1, 14, 1, 14]],
    steps: [
      { trigger: 'editor.action.showOrFocusStandaloneColorPicker', wait: 800 },
      { key: 'Escape', wait: 400 },
      { trigger: 'editor.action.showOrFocusStandaloneColorPicker', wait: 800 },
      { elementClick: '.close-button', wait: 400 },
    ],
  },
  {
    name: 'standalone enter inserts when focused',
    value: 'x: ;',
    selections: [[1, 4, 1, 4]],
    steps: [
      { trigger: 'editor.action.showOrFocusStandaloneColorPicker', wait: 800 },
      { trigger: 'editor.action.showOrFocusStandaloneColorPicker', wait: 400 },
      { key: 'Enter', wait: 500 },
    ],
  },
  {
    name: 'content edit recomputes, provider disposal',
    value: 'a { color: red; }',
    selections: [[1, 18, 1, 18]],
    providers: { color: [{
      colors: [color([1, 12, 1, 15], [1, 0, 0, 1])],
      presentations: 'rgb',
    }] },
    steps: [
      { type: ' ', wait: 1800 },
      { eval: 'disposeProviders', wait: 800 },
    ],
  },
  {
    name: 'keyboard hover inside color',
    value: 'a { color: #ff00ff; }',
    selections: [[1, 14, 1, 14]],
    steps: [
      { trigger: 'editor.action.showHover', wait: 900 },
    ],
  },
  {
    name: 'selector mismatch and star',
    value: 'paint custom here',
    providers: { color: [
      { selector: 'typescript', colors: [color([1, 7, 1, 13], [1, 0, 0, 1])],
        presentations: 'rgb' },
      { selector: '*', colors: [color([1, 7, 1, 13], [0, 1, 0, 0.5])],
        presentations: 'rgb' },
    ] },
    steps: [
      { elementHover: '.colorpicker-color-decoration', wait: 1000 },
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
    const elementPoint = async (selector, fx, fy) =>
      page.evaluate(([s, sel, x, y]) => window.elementPoint(s, sel, x, y),
        [side, selector, fx ?? 0.5, fy ?? 0.5]);
    if (step.hoverPoint || step.move) {
      const [x, y] = await point(step.hoverPoint ?? step.move);
      await page.mouse.move(x, y);
    } else if (step.elementHover) {
      const p = await elementPoint(step.elementHover);
      if (p) await page.mouse.move(p[0], p[1]);
    } else if (step.elementClick) {
      const p = await elementPoint(step.elementClick);
      if (p) await page.mouse.click(p[0], p[1]);
    } else if (step.elementDrag) {
      const [selector, dx, dy] = step.elementDrag;
      const origin = await elementPoint(selector, 0, 0);
      if (origin) {
        await page.mouse.move(origin[0] + dx - 5, origin[1] + dy - 5);
        await page.mouse.down();
        await page.mouse.move(origin[0] + dx, origin[1] + dy, { steps: 3 });
        await page.mouse.up();
      }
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
    await page.goto(`http://localhost:${PORT}/tests/conformance/color-page.html`);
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
        for (const d of diffs.slice(0, 16)) console.log(' ', d.slice(0, 2000));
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
