pub fn dialog_shown(pane: &str) -> bool {
    let footer = pane.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| l.contains("to navigate") && l.trim_end().ends_with("esc to cancel"));
    footer && pane.lines().any(|l| {
        let l = l.trim();
        l.starts_with("Ask · ") || l.starts_with("Ask  ")
    })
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
}
