pub fn input_box_shown(pane: &str) -> bool {
    let lines: Vec<&str> = pane.lines().collect();
    lines.windows(2).any(|w| {
        let rule = w[0].trim();
        !rule.is_empty() && rule.chars().all(|c| c == '─') && w[1].trim_start().starts_with('❯')
    })
}

const ACTIVITY_LINES: usize = 4;

pub fn activity_above_box(pane: &str) -> bool {
    let lines: Vec<&str> = pane.lines().collect();
    let Some(top) = box_top(&lines) else { return false };
    lines[top.saturating_sub(ACTIVITY_LINES)..top].iter().any(|l| l.contains("esc to interrupt"))
}

fn is_rule(l: &str) -> bool {
    let r = l.trim();
    !r.is_empty() && r.chars().all(|c| c == '─')
}

fn box_top(lines: &[&str]) -> Option<usize> {
    (0..lines.len().saturating_sub(1)).rev().find(|&i| is_rule(lines[i]) && lines[i + 1].trim_start().starts_with('❯'))
}

const PLACEHOLDER_HINT: &str = "Try \"";

pub fn input_box_text(pane: &str) -> Option<String> {
    let lines: Vec<&str> = pane.lines().collect();
    let top = box_top(&lines)?;
    let first = lines[top + 1].trim_start().trim_start_matches('❯');
    let choice = first.trim_start().split_once('.').is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if choice {
        return None;
    }
    let mut parts = vec![first.trim().to_string()];
    for line in &lines[top + 2..] {
        if is_rule(line) {
            break;
        }
        parts.push(line.trim().to_string());
    }
    let text = parts.join("\n").trim().to_string();
    if text.starts_with(PLACEHOLDER_HINT) { Some(String::new()) } else { Some(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_input_box_is_a_prompt_line_under_a_rule_and_a_dialog_choice_is_not() {
        let ready = " ▐▛███▛█   Claude Code v2.1.337\n  ~/t/4\n──────────────\n❯ \n──────────────\n  ⏸ manual mode on\n";
        assert!(input_box_shown(ready));
        let trust = "Do you trust the files in this folder?\n\n❯ 1. Yes, proceed\n  2. No, exit\n";
        assert!(!input_box_shown(trust));
        assert!(!input_box_shown(""));
    }

    #[test]
    fn the_input_box_text_is_read_from_a_captured_pane() {
        let rule = "──────────────────────────";
        let pane = |body: &str| format!(" ▐▛███▛█   Claude Code v2.1.337\n  ~/t/4\n\n● earlier answer\n{rule}\n{body}\n{rule}\n  ⏸ manual mode on\n");
        assert_eq!(input_box_text(&pane("❯ ")), Some(String::new()));
        assert_eq!(input_box_text(&pane("❯")), Some(String::new()));
        assert_eq!(input_box_text(&pane("❯ hello there")), Some("hello there".to_string()));
        assert_eq!(input_box_text(&pane("❯ a long message that wraps onto\n  a second line of the box")), Some("a long message that wraps onto\na second line of the box".to_string()));
        assert_eq!(input_box_text(&pane("❯ Try \"fix lint errors\"")), Some(String::new()));
        assert_eq!(input_box_text(&pane("❯ 1. Yes\n  2. No")), None);
        assert_eq!(input_box_text("Do you trust the files in this folder?\n❯ 1. Yes, proceed\n"), None);
        assert_eq!(input_box_text(""), None);
    }

    #[test]
    fn the_activity_indicator_is_read_from_a_captured_pane() {
        let rule = "──────────────────────────";
        let working = format!("● earlier answer\n\n✻ Thinking… (3s · esc to interrupt)\n\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on\n");
        let idle = format!("● earlier answer\n\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on\n");
        assert!(activity_above_box(&working));
        assert!(!activity_above_box(&idle));
        assert_eq!(input_box_text(&working), Some(String::new()));
        assert_eq!(input_box_text(&idle), Some(String::new()));
    }

    #[test]
    fn the_activity_phrase_counts_only_just_above_the_input_box() {
        let rule = "──────────────────────────";
        let quoted = format!("● the footer says esc to interrupt\n● a\n● b\n● c\n● d\n\n{rule}\n❯ \n{rule}\n");
        let shown = format!("● a\n✻ Thinking… (3s · esc to interrupt)\n\n{rule}\n❯ \n{rule}\n");
        assert!(!activity_above_box(&quoted));
        assert!(activity_above_box(&shown));
        assert!(!activity_above_box("esc to interrupt\nno box here\n"));
    }
}
