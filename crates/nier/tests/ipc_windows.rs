#![cfg(windows)]
mod common;
use axum::routing::get;
use axum::{Json, Router};
use nier::cli::uclient::{InternalCaller, SocketCaller, parse_response};
use nier::platform::{files, ipc};
use nier::services::workers::token_hash;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
use tokio::task::JoinHandle;
use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, LocalFree};
use windows_sys::Win32::Security::Authorization::{ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

const BIG: usize = 8 << 20;

fn pipe_name(path: &Path) -> String {
    let digest = hex::encode(Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes()));
    format!(r"\\.\pipe\nier-{}", &digest[..32])
}

fn socket(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("run/nier.sock")
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn sddl_of(descriptor: PSECURITY_DESCRIPTOR) -> String {
    let (mut text, mut len) = (null_mut(), 0u32);
    let ok = unsafe { ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut text, &mut len) };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    let units = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
    let out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, units) });
    unsafe { LocalFree(text.cast()) };
    out
}

/// The entries of an access list as (type, rights, who).
fn entries(sddl: &str) -> BTreeSet<(String, String, String)> {
    sddl.split('(')
        .skip(1)
        .map(|ace| {
            let parts: Vec<&str> = ace.trim_end_matches(')').split(';').collect();
            (parts[0].to_string(), parts[2].to_string(), parts[5].to_string())
        })
        .collect()
}

/// The same entries as Windows writes them back, which may use short names for some accounts.
fn expected(sids: &[&str]) -> BTreeSet<(String, String, String)> {
    let text: String = sids.iter().map(|sid| format!("(A;;FA;;;{sid})")).collect();
    let text = wide(std::ffi::OsStr::new(&format!("D:P{text}")));
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    let out = entries(&sddl_of(descriptor));
    unsafe { LocalFree(descriptor) };
    out
}

fn file_sddl(path: &Path) -> String {
    let name = wide(path.as_os_str());
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    let code = unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut descriptor) };
    assert_eq!(code, 0);
    let out = sddl_of(descriptor);
    unsafe { LocalFree(descriptor as *mut c_void) };
    out
}

fn my_sid() -> String {
    let out = std::process::Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.trim().rsplit(',').next().unwrap().trim_matches('"').to_string()
}

fn serve(path: &Path, router: Router) -> JoinHandle<()> {
    let listener = ipc::bind(path).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() })
}

fn echo(word: &'static str) -> Router {
    Router::new().route("/word", get(move || async move { Json(word) }))
}

async fn word(path: &Path) -> std::io::Result<serde_json::Value> {
    let (status, body) = SocketCaller { socket: path.into(), token: "t".into() }.call("GET", "/word", None).await?;
    assert_eq!(status, 200);
    Ok(body)
}

#[tokio::test(flavor = "multi_thread")]
async fn fifty_calls_at_once_reach_the_internal_routes() {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (77, ?, 'fake', 'nier-77', ?, 'warm', 1, 1)")
        .bind(thread)
        .bind(token_hash("tok-alpha"))
        .execute(&env.state.pool)
        .await
        .unwrap();
    let path = env.state.config.socket_path.clone();
    let (state, served) = (env.state.clone(), path.clone());
    let server = tokio::spawn(async move { nier::internal::serve_at(state, &served).await.unwrap() });
    let deadline = Instant::now() + Duration::from_secs(10);
    while ipc::connect(&path).await.is_err() {
        assert!(Instant::now() < deadline, "the server never listened");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let caller = SocketCaller { socket: path.clone(), token: "tok-alpha".into() };
    let calls = (0..50).map(|_| caller.call("GET", "/internal/topics", None));
    for answer in futures_util::future::join_all(calls).await {
        let (status, body) = answer.unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["topics"][0]["name"], "alpha");
    }
    let stranger = SocketCaller { socket: path, token: "wrong".into() };
    assert_eq!(stranger.call("GET", "/internal/topics", None).await.unwrap().0, 401);
    server.abort();
}

#[tokio::test]
async fn a_second_bind_on_the_same_name_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let first = ipc::bind(&path).unwrap();
    assert!(ipc::bind(&path).is_err());
    assert!(ipc::bind(Path::new(&path.to_string_lossy().to_uppercase())).is_err(), "the name ignores the case of the path");
    drop(first);
    ipc::bind(&path).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_before_the_server_fails_at_once_and_works_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let asked = Instant::now();
    assert_eq!(word(&path).await.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    assert!(asked.elapsed() < Duration::from_secs(2));
    let server = serve(&path, echo("here"));
    assert_eq!(word(&path).await.unwrap(), "here");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_restarts_on_the_same_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let server = serve(&path, echo("first"));
    assert_eq!(word(&path).await.unwrap(), "first");
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    let deadline = Instant::now() + Duration::from_secs(5);
    let listener = loop {
        match ipc::bind(&path) {
            Ok(listener) => break listener,
            Err(e) => assert!(Instant::now() < deadline, "{e:#}"),
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let server = tokio::spawn(async move { axum::serve(listener, echo("second")).await.unwrap() });
    assert_eq!(word(&path).await.unwrap(), "second");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_that_hang_up_do_not_stop_the_listener() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let listener = ipc::bind(&path).unwrap();
    drop(ipc::connect(&path).await.unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, echo("still")).await.unwrap() });
    for _ in 0..100 {
        drop(ipc::connect(&path).await.unwrap());
    }
    assert_eq!(word(&path).await.unwrap(), "still");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_answer_arrives_whole_even_when_read_late() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let server = serve(&path, Router::new().route("/big", get(|| async { Json("x".repeat(BIG)) })));
    let caller = SocketCaller { socket: path.clone(), token: "t".into() };
    for _ in 0..5 {
        let (status, body) = caller.call("GET", "/big", None).await.unwrap();
        assert_eq!((status, body.as_str().map(str::len)), (200, Some(BIG)));
    }
    let mut late = ipc::connect(&path).await.unwrap();
    late.write_all(b"GET /big HTTP/1.1\r\nHost: nier\r\nConnection: close\r\n\r\n").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut raw = Vec::new();
    late.read_to_end(&mut raw).await.unwrap();
    assert_eq!(parse_response(&raw).unwrap().1.as_str().map(str::len), Some(BIG));
    server.abort();
}

