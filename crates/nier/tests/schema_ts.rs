use serde_json::Value;

fn ref_name(r: &str) -> &str {
    r.rsplit('/').next().unwrap_or(r)
}

fn quote(s: &str) -> String {
    format!("\"{s}\"")
}

fn key(k: &str) -> String {
    let ident = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.chars().next().unwrap().is_ascii_digit();
    if ident {
        k.to_string()
    } else {
        quote(k)
    }
}

fn wrap(t: String) -> String {
    if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        t
    } else {
        format!("({t})")
    }
}

fn ts(schema: &Value) -> String {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        return ref_name(r).to_string();
    }
    if let Some(parts) = schema.get("oneOf").and_then(Value::as_array) {
        return parts.iter().map(ts).collect::<Vec<_>>().join(" | ");
    }
    if let Some(parts) = schema.get("allOf").and_then(Value::as_array) {
        return parts.iter().map(|p| wrap(ts(p))).collect::<Vec<_>>().join(" & ");
    }
    let (kinds, nullable): (Vec<&str>, bool) = match schema.get("type") {
        Some(Value::String(s)) => (vec![s.as_str()], s == "null"),
        Some(Value::Array(a)) => {
            let k: Vec<&str> = a.iter().filter_map(Value::as_str).filter(|k| *k != "null").collect();
            (k, a.iter().any(|v| v == "null"))
        }
        _ => (vec![], false),
    };
    let mut out = if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        values.iter().filter_map(Value::as_str).map(quote).collect::<Vec<_>>().join(" | ")
    } else {
        match kinds.first().copied() {
            Some("string") => "string".to_string(),
            Some("integer") | Some("number") => "number".to_string(),
            Some("boolean") => "boolean".to_string(),
            Some("null") => "null".to_string(),
            Some("array") => {
                let item = schema.get("items").map(ts).unwrap_or_else(|| "unknown".to_string());
                format!("{}[]", wrap(item))
            }
            Some("object") => object(schema),
            _ => "unknown".to_string(),
        }
    };
    if nullable && !kinds.is_empty() && kinds[0] != "null" {
        out = format!("{} | null", wrap(out));
    }
    out
}

fn object(schema: &Value) -> String {
    let required: Vec<&str> = schema.get("required").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let mut fields = Vec::new();
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (name, prop) in props {
            let opt = if required.contains(&name.as_str()) { "" } else { "?" };
            fields.push(format!("{}{}: {}", key(name), opt, ts(prop)));
        }
    }
    match schema.get("additionalProperties") {
        Some(v) if v.is_object() => fields.push(format!("[key: string]: {}", ts(v))),
        _ => {}
    }
    if fields.is_empty() {
        return if schema.get("additionalProperties").is_some_and(Value::is_object) { "{}".into() } else { "Record<string, never>".into() };
    }
    format!("{{ {} }}", fields.join("; "))
}

fn render() -> String {
    use utoipa::OpenApi;
    let doc = serde_json::to_value(nier::ApiDoc::openapi()).unwrap();
    let schemas = doc["components"]["schemas"].as_object().unwrap();
    let mut out = String::from("// Generated from the server's OpenAPI document. Do not edit.\n// Regenerate: UPDATE_SCHEMA_TS=1 cargo test -p nier --test schema_ts\n\n");
    for (name, schema) in schemas {
        let is_plain_object = schema.get("type").and_then(Value::as_str) == Some("object") && schema.get("oneOf").is_none() && schema.get("allOf").is_none();
        if is_plain_object && schema.get("properties").is_some() && schema.get("additionalProperties").is_none_or(|v| v.is_boolean()) {
            out.push_str(&format!("export interface {name} {{\n"));
            let required: Vec<&str> = schema.get("required").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            for (field, prop) in schema["properties"].as_object().unwrap() {
                let opt = if required.contains(&field.as_str()) { "" } else { "?" };
                out.push_str(&format!("  {}{}: {};\n", key(field), opt, ts(prop)));
            }
            out.push_str("}\n\n");
        } else {
            out.push_str(&format!("export type {name} = {};\n\n", ts(schema)));
        }
    }
    out.trim_end().to_string() + "\n"
}

#[test]
fn schema_gen_ts_matches_the_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../client/src/api/schema.gen.ts");
    let generated = render();
    if std::env::var_os("UPDATE_SCHEMA_TS").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(committed == generated, "client/src/api/schema.gen.ts differs from the code: run UPDATE_SCHEMA_TS=1 cargo test -p nier --test schema_ts");
}
