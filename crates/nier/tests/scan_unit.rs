mod common;
use common::scan::*;
use std::collections::BTreeMap;

#[test]
fn prod_part_cuts_at_the_first_test_module() {
    let t = "fn a() {}\n#[cfg(test)]\nmod tests { fn b() {} }\n";
    assert_eq!(prod_part(t), "fn a() {}\n");
    assert_eq!(prod_part("fn a() {}\n"), "fn a() {}\n");
}

#[test]
fn module_of_names_the_service_node() {
    assert_eq!(module_of("services/workers.rs"), "workers");
    assert_eq!(module_of("services/laposte/rpc.rs"), "laposte");
    assert_eq!(module_of("db/items.rs"), "db");
    assert_eq!(module_of("lib.rs"), "lib");
}

#[test]
fn mask_blanks_strings_comments_and_chars() {
    let m = mask("let a = \"{ x\"; // }\nlet c = '{'; let l: &'a str = r#\"}\"#;");
    assert!(!m.contains('}'));
    assert!(m.contains("&'a str"));
}

#[test]
fn fn_lengths_counts_bodies_and_skips_declarations() {
    let t = "trait T { fn decl(&self); }\nfn a(x: u32) -> u32 {\n    let s = \"}\";\n    x\n}\nfn b() { if true { } }\n";
    let got = fn_lengths(t);
    assert_eq!(got, vec![("a".to_string(), 4), ("b".to_string(), 1)]);
}

#[test]
fn ratchet_reports_growth_shrink_and_stale_entries() {
    let mut cur = BTreeMap::new();
    cur.insert("a".to_string(), 5);
    cur.insert("b".to_string(), 3);
    cur.insert("n".to_string(), 1);
    let table = [("a", 5), ("b", 4), ("z", 2)];
    let p = ratchet("t", &cur, &table);
    assert_eq!(p.len(), 3);
    assert!(p.iter().any(|s| s.contains("new offender")));
    assert!(p.iter().any(|s| s.contains("shrank")));
    assert!(p.iter().any(|s| s.contains("no longer offends")));
}
