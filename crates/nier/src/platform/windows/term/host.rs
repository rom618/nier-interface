use super::conpty::Api;
use super::job::Job;
use super::process;
use super::session::{self, Launch, Session};
use crate::platform::term_wire::{ErrorCode, PROTOCOL, Request, Response};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct Table {
    sessions: BTreeMap<String, Arc<Session>>,
    /// Outlives its session until no process is left in it, so that none of them is ever taken for a stranger.
    jobs: Vec<(u64, String, Arc<Job>)>,
    closed: bool,
}

/// The sessions and what may be done with them.
pub struct Host {
    api: Api,
    table: Mutex<Table>,
    ids: AtomicU64,
}

fn no_session(name: &str) -> Response {
    Response::failed(ErrorCode::NoSession, format!("no session {name}"))
}

fn typed(taken: bool, name: &str) -> Response {
    if taken { Response::done() } else { no_session(name) }
}

impl Host {
    pub fn new(api: Api) -> Self {
        Self { api, table: Mutex::default(), ids: AtomicU64::new(1) }
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `pid` may send requests: a process of this user that no session holds.
    pub fn admits(&self, pid: u32) -> bool {
        let Ok(process) = process::open(pid) else { return false };
        process::same_user(&process).unwrap_or(false) && self.table().jobs.iter().all(|(_, _, job)| matches!(job.contains(&process), Ok(false)))
    }

    fn session(&self, name: &str, with: impl FnOnce(&Session) -> Response) -> Response {
        let found = self.table().sessions.get(name).cloned();
        found.map_or_else(|| no_session(name), |s| with(&s))
    }

    pub fn answer(self: &Arc<Self>, request: Request) -> Response {
        match request {
            Request::NewSession { name, cwd, cols, rows, env, argv } => self.open(&name, &Launch { cwd: &cwd, cols, rows, env: &env, argv: &argv }),
            Request::HasSession { name } => Response { alive: Some(self.table().sessions.contains_key(&name)), ..Response::done() },
            Request::KillSession { name } => self.kill(&name),
            Request::ListSessions => Response { names: Some(self.table().sessions.keys().cloned().collect()), ..Response::done() },
            Request::Capture { name, history } => self.session(&name, |s| Response { text: Some(s.capture(history)), ..Response::done() }),
            Request::Input { name, hex } => match hex::decode(hex) {
                Ok(bytes) => self.session(&name, |s| typed(s.type_bytes(bytes), &name)),
                Err(e) => Response::failed(ErrorCode::BadRequest, format!("input is not hexadecimal: {e}")),
            },
            Request::Paste { name, text } => self.session(&name, |s| typed(s.paste(&text), &name)),
            Request::Owns { pid } => self.owns(pid),
            Request::Info => {
                let sessions = Some(self.table().sessions.len() as u32);
                Response { proto: Some(PROTOCOL), build: Some(super::client::BUILD.into()), sessions, console: Some(self.api.kind), ..Response::done() }
            }
            Request::Shutdown => self.shutdown(),
        }
    }

    /// The table stays locked until the job is listed: the new processes must not run unknown.
    fn open(self: &Arc<Self>, name: &str, launch: &Launch<'_>) -> Response {
        let mut table = self.table();
        if table.closed {
            return Response::failed(ErrorCode::Spawn, "the terminal host is shutting down");
        }
        if table.sessions.contains_key(name) {
            return Response::failed(ErrorCode::Exists, format!("duplicate session: {name}"));
        }
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let started = Job::new().map(Arc::new).and_then(|job| session::start(&self.api, id, name, launch, job));
        let session = match started {
            Ok(session) => Arc::new(session),
            Err(e) => return Response::failed(ErrorCode::Spawn, format!("cannot start the session {name}: {e}")),
        };
        table.jobs.push((id, name.to_string(), session.job.clone()));
        table.sessions.insert(name.to_string(), session.clone());
        let (host, watched) = (self.clone(), session.clone());
        if let Err(e) = std::thread::Builder::new().spawn(move || host.ended(&watched)) {
            drop(table);
            self.kill(name);
            return Response::failed(ErrorCode::Spawn, format!("cannot watch the session {name}: {e}"));
        }
        Response { pid: Some(session.pid), ..Response::done() }
    }

    /// The session disappears when its first process ends, and takes the others with it.
    fn ended(&self, session: &Session) {
        session.wait();
        {
            let mut table = self.table();
            if table.sessions.get(&session.name).is_some_and(|s| s.id == session.id) {
                table.sessions.remove(&session.name);
            }
        }
        self.end(session);
    }

    fn end(&self, session: &Session) {
        if session.close() {
            self.table().jobs.retain(|(id, _, _)| *id != session.id);
        }
    }

    fn kill(&self, name: &str) -> Response {
        let found = self.table().sessions.remove(name);
        let Some(session) = found else { return no_session(name) };
        self.end(&session);
        Response::done()
    }

    fn owns(&self, pid: u32) -> Response {
        let unknown = |e: std::io::Error| Response::failed(ErrorCode::Denied, format!("cannot tell whose process {pid} is: {e}"));
        let process = match process::open(pid) {
            Ok(process) => process,
            Err(e) => return unknown(e),
        };
        for (_, name, job) in &self.table().jobs {
            match job.contains(&process) {
                Ok(true) => return Response { session: Some(Some(name.clone())), comm: process::program_name(&process).ok(), ..Response::done() },
                Ok(false) => {}
                Err(e) => return unknown(e),
            }
        }
        Response { session: Some(None), ..Response::done() }
    }

    fn shutdown(&self) -> Response {
        let mut table = self.table();
        if !table.sessions.is_empty() {
            return Response::failed(ErrorCode::NotEmpty, format!("{} sessions are open", table.sessions.len()));
        }
        table.closed = true;
        Response::done()
    }
}
