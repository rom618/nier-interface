//! What Claude Code on Windows needs in its settings and environment. The settings follow the
//! paths given: a Linux path keeps the Linux form.

use super::tmux;
use crate::engine::{EngineResult, WorkerSpec};
use crate::util::winpath;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Claude Code takes a status line only as a shell string, run by Git Bash or PowerShell. Git Bash eats backslashes, so the program is found on the worker's `PATH`.
pub const STATUS_COMMAND: &str = "nier hook status";

/// Exec form: with `args`, Claude Code starts the program itself, with no shell.
pub fn hook_command(exe: &Path) -> Value {
    json!({"type": "command", "command": exe.to_string_lossy(), "args": ["hook", "permission"], "timeout": 86400})
}

/// The permission hook and the status line command for the program `exe`.
pub fn commands(exe: &Path) -> (Value, String) {
    let path = exe.to_string_lossy();
    if winpath::is_windows(&path) {
        return (hook_command(exe), STATUS_COMMAND.into());
    }
    let quoted = tmux::shell_quote(&path);
    (json!({"type": "command", "command": format!("{quoted} hook permission"), "timeout": 86400}), format!("{quoted} hook status"))
}

/// An absolute path as a permission rule names it: `C:\Users\x` is `//c/Users/x`.
pub fn rule_path(path: &str) -> String {
    format!("/{}", winpath::posix(path))
}

/// The value of `CLAUDE_CODE_PLUGIN_DIRS`.
pub fn plugin_list(dirs: &[PathBuf]) -> String {
    let dirs: Vec<String> = dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
    let separator = if dirs.iter().any(|d| winpath::is_windows(d)) { ";" } else { ":" };
    dirs.join(separator)
}

/// A pattern for `path` with any separators between its parts.
fn any_separators(path: &str) -> String {
    winpath::forward(path).split('/').collect::<Vec<_>>().join("*")
}

/// The deny rules of one Windows secret, in each spelling the file tools, Git Bash and PowerShell may use; `None` for a Linux path.
pub fn windows_deny_rules(secret: &str, home: Option<&Path>) -> Option<Vec<String>> {
    if !winpath::is_windows(secret) {
        return None;
    }
    let (native, forward) = (winpath::backward(secret), winpath::forward(secret));
    let relative = home.and_then(|h| winpath::below(secret, &h.to_string_lossy()));
    let mut rules = vec![format!("Read({})", rule_path(secret))];
    rules.extend([&native, &forward, &winpath::posix(secret)].map(|p| format!("Bash(*{p}*)")));
    if let Some(rel) = &relative {
        rules.extend(["~", "$HOME", "$USERPROFILE"].map(|root| format!("Bash(*{root}/{rel}*)")));
        // Claude Code puts the folder in place of `$HOME` before it compares.
        rules.extend(home.map(|h| format!("Bash(*{}/{rel}*)", winpath::backward(&h.to_string_lossy()))));
    }
    rules.extend([&native, &forward].map(|p| format!("PowerShell(*{p}*)")));
    if let Some(rel) = &relative {
        let back = winpath::backward(rel);
        for root in ["~", "$HOME", "$env:USERPROFILE"] {
            rules.push(format!("PowerShell(*{root}\\{back}*)"));
            rules.push(format!("PowerShell(*{root}/{rel}*)"));
        }
    }
    let loose = any_separators(relative.as_deref().unwrap_or(secret));
    rules.extend(["Bash", "PowerShell"].map(|tool| format!("{tool}(*{loose}*)")));
    Some(rules)
}

/// What a Windows worker gets over the user's own environment; `path` is the user's `PATH`.
pub fn extra_env(exe_dir: &Path, path: &str, warm_dir: &Path) -> Vec<(String, String)> {
    let path = format!("{};{path}", exe_dir.to_string_lossy());
    let runtime = warm_dir.parent().unwrap_or(warm_dir).to_string_lossy().into_owned();
    vec![
        // `nier hook status` is found here, first.
        ("PATH".into(), path.trim_end_matches(';').to_string()),
        // Without it Claude Code draws no `❯` and `─`, which `pane.rs` reads.
        ("TERM".into(), "xterm-256color".into()),
        // Where the keepalive mod looks for its requests.
        ("XDG_RUNTIME_DIR".into(), runtime),
    ]
}

/// A `.cmd` or `.bat` program is run by `cmd`, which cannot be given arguments safely.
pub fn script_refusal(program: &str) -> Option<String> {
    let lower = program.to_ascii_lowercase();
    (lower.ends_with(".cmd") || lower.ends_with(".bat")).then(|| format!("{program} is a cmd script, which Nier cannot run safely; set NIER_CLAUDE_BIN to claude.exe"))
}

/// Before a worker starts: a script is refused and the environment gets what Claude Code needs, from the user's `PATH` of now.
#[cfg(windows)]
pub fn prepare(mut spec: WorkerSpec, claude_bin: &str, nier_exe: &Path) -> EngineResult<WorkerSpec> {
    use crate::engine::EngineError;
    if let Some(why) = script_refusal(claude_bin) {
        return Err(EngineError::Failed(why));
    }
    let user = crate::platform::service::user_environment().map_err(|e| EngineError::Failed(format!("the user's environment: {e}")))?;
    let path = user.iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH")).map(|(_, v)| v.to_string_lossy().into_owned()).unwrap_or_default();
    spec.env.extend(extra_env(nier_exe.parent().unwrap_or(nier_exe), &path, &crate::config::warm_dir()));
    Ok(spec)
}

