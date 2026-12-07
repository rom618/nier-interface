use crate::AppState;
use crate::db::items::{self as q, ItemRow, NewItem};
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::{items, topics};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

const HAND_MARKER: &str = "<!-- BEGIN generated";
const WORK_PREFIX: &str = "work:";
const SKIP_OTHER_OWNER: &str = "other_owner";
const SKIP_MAP: &str = "map";
const SKIP_DUPLICATE: &str = "duplicate";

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
    pub owner: Option<String>,
    pub status: Option<String>,
    pub lines: Vec<TodoLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HandLine {
    pub line_no: i64,
    pub raw: String,
    pub text: String,
    pub checked: bool,
    pub heading: Option<String>,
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

fn with_continuation(lines: &[&str], i: usize, indent: usize, first: &str) -> String {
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
    text
}

pub fn parse_page(content: &str) -> Page {
    let mut page = Page::default();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0;
    if lines.first() == Some(&"---") {
        i = 1;
        while i < lines.len() && lines[i] != "---" {
            let value = |key: &str| lines[i].strip_prefix(key).map(|v| v.trim().to_string());
            if let Some(v) = value("name:") {
                page.name = Some(v);
            }
            if let Some(v) = value("folder:") {
                page.folder = Some(v);
            }
            if let Some(v) = value("owner:") {
                page.owner = Some(v);
            }
            if let Some(v) = value("status:") {
                page.status = Some(v);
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
            let text = with_continuation(&lines, i, indent, first);
            page.lines.push(TodoLine { line_no: i as i64 + 1, raw: line.to_string(), text, checked, section: sec });
        }
        i += 1;
    }
    page
}

pub fn parse_hand_todo(content: &str) -> Vec<HandLine> {
    let lines: Vec<&str> = content.lines().collect();
    let end = lines.iter().position(|l| l.starts_with(HAND_MARKER)).unwrap_or(lines.len());
    let lines = &lines[..end];
    let mut out = Vec::new();
    let mut heading: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(h) = line.strip_prefix("### ").or_else(|| line.strip_prefix("## ")) {
            heading = Some(h.trim().to_string()).filter(|h| !h.is_empty());
            continue;
        }
        if let Some((indent, checked, first)) = checkbox(line) {
            let text = with_continuation(lines, i, indent, first);
            out.push(HandLine { line_no: i as i64 + 1, raw: line.to_string(), text, checked, heading: heading.clone() });
        }
    }
    out
}

pub fn page_files(repo: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(repo.join("topics")) {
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
    }
    if let Ok(rd) = std::fs::read_dir(repo.join("machines")) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "md") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub fn page_includes(todo_owner: &str, page_owner: Option<&str>) -> bool {
    if todo_owner == "work" {
        page_owner == Some("work")
    } else {
        matches!(page_owner, None | Some("rom") | Some("shared"))
    }
}

pub fn hand_includes<'a>(todo_owner: &str, text: &'a str) -> Option<&'a str> {
    match (todo_owner == "work", text.strip_prefix(WORK_PREFIX)) {
        (true, Some(rest)) => Some(rest.trim()),
        (false, None) => Some(text),
        _ => None,
    }
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    }
}

fn clean_name(name: &str) -> String {
    let flat: String = name.trim().chars().map(|c| if c == '/' || c == '\n' { '-' } else { c }).take(100).collect();
    flat.trim().to_string()
}

