//! `nier setup install`: a list of actions, each planned only when its result is not there yet.

use super::registry::{self, REG_EXPAND_SZ, REG_SZ};
use super::{FEED_URL, Places, USAGE, add_entry, probe, shortcut};
use crate::cli::win::service::{self as supervisor, Verb};
use crate::cli::win::supervisor::env;
use crate::platform::{files, service};
use crate::services::migrate::trust;
use crate::services::procs::{ProcFs, ProcessLister, claude_processes};
use crate::services::{folder_trust, update};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SETTING: &str = "NIER_UPDATE_URL";
const TRUST_VERIFY_WAIT: Duration = Duration::from_millis(500);
const SUPERVISOR_WAIT: Duration = Duration::from_secs(15);
const HEALTH_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq)]
pub struct Options {
    pub from: Option<PathBuf>,
    pub update_url: Option<String>,
    pub desktop: bool,
    pub mcp: Option<bool>,
    pub dry_run: bool,
}

impl Options {
    pub fn parse<'a>(mut words: impl Iterator<Item = &'a String>) -> Result<Self, String> {
        let mut options = Self { from: None, update_url: None, desktop: true, mcp: None, dry_run: false };
        while let Some(word) = words.next() {
            match word.as_str() {
                "--from" => options.from = Some(words.next().ok_or(USAGE)?.into()),
                "--update-url" => options.update_url = Some(words.next().ok_or(USAGE)?.trim_end_matches('/').to_string()),
                "--no-desktop" => options.desktop = false,
                "--mcp" => options.mcp = Some(true),
                "--no-mcp" => options.mcp = Some(false),
                "--dry-run" => options.dry_run = true,
                _ => return Err(USAGE.into()),
            }
        }
        Ok(options)
    }
}

/// The release the files come from: the installed one, else the unpacked archive.
struct Release {
    dir: PathBuf,
    build: String,
    installed: bool,
}

impl Release {
    fn build_of(dir: &Path) -> anyhow::Result<String> {
        let file = dir.join("BUILD");
        let build = std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("cannot read {}: {e}", file.display()))?;
        let build = build.trim();
        let plain = !build.starts_with('.') && build.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if build.is_empty() || !plain {
            anyhow::bail!("{} does not hold a valid build", file.display());
        }
        Ok(build.to_string())
    }

    fn find(places: &Places, options: &Options) -> anyhow::Result<Self> {
        if places.nier().is_file() {
            let dir = places.current();
            return Ok(Self { build: Self::build_of(&dir)?, dir, installed: true });
        }
        let dir = match &options.from {
            Some(dir) => std::path::absolute(dir)?,
            None => std::env::current_exe()?.parent().map(Path::to_path_buf).ok_or_else(|| anyhow::anyhow!("this program has no folder"))?,
        };
        for stem in ["nier", "nierw"] {
            if !dir.join(files::exe_name(stem)).is_file() {
                anyhow::bail!("{} holds no {}", dir.display(), files::exe_name(stem));
            }
        }
        Ok(Self { build: Self::build_of(&dir)?, dir, installed: false })
    }

    /// Where the release is once installed.
    fn target(&self, places: &Places) -> PathBuf {
        places.lib().join("releases").join(&self.build)
    }
}

enum Action {
    Release,
    Current,
    Program(&'static str),
    CommandFile,
    Entry,
    Path { list: String, kind: u32 },
    Settings(String),
    Private,
    Trust,
    Shortcut,
    NoShortcut,
    AtLogin,
    McpAdd(PathBuf),
    McpRemove(PathBuf),
}

impl Action {
    fn label(&self, places: &Places, release: &Release) -> String {
        let short = |p: PathBuf| places.short(&p);
        match self {
            Self::Release => format!("install release {} into {}", release.build, short(release.target(places))),
            Self::Current => format!("point {} at release {}", short(places.current()), release.build),
            Self::Program(stem) => format!("copy {}", short(places.program(stem))),
            Self::CommandFile => format!("write {}", short(places.command_file())),
            Self::Entry => "add Nier to Settings > Apps".into(),
            Self::Path { .. } => format!("add {} to your PATH", short(places.bin())),
            Self::Settings(_) => format!("add {SETTING} to {}", short(places.settings_file())),
            Self::Private => format!("make {} private", short(places.settings_file())),
            Self::Trust => format!("trust the topics, scratch and repos folders in {}", short(places.claude_json())),
            Self::Shortcut => "add the Start menu shortcut".into(),
            Self::NoShortcut => "remove the Start menu shortcut".into(),
            Self::AtLogin => "start Nier at login".into(),
            Self::McpAdd(_) => "register nier in your Claude Code (user scope)".into(),
            Self::McpRemove(_) => "remove nier from your Claude Code (user scope)".into(),
        }
    }

