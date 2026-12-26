// Milestone 6 view conformance: DOM snapshot + pixel + event-trace gates
// (PORT_PLAN section 4). Monaco and Rustaco render the same cases, each
// on its own page (both inject `.monaco-colors` variables; a shared
// page contaminates the theme comparison); the snapshot compares
// observable structure (root classes/role, rendered line text and
// token span classes, line numbers, cursor/selection counts,
// aria-label, focus), screenshots are compared pixel by pixel with
// the differing-pixel count reported per case (cases in
// PIXEL_EXACT_CASES are enforced exact), and keyboard/mouse steps
// compare the editor event trace and resulting state.
//
//   node tests/conformance/view-run.cjs   # exit 1 on any mismatch
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8791);

const many = Array.from({ length: 200 }, (_, i) => `line ${i + 1} const x${i} = ${i};`).join('\n');
const cases = [
  { name: 'basic rust', value: 'fn main() {\n    let x = 1;\n}', language: 'rust', selections: [[1, 1, 1, 1]] },
  { name: 'selection', value: 'hello world\nsecond line', selections: [[1, 2, 1, 8]] },
  { name: 'multi cursor', value: 'aaa\nbbb\nccc', selections: [[1, 2, 1, 2], [3, 3, 3, 3]] },
  { name: 'line numbers off', value: 'one\ntwo', options: { lineNumbers: 'off' }, selections: [[1, 1, 1, 1]] },
  { name: 'relative line numbers', value: many, options: { lineNumbers: 'relative' }, selections: [[5, 1, 5, 1]] },
  { name: 'scrolled', value: many, language: 'javascript', scrollTop: 1000, selections: [[60, 3, 60, 3]] },
  { name: 'word wrap', value: 'a very long line that should wrap at the editor width boundary indeed yes it should wrap', options: { wordWrap: 'on' }, selections: [[1, 1, 1, 1]] },
  { name: 'light theme', value: 'const a = "hi";', language: 'javascript', theme: 'vs', selections: [[1, 1, 1, 1]] },
  { name: 'decorations', value: 'hello world\nfoo bar', selections: [[1, 1, 1, 1]],
    decorations: [{ range: [1, 1, 1, 6], options: { inlineClassName: 'my-inline' } },
                  { range: [2, 1, 2, 4], options: { glyphMarginClassName: 'my-glyph' } }] },
  { name: 'empty', value: '', selections: [[1, 1, 1, 1]] },
  { name: 'tabs', value: '\tindented\n\t\ttwice', selections: [[1, 2, 1, 2]] },
];

// Cases measured pixel-exact against Monaco (milestone 9 slice 4);
// a regression in any of them fails the gate. The remaining cases
// report their differing-pixel count; see PORT_PLAN section 4 for
// the recorded causes.
const PIXEL_EXACT_CASES = new Set([
  'basic rust', 'selection', 'multi cursor', 'line numbers off',
  'relative line numbers', 'scrolled', 'word wrap', 'light theme',
  'decorations', 'empty', 'tabs',
]);

async function pixelDiff(page, a, b) {
  return page.evaluate(async ([a64, b64]) => {
    const load = (data) => new Promise((resolve, reject) => {
      const img = new Image();
      img.onload = () => resolve(img);
      img.onerror = reject;
      img.src = 'data:image/png;base64,' + data;
    });
    const [ia, ib] = await Promise.all([load(a64), load(b64)]);
    const canvas = document.createElement('canvas');
    canvas.width = ia.width; canvas.height = ia.height;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(ia, 0, 0);
    const da = ctx.getImageData(0, 0, ia.width, ia.height).data;
    ctx.clearRect(0, 0, ia.width, ia.height);
    ctx.drawImage(ib, 0, 0);
    const db = ctx.getImageData(0, 0, ia.width, ia.height).data;
    let differing = 0;
    for (let i = 0; i < da.length; i += 4) {
      if (da[i] !== db[i] || da[i + 1] !== db[i + 1] || da[i + 2] !== db[i + 2]) differing++;
    }
    return differing;
  }, [a.toString('base64'), b.toString('base64')]);
}

