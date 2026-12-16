pub fn clip_chars(s: &str, max: usize) -> String {
    let cut: String = s.chars().take(max).collect();
    if s.chars().count() > max { format!("{cut}...") } else { cut }
}

pub fn clip_chars_trimmed(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}...", cut.trim_end())
}

pub fn clip_chars_within(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 3).collect();
    format!("{cut}...")
}

pub fn clip_bytes_cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut]", &text[..end])
}

pub fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        let hit = tail.find('}').and_then(|close| vars.iter().find(|(k, _)| tail[1..close] == **k).map(|(_, v)| (close, *v)));
        match hit {
            Some((close, value)) => {
                out.push_str(value);
                rest = &tail[close + 1..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_fills_names_once_and_leaves_other_braces() {
        let vars = [("a", "{b}"), ("b", "B")];
        assert_eq!(render("x {a} {b} {\"k\": 1} {c} {", &vars), "x {b} B {\"k\": 1} {c} {");
    }

    #[test]
    fn clip_chars_appends_dots_only_when_cut() {
        assert_eq!(clip_chars("abcdef", 3), "abc...");
        assert_eq!(clip_chars("abc", 3), "abc");
        assert_eq!(clip_chars("\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}...");
        assert_eq!(clip_chars("ab  ", 3), "ab ...");
    }

    #[test]
    fn clip_chars_trimmed_drops_trailing_space_before_the_dots() {
        assert_eq!(clip_chars_trimmed("ab  cd", 4), "ab...");
        assert_eq!(clip_chars_trimmed("abcd", 4), "abcd");
    }

    #[test]
    fn clip_chars_within_keeps_the_dots_inside_the_limit() {
        assert_eq!(clip_chars_within("abcdefgh", 6), "abc...");
        assert_eq!(clip_chars_within("abcdef", 6), "abcdef");
    }

    #[test]
    fn clip_bytes_cut_respects_char_boundaries_and_marks_the_cut() {
        assert_eq!(clip_bytes_cut("abc", 2), "ab\n[cut]");
        assert_eq!(clip_bytes_cut("\u{e9}\u{e9}", 3), "\u{e9}\n[cut]");
        assert_eq!(clip_bytes_cut("ab", 5), "ab");
    }
}
