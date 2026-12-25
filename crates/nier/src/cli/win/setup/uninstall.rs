//! `nier setup uninstall`: stops Nier, then undoes each action of install. Data stays unless `--purge` is given.

use super::{Places, probe, registry, remove_entry};
use crate::cli::win::service::{self as supervisor, Verb};
use crate::platform::term_wire::Request;
use crate::platform::{files, proc, term};
use crate::services::update;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const COPY_PREFIX: &str = "nier-uninstall-";
const PARENT_WAIT: Duration = Duration::from_secs(30);
const LOCK_WAIT: Duration = Duration::from_secs(10);
const ASIDE: &str = ".uninstall";

/// A program that just ended, or a scanner, can hold its file for a moment.
fn retried(path: &Path, mut work: impl FnMut() -> io::Result<()>) -> anyhow::Result<()> {
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match work() {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if Instant::now() >= deadline => anyhow::bail!("cannot remove {}: {e}", path.display()),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn remove_file(path: &Path) -> anyhow::Result<()> {
    retried(path, || std::fs::remove_file(path))
}

fn remove_tree(path: &Path) -> anyhow::Result<()> {
    retried(path, || std::fs::remove_dir_all(path))
}

/// The running program holds its own folder: a copy elsewhere does the work once this one has ended.
fn hand_over(purge: bool) -> anyhow::Result<()> {
    let me = std::process::id();
    let dir = std::env::temp_dir().join(format!("{COPY_PREFIX}{me}"));
    std::fs::create_dir_all(&dir)?;
    let copy = dir.join(files::exe_name("nier"));
    std::fs::copy(std::env::current_exe()?, &copy)?;
    println!("uninstalling");
    let mut command = Command::new(&copy);
    command.args(["setup", "uninstall", "--after", &me.to_string()]).current_dir(&dir);
    if purge {
        command.arg("--purge");
    }
    command.spawn().map_err(|e| anyhow::anyhow!("cannot start {}: {e}", copy.display()))?;
    Ok(())
}

/// The copy cannot delete itself: a command that waits for its end does.
fn discard_copy() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let Some(dir) = exe.parent().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(COPY_PREFIX))) else { return Ok(()) };
    let mut command = Command::new("cmd.exe");
    command.raw_arg(r#"/d /c ping -n 3 127.0.0.1 >nul & rmdir /s /q "%NIER_GONE%""#).env("NIER_GONE", dir).current_dir(std::env::temp_dir());
    command.creation_flags(crate::platform::service::CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.spawn().map(drop)
}

async fn shut_host_down() -> anyhow::Result<()> {
    match tokio::task::spawn_blocking(|| term::client::call(&Request::Shutdown)).await? {
        Ok(reply) if reply.ok => println!("stop the terminal host"),
        // A host with sessions refuses: it is ended with the other programs.
        Ok(_) => {}
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::Unsupported) => {}
        Err(e) => println!("note: the terminal host did not answer: {e}"),
    }
    Ok(())
}

async fn stop(places: &Places) -> anyhow::Result<()> {
    if let Some(reply) = supervisor::send(&places.home, Verb::Quit).await? {
        if !reply.ok {
            anyhow::bail!("cannot stop Nier: {}", reply.error.unwrap_or_default());
        }
        println!("stop Nier");
    }
    shut_host_down().await?;
    for dir in [places.lib(), places.under_home(&[".cache", "nier", "bin"])] {
        for exe in probe::end_all_under(&dir)? {
            println!("stop {}", places.short(&exe));
        }
    }
    Ok(())
}

fn is_release(dir: &Path) -> bool {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.join("BUILD").is_file() || dir.join(files::exe_name("nier")).is_file() || name.ends_with(".tmp") || name.ends_with(ASIDE)
}

