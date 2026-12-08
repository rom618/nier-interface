use std::path::{Path, PathBuf};

pub const SORT_PREFIX: &str = "sort-";
const KEPT_DIRS: [&str; 4] = ["in", "out", "pending", "handoffs"];
const ROOT_DIRS: [&str; 2] = [".claude", ".pi"];
pub const README: &str = "README.md";
pub const HANDOFF: &str = "HANDOFF.md";

pub fn is_sort_folder(name: &str) -> bool {
    name.starts_with(SORT_PREFIX)
}

pub fn handoff_name(mtime_ms: i64) -> String {
    format!("handoff-{mtime_ms}.md")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dest {
    pub scratch: bool,
    pub rel: String,
}

impl Dest {
    fn topic(rel: impl Into<String>) -> Self {
        Self { scratch: false, rel: rel.into() }
    }

    fn scratch(rel: impl Into<String>) -> Self {
        Self { scratch: true, rel: rel.into() }
    }
}

pub fn map_rel(rel: &str, sort: bool, handoff_mtime: Option<i64>) -> Dest {
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        return Dest::topic("");
    }
    if sort {
        return Dest::scratch(format!("tmp/{rel}"));
    }
    let first = rel.split('/').next().unwrap_or("");
    if KEPT_DIRS.contains(&first) || ROOT_DIRS.contains(&first) {
        return Dest::topic(rel);
    }
    if rel == HANDOFF {
        return Dest::topic(match handoff_mtime {
            Some(ms) => format!("handoffs/{}", handoff_name(ms)),
            None => "handoffs".to_string(),
        });
    }
    if rel == README {
        return Dest::scratch("tmp/README.md");
    }
    Dest::scratch(format!("work/{rel}"))
}

pub fn is_merge_dir(name: &str) -> bool {
    KEPT_DIRS.contains(&name)
}

#[derive(Clone, Debug)]
pub struct Target {
    pub new_root: PathBuf,
    pub scratch_root: PathBuf,
    pub sort: bool,
}

impl Target {
    pub fn path(&self, d: &Dest) -> PathBuf {
        let root = if d.scratch { &self.scratch_root } else { &self.new_root };
        if d.rel.is_empty() { root.clone() } else { root.join(&d.rel) }
    }
}

pub struct Rewriter<'a> {
    pub abs_prefix: String,
    pub tilde_prefix: Option<String>,
    pub home: PathBuf,
    pub resolve: &'a dyn Fn(&str) -> Option<Target>,
}

fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-+@/~".contains(c)
}

fn display(path: &Path, tilde: bool, home: &Path) -> String {
    if tilde && !home.as_os_str().is_empty() {
        if let Ok(rest) = path.strip_prefix(home) {
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

impl Rewriter<'_> {
    pub fn needles(&self) -> Vec<String> {
        let mut v = vec![self.abs_prefix.clone()];
        v.extend(self.tilde_prefix.clone());
        v
    }

    pub fn rewrite(&self, text: &str) -> (String, Vec<(String, String)>) {
        let mut out = String::with_capacity(text.len());
        let mut changes = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let rest = &text[i..];
            let prev = text[..i].chars().next_back();
            let hit = [(Some(&self.abs_prefix), false), (self.tilde_prefix.as_ref(), true)]
                .into_iter()
                .filter_map(|(p, tilde)| p.map(|p| (p, tilde)))
                .find(|(p, _)| rest.starts_with(p.as_str()) && rest[p.len()..].starts_with('/') && prev.is_none_or(|c| !is_path_char(c)));
            let Some((prefix, tilde)) = hit else {
                let ch = rest.chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
                continue;
            };
            let after = &rest[prefix.len() + 1..];
            let mut token_len = after.find(|c: char| !is_path_char(c) || c == '~').unwrap_or(after.len());
            while token_len > 0 && after[..token_len].ends_with('.') {
                token_len -= 1;
            }
            let token = &after[..token_len];
            let trailing_slash = token.ends_with('/');
            let token = token.trim_end_matches('/');
            let (name, sub) = token.split_once('/').unwrap_or((token, ""));
            let target = if name.is_empty() { None } else { (self.resolve)(name) };
            match target {
                Some(t) => {
                    let mapped = map_rel(sub, t.sort, None);
                    let new_path = t.path(&mapped);
                    let mut new_text = display(&new_path, tilde, &self.home);
                    if trailing_slash {
                        new_text.push('/');
                    }
                    let consumed = prefix.len() + 1 + token_len;
                    changes.push((rest[..consumed].to_string(), new_text.clone()));
                    out.push_str(&new_text);
                    i += consumed;
                }
                None => {
                    out.push_str(&rest[..prefix.len()]);
                    i += prefix.len();
                }
            }
        }
        (out, changes)
    }
}

pub struct Readme {
    pub goal: Option<String>,
    pub doc_page: Option<String>,
}

pub const GOAL_MAX: usize = 300;

pub fn parse_readme(text: &str) -> Readme {
    let lines: Vec<&str> = text.lines().collect();
    let mut goal = None;
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start_matches(|c: char| c == '*' || c == '-' || c.is_whitespace());
        if t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("goal:")) {
            let mut parts = vec![t[5..].trim().to_string()];
            for next in &lines[n + 1..] {
                if next.trim().is_empty() || next.starts_with('#') {
                    break;
                }
                parts.push(next.trim().to_string());
            }
            let joined = parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
            if !joined.is_empty() {
                goal = Some(clip(&joined, GOAL_MAX));
            }
            break;
        }
    }
    let doc_page = lines.iter().find(|l| l.to_ascii_lowercase().contains("topic page")).and_then(|l| doc_page_of(l));
    Readme { goal, doc_page }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 3).collect();
    format!("{cut}...")
}

