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
  one('es-decorators', "declare function cls<T extends Function>(t: T, c: ClassDecoratorContext): T | void;\ndeclare function meth(t: (x: number) => void, c: ClassMethodDecoratorContext<A, (x: number) => void>): void;\ndeclare function field(t: undefined, c: ClassFieldDecoratorContext): (v: string) => string;\ndeclare function one(t: string): void;\ndeclare function none(): void;\ndeclare function three(a: any, b: any, c: any): void;\nconst notFn = 1;\n@cls @notFn class A {\n  @meth m(x: number) {}\n  @meth n(x: string) {}\n  @field p: number = 1;\n  @one q() {}\n  @none r() {}\n  @three s() {}\n  @(x => x.name.length) t() {}\n  @((v, c) => { c.foo; return 1; }) u() {}\n  @((v, c) => { const n: number = c.name; const s: \"#secret\" = c.name; c.private; }) #secret() {}\n  @((v, c) => { const b: true = c.static; }) static st = 1;\n  @((v: number) => v) get g() { return \"\"; }\n  @((v, c) => { const k: number = c.kind; }) set h(v: string) {}\n  @((v, c) => { const k: number = v; }) accessor acc = 1;\n}"),
  one('legacy-decorators', "declare function cls<T extends Function>(t: T): T | void;\ndeclare function prop(t: any, k: string): void;\ndeclare function meth<T>(t: Object, k: string | symbol, d: TypedPropertyDescriptor<T>): TypedPropertyDescriptor<T> | void;\ndeclare function param(t: Object, k: string | symbol | undefined, i: number): void;\ndeclare function two(a: number, b: number): void;\ndeclare function str(t: any, k: number): void;\n@cls @two class B {\n  constructor(@param a: string, @param b: number) {}\n  @prop p: string = \"\";\n  @str q = 1;\n  @meth m(@param x: number) {}\n  @prop n() {}\n  @((t, k, d) => 1) o() {}\n  @((t: B, k: \"st\", d: number) => {}) static st() {}\n  @(prop()) r = 1;\n}", { experimentalDecorators: true }),
  one('decorator-grammar', "declare const a: any;\nclass C { @a.b?.c() m() {} @a[0] n() {} @a!.b<number> o() {} }\n@dec function f() {}\nclass D { constructor(@a x: number) {} @a constructor2() {} }"),
  one('decorator-grammar-legacy', "declare const a: any;\nclass C { @a.b?.c() m() {} @a[0] n() {} @a!.b<number> o() {} }\n@dec function f() {}\nclass D { constructor(@a x: number) {} @a constructor2() {} }", { experimentalDecorators: true }),
];
