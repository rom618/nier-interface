//! The releases folder and the processes started from it.

use super::env::Env;
use super::logs::Logs;
use crate::platform::{dirs, files, proc, service};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

/// A power cut between the two steps of a switch leaves only `current.new`.
pub fn finish_switch(update_dir: &Path) -> io::Result<bool> {
    let (current, fresh) = (update_dir.join("current"), update_dir.join("current.new"));
    let missing = std::fs::symlink_metadata(&current).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    if !missing || std::fs::symlink_metadata(&fresh).is_err() {
        return Ok(false);
    }
    std::fs::rename(&fresh, &current)?;
    Ok(true)
}

/// The program of the release itself, not through the link: it looks for its files beside it.
fn program(update_dir: &Path) -> io::Result<PathBuf> {
    let current = update_dir.join("current");
    let release = dirs::canonical(&current).map_err(|e| io::Error::new(e.kind(), format!("no release at {}: {e}", current.display())))?;
    Ok(release.join(files::exe_name("nier")))
}

/// Starts `nier <args>` of the current release, writing to the log `log` when it can be opened.
pub fn spawn(home: &Path, env: &Env, args: &[&str], logs: &Logs, log: &str) -> io::Result<Child> {
    let program = program(&env.update_dir(home))?;
    logs.turn(log);
    let out = logs.open(log);
    let err = out.as_ref().and_then(|f| f.try_clone().ok());
    let mut command = Command::new(&program);
    command.args(args).current_dir(home).env_clear().envs(env.vars.iter().map(|(k, v)| (k, v)));
    command.stdin(Stdio::null()).stdout(out.map_or_else(Stdio::null, Stdio::from)).stderr(err.map_or_else(Stdio::null, Stdio::from));
    command.creation_flags(service::CREATE_NO_WINDOW);
    command.spawn().map_err(|e| io::Error::new(e.kind(), format!("cannot start {}: {e}", program.display())))
}

/// The server of this profile, on disk so that the next supervisor finds one left behind.
pub struct Record(PathBuf);

impl Record {
    pub fn new(home: &Path) -> Self {
        Self([".local", "state", "nier", "run", "serve.pid"].iter().fold(home.to_path_buf(), |dir, part| dir.join(part)))
    }

    pub fn write(&self, pid: u32) -> io::Result<()> {
        let started = proc::start_time(pid).ok_or_else(|| io::Error::other("it has already ended"))?;
        std::fs::write(&self.0, format!("{pid} {started}"))
    }

    pub fn remove(&self) {
        let _ = std::fs::remove_file(&self.0);
    }

    /// Ends the server a dead supervisor left, if that very process still runs.
    pub fn end_leftover(&self, wait: Duration) -> io::Result<Option<u32>> {
        let Ok(text) = std::fs::read_to_string(&self.0) else { return Ok(None) };
        let mut words = text.split_whitespace();
        let (Some(Ok(pid)), Some(Ok(started))) = (words.next().map(str::parse::<u32>), words.next().map(str::parse::<u64>)) else { return Ok(None) };
        let ended = service::end_process(pid, started, wait)?;
        self.remove();
        Ok(ended.then_some(pid))
    }
}
