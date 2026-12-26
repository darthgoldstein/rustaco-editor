//! Parses and binds the files of a manifest and prints each as a line of JSON.
//!
//! `ts-bind-dump MANIFEST` reads lines of `fileName <tab> path <tab> options`, where `path` holds the
//! source as UTF-16LE and `options` is `target,alwaysStrict,allowUnreachableCode,allowUnusedLabels,
//! preserveConstEnums,noFallthroughCasesInSwitch` with -1 for an option that is not set.
//! `ts-bind-dump --time ROUNDS MANIFEST` prints the milliseconds of the fastest round of parsing and
//! of binding them all.

use std::io::Write;
use std::time::Instant;

use rustaco_ts_binder::{bind_source_file, dump::dump, BindOptions};
use rustaco_ts_syntax::{parse_source_file, ParseOptions};

fn read(path: &str) -> Vec<u16> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn options(text: &str) -> BindOptions {
    let values: Vec<i64> = text.split(',').map(|v| v.parse().expect("option")).collect();
    let optional = |v: i64| (v >= 0).then_some(v == 1);
    BindOptions {
        target: values[0] as u32,
        always_strict: values[1] == 1,
        allow_unreachable_code: optional(values[2]),
        allow_unused_labels: optional(values[3]),
        preserve_const_enums: values[4] == 1,
        no_fallthrough_cases_in_switch: values[5] == 1,
    }
}

fn run(arguments: Vec<String>) {
    let (rounds, manifest) = match arguments.as_slice() {
        [flag, rounds, manifest] if flag == "--time" => (Some(rounds.parse::<u32>().expect("rounds")), manifest),
        [manifest] => (None, manifest),
        _ => panic!("usage: ts-bind-dump [--time ROUNDS] MANIFEST"),
    };
    let manifest = std::fs::read_to_string(manifest).expect("manifest");
    let cases: Vec<(&str, Vec<u16>, BindOptions)> = manifest
        .lines()
        .map(|line| {
            let mut parts = line.split('\t');
            let name = parts.next().expect("name");
            let text = read(parts.next().expect("path"));
            (name, text, options(parts.next().expect("options")))
        })
        .collect();
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    match rounds {
        Some(rounds) => {
            let (mut parse, mut bind) = (f64::MAX, f64::MAX);
            for _ in 0..rounds {
                let start = Instant::now();
                let mut trees: Vec<_> =
                    cases.iter().map(|(name, text, _)| parse_source_file(name, text, ParseOptions::default())).collect();
                parse = parse.min(start.elapsed().as_secs_f64() * 1000.0);
                let start = Instant::now();
                for (tree, (name, text, options)) in trees.iter_mut().zip(&cases) {
                    std::hint::black_box(bind_source_file(tree, text, name, *options));
                }
                bind = bind.min(start.elapsed().as_secs_f64() * 1000.0);
            }
            writeln!(out, "{parse:.1} {bind:.1}").unwrap();
        }
        None => {
            for (name, text, options) in &cases {
                let mut tree = parse_source_file(name, text, ParseOptions::default());
                let bound = bind_source_file(&mut tree, text, name, *options);
                writeln!(out, "{}", dump(&tree, &bound)).unwrap();
                // So the runner knows which case stopped the process.
                out.flush().unwrap();
            }
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // The parser and binder recurse as deeply as the source nests.
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    let handle = thread.spawn(move || run(arguments)).expect("thread");
    if handle.join().is_err() {
        std::process::exit(101);
    }
}
