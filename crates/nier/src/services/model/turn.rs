use serde_json::Value;

/// The final text of the current turn and whether the turn already made an item for the person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnReply {
    pub text: String,
    pub event_id: Option<i64>,
    pub asked: bool,
    pub started: i64,
}

impl TurnReply {
    pub fn start(&mut self, now: i64) {
        *self = Self { started: now, ..Self::default() };
    }

    pub fn user_text(&mut self) {
        self.text.clear();
        self.event_id = None;
    }

    pub fn said(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(text);
    }

    pub fn tool(&mut self, name: &str, input: &Value) {
        self.text.clear();
        self.event_id = None;
        if asks_person(name, input) {
            self.asked = true;
        }
    }
}

/// Claude Code's shell tool: `PowerShell` on a Windows without Git Bash.
pub fn is_shell(name: &str) -> bool {
    matches!(name, "Bash" | "PowerShell")
}

/// A tool call that already puts something in front of the person: a Nier button that makes an item, or Claude Code's own question dialogs.
pub fn asks_person(name: &str, input: &Value) -> bool {
    match name {
        "AskUserQuestion" | "ExitPlanMode" => true,
        n if n.ends_with("__signal") => input.get("verb").and_then(Value::as_str).and_then(crate::services::model::verb::lookup).is_some_and(|v| v.item.is_some() || v.blocking),
        _ => false,
    }
}
