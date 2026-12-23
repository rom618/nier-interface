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
    block.iter().any(|l| l.trim_start().starts_with('⎿') || l.contains("(ctrl+o to expand)"))
}

fn is_background_notice(block: &[&str]) -> bool {
    let text = block.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
    text.starts_with("● Background command \"") && text.contains("\" completed")
}

fn char_width(c: char) -> usize {
    match c as u32 {
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD => 2,
        0x231A..=0x231B | 0x2329..=0x232A | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2630..=0x2637 | 0x2648..=0x2653 | 0x267F | 0x268A..=0x268F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB => 2,
        0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 => 2,
        0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A | 0x1F200..=0x1F202 | 0x1F210..=0x1F23B | 0x1F240..=0x1F248 | 0x1F250..=0x1F251 | 0x1F260..=0x1F265 => 2,
        0x1F680..=0x1F6C5 | 0x1F6CC | 0x1F6D0..=0x1F6D2 | 0x1F6D5..=0x1F6D7 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC | 0x1F6F4..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 => 2,
        0x1FA70..=0x1FA7C | 0x1FA80..=0x1FA89 | 0x1FA8F..=0x1FAC6 | 0x1FACE..=0x1FADC | 0x1FADF..=0x1FAE9 | 0x1FAF0..=0x1FAF8 => 2,
        _ => 1,
    }
}

fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn is_task_header(line: &str) -> bool {
    line.trim_start().split_once(' ').is_some_and(|(count, rest)| {
        let number = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit());
        count.split_once('/').is_some_and(|(done, all)| number(done) && number(all)) && rest.starts_with("task")
    })
}

fn without_task_block<'a, 'b>(lines: &'a [&'b str]) -> &'a [&'b str] {
    let end = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
    let start = lines[..end].iter().rposition(|l| l.trim().is_empty()).map_or(0, |i| i + 1);
    if lines[start..end].first().is_some_and(|l| is_task_header(l)) { &lines[..start] } else { &lines[..end] }
}

fn is_box_row(row: &str) -> bool {
    row.trim_start().starts_with(|c| ('\u{2500}'..='\u{257F}').contains(&c))
}

fn is_list_item(line: &str) -> bool {
    let l = line.trim_start();
    let numbered = l.trim_start_matches(|c: char| c.is_ascii_digit());
    ["- ", "* ", "+ ", "• "].iter().any(|m| l.starts_with(m)) || numbered.len() < l.len() && (numbered.starts_with(". ") || numbered.starts_with(") "))
}