fn topic_state_of(status: Option<&str>) -> &'static str {
    match status {
        Some("dormant") => "paused",
        Some("done") => "done",
        _ => "active",
    }
}

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq)]
pub struct Target {
    pub topic_id: Option<i64>,
    pub new_topic: Option<String>,
    pub general: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PlanLine {
    pub file: String,
    pub line: i64,
    pub text: String,
    pub kind: String,
    pub target: Target,
    pub action: String,
    pub skipped: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ImportReport {
    pub dry_run: bool,
    pub lines: Vec<PlanLine>,
    pub created_topics: usize,
    pub added: usize,
    pub adopted: usize,
    pub skipped_other_owner: usize,
}

#[derive(Clone, Debug)]
struct NewTopic {
    name: String,
    state: &'static str,
    doc_page: Option<String>,
}

#[derive(Clone, Debug)]
struct Planned {
    view: PlanLine,
    source_file: String,
    raw: String,
    new_topic: Option<NewTopic>,
}

struct Lookup {
    topics: Vec<topics_q::TopicRow>,
}

impl Lookup {
    fn by_name(&self, name: &str) -> Option<&topics_q::TopicRow> {
        self.topics.iter().find(|t| t.name == name).or_else(|| self.topics.iter().find(|t| t.name.eq_ignore_ascii_case(name)))
    }
}

enum Resolved {
    Existing(i64),
    General,
    New(NewTopic),
}

fn target_of(r: &Resolved) -> Target {
    match r {
        Resolved::Existing(id) => Target { topic_id: Some(*id), ..Default::default() },
        Resolved::General => Target { general: true, ..Default::default() },
        Resolved::New(n) => Target { new_topic: Some(n.name.clone()), ..Default::default() },
    }
}

async fn resolve_page(state: &AppState, lookup: &Lookup, page: &Page, rel: &str, doc_page: &str) -> ServiceResult<Resolved> {
    if let Some(folder) = page.folder.as_deref().filter(|f| !f.is_empty()) {
        let abs = expand_home(folder).to_string_lossy().trim_end_matches('/').to_string();
        if let Some(t) = topics_q::topic_by_folder_prefix(&state.pool, &abs).await? {
            return Ok(Resolved::Existing(t.id));
        }
    }
    let stem = Path::new(rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(name) = page.name.as_deref()
        && let Some(t) = lookup.topics.iter().find(|t| t.name == name)
    {
        return Ok(Resolved::Existing(t.id));
    }
    let is_machine = rel.starts_with("machines/");
    if is_machine && let Some(t) = lookup.topics.iter().find(|t| t.name == stem) {
        return Ok(Resolved::Existing(t.id));
    }
    let name = clean_name(page.name.as_deref().unwrap_or(&stem));
    Ok(Resolved::New(NewTopic { name, state: topic_state_of(page.status.as_deref()), doc_page: Some(doc_page.to_string()) }))
}

fn resolve_hand(lookup: &Lookup, heading: Option<&str>) -> Resolved {
    let Some(h) = heading else { return Resolved::General };
    if h.eq_ignore_ascii_case("general") {
        return Resolved::General;
    }
    match lookup.by_name(h) {
        Some(t) => Resolved::Existing(t.id),
        None => Resolved::New(NewTopic { name: clean_name(h), state: "paused", doc_page: None }),
    }
}

struct MapOverrides {
    entries: HashMap<String, String>,
}

impl MapOverrides {
    fn validate(&self, lookup: &Lookup, keys: &HashSet<String>) -> ServiceResult<()> {
        for (key, value) in &self.entries {
            let ok_key = key.rsplit_once(':').is_some_and(|(f, n)| !f.is_empty() && n.parse::<i64>().is_ok());
            if !ok_key {
                return Err(ServiceError::BadRequest(format!("map key {key} must be <file>:<line>")));
            }
            if !keys.contains(key) {
                return Err(ServiceError::BadRequest(format!("map key {key} matches no TODO line")));
            }
            self.target(lookup, value).map_err(|e| ServiceError::BadRequest(format!("map {key}: {e}")))?;
        }
        Ok(())
    }

    fn target(&self, lookup: &Lookup, value: &str) -> Result<Option<Resolved>, String> {
        let value = value.trim();
        if value == "skip" {
            return Ok(None);
        }
        if value == "general" {
            return Ok(Some(Resolved::General));
        }
        if let Some(name) = value.strip_prefix("new:") {
            let name = topics::valid_name(name).map_err(|_| "new topic name is not valid".to_string())?;
            return Ok(Some(match lookup.topics.iter().find(|t| t.name == name) {
                Some(t) => Resolved::Existing(t.id),
                None => Resolved::New(NewTopic { name, state: "active", doc_page: None }),
            }));
        }
        if let Ok(id) = value.parse::<i64>() {
            return lookup.topics.iter().find(|t| t.id == id).map(|t| Some(Resolved::Existing(t.id))).ok_or_else(|| format!("no topic with id {id}"));
        }
        lookup.topics.iter().find(|t| t.name == value).map(|t| Some(Resolved::Existing(t.id))).ok_or_else(|| format!("no topic named {value}"))
    }
}

async fn existing_action(state: &AppState, file: &str, raw: &str) -> ServiceResult<(&'static str, Option<ItemRow>)> {
    Ok(match q::by_source(&state.pool, file, raw).await? {
        Some(r) if r.topic_id.is_none() && r.state == "open" => ("adopt", Some(r)),
        Some(r) => ("present", Some(r)),
        None => ("add", None),
    })
}

struct Candidate {
    file: String,
    source_file: String,
    line: i64,
    raw: String,
    text: String,
    kind: &'static str,
    owner_ok: bool,
    resolved: Resolved,
}

async fn candidates(state: &AppState, lookup: &Lookup) -> ServiceResult<Vec<Candidate>> {
    let owner = state.config.todo_owner.as_str();
    let mut out = Vec::new();
    for repo in &state.config.docs_repos {
        let repo_name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for path in page_files(repo) {
            let Ok(content) = std::fs::read_to_string(&path) else { continue };
            let page = parse_page(&content);
            if page.lines.iter().all(|l| l.checked) {
                continue;
            }
            let rel = path.strip_prefix(repo).unwrap_or(&path).to_string_lossy().into_owned();
            let file = format!("{repo_name}/{rel}");
            let owner_ok = page_includes(owner, page.owner.as_deref());
            let resolved = resolve_page(state, lookup, &page, &rel, &file).await?;
            for l in page.lines.iter().filter(|l| !l.checked) {
                let kind = if l.section == Section::Checks { "check" } else { "later" };
                let resolved = match &resolved {
                    Resolved::Existing(id) => Resolved::Existing(*id),
                    Resolved::General => Resolved::General,
                    Resolved::New(n) => Resolved::New(n.clone()),
                };
                out.push(Candidate { file: file.clone(), source_file: path.to_string_lossy().into_owned(), line: l.line_no, raw: l.raw.clone(), text: l.text.clone(), kind, owner_ok, resolved });
            }
        }
        let todo = repo.join("TODO.md");
        if let Ok(content) = std::fs::read_to_string(&todo) {
            let file = format!("{repo_name}/TODO.md");
            for l in parse_hand_todo(&content).into_iter().filter(|l| !l.checked) {
                let included = hand_includes(owner, &l.text);
                out.push(Candidate {
                    file: file.clone(),
                    source_file: todo.to_string_lossy().into_owned(),
                    line: l.line_no,
                    raw: l.raw.clone(),
                    text: included.map(str::to_string).unwrap_or(l.text.clone()),
                    kind: "later",
                    owner_ok: included.is_some(),
                    resolved: resolve_hand(lookup, l.heading.as_deref()),
                });
            }
        }
    }
    Ok(out)
}

async fn plan(state: &AppState, map: &HashMap<String, String>) -> ServiceResult<Vec<Planned>> {
    let lookup = Lookup { topics: topics_q::list_topics(&state.pool).await? };
    let cands = candidates(state, &lookup).await?;
    let overrides = MapOverrides { entries: map.clone() };
    let keys: HashSet<String> = cands.iter().map(|c| format!("{}:{}", c.file, c.line)).collect();
    overrides.validate(&lookup, &keys)?;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for c in cands {
        let key = format!("{}:{}", c.file, c.line);
        let mut skipped = (!c.owner_ok).then(|| SKIP_OTHER_OWNER.to_string());
        let mut resolved = c.resolved;
        if skipped.is_none() && let Some(v) = overrides.entries.get(&key) {
            match overrides.target(&lookup, v).map_err(ServiceError::BadRequest)? {
                Some(r) => resolved = r,
                None => skipped = Some(SKIP_MAP.to_string()),
            }
        }
        if skipped.is_none() && !seen.insert((c.source_file.clone(), c.raw.clone())) {
            skipped = Some(SKIP_DUPLICATE.to_string());
        }
        let action = if skipped.is_some() { "skip" } else { existing_action(state, &c.source_file, &c.raw).await?.0 };
        let target = target_of(&resolved);
        let new_topic = match (action, resolved) {
            ("add" | "adopt", Resolved::New(n)) => Some(n),
            _ => None,
        };
        let view = PlanLine { file: c.file, line: c.line, text: c.text, kind: c.kind.to_string(), target, action: action.to_string(), skipped };
        out.push(Planned { view, source_file: c.source_file, raw: c.raw, new_topic });
    }
    Ok(out)
}

fn count(planned: &[Planned], action: &str) -> usize {
    planned.iter().filter(|p| p.view.action == action).count()
}

fn created_topics(planned: &[Planned]) -> usize {
    planned.iter().filter_map(|p| p.new_topic.as_ref().map(|n| n.name.clone())).collect::<HashSet<_>>().len()
}

async fn pull(state: &AppState) {
    if !state.config.docs_pull {
        return;
    }
    for repo in &state.config.docs_repos {
        let _ = tokio::process::Command::new("git").arg("-C").arg(repo).args(["pull", "--ff-only", "-q"]).output().await;
    }
}

async fn apply(state: &AppState, planned: &[Planned]) -> ServiceResult<()> {
    let mut made: HashMap<String, i64> = HashMap::new();
    let mut general: Option<i64> = None;
    for p in planned.iter().filter(|p| matches!(p.view.action.as_str(), "add" | "adopt")) {
        let topic_id = if let Some(id) = p.view.target.topic_id {
            id
        } else if p.view.target.general {
            match general {
                Some(id) => id,
                None => {
                    let id = topics::general(state).await?.id;
                    general = Some(id);
                    id
                }
            }
        } else if let Some(n) = &p.new_topic {
            match made.get(&n.name) {
                Some(id) => *id,
                None => {
                    let id = match topics_q::get_topic_by_name(&state.pool, &n.name).await? {
                        Some(t) => t.id,
                        None => {
                            let t = topics::create(state, &n.name, topics::TopicKind::Area, None).await?.topic;
                            topics_q::set_topic_state(&state.pool, t.id, n.state, crate::db::now_ms()).await?;
                            if let Some(d) = &n.doc_page {
                                topics_q::set_info(&state.pool, t.id, None, None, Some(d), crate::db::now_ms()).await?;
                            }
                            t.id
                        }
                    };
                    made.insert(n.name.clone(), id);
                    id
                }
            }
        } else {
            continue;
        };
        if p.view.action == "adopt" {
            if let Some(row) = q::by_source(&state.pool, &p.source_file, &p.raw).await? {
                q::set_topic(&state.pool, row.id, topic_id).await?;
                if let Some(row) = q::get(&state.pool, row.id).await? {
                    items::publish(state, row).await?;
                }
            }
        } else {
            let n = NewItem {
                kind: p.view.kind.clone(),
                short: items::short_of(&p.view.text),
                text: p.view.text.clone(),
                topic_id: Some(topic_id),
                allow_other: true,
                choices_json: Some(r#"[{"id":"done","label":"Done"}]"#.into()),
                source_file: Some(p.source_file.clone()),
                source_line: Some(p.view.line),
                source_text: Some(p.raw.clone()),
                ..Default::default()
            };
            items::create(state, n).await?;
        }
    }
    Ok(())
}

pub async fn run(state: &AppState, dry_run: bool, map: &HashMap<String, String>) -> ServiceResult<ImportReport> {
    pull(state).await;
    let planned = plan(state, map).await?;
    let general_new = planned.iter().any(|p| p.view.target.general && matches!(p.view.action.as_str(), "add" | "adopt")) && topics::find_general(state).await?.is_none();
    if !dry_run {
        apply(state, &planned).await?;
    }
    Ok(ImportReport {
        dry_run,
        created_topics: created_topics(&planned) + usize::from(general_new),
        added: count(&planned, "add"),
        adopted: count(&planned, "adopt"),
        skipped_other_owner: planned.iter().filter(|p| p.view.skipped.as_deref() == Some(SKIP_OTHER_OWNER)).count(),
        lines: planned.into_iter().map(|p| p.view).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "---\nname: demo\nfolder: ~/claude/issues/demo\nowner: shared\nstatus: dormant\n---\n\n# Demo\n\n## Log\n\n- [ ] not a todo\n\n## Open\n\n- [ ] first item that is long\n      and continues here\n  - [ ] nested one\n- [x] already done\n- plain bullet\n\n## Checks\n\n- [ ] check this\n\n## Later\n- [ ] ignored\n";

    const HAND: &str = "# TODO\n\nIntro text.\n\n- [ ] loose line\n\n## Passwords\n\n- [ ] rotate the vault key\n  second part\n- [x] done one\n- [ ] work: file the report\n\n### Laptop\n\n- [ ] reinstall\n\n<!-- BEGIN generated by /opt/nier/tools/gen-index.sh from the topics' Open blocks: edit the items there -->\n\n## Open items of the topic pages\n\n- [ ] generated line\n\n<!-- END generated -->\n\n## Tail\n\n- [ ] after the block\n";

    #[test]
    fn parses_only_open_and_checks_blocks() {
        let page = parse_page(PAGE);
        assert_eq!(page.name.as_deref(), Some("demo"));
        assert_eq!(page.folder.as_deref(), Some("~/claude/issues/demo"));
        assert_eq!(page.owner.as_deref(), Some("shared"));
        assert_eq!(page.status.as_deref(), Some("dormant"));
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
        assert_eq!(page.lines[0].line_no, 16);
        assert_eq!(page.lines[0].raw, "- [ ] first item that is long");
    }

    #[test]
    fn hand_part_stops_at_the_marker_and_keeps_sections() {
        let lines = parse_hand_todo(HAND);
        let got: Vec<_> = lines.iter().map(|l| (l.text.as_str(), l.checked, l.heading.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                ("loose line", false, None),
                ("rotate the vault key second part", false, Some("Passwords")),
                ("done one", true, Some("Passwords")),
                ("work: file the report", false, Some("Passwords")),
                ("reinstall", false, Some("Laptop")),
            ]
        );
        assert_eq!(lines[0].line_no, 5);
        assert_eq!(parse_hand_todo("- [ ] a\n- [ ] b\n").len(), 2);
    }

    #[test]
    fn owner_rules_for_pages_and_hand_lines() {
        for (owner, page, want) in [
            ("rom", None, true),
            ("rom", Some("rom"), true),
            ("rom", Some("shared"), true),
            ("rom", Some("work"), false),
            ("rom", Some("other"), false),
            ("work", Some("work"), true),
            ("work", Some("shared"), false),
            ("work", Some("rom"), false),
            ("work", None, false),
        ] {
            assert_eq!(page_includes(owner, page), want, "{owner} {page:?}");
        }
        assert_eq!(hand_includes("rom", "plain"), Some("plain"));
        assert_eq!(hand_includes("rom", "work: x"), None);
        assert_eq!(hand_includes("work", "work:  x"), Some("x"));
        assert_eq!(hand_includes("work", "plain"), None);
    }

    #[test]
    fn status_maps_to_topic_state() {
        assert_eq!(topic_state_of(Some("active")), "active");
        assert_eq!(topic_state_of(Some("dormant")), "paused");
        assert_eq!(topic_state_of(Some("done")), "done");
        assert_eq!(topic_state_of(None), "active");
    }

    #[test]
    fn names_are_cleaned_for_topics() {
        assert_eq!(clean_name(" a/b "), "a-b");
        assert_eq!(clean_name(&"x".repeat(150)).chars().count(), 100);
    }

    #[test]
    fn map_values_are_checked() {
        let topic = |id: i64, name: &str| topics_q::TopicRow {
            id,
            name: name.into(),
            kind: "task".into(),
            state: "active".into(),
            folder: String::new(),
            engine: "claude".into(),
            perm_mode: "default".into(),
            created: 0,
            updated: 0,
            model: None,
            effort: None,
            goal: None,
            notes: None,
            doc_page: None,
            private: false,
        };
        let lookup = Lookup { topics: vec![topic(7, "alpha")] };
        let m = MapOverrides { entries: HashMap::new() };
        assert!(matches!(m.target(&lookup, "skip"), Ok(None)));
        assert!(matches!(m.target(&lookup, "general"), Ok(Some(Resolved::General))));
        assert!(matches!(m.target(&lookup, "7"), Ok(Some(Resolved::Existing(7)))));
        assert!(matches!(m.target(&lookup, "alpha"), Ok(Some(Resolved::Existing(7)))));
        assert!(matches!(m.target(&lookup, "new:alpha"), Ok(Some(Resolved::Existing(7)))));
        assert!(matches!(m.target(&lookup, "new:fresh"), Ok(Some(Resolved::New(_)))));
        assert!(m.target(&lookup, "8").is_err());
        assert!(m.target(&lookup, "nope").is_err());
        assert!(m.target(&lookup, "new:a/b").is_err());
        let keys: HashSet<String> = ["notes/topics/a.md:3".to_string()].into();
        let bad_key = MapOverrides { entries: HashMap::from([("nofile".to_string(), "skip".to_string())]) };
        assert!(bad_key.validate(&lookup, &keys).is_err());
        let unknown = MapOverrides { entries: HashMap::from([("notes/topics/a.md:4".to_string(), "skip".to_string())]) };
        assert!(unknown.validate(&lookup, &keys).is_err());
        let ok = MapOverrides { entries: HashMap::from([("notes/topics/a.md:3".to_string(), "alpha".to_string())]) };
        assert!(ok.validate(&lookup, &keys).is_ok());
    }
}
