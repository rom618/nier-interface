mod common;
use common::scan::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const RANKS: &[(&str, u8)] = &[
    ("activity", 5),
    ("agent", 6),
    ("agent_keys", 3),
    ("agent_log", 3),
    ("agent_spec", 6),
    ("auth", 3),
    ("auto_items", 6),
    ("bootstrap", 3),
    ("bugs", 3),
    ("buttons", 6),
    ("ccflare", 6),
    ("cli", 8),
    ("commands", 6),
    ("config", 0),
    ("conversation", 4),
    ("culled_cleanup", 7),
    ("db", 1),
    ("delivery", 5),
    ("dev", 6),
    ("disk", 3),
    ("engine", 1),
    ("error", 0),
    ("extra_listener", 7),
    ("health", 3),
    ("held", 4),
    ("http", 8),
    ("internal", 8),
    ("item_change", 4),
    ("items", 4),
    ("laposte", 6),
    ("large_files", 7),
    ("lib", 9),
    ("live", 5),
    ("main", 9),
    ("me", 6),
    ("message", 3),
    ("migrate", 6),
    ("mirror", 6),
    ("mirror_watch", 7),
    ("models", 3),
    ("pending", 4),
    ("perm_rules", 4),
    ("proposals", 6),
    ("reader", 6),
    ("redact", 3),
    ("retention", 7),
    ("routing", 6),
    ("scripts", 6),
    ("side", 6),
    ("slots", 4),
    ("snapshot", 3),
    ("sort", 4),
    ("sort_sessions", 4),
    ("split", 6),
    ("stable_exe", 3),
    ("stats", 6),
    ("stream", 3),
    ("subagents", 5),
    ("tasks", 5),
    ("todo_import", 6),
    ("topic_bundle", 3),
    ("topic_change", 6),
    ("topic_export", 6),
    ("topic_files", 3),
    ("topic_import", 6),
    ("topic_messages", 6),
    ("topic_ops", 4),
    ("topics", 4),
    ("transcript_change", 4),
    ("transcripts", 4),
    ("update", 7),
    ("upkeep", 7),
    ("usage", 6),
    ("util", 0),
    ("warming", 5),
    ("web", 8),
    ("workers", 5),
];

const ALLOWED_BACK_EDGES: &[(&str, usize)] = &[
    ("activity->workers", 1),
    ("ccflare->stats", 1),
    ("ccflare->usage", 1),
    ("conversation->delivery", 1),
    ("conversation->workers", 1),
    ("delivery->workers", 1),
    ("disk->conversation", 1),
    ("disk->stream", 1),
    ("disk->workers", 1),
    ("error->db", 1),
    ("held->delivery", 1),
    ("held->workers", 1),
    ("item_change->topic_change", 1),
    ("items->laposte", 1),
    ("items->pending", 1),
    ("items->proposals", 1),
    ("items->routing", 1),
    ("items->workers", 1),
    ("live->warming", 1),
    ("live->workers", 1),
    ("message->commands", 1),
    ("message->conversation", 1),
    ("pending->items", 1),
    ("pending->workers", 1),
    ("perm_rules->workers", 1),
    ("redact->transcripts", 1),
    ("slots->sort", 1),
    ("sort->sort_sessions", 1),
    ("sort->topic_change", 1),
    ("sort->topics", 1),
    ("sort->workers", 1),
    ("sort_sessions->sort", 1),
    ("sort_sessions->topic_change", 1),
    ("sort_sessions->topics", 1),
    ("sort_sessions->transcript_change", 1),
    ("sort_sessions->workers", 1),
    ("split->topic_change", 1),
    ("stats->usage", 1),
    ("stream->activity", 1),
    ("stream->conversation", 1),
    ("stream->disk", 1),
    ("stream->items", 1),
    ("stream->live", 1),
    ("stream->subagents", 1),
    ("stream->tasks", 1),
    ("subagents->workers", 1),
    ("topic_change->split", 1),
    ("topic_ops->topic_change", 1),
    ("topic_ops->workers", 1),
    ("topics->laposte", 1),
    ("topics->live", 1),
    ("topics->slots", 1),
    ("topics->sort", 1),
    ("topics->topic_change", 1),
    ("topics->workers", 1),
    ("transcript_change->agent", 1),
    ("transcript_change->sort_sessions", 1),
    ("transcript_change->topic_change", 1),
    ("transcript_change->transcripts", 1),
    ("transcripts->transcript_change", 1),
    ("usage->ccflare", 1),
    ("usage->stats", 1),
    ("warming->live", 1),
    ("warming->workers", 1),
    ("workers->activity", 1),
    ("workers->auto_items", 1),
    ("workers->delivery", 1),
    ("workers->live", 1),
    ("workers->subagents", 1),
    ("workers->warming", 1),
];

