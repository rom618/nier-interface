use crate::util::sync::lock;
use crate::util::winpath;
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

pub const MARK: &str = "[private]";

struct Cached {
    file: PathBuf,
    mtime: Option<SystemTime>,
    forms: Vec<String>,
    missing_logged: bool,
}

static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());

pub fn forms(paths: &[String], home: &Path) -> Vec<String> {
    if winpath::is_windows(&home.to_string_lossy()) {
        return windows_forms(paths, &home.to_string_lossy());
    }
    let home = home.to_string_lossy().trim_end_matches('/').to_string();
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        let p = p.trim_end_matches('/');
        if p.is_empty() {
            continue;
        }
        let mut push = |s: String| {
            if !out.contains(&s) {
                out.push(s);
            }
        };
        match p.strip_prefix("~/") {
            Some(rest) if !home.is_empty() => {
                push(format!("{home}/{rest}"));
                push(format!("~/{rest}"));
            }
            _ => {
                if !home.is_empty()
                    && let Some(rest) = p.strip_prefix(&format!("{home}/"))
                {
                    push(format!("~/{rest}"));
                }
                if p != "~" {
                    push(p.to_string());
                }
            }
        }
    }
    out
}

/// Each private path as `~/...`, `C:/...` and `/c/...`; `hits` then ignores case and the kind and number of separators.
fn windows_forms(paths: &[String], home: &str) -> Vec<String> {
    let home = winpath::forward(home).trim_end_matches('/').to_string();
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        let p = winpath::forward(p).trim_end_matches('/').to_string();
        let p = winpath::from_posix(&p).unwrap_or(p);
        if p.is_empty() || p == "~" {
            continue;
        }
        let (full, relative) = match p.strip_prefix("~/") {
            Some(rest) => (format!("{home}/{rest}"), Some(rest.to_string())),
            None => (p.clone(), winpath::below(&p, &home)),
        };
        // A share keeps its `\\`, by which `hits` knows a Windows list.
        let full = if full.starts_with("//") { winpath::backward(&full) } else { full };
        let git_bash = winpath::drive(&full).map(|_| winpath::posix(&full));
        for form in relative.map(|r| format!("~/{r}")).into_iter().chain([full]).chain(git_bash) {
            if !out.contains(&form) {
                out.push(form);
            }
        }
    }
    out
}

fn windows_list(paths: &[String]) -> bool {
    paths.iter().any(|p| winpath::is_windows(p))
}

fn hits(text: &str, paths: &[String]) -> bool {
    if windows_list(paths) {
        let text = winpath::fold(text);
        return paths.iter().any(|p| !p.is_empty() && text.contains(&winpath::fold(p)));
    }
    paths.iter().any(|p| !p.is_empty() && text.contains(p.as_str()))
}

/// Every word a private path touches becomes one mark: a Windows user folder may hold spaces.
fn mask(text: &str, paths: &[String]) -> String {
    let (folded, spans) = winpath::fold_spans(text);
    let mut words: Vec<(usize, usize)> = Vec::new();
    for needle in paths.iter().map(|p| winpath::fold(p)).filter(|n| !n.is_empty()) {
        for (at, found) in folded.match_indices(&needle) {
            let (from, to) = (spans[at].0, spans[at + found.len() - 1].1);
            let from = text[..from].char_indices().rfind(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
            let to = text[to..].find(char::is_whitespace).map_or(text.len(), |i| to + i);
            words.push((from, to));
        }
    }
    words.sort_unstable();
    let (mut out, mut done) = (String::with_capacity(text.len()), 0);
    let mut open: Option<(usize, usize)> = None;
    for (from, to) in words.into_iter().chain([(text.len() + 1, text.len() + 1)]) {
        match &mut open {
            Some((_, end)) if from <= *end => *end = (*end).max(to),
            _ => {
                if let Some((start, end)) = open.replace((from, to)) {
                    out.push_str(&text[done..start]);
                    out.push_str(MARK);
                    done = end;
                }
            }
        }
    }
    out.push_str(&text[done..]);
    out
}

pub fn redact(kind: &str, text: &str, paths: &[String]) -> (String, bool) {
    if paths.is_empty() || !hits(text, paths) {
        return (text.to_string(), false);
    }
    if matches!(kind, "tool_call" | "tool_result") {
        return (MARK.to_string(), true);
    }
    if windows_list(paths) {
        return (mask(text, paths), true);
    }
    let mut out = String::with_capacity(text.len());
    let mut token_start: Option<usize> = None;
    let mut changed = false;
    let mut flush = |out: &mut String, token: &str| {
        if hits(token, paths) {
            out.push_str(MARK);
            changed = true;
        } else {
            out.push_str(token);
        }
    };
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = token_start.take() {
                flush(&mut out, &text[s..i]);
            }
            out.push(c);
        } else if token_start.is_none() {
            token_start = Some(i);
        }
    }
    if let Some(s) = token_start {
        flush(&mut out, &text[s..]);
    }
    (out, changed)
}

