use super::pane::is_rule;

fn is_ask_title(line: &str) -> bool {
    let l = line.trim();
    l.starts_with("Ask · ") || l.starts_with("Ask  ")
}

pub fn dialog_shown(pane: &str) -> bool {
    let footer = pane.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| l.contains("to navigate") && l.trim_end().ends_with("esc to cancel"));
    footer && pane.lines().any(is_ask_title)
}

fn is_tool_block(block: &[&str]) -> bool {
    let header = block[0].trim_start_matches('●').trim();
    let called = header.split_once('(').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-')));
    called && header.ends_with(')') || block.iter().any(|l| l.trim_start().starts_with('⎿') || l.contains("(ctrl+o to expand)"))
}

fn char_width(c: char) -> usize {
    match c as u32 {
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn is_task_line(line: &str) -> bool {
    let l = line.trim_start();
    l.starts_with(['◼', '◻', '✔', '✓', '☐', '☒', '■', '□'])
        || l.split_once(' ').is_some_and(|(count, rest)| {
            let mut parts = count.split('/');
            let numbers = parts.next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) && parts.next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) && parts.next().is_none();
            numbers && rest.starts_with("task")
        })
}

fn last_token(row: &str) -> &str {
    row.rsplit(' ').next().unwrap_or("")
}

fn first_token(row: &str) -> &str {
    row.split_whitespace().next().unwrap_or("")
}

fn row_of(raw: &str) -> &str {
    raw.strip_prefix("● ").or_else(|| raw.strip_prefix("  ")).unwrap_or(raw).trim_end()
}

fn joiner_after(raw: &str, next: Option<&&str>, width: usize) -> Option<&'static str> {
    let next = next.filter(|n| !n.trim().is_empty())?;
    let raw_width = display_width(raw);
    let (last, first) = (display_width(last_token(row_of(raw))), display_width(first_token(next)));
    if raw_width >= width && last + first > width {
        Some("")
    } else if raw_width + 1 + first >= width {
        Some(" ")
    } else {
        None
    }
}

fn unwrap_block(block: &[&str], width: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut joiner: Option<&str> = None;
    for (i, raw) in block.iter().enumerate() {
        if raw.trim().is_empty() {
            lines.push(String::new());
            joiner = None;
            continue;
        }
        let row = row_of(raw);
        match (lines.last_mut(), joiner) {
            (Some(last), Some(join)) => {
                last.push_str(join);
                last.push_str(row.trim_start());
            }
            _ => lines.push(row.to_string()),
        }
        joiner = joiner_after(raw, block.get(i + 1), width);
    }
    lines.join("\n").trim().to_string()
}

