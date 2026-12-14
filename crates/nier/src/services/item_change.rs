use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::items::{self as iq, ItemRow};
use crate::db::now_ms;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items;
use crate::services::topic_change::record_external;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSnap {
    pub id: i64,
    pub state: String,
    pub choice: Option<String>,
    pub note: Option<String>,
    pub closed_line: Option<String>,
    pub closed_fail: bool,
    pub closed_by: Option<String>,
    pub text: String,
    pub short: String,
    pub topic_id: Option<i64>,
    pub owner: String,
}

impl ItemSnap {
    pub fn of(r: &ItemRow) -> Self {
        ItemSnap {
            id: r.id,
            state: r.state.clone(),
            choice: r.choice.clone(),
            note: r.note.clone(),
            closed_line: r.closed_line.clone(),
            closed_fail: r.closed_fail,
            closed_by: r.closed_by.clone(),
            text: r.text.clone(),
            short: r.short.clone(),
            topic_id: r.topic_id,
            owner: r.owner.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ItemRecord {
    before: Option<ItemSnap>,
    after: ItemSnap,
}

pub async fn record(state: &AppState, action: &str, before: Option<&ItemRow>, after: &ItemRow, summary: &str, actor: &str) -> ServiceResult<i64> {
    let rec = ItemRecord { before: before.map(ItemSnap::of), after: ItemSnap::of(after) };
    let touched = match before {
        Some(b) if b.topic_id != after.topic_id => b.topic_id.into_iter().chain(after.topic_id).collect(),
        _ => Vec::new(),
    };
    record_external(state, after.topic_id, action, Some(&after.id.to_string()), &rec, summary, touched, actor, None).await
}

fn changed_since(id: i64) -> ServiceError {
    ServiceError::Conflict(format!("item {id} changed since; undo refused"))
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let rec: ItemRecord = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    let id = rec.after.id;
    let target = id.to_string();
    for later in aq::standing_after(&state.pool, row.id).await? {
        if later.action.starts_with("item_") && later.target.as_deref() == Some(target.as_str()) {
            return Err(ServiceError::Conflict(format!("change {} on item {id} stands; undo it first", later.id)));
        }
    }
    let current = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if ItemSnap::of(&current) != rec.after {
        return Err(changed_since(id));
    }
    let back = match (row.action.as_str(), rec.before) {
        ("item_add", _) => ItemSnap { state: "dismissed".into(), closed_by: Some("agent".into()), ..rec.after.clone() },
        (_, Some(before)) => before,
        (_, None) => return Err(ServiceError::Internal("applied record has no earlier state".into())),
    };
    match row.action.as_str() {
        "item_add" => changes.push(format!("withdraw item {id}: {}", current.short)),
        "item_close" => changes.push(format!("reopen item {id}: {}", current.short)),
        "item_reopen" => changes.push(format!("close item {id} again as before")),
        "item_update" => {
            if back.text != current.text {
                changes.push(format!("set item {id} text back"));
            }
            if back.topic_id != current.topic_id {
                let name = match back.topic_id {
                    Some(t) => tq::get_topic(&state.pool, t).await?.map(|t| t.name).ok_or(ServiceError::NotFound)?,
                    None => "no topic".to_string(),
                };
                changes.push(format!("move item {id} back to {name}"));
            }
        }
        "item_owner" => {
            let who = if back.owner == "agent" { "the agent" } else { "rom" };
            changes.push(format!("give item {id} back to {who}"));
        }
        other => return Err(ServiceError::Internal(format!("unknown item action {other}"))),
    }
    if dry_run {
        return Ok(());
    }
    if !iq::restore_snap(&state.pool, &rec.after, &back, now_ms()).await? {
        return Err(changed_since(id));
    }
    let restored = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, restored).await?;
    Ok(())
}
