use crate::platform::{dirs, shell};
use crate::db::bundle::JsonRow;
use crate::engine::claude_code::transcript::project_dir_name;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_files::windows_name_problem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf, is_separator};

pub const FORMAT: u32 = 1;
pub const MANIFEST: &str = "manifest.json";
pub const DB_DIR: &str = "db";
pub const TOPICS_DIR: &str = "topics";
pub const SCRATCH_DIR: &str = "scratch";
pub const PROJECTS_DIR: &str = "claude-projects";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ManifestTopic {
    pub id: i64,
    pub name: String,
    pub created: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub format: u32,
    pub source_host: String,
    pub source_home: String,
    pub source_topics: String,
    pub source_scratch: String,
    pub source_projects: String,
    pub schema_version: i64,
    pub build: String,
    pub exported_at: i64,
    pub with_scratch: bool,
    pub topics: Vec<ManifestTopic>,
    pub tables: BTreeMap<String, i64>,
}

pub fn internal(e: impl std::fmt::Display) -> ServiceError {
    ServiceError::Internal(e.to_string())
}

pub fn host_name() -> String {
    dirs::hostname().unwrap_or_else(|| "unknown".into())
}

pub fn under<'a>(path: &'a str, base: &str) -> Option<&'a str> {
    let base = base.trim_end_matches(is_separator);
    let rest = path.strip_prefix(base)?;
    (rest.is_empty() || rest.starts_with(is_separator)).then_some(rest)
}

fn separator_of(dst: &str) -> char {
    if cfg!(windows) && dst.contains('\\') { '\\' } else { '/' }
}

#[derive(Clone, Debug)]
pub struct PathMap {
    pub src_home: String,
    pub dst_home: String,
    pub src_topics: String,
    pub dst_topics: String,
    pub src_scratch: String,
    pub dst_scratch: String,
    pub src_projects: String,
    pub dst_projects: String,
    pub topics: HashMap<i64, i64>,
}

impl PathMap {
    pub fn rewrite(&self, path: &str) -> String {
        for (src, dst) in [(&self.src_topics, &self.dst_topics), (&self.src_scratch, &self.dst_scratch)] {
            let Some(rest) = under(path, src) else { continue };
            let tail = rest.trim_start_matches(is_separator);
            let (first, after) = tail.split_at(tail.find(is_separator).unwrap_or(tail.len()));
            if let Some(new) = first.parse::<i64>().ok().and_then(|old| self.topics.get(&old)) {
                return format!("{}{}{new}{after}", dst.trim_end_matches(is_separator), separator_of(dst));
            }
        }
        match under(path, &self.src_home) {
            Some(rest) => format!("{}{rest}", self.dst_home.trim_end_matches(is_separator)),
            None => path.to_string(),
        }
    }

    fn encode(path: &str) -> String {
        project_dir_name(Path::new(path))
    }

    pub fn project_dir(&self, old_dir: &str, start_cwd: Option<&str>) -> String {
        if let Some(cwd) = start_cwd.filter(|c| Self::encode(c) == old_dir) {
            return Self::encode(&self.rewrite(cwd));
        }
        for (old, new) in &self.topics {
            let from = Self::encode(&format!("{}/{old}", self.src_topics.trim_end_matches('/')));
            if let Some(rest) = old_dir.strip_prefix(&from).filter(|r| r.is_empty() || r.starts_with('-')) {
                return format!("{}{rest}", Self::encode(&format!("{}/{new}", self.dst_topics.trim_end_matches('/'))));
            }
        }
        let home = Self::encode(&self.src_home);
        match old_dir.strip_prefix(&home).filter(|r| r.is_empty() || r.starts_with('-')) {
            Some(rest) => format!("{}{rest}", Self::encode(&self.dst_home)),
            None => old_dir.to_string(),
        }
    }

    pub fn transcript_path(&self, path: &str, start_cwd: Option<&str>) -> String {
        match under(path, &self.src_projects) {
            Some(rest) => {
                let tail = rest.trim_start_matches(is_separator);
                let s = separator_of(&self.dst_projects);
                match tail.split_once(is_separator) {
                    Some((dir, after)) => format!("{}{s}{}{s}{after}", self.dst_projects.trim_end_matches(is_separator), self.project_dir(dir, start_cwd)),
                    None => self.rewrite(path),
                }
            }
            None => self.rewrite(path),
        }
    }

    pub fn projects_relative<'a>(&self, path: &'a str) -> Option<&'a str> {
        under(path, &self.src_projects).map(|r| r.trim_start_matches(is_separator)).filter(|r| r.contains(is_separator))
    }
}

