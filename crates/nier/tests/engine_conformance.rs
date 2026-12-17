mod common;
use common::scan::*;
use nier::engine::agy::wire::{COMPACT, Link, PROMPT, Parser as AgyParser};
use nier::engine::claude_code::transcript::Tailer;
use nier::engine::fake::FakeEngine;
use nier::engine::multi::{MultiEngine, worker_name};
use nier::engine::parse::LineParser;
use nier::engine::profile::{profile, profiles};
use nier::engine::{Engine, EngineEvent, EngineEventKind, EngineKind, WorkerHandle, WorkerSpec};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HAND_WRITTEN_WITHOUT_TURN_END: &[EngineKind] = &[EngineKind::ClaudeCode, EngineKind::Codex];

type Make = Box<dyn Fn() -> Box<dyn LineParser + Send>>;

struct Case {
    kind: EngineKind,
    path: PathBuf,
    make: Make,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn jsonl_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            jsonl_under(&p, out);
        } else if p.extension().is_some_and(|e| e == "jsonl") {
            out.push(p);
        }
    }
}

fn agy_case(file: &str, session: &'static str, methods: &'static [(i64, &'static str)]) -> Case {
    let make: Make = Box::new(move || {
        let link = Link::default();
        for (id, label) in methods {
            link.methods.lock().unwrap().insert(*id, label.to_string());
        }
        Box::new(AgyParser::new(session.into(), "nier-agy-3".into(), "gemini-4-hydrogen".into(), link))
    });
    Case { kind: EngineKind::Agy, path: fixtures().join(file), make }
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    let (dir, dirs) = (fixtures().join("transcripts"), [(EngineKind::ClaudeCode, "claude"), (EngineKind::Pi, "pi"), (EngineKind::Codex, "codex")]);
    for (kind, sub) in dirs {
        let mut files = Vec::new();
        jsonl_under(&dir.join(sub), &mut files);
        let make = profile(kind).parser.expect("a transcript parser");
        out.extend(files.into_iter().map(|path| Case { kind, path, make: Box::new(make) }));
    }
    out.push(agy_case("agy-tools-and-cancel.jsonl", "33c18c0f-7125-4574-bfd4-982f10e7ea2b", &[(3, PROMPT), (4, PROMPT)]));
    out.push(agy_case("agy-compact.jsonl", "8090e0d8-2e3f-4472-928b-de0238c816c2", &[(4, PROMPT), (5, COMPACT)]));
    out
}

fn run_whole(case: &Case) -> Vec<EngineEvent> {
    let mut tailer = Tailer::with_parser(case.path.clone(), (case.make)());
    let mut events = tailer.poll().unwrap();
    events.extend(tailer.settle());
    events
}

fn run_halves(case: &Case) -> Vec<EngineEvent> {
    let bytes = std::fs::read(&case.path).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("t.jsonl");
    let cut = bytes.len() / 2;
    std::fs::write(&copy, &bytes[..cut]).unwrap();
    let mut tailer = Tailer::with_parser(copy.clone(), (case.make)());
    let mut events = tailer.poll().unwrap();
    std::fs::write(&copy, &bytes).unwrap();
    events.extend(tailer.poll().unwrap());
    events.extend(tailer.settle());
    events
}

fn name(case: &Case) -> String {
    format!("{} {}", case.kind.id(), case.path.strip_prefix(fixtures()).unwrap().display())
}

#[test]
fn every_engine_has_a_complete_profile() {
    for kind in EngineKind::ALL {
        let p = profile(kind);
        assert_eq!(p.kind, kind);
        assert_eq!(p.id, kind.id());
        assert!(!p.label.is_empty() && !p.name_prefix.is_empty(), "{}", p.id);
        assert!(p.name_prefix.starts_with("nier-") && p.name_prefix.ends_with('-'), "{}", p.id);
        assert!(p.capabilities.contains(&"session_id"), "{}", p.id);
        assert_eq!(p.capabilities.contains(&"effort"), !p.efforts.is_empty(), "{} efforts follow the effort capability", p.id);
        assert!(!p.provider_prefixed_models || p.capabilities.contains(&"models"), "{}", p.id);
        assert!((p.context_window)("some-model") >= 200_000, "{}", p.id);
    }
}

#[test]
fn name_prefixes_are_unique_and_route_back() {
    let others: Vec<&str> = profiles().iter().filter(|p| p.kind != EngineKind::DEFAULT).map(|p| p.name_prefix).collect();
    for (i, a) in others.iter().enumerate() {
        for (j, b) in others.iter().enumerate() {
            assert!(i == j || !b.starts_with(a), "{a} is a prefix of {b}");
        }
        assert!(a.starts_with(profile(EngineKind::DEFAULT).name_prefix));
    }
    let fakes: Vec<Arc<FakeEngine>> = (0..4).map(|_| Arc::new(FakeEngine::new())).collect();
    let multi = MultiEngine::new(fakes[0].clone(), fakes[1].clone(), fakes[2].clone(), fakes[3].clone());
    let spec = |name: String| WorkerSpec { effort: None, name, cwd: "/tmp".into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: "/tmp/w".into(), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: false };
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    rt.block_on(async {
        for (slot, kind) in EngineKind::ALL.into_iter().enumerate() {
            let name = worker_name(kind.id(), 7);
            multi.start(spec(name.clone())).await.unwrap();
            for (i, fake) in fakes.iter().enumerate() {
                assert_eq!(fake.names().contains(&name), i == slot, "{name} landed on slot {i}");
            }
            assert!(multi.alive(&WorkerHandle { name }).await);
        }
    });
}

#[test]
fn every_engine_has_a_fixture() {
    let all = cases();
    for kind in EngineKind::ALL {
        assert!(all.iter().any(|c| c.kind == kind), "no fixture for {}", kind.id());
    }
    for c in &all {
        assert!(c.path.is_file(), "{}", name(c));
    }
}

#[test]
fn fixtures_parse_cleanly_and_the_same_in_two_halves() {
    let mut problems = Vec::new();
    for case in cases() {
        let who = name(&case);
        let events = run_whole(&case);
        let mut calls = BTreeSet::new();
        for e in &events {
            match &e.kind {
                EngineEventKind::Unreadable { message } => problems.push(format!("{who}: unreadable {message}")),
                EngineEventKind::ToolCall { id, .. } => {
                    calls.insert(id.clone());
                }
                EngineEventKind::ToolResult { tool_use_id, .. } if !calls.contains(tool_use_id) => problems.push(format!("{who}: result {tool_use_id} has no earlier call")),
                EngineEventKind::Usage { input, cache_write, cache_read, output, .. } if *input < 0 || *cache_write < 0 || *cache_read < 0 || *output < 0 => problems.push(format!("{who}: negative usage")),
                _ => {}
            }
        }
        let replies = events.iter().filter(|e| matches!(e.kind, EngineEventKind::AssistantText { .. })).count();
        let ends = events.iter().filter(|e| matches!(&e.kind, EngineEventKind::TurnEnd) || matches!(&e.kind, EngineEventKind::UserText { text } if text.contains("[Request interrupted"))).count();
        if replies > 0 && ends == 0 && !HAND_WRITTEN_WITHOUT_TURN_END.contains(&case.kind) {
            problems.push(format!("{who}: {replies} replies and no turn end or interrupt"));
        }
        if run_halves(&case) != events {
            problems.push(format!("{who}: two halves give other events than one read"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn services_only_ask_capabilities_some_profile_declares() {
    let declared: BTreeSet<&str> = profiles().iter().flat_map(|p| p.capabilities.iter().copied()).collect();
    let mut asked = BTreeSet::new();
    for f in rust_files() {
        if f.rel.starts_with("engine/") {
            continue;
        }
        let text = prod_part(&f.text);
        for (at, _) in text.match_indices(".has(") {
            let rest = &text[at..];
            let call = &rest[..rest.find(')').unwrap_or(rest.len())];
            if let Some(end) = call.rfind('"') {
                let start = call[..end].rfind('"').unwrap();
                asked.insert((call[start + 1..end].to_string(), f.rel.clone()));
            }
        }
    }
    assert!(!asked.is_empty());
    let missing: Vec<String> = asked.iter().filter(|(c, _)| !declared.contains(c.as_str())).map(|(c, f)| format!("{f} asks {c}")).collect();
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
