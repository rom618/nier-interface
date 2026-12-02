mod common;
use serde_json::json;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

async fn env_with_repos() -> common::Env {
    let env = common::env().await;
    let r = |n: &str| env.state.config.reader_repos.iter().find(|(k, _)| k == n).unwrap().1.clone();
    let (nier, overseer, nine) = (r("nier"), r("overseer"), r("9s"));

    write(&nier, "AGENTS.md", "# Agent rules (nier)\n\nrules\n");
    write(&nier, "guidelines/README.md", "# Guidelines\n\nHow code is written.\n");
    write(&nier, "guidelines/coding.md", "# Coding\n\nWrite tests first.\n");
    write(&nier, "skills/ciel/SKILL.md", "---\nname: ciel\ndescription: Reviews issues.\n---\n\n# Ciel\n");
    write(&nier, "skills/nodoc/notes.md", "no skill file\n");
    write(&nier, "tools/README.md", "# Tools\n\n| Script | Used by |\n|---|---|\n| `guard.sh` | hard blocks |\n");
    write(&nier, "tools/guard.sh", "#!/bin/bash\n");
    write(&nier, "tools/tests/t.sh", "x\n");
    write(&nier, ".git/config.md", "secret\n");

    write(&overseer, "topics/ci.md", "---\nname: ci\nsummary: CI and deploys\nstatus: active\n---\n# CI\nauto deploy with runners\n");
    write(&overseer, "topics/old.md", "---\nname: old\nsummary: finished\nstatus: done\n---\nbody\n");
    write(&overseer, "topics/big/index.md", "---\nname: big\nsummary: a folder topic\nstatus: dormant\n---\n# Big\nsee [other](other.md)\n");
    write(&overseer, "topics/big/other.md", "# Other page\nneedle in a haystack\n");
    write(&overseer, "topics/big/archive.md", "# Archive\n");
    write(&overseer, "topics/.hidden.md", "x\n");
    write(&overseer, "machines/kuro.md", "# Kuro\n");
    write(&overseer, "notes.txt", "plain\n");
    write(&nine, "topics/app.md", "---\nname: app\nsummary: an app\nstatus: active\n---\nhello\n");
    env
}

fn root(env: &common::Env, name: &str) -> std::path::PathBuf {
    env.state.config.reader_repos.iter().find(|(k, _)| k == name).unwrap().1.clone()
}

#[tokio::test]
async fn reader_lists_only_the_three_repos() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/repos", None).await;
    assert_eq!(s, 200);
    let names: Vec<&str> = v.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["nier", "overseer", "9s"]);
    assert!(v.as_array().unwrap().iter().all(|r| r["available"] == true));
    for other in ["etc", "home", "x", "..", "topics"] {
        let (s, _) = env.call("GET", &format!("/api/reader/{other}/index"), None).await;
        assert_eq!(s, 404, "{other}");
        let (s, _) = env.call("GET", &format!("/api/reader/{other}/page?path=a.md"), None).await;
        assert_eq!(s, 404, "{other}");
    }
}

#[tokio::test]
async fn reader_requires_the_client_token() {
    let env = env_with_repos().await;
    let (s, _) = env.call_with("GET", "/api/reader/nier/index", None, &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn nier_index_has_four_sections_with_descriptions() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/nier/index", None).await;
    assert_eq!(s, 200);
    let sections = v["sections"].as_array().unwrap();
    let ids: Vec<&str> = sections.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["rules", "guidelines", "skills", "tools"]);
    assert_eq!(sections[0]["entries"][0]["path"], "AGENTS.md");
    assert_eq!(sections[0]["entries"][0]["title"], "Agent rules (nier)");
    let g = sections[1]["entries"].as_array().unwrap();
    assert_eq!(g[0]["path"], "guidelines/README.md");
    assert_eq!(g[1]["summary"], "Write tests first.");
    let sk = sections[2]["entries"].as_array().unwrap();
    assert_eq!(sk.len(), 1);
    assert_eq!(sk[0]["title"], "ciel");
    assert_eq!(sk[0]["summary"], "Reviews issues.");
    let tools = sections[3]["entries"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["title"], "guard.sh");
    assert_eq!(tools[0]["summary"], "hard blocks");
    assert_eq!(tools[0]["path"], "tools/README.md");
}