pub fn rewrite_cwd_line(line: &str, map: &PathMap) -> Option<String> {
    if !line.contains("\"cwd\":") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    let old = value.get("cwd")?.as_str()?;
    let new = map.rewrite(old);
    if new == old {
        return None;
    }
    let needle = format!("\"cwd\":{}", serde_json::to_string(old).ok()?);
    if line.contains(&needle) {
        return Some(line.replace(&needle, &format!("\"cwd\":{}", serde_json::to_string(&new).ok()?)));
    }
    let mut value = value;
    value.as_object_mut()?.insert("cwd".into(), Value::String(new));
    serde_json::to_string(&value).ok()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CopyStats {
    pub files: u64,
    pub bytes: u64,
    pub existed: u64,
    pub links: u64,
}

impl CopyStats {
    pub fn add(&mut self, other: &CopyStats) {
        self.files += other.files;
        self.bytes += other.bytes;
        self.existed += other.existed;
        self.links += other.links;
    }
}

pub struct CopyJob<'a> {
    pub rewrite_cwd: Option<&'a PathMap>,
    pub dry_run: bool,
}

fn write_new(src: &Path, dst: &Path, job: &CopyJob, created: &mut Vec<PathBuf>) -> std::io::Result<Option<u64>> {
    if dst.symlink_metadata().is_ok() {
        return Ok(None);
    }
    let size = std::fs::metadata(src)?.len();
    if job.dry_run {
        return Ok(Some(size));
    }
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(dst)?;
    created.push(dst.to_path_buf());
    let mut input = std::fs::File::open(src)?;
    match job.rewrite_cwd.filter(|_| src.extension().is_some_and(|e| e == "jsonl")) {
        Some(map) => {
            let mut reader = BufReader::new(input);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                if reader.read_until(b'\n', &mut buf)? == 0 {
                    break;
                }
                let rewritten = std::str::from_utf8(&buf).ok().and_then(|text| {
                    let body = text.strip_suffix('\n').unwrap_or(text);
                    rewrite_cwd_line(body, map).map(|l| if text.ends_with('\n') { format!("{l}\n") } else { l })
                });
                match rewritten {
                    Some(line) => out.write_all(line.as_bytes())?,
                    None => out.write_all(&buf)?,
                }
            }
        }
        None => {
            std::io::copy(&mut input, &mut out)?;
        }
    }
    drop(out);
    std::fs::set_permissions(dst, std::fs::metadata(src)?.permissions())?;
    Ok(Some(size))
}

pub fn copy_file(src: &Path, dst: &Path, job: &CopyJob, created: &mut Vec<PathBuf>, stats: &mut CopyStats) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        if !job.dry_run && !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }
    match write_new(src, dst, job, created)? {
        Some(size) => {
            stats.files += 1;
            stats.bytes += size;
        }
        None => stats.existed += 1,
    }
    Ok(())
}

pub fn copy_tree(src: &Path, dst: &Path, job: &CopyJob, created: &mut Vec<PathBuf>) -> std::io::Result<CopyStats> {
    let mut stats = CopyStats::default();
    if !job.dry_run {
        std::fs::create_dir_all(dst)?;
    }
    let mut entries: Vec<_> = std::fs::read_dir(src)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let (from, to) = (entry.path(), dst.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            stats.links += 1;
        } else if kind.is_dir() {
            stats.add(&copy_tree(&from, &to, job, created)?);
        } else if kind.is_file() {
            copy_file(&from, &to, job, created, &mut stats)?;
        }
    }
    Ok(stats)
}

pub fn tar_create(out: &Path, dir: &Path) -> ServiceResult<()> {
    let result = shell::tar().arg("-cf").arg(out).arg("-C").arg(dir).arg(".").output().map_err(|e| internal(format!("tar: {e}")))?;
    if !result.status.success() {
        return Err(internal(format!("tar failed: {}", String::from_utf8_lossy(&result.stderr).trim())));
    }
    Ok(())
}

/// The first entry of a `tar -tf` listing that Windows cannot hold, and why.
fn refused_entry(listing: &str) -> Option<(&str, &'static str)> {
    listing.lines().find_map(|line| listed_name(line).split('/').filter(|c| !matches!(*c, "" | "." | "..")).find_map(windows_name_problem).map(|why| (line, why)))
}

/// tar writes a byte it cannot print as `\ooo`, a control character as a letter and a backslash twice.
fn listed_name(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match rest.next() {
            Some('0'..='7') => {
                rest.nth(1);
                out.push('_');
            }
            Some('a' | 'b' | 'f' | 'n' | 'r' | 't' | 'v') => out.push('\u{1}'),
            _ => out.push('\\'),
        }
    }
    out
}

