use crate::AppState;
use crate::db::items::{self as q, FailedRun, ItemRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{self, ItemView};
use crate::services::procs;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(200);
const WRAPPER: &str = r#"end=$1; shift; "$@"; code=$?; printf %s "$code" > "$end.tmp" && mv "$end.tmp" "$end""#;
const DISMISSED: &str = "Error executing command as another user: Request dismissed";
const LOST: &str = "Nier restarted while it ran, so how it ended is unknown; read its log before running it again";

#[derive(Serialize, Deserialize)]
struct Wrapper {
    pid: u32,
    start: u64,
    again: Option<FailedRun>,
}

struct Run {
    item_id: i64,
    file: PathBuf,
    log: PathBuf,
    sudo: bool,
    again: Option<FailedRun>,
}

impl Run {
    fn end_file(&self) -> PathBuf {
        self.file.with_extension("end")
    }

    fn code(&self) -> Option<Option<i64>> {
        std::fs::read_to_string(self.end_file()).ok().map(|s| s.trim().parse().ok())
    }

    fn forget(&self) {
        for ext in ["run", "end", "end.tmp", "prev"] {
            let _ = std::fs::remove_file(self.file.with_extension(ext));
        }
    }
}

enum Outcome {
    Exit(Option<i64>),
    Unknown,
}

pub fn password_dismissed(sudo: bool, code: Option<i64>, log: &str) -> bool {
    sudo && code == Some(126) && log.lines().rev().map(str::trim).find(|l| !l.is_empty()) == Some(DISMISSED)
}

pub fn runs_dir(state: &AppState) -> PathBuf {
    state.config.db_path.parent().unwrap_or(Path::new(".")).join("script-runs")
}

fn runs_of(dir: &Path, item_id: i64) -> Vec<PathBuf> {
    let prefix = format!("{item_id}-");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "run") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&prefix)))
        .collect();
    found.sort();
    found
}

pub fn polkit_agent_running() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    rd.filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit())).any(|e| {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if is_agent_comm(&comm) {
            return true;
        }
        let mine = std::fs::metadata(e.path()).map(|m| Some(m.uid()) == me).unwrap_or(false);
        mine && !is_helper_comm(&comm) && has_agent_library(&std::fs::read_to_string(e.path().join("maps")).unwrap_or_default())
    })
}

pub fn is_helper_comm(comm: &str) -> bool {
    matches!(comm.trim(), "pkexec" | "polkitd" | "pkcheck" | "pkaction" | "pkttyagent")
}

pub fn has_agent_library(maps: &str) -> bool {
    maps.lines().any(|l| l.contains("libpolkit-agent-1"))
}

pub fn is_agent_comm(comm: &str) -> bool {
    let comm = comm.trim().to_ascii_lowercase();
    (comm.contains("polkit") || comm.contains("policykit")) && comm != "polkitd"
}

pub fn log_path_for(script: &Path) -> PathBuf {
    script.with_extension("log")
}

pub async fn run(state: &AppState, item_id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?;
    if item.kind != "script" {
        return Err(ServiceError::BadRequest("only script items can run".into()));
    }
    let again = match (item.state.as_str(), item.run_state.as_deref()) {
        ("open", run) if run != Some("running") => None,
        ("closed", Some("failed")) => Some(failed_run(&item)),
        _ => return Err(taken()),
    };
    let cmd = PathBuf::from(item.cmd.clone().unwrap_or_default());
    if !cmd.is_absolute() {
        return Err(ServiceError::BadRequest("the script path is not absolute".into()));
    }
    if !cmd.is_file() {
        if again.is_some() {
            return Err(ServiceError::Conflict("the script file no longer exists; ask the agent for a new one".into()));
        }
        let note = format!("its script {} no longer exists; do not run it, make it again if it is still needed", cmd.display());
        return crate::services::item_actions::dismiss_script(state, item, note).await;
    }
    if item.sudo && !state.config.polkit_agent.unwrap_or_else(polkit_agent_running) {
        return Err(ServiceError::Conflict("no polkit authentication agent runs in this session; run the script in a terminal with sudo".into()));
    }
    let (run, log) = claim(state, &item, log_path_for(&cmd), again).await?;
    let view = items::publish(state, q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?).await?;
    let state = state.clone();
    tokio::spawn(async move { execute(state, run, cmd, item.topic_id, log).await });
    Ok(view)
}

fn taken() -> ServiceError {
    ServiceError::Conflict("script already ran or is running".into())
}

