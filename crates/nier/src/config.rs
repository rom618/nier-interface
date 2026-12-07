use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub db_path: PathBuf,
    pub http_addr: String,
    pub socket_path: PathBuf,
    pub topics_dir: PathBuf,
    pub scratch_dir: PathBuf,
    pub large_file_bytes: u64,
    pub legacy_issues_dir: PathBuf,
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
    pub ciel_url: String,
    pub signin_user: String,
    pub claude_bin: String,
    pub default_model: String,
    pub default_effort: String,
    pub idle_swap_secs: i64,
    pub chat_idle_clear_secs: i64,
    pub stuck_secs: i64,
    pub background_wait_ms: u64,
    pub bootstrap_wait_ms: u64,
    pub undelivered_secs: i64,
    pub bug_repeat_secs: i64,
    pub docs_repos: Vec<PathBuf>,
    pub docs_pull: bool,
    pub reader_repos: Vec<(String, PathBuf)>,
    pub todo_owner: String,
    pub polkit_agent: Option<bool>,
    pub warm_dir: PathBuf,
    pub worker_plugin_dirs: Vec<PathBuf>,
    pub rate_limits_path: PathBuf,
    pub aether_url: String,
    pub aether_key_path: PathBuf,
    pub warm_wait_secs: u64,
    pub sort_model: String,
    pub sort_weekly: bool,
    pub hold_engines: Vec<String>,
    pub held_flush_secs: i64,
    pub gate_secret: Option<String>,
    pub extra_http_addr: Option<String>,
    pub mirror: bool,
    pub web_dir: Option<PathBuf>,
    pub mirror_config_path: PathBuf,
    pub mirror_state_path: PathBuf,
    pub mirror_tmp_dir: PathBuf,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn worker_plugin_dirs(env: Option<String>) -> Vec<PathBuf> {
    match env {
        Some(v) => v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        None => bundled_plugins(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods")),
    }
}

pub fn bundled_plugins(mods: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(mods) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join(".claude-plugin/plugin.json").is_file()).filter_map(|p| p.canonicalize().ok()).collect();
    dirs.sort();
    dirs
}

pub fn plugin_script_rules(plugin_dirs: &[PathBuf]) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut rules = Vec::new();
    for dir in plugin_dirs {
        let Ok(skills) = std::fs::read_dir(dir.join("skills")) else { continue };
        let mut scripts: Vec<PathBuf> = skills
            .filter_map(|e| e.ok())
            .filter_map(|e| std::fs::read_dir(e.path().join("scripts")).ok())
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false))
            .collect();
        scripts.sort();
        rules.extend(scripts.iter().map(|p| format!("Bash({}:*)", p.to_string_lossy())));
    }
    rules
}

