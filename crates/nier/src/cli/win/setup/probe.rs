//! What setup reads of the machine: processes, the programs Nier uses, and the server's answer.

use super::registry::{self, Registry};
use crate::cli::win::supervisor::env::Env;
use crate::platform::{dirs, proc, service};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};

pub const WEBVIEW_LINK: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";
const WEBVIEW_ID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const TOOL_WAIT: Duration = Duration::from_secs(20);
const HEALTH_WAIT: Duration = Duration::from_secs(5);
const END_WAIT: Duration = Duration::from_secs(10);

/// Both paths in the one form Windows compares: links resolved, case ignored.
fn comparable(path: &Path) -> String {
    dirs::canonical(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().to_lowercase()
}

/// Also when one of the two is written with short names (`RUNNER~1`).
pub fn same_file(a: &Path, b: &Path) -> bool {
    comparable(a) == comparable(b)
}

pub fn is_under(path: &Path, dir: &Path) -> bool {
    Path::new(&comparable(path)).starts_with(comparable(dir))
}

fn image(pid: u32) -> Option<PathBuf> {
    // SAFETY: no pointer is passed; a failure returns null.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` is the size of the buffer; on success it becomes the length of the name.
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) };
    // SAFETY: the handle was opened above and is closed once.
    unsafe { CloseHandle(process) };
    (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buffer[..length as usize])))
}

/// The other processes of this user whose program lies in `dir`.
pub fn processes_under(dir: &Path) -> Vec<(u32, PathBuf)> {
    if !dir.exists() {
        return Vec::new();
    }
    let me = std::process::id();
    proc::list_own().into_iter().filter(|p| p.pid != me).filter_map(|p| Some((p.pid, image(p.pid)?))).filter(|(_, exe)| is_under(exe, dir)).collect()
}

/// Ends them and says which programs they ran.
pub fn end_all_under(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut ended = Vec::new();
    for (pid, exe) in processes_under(dir) {
        let Some(started) = proc::start_time(pid) else { continue };
        if service::end_process(pid, started, END_WAIT)? {
            ended.push(exe);
        }
    }
    Ok(ended)
}

/// The standard output of a program that ends well.
pub async fn output(program: &Path, args: &[&str], path: Option<String>) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let out = tokio::time::timeout(TOOL_WAIT, command.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `NIER_CLAUDE_BIN`, else where the official installer puts it. A `.cmd` shim cannot be used.
pub fn claude(env: &Env, home: &Path) -> Option<PathBuf> {
    let set = env.text("NIER_CLAUDE_BIN").filter(|v| !v.is_empty());
    let path = set.map_or_else(|| home.join(".local").join("bin").join("claude.exe"), PathBuf::from);
    (path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))).then_some(path)
}

/// The command of the MCP server `nier` in the person's Claude Code, `None` when there is none.
pub async fn mcp_command(claude: &Path) -> Option<String> {
    let text = output(claude, &["mcp", "get", "nier"], None).await?;
    Some(text.lines().find_map(|l| l.trim().strip_prefix("Command: ")).unwrap_or_default().to_string())
}

fn on_path(env: &Env, name: &str) -> Option<PathBuf> {
    let path = env.text("PATH")?;
    path.split(dirs::LIST_SEP).filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| p.is_file())
}

pub fn git_bash(env: &Env) -> Option<PathBuf> {
    let set = env.text("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let beside_git = on_path(env, "git.exe").and_then(|git| Some(git.parent()?.parent()?.join("bin").join("bash.exe")));
    let installed = env.text("ProgramFiles").map(|p| Path::new(&p).join("Git").join("bin").join("bash.exe"));
    [set, beside_git, installed].into_iter().flatten().find(|p| p.is_file())
}

/// The version line of the first Python 3 found; the Store's placeholder ends in failure.
pub async fn python(env: &Env) -> Option<String> {
    for (name, args) in [("py.exe", ["-3", "--version"].as_slice()), ("python.exe", &["--version"]), ("python3.exe", &["--version"])] {
        let Some(program) = on_path(env, name) else { continue };
        if let Some(line) = output(&program, args, None).await.filter(|v| v.starts_with("Python 3")) {
            return Some(line);
        }
    }
    None
}

pub fn webview_version(registry: &Registry) -> Option<String> {
    let machine = registry::machine(&format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW_ID}"), "pv");
    let user = registry.text(&format!(r"Software\Microsoft\EdgeUpdate\Clients\{WEBVIEW_ID}"), "pv");
    [machine, user].into_iter().filter_map(|v| v.ok().flatten()).find(|v| !v.is_empty() && v != "0.0.0.0")
}

/// The body of `/api/health` when it answers with success.
pub async fn health(address: &str) -> Option<serde_json::Value> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder().timeout(HEALTH_WAIT).no_proxy().build().ok()?;
    let answer = client.get(format!("http://{address}/api/health")).send().await.ok()?.error_for_status().ok()?;
    answer.json().await.ok()
}
