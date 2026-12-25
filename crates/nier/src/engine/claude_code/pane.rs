use crate::engine::InputBox;

pub fn input_box_shown(pane: &str) -> bool {
    let lines: Vec<&str> = pane.lines().collect();
    box_top(&lines).is_some()
}

pub fn read_input_box(pane: &str) -> InputBox {
    if super::ask::dialog_shown(pane) {
        return InputBox::Dialog;
    }
    match input_box_text(pane) {
        Some(text) if text.is_empty() && activity_around_box(pane) => InputBox::Busy,
        Some(text) => InputBox::Text(text),
        None => InputBox::Hidden,
    }
}

const ACTIVITY_LINES: usize = 4;

/// Claude Code says it above the box, or since 2.1.358 at the latest in the footer below it.
pub fn activity_around_box(pane: &str) -> bool {
    let lines: Vec<&str> = pane.lines().collect();
    let Some(top) = box_top(&lines) else { return false };
    let above = &lines[top.saturating_sub(ACTIVITY_LINES)..top];
    let footer = lines[top + 1..].iter().rposition(|l| is_rule(l)).map_or(&[][..], |bottom| &lines[top + 2 + bottom..]);
    above.iter().chain(footer).any(|l| l.contains("esc to interrupt"))
}

pub(super) fn is_rule(l: &str) -> bool {
    let r = l.trim();
    !r.is_empty() && r.chars().all(|c| c == '─')
}

const TITLED_RULE_MIN: usize = 10;

/// The rule above the box carries the conversation's title once it has one: a run of rule characters, the title, a rule character.
fn is_top_rule(l: &str) -> bool {
    let r = l.trim();
    is_rule(r) || (r.ends_with('─') && r.chars().take_while(|c| *c == '─').count() >= TITLED_RULE_MIN)
}

