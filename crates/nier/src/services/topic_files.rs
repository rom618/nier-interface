use crate::platform::{dirs, shell};
use crate::AppState;
use crate::config::Config;
use crate::db::topics as q;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;

pub const IN: &str = "in";
pub const OUT: &str = "out";
pub const WORK: &str = "work";
pub const TMP: &str = "tmp";
pub const PENDING: &str = "pending";
pub const HANDOFFS: &str = "handoffs";
pub const SCRATCH_OUT: &str = "scratch-out";
pub const OUTPUTS: &str = "outputs";
pub const TRASH: &str = "trash";

pub const TOPIC_LAYOUT: [&str; 4] = [IN, OUT, PENDING, HANDOFFS];
pub const SCRATCH_LAYOUT: [&str; 3] = [WORK, TMP, OUT];
pub const LISTABLE: [&str; 6] = [IN, OUT, PENDING, WORK, SCRATCH_OUT, OUTPUTS];
pub const ENGINE_DIRS: [&str; 2] = [".claude", ".pi"];

const LIST_DEPTH: usize = 3;
const LIST_MAX: usize = 2000;
const NAME_MAX: usize = 200;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub dir: String,
    pub backed_up: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct Saved {
    pub path: String,
    pub size: i64,
}

pub struct RawFile {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

pub fn topic_dir(cfg: &Config, id: i64) -> PathBuf {
    cfg.topics_dir.join(id.to_string())
}

pub fn scratch_dir(cfg: &Config, id: i64) -> PathBuf {
    cfg.scratch_dir.join(id.to_string())
}

#[derive(Clone, Debug)]
pub struct Areas {
    pub folder: PathBuf,
    pub scratch: PathBuf,
}

impl Areas {
    pub fn new(folder: impl Into<PathBuf>, scratch: impl Into<PathBuf>) -> Self {
        Self { folder: folder.into(), scratch: scratch.into() }
    }

    pub fn of(cfg: &Config, id: i64, folder: &str) -> Self {
        Self::new(folder, scratch_dir(cfg, id))
    }

    pub fn of_default(cfg: &Config, id: i64) -> Self {
        Self::new(topic_dir(cfg, id), scratch_dir(cfg, id))
    }
}

pub fn ensure_layout(areas: &Areas) -> std::io::Result<()> {
    for name in TOPIC_LAYOUT {
        std::fs::create_dir_all(areas.folder.join(name))?;
    }
    for name in SCRATCH_LAYOUT {
        std::fs::create_dir_all(areas.scratch.join(name))?;
    }
    Ok(())
}

pub fn resolve(areas: &Areas, rel: &str) -> ServiceResult<PathBuf> {
    let bad = || ServiceError::BadRequest("path must start with in/, out/, pending/, handoffs/, work/, tmp/ or scratch-out/, stay inside its area and not be hidden".into());
    if rel.is_empty() || rel.contains('\0') {
        return Err(bad());
    }
    let mut first = true;
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(n) => {
                if first && n.to_string_lossy().starts_with('.') {
                    return Err(bad());
                }
                first = false;
            }
            _ => return Err(bad()),
        }
    }
    rel.split('/').filter(|s| !s.is_empty() && *s != ".").try_for_each(check_name)?;
    let (head, tail) = rel.split_once('/').unwrap_or((rel, ""));
    let (base, joined) = match head {
        IN | OUT | PENDING | HANDOFFS => (&areas.folder, areas.folder.join(rel)),
        WORK | TMP => (&areas.scratch, areas.scratch.join(rel)),
        SCRATCH_OUT => (&areas.scratch, areas.scratch.join(OUT).join(tail)),
        _ => return Err(bad()),
    };
    let root = dirs::canonical(base).map_err(|_| ServiceError::NotFound)?;
    let real = dirs::canonical(&joined).map_err(|_| ServiceError::NotFound)?;
    if !real.starts_with(&root) {
        return Err(bad());
    }
    Ok(real)
}

