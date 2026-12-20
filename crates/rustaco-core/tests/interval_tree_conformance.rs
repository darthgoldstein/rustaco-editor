//! Replays the operations in `tests/fixtures/interval-tree/script.txt` on the Rust interval tree and compares
//! every result with `expected.txt`, which was recorded from Monaco 0.58.0's `intervalTree.js` by
//! `scripts/gen-interval-tree-fixture.cjs`.

use std::collections::HashMap;
use std::path::Path;

use rustaco_core::interval_tree::{IntervalTree, SearchFilter};
use rustaco_core::Stickiness;

fn stickiness(v: u32) -> Stickiness {
    match v {
        0 => Stickiness::AlwaysGrowsWhenTypingAtEdges,
        1 => Stickiness::NeverGrowsWhenTypingAtEdges,
        2 => Stickiness::GrowsOnlyWhenTypingBefore,
        _ => Stickiness::GrowsOnlyWhenTypingAfter,
    }
}

fn nodes_line(tree: &IntervalTree, indices: &[usize]) -> String {
    if indices.is_empty() {
        return "-".to_string();
    }
    indices
        .iter()
        .map(|&i| {
            let n = tree.node(i);
            format!(
                "{}:{}:{}",
                n.id, n.cached_absolute_start, n.cached_absolute_end
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn ids_line(tree: &IntervalTree, indices: &[usize]) -> String {
    if indices.is_empty() {
        return "-".to_string();
    }
    indices
        .iter()
        .map(|&i| tree.node(i).id.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn interval_tree_matches_monaco() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/interval-tree");
    let script = std::fs::read_to_string(dir.join("script.txt")).expect("script.txt");
    let expected = std::fs::read_to_string(dir.join("expected.txt")).expect("expected.txt");
    let expected: Vec<&str> = expected.lines().collect();

    let mut tree = IntervalTree::new();
    let mut live: HashMap<u64, usize> = HashMap::new();
    let mut failures = Vec::new();
    let mut checked = 0usize;

    for (line_no, line) in script.lines().enumerate() {
        let f: Vec<&str> = line.split(' ').collect();
        let num = |i: usize| -> i64 { f[i].parse().expect("number") };
        let flag = |i: usize| -> bool { f[i] == "1" };
        let got: String = match f[0] {
            "X" => {
                tree = IntervalTree::new();
                live.clear();
                "ok".to_string()
            }
            "N" => {
                let id = num(1) as u64;
                let index = tree.new_node(id, num(2), num(3));
                let validation = flag(6);
                tree.set_options(
                    index,
                    num(5) as u32,
                    validation,
                    flag(8),
                    stickiness(num(4) as u32),
                    flag(7),
                    flag(9),
                );
                tree.insert(index);
                live.insert(id, index);
                "ok".to_string()
            }
            "D" => {
                let index = live.remove(&(num(1) as u64)).expect("live node");
                tree.delete(index);
                "ok".to_string()
            }
            "R" => {
                tree.accept_replace(num(1), num(2), num(3), flag(4));
                "ok".to_string()
            }
            "S" => {
                let filter = SearchFilter {
                    owner_id: num(1) as u32,
                    filter_out_validation: flag(2),
                    filter_font_decorations: flag(3),
                    only_margin_decorations: flag(4),
                };
                let result = tree.search(filter, num(5) as u64);
                nodes_line(&tree, &result)
            }
            "I" => {
                let filter = SearchFilter {
                    owner_id: num(3) as u32,
                    filter_out_validation: flag(4),
                    filter_font_decorations: flag(5),
                    only_margin_decorations: flag(6),
                };
                let result = tree.interval_search(num(1), num(2), filter, num(7) as u64);
                nodes_line(&tree, &result)
            }
            "P" => {
                let result = tree.collect_nodes_post_order();
                ids_line(&tree, &result)
            }
            "O" => {
                let result = tree.collect_nodes_from_owner(num(1) as u32);
                ids_line(&tree, &result)
            }
            "V" => {
                let index = live[&(num(1) as u64)];
                tree.resolve_node(index, num(2) as u64);
                let n = tree.node(index);
                format!("{} {}", n.cached_absolute_start, n.cached_absolute_end)
            }
            other => panic!("unknown operation {other} on line {}", line_no + 1),
        };
        checked += 1;
        let want = expected[line_no];
        if got != want && failures.len() < 10 {
            failures.push(format!(
                "line {}: `{line}` monaco={want} rustaco={got}",
                line_no + 1
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} operations checked; first mismatches:\n{}",
        checked,
        failures.join("\n")
    );
    assert_eq!(checked, expected.len());
}
