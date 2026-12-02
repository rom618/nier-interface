use crate::config::Config;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use utoipa::ToSchema;

pub const PAGE_MAX_BYTES: u64 = 1024 * 1024;
pub const NIER_REPO: &str = "nier";
const HEAD_BYTES: u64 = 4096;
const WALK_DEPTH: usize = 6;
const WALK_MAX_FILES: usize = 5000;
const SEARCH_MAX_HITS: usize = 50;
const SEARCH_MIN_CHARS: usize = 2;
const LOG_MAX: usize = 10;
const SUMMARY_MAX: usize = 160;
const PULL_TIMEOUT: Duration = Duration::from_secs(20);
const LOG_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq, Default)]
pub struct Front {
    pub name: Option<String>,
    pub summary: Option<String>,
    pub status: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct RepoInfo {
    pub name: String,
    pub available: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct ChildPage {
    pub path: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct IndexEntry {
    pub path: String,
    pub title: String,
    pub summary: Option<String>,
    pub status: Option<String>,
    pub children: Vec<ChildPage>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct IndexSection {
    pub id: String,
    pub title: String,
    pub entries: Vec<IndexEntry>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct RepoIndex {
    pub repo: String,
    pub sections: Vec<IndexSection>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PageView {
    pub repo: String,
    pub path: String,
    pub title: String,
    pub front: Option<Front>,
    pub text: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub snippet: Option<String>,
    pub score: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct CommitView {
    pub hash: String,
    pub subject: String,
    pub date: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct RefreshOut {
    pub ok: bool,
    pub outcome: String,
}

pub fn list_repos(cfg: &Config) -> Vec<RepoInfo> {
    cfg.reader_repos.iter().map(|(name, root)| RepoInfo { name: name.clone(), available: root.is_dir() }).collect()
}

fn root_of(cfg: &Config, repo: &str) -> ServiceResult<PathBuf> {
    let (_, root) = cfg.reader_repos.iter().find(|(n, _)| n == repo).ok_or(ServiceError::NotFound)?;
    root.canonicalize().map_err(|_| ServiceError::NotFound)
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

pub fn clean_rel(rel: &str) -> ServiceResult<String> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') || rel.contains('\0') {
        return Err(ServiceError::BadRequest("bad path".into()));
    }
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || hidden(part) {
            return Err(ServiceError::BadRequest("path is outside the repository or hidden".into()));
        }
    }
    if !rel.ends_with(".md") {
        return Err(ServiceError::NotFound);
    }
    Ok(rel.to_string())
}

pub struct Resolved {
    pub file: PathBuf,
    pub rel: String,
}

pub fn resolve_page(cfg: &Config, repo: &str, rel: &str) -> ServiceResult<Resolved> {
    let root = root_of(cfg, repo)?;
    let rel = clean_rel(rel)?;
    let file = root.join(&rel).canonicalize().map_err(|_| ServiceError::NotFound)?;
    let inside = file.strip_prefix(&root).map_err(|_| ServiceError::BadRequest("path leaves the repository".into()))?;
    if inside.components().any(|c| hidden(&c.as_os_str().to_string_lossy())) {
        return Err(ServiceError::BadRequest("path is hidden".into()));
    }
    if file.extension().is_none_or(|e| e != "md") {
        return Err(ServiceError::NotFound);
    }
    let meta = std::fs::metadata(&file).map_err(|_| ServiceError::NotFound)?;
    if !meta.is_file() {
        return Err(ServiceError::NotFound);
    }
    if meta.len() > PAGE_MAX_BYTES {
        return Err(ServiceError::TooLarge(format!("page is over {PAGE_MAX_BYTES} bytes")));
    }
    Ok(Resolved { file, rel })
}

pub fn parse_front(text: &str) -> (Option<Front>, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return (None, text) };
    let mut offset = 0;
    let mut front = Front::default();
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" {
            return (Some(front), &rest[offset..]);
        }
        let Some((key, value)) = trimmed.split_once(':') else { continue };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "name" => front.name = Some(value.to_string()),
            "summary" | "description" => front.summary = Some(value.to_string()),
            "status" => front.status = Some(value.to_string()),
            _ => {}
        }
    }
    (None, text)
}

fn first_heading(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string())).filter(|t| !t.is_empty())
}

fn first_paragraph(text: &str) -> Option<String> {
    let mut para = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with('|') || t.starts_with("```") {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        if !para.is_empty() {
            para.push(' ');
        }
        para.push_str(t);
    }
    (!para.is_empty()).then(|| clip(&para, SUMMARY_MAX))
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}...", cut.trim_end())
}