/// A program setup could not end, an elevated one for instance, still runs from it.
fn set_aside(release: &Path, target: &Path) -> io::Result<()> {
    let deadline = Instant::now() + LOCK_WAIT;
    while update::runs_a_program(release) {
        if Instant::now() >= deadline {
            return Err(io::Error::other("it runs from there"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    files::rename_retrying(release, target)
}

/// Renames every release aside first: one that a program still runs from refuses, and then nothing is removed.
fn set_releases_aside(releases: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let found = match std::fs::read_dir(releases) {
        Ok(entries) => entries.collect::<io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    for dir in found.into_iter().map(|e| e.path()).filter(|p| p.is_dir() && is_release(p)) {
        let mut name = dir.as_os_str().to_owned();
        name.push(ASIDE);
        let target = PathBuf::from(name);
        if let Err(e) = set_aside(&dir, &target) {
            for (old, new) in aside.iter().rev() {
                std::fs::rename(new, old)?;
            }
            anyhow::bail!("a program still uses {}: close it, then uninstall again ({e})", dir.display());
        }
        aside.push((dir, target));
    }
    Ok(aside.into_iter().map(|(_, new)| new).collect())
}

fn is_own_file(name: &str) -> bool {
    ["nierw.", "nier-client."].iter().any(|p| name.starts_with(p)) || name == update::STATE_FILE || name == format!("{}.tmp", update::STATE_FILE) || name == format!("{}.part", update::TARBALL)
}

/// Removes what setup and the updater put in the folder, and the folder when nothing else is there.
fn remove_programs(places: &Places) -> anyhow::Result<()> {
    let lib = places.lib();
    if !lib.is_dir() {
        return Ok(());
    }
    let releases = lib.join("releases");
    let aside = set_releases_aside(&releases)?;
    println!("remove the programs in {}", places.short(&lib));
    for link in [places.current(), lib.join("current.new")] {
        if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
            std::fs::remove_dir(&link)?;
        }
    }
    for dir in aside {
        remove_tree(&dir)?;
    }
    remove_tree(&lib.join("host"))?;
    for entry in std::fs::read_dir(&lib)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && is_own_file(&entry.file_name().to_string_lossy()) {
            remove_file(&entry.path())?;
        }
    }
    for dir in [releases, lib] {
        // Fails when something that is not Nier's is inside, which then stays.
        if std::fs::remove_dir(&dir).is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
            println!("note: {} holds other files: kept", places.short(&dir));
        }
    }
    Ok(())
}

fn remove_path_entry(places: &Places) -> anyhow::Result<()> {
    let Some(added) = places.registry.text(registry::UNINSTALL_KEY, registry::ADDED_PATH_VALUE)? else { return Ok(()) };
    let Some((kind, list)) = places.registry.get(registry::ENVIRONMENT_KEY, registry::PATH_VALUE)? else { return Ok(()) };
    if std::fs::read_dir(places.bin()).is_ok_and(|mut entries| entries.next().is_some()) {
        println!("note: {} stays in your PATH: other programs are there", places.short(&places.bin()));
        return Ok(());
    }
    let left = remove_entry(&list, &added);
    if left == list {
        return Ok(());
    }
    println!("remove {} from your PATH", places.short(Path::new(&added)));
    if left.is_empty() {
        places.registry.delete_value(registry::ENVIRONMENT_KEY, registry::PATH_VALUE)?;
    } else {
        places.registry.set_text(registry::ENVIRONMENT_KEY, registry::PATH_VALUE, kind, &left)?;
    }
    registry::broadcast_environment();
    Ok(())
}

async fn unregister(places: &Places, shortcut_is_ours: bool) -> anyhow::Result<()> {
    if std::fs::read_to_string(places.command_file()).is_ok_and(|text| places.command_is_ours(&text)) {
        println!("remove {}", places.short(&places.command_file()));
        remove_file(&places.command_file())?;
    }
    if shortcut_is_ours {
        println!("remove the Start menu shortcut");
        remove_file(&places.shortcut())?;
    }
    if let Some(claude) = probe::claude(&places.env, &places.home) {
        if probe::mcp_command(&claude).await.is_some_and(|c| super::same(&c, &places.nier())) {
            println!("remove nier from your Claude Code (user scope)");
            if probe::output(&claude, &["mcp", "remove", "nier", "-s", "user"], None).await.is_none() {
                println!("note: claude mcp remove nier -s user failed: run it yourself");
            }
        }
    }
    if places.registry.text(registry::RUN_KEY, registry::NAME)?.is_some_and(|v| places.runs_ours(&v)) {
        println!("stop starting Nier at login");
        places.registry.delete_value(registry::RUN_KEY, registry::NAME)?;
    }
    Ok(())
}

/// Last, so that Settings can run uninstall again if anything above failed.
fn remove_entry_of_apps(places: &Places) -> anyhow::Result<()> {
    if places.entry_is_ours()? && places.registry.text(registry::UNINSTALL_KEY, "InstallLocation")?.is_some() {
        remove_path_entry(places)?;
        println!("remove Nier from Settings > Apps");
        places.registry.delete_key(registry::UNINSTALL_KEY)?;
    }
    Ok(())
}

pub async fn run(places: &Places, purge: bool, after: Option<u32>) -> anyhow::Result<()> {
    match after {
        Some(pid) => {
            let deadline = Instant::now() + PARENT_WAIT;
            while proc::start_time(pid).is_some() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        None if probe::is_under(&std::env::current_exe()?, &places.lib()) => return hand_over(purge),
        None => {}
    }
    if update::in_progress(&places.lib()) {
        anyhow::bail!("an update is running: try again when it has ended");
    }
    stop(places).await?;
    // Read while the program it starts is still there.
    let shortcut_is_ours = places.shortcut_is_ours();
    remove_programs(places)?;
    unregister(places, shortcut_is_ours).await?;
    remove_entry_of_apps(places)?;
    if purge {
        for dir in places.data() {
            println!("remove {}", places.short(&dir));
            remove_tree(&dir)?;
        }
        println!("Nier and its data are removed");
    } else {
        let kept = places.data().map(|d| places.short(&d)).join(", ");
        println!("Nier is uninstalled. Your data is kept: {kept}");
    }
    if after.is_some() {
        discard_copy()?;
    }
    Ok(())
}
