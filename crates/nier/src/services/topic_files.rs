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

pub const LAYOUT: [&str; 6] = [IN, OUT, WORK, TMP, PENDING, HANDOFFS];
pub const LISTABLE: [&str; 4] = [IN, OUT, WORK, PENDING];

const LIST_DEPTH: usize = 3;
const LIST_MAX: usize = 2000;
const NAME_MAX: usize = 200;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub dir: String,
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

pub fn ensure_layout(dir: &Path) -> std::io::Result<()> {
    for name in LAYOUT {
        std::fs::create_dir_all(dir.join(name))?;
    }
    Ok(())
}

pub fn resolve(folder: &Path, rel: &str) -> ServiceResult<PathBuf> {
    let bad = || ServiceError::BadRequest("path must stay inside the topic folder and not be hidden".into());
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
    let joined = folder.join(rel);
    let root = folder.canonicalize().map_err(|_| ServiceError::NotFound)?;
    let real = joined.canonicalize().map_err(|_| ServiceError::NotFound)?;
    if !real.starts_with(&root) {
        return Err(bad());
    }
    Ok(real)
}

pub fn valid_upload_name(name: &str) -> ServiceResult<()> {
    if name.is_empty() || name.chars().count() > NAME_MAX || name.starts_with('.') || name.contains(['/', '\\', '\0']) {
        return Err(ServiceError::BadRequest("name must be 1 to 200 characters, no slash, not starting with a dot".into()));
    }
    Ok(())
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

fn walk(base: &Path, dir: &Path, depth: usize, top: &str, out: &mut Vec<FileEntry>) {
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
                walk(base, &path, depth + 1, top, out);
            }
        } else if meta.is_file() {
            let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().into_owned();
            out.push(FileEntry { path: rel, size: meta.len() as i64, mtime: mtime_ms(&meta), dir: top.to_string() });
        }
    }
}

pub fn list_dir(folder: &Path, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    if !LISTABLE.contains(&dir) {
        return Err(ServiceError::BadRequest(format!("dir must be one of {}", LISTABLE.join(", "))));
    }
    let mut out = Vec::new();
    let root = folder.join(dir);
    if root.is_dir() && !root.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        walk(folder, &root, 1, dir, &mut out);
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.path.cmp(&b.path)));
    Ok(out)
}

