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
        "Bash" => text(input, "description").map(str::to_string),
        "Edit" | "MultiEdit" | "NotebookEdit" => text(input, "file_path").or_else(|| text(input, "notebook_path")).map(|p| format!("Change {p}")),
        "Write" => text(input, "file_path").map(|p| format!("Create or replace {p}")),
        "WebFetch" => text(input, "url").and_then(domain_of).map(|d| format!("Read {d}")),
        _ => mcp_parts(tool).map(|(server, name)| format!("Use {name} from {server}")),
    }
}

pub fn plan_text(payload: &Value) -> Option<String> {
    if payload.get("tool_name").and_then(Value::as_str) != Some("ExitPlanMode") {
        return None;
    }
    payload.pointer("/tool_input/plan").and_then(Value::as_str).filter(|p| !p.trim().is_empty()).map(str::to_string)
}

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
        assert_eq!(permission_plain(&fixture("permission-bash")).as_deref(), Some("Create directory forms-dir"));
        assert_eq!(permission_plain(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})), None);
    }

    #[test]
    fn edit_names_the_path() {
        assert_eq!(permission_plain(&fixture("permission-edit")).as_deref(), Some("Change /work/topic/notes.txt"));
    }

    #[test]
    fn write_names_the_path() {
        assert_eq!(permission_plain(&fixture("permission-write")).as_deref(), Some("Create or replace /work/topic/out/created.txt"));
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
    fn plan_is_the_tool_input_plan() {
        let plan = plan_text(&fixture("plan-approval")).unwrap();
        assert!(plan.starts_with("# Plan: create plan.txt"));
        assert_eq!(plan_text(&fixture("permission-bash")), None);
        assert_eq!(plan_text(&json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "  "}})), None);
    }
}
