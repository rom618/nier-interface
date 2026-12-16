use crate::AppState;
use crate::db::{now_ms, perm_rules as q, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;
use crate::services::ports::Restart;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct RuleView {
    pub id: i64,
    pub rule: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct PermissionsView {
    pub mode: String,
    pub rules: Vec<RuleView>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RemovedOut {
    pub removed: bool,
    pub applies: String,
}

#[derive(Deserialize)]
struct Stored {
    rule: String,
}

fn rule_of(row: &q::PermRuleRow) -> Option<String> {
    serde_json::from_str::<Stored>(&row.rule_json).ok().map(|s| s.rule)
}

pub async fn record(state: &AppState, topic_id: i64, rules: &[String]) -> ServiceResult<()> {
    for rule in rules {
        q::insert(&state.pool, topic_id, &json!({"rule": rule}).to_string(), now_ms()).await?;
    }
    Ok(())
}

pub async fn allow_list(state: &AppState, topic_id: i64) -> ServiceResult<Vec<String>> {
    Ok(q::list(&state.pool, topic_id).await?.iter().filter_map(rule_of).collect())
}

pub async fn view(state: &AppState, topic_id: i64) -> ServiceResult<PermissionsView> {
    let topic = topics_q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let rules = q::list(&state.pool, topic_id).await?.iter().filter_map(|r| Some(RuleView { id: r.id, rule: rule_of(r)? })).collect();
    Ok(PermissionsView { mode: topic.perm_mode, rules })
}

pub async fn remove(state: &AppState, topic_id: i64, rule_id: i64) -> ServiceResult<RemovedOut> {
    topics_q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    if !q::delete(&state.pool, topic_id, rule_id).await? {
        return Err(ServiceError::NotFound);
    }
    let mut applies = "now";
    for t in topics_q::threads_of_topic(&state.pool, topic_id).await? {
        match state.restart_resume(t.id).await? {
            Restart::NextStart => applies = "next_start",
            Restart::AfterTurn if applies == "now" => applies = "after_turn",
            _ => {}
        }
    }
    Ok(RemovedOut { removed: true, applies: applies.into() })
}
