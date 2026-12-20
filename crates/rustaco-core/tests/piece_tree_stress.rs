//! Randomised consistency checks for the piece tree. A naive reference document is edited with the
//! same operations, and the model's text, line count, offsets and line contents must match it at every
//! step. Large inserts exercise the chunking path (`createNewPieces`) and the CRLF repairs.

use rustaco_core::{units, Edit, Position, Range, TextModel};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Unit offsets of each line start in a document whose only breaks are `\n` (the EOL's last unit).
fn line_starts(doc: &[u16]) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, &u) in doc.iter().enumerate() {
        if u == 10 {
            starts.push(i + 1);
        }
    }
    starts
}

fn naive_offset(starts: &[usize], p: Position) -> usize {
    starts[p.line - 1] + p.column - 1
}

fn naive_line_content(doc: &[u16], starts: &[usize], line: usize, crlf: bool) -> Vec<u16> {
    let end = if line < starts.len() {
        starts[line] - if crlf { 2 } else { 1 }
    } else {
        doc.len()
    };
    doc[starts[line - 1]..end].to_vec()
}

fn normalize(text: &[u16], eol: &str) -> Vec<u16> {
    let eol: Vec<u16> = eol.encode_utf16().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] == 13 {
            out.extend_from_slice(&eol);
            i += if text.get(i + 1) == Some(&10) { 2 } else { 1 };
        } else if text[i] == 10 {
            out.extend_from_slice(&eol);
            i += 1;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    out
}

fn random_text(rng: &mut Rng, eol: &str, big: bool) -> Vec<u16> {
    const PIECES: [&str; 8] = ["a", "b", " ", "é", "😀", "\n", "\r\n", "xy"];
    let mut s = String::new();
    if big {
        // Roughly 70k units of ASCII with breaks, so the text is split into several chunks.
        while s.len() < 70_000 {
            let r = rng.below(20);
            if r == 0 {
                s.push_str(eol);
            } else {
                s.push((b'a' + rng.below(26) as u8) as char);
            }
        }
    } else {
        let n = rng.below(12);
        for _ in 0..n {
            s.push_str(PIECES[rng.below(PIECES.len() as u64) as usize]);
        }
    }
    if s.ends_with('\r') {
        s.push('a');
    }
    units(&s)
}

fn check_model(model: &TextModel, doc: &[u16], eol: &str, rng: &mut Rng, ctx: &str) {
    assert_eq!(model.value_units(), doc, "value differs {ctx}");
    let starts = line_starts(doc);
    let crlf = eol == "\r\n";
    assert_eq!(model.line_count(), starts.len(), "line count differs {ctx}");
    assert_eq!(model.eol().as_str(), eol, "eol differs {ctx}");

    for _ in 0..6 {
        let line = 1 + rng.below(starts.len() as u64) as usize;
        let content = naive_line_content(doc, &starts, line, crlf);
        assert_eq!(
            model.line_content_units(line).unwrap(),
            content,
            "line {line} content differs {ctx}"
        );
        let max = content.len() + 1;
        let col = 1 + rng.below(max as u64) as usize;
        let p = model.validate_position(Position::new(line, col));
        let offset = model.offset_at(p);
        assert_eq!(
            offset,
            naive_offset(&starts, p),
            "offset of {p:?} differs {ctx}"
        );
        if p.column <= content.len() {
            assert_eq!(
                model.position_at(offset),
                p,
                "position_at({offset}) differs {ctx}"
            );
        }
    }
}

#[test]
fn piece_tree_matches_naive_reference_under_random_edits() {
    // `STRESS_SEEDS=n` runs more seeds locally; the default keeps the test quick.
    let seeds: u64 = std::env::var("STRESS_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    for seed in 1..=seeds {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
        let eol = if seed % 2 == 0 { "\r\n" } else { "\n" };
        let mut initial = Vec::new();
        for _ in 0..40 {
            initial.extend(random_text(&mut rng, eol, false));
            initial.extend(units(eol));
        }
        let mut model = TextModel::new_units(&initial);
        let eol = model.eol().as_str();
        let mut doc = model.value_units();
        check_model(&model, &doc, eol, &mut rng, &format!("seed {seed} initial"));

        for step in 0..250 {
            let big = rng.below(60) == 0;
            let edit_count = if rng.below(4) == 0 { 2 } else { 1 };
            // Build edits as ordered, non-overlapping ranges over the current document.
            let starts = line_starts(&doc);
            let crlf = eol == "\r\n";
            let mut points: Vec<Position> = (0..edit_count * 2)
                .map(|_| {
                    let line = 1 + rng.below(starts.len() as u64) as usize;
                    let content_len = naive_line_content(&doc, &starts, line, crlf).len();
                    let col = 1 + rng.below(content_len as u64 + 1) as usize;
                    model.validate_position(Position::new(line, col))
                })
                .collect();
            points.sort();

            let mut edits = Vec::new();
            for pair in points.chunks(2) {
                let text_raw = random_text(&mut rng, eol, big && edits.is_empty());
                edits.push((Range::new(pair[0], pair[1]), text_raw));
            }

            // Reference: apply from the bottom up, as the model does.
            let mut reference = doc.clone();
            let mut ops: Vec<(usize, usize, usize, Vec<u16>)> = edits
                .iter()
                .enumerate()
                .map(|(idx, (r, t))| {
                    let s = naive_offset(&starts, r.start);
                    let e = naive_offset(&starts, r.end);
                    (s, e, idx, normalize(t, eol))
                })
                .collect();
            // Bottom-up by range end, then start, then later input first, as Monaco's _sortOpsDescending.
            ops.sort_by_key(|a| std::cmp::Reverse((a.1, a.0, a.2)));
            for (s, e, _, t) in &ops {
                reference.splice(*s..*e, t.iter().copied());
            }

            let model_edits: Vec<Edit> = edits
                .iter()
                .map(|(r, t)| Edit {
                    range: *r,
                    text: t.clone(),
                    auto_whitespace: false,
                    force_move_markers: false,
                })
                .collect();
            model
                .apply_edits(&model_edits, false, &[])
                .expect("non-overlapping edits apply");
            doc = reference;
            check_model(
                &model,
                &doc,
                eol,
                &mut rng,
                &format!("seed {seed} step {step}"),
            );
        }
    }
}
