use super::super::handle;
use super::super::security::{Descriptor, Sid};
use super::client;
use super::conpty::Api;
use super::host::Host;
use crate::platform::term_wire::{ErrorCode, MAX_LINE, Request, Response, decode, encode};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use tokio::time::timeout;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;

/// All created at once and never closed: Windows then lets nobody else add an instance under this name.
const INSTANCES: usize = 16;
const EXCHANGE_WAIT: Duration = Duration::from_secs(10);
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const DENIED_WAIT: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_millis(100);

/// `None` when another process already serves the name.
fn instance(name: &str, descriptor: &Descriptor, first: bool) -> io::Result<Option<NamedPipeServer>> {
    let mut attributes = descriptor.attributes();
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).max_instances(INSTANCES).reject_remote_clients(true);
    // SAFETY: `attributes` is a SECURITY_ATTRIBUTES borrowing a live descriptor.
    match unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) } {
        Ok(pipe) => Ok(Some(pipe)),
        Err(e) if first && matches!(e.raw_os_error(), Some(code) if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_PIPE_BUSY as i32) => Ok(None),
        Err(e) => Err(e),
    }
}

fn instances(name: &str) -> io::Result<Option<Vec<NamedPipeServer>>> {
    let user = Sid::current()?.text()?;
    let descriptor = Descriptor::from_sddl(&format!("D:P(A;;GA;;;{user})(A;;GA;;;SY)"))?;
    let Some(first) = instance(name, &descriptor, true)? else { return Ok(None) };
    let mut all = vec![first];
    for _ in 1..INSTANCES {
        all.extend(instance(name, &descriptor, false)?);
    }
    Ok(Some(all))
}

/// Serves until a `shutdown` request. Returns at once when a host already runs.
pub async fn run() -> io::Result<()> {
    // A process started in its own group ignores Ctrl+C, and the programs of the sessions would inherit that.
    // SAFETY: no handler is passed.
    handle::check(unsafe { SetConsoleCtrlHandler(None, 0) })?;
    let program = std::env::current_exe()?;
    let dir = program.parent().ok_or_else(|| io::Error::other("the program has no folder"))?;
    let host = Arc::new(Host::new(Api::load(dir)?));
    let Some(pipes) = instances(&client::pipe_name(&client::host_suffix()?))? else { return Ok(()) };
    let (stop, mut stopped) = mpsc::channel(1);
    for pipe in pipes {
        tokio::spawn(serve(pipe, host.clone(), stop.clone()));
    }
    stopped.recv().await;
    Ok(())
}

async fn serve(mut pipe: NamedPipeServer, host: Arc<Host>, stop: mpsc::Sender<()>) {
    loop {
        let stopping = match pipe.connect().await {
            Ok(()) => exchange(&mut pipe, &host).await,
            Err(e) => Err(e),
        };
        if let Err(e) = pipe.disconnect() {
            tracing::warn!(error = %e, "cannot free a pipe instance");
        }
        match stopping {
            Ok(true) => {
                let _ = stop.send(()).await;
                return;
            }
            Ok(false) => {}
            Err(e) => {
                tracing::debug!(error = %e, "a client left early");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

fn client_pid(pipe: &NamedPipeServer) -> io::Result<u32> {
    let mut pid = 0;
    // SAFETY: the handle is a connected pipe instance and `pid` is a valid place.
    handle::check(unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) })?;
    Ok(pid)
}

/// The answer to one line, and whether the host is to stop.
fn reply(host: &Arc<Host>, line: &[u8]) -> (Response, bool) {
    match decode::<Request>(line) {
        Ok(request) => {
            let shutdown = request == Request::Shutdown;
            let response = host.answer(request);
            let stop = shutdown && response.ok;
            (response, stop)
        }
        Err(e) => (Response::failed(ErrorCode::BadRequest, format!("not a request: {e}")), false),
    }
}

async fn send(pipe: &mut NamedPipeServer, response: &Response, close_wait: Duration) -> io::Result<()> {
    timeout(EXCHANGE_WAIT, pipe.write_all(&encode(response)?)).await??;
    // Freeing the instance discards what the client has not read yet: wait for it to close.
    let _ = timeout(close_wait, tokio::io::copy(pipe, &mut tokio::io::sink())).await;
    Ok(())
}

async fn exchange(pipe: &mut NamedPipeServer, host: &Arc<Host>) -> io::Result<bool> {
    let client = client_pid(pipe)?;
    let judge = host.clone();
    if !tokio::task::spawn_blocking(move || judge.admits(client)).await.map_err(io::Error::other)? {
        // Answered before it says anything: staying silent does not let it keep the instance.
        send(pipe, &Response::failed(ErrorCode::Denied, "this process may not use the terminal host"), DENIED_WAIT).await?;
        return Ok(false);
    }
    let mut line = Vec::new();
    let mut reader = BufReader::new(&mut *pipe).take(MAX_LINE as u64 + 1);
    timeout(EXCHANGE_WAIT, reader.read_until(b'\n', &mut line)).await??;
    let host = host.clone();
    let (response, stop) = tokio::task::spawn_blocking(move || reply(&host, &line)).await.map_err(io::Error::other)?;
    send(pipe, &response, CLOSE_WAIT).await?;
    Ok(stop)
}