/// The assistant text drawn above an open `Ask · ` dialog, which Claude Code writes to its transcript only after the question is answered.
pub fn text_above_dialog(pane: &str) -> Option<String> {
    let lines: Vec<&str> = pane.lines().collect();
    let ask = lines.iter().rposition(|l| is_ask_title(l))?;
    let rule = lines[..ask].iter().rposition(|l| is_rule(l)).filter(|&r| lines[r + 1..ask].iter().all(|l| l.trim().is_empty()))?;
    let width = display_width(lines[rule].trim());
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    for line in lines[..rule].iter().filter(|l| !is_task_line(l)) {
        match blocks.last_mut() {
            Some(block) if line.trim().is_empty() || line.starts_with(' ') => block.push(line),
            _ => blocks.push(vec![line]),
        }
    }
    let mut end = blocks.len();
    while end > 0 && !blocks[end - 1][0].starts_with(['●', '❯']) {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && blocks[start - 1][0].starts_with("● ") && !is_tool_block(&blocks[start - 1]) {
        start -= 1;
    }
    let text = blocks[start..end].iter().map(|b| unwrap_block(b, width)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(name: &str) -> Vec<(String, String)> {
        let path = format!("{}/tests/fixtures/forms/tui/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        file["steps"].as_array().unwrap().iter().map(|s| (s["before"].as_str().unwrap().to_string(), s["after"].as_str().unwrap().to_string())).collect()
    }

    #[test]
    fn question_dialog_is_read_from_recorded_frames() {
        for name in ["single-enter", "single-escape", "single-keys", "single-type", "multi-keys", "multi-next", "other-enter", "other-escape", "other-keys", "tabs-keys", "review-keys", "review-submit"] {
            for (before, _) in frames(name) {
                assert!(dialog_shown(&before), "{name}: {before}");
            }
        }
        for name in ["perm-always", "perm-amend", "perm-deny", "perm-enter", "perm-escape", "perm-keys", "plan-enter", "plan-keys", "plan-pick"] {
            for (before, after) in frames(name) {
                assert!(!dialog_shown(&before), "{name}: {before}");
                assert!(!dialog_shown(&after), "{name}: {after}");
            }
        }
        assert!(!dialog_shown(&frames("single-escape").last().unwrap().1));
        assert!(!dialog_shown("  Ask · Color\n\n  Which color?\n  ❯ 1. Red\n"));
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/forms/tui/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn the_text_above_a_dialog_is_read_from_real_panes() {
        for name in ["preface-dialog-open", "preface-hook-holding"] {
            let pane = fixture(&format!("{name}.txt"));
            assert!(dialog_shown(&pane), "{name}");
            assert_eq!(text_above_dialog(&pane).unwrap(), fixture(&format!("{name}.expected.txt")), "{name}");
        }
    }

    #[test]
    fn only_the_text_after_the_last_tool_and_prompt_is_taken() {
        let rule = "─".repeat(60);
        let dialog = format!("{rule}\n  Ask · Color\n\n  Which?\n  ❯ 1. Red\n\n  ↑/↓ to navigate · enter to select · esc to cancel\n");
        let pane = |above: &str| format!("{above}\n{dialog}");
        assert_eq!(text_above_dialog(&pane("❯ hello\n\n● Read(a.txt)\n  ⎿  Read 3 lines\n\n● Two options.\n\n  - first\n  - second\n\n● Which one?\n")).unwrap(), "Two options.\n\n- first\n- second\n\nWhich one?");
        assert_eq!(text_above_dialog(&pane("❯ hello\n  more\n\n● Read 2 files (ctrl+o to expand)\n\n● Bash(ls)\n\n✻ Pondering… (3s · esc to interrupt)\n")), None);
        assert_eq!(text_above_dialog(&pane("● old answer\n\n❯ hello\n  more\n")), None);
        assert_eq!(text_above_dialog(&pane("● Searching\n\n✻ Pondering… (3s · esc to interrupt)\n")).unwrap(), "Searching");
        assert_eq!(text_above_dialog("● text\n  Ask · Color\n"), None);
    }

    #[test]
    fn a_line_is_joined_to_the_next_only_when_the_next_word_would_not_fit() {
        let rule = "─".repeat(20);
        let pane = format!("● aaaa bbbb cccc\n  dddd eeee\n  - item\n  1. one\n\n  tail\n{rule}\n  Ask · A\n  ↑/↓ to navigate · esc to cancel\n");
        assert_eq!(text_above_dialog(&pane).unwrap(), "aaaa bbbb cccc dddd eeee\n- item\n1. one\n\ntail");
    }

    #[test]
    fn task_list_lines_between_the_text_and_the_rule_are_not_part_of_it() {
        let rule = "─".repeat(60);
        let pane = format!("● The proposal.\n\n  1/2 tasks done · 1 in progress\n  ✔ Read the code\n  ◼ Write the page\n  ◻ Test it\n{rule}\n  Ask · A\n  ↑/↓ to navigate · esc to cancel\n");
        assert_eq!(text_above_dialog(&pane).unwrap(), "The proposal.");
    }

    #[test]
    fn a_url_cut_at_full_width_is_joined_without_a_space_and_columns_are_displayed_columns() {
        let rule = "─".repeat(30);
        let pane = format!("● See https://example.org/a/ve\n  ry/long/path here\n{rule}\n  Ask · A\n  ↑/↓ to navigate · esc to cancel\n");
        assert_eq!(text_above_dialog(&pane).unwrap(), "See https://example.org/a/very/long/path here");
        let wide = "─".repeat(20);
        let pane = format!("● 日本語日本語日本\n  語 text\n{wide}\n  Ask · A\n  ↑/↓ to navigate · esc to cancel\n");
        assert_eq!(text_above_dialog(&pane).unwrap(), "日本語日本語日本 語 text");
        assert_eq!(display_width("日本a"), 5);
    }
}
