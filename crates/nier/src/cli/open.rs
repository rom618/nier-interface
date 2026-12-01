use crate::config::Config;
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub enum Cmd {
    Open { name: String, create: bool, print_path: bool },
    Topics { needs_you: bool },
}

pub const USAGE: &str = "usage: nier open <name> [--create] [--print-path] | nier topics [--needs-you]";

pub fn parse_open(args: &[String]) -> Result<Cmd, String> {
    let (mut name, mut create, mut print_path) = (None, false, false);
    for a in args {
        match a.as_str() {
            "--create" => create = true,
            "--print-path" => print_path = true,
            f if f.starts_with("--") => return Err(format!("unknown flag {f}")),
            n if name.is_none() => name = Some(n.to_string()),
            _ => return Err("one topic name only".into()),
        }
    }
    Ok(Cmd::Open { name: name.ok_or("open needs a topic name")?, create, print_path })
}

pub fn parse_topics(args: &[String]) -> Result<Cmd, String> {
    match args {
        [] => Ok(Cmd::Topics { needs_you: false }),
        [f] if f == "--needs-you" => Ok(Cmd::Topics { needs_you: true }),
        _ => Err("topics takes only --needs-you".into()),
    }
}

pub fn format_topics(list: &Value, needs_you: bool) -> Vec<String> {
    let mut out = Vec::new();
    for t in list.as_array().into_iter().flatten() {
        let needs = t["needs_you"].as_bool().unwrap_or(false);
        if needs_you && !needs {
            continue;
        }
        out.push(format!(
            "{:>4}  {}  [{}]  items {} (blocking {}){}",
            t["id"].as_i64().unwrap_or(0),
            t["name"].as_str().unwrap_or(""),
            t["state"].as_str().unwrap_or(""),
            t["open_items"].as_i64().unwrap_or(0),
            t["blocking_items"].as_i64().unwrap_or(0),
            if needs { "  needs you" } else { "" }
        ));
    }
    out
}

async fn call(config: &Config, method: reqwest::Method, path: &str, body: Option<Value>) -> anyhow::Result<(u16, Value)> {
    let token = std::fs::read_to_string(&config.client_token_path).map_err(|e| anyhow::anyhow!("cannot read the client token at {}: {e}", config.client_token_path.display()))?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut req = reqwest::Client::new().request(method, format!("http://{}{path}", config.http_addr)).header("x-nier-client", token.trim());
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.map_err(|e| anyhow::anyhow!("nier is not answering on {}: {e}", config.http_addr))?;
    let status = res.status().as_u16();
    Ok((status, res.json().await.unwrap_or(Value::Null)))
}

pub const EXIT_WARM_WORKER: i32 = 3;

pub async fn run(config: &Config, cmd: Cmd) -> anyhow::Result<i32> {
    match cmd {
        Cmd::Topics { needs_you } => {
            let (status, body) = call(config, reqwest::Method::GET, "/api/topics", None).await?;
            if status != 200 {
                eprintln!("{status} {}", body["error"].as_str().unwrap_or(""));
                return Ok(1);
            }
            for line in format_topics(&body, needs_you) {
                println!("{line}");
            }
            Ok(0)
        }
        Cmd::Open { name, create, print_path } => {
            let (status, body) = call(config, reqwest::Method::POST, "/api/topics/open", Some(json!({"name": name, "create": create}))).await?;
            if status != 200 {
                eprintln!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("status {status}")));
                return Ok(1);
            }
            let folder = body["folder"].as_str().unwrap_or("");
            if print_path {
                println!("{folder}");
            } else {
                println!("{folder}");
                eprintln!("topic #{}{}", body["id"], if body["created"].as_bool() == Some(true) { " (created)" } else { "" });
            }
            if body["live_worker"].as_bool() == Some(true) {
                eprintln!("warning: this topic has a warm Nier worker running in the folder; pause the thread in the client before working here");
                return Ok(EXIT_WARM_WORKER);
            }
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_open_and_topics() {
        assert_eq!(parse_open(&a(&["x", "--create", "--print-path"])).unwrap(), Cmd::Open { name: "x".into(), create: true, print_path: true });
        assert!(parse_open(&a(&[])).is_err());
        assert!(parse_open(&a(&["a", "b"])).is_err());
        assert!(parse_open(&a(&["a", "--x"])).is_err());
        assert_eq!(parse_topics(&a(&["--needs-you"])).unwrap(), Cmd::Topics { needs_you: true });
        assert!(parse_topics(&a(&["x"])).is_err());
    }

    #[test]
    fn formats_and_filters_topics() {
        let list = json!([
            {"id": 1, "name": "a", "state": "active", "open_items": 2, "blocking_items": 1, "needs_you": true},
            {"id": 22, "name": "b", "state": "done", "open_items": 0, "blocking_items": 0, "needs_you": false}
        ]);
        assert_eq!(format_topics(&list, false).len(), 2);
        let only = format_topics(&list, true);
        assert_eq!(only, vec!["   1  a  [active]  items 2 (blocking 1)  needs you"]);
    }
}
