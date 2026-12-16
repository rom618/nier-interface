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

const OWN_CLASS: &str = "nier-client";
const QUIET_FOR: Duration = Duration::from_millis(3000);
const QUIET_POLL: Duration = Duration::from_millis(100);

fn external_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn other_windows(clients_json: &str, own_class: &str) -> Vec<String> {
    let Ok(serde_json::Value::Array(clients)) = serde_json::from_str::<serde_json::Value>(clients_json) else {
        return Vec::new();
    };
    clients
        .iter()
        .filter(|c| c.get("class").and_then(|v| v.as_str()) != Some(own_class))
        .filter_map(|c| c.get("address").and_then(|v| v.as_str()))
        .filter(|a| a.starts_with("0x") && a[2..].chars().all(|ch| ch.is_ascii_hexdigit()))
        .map(str::to_string)
        .collect()
}

fn activate_dispatch(address: &str, quiet: bool) -> String {
    format!(
        "hl.dsp.window.set_prop({{ prop = \"focus_on_activate\", value = \"{}\", window = \"address:{address}\" }})",
        if quiet { "0" } else { "unset" }
    )
}

fn focus_own_dispatch() -> String {
    format!("hl.dsp.focus({{ window = \"class:^({OWN_CLASS})$\" }})")
}

fn active_class(active_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(active_json).ok()?;
    value.get("class")?.as_str().map(str::to_string)
}

fn hyprctl(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("hyprctl").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[tauri::command]
fn open_url_background(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !external_url(&url) {
        return Err(format!("not a web or mail link: {url}"));
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string());
    }
    let others = other_windows(&hyprctl(&["clients", "-j"]).unwrap_or_default(), OWN_CLASS);
    for address in &others {
        let _ = hyprctl(&["dispatch", &activate_dispatch(address, true)]);
    }
    let opened = app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string());
    std::thread::spawn(move || {
        let until = std::time::Instant::now() + QUIET_FOR;
        while std::time::Instant::now() < until {
            std::thread::sleep(QUIET_POLL);
            let active = hyprctl(&["activewindow", "-j"]).and_then(|j| active_class(&j));
            if active.is_some_and(|c| c != OWN_CLASS) {
                let _ = hyprctl(&["dispatch", &focus_own_dispatch()]);
                std::thread::sleep(until.saturating_duration_since(std::time::Instant::now()));
                break;
            }
        }
        for address in &others {
            let _ = hyprctl(&["dispatch", &activate_dispatch(address, false)]);
        }
    });
    opened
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

static STARTED: std::sync::OnceLock<SystemTime> = std::sync::OnceLock::new();

fn installed_newer(running: &Path, running_file: (u64, u64), started: SystemTime, installed: &Path, now: SystemTime) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let canon = installed.canonicalize().map_err(|e| format!("cannot read {}: {e}", installed.display()))?;
    if canon != running {
        return Ok(false);
    }
    let meta = std::fs::metadata(&canon).map_err(|e| format!("cannot stat {}: {e}", canon.display()))?;
    let mtime = meta.modified().map_err(|e| format!("cannot stat {}: {e}", canon.display()))?;
    let changed = (meta.dev(), meta.ino()) != running_file || mtime > started;
    Ok(changed && now.duration_since(mtime).is_ok_and(|age| age >= SETTLE))
}

#[tauri::command]
fn client_update() -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let running = std::fs::metadata("/proc/self/exe").map_err(|e| format!("/proc/self/exe: {e}"))?;
    let started = *STARTED.get_or_init(SystemTime::now);
    installed_newer(&running_exe()?, (running.dev(), running.ino()), started, &installed_bin()?, SystemTime::now())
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
    STARTED.get_or_init(SystemTime::now);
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
        .invoke_handler(tauri::generate_handler![client_token, client_http, set_window_blur, client_update, client_relaunch, open_url_background])
        .run(tauri::generate_context!())
        .expect("error while running the nier client");
}

