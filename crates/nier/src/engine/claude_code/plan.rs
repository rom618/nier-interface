pub fn dialog_shown(pane: &str) -> bool {
    pane.contains("Would you like to proceed?") && pane.contains("Tell Claude what to change")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_dialog_is_read_from_recorded_frames() {
        let frames: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/forms/tui/plan-pick.json")).unwrap()).unwrap();
        let step = &frames["steps"][0];
        assert!(dialog_shown(step["before"].as_str().unwrap()));
        assert!(!dialog_shown(step["after"].as_str().unwrap()));
        assert!(!dialog_shown("hello\n> Would you like to proceed?"));
    }
}
