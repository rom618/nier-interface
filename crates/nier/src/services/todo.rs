use crate::AppState;
use crate::db::items::{self as q, ItemRow, NewItem};
use crate::db::topics as topics_q;
use crate::error::ServiceResult;
use crate::services::items;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Open,
    Checks,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TodoLine {
    pub line_no: i64,
    pub raw: String,
    pub text: String,
    pub checked: bool,
    pub section: Section,
}

#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub name: Option<String>,
    pub folder: Option<String>,
    pub lines: Vec<TodoLine>,
}

fn checkbox(line: &str) -> Option<(usize, bool, &str)> {
    let indent = line.len() - line.trim_start().len();
    let rest = line.trim_start().strip_prefix("- [")?;
    let mark = rest.chars().next()?;
    let after = rest[mark.len_utf8()..].strip_prefix("] ")?;
    match mark {
        ' ' => Some((indent, false, after)),
        'x' | 'X' => Some((indent, true, after)),
        _ => None,
    }
}

pub fn parse_page(content: &str) -> Page {
    let mut page = Page::default();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0;
    if lines.first() == Some(&"---") {
        i = 1;
        while i < lines.len() && lines[i] != "---" {
            if let Some(v) = lines[i].strip_prefix("name:") {
                page.name = Some(v.trim().to_string());
            }
            if let Some(v) = lines[i].strip_prefix("folder:") {
                page.folder = Some(v.trim().to_string());
            }
            i += 1;
        }
        i += 1;
    }
    let mut section: Option<Section> = None;
    while i < lines.len() {
        let line = lines[i];
        if let Some(h) = line.strip_prefix("## ") {
            section = match h.trim() {
                "Open" => Some(Section::Open),
                "Checks" => Some(Section::Checks),
                _ => None,
            };
            i += 1;
            continue;
        }
        if let (Some(sec), Some((indent, checked, first))) = (section, checkbox(line)) {
            let mut text = first.trim().to_string();
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j];
                let next_indent = next.len() - next.trim_start().len();
                if next.trim().is_empty() || next.starts_with('#') || checkbox(next).is_some() || next.trim_start().starts_with("- ") || next_indent <= indent {
                    break;
                }
                text.push(' ');
                text.push_str(next.trim());
                j += 1;
            }
            page.lines.push(TodoLine { line_no: i as i64 + 1, raw: line.to_string(), text, checked, section: sec });
        }
        i += 1;
    }
    page
}

fn page_files(repo: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(repo.join("topics")) else { return out };
    for e in rd.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.is_file() && p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        } else if p.is_dir() {
            let idx = p.join("index.md");
            if idx.is_file() {
                out.push(idx);
            }
        }
    }
    out.sort();
    out
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct SyncReport {
    pub added: usize,
    pub closed: usize,
}

pub async fn sync(state: &AppState) -> ServiceResult<SyncReport> {
    let mut report = SyncReport::default();
    let topics = topics_q::list_topics(&state.pool).await?;
    for repo in &state.config.docs_repos {
        if state.config.docs_pull {
            let _ = tokio::process::Command::new("git").arg("-C").arg(repo).args(["pull", "--ff-only", "-q"]).output().await;
        }
        for file in page_files(repo) {
            let Ok(content) = std::fs::read_to_string(&file) else { continue };
            let page = parse_page(&content);
            let file_s = file.to_string_lossy().to_string();
            let topic_id = page.folder.as_deref().map(expand_home).and_then(|f| {
                topics.iter().find(|t| std::path::Path::new(&t.folder) == f).or_else(|| topics.iter().find(|t| f.file_name().is_some_and(|n| n.to_string_lossy() == t.name))).map(|t| t.id)
            });
            let open: Vec<&TodoLine> = page.lines.iter().filter(|l| !l.checked).collect();
            let existing: Vec<ItemRow> = q::source_open(&state.pool).await?.into_iter().filter(|r| r.source_file.as_deref() == Some(&file_s)).collect();
            for line in &open {
                match existing.iter().find(|r| r.source_text.as_deref() == Some(&line.raw)) {
                    Some(r) => {
                        if r.source_line != Some(line.line_no) {
                            q::set_source_line(&state.pool, r.id, line.line_no).await?;
                        }
                    }
                    None => {
                        let kind = if line.section == Section::Checks { "check" } else { "later" };
                        let n = NewItem {
                            kind: kind.into(),
                            short: items::short_of(&line.text),
                            text: line.text.clone(),
                            topic_id,
                            allow_other: true,
                            choices_json: Some(r#"[{"id":"done","label":"Done"}]"#.into()),
                            source_file: Some(file_s.clone()),
                            source_line: Some(line.line_no),
                            source_text: Some(line.raw.clone()),
                            ..Default::default()
                        };
                        if items::create(state, n).await.is_ok() {
                            report.added += 1;
                        }
                    }
                }
            }
            for r in existing {
                if r.state == "open" && !open.iter().any(|l| Some(&l.raw) == r.source_text.as_ref()) {
                    q::close(&state.pool, r.id, "done in the page", false, crate::db::now_ms()).await?;
                    if let Some(row) = q::get(&state.pool, r.id).await? {
                        items::publish(state, row).await?;
                    }
                    report.closed += 1;
                }
            }
        }
    }
    Ok(report)
}

pub fn tick_line(content: &str, line_no: i64, raw: &str) -> Result<String, String> {
    let lines: Vec<&str> = content.split('\n').collect();
    let idx = (line_no - 1) as usize;
    let at = if lines.get(idx) == Some(&raw) {
        idx
    } else {
        let matches: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| **l == raw).map(|(i, _)| i).collect();
        match matches.as_slice() {
            [one] => *one,
            [] => return Err("the line changed in the page".into()),
            _ => return Err("the line is not unique in the page".into()),
        }
    };
    let ticked = lines[at].replacen("- [ ]", "- [x]", 1);
    if ticked == lines[at] {
        return Err("the line is not an open checkbox".into());
    }
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    out[at] = ticked;
    Ok(out.join("\n"))
}

