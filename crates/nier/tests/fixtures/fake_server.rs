//! Stands for `nier.exe` under the supervisor: it notes what it was given in `%USERPROFILE%\fake`.
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "-".into())
}

fn append(path: PathBuf, line: &str) {
    let mut file = OpenOptions::new().create(true).append(true).open(path).unwrap();
    file.write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn service(dir: &Path, words: &[&str]) {
    let status = Command::new(var("FAKE_NIER")).arg("service").args(words).status().unwrap();
    append(dir.join("update.log"), &format!("{} {:?}", words.join(" "), status.code()));
}

fn main() {
    let dir = PathBuf::from(var("USERPROFILE")).join("fake");
    std::fs::create_dir_all(&dir).unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap().display().to_string();
    if args.join(" ") == "update apply" {
        append(dir.join("update.log"), &format!("began {}", std::process::id()));
        if var("FAKE_NIER") != "-" {
            // The updater's calls, in its order, then those of its way back.
            service(&dir, &["daemon-reload"]);
            service(&dir, &["restart", "nier"]);
            service(&dir, &["stop", "nier"]);
            service(&dir, &["daemon-reload"]);
            service(&dir, &["start", "nier"]);
        }
        append(dir.join("update.log"), "done");
        return;
    }
    let names = ["NIER_HTTP", "NIER_TOPICS", "NIER_SCRATCH", "NIER_MODEL", "NIER_EFFORT", "PATH", "FAKE_VALUE", "FAKE_OUTER", "USERPROFILE"];
    let env: String = names.iter().map(|n| format!("{n}={}\n", var(n))).collect();
    std::fs::write(dir.join("env.txt"), format!("{env}secret_length={}\n", var("FAKE_SECRET").len())).unwrap();
    append(dir.join("starts.log"), &format!("{}|{}|{exe}", std::process::id(), args.join(" ")));
    println!("fake server up");
    eprintln!("fake server errors");
    match var("FAKE_MODE").as_str() {
        "crash" => std::process::exit(3),
        "exit0" => std::process::exit(0),
        "listen" => {
            let listener = std::net::TcpListener::bind(var("NIER_HTTP")).unwrap();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0u8; 2048]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}");
            }
        }
        _ => loop {
            std::thread::sleep(Duration::from_secs(1));
        },
    }
}
