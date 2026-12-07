use nier::config::KeySource;
use nier::services::ccflare::{Ccflare, families};
use nier::services::usage::{HttpJson, JsonApi, UsageSource};
use std::sync::Arc;

#[tokio::test]
#[ignore = "reads the real ccflare; run with NIER_CCFLARE_URL, NIER_CCFLARE_KEY_COMMAND or NIER_CCFLARE_KEY_FILE, and NIER_LIVE_SESSIONS=<ids> cargo test --test ccflare_live -- --ignored --nocapture"]
async fn the_real_ccflare_answers_what_nier_reads() {
    let Ok(url) = std::env::var("NIER_CCFLARE_URL") else {
        println!("NIER_CCFLARE_URL not set, nothing checked");
        return;
    };
    let key = match (std::env::var("NIER_CCFLARE_KEY_COMMAND"), std::env::var("NIER_CCFLARE_KEY_FILE")) {
        (Ok(command), _) => KeySource::Command(command.split_whitespace().map(str::to_string).collect()),
        (_, Ok(path)) => KeySource::File { path: path.into(), private: true },
        _ => panic!("set NIER_CCFLARE_KEY_COMMAND or NIER_CCFLARE_KEY_FILE"),
    };
    let api = Arc::new(HttpJson::new("ccflare", &url, key));
    let (bar, usage) = (api.get("/api/me/bar").await.expect("bar answers"), api.get("/api/me/usage").await.expect("usage answers"));
    let list = families(&bar, &usage);
    for f in &list {
        println!("{}: today {:.1}% {:.2} EUR, week {:.1}% {:.2} EUR over {} days, pool {} of {} serving, caps {}, dry at {:?}, status {:?} {:?}", f.name, f.today_pct, f.today_eur, f.week_pct, f.week_eur, f.days.len(), f.serving, f.total, f.caps.len(), f.forecast.as_ref().and_then(|x| x.dry_at), f.status, f.why);
    }
    let claude = list.iter().find(|f| f.name == "claude").expect("a claude family");
    assert_eq!(claude.days.len(), 7);
    let source = Ccflare::new(api.clone());
    println!("guard: {:?}", source.limits(nier::db::now_ms()).await.expect("guard data"));
    let ids: Vec<String> = std::env::var("NIER_LIVE_SESSIONS").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let (from, to) = (claude.days[0].ts, nier::db::now_ms());
    let started = std::time::Instant::now();
    let found = source.conversations(&ids, from, to).await.expect("conversations answer");
    let batched = started.elapsed();
    let (pct, eur): (f64, f64) = found.values().fold((0.0, 0.0), |(p, e), c| (p + c.account_pct, e + c.eur));
    println!("conversations: {} of {} sessions matched in {:?} ({} calls), {:.1}% of an account, {:.2} EUR this week", found.len(), ids.len(), batched, ids.len().div_ceil(100), pct, eur);
    let started = std::time::Instant::now();
    let mut one_by_one = 0;
    for id in &ids {
        let body = api.get(&format!("/api/statusline?session={id}")).await.expect("statusline answers");
        one_by_one += usize::from(!body["conversation"].is_null());
    }
    println!("statusline per session: {one_by_one} known, {} calls in {:?} (whole-life totals, not this week)", ids.len(), started.elapsed());
}
