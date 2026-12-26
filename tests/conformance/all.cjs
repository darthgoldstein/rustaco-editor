// Runs every conformance suite and the bindings test, a few at a time, each with a port of its own. Exit 1 when one fails.
//
//   node tests/conformance/all.cjs [suite ...]      # `action`, `type`, ... Default: all of them
//   JOBS=1 node tests/conformance/all.cjs           # one at a time
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

// The slow suites run in parts. They mostly wait for timers of Monaco, so there can be more of them than processors.
const PARTS = { action: 12, tokens: 4, type: 3, enter: 2 };

const suites = fs.readdirSync(__dirname)
  .filter((file) => file.endsWith('-run.cjs'))
  .map((file) => ({ name: file.slice(0, -'-run.cjs'.length), args: [path.join(__dirname, file)] }));
suites.push({ name: 'run', args: [path.join(__dirname, 'run.cjs')] });
suites.push({ name: 'bindings', args: ['--test', path.join(__dirname, '../js/bindings.test.cjs')] });

const wanted = process.argv.slice(2);
const queue = suites
  .filter((suite) => !wanted.length || wanted.includes(suite.name))
  .flatMap((suite) => Array.from({ length: PARTS[suite.name] ?? 1 }, (_, i) => ({ ...suite, part: `${i}/${PARTS[suite.name] ?? 1}` })))
  .sort((a, b) => (PARTS[b.name] ?? 1) - (PARTS[a.name] ?? 1));
let failed = 0;
let port = 8900;

function runSuite({ name, args, part }) {
  return new Promise((resolve) => {
    const start = Date.now();
    const child = spawn(process.execPath, args, { env: { ...process.env, PORT: String(port++), SHARD: part } });
    let output = '';
    child.stdout.on('data', (data) => { output += data; });
    child.stderr.on('data', (data) => { output += data; });
    child.on('close', (code) => {
      const seconds = Math.round((Date.now() - start) / 1000);
      const lines = output.trim().split('\n');
      const summary = name === 'bindings' ? lines.filter((l) => /^. (pass|fail) /.test(l)).join(' ') : lines.at(-1);
      console.log(`${code ? 'FAIL' : 'ok'} ${name}${part === '0/1' ? '' : ` ${part}`} (${seconds} s): ${summary}`);
      if (code) {
        failed++;
        console.log(lines.slice(0, 40).join('\n'));
      }
      resolve();
    });
  });
}

async function worker() {
  while (queue.length) await runSuite(queue.shift());
}

const workers = Number(process.env.JOBS) || Math.max(1, Math.min(20, os.availableParallelism() * 5));
Promise.all(Array.from({ length: workers }, worker)).then(() => process.exit(failed ? 1 : 0));