fn failed_run(item: &ItemRow) -> FailedRun {
    FailedRun { choice: item.choice.clone(), note: item.note.clone(), exit_code: item.exit_code, closed_line: item.closed_line.clone(), closed_by: item.closed_by.clone() }
}

async fn claim(state: &AppState, item: &ItemRow, log_path: PathBuf, again: Option<FailedRun>) -> ServiceResult<(Run, std::fs::File)> {
    let unwritable = |e| ServiceError::Conflict(format!("cannot write the log beside the script: {e}"));
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).map_err(unwritable)?;
    let dir = runs_dir(state);
    std::fs::create_dir_all(&dir).map_err(|e| ServiceError::Conflict(format!("cannot keep the run in Nier's state folder: {e}")))?;
    let file = dir.join(format!("{}-{}.run", item.id, now_ms()));
    let run = Run { item_id: item.id, file, log: log_path, sudo: item.sudo, again };
    let path = run.log.to_string_lossy();
    let claimed = match &run.again {
        Some(_) => q::restart_run(&state.pool, item.id, &path, now_ms()).await?,
        None => q::start_run(&state.pool, item.id, &path, now_ms()).await?,
    };
    if !claimed {
        return Err(taken());
    }
    for old in runs_of(&dir, item.id) {
        Run { item_id: item.id, file: old, log: run.log.clone(), sudo: false, again: None }.forget();
    }
    if run.sudo && run.again.is_some() {
        let _ = std::fs::copy(&run.log, run.file.with_extension("prev"));
    }
    log.set_len(0).map_err(unwritable)?;
    Ok((run, log))
}

async fn execute(state: AppState, run: Run, cmd: PathBuf, topic_id: Option<i64>, mut log: std::fs::File) {
    let cwd = match topic_id {
        Some(t) => crate::db::topics::get_topic(&state.pool, t).await.ok().flatten().map(|t| PathBuf::from(t.folder)),
        None => None,
    };
    match spawn(&run, &cmd, &state.pkexec, cwd, &log) {
        Ok(wrapper) => follow(&state, &run, Some(wrapper), false).await,
        Err(e) => {
            let _ = log.write_all(format!("could not start: {e}\n").as_bytes());
            finish(&state, &run, Outcome::Exit(None)).await;
        }
    }
}

fn spawn(run: &Run, cmd: &Path, pkexec: &str, cwd: Option<PathBuf>, log: &std::fs::File) -> std::io::Result<Wrapper> {
    let mut command = tokio::process::Command::new("bash");
    command.arg("-c").arg(WRAPPER).arg("nier-script").arg(run.end_file());
    if run.sudo {
        command.arg(pkexec);
    }
    command.arg(cmd);
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log.try_clone()?)).process_group(0);
    let mut child = command.spawn()?;
    let pid = child.id().unwrap_or_default();
    let wrapper = Wrapper { pid, start: procs::start_time(pid).unwrap_or_default(), again: run.again.clone() };
    if let Err(e) = write_wrapper(&run.file, &wrapper) {
        tracing::warn!(item_id = run.item_id, error = %e, "script run not recorded; a restart cannot follow it");
    }
    tokio::spawn(async move { child.wait().await });
    Ok(wrapper)
}

fn write_wrapper(file: &Path, wrapper: &Wrapper) -> std::io::Result<()> {
    let tmp = file.with_extension("run.tmp");
    std::fs::write(&tmp, serde_json::to_vec(wrapper)?)?;
    std::fs::rename(tmp, file)
}

fn read_wrapper(file: &Path) -> Option<Wrapper> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn alive(wrapper: &Wrapper) -> bool {
    procs::start_time(wrapper.pid) == Some(wrapper.start)
}

async fn follow(state: &AppState, run: &Run, wrapper: Option<Wrapper>, found: bool) {
    let mut seen = 0;
    let outcome = loop {
        let running = wrapper.as_ref().is_some_and(alive);
        if let Some(code) = run.code() {
            break Outcome::Exit(code);
        }
        if !running {
            break if found { Outcome::Unknown } else { Outcome::Exit(None) };
        }
        let size = std::fs::metadata(&run.log).map(|m| m.len()).unwrap_or(seen);
        if size != seen {
            seen = size;
            if let Ok(Some(row)) = q::get(&state.pool, run.item_id).await {
                let _ = items::publish(state, row).await;
            }
        }
        tokio::time::sleep(POLL).await;
    };
    finish(state, run, outcome).await;
}