fn box_top(lines: &[&str]) -> Option<usize> {
    (0..lines.len().saturating_sub(1)).rev().find(|&i| is_top_rule(lines[i]) && lines[i + 1].trim_start().starts_with('❯'))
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

    /// The real screens of Claude Code in the Windows terminal host, one per title.
    fn windows_screen(title: &str) -> &'static str {
        let all = include_str!("../../../tests/fixtures/claude-2.1.358-windows.txt");
        all.split("=== ").find_map(|s| s.strip_prefix(title)?.strip_prefix('\n')).unwrap()
    }

    #[test]
    fn the_real_windows_screens_are_read_like_the_linux_ones() {
        let typed = |title: &str| match read_input_box(windows_screen(title)) {
            InputBox::Text(text) => text,
            other => panic!("{title}: {other:?}"),
        };
        assert_eq!(typed("long line").replace('\n', " "), "été à la plage, « çà et là », œuf, naïve ".repeat(9).trim_end());
        assert_eq!(typed("wide characters"), "wide: 漢字 🙂 ✅ é fin");
        assert_eq!(typed("six lines"), "line 1 é\nline 2 é\nline 3 é\nline 4 é\nline 5 é\nline 6 é");
        assert_eq!(typed("thirty lines pasted"), "[Pasted text #1 +29 lines]");
        assert_eq!(typed("emptied"), "");
        assert_eq!(typed("question closed"), "");
        assert!(matches!(read_input_box(windows_screen("trust")), InputBox::Hidden));
        assert!(matches!(read_input_box(windows_screen("question")), InputBox::Dialog));
        let above = crate::engine::claude_code::ask::text_above_dialog(windows_screen("question")).unwrap();
        let words = "Voici deux propositions, déjà vérifiées, pour la couleur de la page « Réglages » ; ".repeat(4);
        assert_eq!(above, format!("{}\n\n- rouge, plus chaud\n- bleu, plus froid", words.trim_end()));
    }

    #[test]
    fn the_input_box_is_a_prompt_line_under_a_rule_and_a_dialog_choice_is_not() {
        let ready = " ▐▛███▛█   Claude Code v2.1.337\n  ~/t/4\n──────────────\n❯ \n──────────────\n  ⏸ manual mode on\n";
        assert!(input_box_shown(ready));
        let trust = "Do you trust the files in this folder?\n\n❯ 1. Yes, proceed\n  2. No, exit\n";
        assert!(!input_box_shown(trust));
        assert!(!input_box_shown(""));
    }

    #[test]
    fn the_box_of_a_titled_conversation_is_read_like_any_other() {
        let long = "─".repeat(188);
        let bottom = "─".repeat(200);
        let pane = |body: &str| format!("● earlier answer\n{long} sentient ─\n{body}\n{bottom}\n  ⏵⏵ auto mode on\n");
        assert!(input_box_shown(&pane("❯ ")));
        assert_eq!(input_box_text(&pane("❯ ")), Some(String::new()));
        assert_eq!(input_box_text(&pane("❯ hello there\n  and more")), Some("hello there\nand more".to_string()));
        assert!(activity_around_box(&format!("✻ Thinking… (3s · esc to interrupt)\n{}", pane("❯ "))));
        assert!(!input_box_shown("─ a line of the answer ─\n❯ 1. Yes\n"));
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
        assert!(activity_around_box(&working));
        assert!(!activity_around_box(&idle));
        assert_eq!(input_box_text(&working), Some(String::new()));
        assert_eq!(input_box_text(&idle), Some(String::new()));
    }

    #[test]
    fn the_activity_phrase_counts_only_just_above_the_input_box() {
        let rule = "──────────────────────────";
        let quoted = format!("● the footer says esc to interrupt\n● a\n● b\n● c\n● d\n\n{rule}\n❯ \n{rule}\n");
        let shown = format!("● a\n✻ Thinking… (3s · esc to interrupt)\n\n{rule}\n❯ \n{rule}\n");
        assert!(!activity_around_box(&quoted));
        assert!(activity_around_box(&shown));
        assert!(!activity_around_box("esc to interrupt\nno box here\n"));
    }

    #[test]
    fn a_working_agent_is_busy_by_its_footer_and_not_by_what_is_typed_or_quoted() {
        assert_eq!(read_input_box(windows_screen("while working")), InputBox::Busy);
        assert_eq!(read_input_box(windows_screen("command running")), InputBox::Busy);
        assert_eq!(read_input_box(windows_screen("question closed")), InputBox::Text(String::new()));
        let rule = "─".repeat(40);
        let quoted = format!("❯ look\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · esc to interrupt\n● a\n● b\n● c\n● d\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on\n");
        assert_eq!(read_input_box(&quoted), InputBox::Text(String::new()));
        let typed = format!("{rule}\n❯ \n  esc to interrupt\n{rule}\n  ⏸ manual mode on\n");
        assert_eq!(read_input_box(&typed), InputBox::Text("esc to interrupt".into()));
        assert!(!activity_around_box(&typed));
        let ruled = format!("{rule}\n❯ \n  {rule}\n  esc to interrupt\n{rule}\n  ⏸ manual mode on\n");
        assert!(!activity_around_box(&ruled));
        assert!(!activity_around_box(&format!("{rule}\n❯ \n  esc to interrupt\n")));
    }

    #[test]
    fn a_long_paste_shown_as_a_placeholder_line_is_read_as_that_line() {
        let r = "─".repeat(40);
        let boot = format!("{r}\n❯ [Pasted text #11 +94 lines]\n{r}\n  ⏸ manual mode on\n");
        let interrupted = format!("● ok\n✻ Cooked for 1s · done 14:29\n{r}\n❯ [Pasted text #15 +39 lines]\n{r}\n  ⏸ manual mode on\n");
        let one = format!("{r}\n❯ [Pasted text #12]\n{r}\n");
        let singular = format!("{r}\n❯ [Pasted text #13 +1 line]\n{r}\n");
        let mixed = format!("{r}\n❯ xxxxxxxxxxxxxxxx\n  xxxxxxxx[Pasted text #5]\n{r}\n");
        let escape = format!("{}esc again to clear\n{r}\n❯ [Pasted text #4 +99 lines]\n{r}\n", " ".repeat(40));
        assert_eq!(input_box_text(&boot), Some("[Pasted text #11 +94 lines]".to_string()));
        assert_eq!(input_box_text(&interrupted), Some("[Pasted text #15 +39 lines]".to_string()));
        assert_eq!(input_box_text(&one), Some("[Pasted text #12]".to_string()));
        assert_eq!(input_box_text(&singular), Some("[Pasted text #13 +1 line]".to_string()));
        assert_eq!(input_box_text(&escape), Some("[Pasted text #4 +99 lines]".to_string()));
        assert_eq!(input_box_text(&mixed), Some("xxxxxxxxxxxxxxxx\nxxxxxxxx[Pasted text #5]".to_string()));
    }
}
