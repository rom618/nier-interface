#![cfg(unix)]
mod common;
use nier::services::peer::{Peer, ProcPeer, judge};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Tmux {
    tmp: PathBuf,
}

impl Tmux {
    fn new() -> Self {
        let tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
        assert!(tmp != PathBuf::from("/tmp"), "TMUX_TMPDIR must not be /tmp");
        Self { tmp }
    }
}

impl Drop for Tmux {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux").args(["-L", "nier", "kill-server"]).env("TMUX_TMPDIR", &self.tmp).output();
    }
}

async fn status(addr: SocketAddr, token: &str) -> u16 {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET /api/topics HTTP/1.1\r\nhost: nier\r\nx-nier-client: {token}\r\nconnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a shell outside tmux -L nier and a private TMUX_TMPDIR: TMUX_TMPDIR=<private dir> cargo test -p nier --release --test peer_live -- --ignored --nocapture"]
async fn the_key_is_refused_under_nier_tmux_and_the_lookup_is_cheap() {
    let tmux = Tmux::new();
    let env = common::env().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = nier::router(env.state.clone());
    tokio::spawn(async move { axum::serve(listener, router.into_make_service_with_connect_info::<Peer>()).await });

    assert_eq!(status(addr, common::CLIENT_TOKEN).await, 200, "run this test from a shell that is not under tmux -L nier");

    let out = tmux.tmp.join("status");
    let curl = format!("curl -s -o /dev/null -w '%{{http_code}}' -H 'x-nier-client: {}' http://{addr}/api/topics > {}", common::CLIENT_TOKEN, out.display());
    let started = std::process::Command::new("tmux").args(["-L", "nier", "new-session", "-d", "-s", "peer-live", &curl]).env("TMUX_TMPDIR", &tmux.tmp).status().unwrap();
    assert!(started.success());
    let mut code = String::new();
    for _ in 0..100 {
        code = std::fs::read_to_string(&out).unwrap_or_default();
        if !code.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(code, "403");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    for run in 1..=20 {
        let client = TcpStream::connect(addr).await.unwrap();
        let (_server, _) = listener.accept().await.unwrap();
        let (remote, local) = (client.local_addr().unwrap(), client.peer_addr().unwrap());
        let t = Instant::now();
        let verdict = tokio::task::spawn_blocking(move || judge(&ProcPeer, remote, local)).await.unwrap();
        println!("run {run}: {:.2} ms, {verdict:?}", t.elapsed().as_secs_f64() * 1000.0);
    }
}