pub async fn resume(state: &AppState) -> ServiceResult<()> {
    let dir = runs_dir(state);
    for row in q::running_scripts(&state.pool).await? {
        let file = runs_of(&dir, row.id).pop().unwrap_or_else(|| dir.join(format!("{}-0.run", row.id)));
        let wrapper = read_wrapper(&file);
        let again = wrapper.as_ref().and_then(|w| w.again.clone());
        let run = Run { item_id: row.id, file, log: PathBuf::from(row.log_path.unwrap_or_default()), sudo: row.sudo, again };
        let state = state.clone();
        tokio::spawn(async move { follow(&state, &run, wrapper, true).await });
    }
    Ok(())
}

async fn finish(state: &AppState, run: &Run, outcome: Outcome) {
    if let Outcome::Exit(code) = outcome
        && password_dismissed(run.sudo, code, &String::from_utf8_lossy(&std::fs::read(&run.log).unwrap_or_default()))
    {
        cancel(state, run).await;
    } else {
        settle(state, run, outcome).await;
    }
    run.forget();
    if let Ok(Some(row)) = q::get(&state.pool, run.item_id).await {
        let _ = items::publish(state, row).await;
    }
}

async fn cancel(state: &AppState, run: &Run) {
    let done = match &run.again {
        Some(was) => {
            let _ = std::fs::copy(run.file.with_extension("prev"), &run.log);
            q::restore_failed_run(&state.pool, run.item_id, was, now_ms()).await
        }
        None => q::cancel_run(&state.pool, run.item_id, now_ms()).await,
    };
    if let Err(e) = done {
        tracing::warn!(item_id = run.item_id, error = %e, "closed password window not recorded");
    }
}

async fn settle(state: &AppState, run: &Run, outcome: Outcome) {
    let item_id = run.item_id;
    let log = run.log.display();
    let (ok, exit_code, note) = match outcome {
        Outcome::Exit(code) => (code == Some(0), code.or(Some(-1)), format!("exit {}; log {log}", code.map(|c| c.to_string()).unwrap_or_else(|| "none".into()))),
        Outcome::Unknown => (false, None, format!("{LOST}; log {log}")),
    };
    let note = if run.again.is_some() { format!("run again; {note}") } else { note };
    let _ = q::set_run(&state.pool, item_id, if ok { "done" } else { "failed" }, exit_code, None, now_ms()).await;
    let choice = if ok { "ran" } else { "failed" };
    if let Ok(true) = q::select(&state.pool, item_id, Some(choice), Some(&note), now_ms()).await
        && let Ok(Some(row)) = q::get(&state.pool, item_id).await
    {
        let delivered = match row.topic_id {
            Some(t) => items::deliver_now(state, t, vec![row]).await.is_ok(),
            None => false,
        };
        if !delivered {
            tracing::warn!(item_id, "script result could not be delivered to the agent");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_names_are_told_apart_from_the_daemon() {
        for ok in ["hyprpolkitagent\n", "polkit-gnome-au", "lxqt-policykit", "polkit-kde-auth"] {
            assert!(is_agent_comm(ok), "{ok}");
        }
        for no in ["polkitd\n", "bash", "systemd", ""] {
            assert!(!is_agent_comm(no), "{no}");
        }
    }

    #[test]
    fn a_shell_that_maps_the_polkit_agent_library_counts_as_an_agent_but_pkexec_does_not() {
        let maps = "7f00-7f01 r--p 0 00:00 0 /usr/lib/libpolkit-agent-1.so.0.0.0\n7f02-7f03 r--p 0 00:00 0 /usr/lib/libc.so.6\n";
        assert!(has_agent_library(maps));
        assert!(!has_agent_library("7f02-7f03 r--p 0 00:00 0 /usr/lib/libpolkit-gobject-1.so.0.0.0\n"));
        assert!(is_helper_comm("pkexec\n") && is_helper_comm("pkttyagent") && !is_helper_comm("qs\n"));
    }

    #[test]
    fn a_closed_password_window_needs_sudo_the_code_and_the_message() {
        let log = "Error executing command as another user: Request dismissed\n\n";
        assert!(password_dismissed(true, Some(126), log));
        assert!(!password_dismissed(false, Some(126), log));
        assert!(!password_dismissed(true, Some(1), log));
        assert!(!password_dismissed(true, Some(126), "permission denied\n"));
        assert!(!password_dismissed(true, Some(126), &format!("{log}done\n")));
    }

    #[test]
    fn log_sits_beside_the_script() {
        assert_eq!(log_path_for(Path::new("/a/b/setup.sh")), PathBuf::from("/a/b/setup.log"));
    }
}
