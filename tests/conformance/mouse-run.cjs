// Mouse drag conformance (milestone 10): drag selection outside the
// editor (OUTSIDE_EDITOR targets, drag scrolling), drag-and-drop of a
// selection (`onMouseDrag`/`onMouseDrop`/`onMouseDropCanceled`, the
// runtime surface Monaco's editor widget exposes), and the public
// mouse event sequence around them, compared with Monaco by driving
// a real mouse on both sides. Held drags wait for their end state
// (selection at the document edge), so no timing is compared.
//
//   NODE_PATH="$HOME/workspace/tools/pw/node_modules" \
//   PLAYWRIGHT_BROWSERS_PATH="$HOME/workspace/tools/pw-browsers" \
//   node tests/conformance/mouse-run.cjs

const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');

const ROOT = path.join(__dirname, '../..');
const TYPES = {
  '.js': 'text/javascript', '.html': 'text/html', '.css': 'text/css',
  '.wasm': 'application/wasm', '.ttf': 'font/ttf', '.json': 'application/json',
};
const server = http.createServer((request, response) => {
  const pathname = decodeURIComponent(new URL(request.url, 'http://x').pathname);
  fs.readFile(path.join(ROOT, pathname), (error, data) => {
    if (error) response.statusCode = 404;
    else {
      response.setHeader('content-type',
        TYPES[path.extname(pathname)] ?? 'application/octet-stream');
    }
    response.end(data);
  });
});

