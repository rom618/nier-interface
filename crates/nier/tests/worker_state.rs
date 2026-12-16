mod common;
use common::scan::*;

#[test]
fn only_the_registry_and_the_state_machine_touch_the_status_lock() {
    let mut bad = Vec::new();
    for f in rust_files() {
        if !f.rel.starts_with("services/workers/") || f.rel.ends_with("/registry.rs") || f.rel.ends_with("/state.rs") {
            continue;
        }
        if prod_part(&f.text).contains(".status.lock()") {
            bad.push(f.rel);
        }
    }
    assert!(bad.is_empty(), "worker status is read with Running::read and written with Running::apply: {bad:?}");
}

#[test]
fn status_for_tests_is_never_called_by_production_code() {
    let mut bad = Vec::new();
    for f in rust_files() {
        if f.rel == "services/workers/registry.rs" {
            continue;
        }
        if prod_part(&f.text).contains("status_for_tests") {
            bad.push(f.rel);
        }
    }
    assert!(bad.is_empty(), "status_for_tests is for tests only: {bad:?}");
}

#[test]
fn the_worker_rows_are_written_only_by_the_projection() {
    let writes = ["::insert(", "::set_state(", "::set_session(", "::touch("];
    let mut bad = Vec::new();
    for f in rust_files() {
        if f.rel.starts_with("db/") || f.rel == "services/workers/projection.rs" {
            continue;
        }
        let prod = prod_part(&f.text);
        if !prod.contains("db::workers") {
            continue;
        }
        for line in prod.lines() {
            if (line.contains("q::") || line.contains("workers::")) && writes.iter().any(|w| line.contains(w)) {
                bad.push(format!("{}: {}", f.rel, line.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "db::workers writes belong to workers/projection.rs: {bad:#?}");
}
