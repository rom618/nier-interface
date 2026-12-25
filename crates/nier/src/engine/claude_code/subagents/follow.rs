use crate::platform::files;
use crate::util::sync::lock;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

const CHECKED: usize = 256;

pub(super) trait Feed: Default {
    fn feed(&mut self, line: &str);
}

#[derive(Default)]
pub(super) struct Follow<S: Feed> {
    seen: Option<(u64, u64, SystemTime)>,
    offset: u64,
    before: Vec<u8>,
    pub(super) state: S,
}

impl<S: Feed> Follow<S> {
    /// Brings the state up to date with the file; returns how many bytes that took.
    pub(super) fn update(&mut self, path: &Path) -> Option<usize> {
        let mut file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        let now = (files::file_id(path).ok()?.file, meta.len(), meta.modified().ok()?);
        if self.seen == Some(now) {
            return Some(0);
        }
        let mut checked = Vec::new();
        let grew = self.seen.is_some_and(|(inode, len, _)| inode == now.0 && now.1 > len) && {
            file.seek(SeekFrom::Start(self.offset - self.before.len() as u64)).ok()?;
            (&mut file).take(self.before.len() as u64).read_to_end(&mut checked).ok()?;
            checked == self.before
        };
        if !grew {
            *self = Self::default();
        }
        file.seek(SeekFrom::Start(self.offset)).ok()?;
        let mut fresh = Vec::new();
        file.take(now.1 - self.offset).read_to_end(&mut fresh).ok()?;
        self.consume(&fresh)?;
        self.seen = Some(now);
        Some(checked.len() + fresh.len())
    }

    fn consume(&mut self, bytes: &[u8]) -> Option<()> {
        let mut used = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        if serde_json::from_slice::<serde::de::IgnoredAny>(&bytes[used..]).is_ok() {
            used = bytes.len();
        }
        std::str::from_utf8(&bytes[..used]).ok()?.lines().for_each(|line| self.state.feed(line));
        self.before.extend_from_slice(&bytes[used.saturating_sub(CHECKED)..used]);
        self.before.drain(..self.before.len().saturating_sub(CHECKED));
        self.offset += used as u64;
        Some(())
    }
}

pub(super) type Cache<S> = LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<Follow<S>>>>>>;

pub(super) fn read<S: Feed, R>(cache: &Cache<S>, path: &Path, answer: impl FnOnce(&S) -> R) -> Option<R> {
    let slot = lock(cache).entry(path.to_path_buf()).or_default().clone();
    let mut followed = lock(&slot);
    if followed.update(path).is_none() {
        lock(cache).remove(path);
        return None;
    }
    Some(answer(&followed.state))
}

#[cfg(test)]
mod tests {
    use super::super::{Transcript, list_in, read_agent};
    use super::*;
    use serde_json::{Value, json};
    use std::io::Write;

    fn at(role: &str, second: u32, message: Value) -> Value {
        json!({"type": role, "timestamp": format!("2026-11-30T10:00:{second:02}.000Z"), "message": message})
    }

    fn note(id: &str) -> String {
        format!("<task-notification>\n<task-id>{id}</task-id>\n<status>killed</status>\n</task-notification>")
    }

