mod common;
use nier::services::delivery;
use serde_json::Value;

fn restarted(env: &common::Env) -> nier::AppState {
    nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone())
}

async fn body_of(env: &common::Env, id: i64) -> Value {
    let raw: String = sqlx::query_scalar("SELECT body_json FROM events WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[tokio::test]
async fn a_message_left_queued_by_a_restart_becomes_failed_and_can_be_retried_or_withdrawn() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let stuck = delivery::append_message(&env.state, thread, "stuck", None, false).await.unwrap().id;
    let stuck_too = delivery::append_message(&env.state, thread, "stuck too", None, false).await.unwrap().id;
    let delivered = delivery::append_message(&env.state, thread, "done", None, false).await.unwrap().id;
    let rewound = delivery::append_message(&env.state, thread, "undone", None, false).await.unwrap().id;
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.delivery', 'delivered') WHERE id = ?")
        .bind(delivered)
        .execute(&env.state.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE events SET rewound_at = 1 WHERE id = ?").bind(rewound).execute(&env.state.pool).await.unwrap();

    let fresh = restarted(&env);
    assert_eq!(delivery::fail_left_queued(&fresh).await.unwrap(), 2);

    let body = body_of(&env, stuck).await;
    assert_eq!(body["delivery"], "failed");
    assert_eq!(body["error"], "Nier restarted before delivery");
    assert_eq!(body_of(&env, delivered).await["delivery"], "delivered");
    assert_eq!(body_of(&env, rewound).await["delivery"], "queued");

    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages/{stuck}/retry"), None).await;
    assert_eq!(s, 200);
    let (s, _) = env.call("DELETE", &format!("/api/threads/{thread}/messages/{stuck_too}"), None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn a_held_flush_cut_by_a_restart_is_not_offered_for_retry_and_the_held_text_is_sent_once() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let flush = delivery::append_flush(&env.state, thread, "held text", None, false).await.unwrap().id;
    let plain = delivery::append_message(&env.state, thread, "plain", None, false).await.unwrap().id;

    let fresh = restarted(&env);
    assert_eq!(delivery::fail_left_queued(&fresh).await.unwrap(), 1);

    let body = body_of(&env, flush).await;
    assert_eq!(body["delivery"], "failed");
    assert_eq!(body["error"], delivery::WHY_HELD_RESENT);
    let hidden: i64 = sqlx::query_scalar("SELECT internal FROM events WHERE id = ?").bind(flush).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(hidden, 1);
    assert_eq!(body_of(&env, plain).await["error"], delivery::WHY_RESTARTED);

    let visible: Vec<String> = sqlx::query_scalar("SELECT json_extract(body_json, '$.text') FROM events WHERE thread_id = ? AND kind = 'user_text' AND internal = 0 AND json_extract(body_json, '$.delivery') = 'failed'")
        .bind(thread)
        .fetch_all(&env.state.pool)
        .await
        .unwrap();
    assert_eq!(visible, vec!["plain".to_string()]);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages/{flush}/retry"), None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_message_failed_by_a_restart_becomes_delivered_when_its_echo_arrives() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let echoed = delivery::append_message(&env.state, thread, "received", None, false).await.unwrap().id;
    let other = delivery::append_message(&env.state, thread, "never received", None, false).await.unwrap().id;
    delivery::fail_left_queued(&restarted(&env)).await.unwrap();
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.error', 'engine refused') WHERE id = ?")
        .bind(other)
        .execute(&env.state.pool)
        .await
        .unwrap();

    assert_eq!(nier::services::conversation::claim_echo(&env.state, thread, "received", "u1").await.unwrap(), Some(echoed));
    let body = body_of(&env, echoed).await;
    assert_eq!(body["delivery"], "delivered");
    assert!(body.get("error").is_none());

    assert_eq!(nier::services::conversation::claim_echo(&env.state, thread, "never received", "u2").await.unwrap(), Some(other));
    assert_eq!(body_of(&env, other).await["delivery"], "failed");
}

#[tokio::test]
async fn a_message_marked_not_delivered_becomes_delivered_when_its_echo_arrives_late() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let red = delivery::append_message(&env.state, thread, "read late", None, false).await.unwrap().id;
    let refused = delivery::append_message(&env.state, thread, "refused for real", None, false).await.unwrap().id;
    nier::services::conversation::publish(&env.state, thread, red, "failed", Some(nier::services::conversation::WHY_NOT_DELIVERED)).await;
    nier::services::conversation::publish(&env.state, thread, refused, "failed", Some("engine refused")).await;
    let mut bus = env.state.bus.subscribe();

    assert_eq!(nier::services::conversation::claim_echo(&env.state, thread, "read late", "u1").await.unwrap(), Some(red));
    let body = body_of(&env, red).await;
    assert_eq!(body["delivery"], "delivered");
    assert!(body.get("error").is_none());
    assert_eq!(body["read_by"], "echo");
    let mut states = Vec::new();
    while let Ok(m) = bus.try_recv() {
        if let nier::services::stream::StreamMsg::Delivery { event_id, state, .. } = m {
            states.push((event_id, state));
        }
    }
    assert_eq!(states, vec![(red, "delivered".to_string()), (red, "read".to_string())]);

    assert_eq!(nier::services::conversation::claim_echo(&env.state, thread, "refused for real", "u2").await.unwrap(), Some(refused));
    assert_eq!(body_of(&env, refused).await["delivery"], "failed");
}

#[tokio::test]
async fn an_echo_joining_a_failed_and_a_delivered_message_in_the_agents_order_claims_both_and_stores_nothing_new() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let long = "Review your task list. For each task, check its real state now, then act.";
    let queued = delivery::append_message(&env.state, thread, long, None, false).await.unwrap().id;
    let newer = delivery::append_message(&env.state, thread, "tu peux fusionner 391, 13 et 14", None, false).await.unwrap().id;
    nier::services::conversation::publish(&env.state, thread, queued, "failed", Some(nier::services::conversation::WHY_NOT_DELIVERED)).await;
    nier::services::conversation::publish(&env.state, thread, newer, "failed", Some(nier::services::conversation::WHY_NOT_DELIVERED)).await;
    let rows_before: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();

    let echo = format!("tu peux fusionner 391, 13 et 14\n\n\n{long}");
    let claimed = nier::services::conversation::claim_echo(&env.state, thread, &echo, "u1").await.unwrap();
    assert_eq!(claimed, Some(newer));
    for id in [queued, newer] {
        let body = body_of(&env, id).await;
        assert_eq!(body["delivery"], "delivered", "{id}");
        assert!(body.get("error").is_none());
        assert_eq!(body["read_by"], "echo");
    }
    let uuids: Vec<Option<String>> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE id IN (?, ?) ORDER BY id").bind(queued).bind(newer).fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(uuids, vec![Some("u1#2".to_string()), Some("u1".to_string())]);
    let rows_after: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rows_after, rows_before);
}