fn is_path(row: &str) -> bool {
    let r = row.trim();
    r.contains('/') && !r.contains(char::is_whitespace)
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

fn joiner_after(line: &str, raw: &str, next: Option<&&str>, width: usize) -> Option<&'static str> {
    let row = row_of(raw);
    let next = next.filter(|n| !n.trim().is_empty() && !is_box_row(n) && !is_box_row(row))?;
    let raw_width = display_width(raw);
    let (last, first) = (display_width(last_token(row)), display_width(first_token(next)));
    if raw_width >= width && last + first > width {
        Some("")
    } else if (is_list_item(line) || is_path(row)) && (is_list_item(next) || is_path(next)) {
        None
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
        joiner = lines.last().and_then(|line| joiner_after(line, raw, block.get(i + 1), width));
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
    for line in without_task_block(&lines[..rule]) {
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
    while start > 0 && blocks[start - 1][0].starts_with("● ") && !is_tool_block(&blocks[start - 1]) && !is_background_notice(&blocks[start - 1]) {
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
        assert_eq!(text_above_dialog(&pane("❯ hello\n  more\n\n● Read 2 files (ctrl+o to expand)\n\n● Bash(ls)\n  ⎿  Running…\n\n✻ Pondering… (3s · esc to interrupt)\n")), None);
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

    fn read_above(above: &str, width: usize) -> Option<String> {
        let rule = "─".repeat(width);
        text_above_dialog(&format!("{above}\n{rule}\n  Ask · A\n  ↑/↓ to navigate · esc to cancel\n"))
    }

    #[test]
    fn checkbox_lines_inside_a_proposal_are_kept_and_only_the_task_block_above_the_rule_goes() {
        let proposal = "● My proposal:\n  ✓ Keep the email switch\n  ☐ Add quiet hours\n  ■ Drop the sound\n  Does it suit you?\n";
        let whole = "My proposal:\n✓ Keep the email switch\n☐ Add quiet hours\n■ Drop the sound\nDoes it suit you?";
        assert_eq!(read_above(proposal, 60).unwrap(), whole);
        let with_tasks = format!("{proposal}\n  1/2 tasks done · 1 in progress\n  ✔ Read the code\n  ◼ Write the page\n\n");
        assert_eq!(read_above(&with_tasks, 60).unwrap(), whole);
        let clipped = format!("{proposal}\n  0/7 tasks done · 5 in progress\n  ◼ Read the code\n  … +2 tasks (open)\n\n");
        assert_eq!(read_above(&clipped, 60).unwrap(), whole);
        assert_eq!(read_above("● My proposal:\n\n  ✓ Keep the email switch\n  ☐ Add quiet hours\n", 60).unwrap(), "My proposal:\n\n✓ Keep the email switch\n☐ Add quiet hours");
        assert_eq!(read_above("● My proposal:\n  ✓ Keep the email switch\n  ☐ Add quiet hours\n", 60).unwrap(), "My proposal:\n✓ Keep the email switch\n☐ Add quiet hours");
    }

    #[test]
    fn table_and_tree_rows_are_never_joined() {
        let bar = |left: char, mid: char, right: char| format!("{left}{}{mid}{}{mid}{}{right}", "─".repeat(36), "─".repeat(36), "─".repeat(38));
        let cells = |a: &str, b: &str, c: &str| format!("│{a:<36}│{b:<36}│{c:<38}│");
        let table = [bar('┌', '┬', '┐'), cells(" Setting", " Default", " Where"), bar('├', '┼', '┤'), cells(" Email", " on", " top"), bar('└', '┴', '┘')];
        assert_eq!(display_width(&table[0]), 114);
        let before = format!("The table below lists {}", "every setting ".repeat(12).trim_end());
        let after = format!("{} end", "x".repeat(100));
        let above = format!("● {before}\n  {}\n  {after}\n", table.join("\n  "));
        assert_eq!(read_above(&above, 200).unwrap(), format!("{before}\n{}\n{after}", table.join("\n")));
        let tree = format!("● {}\n  ├── {}\n  └── b\n", "a".repeat(196), "c".repeat(100));
        assert_eq!(read_above(&tree, 200).unwrap(), format!("{}\n├── {}\n└── b", "a".repeat(196), "c".repeat(100)));
    }

    #[test]
    fn list_items_and_paths_of_their_own_stay_on_their_own_lines() {
        let path = |c: &str| format!("/home/dev/{}", c.repeat(101));
        let (one, two) = (path("a"), path("b"));
        assert_eq!(display_width(&one), 111);
        assert_eq!(read_above(&format!("● Files:\n  {one}\n  {two}\n"), 200).unwrap(), format!("Files:\n{one}\n{two}"));
        for marker in ["- ", "* ", "• ", "1. ", "2) "] {
            let long = format!("{marker}{}", "word ".repeat(39).trim_end());
            let next = format!("{marker}next");
            assert_eq!(read_above(&format!("● Items:\n  {long}\n  {next}\n"), 198).unwrap(), format!("Items:\n{long}\n{next}"), "{marker}");
        }
        let (start, rest) = ("- ".to_string() + &"word ".repeat(11), "tail ".repeat(11) + "xy");
        let above = format!("● Items:\n  {}\n  {}\n  - next\n", start.trim_end(), rest.trim_end());
        assert_eq!(read_above(&above, 60).unwrap(), format!("Items:\n{} {}\n- next", start.trim_end(), rest.trim_end()));
    }

    #[test]
    fn a_url_cut_at_full_width_is_still_joined_when_both_halves_look_like_paths() {
        assert_eq!(read_above("● Open this:\n  https://example.org/a/very/l\n  ong/path/here\n", 30).unwrap(), "Open this: https://example.org/a/very/long/path/here");
    }

    #[test]
    fn a_bullet_with_a_parenthesis_after_a_space_or_without_a_result_is_text() {
        assert_eq!(read_above("❯ hello\n\n● Option(s) proposed (three in all)\n", 60).unwrap(), "Option(s) proposed (three in all)");
        assert_eq!(read_above("❯ hello\n\n● max(a, b)\n", 60).unwrap(), "max(a, b)");
        assert_eq!(read_above("❯ hello\n\n● Bash(ls)\n  ⎿  a.txt\n\n● Done.\n", 60).unwrap(), "Done.");
    }

    #[test]
    fn emoji_take_two_columns() {
        for c in ['✅', '🚀', '🟢', '❌', '⭐', '⚡', '⏳', '🪄'] {
            assert_eq!(char_width(c), 2, "{c}");
        }
        for c in ['✓', '✔', '⚠', '●', '⎿', '─'] {
            assert_eq!(char_width(c), 1, "{c}");
        }
        assert_eq!(read_above(&format!("● {}\n  x y\n", "✅".repeat(9)), 20).unwrap(), format!("{} x y", "✅".repeat(9)));
    }

    #[test]
    fn a_finished_background_command_line_is_not_part_of_the_text() {
        let note = "● Background command \"Run the tests\" completed (exit code 0)\n";
        assert_eq!(read_above(&format!("● Old answer.\n\n{note}"), 60), None);
        assert_eq!(read_above(&format!("● Old answer.\n\n{note}\n● My proposal.\n"), 60).unwrap(), "My proposal.");
        assert_eq!(read_above("● Background command \"Run the whole test\n  suite\" completed (exit code 0)\n\n● My proposal.\n", 40).unwrap(), "My proposal.");
        assert_eq!(read_above(&format!("❯ hello\n\n{note}"), 60), None);
        assert_eq!(read_above("● Background command execution is completed by the runner.\n", 80).unwrap(), "Background command execution is completed by the runner.");
    }
}
