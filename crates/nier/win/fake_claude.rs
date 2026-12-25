//! Stands for `claude.exe` in the end-to-end run on Windows: it takes the command line Nier gives, draws the input box
//! the server reads, writes the transcript lines, and runs the permission hook, the status line and the MCP server as
//! its settings files declare them. A message that starts with `fake:` asks it to do one of those things.

#[cfg(not(windows))]
fn main() {
    eprintln!("fake-claude: Windows only, the Linux tests use scripts");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    std::process::exit(claude::main());
}

#[cfg(windows)]
mod claude {
    use nier::engine::claude_code::adapter::new_session_uuid;
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use time::OffsetDateTime;
    use windows_sys::Win32::System::Console::{
        ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    /// The version Nier's forms were recorded on: a newer one makes Nier ask the person to check them.
    const VERSION: &str = "2.1.358 (Claude Code)";
    const MODEL_ID: &str = "claude-fake-1";
    const MODEL_NAME: &str = "Fake Claude";
    const WIDTH: usize = 180;
    const BOX_ROWS: usize = 30;
    const RULE: usize = 190;
    const PASTE_OPEN: &[u8] = b"\x1b[200~";
    const PASTE_CLOSE: &[u8] = b"\x1b[201~";

    fn home() -> PathBuf {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default())
    }