pub fn redact_body(kind: &str, body: &Value, paths: &[String]) -> (Value, bool) {
    if paths.is_empty() {
        return (body.clone(), false);
    }
    let mut body = body.clone();
    let mut changed = false;
    match kind {
        "tool_call" => {
            if let Some(input) = body.get("input")
                && hits(&input.to_string(), paths)
            {
                body["input"] = Value::String(MARK.to_string());
                changed = true;
            }
        }
        "tool_result" => {
            if let Some(content) = body.get("content")
                && hits(&content.as_str().map(str::to_string).unwrap_or_else(|| content.to_string()), paths)
            {
                body["content"] = Value::String(MARK.to_string());
                changed = true;
            }
        }
        "shell_output" => {
            for field in ["stdout", "stderr"] {
                if body.get(field).and_then(Value::as_str).is_some_and(|t| hits(t, paths)) {
                    body[field] = Value::String(MARK.to_string());
                    changed = true;
                }
            }
        }
        "user_text" | "assistant_text" | "button" | "notice" => {
            for field in ["text", "sent_text"] {
                if let Some(t) = body.get(field).and_then(Value::as_str) {
                    let (r, c) = redact(kind, t, paths);
                    if c {
                        body[field] = Value::String(r);
                        changed = true;
                    }
                }
            }
        }
        _ => {}
    }
    (body, changed)
}

pub fn live_paths(state: &AppState) -> Vec<String> {
    let file = state.config.private_paths_file.clone();
    let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let mut cache = lock(&CACHE);
    if let Some(c) = cache.iter().find(|c| c.file == file && c.mtime == mtime && (mtime.is_some() || c.missing_logged)) {
        return c.forms.clone();
    }
    let home = crate::platform::dirs::home_opt().unwrap_or_default();
    let (forms, missing) = match load_private_paths(&file, &home) {
        Ok(p) => (self::forms(&p, &home), false),
        Err(_) => (Vec::new(), true),
    };
    if missing {
        tracing::warn!("private paths file is missing or unreadable; live events are stored without redaction");
    }
    cache.retain(|c| c.file != file);
    cache.push(Cached { file, mtime, forms: forms.clone(), missing_logged: missing });
    forms
}

fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path {
        "~" => home.to_path_buf(),
        p => p.strip_prefix("~/").map(|rest| home.join(rest)).unwrap_or_else(|| PathBuf::from(p)),
    }
}

