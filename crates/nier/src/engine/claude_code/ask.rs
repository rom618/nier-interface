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

fn first_word_width(line: &str) -> usize {
    line.split_whitespace().next().map_or(0, |w| w.chars().count())
}

fn unwrap_block(block: &[&str], width: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut wrapped = false;
    for (i, raw) in block.iter().enumerate() {
        if raw.trim().is_empty() {
            lines.push(String::new());
            wrapped = false;
            continue;
        }
        let row = raw.strip_prefix("● ").or_else(|| raw.strip_prefix("  ")).unwrap_or(raw).trim_end();
        match lines.last_mut() {
            Some(last) if wrapped => {
                last.push(' ');
                last.push_str(row.trim_start());
            }
            _ => lines.push(row.to_string()),
        }
        wrapped = block.get(i + 1).is_some_and(|next| !next.trim().is_empty() && raw.chars().count() + 1 + first_word_width(next) >= width);
    }
    lines.join("\n").trim().to_string()
}

/// The assistant text drawn above an open `Ask · ` dialog, which Claude Code writes to its transcript only after the question is answered.
pub fn text_above_dialog(pane: &str) -> Option<String> {
    let lines: Vec<&str> = pane.lines().collect();
    let ask = lines.iter().rposition(|l| is_ask_title(l))?;
    let rule = lines[..ask].iter().rposition(|l| is_rule(l)).filter(|&r| lines[r + 1..ask].iter().all(|l| l.trim().is_empty()))?;
    let width = lines[rule].trim().chars().count();
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    for line in &lines[..rule] {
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
}
