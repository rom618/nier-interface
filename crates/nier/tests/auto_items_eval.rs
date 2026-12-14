use nier::services::auto_items::{MODEL, Need, prompt, validate, without_named_open_items};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

fn kind_name(need: Need) -> &'static str {
    match need {
        Need::Question => "question",
        Need::Todo => "todo",
    }
}

fn ask(model: &str, prompt: &str) -> String {
    let dir = std::env::temp_dir();
    let mut child = Command::new("claude")
        .args(["-p", "--model", model, "--tools", "", "--no-session-persistence", "--setting-sources", ""])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(prompt.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "claude failed");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
#[ignore = "calls the real model; set NIER_AUTO_ITEMS_CASES to a directory holding cases.json"]
fn the_classifier_on_real_replies() {
    let dir = std::env::var("NIER_AUTO_ITEMS_CASES").unwrap();
    let model = std::env::var("NIER_AUTO_ITEMS_MODEL").unwrap_or_else(|_| MODEL.to_string());
    let runs: usize = std::env::var("NIER_AUTO_ITEMS_RUNS").map(|v| v.parse().unwrap()).unwrap_or(1);
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/cases.json")).unwrap()).unwrap();
    let mut tp: BTreeMap<&str, u32> = BTreeMap::new();
    let mut fp: BTreeMap<&str, u32> = BTreeMap::new();
    let mut fneg: BTreeMap<&str, u32> = BTreeMap::new();
    let mut expected: BTreeMap<&str, u32> = BTreeMap::new();
    let mut unusable = 0;
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let reply = case["reply"].as_str().unwrap();
        let want = case["expect"].as_str();
        let open: Vec<(i64, String, String)> =
            case["open"].as_array().unwrap().iter().map(|o| (o["id"].as_i64().unwrap(), o["kind"].as_str().unwrap().to_string(), o["text"].as_str().unwrap().to_string())).collect();
        for run in 1..=runs {
            let answer = ask(&model, &prompt(reply, &open, case["topic"].as_str().unwrap()));
            let found = match validate(1, &answer, reply) {
                Ok(f) => f,
                Err(e) => {
                    unusable += 1;
                    println!("{name} run {run}: UNUSABLE {e}");
                    continue;
                }
            };
            let open_ids: Vec<i64> = open.iter().map(|o| o.0).collect();
            let found = without_named_open_items(found, &open_ids);
            let got: Vec<&str> = found.iter().map(|f| kind_name(f.need)).collect();
            let allowed = case["count"].as_u64().unwrap_or(1);
            let mut right = 0;
            for k in &got {
                if Some(*k) == want && right < allowed {
                    right += 1;
                    *tp.entry(k).or_default() += 1;
                } else {
                    *fp.entry(k).or_default() += 1;
                }
            }
            if let Some(w) = want {
                let w = ["question", "todo"].into_iter().find(|k| *k == w).unwrap();
                *expected.entry(w).or_default() += 1;
                if right == 0 {
                    *fneg.entry(w).or_default() += 1;
                }
            }
            println!("{name} run {run}: expected {want:?} got {got:?} {}", if got.is_empty() && want.is_none() || right as usize == got.len() && right > 0 { "PASS" } else { "FAIL" });
        }
    }
    println!("model {model}, {} cases x {runs} runs, {unusable} unusable answers", cases.len());
    for k in ["question", "todo"] {
        let (t, f) = (tp.get(k).copied().unwrap_or(0), fp.get(k).copied().unwrap_or(0));
        let (e, m) = (expected.get(k).copied().unwrap_or(0), fneg.get(k).copied().unwrap_or(0));
        let precision = if t + f > 0 { format!("{:.0}%", 100.0 * t as f64 / (t + f) as f64) } else { "n/a".into() };
        let recall = if e > 0 { format!("{:.0}%", 100.0 * (e - m) as f64 / e as f64) } else { "n/a".into() };
        println!("{k}: precision {precision} ({t} right, {f} wrong), recall {recall} ({} of {e})", e - m);
    }
}
