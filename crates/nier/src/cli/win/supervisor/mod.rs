//! `nierw.exe`: what systemd does for Nier on Linux. It starts the server, restarts it after a failure and obeys
//! `nier service`. The server has no way to end cleanly on Windows (it handles no signal, as under `systemctl stop`
//! on Linux), so stopping it terminates it.

pub mod env;
mod logs;
mod process;

use super::service::{Reply, Request, Verb, address};
use crate::platform::{dirs, files, ipc};
use axum::serve::Listener as _;
use logs::Logs;
use process::Record;
use std::future::pending;
use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::process::Child;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};

/// `RestartSec` of the unit.
const RESTART_AFTER: Duration = Duration::from_secs(5);
const END_WAIT: Duration = Duration::from_secs(10);
const CLIENT_WAIT: Duration = Duration::from_secs(5);

type Call = (Verb, NamedPipeServer);

struct Supervisor {
    home: PathBuf,
    logs: Logs,
    record: Record,
    serve: Option<Child>,
    update: Option<Child>,
    restart_at: Option<Instant>,
    failure: Option<String>,
}

async fn exited(child: &mut Option<Child>) -> io::Result<ExitStatus> {
    match child {
        Some(child) => child.wait().await,
        None => pending().await,
    }
}

async fn due(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => pending().await,
    }
}

impl Supervisor {
    fn new(home: PathBuf) -> Self {
        let logs = Logs::new(&home);
        let record = Record::new(&home);
        Self { home, logs, record, serve: None, update: None, restart_at: None, failure: None }
    }

    fn environment(&self) -> io::Result<env::Env> {
        let env = env::build(&self.home)?;
        for line in &env.ignored {
            self.logs.note(&format!("nier.env line {line} ignored"));
        }
        Ok(env)
    }

    fn start(&mut self) -> Result<(), String> {
        self.restart_at = None;
        if self.serve.is_some() {
            return Ok(());
        }
        let spawned = self.environment().and_then(|env| process::spawn(&self.home, &env, &["serve"], &self.logs, "serve"));
        match spawned {
            Ok(child) => {
                if let Some(Err(e)) = child.id().map(|pid| self.record.write(pid)) {
                    self.logs.note(&format!("cannot record the server: {e}"));
                }
                self.serve = Some(child);
                self.failure = None;
                Ok(())
            }
            Err(e) => {
                let why = e.to_string();
                self.logs.note(&why);
                self.restart_at = Some(Instant::now() + RESTART_AFTER);
                self.failure = Some(why.clone());
                Err(why)
            }
        }
    }

    async fn stop(&mut self) -> Result<(), String> {
        self.restart_at = None;
        self.failure = None;
        let Some(child) = self.serve.as_mut() else { return Ok(()) };
        // Fails only when the process has already ended, which the wait then confirms.
        let _ = child.start_kill();
        match timeout(END_WAIT, child.wait()).await {
            Ok(Ok(_)) => {
                self.serve = None;
                self.record.remove();
                Ok(())
            }
            Ok(Err(e)) => Err(format!("cannot wait for the server: {e}")),
            Err(_) => Err("the server did not end".into()),
        }
    }

    /// `Restart=on-failure`: a clean end stays ended.
    fn ended(&mut self, status: io::Result<ExitStatus>) {
        self.serve = None;
        self.record.remove();
        let (clean, how) = match status {
            Ok(status) => (status.success(), status.to_string()),
            Err(e) => (false, e.to_string()),
        };
        if clean {
            self.logs.note("the server ended");
            return;
        }
        self.logs.note(&format!("the server failed ({how}), restart in {}s", RESTART_AFTER.as_secs()));
        self.restart_at = Some(Instant::now() + RESTART_AFTER);
        self.failure = Some(how);
    }

    fn start_update(&mut self) -> Result<(), String> {
        if self.update.is_some() {
            return Ok(());
        }
        let spawned = self.environment().and_then(|env| process::spawn(&self.home, &env, &["update", "apply"], &self.logs, "update"));
        match spawned {
            Ok(child) => {
                self.update = Some(child);
                Ok(())
            }
            Err(e) => {
                self.logs.note(&e.to_string());
                Err(e.to_string())
            }
        }
    }

