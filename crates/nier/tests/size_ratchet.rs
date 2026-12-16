mod common;
use common::scan::*;
use std::collections::BTreeMap;

const MAX_FILE_LINES: usize = 600;
const MAX_FN_LINES: usize = 80;

const FILES_OVER: &[(&str, usize)] = &[
    ("services/items.rs", 674),
    ("services/laposte/mod.rs", 1115),
    ("services/migrate.rs", 664),
    ("services/reader.rs", 737),
    ("services/topic_change.rs", 838),
    ("services/transcripts.rs", 1003),
    ("services/workers.rs", 1565),
];

const FNS_OVER: &[(&str, usize)] = &[
    ("cli/mcp.rs:call_tool", 82),
    ("config.rs:from_env", 85),
    ("lib.rs:person_routes", 100),
    ("services/buttons.rs:press", 123),
    ("services/migrate.rs:migrate_topic", 81),
    ("services/migrate.rs:run", 91),
    ("services/split.rs:apply", 131),
    ("services/topic_change.rs:undo", 138),
    ("services/topic_export.rs:export_from", 122),
    ("services/topic_import.rs:import_rows", 213),
    ("services/workers.rs:handle_event", 129),
    ("services/workers.rs:observe", 120),
    ("services/workers.rs:sweep_once", 84),
];

fn measure() -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let mut files = BTreeMap::new();
    let mut fns = BTreeMap::new();
    for f in rust_files() {
        let prod = prod_part(&f.text);
        let lines = prod.lines().count();
        if lines > MAX_FILE_LINES {
            files.insert(f.rel.clone(), lines);
        }
        for (name, len) in fn_lengths(prod) {
            if len > MAX_FN_LINES {
                let e = fns.entry(format!("{}:{}", f.rel, name)).or_insert(0);
                *e = (*e).max(len);
            }
        }
    }
    (files, fns)
}

#[test]
fn production_files_and_functions_stay_within_the_size_limits() {
    let (files, fns) = measure();
    print_table("FILES_OVER", &files);
    print_table("FNS_OVER", &fns);
    let mut problems = ratchet("FILES_OVER", &files, FILES_OVER);
    problems.extend(ratchet("FNS_OVER", &fns, FNS_OVER));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