/// Why Windows cannot hold a file of this name.
pub fn windows_name_problem(name: &str) -> Option<&'static str> {
    if name.contains(['<', '>', ':', '"', '|', '?', '*', '/', '\\']) || name.chars().any(char::is_control) {
        return Some("it holds one of < > : \" | ? * / \\ or a control character");
    }
    if name.ends_with(['.', ' ']) {
        return Some("it ends with a dot or a space");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
    (port || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")).then_some("Windows keeps that name for a device")
}

/// Refuses, on Windows only, a name it cannot hold.
pub fn check_name(name: &str) -> ServiceResult<()> {
    match windows_name_problem(name).filter(|_| cfg!(windows)) {
        Some(why) => Err(ServiceError::BadRequest(format!("\"{name}\" cannot be a file name on Windows: {why}"))),
        None => Ok(()),
    }
}

pub fn check_script_path(path: &Path) -> ServiceResult<()> {
    path.components().try_for_each(|c| match c {
        Component::Normal(name) => check_name(&name.to_string_lossy()),
        _ => Ok(()),
    })
}

pub fn valid_upload_name(name: &str) -> ServiceResult<()> {
    if name.is_empty() || name.chars().count() > NAME_MAX || name.starts_with('.') || name.contains(['/', '\\', '\0']) {
        return Err(ServiceError::BadRequest("name must be 1 to 200 characters, no slash, not starting with a dot".into()));
    }
    check_name(name)
}

pub fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("md" | "markdown") => "text/markdown; charset=utf-8",
        Some("txt" | "log") => "text/plain; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn walk(base: &Path, dir: &Path, depth: usize, label: &str, backed_up: bool, out: &mut Vec<FileEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.filter_map(|e| e.ok()) {
        if out.len() >= LIST_MAX {
            return;
        }
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(meta) = entry.path().symlink_metadata() else { continue };
        let path = entry.path();
        if meta.is_dir() {
            if depth < LIST_DEPTH {
                walk(base, &path, depth + 1, label, backed_up, out);
            }
        } else if meta.is_file() {
            let rel = dirs::slashed(path.strip_prefix(base).unwrap_or(&path));
            out.push(FileEntry { path: format!("{label}/{rel}"), size: meta.len() as i64, mtime: mtime_ms(&meta), dir: label.to_string(), backed_up });
        }
    }
}

fn walk_area(root: &Path, label: &str, backed_up: bool, out: &mut Vec<FileEntry>) {
    if root.is_dir() && !root.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        walk(root, root, 1, label, backed_up, out);
    }
}

pub fn list_dir(areas: &Areas, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    if !LISTABLE.contains(&dir) {
        return Err(ServiceError::BadRequest(format!("dir must be one of {}", LISTABLE.join(", "))));
    }
    let mut out = Vec::new();
    match dir {
        IN | OUT | PENDING => walk_area(&areas.folder.join(dir), dir, true, &mut out),
        WORK => walk_area(&areas.scratch.join(WORK), WORK, false, &mut out),
        SCRATCH_OUT => walk_area(&areas.scratch.join(OUT), SCRATCH_OUT, false, &mut out),
        _ => {
            walk_area(&areas.folder.join(OUT), OUT, true, &mut out);
            walk_area(&areas.scratch.join(OUT), SCRATCH_OUT, false, &mut out);
        }
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));
    out.truncate(LIST_MAX);
    Ok(out)
}

pub fn folder_of(cfg: &Config, topic: &q::TopicRow) -> PathBuf {
    if cfg.mirror { topic_dir(cfg, topic.id) } else { PathBuf::from(&topic.folder) }
}

pub async fn areas_of(state: &AppState, id: i64) -> ServiceResult<Areas> {
    let topic = q::get_topic(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Areas::new(folder_of(&state.config, &topic), scratch_dir(&state.config, id)))
}

pub async fn list(state: &AppState, topic_id: i64, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    let areas = areas_of(state, topic_id).await?;
    list_dir(&areas, dir)
}