    fn transcript() -> String {
        let usage = json!({"input_tokens": 10, "cache_read_input_tokens": 100, "output_tokens": 5});
        let call = json!({"id": "m1", "model": "haiku", "usage": usage, "content": [{"type": "tool_use", "id": "t1", "name": "Grep", "input": {"pattern": "défaut"}}]});
        let said = json!({"id": "m1", "model": "haiku", "usage": usage, "content": [{"type": "text", "text": "cherché, trouvé"}]});
        let done = json!({"id": "m2", "model": "haiku", "usage": usage, "content": [{"type": "text", "text": "fini"}]});
        let mut resume = at("user", 40, json!({"content": "carry on"}));
        resume["isMeta"] = json!(true);
        resume["origin"] = json!({"kind": "coordinator"});
        let lines = [
            at("user", 0, json!({"content": "find the bug"})),
            at("assistant", 2, said),
            at("assistant", 3, call),
            at("user", 6, json!({"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a.rs:1"}]})),
            json!({"type": "attachment", "timestamp": "2026-11-30T10:00:07.000Z", "attachment": {"type": "queued_command", "prompt": note("dated")}}),
            json!({"type": "api-request-blob", "hash": "h1", "message": {"role": "system", "content": note("blob")}}),
            json!({"type": "api-request", "timestamp": "2026-11-30T10:00:08.000Z"}),
            at("assistant", 9, done),
            resume,
            at("user", 41, json!({"content": [{"type": "text", "text": "[Request interrupted by user]"}]})),
        ];
        lines.iter().map(|l| l.to_string() + "\n").collect()
    }

    fn append(path: &Path, bytes: &[u8]) {
        std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(bytes).unwrap();
    }

    fn whole(bytes: &[u8]) -> Option<(crate::engine::claude_code::subagents::SubAgentInfo, super::super::Ended)> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-a.jsonl");
        std::fs::write(&path, bytes).unwrap();
        read_agent("a", &path)
    }

    fn answer(follow: &Follow<Transcript>) -> (crate::engine::claude_code::subagents::SubAgentInfo, super::super::Ended) {
        (follow.state.so_far(), follow.state.told.ended.clone())
    }

    fn fresh(path: &Path) -> Follow<Transcript> {
        let mut follow = Follow::<Transcript>::default();
        follow.update(path).unwrap();
        follow
    }

    #[test]
    fn a_file_read_as_it_grows_gives_what_reading_it_whole_gives() {
        let text = transcript().into_bytes();
        let mut cuts = Vec::new();
        let mut start = 0;
        for end in (0..text.len()).filter(|&i| text[i] == b'\n') {
            cuts.extend([(start + end) / 2, end, end + 1]);
            start = end + 1;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-a.jsonl");
        let mut written = 0;
        for cut in cuts {
            append(&path, &text[written..cut]);
            written = cut;
            assert_eq!(read_agent("a", &path), whole(&text[..cut]), "cut at {cut}");
        }
        let (info, told) = whole(&text).unwrap();
        assert_eq!((info.turns, info.output_tokens, info.active_ms, info.model.as_str()), (2, 10, 10_000, "haiku"));
        assert_eq!(told.len(), 2);
    }

    #[test]
    fn only_what_was_appended_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-a.jsonl");
        let text = transcript();
        append(&path, text.as_bytes());
        let mut follow = Follow::<Transcript>::default();
        assert_eq!(follow.update(&path), Some(text.len()));
        assert_eq!(follow.update(&path), Some(0));
        let more = at("assistant", 50, json!({"content": [{"type": "text", "text": "more"}]})).to_string() + "\n";
        append(&path, more.as_bytes());
        assert_eq!(follow.update(&path), Some(CHECKED + more.len()));
        assert_eq!(answer(&follow), answer(&fresh(&path)));
    }

    #[test]
    fn a_rewritten_file_is_read_again_from_the_start() {
        let text = transcript();
        let other = text.replace("\"haiku\"", "\"opus_\"");
        let shorter: String = other.split_inclusive('\n').take(4).collect();
        let tail_changed = format!("{}{}", text.replace("Request interrupted by user", "Request interrupted by USER"), text);
        for (name, content, renamed) in [("shorter", &shorter, false), ("same length", &other, false), ("renamed over", &other, true), ("longer, other end", &tail_changed, false)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("agent-a.jsonl");
            std::fs::write(&path, &text).unwrap();
            let mut follow = fresh(&path);
            let written = std::fs::metadata(&path).unwrap().modified().unwrap();
            let target = if renamed { dir.path().join("next") } else { path.clone() };
            std::fs::write(&target, content).unwrap();
            let stamp = if renamed { written } else { written + std::time::Duration::from_secs(5) };
            std::fs::File::options().write(true).open(&target).unwrap().set_modified(stamp).unwrap();
            std::fs::rename(&target, &path).unwrap();
            let checked = if content.len() > text.len() { CHECKED } else { 0 };
            assert_eq!(follow.update(&path), Some(checked + content.len()), "{name}");
            assert_eq!(answer(&follow), answer(&fresh(&path)), "{name}");
        }
    }

    fn agent(dir: &Path, id: &str, meta: Value, lines: &str) {
        std::fs::write(dir.join(format!("agent-{id}.jsonl")), lines).unwrap();
        std::fs::write(dir.join(format!("agent-{id}.meta.json")), meta.to_string()).unwrap();
    }

    #[test]
    fn a_changed_meta_applies_to_an_unchanged_transcript() {
        let dir = tempfile::tempdir().unwrap();
        agent(dir.path(), "a", json!({}), &transcript());
        assert_eq!(list_in(dir.path())[0].state, "running");
        std::fs::write(dir.path().join("agent-a.meta.json"), json!({"finished": true, "model": "sonnet"}).to_string()).unwrap();
        let info = &list_in(dir.path())[0];
        assert_eq!((info.state.as_str(), info.model.as_str()), ("done", "sonnet"));
    }

    #[test]
    fn a_notification_appended_later_to_the_caller_or_the_session_ends_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let go = at("user", 0, json!({"content": "go"})).to_string() + "\n";
        for (id, meta) in [("p", json!({})), ("c", json!({"parentAgentId": "p"})), ("d", json!({}))] {
            agent(&sub, id, meta, &go);
        }
        let session = dir.path().join("sess.jsonl");
        append(&session, go.as_bytes());
        let states = || list_in(&sub).into_iter().map(|i| (i.agent_id, i.state)).collect::<Vec<_>>();
        assert!(states().iter().all(|(_, s)| s == "running"));
        let told = |id: &str| json!({"type": "queue-operation", "timestamp": "2026-11-30T10:00:09.000Z", "content": note(id)}).to_string() + "\n";
        append(&sub.join("agent-p.jsonl"), told("c").as_bytes());
        append(&session, told("d").as_bytes());
        assert_eq!(states(), [("c".into(), "done".into()), ("d".into(), "done".into()), ("p".into(), "running".into())]);
    }

    #[test]
    fn two_readers_of_a_growing_file_do_not_count_a_line_twice() {
        let text = transcript().repeat(20);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-a.jsonl");
        append(&path, b"");
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    while !done.load(std::sync::atomic::Ordering::Relaxed) {
                        read_agent("a", &path);
                    }
                });
            }
            for piece in text.as_bytes().chunks(97) {
                append(&path, piece);
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(read_agent("a", &path), whole(text.as_bytes()));
    }
}
