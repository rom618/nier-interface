//! `nier update` typed in a terminal, where only `nier.env` holds the update address.
#![cfg(windows)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

/// Answers every request with a manifest whose build is the first folder of the path, never a newer one.
fn feed() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap();
            let path = String::from_utf8_lossy(&request[..read]).split_whitespace().nth(1).unwrap_or_default().to_string();
            let build = path.split('/').nth(1).unwrap_or_default().to_string();
            seen.lock().unwrap().push(path);
            let body = format!(r#"{{"build":"{build}","commit":"c","subject":"s","sha256":"0","committed_at":0}}"#);
            let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    (url, asked)
}

fn update(home: &Path, verb: &str, url: Option<&str>) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nier"));
    command.args(["update", verb]).env("USERPROFILE", home).env_remove("NIER_UPDATE_URL").env_remove("NIER_UPDATE_DIR");
    if let Some(url) = url {
        command.env("NIER_UPDATE_URL", url);
    }
    let out = command.output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn update_reads_its_address_from_nier_env_and_the_environment_wins() {
    let home = tempfile::tempdir().unwrap();
    let (url, asked) = feed();

    let (ok, printed) = update(home.path(), "check", None);
    assert!(!ok && printed.contains("NIER_UPDATE_URL is not set"), "{printed}");

    let settings = home.path().join(".config").join("nier");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("nier.env"), format!("\u{feff}# feed\r\nNIER_UPDATE_URL=\"{url}/from-file\"\r\n")).unwrap();

    let (ok, printed) = update(home.path(), "check", None);
    assert!(ok && printed.contains(r#""latest":"from-file""#), "{printed}");
    let (ok, printed) = update(home.path(), "check", Some(&format!("{url}/from-environment")));
    assert!(ok && printed.contains(r#""latest":"from-environment""#), "{printed}");

    asked.lock().unwrap().clear();
    let (ok, printed) = update(home.path(), "apply", None);
    assert!(ok, "{printed}");
    assert_eq!(*asked.lock().unwrap(), ["/from-file/latest-windows.json"], "{printed}");
}