fn env_path(name: &str, default: impl FnOnce() -> PathBuf) -> PathBuf {
    std::env::var_os(name).map(PathBuf::from).unwrap_or_else(default)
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
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir());
        let data = home.join(".local/share/nier");
        let db_path = env_path("NIER_DB", || data.join("nier.db"));
        Self {
            db_path: db_path.clone(),
            http_addr: std::env::var("NIER_HTTP").unwrap_or_else(|_| "127.0.0.1:7340".into()),
            socket_path: env_path("NIER_SOCKET", || runtime.join("nier/nier.sock")),
            topics_dir: env_path("NIER_TOPICS", || data.join("topics")),
            scratch_dir: env_path("NIER_SCRATCH", || home.join(".cache/nier/topics")),
            large_file_bytes: 50 * 1024 * 1024,
            legacy_issues_dir: env_path("NIER_LEGACY_ISSUES", || home.join("claude/issues")),
            upload_max_bytes: 500 * 1024 * 1024,
            raw_max_bytes: 50 * 1024 * 1024,
            client_token_path: env_path("NIER_CLIENT_TOKEN", || home.join(".local/state/nier/client-token")),
            claude_projects_dir: env_path("NIER_CLAUDE_PROJECTS", || home.join(".claude/projects")),
            pi_sessions_dir: env_path("NIER_PI_SESSIONS", || home.join(".pi/agent/sessions")),
            codex_sessions_dirs: std::env::var("NIER_CODEX_SESSIONS").map(|v| v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect()).unwrap_or_else(|_| vec![home.join(".codex/sessions"), home.join(".codex/archived_sessions")]),
            private_paths_file: env_path("NIER_PRIVATE_PATHS", || home.join(".config/nier/private-paths.txt")),
            mirrors_file: env_path("NIER_AGENT_RESUME_MIRRORS", || std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state")).join("agent-resume/mirrors.json")),
            claude_json_path: env_path("NIER_CLAUDE_JSON", || home.join(".claude.json")),
            workers_dir: env_path("NIER_WORKERS_DIR", || db_path.parent().map(|p| p.join("workers")).unwrap_or_else(|| data.join("workers"))),
            dsn_path: env_path("NIER_CIEL_DSN", || home.join(".config/nier/ciel-dsn")),
            ciel_url: std::env::var("NIER_CIEL_URL").unwrap_or_else(|_| "https://ciel.wuling.dev".into()),
            signin_user: std::env::var("NIER_SIGNIN_USER").unwrap_or_else(|_| "rom".into()),
            claude_bin: std::env::var("NIER_CLAUDE_BIN").unwrap_or_else(|_| "claude".into()),
            default_model: std::env::var("NIER_MODEL").unwrap_or_else(|_| "opus".into()),
            default_effort: std::env::var("NIER_EFFORT").unwrap_or_else(|_| "medium".into()),
            idle_swap_secs: std::env::var("NIER_IDLE_SWAP_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(55 * 60),
            chat_idle_clear_secs: std::env::var("NIER_CHAT_IDLE_CLEAR_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(3600),
            stuck_secs: 20 * 60,
            background_wait_ms: 3000,
            bootstrap_wait_ms: 60_000,
            undelivered_secs: 30,
            bug_repeat_secs: 3600,
            docs_repos: std::env::var("NIER_DOCS_REPOS").map(|v| v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect()).unwrap_or_else(|_| vec![PathBuf::from("/opt/overseer"), home.join("Playground/9s")]),
            docs_pull: true,
            reader_repos: vec![
                ("nier".to_string(), env_path("NIER_READER_NIER", || PathBuf::from("/opt/nier"))),
                ("overseer".to_string(), env_path("NIER_READER_OVERSEER", || PathBuf::from("/opt/overseer"))),
                ("9s".to_string(), env_path("NIER_READER_9S", || home.join("Playground/9s"))),
            ],
            polkit_agent: std::env::var("NIER_POLKIT_AGENT").ok().and_then(|v| match v.trim() {
                "1" | "true" | "yes" => Some(true),
                "0" | "false" | "no" => Some(false),
                _ => None,
            }),
            warm_dir: env_path("NIER_WARM_DIR", || runtime.join("cache-keepalive-fork")),
            worker_plugin_dirs: worker_plugin_dirs(std::env::var("NIER_WORKER_PLUGIN_DIRS").ok()),
            rate_limits_path: env_path("NIER_RATE_LIMITS", || home.join(".claude/claude-rate-limits.json")),
            aether_url: std::env::var("NIER_AETHER_URL").unwrap_or_else(|_| "https://aether.wuling.dev".into()),
            aether_key_path: env_path("NIER_AETHER_KEY", || home.join(".config/aether/key")),
            warm_wait_secs: 90,
            hold_engines: std::env::var("NIER_HOLD_ENGINES").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
            held_flush_secs: 120,
            gate_secret: gate_secret(std::env::var("NIER_GATE_SECRET").ok(), &env_path("NIER_GATE_SECRET_FILE", || home.join(".config/nier/gate-secret"))),
            extra_http_addr: std::env::var("NIER_HTTP_EXTRA").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
            mirror_config_path: env_path("NIER_MIRROR_CONFIG", || home.join(".config/nier/mirror.json")),
            mirror_state_path: env_path("NIER_MIRROR_STATE", || home.join(".local/state/nier/mirror-state")),
            mirror_tmp_dir: env_path("NIER_MIRROR_TMP", || home.join(".cache/nier/mirror")),
            web_dir: std::env::var_os("NIER_WEB_DIR").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()).or_else(|| Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../client/dist"))).filter(|p| p.join("index.html").is_file())),
            mirror: std::env::args().nth(1).as_deref() == Some("serve") && std::env::args().any(|a| a == "--mirror"),
            sort_weekly: std::env::var("NIER_SORT_WEEKLY").is_ok_and(|v| v == "1"),
            sort_model: std::env::var("NIER_SORT_MODEL").unwrap_or_else(|_| "opus".into()),
            todo_owner: std::env::var("NIER_TODO_OWNER").ok().filter(|v| !v.is_empty()).or_else(|| std::env::var("USER").ok().filter(|v| !v.is_empty())).unwrap_or_else(|| "rom".into()),
        }
    }

    pub fn for_dir(dir: &std::path::Path) -> Self {
        let mut c = Self::from_env();
        c.db_path = dir.join("nier.db");
        c.socket_path = dir.join("run/nier.sock");
        c.topics_dir = dir.join("topics");
        c.scratch_dir = dir.join("scratch");
        c.legacy_issues_dir = dir.join("issues");
        c.client_token_path = dir.join("state/client-token");
        c.claude_projects_dir = dir.join("projects");
        c.pi_sessions_dir = dir.join("pi-sessions");
        c.codex_sessions_dirs = vec![dir.join("codex-sessions"), dir.join("codex-archived")];
        c.private_paths_file = dir.join("private-paths.txt");
        c.mirrors_file = dir.join("mirrors.json");
        c.claude_json_path = dir.join("claude.json");
        c.workers_dir = dir.join("workers");
        c.hold_engines = Vec::new();
        c.dsn_path = dir.join("ciel-dsn");
        c.docs_repos = vec![dir.join("docs")];
        c.docs_pull = false;
        c.reader_repos = ["nier", "overseer", "9s"].iter().map(|n| (n.to_string(), dir.join("repos").join(n))).collect();
        c.todo_owner = "rom".into();
        c.warm_dir = dir.join("warm");
        c.worker_plugin_dirs = Vec::new();
        c.rate_limits_path = dir.join("rate-limits.json");
        c.aether_key_path = dir.join("aether-key");
        c.warm_wait_secs = 3;
        c.gate_secret = None;
        c.extra_http_addr = None;
        c.mirror = false;
        c.web_dir = None;
        c.mirror_config_path = dir.join("mirror.json");
        c.mirror_state_path = dir.join("mirror-state");
        c.mirror_tmp_dir = dir.join("mirror-tmp");
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn worker_plugins_default_to_the_bundled_mod_and_an_empty_env_turns_them_off() {
        let bundled = worker_plugin_dirs(None);
        let names: Vec<_> = bundled.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["keepalive-fork", "nier"]);
        let rules = plugin_script_rules(&bundled);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].starts_with("Bash(/") && rules[0].ends_with("/mods/nier/skills/nier/scripts/agent-client.py:*)"), "{rules:?}");
        assert!(worker_plugin_dirs(Some(String::new())).is_empty());
        assert_eq!(worker_plugin_dirs(Some("/a:/b".into())), [PathBuf::from("/a"), PathBuf::from("/b")]);
    }
}
