use serde_json::Value;

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn domain_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

fn mcp_parts(tool: &str) -> Option<(&str, &str)> {
    let rest = tool.strip_prefix("mcp__")?;
    let (server, name) = rest.split_once("__")?;
    (!server.is_empty() && !name.is_empty()).then_some((server, name))
}

pub fn permission_plain(payload: &Value) -> Option<String> {
    let tool = payload.get("tool_name").and_then(Value::as_str)?;
    let input = payload.get("tool_input").unwrap_or(&Value::Null);
    match tool {
        "Bash" | "PowerShell" => text(input, "description").map(str::to_string),
        "Edit" | "MultiEdit" | "NotebookEdit" => text(input, "file_path").or_else(|| text(input, "notebook_path")).map(|p| format!("Change {p}")),
        "Write" => text(input, "file_path").map(|p| format!("Create or replace {p}")),
        "WebFetch" => text(input, "url").and_then(domain_of).map(|d| format!("Read {d}")),
        _ => mcp_parts(tool).map(|(server, name)| format!("Use {name} from {server}")),
    }
}

pub fn plan_text(payload: &Value) -> Option<String> {
    if !is_plan(payload) {
        return None;
    }
    payload.pointer("/tool_input/plan").and_then(Value::as_str).filter(|p| !p.trim().is_empty()).map(str::to_string)
}

pub const PLAN_TOOL: &str = "ExitPlanMode";

pub const PLAN_CHOICES: [(&str, &str, u8); 3] = [
    ("accept_edits", "Yes, and use auto mode", 1),
    ("manual", "Yes, manually approve edits", 2),
    ("keep_planning", "Tell Claude what to change", 3),
];

pub fn is_plan(payload: &Value) -> bool {
    payload.get("tool_name").and_then(Value::as_str) == Some(PLAN_TOOL)
}

pub fn plan_dialog_key(choice: Option<&str>) -> Option<u8> {
    match choice {
        Some("allow") | Some("allow_always") => Some(1),
        Some(id) => PLAN_CHOICES.iter().find(|(c, _, n)| *c == id && *n < 3).map(|(_, _, n)| *n),
        None => None,
    }
}

pub fn plan_allows(choice: Option<&str>) -> Option<bool> {
    match choice {
        Some("keep_planning") => Some(false),
        Some(id) if plan_dialog_key(Some(id)).is_some() => Some(true),
        _ => None,
    }
}

pub const PLAN_KEEP_PLANNING: &str = "The person did not approve the plan; keep planning and ask what to change.";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/forms").join(format!("{name}.json"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        v["hook_payload"].clone()
    }

    #[test]
    fn bash_uses_the_description() {
        let recorded = fixture("permission-bash");
        let description = recorded["tool_input"]["description"].as_str().unwrap();
        assert_eq!(permission_plain(&recorded).as_deref(), Some(description));
        assert_eq!(permission_plain(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})), None);
    }

    #[test]
    fn edit_names_the_path() {
        assert_eq!(permission_plain(&fixture("permission-edit")).as_deref(), Some("Change /work/topic/notes.txt"));
    }

    #[test]
    fn write_names_the_path() {
        let f = fixture("permission-write");
        let path = f["tool_input"]["file_path"].as_str().unwrap().to_string();
        assert!(path.ends_with("created.txt"), "{path}");
        assert_eq!(permission_plain(&f).as_deref(), Some(format!("Create or replace {path}").as_str()));
    }

    #[test]
    fn webfetch_names_the_domain() {
        assert_eq!(permission_plain(&fixture("permission-webfetch")).as_deref(), Some("Read example.com"));
        assert_eq!(permission_plain(&json!({"tool_name": "WebFetch", "tool_input": {"url": "https://a.b:8080/x?y=1"}})).as_deref(), Some("Read a.b"));
    }

    #[test]
    fn mcp_names_tool_and_server() {
        assert_eq!(permission_plain(&fixture("permission-mcp")).as_deref(), Some("Use echo from formsrec"));
    }

    #[test]
    fn other_tools_have_no_plain_line() {
        assert_eq!(permission_plain(&json!({"tool_name": "Glob", "tool_input": {"pattern": "*"}})), None);
        assert_eq!(permission_plain(&fixture("plan-approval")), None);
    }

    #[test]
    fn plan_choices_follow_the_recorded_dialog() {
        let keys: Value = serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/forms/keys.json")).unwrap()).unwrap();
        assert_eq!(keys["contexts"]["plan"]["2"]["label"], PLAN_CHOICES[1].1);
        assert_eq!(keys["contexts"]["plan"]["2"]["action"], format!("pick:{}", PLAN_CHOICES[1].2));
        assert_eq!(plan_dialog_key(Some("accept_edits")), Some(1));
        assert_eq!(plan_dialog_key(Some("manual")), Some(2));
        assert_eq!(plan_dialog_key(Some("allow")), Some(1));
        assert_eq!(plan_dialog_key(Some("keep_planning")), None);
        assert_eq!(plan_allows(Some("keep_planning")), Some(false));
        assert_eq!(plan_allows(Some("manual")), Some(true));
        assert_eq!(plan_allows(Some("nope")), None);
        assert!(is_plan(&fixture("plan-approval")) && !is_plan(&fixture("permission-bash")));
    }

    #[test]
    fn plan_is_the_tool_input_plan() {
        let recorded = fixture("plan-approval");
        let plan = plan_text(&recorded).unwrap();
        assert!(plan.contains("plan.txt"));
        assert_eq!(plan.trim(), recorded["tool_input"]["plan"].as_str().unwrap().trim());
        assert_eq!(plan_text(&fixture("permission-bash")), None);
        assert_eq!(plan_text(&json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "  "}})), None);
    }
}
