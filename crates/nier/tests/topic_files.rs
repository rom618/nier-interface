mod common;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

async fn topic(env: &common::Env, name: &str) -> (i64, std::path::PathBuf) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    (t["id"].as_i64().unwrap(), std::path::PathBuf::from(t["folder"].as_str().unwrap()))
}

struct Raw {
    status: u16,
    content_type: Option<String>,
    csp: Option<String>,
    body: Vec<u8>,
}

async fn raw_call(env: &common::Env, method: &str, path: &str, body: Vec<u8>) -> Raw {
    let req = Request::builder().method(method).uri(path).header("x-nier-client", common::CLIENT_TOKEN).body(Body::from(body)).unwrap();
    let res = env.app().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let h = |k: &str| res.headers().get(k).map(|v| v.to_str().unwrap().to_string());
    let (content_type, csp) = (h("content-type"), h("content-security-policy"));
    Raw { status, content_type, csp, body: res.into_body().collect().await.unwrap().to_bytes().to_vec() }
}

#[tokio::test]
async fn uc_files_1_create_makes_the_id_folder_with_the_layout() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "Fresh One").await;
    assert_eq!(folder, env.state.config.topics_dir.join(id.to_string()));
    for d in ["in", "out", "pending", "handoffs"] {
        assert!(folder.join(d).is_dir(), "{d}");
    }
    for d in ["work", "tmp"] {
        assert!(!folder.join(d).exists(), "{d}");
    }
    let scratch = env.state.config.scratch_dir.join(id.to_string());
    for d in ["work", "tmp", "out"] {
        assert!(scratch.join(d).is_dir(), "scratch {d}");
    }
}

#[tokio::test]
async fn uc_files_3_upload_into_in_conflicts_and_replaces() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "up").await;
    let url = format!("/api/topics/{id}/folder/in/report.txt");
    let r = raw_call(&env, "PUT", &url, b"first".to_vec()).await;
    assert_eq!(r.status, 201);
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&r.body).unwrap(), json!({"path": "in/report.txt", "size": 5}));
    assert_eq!(std::fs::read(folder.join("in/report.txt")).unwrap(), b"first");
    let r = raw_call(&env, "PUT", &url, b"second".to_vec()).await;
    assert_eq!(r.status, 409);
    assert_eq!(std::fs::read(folder.join("in/report.txt")).unwrap(), b"first");
    let r = raw_call(&env, "PUT", &format!("{url}?replace=true"), b"second!".to_vec()).await;
    assert_eq!(r.status, 201);
    assert_eq!(std::fs::read(folder.join("in/report.txt")).unwrap(), b"second!");
    let leftovers: Vec<_> = std::fs::read_dir(folder.join("in")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(leftovers, vec!["report.txt"]);
}

#[tokio::test]
async fn upload_rejects_bad_names_unknown_topics_and_big_bodies() {
    let env = common::env_with(|c| c.upload_max_bytes = 10).await;
    let (id, folder) = topic(&env, "up2").await;
    for name in [".hidden", "a%2Fb", "x".repeat(201).as_str()] {
        let r = raw_call(&env, "PUT", &format!("/api/topics/{id}/folder/in/{name}"), b"x".to_vec()).await;
        assert_eq!(r.status, 400, "{name}");
    }
    let r = raw_call(&env, "PUT", "/api/topics/999/folder/in/a.txt", b"x".to_vec()).await;
    assert_eq!(r.status, 404);
    let r = raw_call(&env, "PUT", &format!("/api/topics/{id}/folder/in/big.bin"), vec![0u8; 11]).await;
    assert_eq!(r.status, 413);
    assert!(!folder.join("in/big.bin").exists());
    let r = raw_call(&env, "PUT", &format!("/api/topics/{id}/folder/in/ok.bin"), vec![0u8; 10]).await;
    assert_eq!(r.status, 201);
}

