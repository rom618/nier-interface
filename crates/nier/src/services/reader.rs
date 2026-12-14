use crate::config::{Config, ReaderKind};
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use utoipa::ToSchema;

pub const PAGE_MAX_BYTES: u64 = 1024 * 1024;
pub const BRIQUE_FILE: &str = "brique.yaml";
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
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct ChildPage {
    pub path: String,
    pub title: String,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct IndexEntry {
    pub path: String,
    pub title: String,
    pub summary: Option<String>,
    pub status: Option<String>,
    pub audience: Option<String>,
    pub tools: Vec<String>,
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
    cfg.reader_repos.iter().map(|r| RepoInfo { name: r.name.clone(), available: r.root.is_dir(), kind: r.kind.as_str().to_string() }).collect()
}

fn repo_of(cfg: &Config, repo: &str) -> ServiceResult<(PathBuf, ReaderKind)> {
    let r = cfg.reader_repos.iter().find(|r| r.name == repo).ok_or(ServiceError::NotFound)?;
    Ok((r.root.canonicalize().map_err(|_| ServiceError::NotFound)?, r.kind))
}

fn root_of(cfg: &Config, repo: &str) -> ServiceResult<PathBuf> {
    repo_of(cfg, repo).map(|(root, _)| root)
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
    let mut fields: Vec<(String, String, bool)> = Vec::new();
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" {
            return (Some(front_of(fields)), &rest[offset..]);
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, value, literal)) = fields.last_mut() {
                if !value.is_empty() {
                    value.push(if *literal { '\n' } else { ' ' });
                }
                value.push_str(trimmed.trim());
            }
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else { continue };
        let value = value.trim();
        let block = matches!(value, ">" | ">-" | ">+" | "|" | "|-" | "|+");
        fields.push((key.trim().to_string(), if block { String::new() } else { value.to_string() }, block && value.starts_with('|')));
    }
    (None, text)
}

fn front_of(fields: Vec<(String, String, bool)>) -> Front {
    let mut front = Front::default();
    for (key, value, _) in fields {
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "name" => front.name = Some(value),
            "summary" | "description" => front.summary = Some(value),
            "status" => front.status = Some(value),
            _ => {}
        }
    }
    front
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
        rules.push(IndexEntry { path: "AGENTS.md".into(), title: first_heading(&head).unwrap_or_else(|| "AGENTS".into()), summary: None, status: None, audience: None, tools: Vec::new(), children: Vec::new() });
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
        guidelines.push(IndexEntry { path: rel, title, summary, status: None, audience: None, tools: Vec::new(), children: Vec::new() });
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
        skills.push(IndexEntry { path: rel, title: front.name.unwrap_or(name), summary: front.summary.map(|s| clip(&s, SUMMARY_MAX)), status: None, audience: None, tools: Vec::new(), children: Vec::new() });
    }
    vec![
        IndexSection { id: "rules".into(), title: "Agent rules".into(), entries: rules },
        IndexSection { id: "guidelines".into(), title: "Guidelines".into(), entries: guidelines },
        IndexSection { id: "skills".into(), title: "Skills".into(), entries: skills },
        IndexSection { id: "tools".into(), title: "Tools".into(), entries: tools_entries(root) },
    ]
}

fn tool_rows(readme: &str) -> std::collections::HashMap<String, String> {
    let mut rows = std::collections::HashMap::new();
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
            IndexEntry { path, title: name, summary, status: None, audience: None, tools: Vec::new(), children: Vec::new() }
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
                children.push(ChildPage { title: page_title(root, &f), path: f, summary: None });
            }
        }
        entries.push(IndexEntry { path: rel, title, summary: front.summary, status: front.status, audience: None, tools: Vec::new(), children });
    }
    entries.sort_by(|a, b| (status_rank(&a.status), &a.title).cmp(&(status_rank(&b.status), &b.title)));
    vec![IndexSection { id: "topics".into(), title: "Topics".into(), entries }]
}

#[derive(Deserialize)]
struct BriqueYaml {
    label: Option<String>,
    description: Option<String>,
    audience: Option<String>,
    categorie: Option<String>,
    tools: Option<yaml_serde::Value>,
    requires: Option<Vec<String>>,
}

struct Brique {
    id: String,
    label: String,
    description: Option<String>,
    audience: Option<String>,
    category: String,
    tools: Vec<String>,
    requires: Vec<String>,
    pages: Vec<ChildPage>,
}

