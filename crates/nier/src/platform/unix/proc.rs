pub use crate::platform::shared::Proc;
use std::os::unix::fs::MetadataExt;

pub fn list_own() -> Vec<Proc> {
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if me.is_some() && e.metadata().map(|m| m.uid()).ok() != me {
            continue;
        }
        let Ok(cwd) = std::fs::read_link(e.path().join("cwd")) else { continue };
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default().trim().to_string();
        out.push(Proc { pid, comm, cwd });
    }
    out
}

pub fn start_time(pid: u32) -> Option<u64> {
    live_start(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn live_start(stat: &str) -> Option<u64> {
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

pub fn bytes_read() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/io").ok()?;
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<u64>().ok());
    Some(field("read_bytes:")? + field("write_bytes:")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_time_is_field_22_and_a_dead_process_has_none() {
        let rest = "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 424242 20";
        assert_eq!(live_start(&format!("77 (a ) b) S {rest}")), Some(424242));
        assert_eq!(live_start(&format!("77 (bash) Z {rest}")), None);
        assert_eq!(live_start("garbage"), None);
        assert!(start_time(std::process::id()).is_some());
    }
}
