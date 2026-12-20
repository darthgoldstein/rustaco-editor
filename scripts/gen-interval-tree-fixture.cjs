// Generates the interval tree conformance fixture from Monaco's own intervalTree.js (0.58.0).
// Writes tests/fixtures/interval-tree/script.txt (operations) and expected.txt (Monaco's results).
// Usage: node scripts/gen-interval-tree-fixture.cjs [seed] [scenarios] [opsPerScenario]
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const SEED = Number(process.argv[2] || 7);
const SCENARIOS = Number(process.argv[3] || 60);
const OPS = Number(process.argv[4] || 150);

function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

(async () => {
  const src = path.join(__dirname, '../node_modules/monaco-editor/esm/vs/editor/common/model/intervalTree.js');
  const tmp = path.join(os.tmpdir(), `monaco-interval-tree-${process.pid}.mjs`);
  fs.copyFileSync(src, tmp);
  const { IntervalTree, IntervalNode } = await import(tmp);
  fs.unlinkSync(tmp);

  const r = rng(SEED);
  const int = (lo, hi) => lo + Math.floor(r() * (hi - lo + 1));
  const script = [];
  const expected = [];
  const fmtNodes = (nodes) => (nodes.length === 0 ? '-' : nodes.map((n) => `${n.id}:${n.cachedAbsoluteStart}:${n.cachedAbsoluteEnd}`).join(' '));
  const fmtIds = (nodes) => (nodes.length === 0 ? '-' : nodes.map((n) => n.id).join(' '));

  for (let s = 0; s < SCENARIOS; s++) {
    let tree = new IntervalTree();
    const live = new Map();
    let nextId = 1;
    script.push('X');
    expected.push('ok');
    for (let k = 0; k < OPS; k++) {
      const roll = r();
      if (live.size === 0 || roll < 0.35) {
        // insert
        const start = int(0, 120);
        const end = start + int(0, 25);
        const stick = int(0, 3);
        const owner = int(0, 2);
        const validation = r() < 0.15;
        const margin = r() < 0.1;
        const collapse = r() < 0.1;
        const font = r() < 0.1;
        const id = nextId++;
        const node = new IntervalNode(id, start, end);
        node.setOptions({
          className: validation ? 'squiggly-error' : 'x',
          glyphMarginClassName: margin ? 'gm' : null,
          stickiness: stick,
          collapseOnReplaceEdit: collapse,
          affectsFont: font,
        });
        node.ownerId = owner;
        tree.insert(node);
        live.set(id, node);
        script.push(`N ${id} ${start} ${end} ${stick} ${owner} ${+validation} ${+collapse} ${+margin} ${+font}`);
        expected.push('ok');
      } else if (roll < 0.5) {
        // delete an existing node
        const ids = [...live.keys()];
        const id = ids[int(0, ids.length - 1)];
        tree.delete(live.get(id));
        live.delete(id);
        script.push(`D ${id}`);
        expected.push('ok');
      } else if (roll < 0.7) {
        // edit
        // Often start the edit on a node boundary, which is where Monaco's stickiness rules decide.
        let offset = int(0, 130);
        let length = int(0, 12);
        if (r() < 0.6 && live.size > 0) {
          const boundaries = tree.search(0, false, false, 1, false).flatMap((n) => [n.cachedAbsoluteStart, n.cachedAbsoluteEnd]);
          if (boundaries.length > 0) offset = boundaries[int(0, boundaries.length - 1)];
          length = int(0, 4);
        }
        // Sometimes delete from the start of the document, where the clamp at zero applies.
        if (r() < 0.08) {
          offset = 0;
          length = int(0, 30);
        }
        const textLength = int(0, 4);
        const force = r() < 0.2;
        tree.acceptReplace(offset, length, textLength, force);
        script.push(`R ${offset} ${length} ${textLength} ${+force}`);
        expected.push('ok');
      } else if (roll < 0.78) {
        // search with filters
        const owner = int(0, 2);
        const outValidation = r() < 0.3;
        const font = r() < 0.2;
        const margin = r() < 0.1;
        const version = int(1, 5);
        const res = tree.search(owner, outValidation, font, version, margin);
        script.push(`S ${owner} ${+outValidation} ${+font} ${+margin} ${version}`);
        expected.push(fmtNodes(res));
      } else if (roll < 0.86) {
        // interval search
        const start = int(0, 130);
        const end = start + int(0, 30);
        const owner = int(0, 2);
        const outValidation = r() < 0.3;
        const font = r() < 0.2;
        const margin = r() < 0.1;
        const version = int(1, 5);
        const res = tree.intervalSearch(start, end, owner, outValidation, font, version, margin);
        script.push(`I ${start} ${end} ${owner} ${+outValidation} ${+font} ${+margin} ${version}`);
        expected.push(fmtNodes(res));
      } else if (roll < 0.92) {
        const res = tree.collectNodesPostOrder();
        script.push('P');
        expected.push(fmtIds(res));
      } else if (roll < 0.96) {
        const owner = int(0, 2);
        const res = tree.collectNodesFromOwner(owner);
        script.push(`O ${owner}`);
        expected.push(fmtIds(res));
      } else {
        // resolve one node's absolute offsets
        const ids = [...live.keys()];
        const id = ids[int(0, ids.length - 1)];
        const version = int(1, 5);
        tree.resolveNode(live.get(id), version);
        const n = live.get(id);
        script.push(`V ${id} ${version}`);
        expected.push(`${n.cachedAbsoluteStart} ${n.cachedAbsoluteEnd}`);
      }
    }
    // A full check of the tree at the end of each scenario.
    const res = tree.search(0, false, false, 9, false);
    script.push('S 0 0 0 0 9');
    expected.push(fmtNodes(res));
  }

  const dir = path.join(__dirname, '../tests/fixtures/interval-tree');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'script.txt'), script.join('\n') + '\n');
  fs.writeFileSync(path.join(dir, 'expected.txt'), expected.join('\n') + '\n');
  console.log(`${script.length} operations, ${SCENARIOS} scenarios, seed ${SEED}`);
})();