fn doc_page_of(line: &str) -> Option<String> {
    for tok in line.split(|c: char| c.is_whitespace() || c == '`') {
        let tok = tok.trim_matches(|c: char| "'\"(),;<>[]*".contains(c));
        let tok = tok.strip_suffix('.').filter(|t| t.ends_with(".md")).unwrap_or(tok);
        let Some(at) = tok.find("/topics/") else { continue };
        if !tok.ends_with(".md") {
            continue;
        }
        let repo = tok[..at].rsplit('/').next().unwrap_or("");
        if repo.is_empty() || repo == "~" {
            continue;
        }
        return Some(format!("{repo}{}", &tok[at..]));
    }
    None
}

pub fn clip_notes(text: &str, max_bytes: usize) -> String {
    let text = text.trim();
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_entries_by_rule() {
        let topic = |r: &str| Dest { scratch: false, rel: r.into() };
        let scratch = |r: &str| Dest { scratch: true, rel: r.into() };
        assert_eq!(map_rel("in", false, None), topic("in"));
        assert_eq!(map_rel("out/a.html", false, None), topic("out/a.html"));
        assert_eq!(map_rel("pending/x.sh", false, None), topic("pending/x.sh"));
        assert_eq!(map_rel("plan.md", false, None), scratch("work/plan.md"));
        assert_eq!(map_rel(".venv/bin", false, None), scratch("work/.venv/bin"));
        assert_eq!(map_rel(".claude/settings.local.json", false, None), topic(".claude/settings.local.json"));
        assert_eq!(map_rel("README.md", false, None), scratch("tmp/README.md"));
        assert_eq!(map_rel("HANDOFF.md", false, Some(42)), topic("handoffs/handoff-42.md"));
        assert_eq!(map_rel("HANDOFF.md", false, None), topic("handoffs"));
        assert_eq!(map_rel("README.md", true, None), scratch("tmp/README.md"));
        assert_eq!(map_rel("in/a", true, None), scratch("tmp/in/a"));
        assert_eq!(map_rel("", false, None), topic(""));
    }

    #[test]
    fn readme_goal_and_page() {
        let r = parse_readme("# x\n\nGoal: an interface where\nrom talks   to topics.\n\nTopic page: `~/code/notes/topics/nier-interface.md`\n");
        assert_eq!(r.goal.as_deref(), Some("an interface where rom talks to topics."));
        assert_eq!(r.doc_page.as_deref(), Some("notes/topics/nier-interface.md"));
        let r = parse_readme("Topic page: /opt/infra/topics/net.md.\n");
        assert_eq!(r.doc_page.as_deref(), Some("infra/topics/net.md"));
        let r = parse_readme("nothing here");
        assert!(r.goal.is_none() && r.doc_page.is_none());
        let long = format!("Goal: {}", "w ".repeat(400));
        assert_eq!(parse_readme(&long).goal.unwrap().chars().count(), 300);
        let r = parse_readme("# conf\n\net démarre dessus.\nGoal: régler le poste\n");
        assert_eq!(r.goal.as_deref(), Some("régler le poste"));
    }

    fn resolver(name: &str) -> Option<Target> {
        match name {
            "cc_interface" => Some(Target { new_root: PathBuf::from("/h/.local/share/nier/topics/12"), scratch_root: PathBuf::from("/h/.cache/nier/topics/12"), sort: false }),
            "sort-1" => Some(Target { new_root: PathBuf::from("/h/.local/share/nier/topics/9"), scratch_root: PathBuf::from("/h/.cache/nier/topics/9"), sort: true }),
            _ => None,
        }
    }

    fn rw() -> Rewriter<'static> {
        Rewriter { abs_prefix: "/h/claude/issues".into(), tilde_prefix: Some("~/claude/issues".into()), home: PathBuf::from("/h"), resolve: &resolver }
    }

    #[test]
    fn rewrites_both_forms_and_subpaths() {
        let (t, c) = rw().rewrite("see ~/claude/issues/cc_interface/plan.md, and /h/claude/issues/cc_interface/out/x.html.\nalso ~/claude/issues/cc_interface/ and ~/claude/issues/sort-1/a");
        assert_eq!(
            t,
            "see ~/.cache/nier/topics/12/work/plan.md, and /h/.local/share/nier/topics/12/out/x.html.\nalso ~/.local/share/nier/topics/12/ and ~/.cache/nier/topics/9/tmp/a"
        );
        assert_eq!(c.len(), 4);
    }

    #[test]
    fn leaves_unknown_names_bare_dir_and_longer_paths() {
        let src = "~/claude/issues/other/x ~/claude/issues /x/h/claude/issues/cc_interface/a ~/claude/issuesX/cc_interface";
        let (t, c) = rw().rewrite(src);
        assert_eq!(t, src);
        assert!(c.is_empty());
    }

    #[test]
    fn notes_are_clipped_on_a_char_boundary() {
        assert_eq!(clip_notes("  abc  ", 10), "abc");
        assert_eq!(clip_notes("aeb", 2), "ae");
        assert_eq!(clip_notes("a\u{e9}b", 2), "a");
    }
}
