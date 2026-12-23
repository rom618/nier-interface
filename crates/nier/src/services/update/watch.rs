use super::Options;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Depth {
    Open,
    Backup,
    Migrate,
    Startup,
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub ready: bool,
    pub ok: bool,
    pub step: Option<String>,
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub pending: Vec<i64>,
    pub io: Option<u64>,
    pub pid: Option<u32>,
}

impl Answer {
    pub fn from_json(v: &serde_json::Value, build: &str) -> Option<Self> {
        if v["build"] != build {
            return None;
        }
        Some(Self {
            ready: v["phase"] != "migrating",
            ok: v["ok"] == true,
            step: v["step"].as_str().map(str::to_string),
            done: v["done"].as_u64(),
            total: v["total"].as_u64(),
            pending: v["pending"].as_array().map(|a| a.iter().filter_map(|n| n.as_i64()).collect()).unwrap_or_default(),
            io: v["io"].as_u64(),
            pid: v["pid"].as_u64().map(|p| p as u32),
        })
    }

    fn depth(&self) -> Depth {
        if self.ready {
            return Depth::Ready;
        }
        match self.step.as_deref() {
            Some("backup") => Depth::Backup,
            Some("migrate") => Depth::Migrate,
            Some("startup") => Depth::Startup,
            _ => Depth::Open,
        }
    }

