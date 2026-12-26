pub struct Verb {
    pub name: &'static str,
    pub blocking: bool,
    pub item: Option<&'static str>,
    pub required: &'static [&'static str],
    pub choices: &'static [(&'static str, &'static str)],
}

const ACCEPT: &[(&str, &str)] = &[("accept", "Accept"), ("refuse", "Refuse")];
const APPROVE: &[(&str, &str)] = &[("approve", "Approve"), ("reject", "Reject")];
const NONE: &[&str] = &[];

pub const REGISTRY: &[Verb] = &[
    Verb { name: "propose-topic", blocking: false, item: Some("proposal"), required: &["name"], choices: ACCEPT },
    Verb { name: "propose-split", blocking: false, item: Some("proposal"), required: &["parts"], choices: ACCEPT },
    Verb { name: "propose-thread", blocking: false, item: Some("proposal"), required: &["title"], choices: ACCEPT },
    Verb { name: "propose-merge", blocking: false, item: Some("proposal"), required: &["into"], choices: ACCEPT },
    Verb { name: "propose-kind", blocking: false, item: Some("proposal"), required: &["kind"], choices: ACCEPT },
    Verb { name: "propose-move", blocking: false, item: Some("proposal"), required: &["to"], choices: ACCEPT },
    Verb { name: "propose-route", blocking: false, item: Some("route"), required: &["text"], choices: &[] },
    Verb { name: "propose-sort", blocking: false, item: None, required: &["folder", "action"], choices: &[] },
    Verb { name: "propose-session-sort", blocking: false, item: None, required: &["group", "action"], choices: &[] },
    Verb { name: "item-done", blocking: false, item: None, required: &["id"], choices: &[] },
    Verb { name: "todo-wait", blocking: false, item: None, required: &["id"], choices: &[] },
    Verb { name: "done", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "paused", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "question", blocking: true, item: None, required: NONE, choices: &[] },
    Verb { name: "approve", blocking: true, item: Some("decision"), required: NONE, choices: APPROVE },
    Verb { name: "run-script", blocking: false, item: Some("script"), required: &["cmd"], choices: &[] },
    Verb { name: "check-this", blocking: false, item: Some("check"), required: NONE, choices: &[] },
    Verb { name: "todo-for-you", blocking: false, item: Some("later"), required: NONE, choices: &[] },
    Verb { name: "todo-for-me", blocking: false, item: Some("later"), required: NONE, choices: &[] },
    Verb { name: "review", blocking: false, item: Some("check"), required: NONE, choices: &[] },
    Verb { name: "status", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "blocked", blocking: true, item: Some("decision"), required: NONE, choices: &[] },
    Verb { name: "delivered", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "decided", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "costly", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "problem", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "task-add", blocking: false, item: None, required: NONE, choices: &[] },
    Verb { name: "task-update", blocking: false, item: None, required: &["id"], choices: &[] },
];

/// `data.id` of a verb, as a number or a numeric string.
pub fn id_of(data: Option<&serde_json::Value>) -> Option<i64> {
    match data?.get("id")? {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn lookup(verb: &str) -> Option<&'static Verb> {
    REGISTRY.iter().find(|v| v.name == verb)
}
