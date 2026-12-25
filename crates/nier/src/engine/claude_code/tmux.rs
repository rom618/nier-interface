use crate::util::sync::lock;
use async_trait::async_trait;
use std::sync::Mutex;
use tokio::io::AsyncWriteExt;

#[derive(Clone, Debug, Default)]
pub struct TmuxOutput {
    pub success: bool,
    pub stdout: String,
}

#[async_trait]
pub trait TmuxRunner: Send + Sync {
    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> std::io::Result<TmuxOutput>;
}

pub struct RealTmux;

#[cfg(unix)]
pub fn runner() -> std::sync::Arc<dyn TmuxRunner> {
    std::sync::Arc::new(RealTmux)
}

#[cfg(windows)]
pub fn runner() -> std::sync::Arc<dyn TmuxRunner> {
    use super::termhost::{pipe::PipeLink, runner::HostRunner};
    std::sync::Arc::new(HostRunner::new(PipeLink::default()))
}

pub const SERVER: &str = "nier";

pub fn server_args(args: Vec<String>) -> Vec<String> {
    let mut all = vec!["-L".to_string(), SERVER.to_string()];
    all.extend(args);
    all
}

#[async_trait]
impl TmuxRunner for RealTmux {
    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> std::io::Result<TmuxOutput> {
        let mut cmd = tokio::process::Command::new("tmux");
        cmd.args(server_args(args)).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        cmd.stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() });
        let mut child = cmd.spawn()?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(&data).await?;
            drop(pipe);
        }
        let out = child.wait_with_output().await?;
        Ok(TmuxOutput { success: out.status.success(), stdout: String::from_utf8_lossy(&out.stdout).into_owned() })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

#[derive(Default)]
pub struct FakeTmux {
    pub calls: Mutex<Vec<Call>>,
    sessions: Mutex<Vec<String>>,
    pane: Mutex<String>,
}

impl FakeTmux {
    pub fn calls(&self) -> Vec<Call> {
        lock(&self.calls).clone()
    }

    pub fn sessions(&self) -> Vec<String> {
        lock(&self.sessions).clone()
    }

    pub fn add_session(&self, name: &str) {
        lock(&self.sessions).push(name.to_string());
    }

    pub fn set_pane(&self, text: &str) {
        *lock(&self.pane) = text.to_string();
    }
}

fn target_name(args: &[String]) -> Option<String> {
    let pos = args.iter().position(|a| a == "-t")?;
    args.get(pos + 1).map(|t| t.trim_start_matches('=').trim_end_matches(':').to_string())
}

#[async_trait]
impl TmuxRunner for FakeTmux {
    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> std::io::Result<TmuxOutput> {
        lock(&self.calls).push(Call { args: args.clone(), stdin: stdin.map(|s| String::from_utf8_lossy(&s).into_owned()) });
        let mut sessions = lock(&self.sessions);
        let mut out = TmuxOutput { success: true, stdout: String::new() };
        match args.first().map(String::as_str) {
            Some("new-session") => {
                if let Some(pos) = args.iter().position(|a| a == "-s") {
                    sessions.push(args[pos + 1].clone());
                }
            }
            Some("has-session") => out.success = target_name(&args).is_some_and(|n| sessions.contains(&n)),
            Some("kill-session") => {
                let name = target_name(&args);
                out.success = name.as_ref().is_some_and(|n| sessions.contains(n));
                sessions.retain(|s| Some(s) != name.as_ref());
            }
            Some("list-sessions") => out.stdout = sessions.iter().map(|s| format!("{s}\n")).collect(),
            Some("capture-pane") => out.stdout = lock(&self.pane).clone(),
            _ => {}
        }
        Ok(out)
    }
}

pub fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn exact(name: &str) -> String {
    format!("={name}:")
}

pub fn new_session(name: &str, cwd: &str, env: &[(String, String)], command: &[String]) -> Vec<String> {
    let mut args: Vec<String> = ["new-session", "-d", "-s", name, "-x", "200", "-y", "50", "-c", cwd].iter().map(|s| s.to_string()).collect();
    for (k, v) in env {
        args.push("-e".into());
        args.push(format!("{k}={v}"));
    }
    args.push(command.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" "));
    args
}

pub fn load_buffer(buffer: &str) -> Vec<String> {
    ["load-buffer", "-b", buffer, "-"].iter().map(|s| s.to_string()).collect()
}