    pub(super) fn line(&self) -> String {
        match self.depth() {
            Depth::Open => "starting: opening the database".to_string(),
            Depth::Backup => format!("database: backup {}/{} MB", self.done.unwrap_or(0) >> 20, self.total.unwrap_or(0) >> 20),
            Depth::Migrate => format!("database: applying {}", self.pending.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")),
            Depth::Startup => "startup tasks".to_string(),
            Depth::Ready => "ready".to_string(),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self.depth() {
            Depth::Open => "open",
            Depth::Backup => "backup",
            Depth::Migrate => "migrate",
            Depth::Startup => "startup",
            Depth::Ready => "ready",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Wait,
    Healthy,
    Rollback(String),
    Keep(String),
}

pub struct Watch {
    build: String,
    started: Instant,
    last_answer: Option<Instant>,
    mark: Option<(Option<String>, Option<u64>, Option<u64>)>,
    mark_at: Instant,
    pid: Option<u32>,
    deepest: Option<Depth>,
    ready_at: Option<Instant>,
}

fn span(d: Duration) -> String {
    match (d.as_secs(), d.as_millis()) {
        (s, _) if s >= 60 && s % 60 == 0 => format!("{} min", s / 60),
        (s, _) if s > 0 => format!("{s}s"),
        (_, ms) => format!("{ms}ms"),
    }
}

impl Watch {
    pub fn new(now: Instant, build: &str) -> Self {
        Self { build: build.to_string(), started: now, last_answer: None, mark: None, mark_at: now, pid: None, deepest: None, ready_at: None }
    }

    fn fail_by_depth(&self, reason: String) -> Verdict {
        match self.deepest {
            Some(Depth::Migrate | Depth::Startup) => Verdict::Keep(reason),
            _ => Verdict::Rollback(reason),
        }
    }

    pub fn see(&mut self, now: Instant, answer: Option<Answer>, o: &Options) -> Verdict {
        let Some(answer) = answer else {
            return match self.last_answer {
                None if now - self.started >= o.health_wait => Verdict::Rollback(format!("the service did not report build {} within {}s", self.build, o.health_wait.as_secs())),
                Some(last) if now - last >= o.stall => Verdict::Rollback("the service stopped answering".to_string()),
                _ => Verdict::Wait,
            };
        };
        self.last_answer = Some(now);
        if let Some(first) = self.pid {
            if answer.pid.is_some_and(|p| p != first) {
                return Verdict::Rollback("the service restarted".to_string());
            }
        } else {
            self.pid = answer.pid;
        }
        let depth = answer.depth();
        self.deepest = Some(self.deepest.map_or(depth, |d| d.max(depth)));
        if answer.ready {
            let since = *self.ready_at.get_or_insert(now);
            if answer.ok {
                return Verdict::Healthy;
            }
            if now - since >= o.health_wait {
                return Verdict::Rollback(format!("the service answered but stayed unhealthy for {}s", o.health_wait.as_secs()));
            }
            return Verdict::Wait;
        }
        let mark = (answer.step.clone(), answer.done, answer.io);
        if self.mark.as_ref() != Some(&mark) {
            self.mark = Some(mark);
            self.mark_at = now;
            return Verdict::Wait;
        }
        if now - self.mark_at >= o.stall {
            return self.fail_by_depth(format!("the database update made no progress for {} (step {})", span(o.stall), answer.label()));
        }
        Verdict::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::update::{STALL_SECS, STATE_REFRESH_SECS};
    use std::path::PathBuf;

    fn opts() -> Options {
        Options {
            url: String::new(),
            dir: PathBuf::new(),
            current_build: "old".into(),
            current_time: 0,
            systemctl: String::new(),
            health_url: String::new(),
            health_wait: Duration::from_secs(60),
            health_every: Duration::from_secs(1),
            drain_wait: Duration::from_secs(120),
            retry_delay: Duration::from_secs(20),
            stall: Duration::from_secs(STALL_SECS),
            state_refresh: Duration::from_secs(STATE_REFRESH_SECS),
            db_path: PathBuf::new(),
        }
    }

    fn migrating(step: &str, done: u64) -> Option<Answer> {
        Some(Answer { step: Some(step.into()), done: Some(done), pid: Some(7), ..Answer::default() })
    }

    fn ready(ok: bool) -> Option<Answer> {
        Some(Answer { ready: true, ok, pid: Some(7), ..Answer::default() })
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn migrating_ten_minutes_with_progress_then_ready_is_healthy() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        for i in 0..=20 {
            assert_eq!(w.see(t0 + secs(i * 30), migrating("backup", i), &o), Verdict::Wait, "at {}s", i * 30);
        }
        assert_eq!(w.see(t0 + secs(601), ready(true), &o), Verdict::Healthy);
    }

    #[test]
    fn migrating_with_a_frozen_mark_in_migrate_keeps() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, migrating("migrate", 0), &o), Verdict::Wait);
        assert_eq!(w.see(t0 + secs(599), migrating("migrate", 0), &o), Verdict::Wait);
        let Verdict::Keep(why) = w.see(t0 + secs(600), migrating("migrate", 0), &o) else { panic!("expected Keep") };
        assert!(why.contains("no progress for 10 min (step migrate)"), "{why}");
    }

    #[test]
    fn a_frozen_backup_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, migrating("backup", 5), &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(600), migrating("backup", 5), &o), Verdict::Rollback(_)));
    }

    #[test]
    fn a_restart_rolls_back_at_any_step() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        w.see(t0, migrating("migrate", 0), &o);
        let again = Some(Answer { pid: Some(8), ..migrating("migrate", 0).unwrap() });
        assert!(matches!(w.see(t0 + secs(5), again, &o), Verdict::Rollback(why) if why == "the service restarted"));
        for step in ["backup", "startup"] {
            let mut w = Watch::new(t0, "new");
            w.see(t0, migrating(step, 0), &o);
            let again = Some(Answer { pid: Some(8), ..migrating(step, 1).unwrap() });
            assert!(matches!(w.see(t0 + secs(5), again, &o), Verdict::Rollback(why) if why == "the service restarted"), "{step}");
        }
    }

    #[test]
    fn no_answer_after_migrate_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        w.see(t0, migrating("migrate", 0), &o);
        assert_eq!(w.see(t0 + secs(599), None, &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(600), None, &o), Verdict::Rollback(why) if why == "the service stopped answering"));
    }

    #[test]
    fn ready_but_not_ok_for_the_wait_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, ready(false), &o), Verdict::Wait);
        assert_eq!(w.see(t0 + secs(59), ready(false), &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(60), ready(false), &o), Verdict::Rollback(_)));
    }

    #[test]
    fn no_answer_from_the_new_build_for_the_wait_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0 + secs(59), None, &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(60), None, &o), Verdict::Rollback(why) if why == "the service did not report build new within 60s"));
    }

    #[test]
    fn answers_from_another_build_count_as_none() {
        let other = serde_json::json!({"ok": true, "build": "old"});
        assert_eq!(Answer::from_json(&other, "new"), None);
        let mine = serde_json::json!({"ok": false, "phase": "migrating", "step": "backup", "done": 3, "total": 9, "pid": 4, "build": "new", "pending": [43]});
        let a = Answer::from_json(&mine, "new").unwrap();
        assert_eq!((a.ready, a.ok, a.step.as_deref(), a.done, a.total, a.pid, a.pending), (false, false, Some("backup"), Some(3), Some(9), Some(4), vec![43]));
        assert!(Answer::from_json(&serde_json::json!({"ok": true, "build": "new"}), "new").unwrap().ready);
    }
}