#[tokio::test]
async fn a_busy_pipe_is_waited_for_five_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let name = pipe_name(&socket(&dir));
    let _only = ServerOptions::new().create(&name).unwrap();
    let _first = ipc::connect_pipe(&name).await.unwrap();
    let asked = Instant::now();
    let refused = ipc::connect_pipe(&name).await.unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(ERROR_PIPE_BUSY as i32), "{refused}");
    assert!((Duration::from_secs(5)..Duration::from_secs(8)).contains(&asked.elapsed()), "{:?}", asked.elapsed());
    let later = name.clone();
    let freed = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        ServerOptions::new().create(&later).unwrap()
    });
    ipc::connect_pipe(&name).await.unwrap();
    freed.await.unwrap();
}

#[tokio::test]
async fn the_pipe_is_open_to_this_user_and_system_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    let _listener = ipc::bind(&path).unwrap();
    let client = ClientOptions::new().open(pipe_name(&path)).unwrap();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    let code = unsafe { GetSecurityInfo(client.as_raw_handle(), SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut descriptor) };
    assert_eq!(code, 0);
    let sddl = sddl_of(descriptor);
    unsafe { LocalFree(descriptor) };
    assert_eq!(entries(&sddl), expected(&[&my_sid(), "SY"]), "{sddl}");
}

#[tokio::test]
async fn the_pipe_refuses_a_client_that_comes_through_the_network() {
    let remote = |name: &str| name.replacen(r"\\.\", r"\\localhost\", 1);
    let dir = tempfile::tempdir().unwrap();
    let path = socket(&dir);
    // The control: without the refusal this route does reach a pipe of this machine.
    let control = format!("{}-control", pipe_name(&path));
    let _open = ServerOptions::new().reject_remote_clients(false).create(&control).unwrap();
    ClientOptions::new().open(remote(&control)).unwrap();
    let _listener = ipc::bind(&path).unwrap();
    let refused = ClientOptions::new().open(remote(&pipe_name(&path))).unwrap_err();
    eprintln!("network client: {refused}");
    ClientOptions::new().open(pipe_name(&path)).unwrap();
}

/// Pipes Windows services open to everyone, standing for a name another account took first.
#[tokio::test]
async fn a_pipe_served_by_another_account_is_refused() {
    let mut checked = 0;
    for service in ["ntsvcs", "eventlog", "srvsvc", "wkssvc", "lsass"] {
        let refused = ipc::connect_pipe(&format!(r"\\.\pipe\{service}")).await.unwrap_err();
        eprintln!("{service}: {refused}");
        checked += usize::from(refused.to_string().starts_with("pipe server refused"));
    }
    assert!(checked > 0, "no service pipe could be opened, so the check never ran");
}

#[test]
fn private_files_and_folders_have_no_other_account() {
    let dir = tempfile::tempdir().unwrap();
    let mine = expected(&[&my_sid(), "SY", "BA"]);
    let trustees = |p: &Path| entries(&file_sddl(p)).into_iter().map(|e| e.2).collect::<BTreeSet<_>>();
    let allowed: BTreeSet<String> = mine.iter().map(|e| e.2.clone()).collect();

    let key = dir.path().join("key");
    files::write_private(&key, b"secret").unwrap();
    assert_eq!(trustees(&key), allowed, "{}", file_sddl(&key));
    assert!(files::is_private(&key).unwrap());

    let open = dir.path().join("open");
    std::fs::write(&open, "old").unwrap();
    grant_everyone(&open);
    files::write_private(&open, b"secret").unwrap();
    assert_eq!(trustees(&open), allowed, "{}", file_sddl(&open));

    let private = dir.path().join("private");
    files::create_private_dir(&private).unwrap();
    std::fs::write(private.join("inside"), "x").unwrap();
    assert_eq!(trustees(&private), allowed, "{}", file_sddl(&private));
    assert_eq!(trustees(&private.join("inside")), allowed);

    grant_everyone(&key);
    assert!(!files::is_private(&key).unwrap(), "{}", file_sddl(&key));
}

fn grant_everyone(path: &Path) {
    let done = std::process::Command::new("icacls").arg(path).args(["/grant", "*S-1-1-0:R"]).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
}
