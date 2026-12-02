use super::uclient::InternalCaller;
use serde_json::{Value, json};

pub fn hook_output(answer: &Value) -> Option<Value> {
    let allow = answer.get("allow")?.as_bool()?;
    let mut decision = json!({"behavior": if allow { "allow" } else { "deny" }});
    if allow && let Some(rules) = answer.get("updated_permissions").filter(|r| r.as_array().is_some_and(|a| !a.is_empty())) {
        decision["updatedPermissions"] = rules.clone();
    }
    if allow && let Some(input) = answer.get("updated_input").filter(|i| i.is_object()) {
        decision["updatedInput"] = input.clone();
    }
    if !allow {
        decision["message"] = answer.get("message").cloned().unwrap_or_else(|| json!("The user refused in the Nier interface."));
    }
    Some(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}}))
}

pub async fn run(stdin: &str, caller: &dyn InternalCaller) -> Option<Value> {
    let payload: Value = serde_json::from_str(stdin).ok()?;
    let (status, answer) = caller.call("POST", "/internal/permission", Some(payload)).await.ok()?;
    if status != 200 {
        return None;
    }
    hook_output(&answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_and_deny_shapes() {
        let allow = hook_output(&json!({"allow": true})).unwrap();
        assert_eq!(allow["hookSpecificOutput"]["decision"], json!({"behavior": "allow"}));
        assert_eq!(allow["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        let deny = hook_output(&json!({"allow": false, "message": "no way"})).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"], json!({"behavior": "deny", "message": "no way"}));
        assert!(hook_output(&json!({})).is_none());
        let always = hook_output(&json!({"allow": true, "updated_permissions": [{"type": "addRules"}]})).unwrap();
        assert_eq!(always["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["type"], "addRules");
        assert!(allow["hookSpecificOutput"]["decision"].get("updatedPermissions").is_none());
    }
}
