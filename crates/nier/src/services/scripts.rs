use crate::AppState;
use crate::db::items as q;
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{self, ItemView};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub fn polkit_agent_running() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    rd.filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit())).any(|e| {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if is_agent_comm(&comm) {
            return true;
        }
        let mine = std::fs::metadata(e.path()).map(|m| Some(m.uid()) == me).unwrap_or(false);
        mine && !is_helper_comm(&comm) && has_agent_library(&std::fs::read_to_string(e.path().join("maps")).unwrap_or_default())
    })
}

pub fn is_helper_comm(comm: &str) -> bool {
    matches!(comm.trim(), "pkexec" | "polkitd" | "pkcheck" | "pkaction" | "pkttyagent")
}

pub fn has_agent_library(maps: &str) -> bool {
    maps.lines().any(|l| l.contains("libpolkit-agent-1"))
}

pub fn is_agent_comm(comm: &str) -> bool {
    let comm = comm.trim().to_ascii_lowercase();
    (comm.contains("polkit") || comm.contains("policykit")) && comm != "polkitd"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_names_are_told_apart_from_the_daemon() {
        for ok in ["hyprpolkitagent\n", "polkit-gnome-au", "lxqt-policykit", "polkit-kde-auth"] {
            assert!(is_agent_comm(ok), "{ok}");
        }
        for no in ["polkitd\n", "bash", "systemd", ""] {
            assert!(!is_agent_comm(no), "{no}");
        }
    }

    #[test]
    fn a_shell_that_maps_the_polkit_agent_library_counts_as_an_agent_but_pkexec_does_not() {
        let maps = "7f00-7f01 r--p 0 00:00 0 /usr/lib/libpolkit-agent-1.so.0.0.0\n7f02-7f03 r--p 0 00:00 0 /usr/lib/libc.so.6\n";
        assert!(has_agent_library(maps));
        assert!(!has_agent_library("7f02-7f03 r--p 0 00:00 0 /usr/lib/libpolkit-gobject-1.so.0.0.0\n"));
        assert!(is_helper_comm("pkexec\n") && is_helper_comm("pkttyagent") && !is_helper_comm("qs\n"));
    }

    #[test]
    fn log_sits_beside_the_script() {
        assert_eq!(log_path_for(Path::new("/a/b/setup.sh")), PathBuf::from("/a/b/setup.log"));
    }
}

pub fn log_path_for(script: &Path) -> PathBuf {
    script.with_extension("log")
}

pub async fn run(state: &AppState, item_id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?;
    if item.kind != "script" {
        return Err(ServiceError::BadRequest("only script items can run".into()));
    }
    if item.state != "open" || item.run_state.as_deref() == Some("running") {
        return Err(ServiceError::Conflict("script already ran or is running".into()));
    }
    let cmd = PathBuf::from(item.cmd.clone().unwrap_or_default());
    if !cmd.is_absolute() {
        return Err(ServiceError::BadRequest("the script path is not absolute".into()));
    }
    if !cmd.is_file() {
        let note = format!("its script {} no longer exists; do not run it, make it again if it is still needed", cmd.display());
        return crate::services::item_actions::dismiss_script(state, item, note).await;
    }
    if item.sudo && !state.config.polkit_agent.unwrap_or_else(polkit_agent_running) {
        return Err(ServiceError::Conflict("no polkit authentication agent runs in this session; run the script in a terminal with sudo".into()));
    }
    let log_path = log_path_for(&cmd);
    let log_file = tokio::fs::File::create(&log_path).await.map_err(|e| ServiceError::Conflict(format!("cannot write the log beside the script: {e}")))?;
    q::set_run(&state.pool, item_id, "running", None, Some(&log_path.to_string_lossy()), now_ms()).await?;
    let view = items::publish(state, q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?).await?;
    let state = state.clone();
    tokio::spawn(async move { execute(state, item_id, cmd, item.sudo, item.topic_id, log_path, log_file).await });
    Ok(view)
}

async fn execute(state: AppState, item_id: i64, cmd: PathBuf, sudo: bool, topic_id: Option<i64>, log_path: PathBuf, mut log: tokio::fs::File) {
    let cwd = match topic_id {
        Some(t) => crate::db::topics::get_topic(&state.pool, t).await.ok().flatten().map(|t| PathBuf::from(t.folder)),
        None => None,
    };
    let mut command = if sudo {
        let mut c = tokio::process::Command::new("pkexec");
        c.arg(&cmd);
        c
    } else {
        tokio::process::Command::new(&cmd)
    };
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let (code, spawn_error) = match command.spawn() {
        Err(e) => (None, Some(e.to_string())),
        Ok(mut child) => {
            let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(256);
            for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)].into_iter().flatten() {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stream).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if tx.send(line).await.is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(200));
            let mut dirty = false;
            loop {
                tokio::select! {
                    line = rx.recv() => match line {
                        Some(l) => {
                            let _ = log.write_all(format!("{l}\n").as_bytes()).await;
                            dirty = true;
                        }
                        None => break,
                    },
                    _ = tick.tick() => {
                        if dirty {
                            let _ = log.flush().await;
                            if let Ok(Some(row)) = q::get(&state.pool, item_id).await {
                                let _ = items::publish(&state, row).await;
                            }
                            dirty = false;
                        }
                    }
                }
            }
            let _ = log.flush().await;
            let status = child.wait().await.ok();
            (status.and_then(|s| s.code()).map(i64::from), None)
        }
    };
    if let Some(e) = &spawn_error {
        let _ = log.write_all(format!("could not start: {e}\n").as_bytes()).await;
        let _ = log.flush().await;
    }
    let ok = code == Some(0);
    let _ = q::set_run(&state.pool, item_id, if ok { "done" } else { "failed" }, code.or(Some(-1)), None, now_ms()).await;
    let note = format!("exit {}; log {}", code.map(|c| c.to_string()).unwrap_or_else(|| "none".into()), log_path.display());
    let choice = if ok { "ran" } else { "failed" };
    if let Ok(true) = q::select(&state.pool, item_id, Some(choice), Some(&note), now_ms()).await
        && let Ok(Some(row)) = q::get(&state.pool, item_id).await
    {
        let delivered = match row.topic_id {
            Some(t) => items::deliver_now(&state, t, vec![row]).await.is_ok(),
            None => false,
        };
        if !delivered {
            tracing::warn!(item_id, "script result could not be delivered to the agent");
        }
    }
    if let Ok(Some(row)) = q::get(&state.pool, item_id).await {
        let _ = items::publish(&state, row).await;
    }
}