fn check_entries(bundle: &Path) -> ServiceResult<()> {
    let listed = shell::tar().arg("-tf").arg(bundle).output().map_err(|e| internal(format!("tar: {e}")))?;
    match refused_entry(&String::from_utf8_lossy(&listed.stdout)) {
        Some((entry, why)) => Err(ServiceError::BadRequest(format!("{} holds \"{entry}\", which cannot be a file on Windows: {why}", bundle.display()))),
        None => Ok(()),
    }
}

pub fn tar_extract(bundle: &Path, dir: &Path) -> ServiceResult<()> {
    if cfg!(windows) {
        check_entries(bundle)?;
    }
    std::fs::create_dir_all(dir).map_err(internal)?;
    let result = shell::tar().arg("-xf").arg(bundle).arg("-C").arg(dir).arg("--no-same-owner").output().map_err(|e| internal(format!("tar: {e}")))?;
    if !result.status.success() {
        return Err(ServiceError::BadRequest(format!("{} is not a readable bundle: {}", bundle.display(), String::from_utf8_lossy(&result.stderr).trim())));
    }
    Ok(())
}

pub struct TempDir(pub PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn rows_iter(path: &Path) -> ServiceResult<Box<dyn Iterator<Item = ServiceResult<JsonRow>>>> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Box::new(std::iter::empty())),
        Err(e) => return Err(internal(format!("{}: {e}", path.display()))),
    };
    let name = path.display().to_string();
    Ok(Box::new(BufReader::new(file).lines().filter_map(move |line| match line {
        Err(e) => Some(Err(internal(e))),
        Ok(l) if l.trim().is_empty() => None,
        Ok(l) => Some(match serde_json::from_str::<Value>(&l) {
            Ok(Value::Object(row)) => Ok(row),
            _ => Err(ServiceError::BadRequest(format!("{name} holds a line that is not a JSON object"))),
        }),
    })))
}

pub fn read_rows(path: &Path) -> ServiceResult<Vec<JsonRow>> {
    rows_iter(path)?.collect()
}

pub fn read_manifest(root: &Path) -> ServiceResult<Manifest> {
    let mut text = String::new();
    std::fs::File::open(root.join(MANIFEST)).and_then(|mut f| f.read_to_string(&mut text)).map_err(|_| ServiceError::BadRequest("the bundle has no manifest.json".into()))?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| ServiceError::BadRequest(format!("manifest.json: {e}")))?;
    if manifest.format != FORMAT {
        return Err(ServiceError::BadRequest(format!("bundle format {} is not supported (this build reads {FORMAT})", manifest.format)));
    }
    Ok(manifest)
}

pub fn get_i64(row: &JsonRow, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}

pub fn get_str<'a>(row: &'a JsonRow, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

pub fn set_opt(row: &mut JsonRow, key: &str, value: Option<i64>) {
    row.insert(key.into(), value.map(Value::from).unwrap_or(Value::Null));
}

pub fn remap(row: &mut JsonRow, key: &str, map: &HashMap<i64, i64>) -> Option<i64> {
    let new = get_i64(row, key).and_then(|v| map.get(&v).copied());
    set_opt(row, key, new);
    new
}