fn repo_of<'a>(state: &'a AppState, file: &Path) -> Option<&'a PathBuf> {
    state.config.docs_repos.iter().find(|r| file.starts_with(r))
}

pub async fn write_back(state: &AppState, rows: &[ItemRow]) -> Vec<(i64, Result<(), String>)> {
    let mut results: Vec<(i64, Result<(), String>)> = Vec::new();
    let mut files: Vec<String> = rows.iter().filter(|r| r.choice.as_deref() == Some("done")).filter_map(|r| r.source_file.clone()).collect();
    files.sort();
    files.dedup();
    for file in files {
        let path = PathBuf::from(&file);
        let group: Vec<&ItemRow> = rows.iter().filter(|r| r.choice.as_deref() == Some("done") && r.source_file.as_deref() == Some(&file)).collect();
        let Some(repo) = repo_of(state, &path) else {
            results.extend(group.iter().map(|r| (r.id, Err("the page is outside the docs repos".to_string()))));
            continue;
        };
        let Ok(original) = std::fs::read_to_string(&path) else {
            results.extend(group.iter().map(|r| (r.id, Err("the page cannot be read".to_string()))));
            continue;
        };
        let mut content = original.clone();
        let mut ticked: Vec<&ItemRow> = Vec::new();
        for r in &group {
            match tick_line(&content, r.source_line.unwrap_or(0), r.source_text.as_deref().unwrap_or("")) {
                Ok(c) => {
                    content = c;
                    ticked.push(r);
                }
                Err(e) => results.push((r.id, Err(e))),
            }
        }
        if ticked.is_empty() {
            continue;
        }
        let rel = path.strip_prefix(repo).unwrap_or(&path).to_string_lossy().to_string();
        let write = std::fs::write(&path, &content).map_err(|e| e.to_string());
        let commit = match write {
            Ok(()) => tokio::process::Command::new(&state.config.commit_tool)
                .arg("-C")
                .arg(repo)
                .args(["-m", &format!("Tick {} item(s) on {rel}", ticked.len()), "-m", "Ticked from the Nier interface.", "-m", &format!("Docs: {rel}")])
                .arg(&path)
                .output()
                .await
                .map_err(|e| e.to_string())
                .and_then(|o| if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }),
            Err(e) => Err(e),
        };
        if commit.is_err() {
            let _ = std::fs::write(&path, &original);
        }
        results.extend(ticked.iter().map(|r| (r.id, commit.clone())));
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "---\nname: demo\nfolder: ~/claude/issues/demo\n---\n\n# Demo\n\n## Log\n\n- [ ] not a todo\n\n## Open\n\n- [ ] first item that is long\n      and continues here\n  - [ ] nested one\n- [x] already done\n- plain bullet\n\n## Checks\n\n- [ ] check this\n\n## Later\n- [ ] ignored\n";

    #[test]
    fn parses_only_open_and_checks_blocks() {
        let page = parse_page(PAGE);
        assert_eq!(page.name.as_deref(), Some("demo"));
        assert_eq!(page.folder.as_deref(), Some("~/claude/issues/demo"));
        let texts: Vec<_> = page.lines.iter().map(|l| (l.text.as_str(), l.checked, l.section)).collect();
        assert_eq!(
            texts,
            vec![
                ("first item that is long and continues here", false, Section::Open),
                ("nested one", false, Section::Open),
                ("already done", true, Section::Open),
                ("check this", false, Section::Checks),
            ]
        );
        assert_eq!(page.lines[0].line_no, 14);
        assert_eq!(page.lines[0].raw, "- [ ] first item that is long");
    }

    #[test]
    fn tick_changes_only_the_named_line() {
        let out = tick_line(PAGE, 14, "- [ ] first item that is long").unwrap();
        assert_eq!(out.matches("- [x]").count(), 2);
        assert!(out.contains("- [x] first item that is long\n"));
        assert!(out.contains("- [ ] nested one") == false || out.contains("  - [ ] nested one"));
        let moved = tick_line(PAGE, 1, "- [ ] check this").unwrap();
        assert!(moved.contains("- [x] check this"));
        assert!(tick_line(PAGE, 14, "- [ ] gone").is_err());
        assert!(tick_line(PAGE, 20, "- plain bullet").is_err());
    }
}