#[tokio::test]
async fn docs_index_reads_front_matter_orders_by_status_and_lists_folder_pages() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/overseer/index", None).await;
    assert_eq!(s, 200);
    let entries = v["sections"][0]["entries"].as_array().unwrap();
    let titles: Vec<&str> = entries.iter().map(|e| e["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["ci", "big", "old"]);
    assert_eq!(entries[0]["summary"], "CI and deploys");
    assert_eq!(entries[0]["status"], "active");
    assert_eq!(entries[1]["path"], "topics/big/index.md");
    assert_eq!(entries[1]["status"], "dormant");
    let kids: Vec<&str> = entries[1]["children"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(kids, ["topics/big/archive.md", "topics/big/other.md"]);
    assert_eq!(entries[1]["children"][1]["title"], "Other page");
}

#[tokio::test]
async fn page_returns_text_without_front_matter() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/overseer/page?path=topics/ci.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "ci");
    assert_eq!(v["front"]["summary"], "CI and deploys");
    assert_eq!(v["text"], "# CI\nauto deploy with runners\n");
    let (s, v) = env.call("GET", "/api/reader/overseer/page?path=machines/kuro.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Kuro");
    assert!(v["front"].is_null());
}

#[tokio::test]
async fn page_refuses_escapes_hidden_and_non_markdown() {
    let env = env_with_repos().await;
    let secret = env.dir.path().join("outside.md");
    std::fs::write(&secret, "outside secret").unwrap();
    for bad in ["../outside.md", "topics/../../outside.md", "/etc/passwd.md", ".git/config.md", "topics/.hidden.md", "%2e%2e/outside.md", "topics//ci.md", ""] {
        let (s, v) = env.call("GET", &format!("/api/reader/nier/page?path={bad}"), None).await;
        assert!(s == 400 || s == 404, "{bad}: {s}");
        assert!(!v.to_string().contains("outside secret"), "{bad}");
    }
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=../outside.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/nier/page?path=.git/config.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=topics/.hidden.md", None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=notes.txt", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/nier/page?path=tools/guard.sh", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=topics/missing.md", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=topics", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn page_refuses_symlinks_leaving_the_root_and_into_hidden_dirs() {
    let env = env_with_repos().await;
    let outside = env.dir.path().join("outside.md");
    std::fs::write(&outside, "outside secret").unwrap();
    let ov = root(&env, "overseer");
    std::os::unix::fs::symlink(&outside, ov.join("topics/leak.md")).unwrap();
    std::os::unix::fs::symlink(env.dir.path(), ov.join("topics/dirleak")).unwrap();
    let nier = root(&env, "nier");
    std::os::unix::fs::symlink(nier.join(".git/config.md"), ov.join("topics/hiddenleak.md")).ok();
    write(&ov, ".git/inner.md", "hidden inner");
    std::os::unix::fs::symlink(ov.join(".git/inner.md"), ov.join("topics/inner.md")).unwrap();
    for p in ["topics/leak.md", "topics/dirleak/outside.md", "topics/inner.md"] {
        let (s, v) = env.call("GET", &format!("/api/reader/overseer/page?path={p}"), None).await;
        assert_eq!(s, 400, "{p}");
        assert!(!v.to_string().contains("secret"));
    }
    let (_, idx) = env.call("GET", "/api/reader/overseer/index", None).await;
    let paths = idx.to_string();
    assert!(!paths.contains("leak"), "{paths}");
    assert!(!paths.contains("inner"), "{paths}");
    let (_, hits) = env.call("GET", "/api/reader/overseer/search?q=secret", None).await;
    assert_eq!(hits, json!([]));
}

