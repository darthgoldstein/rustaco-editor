//! Replays `tests/fixtures/js-regex/cases.txt` through `rustaco_core::js_regex` and compares every result with
//! the output of Node's `RegExp` engine, recorded by `scripts/gen-js-regex-fixture.cjs`.

use std::path::Path;

use rustaco_core::js_regex::Regex;

fn unhex(s: &str) -> Vec<u16> {
    if s == "-" {
        return Vec::new();
    }
    s.as_bytes()
        .chunks(4)
        .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
        .collect()
}

/// The result in the fixture's notation, from our engine.
fn render(re: &Regex, input: &[u16], start: usize) -> String {
    match re.exec(input, start) {
        None => "NONE".to_string(),
        Some(m) => {
            let mut out = format!("{} {}", m.start, m.end);
            for g in &m.groups {
                match g {
                    Some((s, e)) => out.push_str(&format!("|{s},{e}")),
                    None => out.push_str("|-"),
                }
            }
            out
        }
    }
}

#[test]
fn js_regex_matches_node_on_fixture() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-regex/cases.txt");
    let text = std::fs::read_to_string(&path).expect("fixture present");
    let mut total = 0;
    let mut failures = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let f: Vec<&str> = line.split('\t').collect();
        let pattern = unhex(f[0]);
        let flags = if f[1] == "-" { "" } else { f[1] };
        let input = unhex(f[2]);
        let start: usize = f[3].parse().unwrap();
        let expected = f[4];
        total += 1;
        let got = match Regex::new(&pattern, flags) {
            Err(_) => "ERR".to_string(),
            Ok(re) => render(&re, &input, start),
        };
        if got != expected {
            failures.push(format!(
                "/{}/{} on {:?} from {start}: node={expected} rustaco={got}",
                String::from_utf16_lossy(&pattern),
                flags,
                String::from_utf16_lossy(&input)
            ));
        }
    }
    assert!(total >= 4000, "fixture has {total} cases");
    assert!(
        failures.is_empty(),
        "{} of {total} differ:\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