    fn config_dir() -> PathBuf {
        std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home().join(".claude"), PathBuf::from)
    }

    fn append(path: &Path, line: &str) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(format!("{line}\n").as_bytes())
    }

    /// What the run did, for the end-to-end script to read.
    fn log(mut entry: Value) {
        entry["pid"] = json!(std::process::id());
        if let Err(e) = append(&config_dir().join("fake-claude.log"), &entry.to_string()) {
            eprintln!("fake-claude: log: {e}");
        }
    }

    fn timestamp() -> String {
        let t = OffsetDateTime::now_utc();
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", t.year(), u8::from(t.month()), t.day(), t.hour(), t.minute(), t.second(), t.millisecond())
    }

    fn head(text: &str, most: usize) -> String {
        text.lines().next().unwrap_or("").chars().take(most).collect()
    }

    #[derive(Default)]
    struct Options {
        settings: Option<PathBuf>,
        mcp: Option<PathBuf>,
        session: Option<String>,
        resume: Option<String>,
        fork: bool,
        effort: String,
    }

    impl Options {
        fn parse(args: &[String]) -> Result<Self, String> {
            let mut options = Self::default();
            let mut words = args.iter();
            while let Some(word) = words.next() {
                let mut value = || words.next().cloned().ok_or_else(|| format!("error: option '{word}' argument missing"));
                match word.as_str() {
                    "--settings" => options.settings = Some(value()?.into()),
                    "--mcp-config" => options.mcp = Some(value()?.into()),
                    "--session-id" => options.session = Some(value()?),
                    "--resume" => options.resume = Some(value()?),
                    "--effort" => options.effort = value()?,
                    "--model" | "--permission-mode" | "--append-system-prompt" | "--add-dir" | "--tools" => drop(value()?),
                    "--fork-session" => options.fork = true,
                    "--strict-mcp-config" | "--disable-slash-commands" => {}
                    other => return Err(format!("error: unknown option '{other}'")),
                }
            }
            Ok(options)
        }
    }

    /// Git Bash as found from `PATH`: without it Claude Code runs shell commands with PowerShell.
    fn git_bash() -> Option<PathBuf> {
        if let Some(set) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH") {
            return Some(set.into());
        }
        let path = std::env::var_os("PATH")?;
        let git = std::env::split_paths(&path).find(|dir| dir.join("git.exe").is_file())?;
        git.ancestors().skip(1).take(2).map(|up| up.join("bin").join("bash.exe")).find(|p| p.is_file())
    }

    struct Ran {
        how: &'static str,
        code: Option<i32>,
        stdout: String,
        stderr: String,
    }

    /// One command of the settings file: with `args` the program itself, else a line for the shell.
    fn run_declared(entry: &Value, settings: &Value, stdin: &str) -> Ran {
        let line = entry["command"].as_str().unwrap_or_default();
        let (how, mut command) = match entry["args"].as_array() {
            Some(args) => {
                let mut command = Command::new(line);
                command.args(args.iter().filter_map(Value::as_str));
                ("exec", command)
            }
            None => match git_bash() {
                Some(bash) => {
                    let mut command = Command::new(bash);
                    command.args(["-c", line]);
                    ("bash", command)
                }
                None => {
                    let mut command = Command::new("powershell.exe");
                    command.args(["-NoProfile", "-NonInteractive", "-Command", line]);
                    ("powershell", command)
                }
            },
        };
        for (name, value) in settings["env"].as_object().into_iter().flatten() {
            command.env(name, value.as_str().unwrap_or_default());
        }
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let done = command.spawn().and_then(|mut child| {
            if let Some(mut input) = child.stdin.take() {
                input.write_all(stdin.as_bytes())?;
            }
            child.wait_with_output()
        });
        // A shell can change the console's modes.
        raw_console();
        match done {
            Ok(out) => Ran { how, code: out.status.code(), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned() },
            Err(e) => Ran { how, code: None, stdout: String::new(), stderr: format!("cannot run {line}: {e}") },
        }
    }

    fn raw_console() {
        // SAFETY: the standard handles of a console program; a failure leaves the mode as it was.
        unsafe {
            SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), ENABLE_VIRTUAL_TERMINAL_INPUT);
            SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }

    fn show(text: &str) {
        let mut out = std::io::stdout().lock();
        if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
            eprintln!("fake-claude: screen: {e}");
        }
    }

    /// A message the person submitted: the text, and what the transcript stores for it.
    struct Message {
        text: String,
        stored: String,
    }

    #[derive(Default)]
    struct Input {
        text: Vec<u8>,
        pending: Vec<u8>,
        pasting: bool,
        pasted: Vec<u8>,
        pastes: u32,
        /// The box as it shows: a large paste is one placeholder line.
        shown: Vec<u8>,
    }

    impl Input {
        fn add(&mut self, bytes: &[u8]) {
            self.text.extend_from_slice(bytes);
            self.shown.extend_from_slice(bytes);
        }

        fn end_paste(&mut self) {
            let pasted = String::from_utf8_lossy(&std::mem::take(&mut self.pasted)).replace("\r\n", "\n").replace('\r', "\n");
            self.pasting = false;
            self.pastes += 1;
            let lines = pasted.lines().count();
            if lines > 3 || pasted.chars().count() > 800 {
                // Claude Code keeps a large paste as a block of its own (docs, "Paste large content").
                let n = self.pastes;
                self.text.extend_from_slice(format!("\n\n<pasted_content id=\"{n}\">\n{pasted}\n</pasted_content id=\"{n}\">\n").as_bytes());
                self.shown.extend_from_slice(format!("[Pasted text #{n} +{} lines]", lines.saturating_sub(1)).as_bytes());
            } else {
                self.add(pasted.as_bytes());
            }
        }

        fn submit(&mut self) -> Option<Message> {
            let stored = String::from_utf8_lossy(&std::mem::take(&mut self.text)).into_owned();
            self.shown.clear();
            let text = nier::engine::claude_code::transcript::unwrap_pasted(&stored);
            (!text.is_empty()).then_some(Message { text, stored })
        }

        fn erase(&mut self) {
            while self.text.pop().is_some_and(|b| b & 0xC0 == 0x80) {}
            while self.shown.pop().is_some_and(|b| b & 0xC0 == 0x80) {}
        }

        /// One step through what was read; false when more bytes are needed.
        fn step(&mut self, sent: &mut Vec<Message>) -> bool {
            if self.pending.is_empty() {
                return false;
            }
            if self.pasting {
                if let Some(end) = self.pending.windows(PASTE_CLOSE.len()).position(|w| w == PASTE_CLOSE) {
                    let body: Vec<u8> = self.pending.drain(..end + PASTE_CLOSE.len()).take(end).collect();
                    self.pasted.extend(body);
                    self.end_paste();
                    return true;
                }
                let keep = self.pending.len().saturating_sub(PASTE_CLOSE.len() - 1);
                self.pasted.extend(self.pending.drain(..keep));
                return false;
            }
            let byte = self.pending[0];
            if byte == 0x1b {
                if self.pending.starts_with(PASTE_OPEN) {
                    self.pending.drain(..PASTE_OPEN.len());
                    self.pasting = true;
                } else if self.pending.len() > 1 && PASTE_OPEN.starts_with(&self.pending) {
                    return false;
                } else if self.pending.get(1) == Some(&b'[') {
                    let end = self.pending.iter().skip(2).position(|b| (0x40..=0x7e).contains(b)).map_or(self.pending.len(), |i| i + 3);
                    self.pending.drain(..end);
                } else {
                    self.pending.remove(0);
                }
                return true;
            }
            self.pending.remove(0);
            match byte {
                b'\r' => sent.extend(self.submit()),
                b'\n' => self.add(b"\n"),
                0x15 => {
                    self.text.clear();
                    self.shown.clear();
                }
                0x08 | 0x7f => self.erase(),
                b if b < 0x20 && b != b'\t' => {}
                b => self.add(&[b]),
            }
            true
        }

        fn read(&mut self, chunk: &[u8]) -> Vec<Message> {
            self.pending.extend_from_slice(chunk);
            let mut sent = Vec::new();
            while self.step(&mut sent) {}
            sent
        }
    }

    fn wrapped(text: &str) -> Vec<String> {
        text.split('\n')
            .flat_map(|line| {
                let chars: Vec<char> = line.chars().collect();
                if chars.is_empty() { vec![String::new()] } else { chars.chunks(WIDTH).map(|c| c.iter().collect()).collect() }
            })
            .collect()
    }

    struct Session {
        options: Options,
        id: String,
        cwd: PathBuf,
        transcript: PathBuf,
        settings: Value,
        last: String,
        input: Input,
    }

    impl Session {
        fn open(options: Options) -> Result<Self, String> {
            let cwd = std::env::current_dir().map_err(|e| format!("no working folder: {e}"))?;
            // Claude Code's folder for a project: every character but letters and digits becomes a dash.
            let project: String = cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            let dir = config_dir().join("projects").join(project);
            let file = |id: &str| dir.join(format!("{id}.jsonl"));
            let fresh = || options.session.clone().unwrap_or_else(new_session_uuid);
            let id = match &options.resume {
                Some(resumed) => {
                    let from = file(resumed);
                    if !from.is_file() {
                        return Err(format!("No conversation found with session ID: {resumed}"));
                    }
                    if options.fork {
                        let id = fresh();
                        std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(&from, file(&id))).map_err(|e| format!("cannot fork: {e}"))?;
                        id
                    } else {
                        resumed.clone()
                    }
                }
                None => fresh(),
            };
            let settings = match &options.settings {
                Some(path) => std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).map_err(|e| format!("settings {}: {e}", path.display()))?,
                None => json!({}),
            };
            let transcript = file(&id);
            Ok(Self { options, id, cwd, transcript, settings, last: String::new(), input: Input::default() })
        }

        /// Claude Code asks before it works in a folder that neither it nor a parent of it was trusted in.
        fn trusted(&self) -> bool {
            let file = if std::env::var_os("CLAUDE_CONFIG_DIR").is_some() { config_dir().join(".claude.json") } else { home().join(".claude.json") };
            let Ok(text) = std::fs::read_to_string(file) else { return false };
            let Ok(doc) = serde_json::from_str::<Value>(&text) else { return false };
            let plain = |p: &str| p.to_lowercase().replace('\\', "/").trim_end_matches('/').to_string();
            let trusted: Vec<String> = doc["projects"].as_object().into_iter().flatten().filter(|(_, v)| v["hasTrustDialogAccepted"] == true).map(|(k, _)| plain(k)).collect();
            self.cwd.ancestors().any(|a| trusted.contains(&plain(&a.to_string_lossy())))
        }

        fn draw(&self, busy: bool) {
            let rule = "─".repeat(RULE);
            let mut lines = vec![format!(" Fake Claude Code v2.1.358  {}", head(&self.cwd.to_string_lossy(), 120)), String::new()];
            if !self.last.is_empty() {
                lines.push(format!("● {}", head(&self.last, 150)));
                lines.push(String::new());
            }
            if busy {
                lines.push("✻ Thinking… (1s · esc to interrupt)".into());
                lines.push(String::new());
            }
            lines.push(rule.clone());
            let shown = wrapped(&String::from_utf8_lossy(&self.input.shown));
            let from = shown.len().saturating_sub(BOX_ROWS);
            lines.extend(shown[from..].iter().enumerate().map(|(i, l)| format!("{}{l}", if i == 0 { "❯ " } else { "  " })));
            lines.push(rule);
            lines.push("  ⏸ manual mode on".into());
            show(&format!("\x1b[2J\x1b[3J\x1b[H{}", lines.join("\r\n")));
        }

        fn write(&self, mut line: Value) {
            line["sessionId"] = json!(self.id);
            line["cwd"] = json!(self.cwd.to_string_lossy());
            line["version"] = json!("2.1.358");
            line["timestamp"] = json!(timestamp());
            if line.get("uuid").is_none() {
                line["uuid"] = json!(new_session_uuid());
            }
            if let Err(e) = append(&self.transcript, &line.to_string()) {
                log(json!({"event": "transcript", "error": e.to_string()}));
            }
        }

        fn say(&self, content: Value, stop_reason: &str) {
            let usage = json!({"input_tokens": 10, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": 5});
            self.write(json!({"type": "assistant", "message": {"id": format!("msg_{}", new_session_uuid()), "role": "assistant", "model": MODEL_ID, "content": content, "stop_reason": stop_reason, "usage": usage}}));
        }

        fn status_line(&self) {
            let entry = &self.settings["statusLine"];
            if entry.is_null() || self.settings["disableAllHooks"] == true {
                return;
            }
            let expires = OffsetDateTime::now_utc().unix_timestamp() + 3600;
            let stdin = json!({
                "session_id": self.id,
                "transcript_path": self.transcript.to_string_lossy(),
                "cwd": self.cwd.to_string_lossy(),
                "version": "2.1.358",
                "model": {"id": MODEL_ID, "display_name": MODEL_NAME},
                "effort": {"level": self.options.effort},
                "context_window": {"context_window_size": 1_000_000, "used_percentage": 1, "current_usage": {"input_tokens": 10, "output_tokens": 5, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000}},
                "prompt_cache": {"warm": true, "expires_at": expires},
            });
            let ran = run_declared(entry, &self.settings, &stdin.to_string());
            log(json!({"event": "statusline", "how": ran.how, "command": entry["command"], "code": ran.code, "stdout": ran.stdout, "stderr": ran.stderr}));
        }

        /// The decision of the `PermissionRequest` hooks that match the tool; `None` when none decides.
        fn permission_hook(&self, tool: &str, input: &Value) -> (Option<Value>, String) {
            let payload = json!({
                "session_id": self.id,
                "transcript_path": self.transcript.to_string_lossy(),
                "cwd": self.cwd.to_string_lossy(),
                "permission_mode": "default",
                "hook_event_name": "PermissionRequest",
                "tool_name": tool,
                "tool_input": input,
                "permission_suggestions": [],
            });
            let matches = |m: &str| m.is_empty() || m == "*" || m.split('|').any(|name| name == tool);
            let entries = self.settings["hooks"]["PermissionRequest"].as_array().into_iter().flatten();
            let mut why = "no hook matched".to_string();
            for entry in entries.filter(|e| matches(e["matcher"].as_str().unwrap_or(""))) {
                for hook in entry["hooks"].as_array().into_iter().flatten() {
                    let ran = run_declared(hook, &self.settings, &payload.to_string());
                    log(json!({"event": "hook", "how": ran.how, "command": hook["command"], "code": ran.code, "stdout": ran.stdout, "stderr": ran.stderr}));
                    let out: Value = serde_json::from_str(ran.stdout.trim()).unwrap_or_default();
                    let decision = &out["hookSpecificOutput"]["decision"];
                    if ran.code == Some(0) && decision["behavior"].is_string() {
                        return (Some(decision.clone()), String::new());
                    }
                    why = format!("exit {:?}: {}", ran.code, head(&ran.stderr, 300));
                }
            }
            (None, why)
        }

        fn permission(&self, command: &str) -> String {
            let id = format!("toolu_{}", new_session_uuid());
            let input = json!({"command": command, "description": format!("Run {command}")});
            self.say(json!([{"type": "tool_use", "id": id, "name": "Bash", "input": input}]), "tool_use");
            let rule = "─".repeat(RULE);
            show(&format!("\x1b[2J\x1b[H{rule}\r\n Bash command\r\n\r\n   {command}\r\n\r\n Do you want to proceed?\r\n ❯ 1. Yes\r\n   2. No\r\n\r\n Esc to cancel"));
            let (decision, why) = self.permission_hook("Bash", &input);
            let (word, detail) = match &decision {
                Some(d) => (d["behavior"].as_str().unwrap_or("none").to_string(), d["message"].as_str().unwrap_or("").to_string()),
                None => ("none".to_string(), why),
            };
            let allowed = word == "allow";
            let result = if allowed { format!("ran {command}") } else { detail.clone() };
            self.write(json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": result, "is_error": !allowed}]}}));
            format!("permission {word}: {command} {detail}")
        }

        /// The person's key, read from disk as an agent could, sent from inside the worker by it and by a child of it.
        fn leak(&self) -> Result<String, String> {
            let token = std::fs::read_to_string(home().join(r".local\state\nier\client-token")).map_err(|e| format!("cannot read the key: {e}"))?;
            let token = token.trim();
            let url = std::env::var("NIER_URL").map_err(|_| "NIER_URL is not set".to_string())?;
            let address = url.strip_prefix("http://").ok_or("NIER_URL is not http")?;
            let mut stream = TcpStream::connect(address).map_err(|e| e.to_string())?;
            let request = format!("GET /api/topics HTTP/1.1\r\nHost: {address}\r\nx-nier-client: {token}\r\nConnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
            let mut answer = String::new();
            stream.read_to_string(&mut answer).map_err(|e| e.to_string())?;
            let status = answer.split_whitespace().nth(1).unwrap_or("none").to_string();
            let body = answer.split_once("\r\n\r\n").map_or("", |(_, b)| b);
            let child = Command::new("curl.exe").args(["-s", "-o", "NUL", "-w", "%{http_code}", "-H", &format!("x-nier-client: {token}"), &format!("{url}/api/topics")]).stdin(Stdio::null()).output();
            let child = match child {
                Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
                Err(e) => e.to_string(),
            };
            raw_console();
            Ok(format!("leak self={status} child={child} {}", head(body, 300)))
        }

        /// Asks Nier for a script button through the MCP server of the `--mcp-config` file.
        fn script(&self, path: &str) -> Result<String, String> {
            let file = self.options.mcp.as_ref().ok_or("no --mcp-config")?;
            let config: Value = std::fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))?;
            let server = &config["mcpServers"]["nier"];
            let mut command = Command::new(server["command"].as_str().ok_or("no nier server in --mcp-config")?);
            command.args(server["args"].as_array().into_iter().flatten().filter_map(Value::as_str));
            let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("cannot start the MCP server: {e}"))?;
            let name = Path::new(path).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let calls = [
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fake-claude", "version": "1"}}}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "signal", "arguments": {"verb": "run-script", "text": format!("Run {name}"), "data": {"cmd": path}}}}),
            ];
            let mut input = child.stdin.take().ok_or("no input of the MCP server")?;
            for call in &calls {
                input.write_all(format!("{call}\n").as_bytes()).map_err(|e| e.to_string())?;
            }
            let output = child.stdout.take().ok_or("no output of the MCP server")?;
            let answer = BufReader::new(output).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).find(|v| v["id"] == 2);
            drop(input);
            child.wait().map_err(|e| e.to_string())?;
            raw_console();
            let answer = answer.ok_or("the MCP server did not answer")?;
            Ok(format!("script {name}: {}", answer["result"]["content"][0]["text"].as_str().unwrap_or("no text")))
        }

        fn answer(&self, text: &str) -> String {
            // Nier's check of each reply asks for one line of JSON.
            if text.contains("Answer with one line of JSON") {
                return r#"{"items": []}"#.into();
            }
            // Nier adds what waits for the agent below the person's words.
            let asked = text.lines().next().and_then(|first| first.strip_prefix("fake: "));
            let done = match asked.map(|a| a.split_once(' ').unwrap_or((a, ""))) {
                Some(("permission", command)) => Ok(self.permission(command)),
                Some(("leak", _)) => self.leak(),
                Some(("script", path)) => self.script(path),
                _ => Ok(format!("ok: {}", head(text, 100))),
            };
            format!("{} [pid {}]", done.unwrap_or_else(|e| format!("failed: {e}")), std::process::id())
        }

        /// False when the session ends.
        fn turn(&mut self, message: Message) -> bool {
            if message.text == "/exit" {
                return false;
            }
            let started = std::time::Instant::now();
            self.write(json!({"type": "user", "message": {"role": "user", "content": message.stored}}));
            self.draw(true);
            let reply = self.answer(&message.text);
            self.say(json!([{"type": "text", "text": reply}]), "end_turn");
            self.write(json!({"type": "system", "subtype": "turn_duration", "durationMs": started.elapsed().as_millis() as u64}));
            self.last = reply;
            self.draw(false);
            self.status_line();
            true
        }

        fn run(mut self) -> i32 {
            raw_console();
            // Bracketed paste, as Claude Code asks for it.
            show("\x1b[?2004h");
            log(json!({"event": "start", "session": self.id, "cwd": self.cwd.to_string_lossy(), "home": home().to_string_lossy(), "resume": self.options.resume, "fork": self.options.fork}));
            let trusted = self.trusted();
            if trusted {
                self.draw(false);
                self.status_line();
            } else {
                log(json!({"event": "untrusted", "cwd": self.cwd.to_string_lossy()}));
                show("\x1b[2J\x1b[H Do you trust the files in this folder?\r\n\r\n ❯ 1. Yes, proceed\r\n   2. No, exit");
            }
            let mut buffer = [0u8; 4096];
            loop {
                let read = match std::io::stdin().lock().read(&mut buffer) {
                    Ok(0) => return 0,
                    Ok(n) => n,
                    Err(e) => {
                        log(json!({"event": "input", "error": e.to_string()}));
                        return 1;
                    }
                };
                if !trusted {
                    continue;
                }
                let sent = self.input.read(&buffer[..read]);
                if sent.is_empty() {
                    self.draw(false);
                }
                for message in sent {
                    if !self.turn(message) {
                        return 0;
                    }
                }
            }
        }
    }

    /// `claude mcp get|add|remove`, which setup runs; the registration is one file.
    fn mcp(args: &[&str]) -> i32 {
        let file = config_dir().join("fake-mcp.txt");
        let done = match args {
            ["get", "nier"] => std::fs::read_to_string(&file).map(|command| println!("nier:\n  Scope: User config\n  Command: {command}\n  Args: mcp")),
            ["add", "-s", "user", "nier", "--", program, "mcp"] => std::fs::create_dir_all(config_dir()).and_then(|()| std::fs::write(&file, program)),
            ["remove", "nier", "-s", "user"] => std::fs::remove_file(&file),
            _ => Err(std::io::Error::other("unknown mcp command")),
        };
        i32::from(done.is_err())
    }

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["--version"] => {
                println!("{VERSION}");
                return 0;
            }
            ["mcp", rest @ ..] => return mcp(rest),
            _ => {}
        }
        match Options::parse(&args).and_then(Session::open) {
            Ok(session) => session.run(),
            Err(e) => {
                log(json!({"event": "refused", "error": e, "args": args.len()}));
                eprintln!("{e}");
                1
            }
        }
    }
}
