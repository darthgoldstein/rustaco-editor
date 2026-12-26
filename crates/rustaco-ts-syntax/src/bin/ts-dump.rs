//! Parses the files of a manifest and prints each tree as a line of JSON.
//!
//! `ts-dump MANIFEST` reads lines of `fileName <tab> path`, where `path` holds the source as UTF-16LE
//! and `fileName` gives the script kind. `ts-dump --time ROUNDS MANIFEST` parses them all `ROUNDS`
//! times instead and prints the milliseconds of the fastest round.

use std::io::Write;
use std::time::Instant;

use rustaco_ts_syntax::{dump::dump, parse_source_file, ParseOptions};

fn read(path: &str) -> Vec<u16> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn run(arguments: Vec<String>) {
    let (rounds, manifest) = match arguments.as_slice() {
        [flag, rounds, manifest] if flag == "--time" => (Some(rounds.parse::<u32>().expect("rounds")), manifest),
        [manifest] => (None, manifest),
        _ => panic!("usage: ts-dump [--time ROUNDS] MANIFEST"),
    };
    let manifest = std::fs::read_to_string(manifest).expect("manifest");
    let cases: Vec<(&str, Vec<u16>)> =
        manifest.lines().filter_map(|line| line.split_once('\t')).map(|(name, path)| (name, read(path))).collect();
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    match rounds {
        Some(rounds) => {
            let mut best = f64::MAX;
            for _ in 0..rounds {
                let start = Instant::now();
                for (name, text) in &cases {
                    std::hint::black_box(parse_source_file(name, text, ParseOptions::default()));
                }
                best = best.min(start.elapsed().as_secs_f64() * 1000.0);
            }
            writeln!(out, "{best:.1}").unwrap();
        }
        None => {
            for (name, text) in &cases {
                let tree = parse_source_file(name, text, ParseOptions::default());
                writeln!(out, "{}", dump(&tree)).unwrap();
                // So the runner knows which case stopped the process.
                out.flush().unwrap();
            }
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // The parser recurses as deeply as the source nests.
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    let handle = thread.spawn(move || run(arguments)).expect("thread");
    if handle.join().is_err() {
        std::process::exit(101);
    }
}