#[tokio::test]
async fn uc_files_4_paths_outside_the_topic_are_refused() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "esc").await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("x"), "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("x"), folder.join("out/link")).unwrap();
    #[cfg(windows)]
    common::symlink_dir(outside.path(), &folder.join("out/link"));
    std::fs::write(folder.join(".hidden"), "h").unwrap();
    for path in ["../x", "out/../../x", "/etc/passwd", "out/link", ".hidden", ".claude/settings.json", "README.md", "scratch-out/../../x", "work/../../x"] {
        let enc = path.replace('/', "%2F");
        let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path={enc}"), vec![]).await;
        assert_eq!(r.status, 400, "{path}");
        let (s, _) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": path}))).await;
        assert_eq!(s, 400, "open {path}");
    }
}

#[tokio::test]
async fn uc_files_5_list_newest_first_and_raw_serves_bytes_with_type() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "lst").await;
    std::fs::write(folder.join("out/old.md"), "# old").unwrap();
    std::fs::File::options().write(true).open(folder.join("out/old.md")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(500)).unwrap();
    std::fs::write(folder.join("out/page.html"), "<h1>hi</h1>").unwrap();
    std::fs::write(folder.join("out/.hidden"), "x").unwrap();
    let scratch = env.state.config.scratch_dir.join(id.to_string());
    std::fs::write(scratch.join("work/w.txt"), "w").unwrap();
    std::fs::write(scratch.join("out/video.mp4"), "vvv").unwrap();
    let (s, list) = env.call("GET", &format!("/api/topics/{id}/folder?dir=out"), None).await;
    assert_eq!(s, 200);
    let paths: Vec<&str> = list.as_array().unwrap().iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["out/page.html", "out/old.md"]);
    assert_eq!((list[0]["size"].as_i64(), list[0]["dir"].as_str(), list[0]["backed_up"].as_bool()), (Some(11), Some("out"), Some(true)));
    assert!(list[0]["mtime"].as_i64().unwrap() > list[1]["mtime"].as_i64().unwrap());
    let (_, work) = env.call("GET", &format!("/api/topics/{id}/folder?dir=work"), None).await;
    assert_eq!((work[0]["path"].as_str(), work[0]["backed_up"].as_bool()), (Some("work/w.txt"), Some(false)));
    let (_, so) = env.call("GET", &format!("/api/topics/{id}/folder?dir=scratch-out"), None).await;
    assert_eq!((so[0]["path"].as_str(), so[0]["dir"].as_str(), so[0]["backed_up"].as_bool()), (Some("scratch-out/video.mp4"), Some("scratch-out"), Some(false)));
    let (s, all) = env.call("GET", &format!("/api/topics/{id}/folder?dir=outputs"), None).await;
    assert_eq!(s, 200);
    let mut got: Vec<(&str, bool)> = all.as_array().unwrap().iter().map(|e| (e["path"].as_str().unwrap(), e["backed_up"].as_bool().unwrap())).collect();
    got.sort();
    assert_eq!(got, vec![("out/old.md", true), ("out/page.html", true), ("scratch-out/video.mp4", false)]);
    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=scratch-out/video.mp4"), vec![]).await;
    assert_eq!((r.status, r.body.as_slice()), (200, b"vvv".as_slice()));
    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=work%2Fw.txt"), vec![]).await;
    assert_eq!((r.status, r.body.as_slice()), (200, b"w".as_slice()));
    let (s, _) = env.call("GET", &format!("/api/topics/{id}/folder?dir=tmp"), None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("GET", "/api/topics/999/folder?dir=out", None).await;
    assert_eq!(s, 404);

    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=out%2Fpage.html"), vec![]).await;
    assert_eq!((r.status, r.content_type.as_deref(), r.body.as_slice()), (200, Some("text/html; charset=utf-8"), b"<h1>hi</h1>".as_slice()));
    assert_eq!(r.csp.as_deref(), Some("sandbox allow-scripts"));
    std::fs::write(folder.join("out/pic.png"), [137u8, 80, 78, 71]).unwrap();
    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=out/pic.png"), vec![]).await;
    assert_eq!((r.status, r.content_type.as_deref(), r.body), (200, Some("image/png"), vec![137u8, 80, 78, 71]));
    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=out/missing.txt"), vec![]).await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn raw_over_the_limit_is_413() {
    let env = common::env_with(|c| c.raw_max_bytes = 8).await;
    let (id, folder) = topic(&env, "big").await;
    std::fs::write(folder.join("out/big.txt"), "123456789").unwrap();
    std::fs::write(folder.join("out/ok.txt"), "12345678").unwrap();
    assert_eq!(raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=out/big.txt"), vec![]).await.status, 413);
    assert_eq!(raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=out/ok.txt"), vec![]).await.status, 200);
}

#[tokio::test]
async fn uc_files_6_open_on_host_without_a_display_is_409() {
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::remove_var("DISPLAY");
    }
    let env = common::env().await;
    let (id, folder) = topic(&env, "opn").await;
    std::fs::write(folder.join("out/a.html"), "x").unwrap();
    #[cfg(unix)]
    {
        let (s, v) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": "out/a.html"}))).await;
        assert_eq!(s, 409, "{v}");
    }
    #[cfg(windows)]
    {
        std::fs::write(folder.join("out/a.cmd"), "@echo ran> \"%~dp0ran.txt\"\r\n").unwrap();
        let (s, v) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": "out/a.cmd"}))).await;
        assert_eq!(s, 200, "{v}");
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        assert!(!folder.join("out/ran.txt").exists(), "opening a script ran it");
    }
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": "out/none.html"}))).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", "/api/topics/999/folder/open", Some(json!({"path": "out/a.html"}))).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn folder_routes_need_the_client_token() {
    let env = common::env().await;
    let (id, _) = topic(&env, "auth").await;
    let (s, _) = env.call_with("GET", &format!("/api/topics/{id}/folder?dir=out"), None, &[]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("PATCH", &format!("/api/topics/{id}"), Some(json!({"goal": "x"})), &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn open_works_for_scratch_files_and_refuses_a_scratch_symlink_out() {
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::remove_var("DISPLAY");
    }
    let env = common::env().await;
    let (id, _) = topic(&env, "opn2").await;
    let scratch = env.state.config.scratch_dir.join(id.to_string());
    let (name, expected) = if cfg!(windows) { ("big.cmd", 200) } else { ("big.mp4", 409) };
    std::fs::write(scratch.join("out").join(name), "x").unwrap();
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": format!("scratch-out/{name}")}))).await;
    assert_eq!(s, expected);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("x"), "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("x"), scratch.join("work/link")).unwrap();
    #[cfg(windows)]
    common::symlink_dir(outside.path(), &scratch.join("work/link"));
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/folder/open"), Some(json!({"path": "work/link"}))).await;
    assert_eq!(s, 400);
    let r = raw_call(&env, "GET", &format!("/api/topics/{id}/folder/raw?path=work/link"), vec![]).await;
    assert_eq!(r.status, 400);
}

struct Page {
    status: u16,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

async fn preview_get(env: &common::Env, url: &str) -> Page {
    let req = Request::builder().method("GET").uri(url).body(Body::empty()).unwrap();
    let res = env.app().oneshot(req).await.unwrap();
    let (status, headers) = (res.status().as_u16(), res.headers().clone());
    Page { status, headers, body: res.into_body().collect().await.unwrap().to_bytes().to_vec() }
}

async fn mint(env: &common::Env, id: i64, path: &str) -> (u16, serde_json::Value) {
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/folder/preview"), Some(json!({"path": path}))).await;
    (s.as_u16(), v)
}

#[tokio::test]
async fn a_preview_url_serves_the_page_once_without_the_client_token_and_sandboxed() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "prev").await;
    std::fs::write(folder.join("out/page.html"), "<h1>hi</h1><script>1</script>").unwrap();
    let (s, v) = mint(&env, id, "out/page.html").await;
    assert_eq!(s, 200, "{v}");
    let url = v["url"].as_str().unwrap().to_string();
    let token = url.strip_prefix("/preview/").unwrap();
    assert!(token.len() >= 32 && token.chars().all(|c| c.is_ascii_hexdigit()), "{token}");
    let page = preview_get(&env, &url).await;
    assert_eq!(page.status, 200);
    assert_eq!(page.body, b"<h1>hi</h1><script>1</script>");
    let h = |k: &str| page.headers.get(k).map(|v| v.to_str().unwrap().to_string());
    assert_eq!(h("content-type").as_deref(), Some("text/html; charset=utf-8"));
    assert_eq!(h("content-security-policy").as_deref(), Some("sandbox allow-scripts"));
    assert_eq!(h("referrer-policy").as_deref(), Some("no-referrer"));
    assert_eq!(h("x-content-type-options").as_deref(), Some("nosniff"));
    assert_eq!(h("cache-control").as_deref(), Some("no-store"));
    assert_eq!(preview_get(&env, &url).await.status, 404);
}

#[tokio::test]
async fn each_preview_url_is_its_own_single_use_token_and_an_unknown_one_is_404() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "prev2").await;
    std::fs::write(folder.join("out/a.html"), "A").unwrap();
    std::fs::write(folder.join("out/b.png"), [137u8, 80]).unwrap();
    let (_, a) = mint(&env, id, "out/a.html").await;
    let (_, a2) = mint(&env, id, "out/a.html").await;
    let (_, b) = mint(&env, id, "out/b.png").await;
    assert_ne!(a["url"], a2["url"]);
    let page = preview_get(&env, b["url"].as_str().unwrap()).await;
    assert_eq!((page.status, page.headers["content-type"].to_str().unwrap(), page.body.as_slice()), (200, "image/png", [137u8, 80].as_slice()));
    assert_eq!(preview_get(&env, a["url"].as_str().unwrap()).await.status, 200);
    assert_eq!(preview_get(&env, a2["url"].as_str().unwrap()).await.status, 200);
    for url in ["/preview/nope", "/preview/", "/preview"] {
        assert_ne!(preview_get(&env, url).await.status, 200, "{url}");
    }
    assert_eq!(preview_get(&env, "/preview/0000000000000000000000000000000000000000000000000000000000000000").await.status, 404);
}

