use nier::services::stats::parse_route;
use nier::services::usage::{HttpJson, JsonApi};

#[tokio::test]
#[ignore = "reads the real aether; run with NIER_LIVE_SESSION=<session id> cargo test --test aether_live -- --ignored --nocapture"]
async fn the_real_aether_route_maps_a_live_session() {
    let Ok(session) = std::env::var("NIER_LIVE_SESSION") else {
        println!("NIER_LIVE_SESSION not set, nothing checked");
        return;
    };
    let url = std::env::var("NIER_AETHER_URL").unwrap_or_else(|_| "https://aether.wuling.dev".into());
    let key = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".config/aether/key");
    let aether = HttpJson::new("aether", &url, nier::config::KeySource::File { path: key, private: false });
    let body = aether.get(&format!("/api/agent/usage/route?sessions={session}")).await.expect("aether route answers");
    let routes = parse_route(&body);
    let info = routes.get(&session).expect("the session is in the answer");
    println!("mapped: {info:?}");
    assert!(info.reason.is_some(), "known reason expected: {info:?}");
}