fn read_head(path: &Path) -> String {
    use std::io::Read;
    let mut buf = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(HEAD_BYTES).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn stem(name: &str) -> String {
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

fn visible_entries(dir: &Path) -> Vec<(String, std::fs::FileType)> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, std::fs::FileType)> = read
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().ok()?;
            (!hidden(&name) && !ft.is_symlink()).then_some((name, ft))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn page_title(root: &Path, rel: &str) -> String {
    let head = read_head(&root.join(rel));
    let (front, body) = parse_front(&head);
    front.and_then(|f| f.name).or_else(|| first_heading(body)).unwrap_or_else(|| stem(rel.rsplit('/').next().unwrap_or(rel)))
}

fn md_files_under(root: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
    for (name, ft) in visible_entries(&root.join(rel)) {
        let child = format!("{rel}/{name}");
        if ft.is_dir() && depth > 0 {
            md_files_under(root, &child, depth - 1, out);
        } else if ft.is_file() && name.ends_with(".md") {
            out.push(child);
        }
    }
}

fn nier_index(root: &Path) -> Vec<IndexSection> {
    let mut rules = Vec::new();
    if root.join("AGENTS.md").is_file() {
        let head = read_head(&root.join("AGENTS.md"));
        rules.push(IndexEntry { path: "AGENTS.md".into(), title: first_heading(&head).unwrap_or_else(|| "AGENTS".into()), summary: None, status: None, children: Vec::new() });
    }
    let mut guidelines = Vec::new();
    for (name, ft) in visible_entries(&root.join("guidelines")) {
        if !ft.is_file() || !name.ends_with(".md") {
            continue;
        }
        let rel = format!("guidelines/{name}");
        let head = read_head(&root.join(&rel));
        let (front, body) = parse_front(&head);
        let title = front.as_ref().and_then(|f| f.name.clone()).or_else(|| first_heading(body)).unwrap_or_else(|| stem(&name));
        let summary = front.and_then(|f| f.summary).or_else(|| first_paragraph(body));
        guidelines.push(IndexEntry { path: rel, title, summary, status: None, children: Vec::new() });
    }
    guidelines.sort_by_key(|e| (e.path != "guidelines/README.md", e.path.clone()));
    let mut skills = Vec::new();
    for (name, ft) in visible_entries(&root.join("skills")) {
        let rel = format!("skills/{name}/SKILL.md");
        if !ft.is_dir() || !root.join(&rel).is_file() {
            continue;
        }
        let head = read_head(&root.join(&rel));
        let (front, _) = parse_front(&head);
        let front = front.unwrap_or_default();
        skills.push(IndexEntry { path: rel, title: front.name.unwrap_or(name), summary: front.summary.map(|s| clip(&s, SUMMARY_MAX)), status: None, children: Vec::new() });
    }
    vec![
        IndexSection { id: "rules".into(), title: "Agent rules".into(), entries: rules },
        IndexSection { id: "guidelines".into(), title: "Guidelines".into(), entries: guidelines },
        IndexSection { id: "skills".into(), title: "Skills".into(), entries: skills },
        IndexSection { id: "tools".into(), title: "Tools".into(), entries: tools_entries(root) },
    ]
}

fn tool_rows(readme: &str) -> HashMap<String, String> {
    let mut rows = HashMap::new();
    for line in readme.lines() {
        let Some(rest) = line.trim().strip_prefix('|') else { continue };
        let mut cells = rest.splitn(2, '|');
        let (Some(first), Some(second)) = (cells.next(), cells.next()) else { continue };
        let Some(name) = first.trim().strip_prefix('`').and_then(|s| s.split('`').next()) else { continue };
        let desc = second.trim().trim_end_matches('|').trim();
        if !desc.is_empty() {
            rows.insert(name.trim_end_matches('/').to_string(), clip(desc, SUMMARY_MAX));
        }
    }
    rows
}

fn tools_entries(root: &Path) -> Vec<IndexEntry> {
    let dir = root.join("tools");
    let rows = std::fs::read_to_string(dir.join("README.md")).map(|t| tool_rows(&t)).unwrap_or_default();
    let has_readme = dir.join("README.md").is_file();
    visible_entries(&dir)
        .into_iter()
        .filter(|(name, _)| !matches!(name.as_str(), "README.md" | "__pycache__" | "tests"))
        .map(|(name, ft)| {
            let own = if ft.is_dir() { Some(format!("tools/{name}/README.md")).filter(|p| root.join(p).is_file()) } else { None };
            let path = own.or_else(|| has_readme.then(|| "tools/README.md".to_string())).unwrap_or_default();
            let summary = rows.get(&name).cloned();
            IndexEntry { path, title: name, summary, status: None, children: Vec::new() }
        })
        .collect()
}

fn status_rank(status: &Option<String>) -> u8 {
    match status.as_deref() {
        Some("active") => 0,
        Some("dormant") => 1,
        Some("done") => 2,
        _ => 3,
    }
}

fn docs_index(root: &Path) -> Vec<IndexSection> {
    let mut entries = Vec::new();
    for (name, ft) in visible_entries(&root.join("topics")) {
        let (rel, children_dir) = if ft.is_file() && name.ends_with(".md") {
            (format!("topics/{name}"), None)
        } else if ft.is_dir() && root.join(format!("topics/{name}/index.md")).is_file() {
            (format!("topics/{name}/index.md"), Some(format!("topics/{name}")))
        } else {
            continue;
        };
        let head = read_head(&root.join(&rel));
        let (front, body) = parse_front(&head);
        let front = front.unwrap_or_default();
        let fallback = children_dir.as_ref().map(|_| name.clone()).unwrap_or_else(|| stem(&name));
        let title = front.name.clone().or_else(|| first_heading(body)).unwrap_or(fallback);
        let mut children = Vec::new();
        if let Some(dir) = children_dir {
            let mut files = Vec::new();
            md_files_under(root, &dir, 2, &mut files);
            for f in files.into_iter().filter(|f| *f != rel) {
                children.push(ChildPage { title: page_title(root, &f), path: f });
            }
        }
        entries.push(IndexEntry { path: rel, title, summary: front.summary, status: front.status, children });
    }
    entries.sort_by(|a, b| (status_rank(&a.status), &a.title).cmp(&(status_rank(&b.status), &b.title)));
    vec![IndexSection { id: "topics".into(), title: "Topics".into(), entries }]
}

pub fn index(cfg: &Config, repo: &str) -> ServiceResult<RepoIndex> {
    let root = root_of(cfg, repo)?;
    let sections = if repo == NIER_REPO { nier_index(&root) } else { docs_index(&root) };
    Ok(RepoIndex { repo: repo.to_string(), sections })
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn page(cfg: &Config, repo: &str, rel: &str) -> ServiceResult<PageView> {
    let r = resolve_page(cfg, repo, rel)?;
    let bytes = std::fs::read(&r.file).map_err(|_| ServiceError::NotFound)?;
    let meta = std::fs::metadata(&r.file).map_err(|_| ServiceError::NotFound)?;
    let full = String::from_utf8_lossy(&bytes).into_owned();
    let (front, body) = parse_front(&full);
    let title = front.as_ref().and_then(|f| f.name.clone()).or_else(|| first_heading(body)).unwrap_or_else(|| stem(r.rel.rsplit('/').next().unwrap_or(&r.rel)));
    Ok(PageView { repo: repo.to_string(), path: r.rel, title, front, text: body.to_string(), size: bytes.len() as i64, mtime: mtime_ms(&meta) })
}

fn walk_md(root: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
    if out.len() >= WALK_MAX_FILES {
        return;
    }
    for (name, ft) in visible_entries(&root.join(rel)) {
        let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if ft.is_dir() {
            if depth > 0 {
                walk_md(root, &child, depth - 1, out);
            }
        } else if ft.is_file() && name.ends_with(".md") {
            out.push(child);
        }
    }
}

fn snippet(text: &str, at: usize) -> String {
    let mut start = at.min(text.len()).saturating_sub(40);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let piece: String = text[start..].chars().take(120).collect();
    piece.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn search(cfg: &Config, repo: &str, query: &str) -> ServiceResult<Vec<SearchHit>> {
    let root = root_of(cfg, repo)?;
    let q = query.trim().to_lowercase();
    if q.chars().count() < SEARCH_MIN_CHARS {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    walk_md(&root, "", WALK_DEPTH, &mut files);
    let mut hits = Vec::new();
    for rel in files {
        let path = root.join(&rel);
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.len() > PAGE_MAX_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let (front, body) = parse_front(&text);
        let title = front.as_ref().and_then(|f| f.name.clone()).or_else(|| first_heading(body)).unwrap_or_else(|| stem(rel.rsplit('/').next().unwrap_or(&rel)));
        let mut score = 0;
        if rel.to_lowercase().contains(&q) {
            score += 30;
        }
        if title.to_lowercase().contains(&q) {
            score += 20;
        }
        if front.as_ref().and_then(|f| f.summary.as_ref()).is_some_and(|s| s.to_lowercase().contains(&q)) {
            score += 10;
        }
        let lower = body.to_lowercase();
        let found = lower.find(&q);
        if found.is_some() {
            score += 1 + lower.matches(&q).count().min(9) as i64;
        }
        if score > 0 {
            hits.push(SearchHit { path: rel, title, snippet: found.map(|at| snippet(body, at)), score });
        }
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    hits.truncate(SEARCH_MAX_HITS);
    Ok(hits)
}

fn git(root: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(root).env("GIT_TERMINAL_PROMPT", "0").env("GIT_OPTIONAL_LOCKS", "0").kill_on_drop(true);
    cmd
}

pub fn parse_log(out: &str) -> Vec<CommitView> {
    out.lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\x1f');
            let hash = p.next()?.to_string();
            let subject = p.next()?.to_string();
            let date = p.next()?.trim().parse::<i64>().ok()? * 1000;
            Some(CommitView { hash, subject, date })
        })
        .collect()
}

pub async fn log(cfg: &Config, repo: &str) -> ServiceResult<Vec<CommitView>> {
    let root = root_of(cfg, repo)?;
    let mut cmd = git(&root);
    cmd.args(["log", "-n", &LOG_MAX.to_string(), "--format=%h%x1f%s%x1f%ct"]);
    match tokio::time::timeout(LOG_TIMEOUT, cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => Ok(parse_log(&String::from_utf8_lossy(&o.stdout))),
        _ => Ok(Vec::new()),
    }
}

pub async fn refresh(cfg: &Config, repo: &str) -> ServiceResult<RefreshOut> {
    let root = root_of(cfg, repo)?;
    let mut cmd = git(&root);
    cmd.args(["pull", "--ff-only"]);
    Ok(match tokio::time::timeout(PULL_TIMEOUT, cmd.output()).await {
        Ok(Ok(o)) => {
            let text = if o.status.success() { String::from_utf8_lossy(&o.stdout) } else { String::from_utf8_lossy(&o.stderr) };
            RefreshOut { ok: o.status.success(), outcome: clip(text.trim(), 400) }
        }
        Ok(Err(e)) => RefreshOut { ok: false, outcome: format!("git did not run: {e}") },
        Err(_) => RefreshOut { ok: false, outcome: format!("git pull timed out after {} s", PULL_TIMEOUT.as_secs()) },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_is_split_from_the_body() {
        let (front, body) = parse_front("---\nname: a\nsummary: \"one line: yes\"\nstatus: active\nowner: rom\n---\n# Title\ntext\n");
        let front = front.unwrap();
        assert_eq!(front.name.as_deref(), Some("a"));
        assert_eq!(front.summary.as_deref(), Some("one line: yes"));
        assert_eq!(front.status.as_deref(), Some("active"));
        assert_eq!(body, "# Title\ntext\n");
    }

    #[test]
    fn unclosed_or_missing_front_matter_leaves_the_text_alone() {
        assert_eq!(parse_front("# T\n").0, None);
        let (front, body) = parse_front("---\nname: a\nno end\n");
        assert!(front.is_none());
        assert_eq!(body, "---\nname: a\nno end\n");
    }

    #[test]
    fn clean_rel_refuses_escapes_hidden_and_non_markdown() {
        assert!(clean_rel("topics/a.md").is_ok());
        for bad in ["", "/etc/x.md", "../x.md", "a/../x.md", "a//b.md", ".git/x.md", "a/.hidden/b.md", ".x.md", "a\\b.md", "./a.md"] {
            assert!(matches!(clean_rel(bad), Err(ServiceError::BadRequest(_))), "{bad}");
        }
        assert!(matches!(clean_rel("a/b.txt"), Err(ServiceError::NotFound)));
    }

    #[test]
    fn log_lines_parse_and_skip_garbage() {
        let v = parse_log("abc123\x1ffix: a thing\x1f1700000000\nnonsense\n");
        assert_eq!(v, vec![CommitView { hash: "abc123".into(), subject: "fix: a thing".into(), date: 1_700_000_000_000 }]);
    }

    #[test]
    fn tool_rows_read_the_first_two_columns() {
        let rows = tool_rows("| Script | Used by |\n|---|---|\n| `guard.sh` | hard blocks |\n| `cache-keepalive/` | keeps warm |\n");
        assert_eq!(rows.get("guard.sh").map(String::as_str), Some("hard blocks"));
        assert_eq!(rows.get("cache-keepalive").map(String::as_str), Some("keeps warm"));
    }
}
