use crate::platform::{dirs, files, service};
use crate::util::winpath;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub db_path: PathBuf,
    pub http_addr: String,
    pub socket_path: PathBuf,
    pub topics_dir: PathBuf,
    pub scratch_dir: PathBuf,
    pub repos_dir: PathBuf,
    pub large_file_bytes: u64,
    pub legacy_issues_dir: Option<PathBuf>,
    pub upload_max_bytes: u64,
    pub raw_max_bytes: u64,
    pub client_token_path: PathBuf,
    pub claude_projects_dir: PathBuf,
    pub pi_sessions_dir: PathBuf,
    pub codex_sessions_dirs: Vec<PathBuf>,
    pub private_paths_file: PathBuf,
    pub mirrors_file: PathBuf,
    pub claude_json_path: PathBuf,
    pub workers_dir: PathBuf,
    pub dsn_path: PathBuf,
    pub ciel_url: Option<String>,
    pub ciel_logs: Option<String>,
    pub log_days: i64,
    pub signin_user: Option<String>,
    pub claude_bin: String,
    /// Set on Windows: no other engine can run there.
    pub claude_code_only: bool,
    pub codex_bin: String,
    pub agy_bin: String,
    pub agy_hooks: PathBuf,
    pub agy_guard: Option<String>,
    pub agy_context_command: Option<String>,
    pub default_model: String,
    pub default_effort: String,
    pub models_command: Vec<String>,
    pub pi_model: Option<String>,
    pub codex_model: Option<String>,
    pub agy_model: Option<String>,
    pub idle_swap_secs: i64,
    pub chat_idle_clear_secs: i64,
    pub stuck_secs: i64,
    pub background_wait_ms: u64,
    pub handoff_grace_ms: u64,
    pub bootstrap_wait_ms: u64,
    pub undelivered_secs: i64,
    pub bug_repeat_secs: i64,
    pub docs_repos: Vec<PathBuf>,
    pub docs_pull: bool,
    pub reader_repos: Vec<ReaderRepo>,
    pub todo_owner: String,
    pub polkit_agent: Option<bool>,
    pub warm_dir: PathBuf,
    pub worker_plugin_dirs: Vec<PathBuf>,
    pub rate_limits_path: PathBuf,
    pub net_dir: PathBuf,
    pub usage: UsageConfig,
    pub warm_wait_secs: u64,
    pub side_timeout_ms: u64,
    pub auto_items_retry_ms: u64,
    pub auto_items: bool,
    pub sort_model: String,
    pub sort_weekly: bool,
    pub hold_engines: Vec<String>,
    pub worker_disabled_plugins: Vec<String>,
    pub worker_append_prompt_file: Option<PathBuf>,
    pub held_flush_secs: i64,
    pub gate_secret: Option<String>,
    pub gate_secret_file: PathBuf,
    pub extra_http_addr: Option<String>,
    pub mirror: bool,
    pub web_dir: Option<PathBuf>,
    pub mirror_config_path: PathBuf,
    pub mirror_state_path: PathBuf,
    pub mirror_tmp_dir: PathBuf,
    pub mirror_host_label: Option<String>,
    pub permission_judge: PermissionJudge,
    pub laposte: Option<LaposteConfig>,
    pub update_url: Option<String>,
    pub update_dir: PathBuf,
    pub systemctl_bin: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaposteConfig {
    pub bin: Option<PathBuf>,
    pub socket: Option<PathBuf>,
    pub relay: Option<PathBuf>,
    pub notify: Vec<String>,
    pub retry_ms: u64,
    pub busy_retry_ms: u64,
    pub poll_ms: u64,
    pub arm_ms: u64,
}

impl LaposteConfig {
    pub fn new(bin: Option<PathBuf>) -> Self {
        Self { bin, socket: None, relay: None, notify: vec!["notify-send".into(), "--app-name=Nier".into()], retry_ms: 2000, busy_retry_ms: 5000, poll_ms: 30_000, arm_ms: 5000 }
    }
}

pub const LAPOSTE_BINS: [&str; 2] = [".local/state/laposte/bin/laposte", ".local/state/ccflare-laposte/bin/laposte"];

pub fn parse_laposte(value: Option<&str>, laposte_bin: Option<&str>, home: &Path) -> Result<Option<LaposteConfig>, String> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None | Some("off") => Ok(None),
        Some("on") => {
            let bin = match laposte_bin.map(str::trim).filter(|v| !v.is_empty()) {
                Some(b) => Some(PathBuf::from(b)),
                None => LAPOSTE_BINS.iter().map(|p| home.join(p)).find(|p| p.is_file()),
            };
            Ok(Some(LaposteConfig::new(bin)))
        }
        Some(other) => Err(format!("`{other}` is not a La Poste setting: on, or off/unset")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UsageConfig {
    None,
    Aether { url: String, key_path: PathBuf },
    Ccflare { url: String, key: KeySource },
}

#[derive(Clone, Debug, PartialEq)]
pub enum KeySource {
    File { path: PathBuf, private: bool },
    Command(Vec<String>),
}

fn parse_polkit_agent(v: Option<String>) -> Option<bool> {
    v.and_then(|v| match v.trim() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    })
}

