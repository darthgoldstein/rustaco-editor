// Checks that the demo renders only a window of lines for large documents.
// Serve web/ first (npm run serve), then:
//   NODE_PATH=$(npm root -g) node tests/e2e/virtualization.e2e.cjs
const { chromium } = require('playwright');
const assert = require('node:assert/strict');

const URL = process.env.RUSTACO_URL || 'http://localhost:8765/index.html';
const LINES = 100_000;

(async () => {
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 900, height: 520 } });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  await page.goto(URL);
  await page.waitForFunction(() => window.editor);

  await page.evaluate((n) => {
    const text = Array.from({ length: n }, (_, i) => `line ${i + 1}: ${'x'.repeat(i % 40)}`).join('\n');
    editor.setValue(text);
  }, LINES);

  const domLines = () => page.locator('.rustaco-line').count();
  const rendered = await domLines();
  assert.ok(rendered > 0 && rendered < 200, `expected a window of lines, got ${rendered}`);

  // The last line can be scrolled up to the top.
  const [height, viewport] = await page.evaluate(() => {
    const { scrollHeight, clientHeight } = document.querySelector('.rustaco-scroller');
    return [scrollHeight, clientHeight];
  });
  assert.ok(Math.abs(height - ((LINES - 1) * 20 + viewport)) <= 10, `unexpected scroll height ${height} for ${viewport}`);

  // Jump far down and check the window follows, with the target line in the DOM.
  await page.evaluate(() => editor.revealLineInCenter(50_000));
  await page.waitForFunction(() => document.querySelector('.rustaco-line[data-line="50000"]'));
  assert.ok((await domLines()) < 200, 'window must stay small after jumping');

  // Typing far from the top edits the right line and keeps it visible.
  await page.evaluate(() => editor.setPosition({ lineNumber: 50_000, column: 1 }));
  await page.locator('textarea.rustaco-input').focus();
  await page.keyboard.type('>>');
  const edited = await page.evaluate(() => editor.getModel().getLineContent(50_000));
  assert.ok(edited.startsWith('>>line 50000'), `unexpected content: ${edited}`);
  await page.waitForFunction(() => document.querySelector('.rustaco-line[data-line="50000"]')?.textContent.startsWith('>>'));

  // A selection that starts above the window and ends below it draws only the visible part.
  await page.evaluate(() =>
    editor.setSelection({ startLineNumber: 49_990, startColumn: 1, endLineNumber: 50_010, endColumn: 1 }),
  );
  const selBoxes = await page.locator('.rustaco-selection').count();
  assert.ok(selBoxes > 0, 'expected selection boxes for the visible part of the selection');
  assert.ok(selBoxes < 200, `selection drew too many boxes: ${selBoxes}`);

  // Scroll back to the top: the window moves and the first line is rendered.
  await page.evaluate(() => editor.revealLine(1));
  await page.waitForFunction(() => document.querySelector('.rustaco-line[data-line="1"]'));
  assert.equal(await page.evaluate(() => editor.getModel().getLineCount()), LINES);

  // Clicking near the bottom of the viewport maps to a line in the window.
  await page.evaluate(() => editor.setSelection({ startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }));
  const box = await page.locator('.rustaco-scroller').boundingBox();
  await page.mouse.click(box.x + 50, box.y + box.height - 10);
  const pos = await page.evaluate(() => editor.getPosition());
  assert.ok(pos.lineNumber > 1 && pos.lineNumber < 100, `click mapped to line ${pos.lineNumber}`);

  assert.deepEqual(errors, [], 'no page errors');
  console.log(`ok: ${LINES} lines, ${rendered} rendered at start, ${selBoxes} selection boxes`);
  await browser.close();
})().catch((e) => {
  console.error('FAILED', e);
  process.exit(1);
});
