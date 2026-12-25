use super::handle;
use super::security::{Descriptor, Sid};
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::io;
use std::mem::replace;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::Duration;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
use tokio::time::{Instant, sleep};
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

const BUSY_WAIT: Duration = Duration::from_secs(5);
const BUSY_PAUSE: Duration = Duration::from_millis(20);
/// As axum's own listeners after an accept error.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

pub type Stream = NamedPipeClient;

pub struct Listener {
    name: String,
    /// The instance the next client connects to: one always exists, so the name is never free.
    waiting: NamedPipeServer,
}

/// The same setting as the Unix socket path, mapped to a pipe name.
fn pipe_name(path: &Path) -> String {
    let digest = hex::encode(Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes()));
    format!(r"\\.\pipe\nier-{}", &digest[..32])
}

fn instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let descriptor = Descriptor::pipe()?;
    let mut attributes = descriptor.attributes();
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attributes` is valid and borrows `descriptor`, both alive during the call.
    unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) }
}

impl axum::serve::Listener for Listener {
    type Io = NamedPipeServer;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            if let Err(e) = self.waiting.connect().await {
                tracing::error!("accept error: {e}");
                sleep(ACCEPT_PAUSE).await;
                match instance(&self.name, false) {
                    Ok(fresh) => self.waiting = fresh,
                    Err(e) => tracing::error!("accept error: {e}"),
                }
                continue;
            }
            match instance(&self.name, false) {
                Ok(next) => return (replace(&mut self.waiting, next), ()),
                Err(e) => {
                    tracing::error!("accept error: {e}");
                    sleep(ACCEPT_PAUSE).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(())
    }
}

pub fn bind(path: &Path) -> anyhow::Result<Listener> {
    let name = pipe_name(path);
    let waiting = instance(&name, true).with_context(|| format!("cannot open the pipe for {}", path.display()))?;
    Ok(Listener { name, waiting })
}

/// A pipe name can be taken by anyone first: only a server of this user gets anything from us.
fn check_server(pipe: &NamedPipeClient) -> io::Result<()> {
    let mut pid = 0;
    // SAFETY: the handle is open and `pid` is a valid place.
    handle::check(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) })?;
    // SAFETY: no pointer is passed; a failure returns null.
    let process = handle::owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    if Sid::of_process(handle::raw(&process))? != Sid::current()? {
        return Err(io::Error::other("it runs as another user"));
    }
    Ok(())
}

/// Opens a pipe by its full name, waiting while it is busy.
pub async fn connect_pipe(name: &str) -> io::Result<Stream> {
    let deadline = Instant::now() + BUSY_WAIT;
    let pipe = loop {
        match ClientOptions::new().open(name) {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => sleep(BUSY_PAUSE).await,
            Err(e) => return Err(e),
        }
    };
    check_server(&pipe).map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, format!("pipe server refused: {e}")))?;
    Ok(pipe)
}

pub async fn connect(path: &Path) -> io::Result<Stream> {
    connect_pipe(&pipe_name(path)).await
}
