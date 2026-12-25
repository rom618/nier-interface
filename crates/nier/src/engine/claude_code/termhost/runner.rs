use super::parse::{HostCall, parse};
use crate::engine::claude_code::tmux::{TmuxOutput, TmuxRunner};
use crate::platform::term_wire::{ErrorCode, Request, Response};
use crate::util::sync::lock;
use async_trait::async_trait;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const START_WAIT: Duration = Duration::from_secs(10);
const START_POLL: Duration = Duration::from_millis(100);
/// Claude Code takes more than 800 characters read at once for a paste, and a pipe call is faster than its reads.
const TYPING: Duration = Duration::from_micros(100);

/// `call` fails with `NotFound` when no host listens; `start` launches one without waiting for it.
pub trait HostLink: Send + Sync + 'static {
    fn call(&self, request: &Request) -> io::Result<Response>;
    fn start(&self) -> io::Result<()>;
}

pub struct HostRunner<L> {
    link: Arc<L>,
    buffers: Mutex<HashMap<String, Vec<u8>>>,
}

impl<L: HostLink> HostRunner<L> {
    pub fn new(link: L) -> Self {
        Self { link: Arc::new(link), buffers: Mutex::default() }
    }

    async fn send(&self, request: Request) -> io::Result<Response> {
        let link = self.link.clone();
        tokio::task::spawn_blocking(move || link.call(&request)).await.map_err(io::Error::other)?
    }

    async fn send_starting(&self, request: Request) -> io::Result<Response> {
        match self.send(request.clone()).await {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            answer => return answer,
        }
        let link = self.link.clone();
        tokio::task::spawn_blocking(move || link.start()).await.map_err(io::Error::other)??;
        let deadline = Instant::now() + START_WAIT;
        loop {
            tokio::time::sleep(START_POLL).await;
            match self.send(request.clone()).await {
                Err(e) if e.kind() == io::ErrorKind::NotFound && Instant::now() < deadline => {}
                answer => return answer,
            }
        }
    }
}

fn failure() -> TmuxOutput {
    TmuxOutput { success: false, stdout: String::new() }
}

fn output(response: Response) -> io::Result<TmuxOutput> {
    if response.ok {
        let names = response.names.unwrap_or_default().iter().map(|n| format!("{n}\n")).collect::<String>();
        return Ok(TmuxOutput { success: response.alive != Some(false), stdout: response.text.unwrap_or(names) });
    }
    match response.code {
        Some(ErrorCode::NoSession) => Ok(failure()),
        _ => Err(io::Error::other(response.error.unwrap_or_else(|| "the terminal host refused the request".into()))),
    }
}

/// For the calls a tmux without a server answers with a plain failure.
fn absent_is_failure(answer: io::Result<Response>) -> io::Result<TmuxOutput> {
    match answer {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(failure()),
        answer => output(answer?),
    }
}

