use super::Log;
use super::entries::Rewriter;
use std::path::{Path, PathBuf};

const WORK_FORMS: [&str; 5] = ["work:", "(work)", "[work]", "work user", "work account"];
const SKIP_DIRS: [&str; 4] = [".git", "node_modules", "target", ".venv"];
const MAX_FILE: u64 = 4 * 1024 * 1024;

fn has_word(line: &str, word: &str) -> bool {
    let mut from = 0;
    while let Some(at) = line[from..].find(word) {
        let start = from + at;
        let end = start + word.len();
        let before = line[..start].chars().next_back();
        let after = line[end..].chars().next();
        if before.is_none_or(|c| !c.is_ascii_alphanumeric()) && after.is_none_or(|c| !c.is_ascii_alphanumeric()) {
            return true;
        }
        from = end;
    }
    false
}

pub fn names_other_device(line: &str, host: &str, others: &[String]) -> bool {
    let lower = line.to_ascii_lowercase();
    others.iter().filter(|d| *d != host && *d != "work").any(|d| has_word(&lower, &d.to_ascii_lowercase())) || (host != "work" && others.iter().any(|d| d == "work") && WORK_FORMS.iter().any(|w| lower.contains(w)))
}

pub fn is_other_host_page(path: &Path, host: &str) -> bool {
    path.components().any(|c| c.as_os_str() == "machines") && path.file_stem().is_some_and(|s| s.to_string_lossy() != host)
}

pub struct FileResult {
    pub text: String,
    pub changed: usize,
    pub manual: usize,
}

pub fn rewrite_file(rel: &str, text: &str, path: &Path, host: &str, others: &[String], rw: &Rewriter, log: &mut Log) -> FileResult {
    let other_page = is_other_host_page(path, host);
    let mut out = String::with_capacity(text.len());
    let (mut changed, mut manual) = (0, 0);
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let body = line.trim_end_matches('\n');
        let (new, changes) = rw.rewrite(body);
        if changes.is_empty() {
            out.push_str(line);
            continue;
        }
        if other_page || names_other_device(body, host, others) {
            manual += 1;
            log.push(format!("MANUAL {rel}:{} {}", n + 1, body.trim()));
            out.push_str(line);
            continue;
        }
        changed += 1;
        for (old, new) in &changes {
            log.push(format!("DOCS {rel}:{} {old} -> {new}", n + 1));
        }
        out.push_str(&new);
        if line.ends_with('\n') {
            out.push('\n');
        }
    }
    FileResult { text: out, changed, manual }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(&e.path(), out);
            }
        } else if ft.is_file() && e.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
            out.push(e.path());
        }
    }
}

pub fn run(repos: &[PathBuf], host: &str, others: &[String], rw: &Rewriter, dry_run: bool, log: &mut Log) -> std::io::Result<(usize, usize)> {
    let (mut changed, mut manual) = (0, 0);
    for repo in repos {
        let mut files = Vec::new();
        walk(repo, &mut files);
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            if !rw.needles().iter().any(|n| text.contains(n.as_str())) {
                continue;
            }
            let rel = file.strip_prefix(repo).unwrap_or(&file).display().to_string();
            let label = format!("{}/{rel}", repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let r = rewrite_file(&label, &text, &file, host, others, rw, log);
            changed += r.changed;
            manual += r.manual;
            if r.changed > 0 && !dry_run {
                std::fs::write(&file, r.text)?;
            }
        }
    }
    Ok((changed, manual))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::migrate::entries::Target;

    fn resolver(name: &str) -> Option<Target> {
        (name == "a").then(|| Target { new_root: PathBuf::from("/n/1"), scratch_root: PathBuf::from("/s/1"), sort: false })
    }

    fn others() -> Vec<String> {
        ["nas", "Pi2", "work"].map(String::from).to_vec()
    }

    #[test]
    fn device_words_are_whole_words() {
        assert!(names_other_device("run on nas now", "desk", &others()));
        assert!(names_other_device("deploy on pi2", "desk", &others()));
        assert!(names_other_device("work: do it", "desk", &others()));
        assert!(!names_other_device("nasty and pi20", "desk", &others()));
        assert!(!names_other_device("run on nas", "nas", &others()));
        assert!(!names_other_device("the work folder", "desk", &others()));
        assert!(!names_other_device("work: do it", "work", &others()));
    }

    #[test]
    fn no_other_hosts_means_no_manual_lines() {
        assert!(!names_other_device("run on nas now", "desk", &[]));
        assert!(!names_other_device("work: do it", "desk", &[]));
    }

    #[test]
    fn other_host_pages_are_manual() {
        assert!(is_other_host_page(Path::new("/r/machines/nas.md"), "desk"));
        assert!(!is_other_host_page(Path::new("/r/machines/desk.md"), "desk"));
        assert!(!is_other_host_page(Path::new("/r/topics/nas.md"), "desk"));
    }

    #[test]
    fn rewrites_lines_and_marks_manual() {
        let rw = Rewriter { abs_prefix: "/h/claude/issues".into(), tilde_prefix: Some("~/claude/issues".into()), home: PathBuf::from("/h"), resolve: &resolver };
        let mut log = Log::new(false);
        let text = "see ~/claude/issues/a/plan.md\non nas ~/claude/issues/a/x\nplain\n";
        let r = rewrite_file("r/t.md", text, Path::new("/r/t.md"), "desk", &others(), &rw, &mut log);
        assert_eq!(r.text.replace('\\', "/"), "see /s/1/work/plan.md\non nas ~/claude/issues/a/x\nplain\n");
        assert_eq!((r.changed, r.manual), (1, 1));
        assert!(log.lines.iter().any(|l| l.starts_with("MANUAL r/t.md:2")));
    }
}
