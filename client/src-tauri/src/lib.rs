use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tauri::Manager;

const DELETED_SUFFIX: &str = " (deleted)";
const SETTLE: Duration = Duration::from_secs(5);

fn token_path() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("nier").join("client-token"));
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join(".local/state/nier/client-token"))
}

fn read_token(path: &std::path::Path) -> Result<String, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let token = raw.trim().to_string();
    if token.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(token)
}

const DEFAULT_HTTP: &str = "127.0.0.1:7340";

fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("nier").join("client.json"));
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".config/nier/client.json"))
}

fn http_from_file(path: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let http = value.get("http")?.as_str()?.trim().to_string();
    (!http.is_empty()).then_some(http)
}

fn resolve_http(env: Option<String>, file: Option<&std::path::Path>) -> String {
    env.map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| file.and_then(http_from_file))
        .unwrap_or_else(|| DEFAULT_HTTP.to_string())
}

#[tauri::command]
fn client_http() -> String {
    resolve_http(std::env::var("NIER_HTTP").ok(), config_path().as_deref())
}

#[tauri::command]
fn client_token() -> Result<String, String> {
    read_token(&token_path()?)
}

fn blur_dispatch(blur: bool) -> String {
    format!("hl.dsp.window.set_prop({{ prop = \"no_blur\", value = \"{}\", window = \"class:^(nier-client)$\" }})", if blur { 0 } else { 1 })
}

#[tauri::command]
fn set_window_blur(blur: bool) -> Result<bool, String> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return Ok(false);
    }
    let out = std::process::Command::new("hyprctl").args(["dispatch", &blur_dispatch(blur)]).output().map_err(|e| format!("hyprctl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !text.trim().starts_with("ok") {
        return Err(format!("hyprctl: {}", text.trim()));
    }
    Ok(true)
}

fn running_exe() -> Result<PathBuf, String> {
    let link = std::fs::read_link("/proc/self/exe").map_err(|e| format!("/proc/self/exe: {e}"))?;
    let text = link.to_string_lossy();
    Ok(PathBuf::from(text.strip_suffix(DELETED_SUFFIX).unwrap_or(&text)))
}

fn installed_bin() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("NIER_CLIENT_BIN").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join(".local/bin/nier-client"))
}

fn installed_newer(running: &Path, running_mtime: SystemTime, installed: &Path, now: SystemTime) -> Result<bool, String> {
    let canon = installed.canonicalize().map_err(|e| format!("cannot read {}: {e}", installed.display()))?;
    if canon != running {
        return Ok(false);
    }
    let mtime = std::fs::metadata(&canon).and_then(|m| m.modified()).map_err(|e| format!("cannot stat {}: {e}", canon.display()))?;
    Ok(mtime > running_mtime && now.duration_since(mtime).is_ok_and(|age| age >= SETTLE))
}

#[tauri::command]
fn client_update() -> Result<bool, String> {
    let running_mtime = std::fs::metadata("/proc/self/exe").and_then(|m| m.modified()).map_err(|e| format!("/proc/self/exe: {e}"))?;
    installed_newer(&running_exe()?, running_mtime, &installed_bin()?, SystemTime::now())
}

#[tauri::command]
fn client_relaunch() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let exe = running_exe()?;
    std::fs::metadata(&exe).map_err(|e| format!("cannot find {}: {e}", exe.display()))?;
    let err = std::process::Command::new(&exe).args(std::env::args_os().skip(1)).exec();
    Err(format!("cannot start {}: {err}", exe.display()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![client_token, client_http, set_window_blur, client_update, client_relaunch])
        .run(tauri::generate_context!())
        .expect("error while running the nier client");
}

#[cfg(test)]
mod tests {
    use super::{blur_dispatch, installed_newer, read_token, resolve_http};
    use std::time::{Duration, SystemTime};

    #[test]
    fn blur_dispatch_names_the_nier_window_and_inverts_no_blur() {
        assert_eq!(blur_dispatch(false), r#"hl.dsp.window.set_prop({ prop = "no_blur", value = "1", window = "class:^(nier-client)$" })"#);
        assert!(blur_dispatch(true).contains(r#"value = "0""#));
    }

    #[test]
    fn reads_and_trims_the_token_file() {
        let dir = std::env::temp_dir().join(format!("nier-token-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("client-token");
        std::fs::write(&file, "abc123\n").unwrap();
        assert_eq!(read_token(&file).unwrap(), "abc123");
        std::fs::write(&file, "  \n").unwrap();
        assert!(read_token(&file).is_err());
        assert!(read_token(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolves_the_backend_address_env_then_file_then_default() {
        let dir = std::env::temp_dir().join(format!("nier-http-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("client.json");
        std::fs::write(&file, r#"{"http": "127.0.0.1:7341"}"#).unwrap();
        assert_eq!(resolve_http(Some("127.0.0.1:7999".into()), Some(&file)), "127.0.0.1:7999");
        assert_eq!(resolve_http(None, Some(&file)), "127.0.0.1:7341");
        assert_eq!(resolve_http(Some("  ".into()), Some(&file)), "127.0.0.1:7341");
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(resolve_http(None, Some(&file)), "127.0.0.1:7340");
        assert_eq!(resolve_http(None, Some(&dir.join("missing"))), "127.0.0.1:7340");
        assert_eq!(resolve_http(None, None), "127.0.0.1:7340");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn installed_client_is_newer_only_for_the_same_path_and_a_settled_later_mtime() {
        let dir = std::env::temp_dir().join(format!("nier-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.canonicalize().unwrap().join("nier-client");
        std::fs::write(&bin, "x").unwrap();
        let mtime = std::fs::metadata(&bin).unwrap().modified().unwrap();
        let later = mtime + Duration::from_secs(60);
        assert!(!installed_newer(&bin, mtime, &bin, later).unwrap(), "same mtime");
        assert!(!installed_newer(&bin, mtime + Duration::from_secs(1), &bin, later).unwrap(), "installed is older");
        assert!(installed_newer(&bin, mtime - Duration::from_secs(10), &bin, later).unwrap(), "installed is newer");
        assert!(!installed_newer(&bin, mtime - Duration::from_secs(10), &bin, mtime + Duration::from_secs(1)).unwrap(), "still being written");
        assert!(!installed_newer(&dir.join("other"), mtime - Duration::from_secs(10), &bin, later).unwrap(), "running from another path");
        assert!(installed_newer(&bin, mtime, &dir.join("missing"), SystemTime::now()).is_err());
        let link = dir.join("link");
        std::os::unix::fs::symlink(&bin, &link).unwrap();
        assert!(installed_newer(&bin, mtime - Duration::from_secs(10), &link, later).unwrap(), "a link resolves to the running path");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
