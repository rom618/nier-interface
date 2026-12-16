#[test]
fn api_yaml_matches_the_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../api.yaml");
    let generated = nier::api_yaml();
    if std::env::var_os("UPDATE_API_YAML").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(committed == generated, "api.yaml differs from the code: run UPDATE_API_YAML=1 cargo test -p nier --test api_yaml");
}
