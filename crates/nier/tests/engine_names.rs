mod common;
use common::scan::*;
use std::collections::BTreeMap;

const NAMES: &[&str] = &["\"agy\"", "\"claude-code\"", "\"codex\"", "\"pi\""];

const ALLOWED: &[(&str, usize)] = &[
    ("config.rs", 2),
    ("services/agent_spec.rs", 1),
    ("services/ccflare.rs", 2),
    ("services/culled_cleanup.rs", 4),
    ("services/laposte/advice.rs", 1),
    ("services/laposte/mod.rs", 1),
    ("services/live.rs", 1),
    ("services/migrate.rs", 6),
    ("services/models.rs", 3),
    ("services/reader.rs", 5),
    ("services/side.rs", 2),
    ("services/subagents.rs", 1),
    ("services/topic_export.rs", 1),
    ("services/topic_import.rs", 2),
    ("services/topic_ops.rs", 24),
    ("services/topics.rs", 1),
    ("services/transcripts.rs", 11),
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