pub async fn read_raw(state: &AppState, topic_id: i64, rel: &str) -> ServiceResult<RawFile> {
    let areas = areas_of(state, topic_id).await?;
    let path = resolve(&areas, rel)?;
    let meta = tokio::fs::metadata(&path).await.map_err(|_| ServiceError::NotFound)?;
    if !meta.is_file() {
        return Err(ServiceError::NotFound);
    }
    if meta.len() > state.config.raw_max_bytes {
        return Err(ServiceError::TooLarge(format!("file is over {} bytes", state.config.raw_max_bytes)));
    }
    let bytes = tokio::fs::read(&path).await.map_err(|_| ServiceError::NotFound)?;
    Ok(RawFile { bytes, content_type: content_type(&path) })
}

pub async fn save_upload(state: &AppState, topic_id: i64, name: &str, bytes: &[u8], replace: bool) -> ServiceResult<Saved> {
    valid_upload_name(name)?;
    if bytes.len() as u64 > state.config.upload_max_bytes {
        return Err(ServiceError::TooLarge(format!("upload is over {} bytes", state.config.upload_max_bytes)));
    }
    let areas = areas_of(state, topic_id).await?;
    tokio::fs::create_dir_all(areas.folder.join(IN)).await.map_err(|e| ServiceError::Internal(format!("create in/: {e}")))?;
    let dir = resolve(&areas, IN)?;
    let target = dir.join(name);
    let io = |e: std::io::Error| ServiceError::Internal(format!("write upload: {e}"));
    if replace {
        let tmp = dir.join(format!(".upload-{}", crate::services::auth::random_token()));
        let mut f = tokio::fs::File::create(&tmp).await.map_err(io)?;
        let written = async {
            f.write_all(bytes).await?;
            f.flush().await
        }
        .await;
        if let Err(e) = written {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io(e));
        }
        if let Err(e) = tokio::fs::rename(&tmp, &target).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io(e));
        }
    } else {
        let mut f = match tokio::fs::OpenOptions::new().write(true).create_new(true).open(&target).await {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(ServiceError::Conflict("a file with that name exists".into())),
            Err(e) => return Err(io(e)),
        };
        if let Err(e) = f.write_all(bytes).await {
            let _ = tokio::fs::remove_file(&target).await;
            return Err(io(e));
        }
        f.flush().await.map_err(io)?;
    }
    Ok(Saved { path: format!("{IN}/{name}"), size: bytes.len() as i64 })
}

