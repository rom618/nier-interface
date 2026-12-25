use super::conpty::{Api, PseudoConsole};
use super::job::Job;
use super::process::{self, Attributes, Start};
use super::screen::Screen;
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::size_of_val;
use std::num::NonZeroU16;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use windows_sys::Win32::System::Console::HPCON;
use windows_sys::Win32::System::Threading::{INFINITE, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, WaitForSingleObject};

/// What a program has to leave by itself once its console is closed.
const GRACE: Duration = Duration::from_secs(2);
const KILL_WAIT: Duration = Duration::from_secs(5);
/// Widest and tallest screen accepted.
const MAX_SIDE: u16 = 1000;
const ESCAPE: &[u8] = b"\x1b";

pub struct Launch<'a> {
    pub cwd: &'a str,
    pub cols: u16,
    pub rows: u16,
    pub env: &'a [(String, String)],
    pub argv: &'a [String],
}

pub struct Session {
    pub id: u64,
    pub name: String,
    pub pid: u32,
    pub job: Arc<Job>,
    process: OwnedHandle,
    screen: Arc<Mutex<Screen>>,
    keys: Sender<Vec<u8>>,
    console: Mutex<Option<PseudoConsole>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn side(value: u16) -> io::Result<NonZeroU16> {
    NonZeroU16::new(value).filter(|v| v.get() <= MAX_SIDE).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("not a screen size: {value}")))
}

/// Reads until the console closes its end: closing a console can wait for this.
fn draw(mut output: File, screen: &Mutex<Screen>, keys: &Sender<Vec<u8>>) {
    let mut buffer = [0u8; 8192];
    while let Ok(n @ 1..) = output.read(&mut buffer) {
        let replies = lock(screen).feed(&buffer[..n]);
        if !replies.is_empty() {
            let _ = keys.send(replies);
        }
    }
}

/// One write per message. A lone Escape is read alone, or the console would join it to the next key.
fn type_keys(mut input: File, keys: Receiver<Vec<u8>>) {
    for bytes in keys {
        let alone = bytes == ESCAPE;
        // Flushing a pipe waits until the other end has read it all.
        let flush = |input: &File| if alone { input.sync_all() } else { Ok(()) };
        if flush(&input).and_then(|()| input.write_all(&bytes)).and_then(|()| flush(&input)).is_err() {
            break;
        }
    }
}

/// The process is created already inside `job`.
pub fn start(api: &Api, id: u64, name: &str, launch: &Launch<'_>, job: Arc<Job>) -> io::Result<Session> {
    let (cols, rows) = (side(launch.cols)?, side(launch.rows)?);
    let command_line = process::command_line(launch.argv)?;
    let environment = process::environment_block(process::user_environment()?, launch.env)?;
    let (console, input, output) = api.open(cols.get() as i16, rows.get() as i16)?;
    let jobs = [job.raw()];
    let mut attributes = Attributes::new(2)?;
    // SAFETY: the console handle and the job list are what the two attributes take, and both outlive the call below.
    unsafe {
        attributes.set(PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console.attribute(), size_of::<HPCON>())?;
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr().cast(), size_of_val(&jobs))?;
    }
    let screen = Arc::new(Mutex::new(Screen::new(cols, rows)));
    let (keys, queue) = channel();
    let (drawn, replies) = (screen.clone(), keys.clone());
    // Reading starts before the process: a console that asks a question at start waits for the answer.
    std::thread::Builder::new().spawn(move || draw(output, &drawn, &replies))?;
    std::thread::Builder::new().spawn(move || type_keys(input, queue))?;
    let start = Start { command_line, environment: &environment, cwd: Some(Path::new(launch.cwd)), flags: 0, attributes: Some(&mut attributes) };
    let (process, pid) = process::create(start)?;
    Ok(Session { id, name: name.to_string(), pid, job, process, screen, keys, console: Mutex::new(Some(console)) })
}

impl Session {
    /// False when the terminal no longer takes input.
    pub fn type_bytes(&self, bytes: Vec<u8>) -> bool {
        bytes.is_empty() || self.keys.send(bytes).is_ok()
    }

    /// Like `tmux paste-buffer -p`: line feeds become returns, and brackets only when the program asked for them.
    pub fn paste(&self, text: &str) -> bool {
        let mut body = text.replace('\n', "\r").into_bytes();
        if lock(&self.screen).bracketed_paste() {
            body = [b"\x1b[200~".as_slice(), &body, b"\x1b[201~"].concat();
        }
        self.type_bytes(body)
    }

    pub fn capture(&self, history: u32) -> String {
        lock(&self.screen).capture(history)
    }

    /// Returns when the first process of the session has ended.
    pub fn wait(&self) {
        // SAFETY: the handle stays open as long as `self`.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
    }

    /// Closes the console, gives the programs a moment to leave, then ends those still there. False when some remain.
    pub fn close(&self) -> bool {
        let mut members = self.job.members();
        if let Some(console) = lock(&self.console).take() {
            std::thread::spawn(move || drop(console));
        }
        let empty = self.job.wait_empty(GRACE) || {
            members.extend(self.job.members());
            if let Err(e) = self.job.terminate() {
                tracing::warn!(error = %e, session = %self.name, "cannot end the processes of the session");
            }
            self.job.wait_empty(KILL_WAIT)
        };
        Job::wait_ended(&members, KILL_WAIT);
        empty
    }
}