#[cfg(test)]
mod tests {
    use super::{activate_dispatch, active_class, blur_dispatch, external_url, focus_own_dispatch, installed_newer, other_windows, read_token, resolve_http};

    #[test]
    fn background_open_accepts_only_web_and_mail_links() {
        assert!(external_url("https://example.org/x"));
        assert!(external_url("HTTP://example.org"));
        assert!(external_url("mailto:a@b.c"));
        assert!(!external_url("file:///etc/passwd"));
        assert!(!external_url("javascript:alert(1)"));
    }

    #[test]
    fn background_open_quiets_every_window_but_nier_and_skips_odd_addresses() {
        let json = r#"[{"class":"nier-client","address":"0xaa"},{"class":"firefox","address":"0x1F"},{"class":"x","address":"0x1\"; evil"},{"class":"y"}]"#;
        assert_eq!(other_windows(json, "nier-client"), vec!["0x1F".to_string()]);
        assert!(other_windows("not json", "nier-client").is_empty());
    }

    #[test]
    fn background_open_dispatches_set_and_restore_focus_on_activate() {
        assert_eq!(activate_dispatch("0x1f", true), r#"hl.dsp.window.set_prop({ prop = "focus_on_activate", value = "0", window = "address:0x1f" })"#);
        assert_eq!(activate_dispatch("0x1f", false), r#"hl.dsp.window.set_prop({ prop = "focus_on_activate", value = "unset", window = "address:0x1f" })"#);
        assert_eq!(focus_own_dispatch(), r#"hl.dsp.focus({ window = "class:^(nier-client)$" })"#);
    }

    #[test]
    fn background_open_reads_the_active_window_class() {
        assert_eq!(active_class(r#"{"class":"firefox","address":"0x1"}"#).as_deref(), Some("firefox"));
        assert_eq!(active_class("{}"), None);
    }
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
    fn installed_client_is_newer_when_replaced_or_rewritten_after_start_and_settled() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("nier-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.canonicalize().unwrap().join("nier-client");
        std::fs::write(&bin, "x").unwrap();
        let meta = std::fs::metadata(&bin).unwrap();
        let running = (meta.dev(), meta.ino());
        let mtime = meta.modified().unwrap();
        let started = mtime + Duration::from_secs(1);
        let later = mtime + Duration::from_secs(60);
        assert!(!installed_newer(&bin, running, started, &bin, later).unwrap(), "the file it started from");
        assert!(installed_newer(&bin, running, mtime - Duration::from_secs(1), &bin, later).unwrap(), "rewritten in place after the start");
        assert!(!installed_newer(&bin, running, mtime - Duration::from_secs(1), &bin, mtime + Duration::from_secs(1)).unwrap(), "rewritten in place, still being written");
        let tmp = dir.join("nier-client.tmp");
        std::fs::write(&tmp, "y").unwrap();
        std::fs::rename(&tmp, &bin).unwrap();
        let fresh = std::fs::metadata(&bin).unwrap().modified().unwrap();
        let far = fresh + Duration::from_secs(3600);
        assert!(installed_newer(&bin, running, far, &bin, fresh + Duration::from_secs(60)).unwrap(), "another file replaced it, whatever its mtime");
        assert!(!installed_newer(&bin, running, far, &bin, fresh + Duration::from_secs(1)).unwrap(), "still being written");
        assert!(!installed_newer(&dir.join("other"), running, started, &bin, fresh + Duration::from_secs(60)).unwrap(), "running from another path");
        assert!(installed_newer(&bin, running, started, &dir.join("missing"), SystemTime::now()).is_err());
        let link = dir.join("link");
        std::os::unix::fs::symlink(&bin, &link).unwrap();
        assert!(installed_newer(&bin, running, far, &link, fresh + Duration::from_secs(60)).unwrap(), "a link resolves to the running path");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
