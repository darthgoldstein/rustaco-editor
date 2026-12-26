//! A port of the parts of TypeScript 5.9.3's language service that Monaco 0.58.0's TypeScript worker
//! calls, on top of `rustaco-ts-syntax`. Each module is one feature, so that the wasm build can load
//! them apart.

pub mod dump;
pub mod navigation;
pub mod syntactic;
