//! Runs the language service on the files of a manifest and prints each result as a line of JSON.
//!
//! `ts-service-dump MANIFEST` reads lines of `feature <tab> fileName <tab> path <tab> arguments`, where
//! `path` holds the source as UTF-16LE and `arguments` are numbers separated by commas:
//!
//! - `syntactic`: scriptKind, target, experimentalDecorators, modules
//! - `navigation`: the same
//!
//! `getNavigationTree` sorts names with the host's `Intl.Collator`. The tool asks for each comparison
//! with a line `?[a,b]` and reads -1, 0 or 1 from its input.
//!
//! `modules` is 1 for detection by syntax, 2 for the automatic one, 3 to force and 4 for the automatic
//! one under `jsx: react-jsx`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;

use rustaco_ts_services::{dump, navigation, syntactic};
use rustaco_ts_syntax::{parse_source_file, ModuleDetection, ParseOptions};

fn read(path: &str) -> Vec<u16> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn run(manifest: &str) {
    let manifest = std::fs::read_to_string(manifest).expect("manifest");
    let out = std::io::stdout();
    let out = RefCell::new(std::io::BufWriter::new(out.lock()));
    let known: RefCell<HashMap<(Vec<u16>, Vec<u16>), Ordering>> = RefCell::default();
    let collator = |a: &[u16], b: &[u16]| {
        *known.borrow_mut().entry((a.to_vec(), b.to_vec())).or_insert_with(|| {
            let mut question = String::from("?[");
            dump::string(&mut question, a);
            question.push(',');
            dump::string(&mut question, b);
            question.push(']');
            let mut out = out.borrow_mut();
            writeln!(out, "{question}").unwrap();
            out.flush().unwrap();
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer).expect("answer");
            answer.trim().parse::<i8>().expect("comparison").cmp(&0)
        })
    };
    for line in manifest.lines() {
        let mut parts = line.split('\t');
        let feature = parts.next().expect("feature");
        let name = parts.next().expect("name");
        let text = read(parts.next().expect("path"));
        let arguments: Vec<i64> =
            parts.next().unwrap_or("").split(',').filter(|v| !v.is_empty()).map(|v| v.parse().expect("argument")).collect();
        let module_detection = match arguments[3] {
            1 => ModuleDetection::Syntax,
            3 => ModuleDetection::Force,
            auto => ModuleDetection::Auto { react_jsx: auto == 4 },
        };
        let options = ParseOptions { script_kind: arguments[0] as u8, language_version: arguments[1] as u32, module_detection };
        let mut tree = parse_source_file(name, &text, options);
        let mut result = String::new();
        match feature {
            "syntactic" => {
                let diagnostics = syntactic::syntactic_diagnostics(&tree, &text, arguments[2] == 1);
                dump::array(&mut result, &diagnostics, dump::diagnostic);
            }
            "navigation" => {
                let items = navigation::navigation_tree(&mut tree, &text, name, &collator);
                dump::navigation_tree(&mut result, &items);
            }
            other => panic!("unknown feature {other}"),
        }
        let mut out = out.borrow_mut();
        writeln!(out, "{result}").unwrap();
        // So the runner knows which case stopped the process.
        out.flush().unwrap();
    }
}

fn main() {
    let manifest = std::env::args().nth(1).expect("usage: ts-service-dump MANIFEST");
    // The parser and services recurse as deeply as the source nests.
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    let handle = thread.spawn(move || run(&manifest)).expect("thread");
    if handle.join().is_err() {
        std::process::exit(101);
    }
}
