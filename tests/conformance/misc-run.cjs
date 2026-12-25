// Milestone 7 small-contrib conformance: scripted cases against Monaco.
//
//   node tests/conformance/misc-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8352);

const CASES = [
  {
    name: 'comment: toggle line comment',
    value: 'const a = 1;\n  const b = 2;',
    selections: [[1, 1, 2, 3]],
    steps: [
      { wait: 600 },
      { trigger: 'editor.action.commentLine' },
      { trigger: 'editor.action.commentLine' },
      { trigger: 'editor.action.addCommentLine' },
      { trigger: 'editor.action.removeCommentLine' },
      { key: 'Control+/' },
    ],
  },
  {
    name: 'comment: block comment and empty lines',
    value: 'const a = 1;\n\nconst b = 2;',
    selections: [[1, 7, 1, 8]],
    steps: [
      { wait: 600 },
      { trigger: 'editor.action.blockComment' },
      { trigger: 'editor.action.blockComment' },
      { setSelections: [[1, 1, 3, 1]] },
      { trigger: 'editor.action.commentLine' },
    ],
  },
  {
    name: 'comment: python and plaintext fallback',
    language: 'python',
    value: 'x = 1',
    selections: [[1, 1, 1, 1]],
    steps: [
      { wait: 600 },
      { trigger: 'editor.action.commentLine' },
      { trigger: 'editor.action.blockComment' },
    ],
  },
  {
    name: 'bracketMatching: jump, select, remove, decorations',
    value: 'f(a, [b], {c})',
    selections: [[1, 6, 1, 6]],
    steps: [
      { wait: 200 },
      { trigger: 'editor.action.jumpToBracket' },
      { trigger: 'editor.action.jumpToBracket' },
      { setSelections: [[1, 3, 1, 3]] },
      { trigger: 'editor.action.selectToBracket' },
      { setSelections: [[1, 3, 1, 3]] },
      { trigger: ['editor.action.selectToBracket', { selectBrackets: false }] },
      { setSelections: [[1, 7, 1, 7]] },
      { trigger: 'editor.action.removeBrackets' },
    ],
  },
  {
    name: 'smartSelect: expand and shrink',
    value: 'foo(barBaz, qux)',
    selections: [[1, 6, 1, 6]],
    steps: [
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.shrink', wait: 200 },
      { trigger: 'editor.action.smartSelect.shrink', wait: 200 },
    ],
  },
  {
    name: 'smartSelect: selection range provider',
    value: 'hello world',
    selections: [[1, 3, 1, 3]],
    selectionRanges: [[1, 1, 1, 6], [1, 1, 1, 12]],
    steps: [
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.expand', wait: 200 },
      { trigger: 'editor.action.smartSelect.shrink', wait: 200 },
    ],
  },
  {
    name: 'gotoError: marker navigation',
    value: 'aaa\nbbb\nccc',
    selections: [[1, 1, 1, 1]],
    markers: [
      { severity: 8, message: 'first error', range: [1, 2, 1, 3],
        source: 'ts', code: '1001',
        related: [{ message: 'see here', range: [2, 1, 2, 2] }] },
      { severity: 4, message: 'a warning', range: [2, 1, 2, 4] },
      { severity: 8, message: 'second error', range: [3, 2, 3, 3] },
    ],
    steps: [
      { trigger: 'editor.action.marker.nextInFiles' },
      { trigger: 'editor.action.marker.nextInFiles' },
      { trigger: 'editor.action.marker.nextInFiles' },
      { trigger: 'editor.action.marker.prevInFiles' },
      { key: 'ArrowDown' },
      { key: 'Escape' },
    ],
  },
  {
    name: 'fontZoom and toggleTabFocusMode',
    value: 'x',
    selections: [[1, 1, 1, 1]],
    steps: [
      { trigger: 'editor.action.fontZoomIn' },
      { trigger: 'editor.action.fontZoomIn' },
      { trigger: 'editor.action.fontZoomOut' },
      { trigger: 'editor.action.fontZoomReset' },
      { trigger: 'editor.action.toggleTabFocusMode' },
      { trigger: 'editor.action.toggleTabFocusMode' },
    ],
  },
  {
    name: 'placeholderText',
    value: '',
    options: { placeholder: 'Type here…' },
    steps: [
      { type: 'a' },
      { key: 'Backspace' },
      { updateOptions: { placeholder: 'Other' } },
    ],
  },
  {
    name: 'readOnlyMessage and message',
    value: 'locked',
    selections: [[1, 1, 1, 1]],
    options: { readOnly: true },
    steps: [
      { type: 'x', wait: 200 },
      { key: 'Escape', wait: 200 },
    ],
  },
  {
    name: 'unicodeHighlighter',
    value: 'a\u200bb \u0430bc',
    selections: [[1, 1, 1, 1]],
    steps: [{ wait: 300 }],
  },
  {
    name: 'unicode banner reserves layout height',
    value: 'é'.repeat(400),
    selections: [[1, 1, 1, 1]],
    steps: [{ wait: 600 }],
  },
  {
    name: 'inPlaceReplace: number navigation',
    value: 'width: 10px;',
    language: 'css',
    selections: [[1, 8, 1, 10]],
    steps: [
      { trigger: 'editor.action.inPlaceReplace.down', wait: 200 },
      { trigger: 'editor.action.inPlaceReplace.up', wait: 200 },
    ],
  },
  {
    name: 'snippet commands',
    value: '',
    selections: [[1, 1, 1, 1]],
    steps: [
      { eval: 'insertSnippet' },
      { trigger: 'jumpToNextSnippetPlaceholder' },
      { trigger: 'jumpToPrevSnippetPlaceholder' },
      { trigger: 'leaveSnippet' },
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
    } else if (step.setSelections) {
      await page.evaluate(([s, sels]) => {
        const editor = window.editor(s);
        editor.focus();
        editor.setSelections(sels.map(([al, ac, pl, pc]) => ({
          selectionStartLineNumber: al, selectionStartColumn: ac,
          positionLineNumber: pl, positionColumn: pc,
        })));
      }, [side, step.setSelections]);
    } else if (step.eval === 'insertSnippet') {
      await page.evaluate((s) => {
        const editor = window.editor(s);
        editor.focus();
        editor.getContribution('snippetController2')
          .insert('foo($1, $2)$0');
      }, side);
    }
    await page.waitForTimeout(step.wait ?? 250);
    snapshots.push(await page.evaluate((s) => window.snapshot(s), side));
  }
  await page.evaluate((s) => window.close(s), side);
  return snapshots;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  const filter = process.argv[2] ?? '';
  let failures = 0;
  let ran = 0;
  try {
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/misc-page.html`);
    await page.evaluate(() => window.ready);
    for (const c of CASES) {
      if (filter && !c.name.includes(filter)) continue;
      ran++;
      const monaco = await runCase(page, 'monaco', c);
      const rustaco = await runCase(page, 'rustaco', c);
      const diffs = diff(monaco, rustaco);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${c.name}`);
        for (const d of diffs.slice(0, 16)) console.log(' ', d.slice(0, 500));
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