pub fn parse_usage(kind: Option<&str>, var: impl Fn(&str) -> Option<String>, home: &std::path::Path) -> Result<UsageConfig, String> {
    let required = |name: &str| var(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).ok_or_else(|| format!("{name} is required with NIER_USAGE={}", kind.unwrap_or("")));
    match kind.map(str::trim).filter(|k| !k.is_empty()) {
        None => Ok(UsageConfig::None),
        Some("aether") => Ok(UsageConfig::Aether { url: required("NIER_AETHER_URL")?, key_path: var("NIER_AETHER_KEY").map(PathBuf::from).unwrap_or_else(|| home.join(".config/aether/key")) }),
        Some("ccflare") => {
            let url = required("NIER_CCFLARE_URL")?;
            let set = |name: &str| var(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            let key = match (set("NIER_CCFLARE_KEY_COMMAND"), set("NIER_CCFLARE_KEY_FILE")) {
                (Some(command), None) => KeySource::Command(command.split_whitespace().map(str::to_string).collect()),
                (None, Some(path)) => KeySource::File { path: PathBuf::from(path), private: true },
                (None, None) => return Err("NIER_USAGE=ccflare needs NIER_CCFLARE_KEY_COMMAND (e.g. `concierge key claude-code`) or NIER_CCFLARE_KEY_FILE".into()),
                (Some(_), Some(_)) => return Err("set only one of NIER_CCFLARE_KEY_COMMAND and NIER_CCFLARE_KEY_FILE".into()),
            };
            Ok(UsageConfig::Ccflare { url, key })
        }
        Some(other) => Err(format!("`{other}` is not a usage source: aether, ccflare, or unset for none")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionJudge {
    Nier,
    External,
}

impl PermissionJudge {
    pub fn hook_matcher(self) -> &'static str {
        match self {
            PermissionJudge::Nier => "*",
            PermissionJudge::External => "AskUserQuestion",
        }
    }

    pub fn new_topic_mode(self) -> &'static str {
        match self {
            PermissionJudge::Nier => "auto",
            PermissionJudge::External => "default",
        }
    }
}

pub fn parse_permission_judge(value: Option<&str>, garde_fou_questions: Option<&str>) -> Result<PermissionJudge, String> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None | Some("nier") => Ok(PermissionJudge::Nier),
        Some("external") if garde_fou_questions.map(str::trim) == Some("fenetre") => Err("external cannot run with KEEPERS_GARDE_FOU_QUESTIONS=fenetre: the judge would open Claude Code's own Allow/Deny dialog in the worker's tmux pane, which nobody sees, so the worker would wait forever; set the questions to conversation".into()),
        Some("external") => Ok(PermissionJudge::External),
        Some(other) => Err(format!("`{other}` is not a permission judge: nier (default) or external")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderKind {
    Briques,
    Docs,
    Nier,
}

impl ReaderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ReaderKind::Briques => "briques",
            ReaderKind::Docs => "docs",
            ReaderKind::Nier => "nier",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReaderRepo {
    pub name: String,
    pub root: PathBuf,
    pub kind: ReaderKind,
}

pub fn parse_reader_repos(value: &str) -> Result<Vec<ReaderRepo>, String> {
    let mut out: Vec<ReaderRepo> = Vec::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (name, rest) = item.split_once('=').ok_or_else(|| format!("`{item}` is not name=path:kind"))?;
        let (path, kind) = rest.rsplit_once(':').ok_or_else(|| format!("`{item}` has no :kind"))?;
        let kind = match kind {
            "briques" => ReaderKind::Briques,
            "docs" => ReaderKind::Docs,
            "nier" => ReaderKind::Nier,
            other => return Err(format!("`{other}` is not a kind: briques, docs or nier")),
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("`{name}` is not a name: letters, digits, - and _"));
        }
        if path.is_empty() {
            return Err(format!("`{item}` has no path"));
        }
        if out.iter().any(|r| r.name == name) {
            return Err(format!("`{name}` is listed twice"));
        }
        out.push(ReaderRepo { name: name.to_string(), root: PathBuf::from(path), kind });
    }
    Ok(out)
}

pub fn home() -> PathBuf {
    dirs::home_opt().unwrap_or_else(|| PathBuf::from("."))
}

pub fn log_days_from(env: Option<String>) -> i64 {
    env.and_then(|v| v.parse().ok()).filter(|d| *d > 0).unwrap_or(14)
}

pub fn ciel_logs_url(env: Option<String>) -> Option<String> {
    match env.as_deref() {
        None => Some("http://127.0.0.1:8743".into()),
        Some("off") => None,
        Some(url) => Some(url.to_string()),
    }
}

fn env_opt(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

pub fn worker_plugin_dirs(env: Option<String>, exe: Option<&Path>) -> Vec<PathBuf> {
    match env {
        Some(v) => v.split(dirs::LIST_SEP).filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        None => bundled_plugins(&resolve_mods_dir(exe, &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods"))),
    }
}

pub fn resolve_mods_dir(exe: Option<&Path>, compiled: &Path) -> PathBuf {
    let Some(dir) = exe.and_then(|e| e.parent()) else { return compiled.to_path_buf() };
    let root = dir.parent().filter(|r| r.file_name().is_some_and(|n| n == "releases")).and_then(|r| r.parent());
    let current = root.map(|r| r.join("current")).filter(|c| dirs::canonical(c).ok() == dirs::canonical(dir).ok());
    current.map(|c| c.join("mods")).into_iter().chain([dir.join("mods")]).find(|p| !bundled_plugins(p).is_empty()).unwrap_or_else(|| compiled.to_path_buf())
}

pub fn bundled_plugins(mods: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(mods) else { return Vec::new() };
    let keep = mods.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "current");
    let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join(".claude-plugin/plugin.json").is_file()).collect();
    if !keep {
        dirs = dirs.into_iter().filter_map(|p| dirs::canonical(&p).ok()).collect();
    }
    dirs.sort();
    dirs
}

/// A rule matches a command only with the same quotes, except Git Bash's around a path without a space. PowerShell gets nothing back from a script it runs by its path.
fn script_rules(path: &str) -> Vec<String> {
    let spellings = winpath::spellings(path);
    if winpath::drive(path).is_none() {
        return spellings.iter().map(|p| format!("Bash({p}:*)")).collect();
    }
    let forms = |p: &String| {
        let bare = (!p.contains(' ')).then(|| p.clone());
        bare.into_iter().chain([format!("'{p}'"), format!("\"{p}\"")]).collect::<Vec<_>>()
    };
    let bash = spellings.iter().flat_map(|p| forms(p).into_iter().take(if p.contains(' ') { 2 } else { 1 })).map(|p| format!("Bash({p}:*)"));
    let powershell = spellings[..2].iter().flat_map(forms).map(|p| format!("PowerShell(python {p}:*)"));
    bash.chain(powershell).collect()
}

pub fn plugin_script_rules(plugin_dirs: &[PathBuf]) -> Vec<String> {
    let mut rules = Vec::new();
    for dir in plugin_dirs {
        let Ok(skills) = std::fs::read_dir(dir.join("skills")) else { continue };
        let mut scripts: Vec<PathBuf> = skills
            .filter_map(|e| e.ok())
            .filter_map(|e| std::fs::read_dir(e.path().join("scripts")).ok())
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| files::is_script(p))
            .collect();
        scripts.sort();
        rules.extend(scripts.iter().flat_map(|p| script_rules(&p.to_string_lossy())));
    }
    rules
}

fn env_path(name: &str, default: impl FnOnce() -> PathBuf) -> PathBuf {
    std::env::var_os(name).map(PathBuf::from).unwrap_or_else(default)
}

pub fn warm_dir() -> PathBuf {
    env_path("NIER_WARM_DIR", || dirs::runtime_dir().unwrap_or_else(std::env::temp_dir).join("cache-keepalive-fork"))
}

/// `NIER_CLAUDE_BIN`, else `claude`. On Windows a full path: the native installer's program by default, a bare name looked up on `path`.
pub fn claude_program(windows: bool, env: Option<String>, path: Option<OsString>, home: &Path) -> String {
    if !windows {
        return env.unwrap_or_else(|| "claude".into());
    }
    let Some(name) = env.filter(|v| !v.trim().is_empty()) else { return home.join(".local").join("bin").join("claude.exe").to_string_lossy().into_owned() };
    if name.contains(['/', '\\']) {
        return name;
    }
    let in_folder = |dir: PathBuf| ["", ".exe", ".cmd", ".bat"].map(|ext| dir.join(format!("{name}{ext}")));
    let found = path.iter().flat_map(std::env::split_paths).flat_map(in_folder).find(|p| p.extension().is_some() && p.is_file());
    found.map_or(name, |p| p.to_string_lossy().into_owned())
}

pub fn resolve_web_dir(env: Option<PathBuf>, exe: Option<&std::path::Path>, compiled: &std::path::Path) -> Option<PathBuf> {
    env.filter(|p| !p.as_os_str().is_empty())
        .or_else(|| exe.and_then(|e| e.parent()).map(|d| d.join("web")).filter(|p| p.join("index.html").is_file()))
        .or_else(|| Some(compiled.to_path_buf()).filter(|p| p.join("index.html").is_file()))
}

pub fn gate_secret(env: Option<String>, file: &std::path::Path) -> Option<String> {
    env.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).or_else(|| read_secret(file))
}