pub fn paste_buffer(buffer: &str, name: &str) -> Vec<String> {
    vec!["paste-buffer".into(), "-p".into(), "-d".into(), "-b".into(), buffer.into(), "-t".into(), exact(name)]
}

/// tmux reads an argument that ends in `;` as a command separator and drops it; `\;` comes back as `;`.
pub fn type_literal(name: &str, text: &str) -> Vec<String> {
    let text = match text.strip_suffix(';') {
        Some(head) => format!("{head}\\;"),
        None => text.to_string(),
    };
    vec!["send-keys".into(), "-t".into(), exact(name), "-l".into(), "--".into(), text]
}

pub fn press(name: &str, key: &str) -> Vec<String> {
    vec!["send-keys".into(), "-t".into(), exact(name), key.into()]
}

pub fn press_times(name: &str, key: &str, times: u16) -> Vec<String> {
    let mut args = vec!["send-keys".to_string(), "-t".into(), exact(name)];
    args.extend((0..times).map(|_| key.to_string()));
    args
}

pub fn capture(name: &str) -> Vec<String> {
    vec!["capture-pane".into(), "-p".into(), "-t".into(), exact(name)]
}

pub fn capture_history(name: &str, lines: u32) -> Vec<String> {
    vec!["capture-pane".into(), "-p".into(), "-S".into(), format!("-{lines}"), "-t".into(), exact(name)]
}

pub fn has_session(name: &str) -> Vec<String> {
    vec!["has-session".into(), "-t".into(), exact(name)]
}

pub fn kill_session(name: &str) -> Vec<String> {
    vec!["kill-session".into(), "-t".into(), exact(name)]
}

pub fn list_sessions() -> Vec<String> {
    vec!["list-sessions".into(), "-F".into(), "#{session_name}".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_real_call_goes_to_the_private_nier_server() {
        assert_eq!(server_args(list_sessions()), ["-L", "nier", "list-sessions", "-F", "#{session_name}"]);
        assert_eq!(server_args(kill_session("nier-1"))[..3], ["-L", "nier", "kill-session"]);
    }

    #[test]
    fn a_capture_with_history_reaches_back_into_the_scrollback() {
        assert_eq!(capture_history("nier-1", 500), ["capture-pane", "-p", "-S", "-500", "-t", "=nier-1:"]);
    }

    #[test]
    fn quoting_handles_spaces_and_quotes() {
        assert_eq!(shell_quote("plain-1.2/x"), "plain-1.2/x");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn new_session_carries_env_and_quoted_command() {
        let args = new_session("nier-1", "/w d", &[("A".into(), "b c".into())], &["claude".into(), "--model".into(), "so net".into()]);
        assert_eq!(&args[..4], ["new-session", "-d", "-s", "nier-1"]);
        assert!(args.windows(2).any(|w| w == ["-e", "A=b c"]));
        assert_eq!(args.last().unwrap(), "claude --model 'so net'");
        assert!(args.windows(2).any(|w| w == ["-c", "/w d"]));
    }

    #[test]
    fn paste_is_bracketed_and_targets_exact_session() {
        assert_eq!(paste_buffer("b", "nier-1"), ["paste-buffer", "-p", "-d", "-b", "b", "-t", "=nier-1:"]);
        assert_eq!(press("nier-1", "Enter"), ["send-keys", "-t", "=nier-1:", "Enter"]);
        assert_eq!(press_times("nier-1", "C-u", 3), ["send-keys", "-t", "=nier-1:", "C-u", "C-u", "C-u"]);
    }

    #[test]
    fn typed_text_is_literal_even_when_it_starts_with_a_dash() {
        assert_eq!(type_literal("nier-1", "- item"), ["send-keys", "-t", "=nier-1:", "-l", "--", "- item"]);
    }

    #[test]
    fn a_trailing_semicolon_is_escaped_so_tmux_keeps_it() {
        let arg = |t: &str| type_literal("nier-1", t).pop().unwrap();
        assert_eq!(arg("a;"), "a\\;");
        assert_eq!(arg("a;;"), "a;\\;");
        assert_eq!(arg("a\\;"), "a\\\\;");
        assert_eq!(arg("a;b"), "a;b");
        assert_eq!(arg(";"), "\\;");
    }
}