function diff(a, b, pathName, out) {
  if (JSON.stringify(a) === JSON.stringify(b)) return;
  if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) {
    out.push(`${pathName}: monaco=${JSON.stringify(a)} rustaco=${JSON.stringify(b)}`);
    return;
  }
  for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) diff(a[k], b[k], `${pathName}.${k}`, out);
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  let pixelExact = 0;
  try {
    const pages = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage({ viewport: { width: 700, height: 700 }, deviceScaleFactor: 1 });
      page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') console.error('console', side, m.type(), m.text()); });
      page.on('pageerror', (e) => { failed++; console.error('page error:', side, e.message); });
      await page.goto(`http://localhost:${PORT}/tests/conformance/view-page.html?side=${side}`);
      await page.waitForFunction(() => window.open && window.ready);
      await page.evaluate(() => window.open({ value: 'x', language: 'javascript' }));
      pages[side] = page;
    }
    await pages.monaco.waitForTimeout(1200);

    for (const c of cases) {
      const snaps = {};
      const shots = {};
      for (const side of ['monaco', 'rustaco']) {
        const page = pages[side];
        await page.evaluate((cc) => window.open(cc), c);
        await page.waitForTimeout(250);
        // Settle to a deterministic phase: cursor in its visible
        // blink phase and scrollbars finished fading (both sides
        // blink/fade on timers; comparing mid-phase would measure
        // the clock, not the painting).
        await page.waitForFunction(() => {
          const bar = document.querySelector('.scrollbar.vertical');
          return !bar || getComputedStyle(bar).opacity === '0';
        }, null, { timeout: 5000 }).catch(() => {});
        // Screenshot at the start of the cursor's visible blink
        // phase, and retake if the phase flipped while the
        // screenshot was being captured (a slow capture under
        // load can cross the 500ms boundary).
        const cursorVisible = () => page.evaluate(() => {
          const el = document.querySelector('.cursor');
          return !el || getComputedStyle(el).visibility !== 'hidden';
        });
        for (let attempt = 0; attempt < 3; attempt++) {
          await page.evaluate(async () => {
            const visible = () => {
              const el = document.querySelector('.cursor');
              return !el || getComputedStyle(el).visibility !== 'hidden';
            };
            const deadline = Date.now() + 2500;
            while (visible() && Date.now() < deadline) {
              await new Promise((r) => setTimeout(r, 5));
            }
            while (!visible() && Date.now() < deadline) {
              await new Promise((r) => setTimeout(r, 5));
            }
          });
          shots[side] = await page.screenshot({
            clip: { x: 0, y: 0, width: 600, height: 300 },
          });
          if (await cursorVisible()) break;
        }
        snaps[side] = await page.evaluate(() => window.snapshot());
      }
      // Root class: compare theme/focus/showUnused tokens, not exact string
      // (Monaco adds editor-specific classes; recorded in PORT_PLAN).
      const norm = (snap) => ({
        ...snap,
        rootClass: (snap.rootClass || '').split(' ')
          .filter((t) => ['monaco-editor', 'vs', 'vs-dark', 'hc-black', 'hc-light', 'focused', 'showUnused', 'showDeprecated'].includes(t))
          .sort().join(' '),
        lines: snap.lines.filter((l) => l.text !== '' || true),
      });
      const problems = [];
      diff(norm(snaps.monaco), norm(snaps.rustaco), c.name, problems);
      const differing = await pixelDiff(pages.monaco, shots.monaco, shots.rustaco);
      const samePixels = differing === 0;
      if (samePixels) pixelExact++;
      if (PIXEL_EXACT_CASES.has(c.name) && !samePixels) {
        problems.push(`${c.name}: pixel-exact case differs in ${differing} pixels`);
      }
      if (problems.length) {
        failed++;
        console.log(`FAIL ${c.name} (pixels ${samePixels ? 'exact' : differing + ' differ'})`);
        for (const p of problems.slice(0, 12)) console.log('  ' + p.slice(0, 300));
      } else {
        console.log(`ok ${c.name} (pixels ${samePixels ? 'exact' : differing + ' differ'})`);
      }
    }

    // Event trace: keyboard + mouse steps on both sides.
    const traceCase = { name: 'event trace', value: 'hello world\nsecond line here', selections: [[1, 1, 1, 1]] };
    const traces = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = pages[side];
      await page.evaluate((cc) => window.open(cc), traceCase);
      await page.waitForTimeout(200);
      await page.evaluate(() => window.clearTrace());
      const box = await page.locator(`#${side}`).boundingBox();
      await page.mouse.click(box.x + 120, box.y + 30);
      await page.keyboard.type('X');
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('Shift+ArrowRight');
      await page.keyboard.press('Control+z');
      await page.waitForTimeout(200);
      traces[side] = await page.evaluate(() => window.snapshot());
    }
    const problems = [];
    diff({ value: traces.monaco.value, sels: traces.monaco.sels, trace: traces.monaco.trace },
         { value: traces.rustaco.value, sels: traces.rustaco.sels, trace: traces.rustaco.trace },
         'event trace', problems);
    if (problems.length) {
      failed++;
      console.log('FAIL event trace');
      for (const p of problems.slice(0, 12)) console.log('  ' + p.slice(0, 300));
    } else console.log('ok event trace');

    // JavaScript code-action actions: refactor/source become
    // supported once the language's code-action provider
    // registers (Monaco registers it asynchronously on language
    // encounter/focus), and supported actions keep Monaco's
    // registration order.
    const jsFlags = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = pages[side];
      await page.evaluate(() => window.open({
        value: 'const x = 1;\nconsole.log(x);', language: 'javascript',
        selections: [[1, 1, 1, 1]],
      }));
      await page.waitForTimeout(900);
      jsFlags[side] = await page.evaluate(async () => {
        const api = await window.ready;
        const editor = api.editor.getEditors().at(-1);
        const ids = editor.getSupportedActions().map((a) => a.id);
        let hash = 0;
        for (const ch of ids.join('\n')) {
          hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
        }
        return {
          flags: ['refactor', 'sourceAction', 'organizeImports', 'autoFix', 'fixAll']
            .map((id) => editor.getAction(`editor.action.${id}`)?.isSupported()),
          supported: [ids.length, hash],
        };
      });
    }
    if (JSON.stringify(jsFlags.monaco) !== JSON.stringify(jsFlags.rustaco)) {
      failed++;
      console.log('FAIL javascript code-action actions');
      console.log('  monaco=' + JSON.stringify(jsFlags.monaco)
        + ' rustaco=' + JSON.stringify(jsFlags.rustaco));
    } else console.log('ok javascript code-action actions');
    // Aggregate entry points and locale data: web/index.js and
    // web/register.all.js expose Monaco's vs/index.js shape
    // (minus the AMD-only lsp extra), and installing the German
    // NLS table localizes every built-in action label.
    const aggregate = {};
    aggregate.monaco = await pages.monaco.evaluate(async () => {
      const api = await window.ready;
      return {
        keys: Object.keys(api).filter((k) => k !== 'lsp').sort(),
        languages: api.languages.getLanguages().length,
        namespaces: ['css', 'html', 'json', 'typescript']
          .map((k) => typeof api[k]),
      };
    });
    aggregate.rustaco = await pages.rustaco.evaluate(async () => {
      const api = await window.ready;
      const host = document.createElement('div');
      host.style.cssText = 'width:600px;height:300px';
      document.body.append(host);
      const editor = api.editor.create(host, {
        value: 'hello', language: 'plaintext',
        minimap: { enabled: false }, editContext: false,
      });
      const english = editor.getActions().map((a) => a.label);
      await import('/web/pinned/vs/nls/lang/de.js');
      const german = editor.getActions().map((a) => a.label);
      const refactor = editor.getAction('editor.action.refactor').label;
      editor.dispose();
      host.remove();
      const index = await import('/web/index.js');
      const registerAll = await import('/web/register.all.js');
      return {
        keys: Object.keys(index).filter((k) => k !== 'ready').sort(),
        languages: api.languages.getLanguages().length,
        namespaces: ['css', 'html', 'json', 'typescript']
          .map((k) => typeof index[k]),
        registerKeys: Object.keys(registerAll).sort(),
        localized: german.filter((label, i) => label !== english[i]).length,
        actions: german.length,
        refactor,
      };
    });
    const aggregateProblems = [];
    diff(aggregate.monaco, {
      keys: aggregate.rustaco.keys,
      languages: aggregate.rustaco.languages,
      namespaces: aggregate.rustaco.namespaces,
    }, 'aggregate', aggregateProblems);
    if (JSON.stringify(aggregate.rustaco.registerKeys)
        !== JSON.stringify(['css', 'html', 'json', 'typescript'])) {
      aggregateProblems.push('register.all keys: '
        + JSON.stringify(aggregate.rustaco.registerKeys));
    }
    if (aggregate.rustaco.localized !== aggregate.rustaco.actions) {
      aggregateProblems.push(`german labels localized `
        + `${aggregate.rustaco.localized} of ${aggregate.rustaco.actions}`);
    }
    if (aggregate.rustaco.refactor !== 'Refactoring durchführen...') {
      aggregateProblems.push('german refactor label: '
        + aggregate.rustaco.refactor);
    }
    if (aggregateProblems.length) {
      failed++;
      console.log('FAIL aggregate and locale');
      for (const p of aggregateProblems.slice(0, 12)) console.log('  ' + p.slice(0, 300));
    } else console.log('ok aggregate and locale');
    console.log(`view: ${cases.length + 3 - failed} of ${cases.length + 3} cases match Monaco (pixel-exact ${pixelExact}/${cases.length})`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main();