fn read_secret(path: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let home = home();
        let runtime = dirs::runtime_dir().unwrap_or_else(|| std::env::temp_dir());
        let data = home.join(".local/share/nier");
        let db_path = env_path("NIER_DB", || data.join("nier.db"));
        Self {
            db_path: db_path.clone(),
            http_addr: std::env::var("NIER_HTTP").unwrap_or_else(|_| "127.0.0.1:7340".into()),
            socket_path: env_path("NIER_SOCKET", || runtime.join("nier/nier.sock")),
            topics_dir: env_path("NIER_TOPICS", || data.join("topics")),
            scratch_dir: env_path("NIER_SCRATCH", || home.join(".cache/nier/topics")),
            repos_dir: env_path("NIER_REPOS", || home.join(".cache/nier/repos")),
            large_file_bytes: 50 * 1024 * 1024,
            legacy_issues_dir: std::env::var_os("NIER_LEGACY_ISSUES").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()),
            upload_max_bytes: 500 * 1024 * 1024,
            raw_max_bytes: 50 * 1024 * 1024,
            client_token_path: env_path("NIER_CLIENT_TOKEN", || home.join(".local/state/nier/client-token")),
            claude_projects_dir: env_path("NIER_CLAUDE_PROJECTS", || home.join(".claude/projects")),
            pi_sessions_dir: env_path("NIER_PI_SESSIONS", || home.join(".pi/agent/sessions")),
            codex_sessions_dirs: std::env::var("NIER_CODEX_SESSIONS").map(|v| v.split(dirs::LIST_SEP).filter(|s| !s.is_empty()).map(PathBuf::from).collect()).unwrap_or_else(|_| vec![home.join(".codex/sessions"), home.join(".codex/archived_sessions")]),
            private_paths_file: env_path("NIER_PRIVATE_PATHS", || home.join(".config/nier/private-paths.txt")),
            mirrors_file: env_path("NIER_AGENT_RESUME_MIRRORS", || std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state")).join("agent-resume/mirrors.json")),
            claude_json_path: env_path("NIER_CLAUDE_JSON", || home.join(".claude.json")),
            workers_dir: env_path("NIER_WORKERS_DIR", || db_path.parent().map(|p| p.join("workers")).unwrap_or_else(|| data.join("workers"))),
            dsn_path: env_path("NIER_CIEL_DSN", || home.join(".config/nier/ciel-dsn")),
            ciel_url: env_opt("NIER_CIEL_URL"), ciel_logs: ciel_logs_url(env_opt("NIER_CIEL_LOGS")), log_days: log_days_from(env_opt("NIER_LOG_DAYS")),
            signin_user: env_opt("NIER_SIGNIN_USER"),
            claude_bin: claude_program(cfg!(windows), std::env::var("NIER_CLAUDE_BIN").ok(), std::env::var_os("PATH"), &home), claude_code_only: cfg!(windows),
            codex_bin: std::env::var("NIER_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
            agy_bin: std::env::var("NIER_AGY_BIN").unwrap_or_else(|_| "agy".into()),
            agy_hooks: env_path("NIER_AGY_HOOKS", || home.join(".gemini/config/hooks.json")),
            agy_guard: env_opt("NIER_AGY_GUARD"),
            agy_context_command: env_opt("NIER_AGY_CONTEXT_COMMAND"),
            default_model: std::env::var("NIER_MODEL").unwrap_or_else(|_| "opus".into()),
            default_effort: std::env::var("NIER_EFFORT").unwrap_or_else(|_| "medium".into()),
            models_command: std::env::var("NIER_MODELS_COMMAND").map(|v| v.split_whitespace().map(String::from).collect()).unwrap_or_else(|_| vec!["concierge".into(), "models".into()]),
            pi_model: env_opt("NIER_PI_MODEL"),
            codex_model: env_opt("NIER_CODEX_MODEL"),
            agy_model: Some(env_opt("NIER_AGY_MODEL").unwrap_or_else(|| "gemini-4-neon".into())),
            idle_swap_secs: std::env::var("NIER_IDLE_SWAP_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(55 * 60),
            chat_idle_clear_secs: std::env::var("NIER_CHAT_IDLE_CLEAR_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(3600),
            stuck_secs: 20 * 60,
            background_wait_ms: 3000, handoff_grace_ms: 5000,
            bootstrap_wait_ms: 60_000,
            undelivered_secs: 30,
            bug_repeat_secs: 3600,
            docs_repos: std::env::var("NIER_DOCS_REPOS").map(|v| v.split(dirs::LIST_SEP).filter(|s| !s.is_empty()).map(PathBuf::from).collect()).unwrap_or_default(),
            docs_pull: true,
            reader_repos: std::env::var("NIER_READER_REPOS")
                .map(|v| parse_reader_repos(&v).unwrap_or_else(|e| panic!("NIER_READER_REPOS: {e}")))
                .unwrap_or_else(|_| vec![ReaderRepo { name: "replicant".into(), root: home.join(".local/state/ccflare-concierge/briques"), kind: ReaderKind::Briques }]),
            polkit_agent: parse_polkit_agent(std::env::var("NIER_POLKIT_AGENT").ok()),
            warm_dir: warm_dir(),
            worker_plugin_dirs: worker_plugin_dirs(std::env::var("NIER_WORKER_PLUGIN_DIRS").ok(), std::env::current_exe().ok().and_then(|p| dirs::canonical(&p).ok()).as_deref()),
            net_dir: PathBuf::from("/sys/class/net"), rate_limits_path: env_path("NIER_RATE_LIMITS", || home.join(".claude/claude-rate-limits.json")),
            usage: parse_usage(std::env::var("NIER_USAGE").ok().as_deref(), |name| std::env::var(name).ok(), &home).unwrap_or_else(|e| panic!("NIER_USAGE: {e}")),
            warm_wait_secs: 90,
            side_timeout_ms: 120_000, auto_items_retry_ms: 60_000,
            auto_items: true,
            hold_engines: std::env::var("NIER_HOLD_ENGINES").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
            worker_disabled_plugins: std::env::var("NIER_WORKER_DISABLED_PLUGINS").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
            worker_append_prompt_file: env_opt("NIER_WORKER_APPEND_PROMPT_FILE").map(PathBuf::from),
            held_flush_secs: 120,
            gate_secret: gate_secret(std::env::var("NIER_GATE_SECRET").ok(), &env_path("NIER_GATE_SECRET_FILE", || home.join(".config/nier/gate-secret"))),
            gate_secret_file: env_path("NIER_GATE_SECRET_FILE", || home.join(".config/nier/gate-secret")),
            extra_http_addr: std::env::var("NIER_HTTP_EXTRA").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
            mirror_config_path: env_path("NIER_MIRROR_CONFIG", || home.join(".config/nier/mirror.json")),
            mirror_state_path: env_path("NIER_MIRROR_STATE", || home.join(".local/state/nier/mirror-state")),
            mirror_tmp_dir: env_path("NIER_MIRROR_TMP", || dirs::runtime_dir().filter(|r| !r.as_os_str().is_empty()).map(|r| r.join("nier-mirror")).unwrap_or_else(|| home.join(".cache/nier/mirror"))),
            mirror_host_label: env_opt("NIER_MIRROR_HOST_LABEL"),
            permission_judge: parse_permission_judge(std::env::var("NIER_PERMISSION_JUDGE").ok().as_deref(), std::env::var("KEEPERS_GARDE_FOU_QUESTIONS").ok().as_deref()).unwrap_or_else(|e| panic!("NIER_PERMISSION_JUDGE: {e}")),
            laposte: parse_laposte(std::env::var("NIER_LAPOSTE").ok().as_deref(), std::env::var("LAPOSTE_BIN").ok().as_deref(), &home).unwrap_or_else(|e| panic!("NIER_LAPOSTE: {e}")),
            update_url: env_opt("NIER_UPDATE_URL").map(|v| v.trim_end_matches('/').to_string()),
            systemctl_bin: service::default_bin(),
            update_dir: env_path("NIER_UPDATE_DIR", || home.join(".local/lib/nier")),
            web_dir: resolve_web_dir(std::env::var_os("NIER_WEB_DIR").map(PathBuf::from), std::env::current_exe().ok().and_then(|p| dirs::canonical(&p).ok()).as_deref(), &PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../client/dist"))),
            mirror: std::env::args().nth(1).as_deref() == Some("serve") && std::env::args().any(|a| a == "--mirror"),
            sort_weekly: std::env::var("NIER_SORT_WEEKLY").is_ok_and(|v| v == "1"),
            sort_model: std::env::var("NIER_SORT_MODEL").unwrap_or_else(|_| "opus".into()),
            todo_owner: std::env::var("NIER_TODO_OWNER").ok().filter(|v| !v.is_empty()).or_else(|| std::env::var("USER").ok().filter(|v| !v.is_empty())).unwrap_or_default(),
        }
    }

    pub fn for_dir(dir: &std::path::Path) -> Self {
        let mut c = Self::from_env();
        c.db_path = dir.join("nier.db");
        // Its tests run a fake engine that stands for each one.
        c.claude_code_only = false;
        c.socket_path = dir.join("run/nier.sock");
        c.topics_dir = dir.join("topics");
        c.scratch_dir = dir.join("scratch");
        c.repos_dir = dir.join("repos");
        c.legacy_issues_dir = Some(dir.join("issues"));
        c.client_token_path = dir.join("state/client-token");
        c.claude_projects_dir = dir.join("projects");
        c.pi_sessions_dir = dir.join("pi-sessions");
        c.codex_sessions_dirs = vec![dir.join("codex-sessions"), dir.join("codex-archived")];
        c.private_paths_file = dir.join("private-paths.txt");
        c.mirrors_file = dir.join("mirrors.json");
        c.claude_json_path = dir.join("claude.json");
        c.workers_dir = dir.join("workers");
        c.net_dir = dir.join("net");
        c.models_command = vec!["false".into()];
        c.hold_engines = Vec::new();
        c.worker_disabled_plugins = Vec::new();
        c.worker_append_prompt_file = None;
        c.dsn_path = dir.join("ciel-dsn");
        c.docs_repos = vec![dir.join("docs")];
        c.docs_pull = false;
        c.reader_repos = vec![
            ReaderRepo { name: "replicant".into(), root: dir.join("repos/replicant"), kind: ReaderKind::Briques },
            ReaderRepo { name: "docs".into(), root: dir.join("repos/docs"), kind: ReaderKind::Docs },
        ];
        c.todo_owner = "rom".into();
        c.warm_dir = dir.join("warm");
        c.worker_plugin_dirs = Vec::new();
        c.rate_limits_path = dir.join("rate-limits.json");
        c.usage = UsageConfig::Aether { url: "http://aether.invalid".into(), key_path: dir.join("aether-key") };
        c.warm_wait_secs = 3;
        c.gate_secret = None;
        c.gate_secret_file = dir.join("gate-secret");
        c.extra_http_addr = None;
        c.mirror = false;
        c.web_dir = None;
        c.update_url = None;
        c.systemctl_bin = "false".into();
        c.update_dir = dir.join("update");
        c.mirror_config_path = dir.join("mirror.json");
        c.mirror_state_path = dir.join("mirror-state");
        c.mirror_tmp_dir = dir.join("mirror-tmp");
        c.mirror_host_label = None;
        c.permission_judge = PermissionJudge::Nier;
        c.laposte = None;
        c.auto_items = false;
        c.ciel_url = None;
        c.ciel_logs = None;
        c.signin_user = Some("person".into());
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_dir_prefers_the_environment_then_the_folder_beside_the_binary_then_the_compiled_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("rel");
        let beside = bin.join("web");
        let compiled = dir.path().join("dist");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::create_dir_all(&compiled).unwrap();
        let exe = bin.join("nier");
        assert_eq!(resolve_web_dir(None, Some(&exe), &compiled), None);
        std::fs::write(compiled.join("index.html"), "x").unwrap();
        assert_eq!(resolve_web_dir(None, Some(&exe), &compiled), Some(compiled.clone()));
        std::fs::write(beside.join("index.html"), "x").unwrap();
        assert_eq!(resolve_web_dir(None, Some(&exe), &compiled), Some(beside.clone()));
        assert_eq!(resolve_web_dir(Some("/env".into()), Some(&exe), &compiled), Some("/env".into()));
        assert_eq!(resolve_web_dir(Some("".into()), Some(&exe), &compiled), Some(beside));
        assert_eq!(resolve_web_dir(None, None, &compiled), Some(compiled));
    }

    #[test]
    fn gate_secret_prefers_the_environment_then_the_file_and_ignores_blanks() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("gate");
        assert_eq!(gate_secret(None, &file), None);
        std::fs::write(&file, "from-file\n").unwrap();
        assert_eq!(gate_secret(None, &file).as_deref(), Some("from-file"));
        assert_eq!(gate_secret(Some(" from-env \n".into()), &file).as_deref(), Some("from-env"));
        assert_eq!(gate_secret(Some("  ".into()), &file).as_deref(), Some("from-file"));
        assert_eq!(gate_secret(Some(String::new()), &dir.path().join("none")), None);
    }

    #[test]
    fn usage_source_is_chosen_by_nier_usage_with_no_default_url() {
        let home = std::path::Path::new("/h");
        let env = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
        assert_eq!(parse_usage(None, env(&[("NIER_AETHER_URL", "https://a")]), home), Ok(UsageConfig::None));
        assert_eq!(parse_usage(Some(" "), env(&[]), home), Ok(UsageConfig::None));
        assert_eq!(parse_usage(Some("aether"), env(&[("NIER_AETHER_URL", "https://a")]), home), Ok(UsageConfig::Aether { url: "https://a".into(), key_path: "/h/.config/aether/key".into() }));
        assert_eq!(parse_usage(Some("aether"), env(&[("NIER_AETHER_URL", "https://a"), ("NIER_AETHER_KEY", "/k")]), home), Ok(UsageConfig::Aether { url: "https://a".into(), key_path: "/k".into() }));
        assert!(parse_usage(Some("aether"), env(&[]), home).unwrap_err().contains("NIER_AETHER_URL"));
        assert!(parse_usage(Some("aether"), env(&[("NIER_AETHER_URL", "  ")]), home).is_err());
        assert_eq!(parse_usage(Some("ccflare"), env(&[("NIER_CCFLARE_URL", "https://c"), ("NIER_CCFLARE_KEY_FILE", "/k")]), home), Ok(UsageConfig::Ccflare { url: "https://c".into(), key: KeySource::File { path: "/k".into(), private: true } }));
        assert_eq!(parse_usage(Some("ccflare"), env(&[("NIER_CCFLARE_URL", "https://c"), ("NIER_CCFLARE_KEY_COMMAND", " concierge  key claude-code ")]), home), Ok(UsageConfig::Ccflare { url: "https://c".into(), key: KeySource::Command(vec!["concierge".into(), "key".into(), "claude-code".into()]) }));
        let none = parse_usage(Some("ccflare"), env(&[("NIER_CCFLARE_URL", "https://c"), ("NIER_CCFLARE_KEY_FILE", " ")]), home).unwrap_err();
        assert!(none.contains("NIER_CCFLARE_KEY_COMMAND") && none.contains("NIER_CCFLARE_KEY_FILE"), "{none}");
        assert!(parse_usage(Some("ccflare"), env(&[("NIER_CCFLARE_URL", "https://c"), ("NIER_CCFLARE_KEY_FILE", "/k"), ("NIER_CCFLARE_KEY_COMMAND", "concierge key")]), home).unwrap_err().contains("only one"));
        assert!(parse_usage(Some("ccflare"), env(&[("NIER_CCFLARE_KEY_FILE", "/k"), ("NIER_AETHER_URL", "https://a")]), home).unwrap_err().contains("NIER_CCFLARE_URL"));
        assert!(parse_usage(Some("claude"), env(&[]), home).is_err());
    }

    #[test]
    fn reader_repos_read_name_path_and_kind() {
        let v = parse_reader_repos("replicant=/home/a/briques:briques, notes=/srv/my:notes:docs,rules=/srv/rules:nier").unwrap();
        assert_eq!(v, vec![
            ReaderRepo { name: "replicant".into(), root: "/home/a/briques".into(), kind: ReaderKind::Briques },
            ReaderRepo { name: "notes".into(), root: "/srv/my:notes".into(), kind: ReaderKind::Docs },
            ReaderRepo { name: "rules".into(), root: "/srv/rules".into(), kind: ReaderKind::Nier },
        ]);
        assert_eq!(parse_reader_repos("").unwrap(), Vec::new());
        for bad in ["replicant", "a=/x", "a=/x:wiki", "=/x:docs", "a b=/x:docs", "a=:docs", "a=/x:docs,a=/y:docs"] {
            assert!(parse_reader_repos(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mods_dir_prefers_the_folder_beside_the_binary_when_it_holds_a_mod_then_the_compiled_path() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("rel");
        let beside = bin.join("mods");
        let compiled = dir.path().join("mods-src");
        std::fs::create_dir_all(&beside).unwrap();
        let exe = bin.join("nier");
        assert_eq!(resolve_mods_dir(Some(&exe), &compiled), compiled);
        std::fs::create_dir_all(beside.join("m/.claude-plugin")).unwrap();
        std::fs::write(beside.join("m/.claude-plugin/plugin.json"), "{}").unwrap();
        assert_eq!(resolve_mods_dir(Some(&exe), &compiled), beside);
        assert_eq!(resolve_mods_dir(None, &compiled), compiled);
        let names: Vec<_> = worker_plugin_dirs(None, Some(&exe)).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["m"]);
        assert_eq!(worker_plugin_dirs(Some("/a".into()), Some(&exe)), [PathBuf::from("/a")]);
    }

    #[test]
    fn mods_dir_on_a_release_install_goes_through_the_current_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dirs::canonical(dir.path()).unwrap();
        let build = root.join("releases/b1");
        std::fs::create_dir_all(build.join("mods/m/.claude-plugin")).unwrap();
        std::fs::write(build.join("mods/m/.claude-plugin/plugin.json"), "{}").unwrap();
        let exe = build.join("nier");
        let compiled = root.join("mods-src");
        assert_eq!(resolve_mods_dir(Some(&exe), &compiled), build.join("mods"));
        crate::platform::files::replace_dir_link(&build, &root.join("current")).unwrap();
        assert_eq!(resolve_mods_dir(Some(&exe), &compiled), root.join("current/mods"));
        assert_eq!(worker_plugin_dirs(None, Some(&exe)), [root.join("current/mods/m")]);
    }

    #[test]
    fn worker_plugins_default_to_the_bundled_mod_and_an_empty_env_turns_them_off() {
        let bundled = worker_plugin_dirs(None, None);
        let names: Vec<_> = bundled.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["keepalive-fork", "nier"]);
        let rules = plugin_script_rules(&bundled);
        // On Windows, three spellings for Git Bash and two for PowerShell, each with three kinds of quotes.
        let spellings = if cfg!(windows) { 3 + 6 } else { 1 };
        assert_eq!(rules.len(), 2 * spellings);
        assert_eq!(rules.iter().filter(|r| r.starts_with("Bash(/")).count(), 2, "{rules:?}");
        assert!(rules.iter().any(|r| r.ends_with("/mods/nier/skills/nier/scripts/agent-client.py:*)")), "{rules:?}");
        assert!(rules.iter().any(|r| r.ends_with("/mods/nier/skills/item-triage/scripts/triage.py:*)")), "{rules:?}");
        assert!(worker_plugin_dirs(Some(String::new()), None).is_empty());
        assert_eq!(worker_plugin_dirs(Some(format!("/a{}/b", dirs::LIST_SEP)), None), [PathBuf::from("/a"), PathBuf::from("/b")]);
    }

    #[test]
    fn a_script_is_allowed_only_as_a_command_writes_its_path() {
        assert_eq!(script_rules("/home/jo b/x.py"), ["Bash(/home/jo b/x.py:*)"]);
        assert_eq!(
            script_rules(r"C:\m\x.py"),
            [
                r"Bash(C:\m\x.py:*)", "Bash(C:/m/x.py:*)", "Bash(/c/m/x.py:*)",
                r"PowerShell(python C:\m\x.py:*)", r"PowerShell(python 'C:\m\x.py':*)", r#"PowerShell(python "C:\m\x.py":*)"#,
                "PowerShell(python C:/m/x.py:*)", "PowerShell(python 'C:/m/x.py':*)", r#"PowerShell(python "C:/m/x.py":*)"#,
            ]
        );
        assert_eq!(
            script_rules(r"C:\Jo B\x.py"),
            [
                r"Bash('C:\Jo B\x.py':*)", r#"Bash("C:\Jo B\x.py":*)"#, "Bash('C:/Jo B/x.py':*)", r#"Bash("C:/Jo B/x.py":*)"#, "Bash('/c/Jo B/x.py':*)", r#"Bash("/c/Jo B/x.py":*)"#,
                r"PowerShell(python 'C:\Jo B\x.py':*)", r#"PowerShell(python "C:\Jo B\x.py":*)"#, "PowerShell(python 'C:/Jo B/x.py':*)", r#"PowerShell(python "C:/Jo B/x.py":*)"#,
            ]
        );
    }

    #[test]
    fn claude_is_the_native_installers_program_on_windows_and_a_bare_name_is_looked_up() {
        let dir = tempfile::tempdir().unwrap();
        let home = Path::new("/h");
        assert_eq!(claude_program(false, None, None, home), "claude");
        assert_eq!(claude_program(false, Some("x".into()), None, home), "x");
        let native = home.join(".local").join("bin").join("claude.exe").to_string_lossy().into_owned();
        assert_eq!(claude_program(true, None, None, home), native);
        assert_eq!(claude_program(true, Some(" ".into()), None, home), native);
        assert_eq!(claude_program(true, Some("/opt/claude".into()), None, home), "/opt/claude");
        let path = Some(dir.path().as_os_str().to_owned());
        assert_eq!(claude_program(true, Some("claude".into()), path.clone(), home), "claude");
        std::fs::write(dir.path().join("claude.cmd"), "").unwrap();
        assert_eq!(claude_program(true, Some("claude".into()), path, home), dir.path().join("claude.cmd").to_string_lossy());
    }

    #[test]
    fn la_poste_is_off_unless_on_and_finds_its_binary() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(parse_laposte(None, None, home.path()), Ok(None));
        assert_eq!(parse_laposte(Some(" "), None, home.path()), Ok(None));
        assert_eq!(parse_laposte(Some("off"), Some("/x"), home.path()), Ok(None));
        assert!(parse_laposte(Some("yes"), None, home.path()).unwrap_err().contains("on, or off"));
        assert_eq!(parse_laposte(Some("on"), None, home.path()).unwrap().unwrap().bin, None);
        assert_eq!(parse_laposte(Some("on"), Some("/opt/laposte"), home.path()).unwrap().unwrap().bin, Some(PathBuf::from("/opt/laposte")));
        let company = home.path().join(LAPOSTE_BINS[1]);
        std::fs::create_dir_all(company.parent().unwrap()).unwrap();
        std::fs::write(&company, "").unwrap();
        let on = parse_laposte(Some("on"), None, home.path()).unwrap().unwrap();
        assert_eq!(on.bin, Some(company));
        assert_eq!((on.retry_ms, on.busy_retry_ms, on.poll_ms, on.arm_ms), (2000, 5000, 30_000, 5000));
    }

    #[test]
    fn the_permission_judge_is_nier_by_default_and_external_refuses_the_window_questions() {
        assert_eq!(parse_permission_judge(None, None), Ok(PermissionJudge::Nier));
        assert_eq!(parse_permission_judge(Some(" "), Some("fenetre")), Ok(PermissionJudge::Nier));
        assert_eq!(parse_permission_judge(Some("nier"), Some("fenetre")), Ok(PermissionJudge::Nier));
        assert_eq!(parse_permission_judge(Some("external"), None), Ok(PermissionJudge::External));
        assert_eq!(parse_permission_judge(Some("external"), Some("conversation")), Ok(PermissionJudge::External));
        assert!(parse_permission_judge(Some("external"), Some("fenetre")).unwrap_err().contains("KEEPERS_GARDE_FOU_QUESTIONS=fenetre"));
        assert!(parse_permission_judge(Some("garde-fou"), None).unwrap_err().contains("nier (default) or external"));
        assert_eq!((PermissionJudge::Nier.hook_matcher(), PermissionJudge::External.hook_matcher()), ("*", "AskUserQuestion"));
        assert_eq!((PermissionJudge::Nier.new_topic_mode(), PermissionJudge::External.new_topic_mode()), ("auto", "default"));
    }
}