pub fn safe_relative(path: &str) -> bool {
    !path.is_empty() && !path.starts_with(is_separator) && !path.split(is_separator).any(|c| c == "..") && !(cfg!(windows) && path.contains(':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> PathMap {
        PathMap {
            src_home: "/home/ann".into(),
            dst_home: "/home/anna".into(),
            src_topics: "/home/ann/.local/share/nier/topics".into(),
            dst_topics: "/home/anna/.local/share/nier/topics".into(),
            src_scratch: "/home/ann/.cache/nier/topics".into(),
            dst_scratch: "/home/anna/.cache/nier/topics".into(),
            src_projects: "/home/ann/.claude/projects".into(),
            dst_projects: "/home/anna/.claude/projects".into(),
            topics: HashMap::from([(102, 7)]),
        }
    }

    #[test]
    fn topic_and_scratch_paths_take_the_new_id() {
        let m = map();
        assert_eq!(m.rewrite("/home/ann/.local/share/nier/topics/102"), "/home/anna/.local/share/nier/topics/7");
        assert_eq!(m.rewrite("/home/ann/.local/share/nier/topics/102/in/a.txt"), "/home/anna/.local/share/nier/topics/7/in/a.txt");
        assert_eq!(m.rewrite("/home/ann/.cache/nier/topics/102/work/x"), "/home/anna/.cache/nier/topics/7/work/x");
    }

    #[test]
    fn other_home_paths_swap_the_home_only_on_a_component_boundary() {
        let m = map();
        assert_eq!(m.rewrite("/home/ann/Projects/x"), "/home/anna/Projects/x");
        assert_eq!(m.rewrite("/home/ann"), "/home/anna");
        assert_eq!(m.rewrite("/home/annabel/x"), "/home/annabel/x");
        assert_eq!(m.rewrite("/opt/x"), "/opt/x");
        assert_eq!(m.rewrite("/home/ann/.local/share/nier/topics/999/in"), "/home/anna/.local/share/nier/topics/999/in");
    }

    #[test]
    fn project_dir_names_follow_the_new_cwd() {
        let m = map();
        let old = project_dir_name(Path::new("/home/ann/.local/share/nier/topics/102"));
        assert_eq!(old, "-home-ann--local-share-nier-topics-102");
        assert_eq!(m.project_dir(&old, Some("/home/ann/.local/share/nier/topics/102")), "-home-anna--local-share-nier-topics-7");
        assert_eq!(m.project_dir(&old, None), "-home-anna--local-share-nier-topics-7");
        assert_eq!(m.project_dir("-home-ann-Projects-x", None), "-home-anna-Projects-x");
    }

    #[test]
    fn transcript_paths_move_to_the_renamed_project_dir() {
        let m = map();
        let p = m.transcript_path("/home/ann/.claude/projects/-home-ann--local-share-nier-topics-102/abc.jsonl", Some("/home/ann/.local/share/nier/topics/102"));
        assert_eq!(p, "/home/anna/.claude/projects/-home-anna--local-share-nier-topics-7/abc.jsonl");
    }

    #[test]
    fn cwd_fields_are_rewritten_in_place() {
        let m = map();
        let line = r#"{"type":"user","cwd":"/home/ann/.local/share/nier/topics/102/work","note":"cwd /home/ann"}"#;
        let out = rewrite_cwd_line(line, &m).unwrap();
        assert_eq!(out, r#"{"type":"user","cwd":"/home/anna/.local/share/nier/topics/7/work","note":"cwd /home/ann"}"#);
        assert_eq!(rewrite_cwd_line(r#"{"cwd":"/opt/x"}"#, &m), None);
        assert_eq!(rewrite_cwd_line(r#"{"type":"user"}"#, &m), None);
    }

    #[test]
    fn a_listing_names_the_entry_windows_cannot_hold() {
        assert_eq!(refused_entry("./\n./manifest.json\n./topics/1/in/\\303\\251t\\303\\251.txt\n"), None);
        for bad in ["./topics/1/in/a:b", "./topics/1/in/NUL.txt", "./topics/1/in/dot./x", "./topics/1/in/a\\\\..\\\\b", "./topics/1/in/a\\nb"] {
            assert_eq!(refused_entry(&format!("./manifest.json\n{bad}\n")).map(|r| r.0), Some(bad));
        }
    }

    #[test]
    fn relative_paths_reject_escapes() {
        assert!(safe_relative("a/b"));
        assert!(!safe_relative("../a"));
        assert!(!safe_relative("/a"));
        assert!(!safe_relative("a/../b"));
    }

    #[test]
    fn copying_never_overwrites_and_skips_links() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (dir.path().join("src"), dir.path().join("dst"));
        std::fs::create_dir_all(src.join("in")).unwrap();
        std::fs::create_dir_all(dst.join("in")).unwrap();
        std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        std::fs::write(src.join("in/a.txt"), "new").unwrap();
        std::fs::write(src.join("in/b.txt"), "b").unwrap();
        std::fs::write(dst.join("in/a.txt"), "mine").unwrap();
        crate::platform::files::replace_dir_link(&dir.path().join("elsewhere"), &src.join("link")).unwrap();
        let mut created = Vec::new();
        let stats = copy_tree(&src, &dst, &CopyJob { rewrite_cwd: None, dry_run: false }, &mut created).unwrap();
        assert_eq!((stats.files, stats.existed, stats.links), (1, 1, 1));
        assert_eq!(std::fs::read_to_string(dst.join("in/a.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(dst.join("in/b.txt")).unwrap(), "b");
        assert!(!dst.join("link").exists());
        assert_eq!(created, vec![dst.join("in/b.txt")]);
    }

    #[test]
    fn a_dry_run_copy_counts_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (dir.path().join("src"), dir.path().join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a"), "12345").unwrap();
        let stats = copy_tree(&src, &dst, &CopyJob { rewrite_cwd: None, dry_run: true }, &mut Vec::new()).unwrap();
        assert_eq!((stats.files, stats.bytes), (1, 5));
        assert!(!dst.exists());
    }
}
