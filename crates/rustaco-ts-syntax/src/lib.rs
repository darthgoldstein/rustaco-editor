//! A port of the scanner and parser of TypeScript 5.9.3, the compiler of the TypeScript worker that
//! Monaco 0.58.0 ships (`web/pinned/vs/languages/features/typescript/lib/typescriptServices.js`).
//!
//! Positions count UTF-16 code units, node kinds and flags have TypeScript's numbers, and the child
//! properties of a node are in the order of its `forEachChildTable`. `tests/conformance/ts-parse-run.cjs`
//! compares the trees and diagnostics with the pinned compiler.
//!
//! A tree is plain data (`Send + Sync`), one arena per file, so files can be parsed and later
//! checked in parallel.

pub mod ast;
pub mod chars;
pub mod diagnostic;
pub mod dump;
mod generated {
    pub mod diagnostics;
    pub mod kind;
    pub mod regex;
    pub mod schema;
    pub mod unicode;
}
pub mod parser;
mod pragmas;
pub mod scanner;
pub mod spelling;
pub mod utilities;

pub use generated::{diagnostics, kind, schema};
pub use parser::{parse_source_file, ModuleDetection, ParseOptions};

/// A UTF-16 copy of `text`, the form the parser reads.
pub fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TypeScript 5.9.3 loops forever here; the port stops at the end of the comment.
    #[test]
    fn a_js_doc_tag_name_ending_with_a_dash_terminates() {
        let text = utf16("x\n/**\n * @ts-*/\nv");
        let tree = parse_source_file("/a.ts", &text, ParseOptions::default());
        assert_eq!(tree.elements(tree.root, schema::F::Statements).len(), 2);
    }
}
