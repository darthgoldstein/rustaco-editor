// Loads the pinned TypeScript of Monaco 0.58.0 (web/pinned, stored in parts) in Node: the oracle
// of the Rust port and the source of its generated tables.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { pathToFileURL } = require('node:url');

const PINNED = path.resolve(__dirname, '../web/pinned');
const LIB = 'vs/languages/features/typescript/lib/typescriptServices.js';

function source() {
  const manifest = JSON.parse(fs.readFileSync(path.join(PINNED, 'MANIFEST.json'), 'utf8'));
  const split = manifest.split[LIB];
  const bytes = Buffer.concat(split.parts.map((part) => fs.readFileSync(path.join(PINNED, part.path))));
  const sha256 = crypto.createHash('sha256').update(bytes).digest('hex');
  if (sha256 !== split.sha256) throw new Error(`pinned typescriptServices.js has sha256 ${sha256}, not ${split.sha256}`);
  return bytes.toString('utf8');
}

async function load() {
  const text = source();
  const file = path.join(os.tmpdir(), `rustaco-pinned-ts-${crypto.createHash('sha1').update(text).digest('hex')}.mjs`);
  if (!fs.existsSync(file)) fs.writeFileSync(file, text);
  return (await import(pathToFileURL(file).href)).typescript;
}

// The child properties of each node kind, in the order of TypeScript's `forEachChildTable`.
// `L:` marks a node array.
function childSchema(text = source()) {
  const start = text.indexOf('var forEachChildTable = {');
  const end = text.indexOf('function forEachChild(node, cbNode, cbNodes)', start);
  const table = text.slice(start, end).replace(/\/\*[^*]*\*\//g, '').replace(/\/\/[^\n]*/g, '');
  const properties = (body) => {
    const found = new Map();
    const pattern = /visitNode2\(cbNode, node\.(\w+)\)|visitNodes\(cbNode, cbNodes, node\.(\w+)\)|forEach\(node\.(\w+), cbNode\)/g;
    for (const match of body.matchAll(pattern)) {
      const name = match[1] ?? match[2] ?? match[3];
      found.set(name, match[1] ? name : `L:${name}`);
    }
    // `typeof node.comment === "string" ? void 0 : visitNodes(.., node.comment)` is covered above.
    return [...found.values()];
  };
  const bodies = new Map();
  for (const match of table.matchAll(/function (\w+)\(node, cbNode, _?cbNodes\)\s*\{/g)) {
    let depth = 1;
    let i = match.index + match[0].length;
    for (; depth; i++) {
      if (table[i] === '{') depth++;
      else if (table[i] === '}') depth--;
    }
    bodies.set(match[1], table.slice(match.index + match[0].length, i - 1));
  }
  const schema = new Map();
  const entry = /\[\s*(\d+)\s*\]:\s*(?:function (\w+)\(|(\w+))/g;
  for (const match of table.matchAll(entry)) {
    const body = bodies.get(match[2] ?? match[3]);
    if (body === undefined) throw new Error(`no body for kind ${match[1]}`);
    schema.set(Number(match[1]), properties(body));
  }
  return schema;
}

module.exports = { load, source, childSchema };