const DB_IMPORTS_SERVICES: &[(&str, usize)] = &[];

const HTTP_DB_ALLOWED: &[(&str, usize)] = &[
    ("http/agent/items.rs", 1),
    ("http/agent/sort.rs", 1),
    ("http/agent/topics.rs", 1),
    ("http/agent/writes.rs", 1),
    ("http/conversation.rs", 1),
    ("http/held.rs", 1),
    ("http/sort.rs", 1),
    ("http/stats.rs", 1),
    ("http/topics.rs", 1),
    ("http/upkeep.rs", 1),
];

const TOPS: &[&str] = &["cli", "config", "db", "engine", "error", "http", "internal", "util"];

struct Edge {
    file: String,
    from: String,
    to: String,
}

fn rank_of(node: &str) -> u8 {
    let name = node.strip_prefix("services::").unwrap_or(node);
    RANKS.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("module {name} has no rank in RANKS")).1
}

fn service_modules(files: &[SrcFile]) -> BTreeSet<String> {
    files.iter().filter(|f| f.rel.starts_with("services/")).map(|f| module_of(&f.rel)).filter(|m| m != "mod").collect()
}

fn skip_ws(s: &str) -> &str {
    s.trim_start()
}

fn ident_at(s: &str) -> &str {
    let end = s.bytes().position(|b| !(b.is_ascii_alphanumeric() || b == b'_')).unwrap_or(s.len());
    &s[..end]
}

fn group_items(s: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut start = 1;
    let mut items = Vec::new();
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    items.push(&s[start..i]);
                    return items;
                }
            }
            ',' if depth == 1 => {
                items.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items
}

fn targets_after(s: &str, in_services: bool, mods: &BTreeSet<String>, out: &mut Vec<String>) {
    let s = skip_ws(s);
    if s.starts_with('{') {
        for item in group_items(s) {
            targets_after(item, in_services, mods, out);
        }
        return;
    }
    let id = ident_at(s);
    if id.is_empty() {
        return;
    }
    let rest = &s[id.len()..];
    if in_services {
        if mods.contains(id) {
            out.push(format!("services::{id}"));
        }
    } else if id == "services" {
        if let Some(r) = rest.strip_prefix("::") {
            targets_after(r, true, mods, out);
        }
    } else if TOPS.contains(&id) {
        out.push(id.to_string());
    }
}

fn bare_refs(masked: &str, word: &str, in_services_ctx: bool, mods: &BTreeSet<String>, out: &mut Vec<String>) {
    let pat = format!("{word}::");
    let b = masked.as_bytes();
    let mut from = 0;
    while let Some(p) = masked[from..].find(&pat) {
        let at = from + p;
        from = at + pat.len();
        let before = if at == 0 { b' ' } else { b[at - 1] };
        if before.is_ascii_alphanumeric() || before == b'_' || before == b':' || before == b'.' {
            continue;
        }
        let rest = &masked[at + pat.len()..];
        if word == "services" {
            targets_after(rest, true, mods, out);
        } else if word == "super" || word == "super::super" {
            targets_after(rest, in_services_ctx, mods, out);
        } else if TOPS.contains(&word) {
            out.push(word.to_string());
        }
    }
}