#[cfg(not(windows))]
pub fn prepare(spec: WorkerSpec, _claude_bin: &str, _nier_exe: &Path) -> EngineResult<WorkerSpec> {
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PermissionJudge;
    use crate::engine::claude_code::adapter::{secret_deny_rules, settings_json};

    const EXE: &str = r"C:\Users\Jo Éva\.cache\nier\bin\nier.exe";

    #[test]
    fn a_windows_program_runs_the_hook_without_a_shell_and_the_status_line_by_its_name() {
        let (hook, status) = commands(Path::new(EXE));
        assert_eq!(hook, json!({"type": "command", "command": EXE, "args": ["hook", "permission"], "timeout": 86400}));
        assert_eq!(status, "nier hook status");
        let (hook, status) = commands(Path::new("/opt/nier bin/nier"));
        assert_eq!(hook, json!({"type": "command", "command": "'/opt/nier bin/nier' hook permission", "timeout": 86400}));
        assert_eq!(status, "'/opt/nier bin/nier' hook status");
    }

    #[test]
    fn a_windows_secret_is_denied_in_every_spelling() {
        // As `home.join(".local/state/nier/client-token")` gives it on Windows: both separators.
        let secret = PathBuf::from(r"C:\Users\Jo\.local/state/nier/client-token");
        let rules = secret_deny_rules(&[secret], Some(Path::new(r"c:\users\jo")));
        assert_eq!(
            rules,
            [
                "Read(//c/Users/Jo/.local/state/nier/client-token)",
                r"Bash(*C:\Users\Jo\.local\state\nier\client-token*)",
                "Bash(*C:/Users/Jo/.local/state/nier/client-token*)",
                "Bash(*/c/Users/Jo/.local/state/nier/client-token*)",
                "Bash(*~/.local/state/nier/client-token*)",
                "Bash(*$HOME/.local/state/nier/client-token*)",
                "Bash(*$USERPROFILE/.local/state/nier/client-token*)",
                r"Bash(*c:\users\jo/.local/state/nier/client-token*)",
                r"PowerShell(*C:\Users\Jo\.local\state\nier\client-token*)",
                "PowerShell(*C:/Users/Jo/.local/state/nier/client-token*)",
                r"PowerShell(*~\.local\state\nier\client-token*)",
                "PowerShell(*~/.local/state/nier/client-token*)",
                r"PowerShell(*$HOME\.local\state\nier\client-token*)",
                "PowerShell(*$HOME/.local/state/nier/client-token*)",
                r"PowerShell(*$env:USERPROFILE\.local\state\nier\client-token*)",
                "PowerShell(*$env:USERPROFILE/.local/state/nier/client-token*)",
                "Bash(*.local*state*nier*client-token*)",
                "PowerShell(*.local*state*nier*client-token*)",
            ]
        );
        let outside = secret_deny_rules(&[PathBuf::from(r"D:\gate")], Some(Path::new(r"C:\Users\Jo")));
        assert_eq!(outside, ["Read(//d/gate)", r"Bash(*D:\gate*)", "Bash(*D:/gate*)", "Bash(*/d/gate*)", r"PowerShell(*D:\gate*)", "PowerShell(*D:/gate*)", "Bash(*D:*gate*)", "PowerShell(*D:*gate*)"]);
    }

    #[test]
    fn a_windows_topic_gets_its_rules_and_plugin_folders_in_the_windows_form() {
        let dirs = [PathBuf::from(r"C:\n\mods\a"), PathBuf::from(r"C:\n\mods\b")];
        let text = settings_json(Path::new(EXE), Path::new(r"C:\Users\Jo\topics\3"), &[], &[], &[], &dirs, PermissionJudge::Nier);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["permissions"]["allow"][0], "Write(//c/Users/Jo/topics/3/handoffs/**)");
        assert_eq!(v["permissions"]["allow"][1], "Edit(//c/Users/Jo/topics/3/handoffs/**)");
        assert_eq!(v["hooks"]["PermissionRequest"][0]["hooks"][0], hook_command(Path::new(EXE)));
        assert_eq!(v["statusLine"], json!({"type": "command", "command": "nier hook status"}));
        assert_eq!(v["env"]["CLAUDE_CODE_PLUGIN_DIRS"], r"C:\n\mods\a;C:\n\mods\b");
        assert_eq!(plugin_list(&[PathBuf::from("/a"), PathBuf::from("/b")]), "/a:/b");
    }

    #[test]
    fn the_worker_environment_puts_nier_first_on_the_path() {
        let env = extra_env(Path::new("/n/bin"), r"C:\Windows;C:\x;", Path::new("/r/run/cache-keepalive-fork"));
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(pairs, [("PATH", r"/n/bin;C:\Windows;C:\x"), ("TERM", "xterm-256color"), ("XDG_RUNTIME_DIR", "/r/run")]);
        assert_eq!(extra_env(Path::new("/n"), "", Path::new("/r/w"))[0].1, "/n");
    }

    #[test]
    fn a_cmd_script_is_not_a_program_to_start() {
        assert!(script_refusal(r"C:\npm\claude.CMD").unwrap().contains("claude.exe"));
        assert!(script_refusal("claude.bat").is_some());
        assert!(script_refusal(r"C:\x\claude.exe").is_none() && script_refusal("claude").is_none());
    }
}
