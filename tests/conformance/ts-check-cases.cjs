// The cases of ts-check-run.cjs: each one files (by URI), options, and a name.
const one = (name, source, options, ext = 'ts') => ({ name, files: [[`file:///main.${ext}`, source]], options });

module.exports = () => [
  one('empty', ''),
  one('es5', 'var a = 1;', { target: 1 }),
  one('es2017', 'var a = 1;', { target: 4 }),
  one('lib', 'var a = 1;', { lib: ['lib.es2015.d.ts', 'lib.dom.d.ts'] }),
  one('lib-short', 'var a = 1;', { lib: ['es2015', 'dom', 'es2017.string'] }),
  one('noLib', 'var a = 1;', { noLib: true }),
  one('reference-lib', '/// <reference lib="es2017" />\nvar a = 1;', { noLib: false }),
  { name: 'imports', files: [['file:///a.ts', 'import { b } from "./sub/b";\nb;'], ['file:///sub/b.ts', 'export const b = 1;']] },
  { name: 'imports-reverse', files: [['file:///sub/b.ts', 'export const b = 1;'], ['file:///a.ts', 'import { b } from "./sub/b";']] },
  { name: 'reference-path', files: [['file:///a.ts', '/// <reference path="./c.d.ts" />\nc;'], ['file:///c.d.ts', 'declare const c: number;']] },
];