fn edges(files: &[SrcFile], mods: &BTreeSet<String>) -> Vec<Edge> {
    let mut all = Vec::new();
    for f in files {
        let from = module_of(&f.rel);
        let masked = mask(prod_part(&f.text));
        let mut targets = Vec::new();
        let mut from_idx = 0;
        while let Some(p) = masked[from_idx..].find("crate::") {
            let at = from_idx + p;
            from_idx = at + 7;
            let before = if at == 0 { b' ' } else { masked.as_bytes()[at - 1] };
            if before.is_ascii_alphanumeric() || before == b'_' {
                continue;
            }
            targets_after(&masked[at + 7..], false, mods, &mut targets);
        }
        bare_refs(&masked, "services", true, mods, &mut targets);
        for w in TOPS {
            bare_refs(&masked, w, false, mods, &mut targets);
        }
        let parts: Vec<&str> = f.rel.split('/').collect();
        if parts[0] == "services" {
            let is_mod = parts.last() == Some(&"mod.rs");
            if parts.len() == 2 || is_mod {
                bare_refs(&masked, "super", true, mods, &mut targets);
            } else if parts.len() > 2 {
                let mut k = 0;
                while let Some(p) = masked[k..].find("super::super::") {
                    let at = k + p;
                    k = at + 14;
                    targets_after(&masked[at + 14..], true, mods, &mut targets);
                }
            }
        }
        let uniq: BTreeSet<String> = targets.into_iter().collect();
        for to in uniq {
            let to_node = to.strip_prefix("services::").unwrap_or(&to).to_string();
            if to_node != from {
                all.push(Edge { file: f.rel.clone(), from: from.clone(), to: to_node });
            }
        }
    }
    all
}

fn sccs(nodes: &BTreeSet<String>, graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct T<'a> {
        graph: &'a BTreeMap<String, BTreeSet<String>>,
        index: BTreeMap<String, usize>,
        low: BTreeMap<String, usize>,
        on: BTreeSet<String>,
        stack: Vec<String>,
        next: usize,
        out: Vec<Vec<String>>,
    }
    fn visit(t: &mut T, v: &str) {
        t.index.insert(v.to_string(), t.next);
        t.low.insert(v.to_string(), t.next);
        t.next += 1;
        t.stack.push(v.to_string());
        t.on.insert(v.to_string());
        let succ: Vec<String> = t.graph.get(v).map(|s| s.iter().cloned().collect()).unwrap_or_default();
        for w in succ {
            if !t.index.contains_key(&w) {
                visit(t, &w);
                let l = t.low[v].min(t.low[&w]);
                t.low.insert(v.to_string(), l);
            } else if t.on.contains(&w) {
                let l = t.low[v].min(t.index[&w]);
                t.low.insert(v.to_string(), l);
            }
        }
        if t.low[v] == t.index[v] {
            let mut comp = Vec::new();
            loop {
                let w = t.stack.pop().unwrap();
                t.on.remove(&w);
                comp.push(w.clone());
                if w == v {
                    break;
                }
            }
            comp.sort();
            t.out.push(comp);
        }
    }
    let mut t = T { graph, index: BTreeMap::new(), low: BTreeMap::new(), on: BTreeSet::new(), stack: Vec::new(), next: 0, out: Vec::new() };
    for n in nodes {
        if !t.index.contains_key(n) {
            visit(&mut t, n);
        }
    }
    t.out
}

fn graph_of(nodes: &BTreeSet<String>, pairs: &BTreeSet<(String, String)>) -> BTreeMap<String, BTreeSet<String>> {
    let mut g: BTreeMap<String, BTreeSet<String>> = nodes.iter().map(|n| (n.clone(), BTreeSet::new())).collect();
    for (a, b) in pairs {
        g.get_mut(a).unwrap().insert(b.clone());
    }
    g
}

fn pairs_of(all: &[Edge]) -> BTreeSet<(String, String)> {
    all.iter().map(|e| (e.from.clone(), e.to.clone())).collect()
}