    async fn apply(&self, places: &mut Places, release: &Release) -> anyhow::Result<()> {
        match self {
            Self::Release => copy_release(&release.dir, &release.target(places))?,
            Self::Current => files::replace_dir_link(&release.target(places), &places.current())?,
            Self::Program(stem) => update::install_program(&places.lib(), &places.current(), stem)?,
            Self::CommandFile => {
                std::fs::create_dir_all(places.bin())?;
                std::fs::write(places.command_file(), places.command_text())?;
            }
            Self::Entry => write_entry(places)?,
            Self::Path { list, kind } => add_path(places, list, *kind)?,
            Self::Settings(url) => add_setting(places, url)?,
            Self::Private => files::restrict(&places.settings_file())?,
            Self::Trust => trust_folders(places)?,
            Self::Shortcut => shortcut::write(&places.shortcut(), &places.program("nier-client"), registry::NAME)?,
            Self::NoShortcut => std::fs::remove_file(places.shortcut())?,
            Self::AtLogin => places.registry.set_text(registry::RUN_KEY, registry::NAME, REG_SZ, &places.run_command())?,
            Self::McpAdd(claude) => {
                let nier = places.nier().to_string_lossy().into_owned();
                run_claude(claude, &["mcp", "add", "-s", "user", "nier", "--", &nier, "mcp"]).await?;
            }
            Self::McpRemove(claude) => run_claude(claude, &["mcp", "remove", "nier", "-s", "user"]).await?,
        }
        Ok(())
    }
}

async fn run_claude(claude: &Path, args: &[&str]) -> anyhow::Result<()> {
    probe::output(claude, args, None).await.map(drop).ok_or_else(|| anyhow::anyhow!("{} {} failed", claude.display(), args.join(" ")))
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The release appears under its name only when complete.
fn copy_release(from: &Path, to: &Path) -> anyhow::Result<()> {
    if to.join(files::exe_name("nier")).is_file() {
        return Ok(());
    }
    if to.exists() {
        anyhow::bail!("{} exists without a {}: remove it and install again", to.display(), files::exe_name("nier"));
    }
    let mut name = to.as_os_str().to_owned();
    name.push(".tmp");
    let fresh = PathBuf::from(name);
    if fresh.exists() {
        std::fs::remove_dir_all(&fresh)?;
    }
    copy_tree(from, &fresh)?;
    files::rename_retrying(&fresh, to)?;
    Ok(())
}

fn entry_values(places: &Places) -> [(&'static str, String); 6] {
    [
        ("DisplayName", registry::NAME.into()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("Publisher", registry::NAME.into()),
        ("InstallLocation", places.lib().to_string_lossy().into_owned()),
        ("UninstallString", places.uninstall_command()),
        ("DisplayIcon", places.program("nier-client").to_string_lossy().into_owned()),
    ]
}

fn write_entry(places: &Places) -> io::Result<()> {
    for (name, value) in entry_values(places) {
        places.registry.set_text(registry::UNINSTALL_KEY, name, REG_SZ, &value)?;
    }
    places.registry.set_number(registry::UNINSTALL_KEY, "NoModify", 1)?;
    places.registry.set_number(registry::UNINSTALL_KEY, "NoRepair", 1)
}

fn add_path(places: &Places, list: &str, kind: u32) -> io::Result<()> {
    let entry = places.bin().to_string_lossy().into_owned();
    if places.entry_is_ours()? {
        places.registry.set_text(registry::UNINSTALL_KEY, registry::ADDED_PATH_VALUE, REG_SZ, &entry)?;
    }
    places.registry.set_text(registry::ENVIRONMENT_KEY, registry::PATH_VALUE, kind, &add_entry(list, &entry))?;
    registry::broadcast_environment();
    Ok(())
}

fn settings_text(places: &Places) -> anyhow::Result<String> {
    match std::fs::read_to_string(places.settings_file()) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow::anyhow!("cannot read {}: {e}", places.settings_file().display())),
    }
}

/// Every line already there stays; the file is private afterwards.
fn add_setting(places: &mut Places, url: &str) -> anyhow::Result<()> {
    let mut text = settings_text(places)?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{SETTING}={url}\n"));
    let file = places.settings_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    files::write_private(&file, text.as_bytes())?;
    places.env = env::build(&places.home)?;
    Ok(())
}

fn trust_folders(places: &Places) -> anyhow::Result<()> {
    let claude_json = places.claude_json();
    if claude_json.is_file() {
        trust::backup(&claude_json, time::OffsetDateTime::now_utc().unix_timestamp())?;
    }
    for folder in places.trusted_folders() {
        std::fs::create_dir_all(&folder)?;
        folder_trust::ensure(&claude_json, &folder.to_string_lossy(), false, TRUST_VERIFY_WAIT)?;
    }
    Ok(())
}

fn differs(source: &Path, installed: &Path) -> bool {
    source.is_file() && !update::same_bytes(source, installed)
}

fn plan_files(places: &Places, release: &Release, actions: &mut Vec<Action>, notes: &mut Vec<String>) -> anyhow::Result<()> {
    if !release.installed {
        actions.push(Action::Release);
        actions.push(Action::Current);
    }
    for stem in ["nierw", "nier-client"] {
        if differs(&release.dir.join(files::exe_name(stem)), &places.program(stem)) {
            actions.push(Action::Program(stem));
        }
    }
    match std::fs::read_to_string(places.command_file()) {
        Ok(text) if text == places.command_text() => {}
        Ok(text) if !places.command_is_ours(&text) => notes.push(format!("{} is not Nier's: left as is", places.short(&places.command_file()))),
        Ok(_) => actions.push(Action::CommandFile),
        Err(e) if e.kind() == io::ErrorKind::NotFound => actions.push(Action::CommandFile),
        Err(e) => notes.push(format!("{} cannot be read ({e}): left as is", places.short(&places.command_file()))),
    }
    Ok(())
}

fn plan_registry(places: &Places, actions: &mut Vec<Action>, notes: &mut Vec<String>) -> anyhow::Result<()> {
    let registry = &places.registry;
    if !places.entry_is_ours()? {
        notes.push("the Nier entry of Settings > Apps belongs to another folder: left as is".into());
    } else {
        for (name, value) in entry_values(places) {
            if registry.text(registry::UNINSTALL_KEY, name)?.as_deref() != Some(value.as_str()) {
                actions.push(Action::Entry);
                break;
            }
        }
    }
    let (kind, list) = registry.get(registry::ENVIRONMENT_KEY, registry::PATH_VALUE)?.unwrap_or((REG_EXPAND_SZ, String::new()));
    if !list.split(';').any(|e| places.names(e, &places.bin())) {
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            anyhow::bail!("your PATH variable is not text (registry type {kind}): add {} to it yourself", places.bin().display());
        }
        actions.push(Action::Path { list, kind });
    }
    Ok(())
}

fn plan_settings(places: &Places, options: &Options, actions: &mut Vec<Action>, notes: &mut Vec<String>) -> anyhow::Result<()> {
    let (vars, _) = env::parse(&settings_text(places)?);
    let present = vars.iter().find(|(name, _)| name.eq_ignore_ascii_case(SETTING));
    match present {
        None => actions.push(Action::Settings(options.update_url.clone().unwrap_or_else(|| FEED_URL.into()))),
        Some((_, value)) => {
            if options.update_url.as_ref().is_some_and(|url| url != value.trim_end_matches('/')) {
                notes.push(format!("{SETTING} already set in nier.env: kept the file's value"));
            }
            if !files::is_private(&places.settings_file())? {
                actions.push(Action::Private);
            }
        }
    }
    let claude_json = places.claude_json();
    let folders = places.trusted_folders();
    if !folder_trust::missing(&claude_json, &folders.iter().collect::<Vec<_>>())?.is_empty() {
        if claude_processes(&ProcFs.processes(), std::process::id()).is_empty() {
            actions.push(Action::Trust);
        } else {
            notes.push("folders not trusted yet: quit Claude Code, then run nier setup install again".into());
        }
    }
    Ok(())
}

fn plan_desktop(places: &Places, options: &Options, release: &Release, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    let present = places.shortcut().exists();
    if !options.desktop {
        if present && places.shortcut_is_ours() {
            actions.push(Action::NoShortcut);
        }
        return;
    }
    if !release.dir.join(files::exe_name("nier-client")).is_file() {
        notes.push("this release has no desktop client".into());
        return;
    }
    if !present {
        actions.push(Action::Shortcut);
    } else if !places.shortcut_is_ours() {
        notes.push("the Start menu shortcut Nier.lnk starts another program: left as is".into());
    }
    if probe::webview_version(&places.registry).is_none() {
        notes.push(format!("the desktop app needs Microsoft Edge WebView2: {}", probe::WEBVIEW_LINK));
    }
}

fn plan_login(places: &Places, actions: &mut Vec<Action>, notes: &mut Vec<String>) -> io::Result<()> {
    match places.registry.text(registry::RUN_KEY, registry::NAME)? {
        Some(value) if value == places.run_command() => {}
        Some(value) if !places.runs_ours(&value) => notes.push("the login entry named Nier starts another program: left as is".into()),
        _ => actions.push(Action::AtLogin),
    }
    Ok(())
}

async fn plan_mcp(places: &Places, options: &Options, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    let Some(claude) = probe::claude(&places.env, &places.home) else {
        notes.push("Claude Code not found: install it and sign in, then run nier setup install again".into());
        return;
    };
    let ours = places.nier();
    match (probe::mcp_command(&claude).await, options.mcp) {
        (Some(command), Some(false)) if super::same(&command, &ours) => actions.push(Action::McpRemove(claude)),
        (Some(command), _) if !super::same(&command, &ours) => notes.push(format!("MCP server nier uses another command ({command}): left as is")),
        (None, choice) if choice != Some(false) => actions.push(Action::McpAdd(claude)),
        _ => {}
    }
}

async fn plan(places: &Places, options: &Options, release: &Release, notes: &mut Vec<String>) -> anyhow::Result<Vec<Action>> {
    let mut actions = Vec::new();
    plan_files(places, release, &mut actions, notes)?;
    plan_registry(places, &mut actions, notes)?;
    plan_settings(places, options, &mut actions, notes)?;
    plan_desktop(places, options, release, &mut actions, notes);
    plan_login(places, &mut actions, notes)?;
    plan_mcp(places, options, &mut actions, notes).await;
    Ok(actions)
}

async fn until_supervisor(places: &Places, up: bool) -> anyhow::Result<()> {
    let deadline = tokio::time::Instant::now() + SUPERVISOR_WAIT;
    while supervisor::send(&places.home, Verb::Status).await.map(|r| r.is_some()).unwrap_or(!up) != up {
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!("nierw.exe did not {}", if up { "come up" } else { "end" });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

async fn ask(places: &Places, verb: Verb) -> anyhow::Result<()> {
    match supervisor::send(&places.home, verb).await? {
        Some(reply) if !reply.ok => anyhow::bail!(reply.error.unwrap_or_else(|| "the supervisor refused".into())),
        _ => Ok(()),
    }
}

/// Brings the server up, or restarts it on what changed; true when it did something.
async fn start(places: &Places, changed: bool) -> anyhow::Result<bool> {
    let (verb, words) = match supervisor::send(&places.home, Verb::Status).await? {
        None => {
            println!("start Nier");
            let program = places.program("nierw");
            service::spawn_detached(&program).map_err(|e| anyhow::anyhow!("cannot start {}: {e}", program.display()))?;
            until_supervisor(places, true).await?;
            return Ok(true);
        }
        Some(reply) if reply.pid.is_none() => (Verb::Start, "start Nier"),
        Some(_) if changed => (Verb::Restart, "restart Nier"),
        Some(_) => return Ok(false),
    };
    println!("{words}");
    ask(places, verb).await?;
    Ok(true)
}

/// The build of the server that answers.
async fn answer(places: &Places) -> anyhow::Result<String> {
    let address = places.address();
    let deadline = tokio::time::Instant::now() + HEALTH_WAIT;
    loop {
        if let Some(body) = probe::health(&address).await {
            return Ok(body["build"].as_str().unwrap_or_default().to_string());
        }
        if tokio::time::Instant::now() >= deadline {
            let log = places.data()[3].join("logs").join("serve.log");
            anyhow::bail!("Nier did not answer http://{address}/api/health within {} s: see {}", HEALTH_WAIT.as_secs(), log.display());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn say(notes: &[String]) {
    notes.iter().for_each(|n| println!("note: {n}"));
}

pub async fn run(places: &mut Places, options: &Options) -> anyhow::Result<()> {
    if update::in_progress(&places.lib()) {
        anyhow::bail!("an update is running: try again when it has ended");
    }
    let release = Release::find(places, options)?;
    let mut notes = Vec::new();
    if release.installed {
        notes.push(format!("installed: release {} (nier update apply changes versions)", release.build));
    }
    let actions = plan(places, options, &release, &mut notes).await?;
    let running = supervisor::send(&places.home, Verb::Status).await?.is_some();
    if options.dry_run {
        actions.iter().for_each(|a| println!("would: {}", a.label(places, &release)));
        if !running {
            println!("would: start Nier");
        }
        say(&notes);
        println!("dry run, nothing changed");
        return Ok(());
    }
    // The supervisor is replaced only while it is away.
    if running && actions.iter().any(|a| matches!(a, Action::Program("nierw"))) {
        println!("stop Nier");
        ask(places, Verb::Quit).await?;
        until_supervisor(places, false).await?;
    }
    for action in &actions {
        println!("{}", action.label(places, &release));
        action.apply(places, &release).await.map_err(|e| anyhow::anyhow!("{}: {e}", action.label(places, &release)))?;
    }
    let restart = actions.iter().any(|a| matches!(a, Action::Current | Action::Settings(_)));
    let started = start(places, restart).await?;
    let build = answer(places).await?;
    if actions.is_empty() && !started {
        println!("nothing to change");
    } else {
        println!("health: Nier answers, build {build}");
    }
    if build != release.build {
        notes.push(format!("the running build ({build}) is not the installed one ({}): restart Nier", release.build));
    }
    say(&notes);
    Ok(())
}