#[tokio::test]
async fn a_preview_is_refused_at_mint_time_outside_the_topic_for_hidden_files_and_big_files() {
    let env = common::env_with(|c| c.raw_max_bytes = 8).await;
    let (id, folder) = topic(&env, "prev3").await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("x"), "secret").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("x"), folder.join("out/link")).unwrap();
    #[cfg(windows)]
    common::symlink_dir(outside.path(), &folder.join("out/link"));
    std::fs::write(folder.join(".hidden"), "h").unwrap();
    std::fs::write(folder.join("out/big.html"), "123456789").unwrap();
    std::fs::write(folder.join("out/ok.html"), "12345678").unwrap();
    for path in ["../x", "out/../../x", "/etc/passwd", "out/link", ".hidden", ".claude/settings.json", "README.md", "scratch-out/../../x"] {
        let (s, v) = mint(&env, id, path).await;
        assert_eq!(s, 400, "{path}");
        assert!(v.get("url").is_none(), "{path}");
    }
    assert_eq!(mint(&env, id, "out/missing.html").await.0, 404);
    assert_eq!(mint(&env, id, "out").await.0, 404);
    assert_eq!(mint(&env, id, "out/big.html").await.0, 413);
    assert_eq!(mint(&env, 999, "out/ok.html").await.0, 404);
    assert_eq!(mint(&env, id, "out/ok.html").await.0, 200);
}

#[tokio::test]
async fn minting_a_preview_needs_the_client_token() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "prev4").await;
    std::fs::write(folder.join("out/a.html"), "A").unwrap();
    let (s, _) = env.call_with("POST", &format!("/api/topics/{id}/folder/preview"), Some(json!({"path": "out/a.html"})), &[]).await;
    assert_eq!(s, 401);
}
