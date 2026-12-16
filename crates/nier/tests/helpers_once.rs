mod common;
use common::scan::*;

#[test]
fn clip_helpers_are_defined_only_in_util_text() {
    let mut found = Vec::new();
    for f in rust_files() {
        if f.rel == "util/text.rs" {
            continue;
        }
        for line in f.text.lines() {
            let t = line.trim_start();
            let t = t.strip_prefix("pub ").unwrap_or(t);
            if let Some(rest) = t.strip_prefix("fn ") {
                let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                if name == "clip" || name.starts_with("clip_") && name != "clip_input" {
                    found.push(format!("{}: {name}", f.rel));
                }
            }
        }
    }
    found.retain(|s| !s.ends_with("clip_notes"));
    assert!(found.is_empty(), "clip helpers outside util/text.rs: {found:?}");
}
