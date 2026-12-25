// Milestone 8 markdown conformance: pinned marked+DOMPurify rendering
// through the hover widget, Monaco against Rustaco in separate pages.
//
//   node tests/conformance/markdown-run.cjs
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8795);
const cases = [
  { name: 'inline', markdown: { value: 'Hello **bold**, *em*, `code`, ~~gone~~ and [a link](https://example.com "title").' } },
  { name: 'headings and lists', markdown: { value: '# Title\n\n- one\n- two\n  - nested\n\n1. first\n2. second\n\n---\n\n> quoted **text**' } },
  { name: 'table', markdown: { value: '| A | B |\n|---|---:|\n| 1 | 2 |\n| *x* | `y` |' } },
  { name: 'task list', markdown: { value: '- [ ] todo\n- [x] done' } },
  { name: 'code block', markdown: { value: 'Before\n\n```js\nconst x = 1; // hi\n```\n\nAfter' } },
  { name: 'code block no language', markdown: { value: '```\nplain <code> & stuff\n```' } },
  { name: 'raw html unsupported', markdown: { value: 'a <b>bold</b> <script>alert(1)</script> b' } },
  { name: 'raw html supported', markdown: { value: 'a <b>bold</b> <span style="color:#f00">red</span> <script>alert(1)</script> b', supportHtml: true } },
  { name: 'untrusted command link', markdown: { value: '[run](command:editor.action.showHover) and [web](https://example.com)' } },
  { name: 'trusted command link', markdown: { value: '[run](command:editor.action.showHover?%5B1%5D)', isTrusted: true } },
  { name: 'dangerous links', markdown: { value: '[x](javascript:alert(1)) [y](data:text/html,hi) [z](file:///tmp/a.txt)' } },
  { name: 'image', markdown: { value: '![alt text](https://example.com/i.png "pic")' } },
  { name: 'theme icons', markdown: { value: '$(check) done $(warning) careful', supportThemeIcons: true } },
  { name: 'entities and escapes', markdown: { value: 'a &amp; b &lt;tag&gt; \\*not em\\* &nbsp;end' } },
  { name: 'alert', markdown: { value: '> [!NOTE]\n> Something to note.', supportAlertSyntax: true } },
  { name: 'definition list-ish', markdown: { value: 'Term\n: definition\n\n`code` and <kbd>Ctrl</kbd>' } },
];

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
  let failed = 0;
  try {
    const pages = {};
    for (const side of ['monaco', 'rustaco']) {
      const page = await browser.newPage({ viewport: { width: 800, height: 500 }, deviceScaleFactor: 1 });
      page.on('pageerror', (e) => { failed++; console.error('page error:', side, e.message); });
      await page.goto(`http://localhost:${PORT}/tests/conformance/markdown-page.html?side=${side}`);
      await page.waitForFunction(() => window.show);
      pages[side] = page;
    }
    for (const c of cases) {
      const results = {};
      for (const side of ['monaco', 'rustaco']) {
        results[side] = await pages[side].evaluate((md) => window.show(md), c.markdown);
      }
      if (JSON.stringify(results.monaco) === JSON.stringify(results.rustaco)) {
        console.log(`ok ${c.name}`);
      } else {
        failed++;
        console.log(`FAIL ${c.name}`);
        console.log('  monaco:  ' + JSON.stringify(results.monaco).slice(0, 600));
        console.log('  rustaco: ' + JSON.stringify(results.rustaco).slice(0, 600));
      }
    }
    console.log(`markdown: ${cases.length - failed} of ${cases.length} cases match Monaco`);
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main();
