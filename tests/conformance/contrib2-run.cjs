// Milestone 7 remaining-contrib conformance: scripted cases against
// Monaco (floatingMenu, inlineProgress, middleScroll, symbolIcons,
// unusualLineTerminators, sectionHeaders, view zones / ZoneWidget,
// sticky scroll).
//
//   node tests/conformance/contrib2-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8357);
const lines = (n, make = (i) => `line ${i}`) =>
  Array.from({ length: n }, (_, i) => make(i + 1)).join('\n');

const STICKY_VALUE = [
  'function outer() {',
  '  if (x) {',
  '    doThing();',
  '    more();',
  '  }',
  '  other();',
  '}',
  'after();',
  ...Array.from({ length: 30 }, (_, i) => `tail${i}();`),
].join('\n');

const CASES = [
  {
    name: 'contributions, options, floating, inline, symbol icons',
    value: 'const a = 1;',
    steps: [{ wait: 400 }],
  },
  {
    name: 'symbol icons in light and high-contrast themes',
    // Theme styles are global and stale ones from the other editor
    // would override; reload the page for each side.
    reload: true,
    value: 'const a = 1;',
    steps: [
      { wait: 300 },
      { evalTheme: 'vs', wait: 300 },
      { evalTheme: 'hc-black', wait: 300 },
      { evalTheme: 'hc-light', wait: 300 },
      { evalTheme: 'vs-dark', wait: 300 },
    ],
  },
  {
    name: 'middleScroll off by default, dot when enabled, session',
    value: lines(100),
    steps: [
      { wait: 300 },
      { mouseDown: [400, 250, 'middle'], wait: 100 },
      { mouseUp: 'middle', wait: 100 },
      { updateOptions: { scrollOnMiddleClick: true }, wait: 200 },
      // No scroll yet: mouseup keeps the session, the next
      // mousedown cancels it.
      { mouseDown: [400, 250, 'middle'], wait: 100 },
      { mouseUp: 'middle', wait: 100 },
      { mouseDown: [410, 260, 'left'], wait: 150, bucket: true },
      { mouseUp: 'left', wait: 100, bucket: true },
      { act: ['resetView'], wait: 150 },
      { mouseDown: [400, 250, 'middle'], wait: 100 },
      // Scroll distance is frame-timing dependent; bucket it.
      { mouseMove: [400, 350], wait: 250, bucket: true },
      { key: 'Shift', wait: 150, bucket: true },
      { mouseMove: [400, 560], wait: 50, bucket: true },
      { mouseUp: 'middle', wait: 100, bucket: true },
      { updateOptions: { scrollOnMiddleClick: false }, wait: 200, bucket: true },
    ],
  },
  {
    name: 'unusualLineTerminators auto',
    value: 'a\u2028b\u2029c',
    options: { unusualLineTerminators: 'auto' },
    steps: [{ wait: 500 }, { key: 'Control+z', wait: 300 }],
  },
  {
    name: 'unusualLineTerminators prompt dismissed, then ignored',
    value: 'a\u2028b',
    dialog: 'dismiss',
    steps: [
      { wait: 500 },
      { act: ['appendUnusual'], wait: 500 },
    ],
  },
  {
    name: 'unusualLineTerminators prompt accepted',
    value: 'a\u2028b',
    dialog: 'accept',
    steps: [{ wait: 500 }],
  },
  {
    name: 'unusualLineTerminators read-only and off',
    value: 'a\u2028b',
    options: { unusualLineTerminators: 'auto', readOnly: true },
    dialog: 'dismiss',
    steps: [
      { wait: 400 },
      { updateOptions: { readOnly: false, unusualLineTerminators: 'off' }, wait: 400 },
      { updateOptions: { unusualLineTerminators: 'prompt' }, wait: 500 },
    ],
  },
  {
    name: 'sectionHeaders mark, region, block, string filter',
    value: [
      '// MARK: - First Section',
      'const a = 1;',
      '// #region Second Region',
      'const b = 2;',
      '// #endregion',
      '/* MARK: Block Head */',
      'const c = 3;',
      'const s = "MARK: Not Comment";',
    ].join('\n'),
    steps: [
      { wait: 1400 },
      { updateOptions: { minimap: { enabled: false, showMarkSectionHeaders: false, showRegionSectionHeaders: false } }, wait: 600 },
      { updateOptions: { minimap: { enabled: false, showMarkSectionHeaders: true, showRegionSectionHeaders: false } }, wait: 900 },
    ],
  },
  {
    name: 'view zones add, scroll, reveal, remove',
    value: lines(40),
    steps: [
      { wait: 300 },
      { act: ['addZones'], wait: 200 },
      { act: ['targetAt', [200, 90]], wait: 100 },
      { act: ['targetAt', [30, 90]], wait: 100 },
      { act: ['setScrollTop', 100], wait: 200 },
      { act: ['revealLine', 3], wait: 200 },
      { act: ['revealLineInCenter', 20], wait: 200 },
      { act: ['setScrollTop', 500], wait: 200 },
      { act: ['setScrollTop', 0], wait: 200 },
      { act: ['removeFirstZone'], wait: 200 },
      { act: ['invalidAccessor'], wait: 100 },
    ],
  },
  {
    name: 'view zones ordinal and layoutZone',
    value: lines(20),
    steps: [
      { wait: 300 },
      { act: ['addOrdinalZones'], wait: 200 },
      { act: ['layoutZoneA'], wait: 200 },
      { act: ['insertLineAtTop'], wait: 300 },
    ],
  },
  {
    name: 'view zones in hidden areas',
    value: [
      'function f() {',
      '  a();',
      '  b();',
      '  c();',
      '}',
      ...Array.from({ length: 20 }, (_, i) => `tail${i}();`),
    ].join('\n'),
    selections: [[1, 1, 1, 1]],
    steps: [
      { wait: 700 },
      { trigger: 'editor.fold', wait: 400 },
      { act: ['addHiddenZones'], wait: 300 },
      { trigger: 'editor.unfold', wait: 400 },
    ],
  },
  {
    name: 'sticky scroll indentation, partial last line, click',
    value: STICKY_VALUE,
    options: { stickyScroll: { defaultModel: 'indentationModel' } },
    steps: [
      { wait: 900 },
      { act: ['setScrollTop', 60], wait: 300 },
      { act: ['setScrollTop', 100], wait: 300 },
      { act: ['setScrollTop', 60], wait: 300 },
      { mouseClick: [150, 10], wait: 400 },
    ],
  },
  {
    name: 'sticky scroll outline model',
    value: [
      'class A {',
      '  method() {',
      '    one();',
      '    two();',
      '    three();',
      '    four();',
      '  }',
      '}',
      ...Array.from({ length: 30 }, (_, i) => `tail${i}();`),
    ].join('\n'),
    symbols: [{
      name: 'A', kind: 5, range: [1, 1, 8, 2], selection: [1, 7, 1, 8],
      children: [{
        name: 'method', kind: 6, range: [2, 3, 7, 4], selection: [2, 3, 2, 9],
        children: [],
      }],
    }],
    steps: [
      { wait: 1200 },
      { act: ['setScrollTop', 80], wait: 400 },
      { act: ['setScrollTop', 120], wait: 400 },
    ],
  },
  {
    name: 'sticky scroll options, focus commands, toggle inert',
    value: STICKY_VALUE,
    options: { stickyScroll: { defaultModel: 'indentationModel', maxLineCount: 1 } },
    steps: [
      { wait: 900 },
      { act: ['setScrollTop', 60], wait: 300 },
      { trigger: 'editor.action.toggleStickyScroll', wait: 300 },
      { trigger: 'editor.action.focusStickyScroll', wait: 200 },
      { act: ['focusStickyLine', 0], wait: 200 },
      { key: 'ArrowDown', wait: 200 },
      { key: 'Enter', wait: 400 },
      { updateOptions: { stickyScroll: { enabled: false } }, wait: 400 },
      { updateOptions: { stickyScroll: { enabled: true, defaultModel: 'indentationModel', scrollWithEditor: false } }, wait: 600 },
      { act: ['setScrollLeft', 40], wait: 300 },
    ],
  },
  {
    name: 'peek zone widget reserves height',
    value: lines(40, (i) => `call${i}();`),
    selections: [[3, 2, 3, 2]],
    definition: [10, 1, 10, 6],
    steps: [
      { wait: 600 },
      { trigger: 'editor.action.peekDefinition', wait: 900 },
      { key: 'Escape', wait: 500 },
    ],
  },
];