async fn folder_of(state: &AppState, id: i64) -> ServiceResult<PathBuf> {
    let topic = q::get_topic(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    Ok(PathBuf::from(topic.folder))
}

pub async fn list(state: &AppState, topic_id: i64, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    let folder = folder_of(state, topic_id).await?;
    list_dir(&folder, dir)
}

pub async fn read_raw(state: &AppState, topic_id: i64, rel: &str) -> ServiceResult<RawFile> {
    let folder = folder_of(state, topic_id).await?;
    let path = resolve(&folder, rel)?;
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
    let folder = folder_of(state, topic_id).await?;
    tokio::fs::create_dir_all(folder.join(IN)).await.map_err(|e| ServiceError::Internal(format!("create in/: {e}")))?;
    let dir = resolve(&folder, IN)?;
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

pub fn display_available() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

pub async fn open_on_host(state: &AppState, topic_id: i64, rel: &str) -> ServiceResult<()> {
    let folder = folder_of(state, topic_id).await?;
    let path = resolve(&folder, rel)?;
    if !display_available() {
        return Err(ServiceError::Conflict("no display on this host".into()));
    }
    spawn_opener(&path).map_err(|e| ServiceError::Internal(format!("xdg-open: {e}")))
}

fn spawn_opener(path: &Path) -> std::io::Result<()> {
    let mut child = tokio::process::Command::new("xdg-open").arg(path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        ensure_layout(dir.path()).unwrap();
        dir
    }

    #[test]
    fn layout_creates_every_dir_and_is_idempotent() {
        let dir = fixture();
        ensure_layout(dir.path()).unwrap();
        for name in LAYOUT {
            assert!(dir.path().join(name).is_dir(), "{name}");
        }
    }

    #[test]
    fn resolve_rejects_escapes_and_hidden() {
        let dir = fixture();
        std::fs::write(dir.path().join("out/a.txt"), "x").unwrap();
        std::fs::write(dir.path().join(".secret"), "x").unwrap();
        assert!(resolve(dir.path(), "out/a.txt").is_ok());
        for bad in ["", "../x", "out/../../x", "/etc/passwd", ".secret", ".claude/settings.json", "out/\0"] {
            assert!(matches!(resolve(dir.path(), bad), Err(ServiceError::BadRequest(_))), "{bad}");
        }
        assert!(matches!(resolve(dir.path(), "out/missing"), Err(ServiceError::NotFound)));
    }

    #[test]
    fn resolve_rejects_symlink_leaving_the_topic() {
        let dir = fixture();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x"), "secret").unwrap();
        std::os::unix::fs::symlink(outside.path().join("x"), dir.path().join("out/link")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("out/dirlink")).unwrap();
        assert!(matches!(resolve(dir.path(), "out/link"), Err(ServiceError::BadRequest(_))));
        assert!(matches!(resolve(dir.path(), "out/dirlink/x"), Err(ServiceError::BadRequest(_))));
        std::fs::write(dir.path().join("work/real"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("work/real"), dir.path().join("out/inside")).unwrap();
        assert!(resolve(dir.path(), "out/inside").is_ok());
    }

    #[test]
    fn list_skips_hidden_symlinks_and_depth_and_sorts_newest_first() {
        let dir = fixture();
        let out = dir.path().join("out");
        std::fs::write(out.join("old.txt"), "o").unwrap();
        std::fs::File::options().write(true).open(out.join("old.txt")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100)).unwrap();
        std::fs::write(out.join("new.txt"), "nn").unwrap();
        std::fs::write(out.join(".hidden"), "h").unwrap();
        std::fs::create_dir_all(out.join(".git")).unwrap();
        std::fs::write(out.join(".git/x"), "h").unwrap();
        std::fs::create_dir_all(out.join("a/b/c")).unwrap();
        std::fs::write(out.join("a/b/ok.txt"), "x").unwrap();
        std::fs::write(out.join("a/b/c/too-deep.txt"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("in"), out.join("dirlink")).unwrap();
        let list = list_dir(dir.path(), OUT).unwrap();
        let paths: Vec<&str> = list.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.contains(&"out/a/b/ok.txt") && !paths.iter().any(|p| p.contains("too-deep") || p.contains(".hidden") || p.contains(".git") || p.contains("dirlink")));
        let new = list.iter().position(|e| e.path == "out/new.txt").unwrap();
        let old = list.iter().position(|e| e.path == "out/old.txt").unwrap();
        assert!(new < old);
        assert_eq!(list[new].size, 2);
        assert_eq!(list[new].dir, "out");
        assert!(matches!(list_dir(dir.path(), "tmp"), Err(ServiceError::BadRequest(_))));
    }

    #[test]
    fn list_caps_entries() {
        let dir = fixture();
        for i in 0..(LIST_MAX + 50) {
            std::fs::write(dir.path().join(format!("work/f{i}")), "").unwrap();
        }
        assert_eq!(list_dir(dir.path(), WORK).unwrap().len(), LIST_MAX);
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
    fn content_types() {
        assert_eq!(content_type(Path::new("a.HTML")), "text/html; charset=utf-8");
        assert_eq!(content_type(Path::new("a.png")), "image/png");
        assert_eq!(content_type(Path::new("a.md")), "text/markdown; charset=utf-8");
        assert_eq!(content_type(Path::new("a.bin")), "application/octet-stream");
        assert_eq!(content_type(Path::new("noext")), "application/octet-stream");
    }

    #[test]
    fn topic_dir_is_by_id() {
        let cfg = Config::for_dir(Path::new("/tmp/x"));
        assert_eq!(topic_dir(&cfg, 12), Path::new("/tmp/x/topics/12"));
    }
}
