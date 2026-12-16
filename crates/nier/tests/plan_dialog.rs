mod common;
use nier::engine::Key;
use serde_json::json;

#[tokio::test]
async fn an_approval_presses_the_choice_in_the_plan_dialog() {
    let env = common::env().await;
    let t = env.new_thread("plan").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "plan it"}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    nier::services::plan_dialog::close_after_allow(&env.state, t, 2);
    let keys = env.wait_pressed("nier-1", 1).await;
    assert_eq!(keys, vec![Key::PlanChoice(2)]);
}
