#[test]
fn api_agent_yaml_matches_the_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../api-agent.yaml");
    let generated = nier::services::agent_spec::spec_yaml();
    if std::env::var_os("UPDATE_API_AGENT_YAML").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(committed == generated, "api-agent.yaml differs from the code: run UPDATE_API_AGENT_YAML=1 cargo test -p nier --test api_agent_yaml");
}