pub async fn open_on_host(state: &AppState, topic_id: i64, rel: &str) -> ServiceResult<()> {
    let areas = areas_of(state, topic_id).await?;
    let path = resolve(&areas, rel)?;
    if !shell::display_available() {
        return Err(ServiceError::Conflict("no display on this host".into()));
    }
    shell::open_file(&path).map_err(|e| ServiceError::Internal(format!("xdg-open: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        _d: tempfile::TempDir,
        areas: Areas,
    }

    fn fixture() -> Fx {
        let d = tempfile::tempdir().unwrap();
        let areas = Areas::new(d.path().join("topic"), d.path().join("scratch"));
        ensure_layout(&areas).unwrap();
        Fx { _d: d, areas }
    }

    #[test]
    fn layout_creates_both_areas_and_is_idempotent() {
        let fx = fixture();
        ensure_layout(&fx.areas).unwrap();
        for name in TOPIC_LAYOUT {
            assert!(fx.areas.folder.join(name).is_dir(), "{name}");
        }
        for name in SCRATCH_LAYOUT {
            assert!(fx.areas.scratch.join(name).is_dir(), "{name}");
        }
        assert!(!fx.areas.folder.join(WORK).exists() && !fx.areas.folder.join(TMP).exists());
    }

    #[test]
    fn resolve_maps_prefixes_to_their_area() {
        let fx = fixture();
        std::fs::write(fx.areas.folder.join("out/a.txt"), "x").unwrap();
        std::fs::write(fx.areas.scratch.join("work/w.txt"), "x").unwrap();
        std::fs::write(fx.areas.scratch.join("tmp/t.txt"), "x").unwrap();
        std::fs::write(fx.areas.scratch.join("out/big.bin"), "x").unwrap();
        assert!(resolve(&fx.areas, "out/a.txt").unwrap().starts_with(dirs::canonical(&fx.areas.folder).unwrap()));
        for rel in ["work/w.txt", "tmp/t.txt", "scratch-out/big.bin"] {
            assert!(resolve(&fx.areas, rel).unwrap().starts_with(dirs::canonical(&fx.areas.scratch).unwrap()), "{rel}");
        }
        assert!(resolve(&fx.areas, "scratch-out/big.bin").unwrap().ends_with("out/big.bin"));
        assert!(matches!(resolve(&fx.areas, "work/missing"), Err(ServiceError::NotFound)));
    }

    #[test]
    fn resolve_rejects_escapes_hidden_and_unknown_prefixes() {
        let fx = fixture();
        std::fs::write(fx.areas.folder.join("out/a.txt"), "x").unwrap();
        std::fs::write(fx.areas.folder.join(".secret"), "x").unwrap();
        std::fs::write(fx.areas.folder.join("README.md"), "x").unwrap();
        for bad in ["", "../x", "out/../../x", "/etc/passwd", ".secret", ".claude/settings.json", "out/\0", "README.md", "scratch/x", "outputs/x", "out/../README.md"] {
            assert!(matches!(resolve(&fx.areas, bad), Err(ServiceError::BadRequest(_)) | Err(ServiceError::NotFound)), "{bad}");
        }
        for bad in ["", "../x", "/etc/passwd", ".secret", "README.md", "out/\0"] {
            assert!(matches!(resolve(&fx.areas, bad), Err(ServiceError::BadRequest(_))), "{bad}");
        }
    }

    #[test]
    fn resolve_rejects_symlink_leaving_its_area() {
        let fx = fixture();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x"), "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("x"), fx.areas.folder.join("out/link")).unwrap();
        crate::platform::files::replace_dir_link(outside.path(), &fx.areas.folder.join("out/dirlink")).unwrap();
        #[cfg(unix)]
        assert!(matches!(resolve(&fx.areas, "out/link"), Err(ServiceError::BadRequest(_))));
        assert!(matches!(resolve(&fx.areas, "out/dirlink/x"), Err(ServiceError::BadRequest(_))));
        crate::platform::files::replace_dir_link(&fx.areas.folder.join("in"), &fx.areas.scratch.join("work/to-topic")).unwrap();
        std::fs::write(fx.areas.folder.join("in/f"), "x").unwrap();
        assert!(matches!(resolve(&fx.areas, "work/to-topic/f"), Err(ServiceError::BadRequest(_))));
        crate::platform::files::replace_dir_link(&fx.areas.scratch.join("work"), &fx.areas.scratch.join("out/to-work")).unwrap();
        std::fs::write(fx.areas.scratch.join("work/real"), "x").unwrap();
        assert!(resolve(&fx.areas, "scratch-out/to-work/real").is_ok());
        std::fs::write(fx.areas.folder.join("out/real"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(fx.areas.folder.join("out/real"), fx.areas.folder.join("out/inside")).unwrap();
        #[cfg(unix)]
        assert!(resolve(&fx.areas, "out/inside").is_ok());
    }

    #[test]
    fn list_skips_hidden_symlinks_and_depth_and_sorts_newest_first() {
        let fx = fixture();
        let out = fx.areas.folder.join("out");
        std::fs::write(out.join("old.txt"), "o").unwrap();
        std::fs::File::options().write(true).open(out.join("old.txt")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100)).unwrap();
        std::fs::write(out.join("new.txt"), "nn").unwrap();
        std::fs::write(out.join(".hidden"), "h").unwrap();
        std::fs::create_dir_all(out.join(".git")).unwrap();
        std::fs::write(out.join(".git/x"), "h").unwrap();
        std::fs::create_dir_all(out.join("a/b/c")).unwrap();
        std::fs::write(out.join("a/b/ok.txt"), "x").unwrap();
        std::fs::write(out.join("a/b/c/too-deep.txt"), "x").unwrap();
        crate::platform::files::replace_dir_link(&fx.areas.folder.join("in"), &out.join("dirlink")).unwrap();
        let list = list_dir(&fx.areas, OUT).unwrap();
        let paths: Vec<&str> = list.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"out/a/b/ok.txt") && !paths.iter().any(|p| p.contains("too-deep") || p.contains(".hidden") || p.contains(".git") || p.contains("dirlink")));
        let new = list.iter().position(|e| e.path == "out/new.txt").unwrap();
        let old = list.iter().position(|e| e.path == "out/old.txt").unwrap();
        assert!(new < old);
        assert_eq!(list[new].size, 2);
        assert_eq!(list[new].dir, "out");
        assert!(list[new].backed_up);
        assert!(matches!(list_dir(&fx.areas, "tmp"), Err(ServiceError::BadRequest(_))));
    }

    #[test]
    fn scratch_lists_are_marked_not_backed_up_and_outputs_combines_both() {
        let fx = fixture();
        std::fs::write(fx.areas.folder.join("out/doc.md"), "d").unwrap();
        std::fs::write(fx.areas.scratch.join("out/video.mp4"), "vv").unwrap();
        std::fs::write(fx.areas.scratch.join("work/plan.md"), "p").unwrap();
        let so = list_dir(&fx.areas, SCRATCH_OUT).unwrap();
        assert_eq!(so.len(), 1);
        assert_eq!((so[0].path.as_str(), so[0].dir.as_str(), so[0].backed_up), ("scratch-out/video.mp4", "scratch-out", false));
        let work = list_dir(&fx.areas, WORK).unwrap();
        assert_eq!((work[0].path.as_str(), work[0].backed_up), ("work/plan.md", false));
        let all = list_dir(&fx.areas, OUTPUTS).unwrap();
        let mut got: Vec<(&str, bool)> = all.iter().map(|e| (e.path.as_str(), e.backed_up)).collect();
        got.sort();
        assert_eq!(got, vec![("out/doc.md", true), ("scratch-out/video.mp4", false)]);
        assert!(list_dir(&fx.areas, IN).unwrap().is_empty());
    }

    #[test]
    fn list_caps_entries() {
        let fx = fixture();
        for i in 0..(LIST_MAX + 50) {
            std::fs::write(fx.areas.scratch.join(format!("work/f{i}")), "").unwrap();
        }
        assert_eq!(list_dir(&fx.areas, WORK).unwrap().len(), LIST_MAX);
    }

    #[test]
    fn upload_names() {
        assert!(valid_upload_name("report.pdf").is_ok());
        for bad in ["", ".hidden", "a/b", "a\\b", &"x".repeat(201)] {
            assert!(valid_upload_name(bad).is_err(), "{bad}");
        }
        assert!(valid_upload_name(&"x".repeat(200)).is_ok());
    }

    #[test]
    fn names_windows_cannot_hold() {
        for bad in ["a<b", "a>b", "a:b", "a.txt:x", "a\"b", "a|b", "a?", "a*", "a\\b", "a/b", "a\u{1}b", "a.", "a ", "CON", "con.txt", "Prn", "aux.tar.gz", "NUL", "COM1", "lpt9.log"] {
            assert!(windows_name_problem(bad).is_some(), "{bad}");
        }
        for ok in ["report.pdf", "COM0", "COM10", "console.txt", "a & b ^ %PATH%.txt", "\u{e9}t\u{e9}.md", ".hidden"] {
            assert!(windows_name_problem(ok).is_none(), "{ok}");
        }
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type(Path::new("a.HTML")), "text/html; charset=utf-8");
        assert_eq!(content_type(Path::new("a.png")), "image/png");
        assert_eq!(content_type(Path::new("a.md")), "text/markdown; charset=utf-8");
        assert_eq!(content_type(Path::new("a.bin")), "application/octet-stream");
        assert_eq!(content_type(Path::new("noext")), "application/octet-stream");
    }

    #[test]
    fn topic_and_scratch_dirs_are_by_id() {
        let cfg = Config::for_dir(Path::new("/tmp/x"));
        assert_eq!(topic_dir(&cfg, 12), Path::new("/tmp/x/topics/12"));
        assert_eq!(scratch_dir(&cfg, 12), Path::new("/tmp/x/scratch/12"));
    }
}