#[tokio::test]
async fn page_inside_the_repo_through_a_symlink_is_allowed() {
    let env = env_with_repos().await;
    let ov = root(&env, "overseer");
    std::os::unix::fs::symlink(ov.join("topics/ci.md"), ov.join("machines/alias.md")).unwrap();
    let (s, v) = env.call("GET", "/api/reader/overseer/page?path=machines/alias.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "ci");
}

#[tokio::test]
async fn page_over_one_megabyte_is_refused() {
    let env = env_with_repos().await;
    let ov = root(&env, "overseer");
    write(&ov, "topics/huge.md", &"x".repeat(1024 * 1024 + 1));
    write(&ov, "topics/edge.md", &"y".repeat(1024 * 1024));
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=topics/huge.md", None).await;
    assert_eq!(s, 413);
    let (s, v) = env.call("GET", "/api/reader/overseer/page?path=topics/edge.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["size"], 1024 * 1024);
}

#[tokio::test]
async fn hidden_files_and_directories_are_not_listed_or_searched() {
    let env = env_with_repos().await;
    let (_, v) = env.call("GET", "/api/reader/overseer/index", None).await;
    assert!(!v.to_string().contains("hidden"));
    let (_, hits) = env.call("GET", "/api/reader/nier/search?q=secret", None).await;
    assert_eq!(hits, json!([]));
}

#[tokio::test]
async fn search_matches_file_name_title_and_text() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/overseer/search?q=needle", None).await;
    assert_eq!(s, 200);
    assert_eq!(v[0]["path"], "topics/big/other.md");
    assert!(v[0]["snippet"].as_str().unwrap().contains("needle in a haystack"));
    let (_, v) = env.call("GET", "/api/reader/overseer/search?q=kuro", None).await;
    assert_eq!(v[0]["path"], "machines/kuro.md");
    let (_, v) = env.call("GET", "/api/reader/overseer/search?q=CI%20and", None).await;
    assert_eq!(v[0]["path"], "topics/ci.md");
    let (_, v) = env.call("GET", "/api/reader/overseer/search?q=a", None).await;
    assert_eq!(v, json!([]));
    let (_, v) = env.call("GET", "/api/reader/overseer/search?q=zzzznothing", None).await;
    assert_eq!(v, json!([]));
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[tokio::test]
async fn log_lists_recent_commits_and_is_empty_without_git() {
    let env = env_with_repos().await;
    let ov = root(&env, "overseer");
    let (_, v) = env.call("GET", "/api/reader/9s/log", None).await;
    assert_eq!(v, json!([]));
    git(&ov, &["init", "-q"]);
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "first commit"]);
    write(&ov, "topics/new.md", "x\n");
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "second commit"]);
    let (s, v) = env.call("GET", "/api/reader/overseer/log", None).await;
    assert_eq!(s, 200);
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["subject"], "second commit");
    assert!(list[0]["date"].as_i64().unwrap() > 1_600_000_000_000);
    assert!(!list[0]["hash"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn refresh_pulls_fast_forward_and_reports_failures_without_an_error_status() {
    let env = env_with_repos().await;
    let base = env.dir.path().join("remote");
    std::fs::create_dir_all(&base).unwrap();
    let origin = base.join("origin.git");
    git(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    let ov = root(&env, "overseer");
    git(&ov, &["init", "-q"]);
    git(&ov, &["add", "-A"]);
    git(&ov, &["commit", "-q", "-m", "one"]);
    git(&ov, &["branch", "-M", "main"]);
    git(&ov, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&ov, &["push", "-q", "-u", "origin", "main"]);
    let other = base.join("other");
    git(&base, &["clone", "-q", origin.to_str().unwrap(), other.to_str().unwrap()]);
    write(&other, "topics/pulled.md", "# Pulled\n");
    git(&other, &["add", "-A"]);
    git(&other, &["commit", "-q", "-m", "two"]);
    git(&other, &["push", "-q"]);
    let (s, _) = env.call("GET", "/api/reader/overseer/page?path=topics/pulled.md", None).await;
    assert_eq!(s, 404);
    let (s, v) = env.call("POST", "/api/reader/overseer/refresh", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["ok"], true, "{v}");
    let (s, v) = env.call("GET", "/api/reader/overseer/page?path=topics/pulled.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["title"], "Pulled");

    let (s, v) = env.call("POST", "/api/reader/9s/refresh", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["ok"], false);
    assert!(!v["outcome"].as_str().unwrap().is_empty());
    let (s, _) = env.call("POST", "/api/reader/nope/refresh", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn missing_repo_folder_is_unavailable_and_not_found() {
    let env = common::env_with(|c| c.reader_repos = vec![("nier".into(), "/nonexistent-nier-root".into())]).await;
    let (_, v) = env.call("GET", "/api/reader/repos", None).await;
    assert_eq!(v[0]["available"], false);
    let (s, _) = env.call("GET", "/api/reader/nier/index", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_page_of_the_9s_repo_reads_like_any_other() {
    let env = env_with_repos().await;
    let (s, v) = env.call("GET", "/api/reader/9s/page?path=topics/app.md", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["text"], "hello\n");
}