fn plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn category_title(id: &str) -> String {
    match id {
        "agents" => "Agents",
        "collector" => "Collector",
        "developpement" => "Development",
        "donnees-docs" => "Data and docs",
        "google-notion" => "Google and Notion",
        "poste-linux" => "Linux workstation",
        "" => "Other",
        other => other,
    }
    .to_string()
}

fn tool_labels(tools: Option<&yaml_serde::Value>) -> Vec<String> {
    match tools {
        Some(yaml_serde::Value::String(s)) if s == "all" => vec!["All tools".to_string()],
        Some(yaml_serde::Value::Sequence(list)) => list
            .iter()
            .filter_map(|t| t.as_str())
            .map(|t| {
                match t {
                    "claude-code" => "Claude Code",
                    "codex" => "Codex",
                    "agy" => "Antigravity",
                    "pi" => "pi",
                    "antigravity" => "Antigravity",
                    other => other,
                }
                .to_string()
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn described_page(root: &Path, rel: String, kind: &str, fallback: &str) -> ChildPage {
    let head = read_head(&root.join(&rel));
    let front = parse_front(&head).0.unwrap_or_default();
    ChildPage { title: format!("{kind}: {}", front.name.unwrap_or_else(|| fallback.to_string())), summary: front.summary.map(|s| clip(&one_line(&s), SUMMARY_MAX)), path: rel }
}

fn brique_pages(root: &Path, id: &str) -> Vec<ChildPage> {
    let mut out = Vec::new();
    for (file, title) in [("README.md", "What it does"), ("instructions.md", "Rules given to agents")] {
        let rel = format!("{id}/{file}");
        if plain_file(&root.join(&rel)) {
            out.push(ChildPage { path: rel, title: title.to_string(), summary: None });
        }
    }
    let tools: Vec<String> = visible_entries(&root.join(id).join("tools")).into_iter().filter(|(_, ft)| ft.is_dir()).map(|(name, _)| format!("{id}/tools/{name}")).collect();
    for dir in std::iter::once(format!("{id}/skills")).chain(tools.iter().map(|t| format!("{t}/skills"))) {
        for (name, ft) in visible_entries(&root.join(&dir)) {
            let rel = format!("{dir}/{name}/SKILL.md");
            if ft.is_dir() && plain_file(&root.join(&rel)) {
                out.push(described_page(root, rel, "Skill", &name));
            }
        }
    }
    for dir in tools.iter().map(|t| format!("{t}/agents")) {
        for (name, ft) in visible_entries(&root.join(&dir)) {
            if ft.is_file() && name.ends_with(".md") {
                out.push(described_page(root, format!("{dir}/{name}"), "Agent", &stem(&name)));
            }
        }
    }
    out
}

fn read_brique_yaml(file: &Path) -> Result<BriqueYaml, String> {
    let meta = std::fs::metadata(file).map_err(|e| e.to_string())?;
    if meta.len() > PAGE_MAX_BYTES {
        return Err(format!("over {PAGE_MAX_BYTES} bytes"));
    }
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    yaml_serde::from_str(&text).map_err(|e| e.to_string())
}

fn load_brique(root: &Path, id: &str) -> Option<Brique> {
    let file = root.join(id).join(BRIQUE_FILE);
    if !plain_file(&file) {
        return None;
    }
    let pages = brique_pages(root, id);
    Some(match read_brique_yaml(&file) {
        Ok(y) => Brique {
            id: id.to_string(),
            label: y.label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).unwrap_or_else(|| id.to_string()),
            description: y.description.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
            audience: y.audience.map(|a| one_line(&a)).filter(|a| !a.is_empty()),
            category: y.categorie.unwrap_or_default(),
            tools: tool_labels(y.tools.as_ref()),
            requires: y.requires.unwrap_or_default(),
            pages,
        },
        Err(e) => Brique { id: id.to_string(), label: id.to_string(), description: Some(format!("{BRIQUE_FILE} could not be read: {e}")), audience: None, category: String::new(), tools: Vec::new(), requires: Vec::new(), pages },
    })
}

fn briques_of(root: &Path) -> Vec<Brique> {
    visible_entries(root).into_iter().filter(|(_, ft)| ft.is_dir()).filter_map(|(id, _)| load_brique(root, &id)).collect()
}

fn briques_index(root: &Path) -> Vec<IndexSection> {
    let mut groups: Vec<(String, Vec<IndexEntry>)> = Vec::new();
    for b in briques_of(root) {
        let entry = IndexEntry { path: format!("{}/{BRIQUE_FILE}", b.id), title: b.label, summary: b.description.map(|d| clip(&one_line(&d), SUMMARY_MAX)), status: None, audience: b.audience, tools: b.tools, children: b.pages };
        if let Some(i) = groups.iter().position(|(c, _)| *c == b.category) {
            groups[i].1.push(entry);
        } else {
            groups.push((b.category, vec![entry]));
        }
    }
    for (_, list) in &mut groups {
        list.sort_by_key(|e| e.title.to_lowercase());
    }
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| category_title(&a.0).cmp(&category_title(&b.0))));
    groups.into_iter().map(|(id, entries)| IndexSection { title: category_title(&id), id: if id.is_empty() { "other".to_string() } else { id }, entries }).collect()
}

fn brique_id_of(rel: &str) -> Option<&str> {
    let id = rel.strip_suffix(BRIQUE_FILE)?.strip_suffix('/')?;
    (!id.is_empty() && !id.contains(['/', '\\', '\0']) && !hidden(id)).then_some(id)
}

fn brique_page(root: &Path, repo: &str, rel: &str, id: &str) -> ServiceResult<PageView> {
    if !std::fs::symlink_metadata(root.join(id)).is_ok_and(|m| m.is_dir()) {
        return Err(ServiceError::NotFound);
    }
    let meta = std::fs::symlink_metadata(root.join(id).join(BRIQUE_FILE)).map_err(|_| ServiceError::NotFound)?;
    let b = load_brique(root, id).ok_or(ServiceError::NotFound)?;
    let mut text = String::new();
    if let Some(a) = &b.audience {
        text.push_str(&format!("- Who it is for: {a}\n"));
    }
    if !b.tools.is_empty() {
        text.push_str(&format!("- Works with: {}\n", b.tools.join(", ")));
    }
    if !b.requires.is_empty() {
        text.push_str(&format!("- Needs the briques: {}\n", b.requires.join(", ")));
    }
    if !b.pages.is_empty() {
        text.push_str("\n## Pages\n\n");
        let prefix = format!("{id}/");
        for p in &b.pages {
            let link = p.path.strip_prefix(prefix.as_str()).unwrap_or(&p.path);
            text.push_str(&format!("- [{}]({link})", p.title));
            if let Some(s) = &p.summary {
                text.push_str(&format!(": {s}"));
            }
            text.push('\n');
        }
    }
    Ok(PageView { repo: repo.to_string(), path: rel.to_string(), title: b.label, front: Some(Front { name: Some(b.id), summary: b.description, status: None }), text, size: meta.len() as i64, mtime: mtime_ms(&meta) })
}

fn brique_page_title(root: &Path, rel: &str, title: String) -> String {
    let Some(b) = rel.split('/').next().and_then(|id| load_brique(root, id)) else { return title };
    let page = b.pages.into_iter().find(|p| p.path == rel).map_or(title, |p| p.title);
    format!("{} · {page}", b.label)
}

fn brique_hit(b: &Brique, q: &str) -> Option<SearchHit> {
    let desc = b.description.as_deref().unwrap_or("");
    let found = desc.to_lowercase().find(q);
    let score = 30 * i64::from(b.id.to_lowercase().contains(q)) + 20 * i64::from(b.label.to_lowercase().contains(q)) + 10 * i64::from(found.is_some());
    (score > 0).then(|| SearchHit { path: format!("{}/{BRIQUE_FILE}", b.id), title: b.label.clone(), snippet: found.map(|at| snippet(desc, at)), score })
}

pub fn index(cfg: &Config, repo: &str) -> ServiceResult<RepoIndex> {
    let (root, kind) = repo_of(cfg, repo)?;
    let sections = match kind {
        ReaderKind::Briques => briques_index(&root),
        ReaderKind::Docs => docs_index(&root),
        ReaderKind::Nier => nier_index(&root),
    };
    Ok(RepoIndex { repo: repo.to_string(), sections })
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn page(cfg: &Config, repo: &str, rel: &str) -> ServiceResult<PageView> {
    let (root, kind) = repo_of(cfg, repo)?;
    if let (ReaderKind::Briques, Some(id)) = (kind, brique_id_of(rel)) {
        return brique_page(&root, repo, rel, id);
    }
    let r = resolve_page(cfg, repo, rel)?;
    let bytes = std::fs::read(&r.file).map_err(|_| ServiceError::NotFound)?;
    let meta = std::fs::metadata(&r.file).map_err(|_| ServiceError::NotFound)?;
    let full = String::from_utf8_lossy(&bytes).into_owned();
    let (front, body) = parse_front(&full);
    let title = front.as_ref().and_then(|f| f.name.clone()).or_else(|| first_heading(body)).unwrap_or_else(|| stem(r.rel.rsplit('/').next().unwrap_or(&r.rel)));
    let title = if kind == ReaderKind::Briques { brique_page_title(&root, &r.rel, title) } else { title };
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
    let (root, kind) = repo_of(cfg, repo)?;
    let q = query.trim().to_lowercase();
    if q.chars().count() < SEARCH_MIN_CHARS {
        return Ok(Vec::new());
    }
    let mut hits = md_hits(&root, &q);
    if kind == ReaderKind::Briques {
        let briques = briques_of(&root);
        for h in &mut hits {
            let Some(b) = h.path.split('/').next().and_then(|id| briques.iter().find(|b| b.id == id)) else { continue };
            let page = b.pages.iter().find(|p| p.path == h.path).map_or(h.title.as_str(), |p| p.title.as_str());
            let title = format!("{} · {page}", b.label);
            h.title = title;
        }
        hits.extend(briques.iter().filter_map(|b| brique_hit(b, &q)));
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    hits.truncate(SEARCH_MAX_HITS);
    Ok(hits)
}

fn md_hits(root: &Path, q: &str) -> Vec<SearchHit> {
    let mut files = Vec::new();
    walk_md(root, "", WALK_DEPTH, &mut files);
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
        if rel.to_lowercase().contains(q) {
            score += 30;
        }
        if title.to_lowercase().contains(q) {
            score += 20;
        }
        if front.as_ref().and_then(|f| f.summary.as_ref()).is_some_and(|s| s.to_lowercase().contains(q)) {
            score += 10;
        }
        let lower = body.to_lowercase();
        let found = lower.find(q);
        if found.is_some() {
            score += 1 + lower.matches(q).count().min(9) as i64;
        }
        if score > 0 {
            hits.push(SearchHit { path: rel, title, snippet: found.map(|at| snippet(body, at)), score });
        }
    }
    hits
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
    let (root, kind) = repo_of(cfg, repo)?;
    if kind == ReaderKind::Briques {
        return Ok(Vec::new());
    }
    let mut cmd = git(&root);
    cmd.args(["log", "-n", &LOG_MAX.to_string(), "--format=%h%x1f%s%x1f%ct"]);
    match tokio::time::timeout(LOG_TIMEOUT, cmd.output()).await {
        Ok(Ok(o)) if o.status.success() => Ok(parse_log(&String::from_utf8_lossy(&o.stdout))),
        _ => Ok(Vec::new()),
    }
}

pub async fn refresh(cfg: &Config, repo: &str) -> ServiceResult<RefreshOut> {
    let (root, kind) = repo_of(cfg, repo)?;
    if kind == ReaderKind::Briques {
        return Ok(RefreshOut { ok: true, outcome: "briques are read from disk on every request; nothing to pull".into() });
    }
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
    fn folded_literal_and_continued_front_values_are_joined() {
        let (front, body) = parse_front("---\nname: ssh\ndescription: >-\n  Run commands\n  on a machine.\ncompatibility: >-\n  needs uv\nstatus: |\n  a\n  b\nsummary_x: x\n---\nbody\n");
        let front = front.unwrap();
        assert_eq!(front.name.as_deref(), Some("ssh"));
        assert_eq!(front.summary.as_deref(), Some("Run commands on a machine."));
        assert_eq!(front.status.as_deref(), Some("a\nb"));
        assert_eq!(body, "body\n");
        let (front, _) = parse_front("---\ndescription: \"quoted\n  over two lines\"\n---\n");
        assert_eq!(front.unwrap().summary.as_deref(), Some("quoted over two lines"));
    }

    #[test]
    fn brique_overview_path_is_one_plain_folder() {
        assert_eq!(brique_id_of("methode/brique.yaml"), Some("methode"));
        for bad in ["brique.yaml", "/brique.yaml", "a/b/brique.yaml", "../brique.yaml", ".x/brique.yaml", "a/brique.yml", "abrique.yaml"] {
            assert_eq!(brique_id_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn tools_read_all_a_list_or_nothing() {
        let all: yaml_serde::Value = yaml_serde::from_str("all").unwrap();
        assert_eq!(tool_labels(Some(&all)), ["All tools"]);
        let list: yaml_serde::Value = yaml_serde::from_str("[claude-code, codex, pi, hermes]").unwrap();
        assert_eq!(tool_labels(Some(&list)), ["Claude Code", "Codex", "pi", "hermes"]);
        assert!(tool_labels(Some(&yaml_serde::Value::Null)).is_empty());
        assert!(tool_labels(None).is_empty());
    }
}
