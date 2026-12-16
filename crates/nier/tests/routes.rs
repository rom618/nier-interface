fn router_routes(source: &str) -> std::collections::BTreeSet<(String, String)> {
    let mut out = std::collections::BTreeSet::new();
    for line in source.lines().filter(|l| l.contains(".route(\"")) {
        let path = line.split(".route(\"").nth(1).and_then(|r| r.split('"').next()).unwrap().to_string();
        let rest = line.split(".route(\"").nth(1).and_then(|r| r.split_once('"')).map(|(_, r)| r).unwrap();
        for method in ["get", "post", "put", "patch", "delete"] {
            let token = format!("{method}(");
            let found = rest.match_indices(&token).any(|(i, _)| !rest[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_'));
            if found {
                out.insert((method.to_string(), path.clone()));
            }
        }
    }
    out
}

#[test]
fn every_router_route_is_in_api_yaml() {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut routes = router_routes(&std::fs::read_to_string(format!("{root}/src/lib.rs")).unwrap());
    routes.extend(router_routes(&std::fs::read_to_string(format!("{root}/src/http/agent/mod.rs")).unwrap()));
    assert!(routes.len() > 80, "route parsing found only {}", routes.len());
    let yaml: yaml_serde::Value = yaml_serde::from_str(&std::fs::read_to_string(format!("{root}/../../api.yaml")).unwrap()).unwrap();
    let mut documented = std::collections::BTreeSet::new();
    for (path, item) in yaml["paths"].as_mapping().unwrap() {
        for (method, _) in item.as_mapping().unwrap() {
            documented.insert((method.as_str().unwrap().to_string(), path.as_str().unwrap().to_string()));
        }
    }
    let missing: Vec<_> = routes.difference(&documented).collect();
    let extra: Vec<_> = documented.difference(&routes).collect();
    assert!(missing.is_empty(), "routes missing from api.yaml: {missing:?}");
    assert!(extra.is_empty(), "api.yaml paths with no route: {extra:?}");
}