function diff(a, b, at = '') {
  const out = [];
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  // The scrolled-visible left edge is a measured glyph offset; the
  // two editors' font metrics can differ by a pixel.
  if (at.includes('scrolledVisible') && at.endsWith('.1')
    && typeof a === 'number' && typeof b === 'number'
    && Math.abs(a - b) <= 3) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      out.push(...diff(a[key], b[key], at ? `${at}.${key}` : key));
    }
    return out;
  }
  out.push(`${at}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
  return out;
}

// A middle click pastes the X primary selection, which the browser keeps
// across editors: without this, one editor's selection is what the other
// pastes. Both start from the same text.
async function seedPrimarySelection(page) {
  await page.evaluate(() => {
    const area = document.createElement('textarea');
    area.value = 'primary!';
    document.body.append(area);
    area.focus();
    area.select();
  });
  await page.keyboard.press('Shift+ArrowLeft');
  await page.evaluate(() => document.activeElement.remove());
}

async function runCase(page, side, c, dialogs) {
  dialogs.length = 0;
  await seedPrimarySelection(page);
  await page.evaluate(([s, cc]) => window.openCase(s, cc), [side, c]);
  const snapshots = [await page.evaluate((s) => window.snapshot(s), side)];
  for (const step of c.steps ?? []) {
    if (step.type) {
      await page.keyboard.type(step.type);
    } else if (step.key) {
      await page.keyboard.press(step.key);
    } else if (step.trigger) {
      const [id, payload] = Array.isArray(step.trigger)
        ? step.trigger : [step.trigger, undefined];
      await page.evaluate(([s, i, pl]) => window.editor(s).trigger('test', i, pl),
        [side, id, payload]);
    } else if (step.updateOptions) {
      await page.evaluate(([s, o]) => window.editor(s).updateOptions(o),
        [side, step.updateOptions]);
    } else if (step.act) {
      await page.evaluate(([s, name, arg]) => window.act(s, name, arg),
        [side, step.act[0], step.act[1]]);
    } else if (step.evalTheme) {
      await page.evaluate(([s, theme]) => window.setTheme(s, theme),
        [side, step.evalTheme]);
    } else if (step.mouseDown) {
      const [x, y, button] = step.mouseDown;
      await page.mouse.move(x, y);
      await page.mouse.down({ button });
    } else if (step.mouseMove) {
      await page.mouse.move(step.mouseMove[0], step.mouseMove[1]);
    } else if (step.mouseUp) {
      await page.mouse.up({ button: step.mouseUp });
    } else if (step.mouseClick) {
      await page.mouse.click(step.mouseClick[0], step.mouseClick[1]);
    }
    await page.waitForTimeout(step.wait ?? 250);
    const snapshot = await page.evaluate((s) => window.snapshot(s), side);
    if (step.bucket) {
      snapshot.scrollTop = snapshot.scrollTop > 0;
      snapshot.visibleRanges = null;
      snapshot.selections = null;
      snapshot.scrolledVisible = null;
      snapshot.sticky = null;
      // A middle-button release can paste the primary selection in
      // Monaco, replacing the drag selection; that is browser
      // behaviour, not middleScroll's.
      snapshot.value = null;
      snapshot.contentHeight = null;
    }
    snapshots.push(snapshot);
  }
  await page.evaluate((s) => window.close(s), side);
  return { snapshots, dialogs: [...dialogs] };
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  const filter = process.argv[2] ?? '';
  let failures = 0;
  let ran = 0;
  const dialogs = [];
  let dialogAction = 'dismiss';
  try {
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    page.on('dialog', async (dialog) => {
      dialogs.push({ type: dialog.type(), message: dialog.message() });
      if (dialogAction === 'accept') await dialog.accept();
      else await dialog.dismiss();
    });
    await page.goto(`http://localhost:${PORT}/tests/conformance/contrib2-page.html`);
    await page.evaluate(() => window.ready);
    for (const c of CASES) {
      if (filter && !c.name.includes(filter)) continue;
      ran++;
      dialogAction = c.dialog ?? 'dismiss';
      if (c.reload) {
        await page.goto(`http://localhost:${PORT}/tests/conformance/contrib2-page.html`);
        await page.evaluate(() => window.ready);
      }
      const monaco = await runCase(page, 'monaco', c, dialogs);
      if (c.reload) {
        await page.goto(`http://localhost:${PORT}/tests/conformance/contrib2-page.html`);
        await page.evaluate(() => window.ready);
      }
      const rustaco = await runCase(page, 'rustaco', c, dialogs);
      const diffs = diff(monaco, rustaco);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${c.name}`);
        for (const d of diffs.slice(0, 24)) console.log(' ', d.slice(0, 600));
      } else {
        console.log(`ok ${c.name}`);
      }
    }
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${ran} cases, ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