async function runSide(browser, port, side) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 900 } });
  const results = {};
  try {
    await page.goto(`http://localhost:${port}/tests/conformance/model-page.html?side=${side}`);
    await page.waitForFunction(() => window.runCase);
    const rect = await page.evaluate(async () => {
      const api = window.api;
      const host = document.createElement('div');
      host.style.cssText = 'width:600px;height:300px;margin:100px;';
      document.body.append(host);
      window.__value = Array.from({ length: 100 },
        (_, i) => `line ${i + 1} abcdefghij klmnop`).join('\n');
      const ed = api.editor.create(host, {
        value: window.__value, language: 'plaintext',
        automaticLayout: false, editContext: false,
        occurrencesHighlight: 'off',
      });
      window.__ed = ed;
      window.__events = [];
      for (const name of ['onMouseDown', 'onMouseMove', 'onMouseUp',
        'onMouseLeave', 'onMouseDrag', 'onMouseDrop', 'onMouseDropCanceled']) {
        if (typeof ed[name] === 'function') {
          ed[name]((e) => {
            const t = e && e.target;
            window.__events.push([
              name, t ? t.type : t,
              t && t.position ? [t.position.lineNumber, t.position.column] : null,
              t ? t.mouseColumn : null,
              t?.outsidePosition ?? null, t?.outsideDistance ?? null,
              t ? Object.keys(t).sort() : null,
              t?.detail ?? null,
            ]);
          });
        }
      }
      await new Promise((resolve) => setTimeout(resolve, 300));
      const r = host.getBoundingClientRect();
      return { left: r.left, top: r.top };
    });
    const { left, top } = rect;
    const reset = async (selection) => {
      await page.evaluate((sel) => {
        const ed = window.__ed;
        ed.setValue(window.__value);
        ed.setScrollTop(0);
        ed.setScrollLeft(0);
        if (sel) ed.setSelection(sel);
        ed.focus();
        window.__events.length = 0;
      }, selection ?? null);
      await page.waitForTimeout(150);
    };
    const snap = () => page.evaluate(() => {
      const ed = window.__ed;
      const sel = ed.getSelection();
      return {
        sel: sel && [sel.selectionStartLineNumber, sel.selectionStartColumn,
          sel.positionLineNumber, sel.positionColumn],
        events: window.__events.splice(0),
        mouseStyle: ed.getOption(window.api.editor.EditorOption.mouseStyle),
        dndDecorations: document.querySelectorAll('.dnd-target').length,
        head: ed.getValue().split('\n').slice(0, 6),
        dragSurface: ['onMouseDrag', 'onMouseDrop', 'onMouseDropCanceled']
          .map((name) => typeof ed[name]),
      };
    });
    const waitSelection = (line, column) => page.waitForFunction(
      ([l, c]) => {
        const sel = window.__ed.getSelection();
        return sel && sel.positionLineNumber === l && sel.positionColumn === c;
      }, [line, column], { timeout: 10000 });

    // Drag selection below the editor, held until it reaches the
    // end of the document, then released outside.
    await reset();
    await page.mouse.move(left + 150, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 200, top + 90);
    await page.mouse.move(left + 200, top + 380);
    await waitSelection(100, 27);
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.dragSelectBelow = await snap();

    // Drag selection above the editor, held to the document start.
    await reset();
    await page.mouse.move(left + 150, top + 180);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 200, top - 60);
    await waitSelection(1, 1);
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.dragSelectAbove = await snap();

    // Drag selection out to the left, then to the right.
    await reset();
    await page.mouse.move(left + 150, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left - 60, top + 100);
    await waitSelection(6, 1);
    await page.mouse.move(left + 700, top + 100);
    await waitSelection(6, 25);
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.dragSelectLeftRight = await snap();

    // Plain moves: leave, move outside, re-enter.
    await reset();
    await page.mouse.move(left + 200, top + 60);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.move(left + 200, top + 380);
    await page.mouse.move(left + 200, top + 420);
    await page.mouse.move(left + 200, top + 60);
    results.plainLeaveEnter = await snap();

    // Gutter (line numbers) drag below, held to the document end.
    await reset();
    await page.mouse.move(left + 10, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 200, top + 380);
    await page.waitForFunction(() => {
      const sel = window.__ed.getSelection();
      return sel && sel.positionLineNumber === 100;
    }, null, { timeout: 10000 });
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.gutterDragBelow = await snap();

    // Drag-and-drop targets on all four sides, then Escape cancels.
    await reset({ startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 10 });
    await page.mouse.move(left + 100, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 110, top + 30);
    await page.mouse.move(left + 200, top - 60);
    await page.mouse.move(left - 60, top + 100);
    await page.mouse.move(left + 700, top + 100);
    await page.mouse.move(left + 200, top + 380);
    results.dndOutsideTargets = await snap();
    await page.keyboard.press('Escape');
    // Releasing pointer capture outside the editor leaves it; the
    // browser delivers that leave asynchronously on the Monaco side.
    await page.waitForFunction(
      () => window.__events.some(([name]) => name === 'onMouseLeave'),
      null, { timeout: 5000 });
    await page.mouse.move(left + 200, top + 60);
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.dndEscapeCancel = await snap();

    // Drag-and-drop move inside the editor, then undo.
    await reset({ startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 10 });
    await page.mouse.move(left + 100, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 110, top + 30);
    await page.mouse.move(left + 150, top + 110);
    results.dndDragInside = await snap();
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.dndDropInside = await snap();
    await page.evaluate(() => window.__ed.trigger('test', 'undo'));
    await page.waitForTimeout(100);
    results.dndUndo = await snap();

    // Drag-and-drop copy with the trigger modifier held.
    await reset({ startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 10 });
    await page.mouse.move(left + 100, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.move(left + 110, top + 30);
    await page.keyboard.down('Control');
    await page.mouse.move(left + 150, top + 110);
    results.dndCopyDrag = await snap();
    await page.mouse.up();
    await page.keyboard.up('Control');
    await page.waitForTimeout(100);
    results.dndCopyDrop = await snap();

    // A click on a selection without dragging drops in place and
    // keeps the selection; a click elsewhere collapses as usual.
    await reset({ startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 10 });
    await page.mouse.move(left + 100, top + 30);
    await page.evaluate(() => { window.__events.length = 0; });
    await page.mouse.down();
    await page.mouse.up();
    await page.waitForTimeout(100);
    results.clickOnSelection = await snap();
  } finally {
    await page.close();
  }
  return results;
}

async function main() {
  await new Promise((resolve) => server.listen(0, resolve));
  const port = server.address().port;
  const browser = await chromium.launch();
  try {
    const monaco = await runSide(browser, port, 'monaco');
    const rustaco = await runSide(browser, port, 'rustaco');
    let same = 0;
    const names = Object.keys(monaco);
    for (const name of names) {
      const a = JSON.stringify(monaco[name]);
      const b = JSON.stringify(rustaco[name]);
      if (a === b) same++;
      else {
        process.exitCode = 1;
        console.log(`differs: ${name}\n  monaco:  ${a}\n  rustaco: ${b}`);
      }
    }
    console.log(`mouse: ${same}/${names.length} drag cases match Monaco`);
  } finally {
    await browser.close();
    server.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
