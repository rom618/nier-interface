//! Windows names one file in many ways: any case, `\`, `\\` inside JSON, `/`, and `/c/...` in Git Bash.

/// The drive letter of a path that starts on a drive, and what follows the colon.
pub fn drive(path: &str) -> Option<(char, &str)> {
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str().strip_prefix(':')?;
    (rest.is_empty() || rest.starts_with(['\\', '/'])).then_some((letter, rest))
}

/// Only a Windows path starts on a drive or with `\\`; no Linux path does.
pub fn is_windows(path: &str) -> bool {
    drive(path).is_some() || path.starts_with(r"\\")
}

pub fn forward(path: &str) -> String {
    path.replace('\\', "/")
}

pub fn backward(path: &str) -> String {
    path.replace('/', "\\")
}

/// `C:\x` as Git Bash and permission rules name it, `/c/x`; a Linux path is returned as it is.
pub fn posix(path: &str) -> String {
    match drive(path) {
        Some((letter, rest)) => format!("/{}{}", letter.to_ascii_lowercase(), forward(rest)),
        None if is_windows(path) => forward(path),
        None => path.to_string(),
    }
}

/// `/c/x` as `C:/x`.
pub fn from_posix(path: &str) -> Option<String> {
    let mut chars = path.strip_prefix('/')?.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str();
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{}:{rest}", letter.to_ascii_uppercase()))
}

/// The ways a shell command may write `path`: only itself for a Linux path.
pub fn spellings(path: &str) -> Vec<String> {
    if drive(path).is_none() {
        return vec![path.to_string()];
    }
    vec![backward(path), forward(path), posix(path)]
}

/// Lower case and one `/` for each run of separators, with the span of `text` each byte came from.
pub fn fold_spans(text: &str) -> (String, Vec<(usize, usize)>) {
    let mut folded = String::with_capacity(text.len());
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        if c == '\\' || c == '/' {
            match spans.last_mut() {
                Some(last) if folded.ends_with('/') => last.1 = end,
                _ => {
                    folded.push('/');
                    spans.push((at, end));
                }
            }
            continue;
        }
        for low in c.to_lowercase() {
            folded.push(low);
            spans.extend(std::iter::repeat_n((at, end), low.len_utf8()));
        }
    }
    (folded, spans)
}

pub fn fold(text: &str) -> String {
    fold_spans(text).0
}

/// Whether two spellings name the same folder.
pub fn same(a: &str, b: &str) -> bool {
    fold(a).trim_end_matches('/') == fold(b).trim_end_matches('/')
}

/// What `path` holds below `base`, with `/`.
pub fn below(path: &str, base: &str) -> Option<String> {
    let path = forward(path);
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    for wanted in forward(base).split('/').filter(|p| !p.is_empty()) {
        if parts.next()?.to_lowercase() != wanted.to_lowercase() {
            return None;
        }
    }
    let rest = parts.collect::<Vec<_>>().join("/");
    (!rest.is_empty()).then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_paths_change_form() {
        assert_eq!(drive(r"C:\x"), Some(('C', r"\x")));
        assert_eq!(drive("c:"), Some(('c', "")));
        assert_eq!(drive("/c/x"), None);
        assert_eq!(drive("ab:/x"), None);
        assert!(is_windows(r"\\server\share") && !is_windows("/home/x") && !is_windows(r"a\b"));
        assert_eq!(posix(r"C:\Users\x"), "/c/Users/x");
        assert_eq!(posix("D:/a"), "/d/a");
        assert_eq!(posix(r"/home/a\b"), r"/home/a\b");
        assert_eq!(from_posix("/c/Users/x").as_deref(), Some("C:/Users/x"));
        assert_eq!(from_posix("/home/x"), None);
        assert_eq!(spellings(r"C:\a/b"), [r"C:\a\b", "C:/a/b", "/c/a/b"]);
        assert_eq!(spellings("/a/b"), ["/a/b"]);
    }

    #[test]
    fn folding_ignores_case_and_the_number_of_separators() {
        assert_eq!(fold(r"C:\\Users\\Éva/x"), "c:/users/éva/x");
        assert!(same(r"C:\Users\X\", "c:/users/x"));
        assert!(!same(r"C:\Users\x", "c:/users/xy"));
        assert_eq!(below(r"C:\Users\x/.local/a", "c:/users/X").as_deref(), Some(".local/a"));
        assert_eq!(below(r"C:\Users\xy\a", r"C:\Users\x"), None);
        assert_eq!(below(r"C:\Users\x", r"C:\Users\x"), None);
        let text = r"é C:\\A";
        let (folded, spans) = fold_spans(text);
        let at = folded.find("c:/a").unwrap();
        assert_eq!(&text[spans[at].0..spans[at + 3].1], r"C:\\A");
    }
}