#[async_trait]
impl<L: HostLink> TmuxRunner for HostRunner<L> {
    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> io::Result<TmuxOutput> {
        match parse(&args).map_err(io::Error::other)? {
            HostCall::New { name, cwd, cols, rows, env, argv } => output(self.send_starting(Request::NewSession { name, cwd, cols, rows, env, argv }).await?),
            HostCall::Has(name) => absent_is_failure(self.send(Request::HasSession { name }).await),
            HostCall::Kill(name) => absent_is_failure(self.send(Request::KillSession { name }).await),
            HostCall::List => absent_is_failure(self.send(Request::ListSessions).await),
            HostCall::Capture { name, history } => absent_is_failure(self.send(Request::Capture { name, history }).await),
            HostCall::Input { name, bytes } => {
                let pause = TYPING * u32::try_from(bytes.len()).map_err(io::Error::other)?;
                let answer = output(self.send(Request::Input { name, hex: hex::encode(bytes) }).await?);
                tokio::time::sleep(pause).await;
                answer
            }
            HostCall::LoadBuffer { buffer } => {
                let data = stdin.ok_or_else(|| io::Error::other("load-buffer without input"))?;
                lock(&self.buffers).insert(buffer, data);
                Ok(TmuxOutput { success: true, stdout: String::new() })
            }
            HostCall::Paste { buffer, name } => {
                let Some(data) = lock(&self.buffers).remove(&buffer) else { return Ok(failure()) };
                let text = String::from_utf8(data).map_err(io::Error::other)?;
                output(self.send(Request::Paste { name, text }).await?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::claude_code::tmux;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeLink {
        seen: Arc<Mutex<Vec<Request>>>,
        answers: Mutex<VecDeque<io::Result<Response>>>,
        starts: Arc<Mutex<u32>>,
        start_fails: bool,
    }

    impl HostLink for FakeLink {
        fn call(&self, request: &Request) -> io::Result<Response> {
            lock(&self.seen).push(request.clone());
            lock(&self.answers).pop_front().unwrap_or_else(|| Err(absent()))
        }

        fn start(&self) -> io::Result<()> {
            *lock(&self.starts) += 1;
            if self.start_fails { Err(io::Error::other("cannot start")) } else { Ok(()) }
        }
    }

    fn absent() -> io::Error {
        io::Error::from(io::ErrorKind::NotFound)
    }

    struct Rig {
        runner: HostRunner<FakeLink>,
        seen: Arc<Mutex<Vec<Request>>>,
        starts: Arc<Mutex<u32>>,
    }

    fn rig(answers: Vec<io::Result<Response>>) -> Rig {
        let link = FakeLink { answers: Mutex::new(answers.into()), ..FakeLink::default() };
        let (seen, starts) = (link.seen.clone(), link.starts.clone());
        Rig { runner: HostRunner::new(link), seen, starts }
    }

    async fn run(rig: &Rig, args: Vec<String>) -> io::Result<(bool, String)> {
        rig.runner.run(args, None).await.map(|o| (o.success, o.stdout))
    }

    fn create() -> Vec<String> {
        tmux::new_session("nier-1", "/w", &[], &["prog".into()])
    }

    #[tokio::test]
    async fn answers_read_as_tmux_output() {
        let rig = rig(vec![
            Ok(Response { alive: Some(true), ..Response::done() }),
            Ok(Response { alive: Some(false), ..Response::done() }),
            Ok(Response { names: Some(vec!["nier-1".into(), "nier-2".into()]), ..Response::done() }),
            Ok(Response { text: Some("❯ \n".into()), ..Response::done() }),
            Ok(Response::done()),
            Ok(Response { pid: Some(7), ..Response::done() }),
        ]);
        assert_eq!(run(&rig, tmux::has_session("nier-1")).await.unwrap(), (true, String::new()));
        assert_eq!(run(&rig, tmux::has_session("nier-1")).await.unwrap(), (false, String::new()));
        assert_eq!(run(&rig, tmux::list_sessions()).await.unwrap(), (true, "nier-1\nnier-2\n".into()));
        assert_eq!(run(&rig, tmux::capture("nier-1")).await.unwrap(), (true, "❯ \n".into()));
        assert_eq!(run(&rig, tmux::press("nier-1", "Escape")).await.unwrap(), (true, String::new()));
        assert_eq!(run(&rig, create()).await.unwrap(), (true, String::new()));
        assert_eq!(lock(&rig.seen)[4], Request::Input { name: "nier-1".into(), hex: "1b".into() });
        assert_eq!(*lock(&rig.starts), 0);
    }

    #[tokio::test]
    async fn no_session_is_a_failure_and_every_other_code_an_error() {
        let codes = [ErrorCode::Exists, ErrorCode::Spawn, ErrorCode::NotEmpty, ErrorCode::Denied, ErrorCode::BadRequest, ErrorCode::Unsupported];
        let mut answers = vec![Ok(Response::failed(ErrorCode::NoSession, "gone"))];
        answers.extend(codes.map(|c| Ok(Response::failed(c, format!("{c:?} text")))));
        let rig = rig(answers);
        assert_eq!(run(&rig, tmux::capture("nier-1")).await.unwrap(), (false, String::new()));
        for code in codes {
            assert_eq!(run(&rig, tmux::kill_session("nier-1")).await.unwrap_err().to_string(), format!("{code:?} text"));
        }
    }

    #[tokio::test]
    async fn an_absent_host_answers_like_tmux_without_a_server() {
        let rig = rig(vec![]);
        for args in [tmux::has_session("a"), tmux::list_sessions(), tmux::kill_session("a"), tmux::capture("a")] {
            assert_eq!(run(&rig, args).await.unwrap(), (false, String::new()));
        }
        assert_eq!(run(&rig, tmux::press("a", "Enter")).await.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(*lock(&rig.starts), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn new_session_starts_an_absent_host_and_retries() {
        let rig = rig(vec![Err(absent()), Err(absent()), Err(absent()), Ok(Response::done())]);
        assert!(run(&rig, create()).await.unwrap().0);
        assert_eq!(*lock(&rig.starts), 1);
        assert_eq!(lock(&rig.seen).len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn new_session_gives_up_after_ten_seconds() {
        let rig = rig(vec![]);
        let begun = Instant::now();
        assert_eq!(run(&rig, create()).await.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(begun.elapsed() >= START_WAIT && begun.elapsed() < START_WAIT + Duration::from_secs(1));
        assert_eq!(*lock(&rig.starts), 1);
    }

    #[tokio::test]
    async fn a_host_that_cannot_start_and_other_errors_are_returned() {
        let failing = HostRunner::new(FakeLink { start_fails: true, ..FakeLink::default() });
        assert_eq!(failing.run(create(), None).await.unwrap_err().to_string(), "cannot start");
        let rig = rig(vec![Err(io::Error::from(io::ErrorKind::PermissionDenied))]);
        assert_eq!(run(&rig, create()).await.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(*lock(&rig.starts), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn typing_leaves_the_program_time_to_read_and_a_paste_does_not_wait() {
        let rig = rig((0..5).map(|_| Ok(Response::done())).collect());
        let begun = Instant::now();
        for _ in 0..4 {
            assert!(run(&rig, tmux::type_literal("nier-1", &"x".repeat(200))).await.unwrap().0);
        }
        assert_eq!(begun.elapsed().as_millis(), 80);
        rig.runner.run(tmux::load_buffer("b"), Some(vec![b'x'; 9000])).await.unwrap();
        assert!(run(&rig, tmux::paste_buffer("b", "nier-1")).await.unwrap().0);
        assert_eq!(begun.elapsed().as_millis(), 80);
    }

    #[tokio::test]
    async fn a_buffer_is_pasted_once_then_forgotten() {
        let rig = rig(vec![Ok(Response::done())]);
        assert!(rig.runner.run(tmux::load_buffer("b"), Some("é\nb".as_bytes().to_vec())).await.unwrap().success);
        assert!(lock(&rig.seen).is_empty());
        assert!(run(&rig, tmux::paste_buffer("b", "nier-1")).await.unwrap().0);
        assert!(!run(&rig, tmux::paste_buffer("b", "nier-1")).await.unwrap().0);
        assert_eq!(*lock(&rig.seen), [Request::Paste { name: "nier-1".into(), text: "é\nb".into() }]);
        assert!(run(&rig, vec!["attach".into()]).await.unwrap_err().to_string().contains("attach"));
    }
}
