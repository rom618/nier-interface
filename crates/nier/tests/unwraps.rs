mod common;
use common::scan::*;
use std::collections::BTreeMap;

const PATTERNS: &[&str] = &[".unwrap()", ".expect(", "panic!(", "unreachable!("];

const ALLOWED: &[(&str, usize)] = &[
    ("config.rs", 4),
    ("db/mod.rs", 2),
    ("engine/claude_code/adapter.rs", 1),
    ("engine/codex/app.rs", 1),
    ("engine/pi/mod.rs", 1),
    ("http/agent/topics.rs", 1),
    ("lib.rs", 1),
    ("services/activity.rs", 1),
    ("services/agent_spec.rs", 3),
    ("services/auth.rs", 2),
    ("services/bugs.rs", 2),
    ("services/ccflare.rs", 4),
    ("services/commands.rs", 2),
    ("services/disk.rs", 13),
    ("services/held.rs", 2),
    ("services/laposte/mod.rs", 15),
    ("services/laposte/rpc.rs", 5),
    ("services/live.rs", 5),
    ("services/pending.rs", 3),
    ("services/side.rs", 2),
    ("services/stats.rs", 6),
    ("services/subagents.rs", 2),
    ("services/topic_change.rs", 1),
    ("services/topic_ops.rs", 1),
    ("services/transcripts.rs", 4),
    ("services/update.rs", 3),
    ("services/usage.rs", 1),
    ("services/warming.rs", 7),
    ("services/web.rs", 1),
    ("services/workers/control.rs", 14),
    ("services/workers/lifecycle.rs", 7),
    ("services/workers/messages.rs", 4),
    ("services/workers/meta.rs", 4),
    ("services/workers/observer.rs", 7),
    ("services/workers/registry.rs", 11),
    ("services/workers/swap.rs", 5),
    ("services/workers/sweeper.rs", 5),
];

fn exempt(rel: &str) -> bool {
    rel == "main.rs" || rel == "engine/fake.rs" || rel.starts_with("cli/")
}

#[test]
fn production_code_does_not_grow_unwraps_or_panics() {
    let mut cur: BTreeMap<String, usize> = BTreeMap::new();
    for f in rust_files() {
        if exempt(&f.rel) {
            continue;
        }
        let masked = mask(prod_part(&f.text));
        let n: usize = PATTERNS.iter().map(|p| count_all(&masked, p)).sum();
        if n > 0 {
            cur.insert(f.rel.clone(), n);
        }
    }
    let total: usize = cur.values().sum();
    println!("unwrap, expect, panic and unreachable in production code: {total}");
    print_table("ALLOWED", &cur);
    let problems = ratchet("ALLOWED", &cur, ALLOWED);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
