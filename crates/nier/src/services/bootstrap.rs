use crate::engine::INTERNAL_MARKER;
use std::path::{Path, PathBuf};

const MAX_HANDOFF_BYTES: usize = 20_000;
const MAX_EVENT_BYTES: usize = 4_000;

#[derive(Clone, Debug, PartialEq)]
pub struct TailItem {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HandoffState {
    Missing,
    Present { text: String },
}

#[derive(Clone, Debug)]
pub struct HandoffFile {
    pub path: PathBuf,
    pub text: String,
    pub modified_ms: i64,
}

pub fn handoff_dir(folder: &Path) -> PathBuf {
    folder.join("handoffs")
}

pub fn latest_handoff(folder: &Path) -> Option<HandoffFile> {
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in std::fs::read_dir(handoff_dir(folder)).ok()?.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let meta = entry.metadata().ok()?;
        if meta.len() == 0 {
            continue;
        }
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
        if best.as_ref().is_none_or(|(m, _)| modified > *m) {
            best = Some((modified, path));
        }
    }
    let (modified_ms, path) = best?;
    let text = std::fs::read_to_string(&path).ok()?;
    Some(HandoffFile { path, text, modified_ms })
}

pub fn is_stale(handoff_modified_ms: i64, last_visible_event_ts: Option<i64>) -> bool {
    last_visible_event_ts.is_some_and(|ts| handoff_modified_ms < ts)
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut]", &text[..end])
}

pub fn tool_notes() -> &'static str {
    "Tools of the Nier interface: mcp__nier__signal (press a button: verb and text) and mcp__nier__history_search \
     (search this topic's earlier conversation). They are deferred: load them with ToolSearch before first use."
}

pub fn build(handoff: &HandoffState, tail: &[TailItem]) -> String {
    let mut out = format!("{INTERNAL_MARKER} bootstrap. You continue an existing conversation with the user; the user must not notice a new session.\n\n");
    out.push_str(tool_notes());
    out.push_str("\n\n");
    match handoff {
        HandoffState::Present { text } => {
            out.push_str("## Latest handoff\n");
            out.push_str(&clip(text, MAX_HANDOFF_BYTES));
            out.push_str("\n\n");
        }
        HandoffState::Missing => out.push_str("## Latest handoff\nnone\n\n"),
    }
    if !tail.is_empty() {
        out.push_str("## Last messages, oldest first\n");
        for item in tail {
            out.push_str(&format!("[{}] {}\n", item.role, clip(&item.text, MAX_EVENT_BYTES)));
        }
        out.push('\n');
    }
    out.push_str("Reply with the single word: ok. Do not act on the history until the user writes.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail() -> Vec<TailItem> {
        vec![TailItem { role: "user".into(), text: "question".into() }, TailItem { role: "assistant".into(), text: "answer".into() }]
    }

    #[test]
    fn starts_with_marker_and_names_tools() {
        let text = build(&HandoffState::Missing, &[]);
        assert!(text.starts_with(INTERNAL_MARKER));
        assert!(text.contains("mcp__nier__signal") && text.contains("mcp__nier__history_search"));
    }

    #[test]
    fn handoff_present_missing_and_tail() {
        let with = build(&HandoffState::Present { text: "NEXT STEP: x".into() }, &tail());
        assert!(with.contains("NEXT STEP: x") && with.contains("[user] question") && with.contains("[assistant] answer"));
        assert!(with.find("question").unwrap() < with.find("answer").unwrap());
        let without = build(&HandoffState::Missing, &tail());
        assert!(without.contains("## Latest handoff\nnone"));
    }

    #[test]
    fn long_parts_are_clipped_on_char_boundaries() {
        let long = "e\u{301}".repeat(MAX_EVENT_BYTES);
        let out = build(&HandoffState::Missing, &[TailItem { role: "user".into(), text: long }]);
        assert!(out.contains("[cut]"));
    }

    #[test]
    fn staleness() {
        assert!(is_stale(100, Some(200)));
        assert!(!is_stale(300, Some(200)));
        assert!(!is_stale(100, None));
    }

    #[test]
    fn latest_handoff_picks_newest_md() {
        let dir = tempfile::tempdir().unwrap();
        assert!(latest_handoff(dir.path()).is_none());
        let hd = handoff_dir(dir.path());
        std::fs::create_dir_all(&hd).unwrap();
        std::fs::write(hd.join("a.md"), "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(hd.join("b.md"), "new").unwrap();
        std::fs::write(hd.join("c.txt"), "ignored").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(hd.join("empty.md"), "").unwrap();
        assert_eq!(latest_handoff(dir.path()).unwrap().text, "new");
    }
}