    async fn answer(&mut self, verb: Verb) -> Reply {
        let done = match verb {
            Verb::Start => self.start(),
            Verb::Stop | Verb::Quit => self.stop().await,
            Verb::Restart => match self.stop().await {
                Ok(()) => self.start(),
                failed => failed,
            },
            // The file is read at each start: this only says whether it can be.
            Verb::DaemonReload => self.environment().map(drop).map_err(|e| e.to_string()),
            Verb::Update => self.start_update(),
            Verb::Status => Ok(()),
        };
        let pid = self.serve.as_ref().and_then(Child::id);
        let state = match (pid, self.restart_at) {
            (Some(_), _) => "running",
            (None, Some(_)) => "restarting",
            (None, None) => "stopped",
        };
        let error = done.as_ref().err().cloned().or_else(|| self.failure.clone());
        Reply { ok: done.is_ok(), state: state.into(), pid, error }
    }

    async fn run(mut self, mut calls: mpsc::Receiver<Call>) {
        loop {
            tokio::select! {
                Some((verb, stream)) = calls.recv() => {
                    let reply = self.answer(verb).await;
                    if verb == Verb::Quit && reply.ok {
                        send(stream, reply).await;
                        return;
                    }
                    tokio::spawn(send(stream, reply));
                }
                status = exited(&mut self.serve) => self.ended(status),
                status = exited(&mut self.update) => {
                    self.update = None;
                    let how = status.map_or_else(|e| e.to_string(), |s| s.to_string());
                    self.logs.note(&format!("the update ended ({how})"));
                }
                () = due(self.restart_at) => {
                    // A failure is logged and planned again by `start`.
                    let _ = self.start();
                }
            }
        }
    }
}

/// Writes the answer, then keeps the pipe until the client has read it and left.
async fn send(mut stream: NamedPipeServer, reply: Reply) {
    let Ok(mut line) = serde_json::to_vec(&reply) else { return };
    line.push(b'\n');
    if stream.write_all(&line).await.is_ok() {
        let _ = timeout(CLIENT_WAIT, stream.read(&mut [0u8; 1])).await;
    }
}

async fn read(stream: NamedPipeServer, calls: mpsc::Sender<Call>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let Ok(Ok(_)) = timeout(CLIENT_WAIT, (&mut reader).take(1024).read_line(&mut line)).await else { return };
    let Ok(request) = serde_json::from_str::<Request>(&line) else { return };
    let _ = calls.send((request.verb, reader.into_inner())).await;
}

async fn listen(mut listener: ipc::Listener, calls: mpsc::Sender<Call>) {
    loop {
        let (stream, ()) = listener.accept().await;
        tokio::spawn(read(stream, calls.clone()));
    }
}

async fn supervise(home: PathBuf) -> i32 {
    let mut supervisor = Supervisor::new(home);
    if let Some(run) = address(&supervisor.home).parent() {
        if let Err(e) = files::create_private_dir(run) {
            supervisor.logs.note(&format!("cannot make {}: {e}", run.display()));
        }
    }
    // The pipe is the lock: nothing is touched before it is ours.
    let listener = match ipc::bind(&address(&supervisor.home)) {
        Ok(listener) => listener,
        Err(e) => {
            if ipc::connect(&address(&supervisor.home)).await.is_ok() {
                return 0;
            }
            supervisor.logs.note(&format!("not starting: {e:#}"));
            return 1;
        }
    };
    let (sender, calls) = mpsc::channel(16);
    tokio::spawn(listen(listener, sender));
    match supervisor.record.end_leftover(END_WAIT) {
        Ok(Some(pid)) => supervisor.logs.note(&format!("stopped the server left behind (pid {pid})")),
        Ok(None) => {}
        Err(e) => supervisor.logs.note(&format!("cannot stop the server left behind: {e}")),
    }
    match supervisor.environment().and_then(|env| process::finish_switch(&env.update_dir(&supervisor.home))) {
        Ok(true) => supervisor.logs.note("finished the interrupted switch of releases"),
        Ok(false) => {}
        Err(e) => supervisor.logs.note(&format!("cannot finish the switch of releases: {e}")),
    }
    // A failure is logged and tried again later.
    let _ = supervisor.start();
    supervisor.run(calls).await;
    0
}

pub fn main() -> i32 {
    let Some(home) = dirs::home_opt() else { return 1 };
    // Do not hold the folder of whoever started us.
    let _ = std::env::set_current_dir(&home);
    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime.block_on(supervise(home)),
        Err(e) => {
            Logs::new(&home).note(&format!("cannot start: {e}"));
            1
        }
    }
}