#[test]
fn every_module_has_a_rank_and_the_graph_only_goes_down() {
    let files = rust_files();
    let mods = service_modules(&files);
    let all = edges(&files, &mods);
    let mut nodes: BTreeSet<String> = mods.clone();
    for f in &files {
        nodes.insert(module_of(&f.rel));
    }
    nodes.remove("mod");
    for n in &nodes {
        rank_of(n);
    }
    let covered: BTreeSet<&str> = RANKS.iter().map(|(n, _)| *n).collect();
    let stale: Vec<&&str> = covered.iter().filter(|n| !nodes.contains(**n)).collect();
    assert!(stale.is_empty(), "RANKS names modules that no longer exist: {stale:?}");

    let pairs: BTreeSet<(String, String)> = pairs_of(&all).into_iter().filter(|(a, b)| !(a == "db" || a == "engine") || !is_service(b, &mods)).collect();
    let full = graph_of(&nodes, &pairs_of(&all));
    let biggest_full = sccs(&nodes, &full).iter().map(|c| c.len()).max().unwrap_or(0);
    let two_way = pairs.iter().filter(|(a, b)| a < b && pairs.contains(&(b.clone(), a.clone()))).count();

    let (back, rest): (Vec<_>, Vec<_>) = pairs.iter().cloned().partition(|(a, b)| rank_of(a) < rank_of(b));
    let rest_set: BTreeSet<(String, String)> = rest.into_iter().collect();
    let g = graph_of(&nodes, &rest_set);
    let comps = sccs(&nodes, &g);
    let mut in_cycle: BTreeMap<String, usize> = BTreeMap::new();
    for (i, c) in comps.iter().enumerate() {
        if c.len() > 1 {
            for n in c {
                in_cycle.insert(n.clone(), i);
            }
        }
    }
    let mut violating: BTreeMap<String, usize> = BTreeMap::new();
    for (a, b) in &back {
        violating.insert(format!("{a}->{b}"), 1);
    }
    for (a, b) in &rest_set {
        if in_cycle.get(a).is_some() && in_cycle.get(a) == in_cycle.get(b) {
            violating.insert(format!("{a}->{b}"), 1);
        }
    }
    println!("biggest strongly connected component: {biggest_full}");
    println!("two-way pairs: {two_way}");
    println!("rank-violating or cycle-closing edges: {}", violating.len());
    print_table("ALLOWED_BACK_EDGES", &violating);
    let problems = ratchet("ALLOWED_BACK_EDGES", &violating, ALLOWED_BACK_EDGES);
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let allowed: BTreeSet<(String, String)> = ALLOWED_BACK_EDGES
        .iter()
        .map(|(e, _)| {
            let (a, b) = e.split_once("->").unwrap();
            (a.to_string(), b.to_string())
        })
        .collect();
    let remaining: BTreeSet<(String, String)> = pairs.difference(&allowed).cloned().collect();
    let left = sccs(&nodes, &graph_of(&nodes, &remaining));
    let cyclic: Vec<&Vec<String>> = left.iter().filter(|c| c.len() > 1).collect();
    assert!(cyclic.is_empty(), "cycles outside ALLOWED_BACK_EDGES: {cyclic:?}");
}

fn is_service(node: &str, mods: &BTreeSet<String>) -> bool {
    mods.contains(node)
}

#[test]
fn engines_never_import_services_db_or_http() {
    let files = rust_files();
    let mods = service_modules(&files);
    let bad: Vec<String> = edges(&files, &mods)
        .into_iter()
        .filter(|e| e.file.starts_with("engine/") && (e.to == "db" || e.to == "http" || is_service(&e.to, &mods)))
        .map(|e| format!("{} -> {}", e.file, e.to))
        .collect();
    assert!(bad.is_empty(), "engine imports upward: {bad:?}");
}

#[test]
fn db_imports_no_services_beyond_the_table() {
    let files = rust_files();
    let mods = service_modules(&files);
    let mut cur: BTreeMap<String, usize> = BTreeMap::new();
    for e in edges(&files, &mods) {
        if e.file.starts_with("db/") && is_service(&e.to, &mods) {
            *cur.entry(e.file.clone()).or_insert(0) += 1;
        }
    }
    print_table("DB_IMPORTS_SERVICES", &cur);
    let problems = ratchet("DB_IMPORTS_SERVICES", &cur, DB_IMPORTS_SERVICES);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn http_reaches_db_only_through_the_table() {
    let files = rust_files();
    let mods = service_modules(&files);
    let mut cur: BTreeMap<String, usize> = BTreeMap::new();
    for e in edges(&files, &mods) {
        if e.file.starts_with("http/") && e.to == "db" {
            cur.insert(e.file.clone(), 1);
        }
    }
    print_table("HTTP_DB_ALLOWED", &cur);
    let problems = ratchet("HTTP_DB_ALLOWED", &cur, HTTP_DB_ALLOWED);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn rust_files_old(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files_old(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn sqlx_only_in_db_module() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files_old(&src, &mut files);
    let allowed = ["db"];
    let mut offenders = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).unwrap();
        let first = rel.components().next().unwrap().as_os_str().to_string_lossy().to_string();
        if allowed.contains(&first.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        if text.contains("sqlx::") || text.contains("use sqlx") {
            offenders.push(rel.display().to_string());
        }
    }
    assert!(offenders.is_empty(), "sqlx used outside db/: {offenders:?}");
}