pub fn load_private_paths(file: &Path, home: &Path) -> ServiceResult<Vec<String>> {
    let text = std::fs::read_to_string(file).map_err(|_| ServiceError::Conflict(format!("private paths file {} is missing or unreadable; the scan does not run without it", file.display())))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let expanded = expand_home(line, home).to_string_lossy().trim_end_matches('/').to_string();
        if !expanded.is_empty() {
            out.push(expanded);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(items: &[&str]) -> Vec<String> {
        forms(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Path::new("/h/u"))
    }

    #[test]
    fn forms_expand_both_ways() {
        assert_eq!(p(&["/h/u/Media"]), vec!["~/Media", "/h/u/Media"]);
        assert_eq!(p(&["~/Media"]), vec!["/h/u/Media", "~/Media"]);
        assert_eq!(p(&["/vault/x/"]), vec!["/vault/x"]);
        assert_eq!(p(&["~"]), Vec::<String>::new());
    }

    #[test]
    fn text_rule_replaces_only_the_tokens_that_hit() {
        let paths = p(&["/h/u/Media"]);
        let (t, c) = redact("user_text", "look at /h/u/Media/a.txt and\n~/Media/b ok", &paths);
        assert_eq!(t, "look at [private] and\n[private] ok");
        assert!(c);
    }

    #[test]
    fn a_path_before_punctuation_is_covered() {
        let paths = p(&["/vault/x"]);
        assert_eq!(redact("assistant_text", "saved to /vault/x/f.", &paths).0, "saved to [private]");
        assert_eq!(redact("assistant_text", "(see /vault/x),  yes", &paths).0, "(see [private]  yes");
    }

    #[test]
    fn clean_text_is_returned_unchanged() {
        let paths = p(&["/vault/x"]);
        assert_eq!(redact("user_text", "  hello  world ", &paths), ("  hello  world ".to_string(), false));
        assert_eq!(redact("user_text", "anything", &[]), ("anything".to_string(), false));
    }

    #[test]
    fn tool_rule_replaces_the_whole_text() {
        let paths = p(&["/vault/x"]);
        assert_eq!(redact("tool_result", "line one\nline /vault/x/two", &paths), ("[private]".to_string(), true));
        assert_eq!(redact("tool_call", "ls /vault/x", &paths), ("[private]".to_string(), true));
        assert_eq!(redact("tool_result", "fine", &paths), ("fine".to_string(), false));
    }

    #[test]
    fn body_rules_follow_the_kind() {
        let paths = p(&["/vault/x"]);
        let call = serde_json::json!({"id": "c", "name": "Bash", "input": {"command": "cat /vault/x/a"}});
        let (b, c) = redact_body("tool_call", &call, &paths);
        assert!(c);
        assert_eq!(b["input"], "[private]");
        assert_eq!(b["name"], "Bash");
        let res = serde_json::json!({"tool_use_id": "c", "content": "data /vault/x/a", "is_error": false});
        assert_eq!(redact_body("tool_result", &res, &paths).0["content"], "[private]");
        let text = serde_json::json!({"text": "open /vault/x/a now", "message_id": "m"});
        let (b, c) = redact_body("assistant_text", &text, &paths);
        assert!((b["text"] == "open [private] now") && c);
        assert_eq!(redact_body("usage", &text, &paths), (text.clone(), false));
    }

    fn windows(items: &[&str]) -> Vec<String> {
        forms(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Path::new(r"C:\Users\Jo Éva"))
    }

    #[test]
    fn a_windows_path_is_listed_under_home_on_its_drive_and_as_git_bash_names_it() {
        let all = ["~/Vault", "C:/Users/Jo Éva/Vault", "/c/Users/Jo Éva/Vault"];
        for line in [r"C:\Users\Jo Éva\Vault\", "c:/users/jo éva/Vault", r"~\Vault", "~/Vault", "/c/Users/Jo Éva/Vault"] {
            let got = windows(&[line]);
            assert_eq!(got.iter().map(|f| winpath::fold(f)).collect::<Vec<_>>(), all.map(winpath::fold), "{line}: {got:?}");
        }
        assert_eq!(windows(&[r"D:\gate"]), ["D:/gate", "/d/gate"]);
        assert_eq!(windows(&[r"\\nas\share\x"]), [r"\\nas\share\x"]);
        assert_eq!(windows(&["~"]), Vec::<String>::new());
    }

    #[test]
    fn every_windows_spelling_is_hidden() {
        let paths = windows(&[r"C:\Users\Jo Éva\Vault"]);
        let spellings = [r"C:\Users\Jo Éva\Vault\a.txt", r"C:\\Users\\Jo Éva\\Vault\\a.txt", "C:/Users/Jo Éva/Vault/a.txt", r"C:\Users\Jo Éva/Vault/a.txt", "/c/Users/Jo Éva/Vault/a.txt", "c:/users/jo éva/VAULT/a.txt", r"~\Vault\a.txt", "~/vault/a.txt", r"/mnt/c/Users/Jo Éva/Vault"];
        for spelled in spellings {
            let (text, changed) = redact("assistant_text", &format!("see\n{spelled} now"), &paths);
            assert!(changed && text.ends_with(" now") && !text.to_lowercase().contains("vault"), "{spelled}: {text:?}");
            let call = serde_json::json!({"name": "Bash", "input": {"command": format!("cat \"{spelled}\"")}});
            assert_eq!(redact_body("tool_call", &call, &paths).0["input"], "[private]", "{spelled}");
        }
        assert_eq!(redact("user_text", r"a C:\Users\Jo Éva\Vault\x and ~\Vault b", &paths).0, "a [private] and [private] b");
        assert_eq!(redact("user_text", r"C:\Users\Jo Éva\Vaul and Vault", &paths), (r"C:\Users\Jo Éva\Vaul and Vault".to_string(), false));
    }
}
