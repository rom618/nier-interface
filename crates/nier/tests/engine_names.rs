mod common;
use common::scan::*;
use std::collections::BTreeMap;

const NAMES: &[&str] = &["\"agy\"", "\"claude-code\"", "\"codex\"", "\"pi\""];

const ALLOWED: &[(&str, usize)] = &[
    ("config.rs", 2),
    ("services/agent_spec.rs", 1),
    ("services/migrate/trust.rs", 1),
    ("services/usage/ccflare.rs", 2),
];

#[test]
fn engine_names_stay_inside_the_engine_module() {
    let mut cur: BTreeMap<String, usize> = BTreeMap::new();
    for f in rust_files() {
        if f.rel.starts_with("engine/") {
            continue;
        }
        let hits: usize = prod_part(&f.text)
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| NAMES.iter().map(|n| count_all(l, n)).sum::<usize>())
            .sum();
        if hits > 0 {
            cur.insert(f.rel.clone(), hits);
        }
    }
    let total: usize = cur.values().sum();
    println!("engine name literals outside engine/: {total}");
    print_table("ALLOWED", &cur);
    let problems = ratchet("ALLOWED", &cur, ALLOWED);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
