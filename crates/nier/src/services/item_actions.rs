use crate::AppState;
use crate::db::items::{self as q, By, ItemRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::items::{ItemAnswer, ItemResult, ItemView, deliver_now, publish, view};
use crate::services::model::item::Choice;
use crate::services::pending::{self, AnswerIn};
use crate::services::routing;

pub async fn answer(state: &AppState, id: i64, a: ItemAnswer, session: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.state != "open" {
        return Err(ServiceError::Conflict("item is not open; undo it first".into()));
    }
    if let Some(pending_id) = item.pending_id {
        let body = if item.kind == "permission" {
            let allow = match a.choice.as_deref() {
                Some("allow") | Some("allow_always") => true,
                Some("deny") => false,
                other => crate::services::form_view::plan_allows(other).ok_or_else(|| ServiceError::BadRequest("choice must be allow, allow_always or deny (a plan: accept_edits, manual or keep_planning)".into()))?,
            };
            AnswerIn { allow: Some(allow), choice: a.choice.clone(), text: a.note.clone(), answers: None }
        } else {
            AnswerIn { allow: None, choice: a.choice.clone(), text: a.note.clone(), answers: a.answers.clone() }
        };
        pending::answer(state, pending_id, body, session).await?;
        let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
        return view(state, row).await;
    }
    if item.kind == "route" {
        return answer_route(state, item, &a).await;
    }
    if item.laposte_mid.is_some() {
        return crate::services::laposte::answer(state, item, &a).await;
    }
    if a.choice.as_deref() == Some("accept") && crate::services::proposals::applies(&item) {
        return accept_proposal(state, item).await;
    }
    let choices: Vec<Choice> = item.choices_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    if let Some(c) = &a.choice
        && !choices.is_empty()
        && !item.allow_other
        && !choices.iter().any(|x| &x.id == c)
    {
        return Err(ServiceError::BadRequest("choice is not one of the offered ones".into()));
    }
    if a.choice.is_none() && a.note.is_none() {
        return Err(ServiceError::BadRequest("choice or note is required".into()));
    }
    if item.blocking {
        state.disk.ensure_room()?;
    }
    if !q::select(&state.pool, id, a.choice.as_deref(), a.note.as_deref(), now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.blocking && let Some(topic_id) = row.topic_id {
        deliver_now(state, topic_id, vec![row]).await?;
    } else {
        let r = publish(state, row).await?;
        return Ok(r);
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    view(state, row).await
}

async fn accept_proposal(state: &AppState, item: ItemRow) -> ServiceResult<ItemView> {
    let mut out = crate::services::proposals::apply(state, &item, false).await?;
    if let (Some(slot), Some(topic_id)) = (crate::services::proposals::slot_of(&item), out.topic_id) {
        match crate::services::slots::place(state, topic_id, slot).await {
            Ok(_) => out.summary = format!("{}, in slot {slot}", out.summary),
            Err(e) => out.summary = format!("{} (slot {slot} not set: {e})", out.summary),
        }
    }
    let result = ItemResult { summary: out.summary.clone(), name: out.name.clone(), topic_id: out.topic_id, thread_id: out.thread_id, created: out.created };
    let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
    if !q::close_with_result(&state.pool, item.id, &format!("applied: {}", out.summary), &json, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

async fn answer_route(state: &AppState, item: ItemRow, a: &ItemAnswer) -> ServiceResult<ItemView> {
    match a.choice.as_deref() {
        Some("dismiss") => {
            if !q::close_with_result(&state.pool, item.id, "not sent", "null", By::Person, now_ms()).await? {
                return Err(ServiceError::Conflict("item is not open".into()));
            }
        }
        Some("send") => {
            let out = routing::send(state, &item, a.topic_id, a.text.as_deref()).await?;
            let result = ItemResult { summary: format!("sent to {}", out.name), name: Some(out.name.clone()), topic_id: Some(out.topic_id), thread_id: Some(out.thread_id), created: out.created };
            let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
            q::close_with_result(&state.pool, item.id, &result.summary, &json, By::Person, now_ms()).await?;
        }
        _ => return Err(ServiceError::BadRequest("choice must be send or dismiss".into())),
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn preview(state: &AppState, id: i64) -> ServiceResult<String> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.kind != "proposal" {
        return Err(ServiceError::BadRequest("only a proposal has a preview".into()));
    }
    if !crate::services::proposals::applies(&item) {
        return Ok("this older proposal has nothing Nier applies; accepting tells the agent".into());
    }
    let summary = crate::services::proposals::apply(state, &item, true).await?.summary;
    Ok(match crate::services::proposals::slot_of(&item) {
        Some(slot) => format!("{summary}, and puts it in slot {slot}"),
        None => summary,
    })
}

pub async fn undo(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if !q::undo(&state.pool, id, now_ms()).await? {
        return Err(ServiceError::Conflict("item was already sent or is not selected".into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn dismiss(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.pending_id.is_some() {
        return Err(ServiceError::Conflict("a worker waits for this item; answer it".into()));
    }
    if item.kind == "script" && item.state == "open" {
        return dismiss_script(state, item, "the user chose not to run it now; do not run it yourself".into()).await;
    }
    if item.laposte_mid.is_some() {
        return crate::services::laposte::dismiss(state, item).await;
    }
    if !q::dismiss(&state.pool, id, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict("item is already closed".into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

pub(crate) async fn dismiss_script(state: &AppState, item: ItemRow, note: String) -> ServiceResult<ItemView> {
    if item.run_state.is_some() {
        return Err(ServiceError::Conflict("the script ran or is running".into()));
    }
    if !q::select(&state.pool, item.id, Some("not run"), Some(&note), now_ms()).await? {
        return Err(ServiceError::Conflict("item is already closed".into()));
    }
    let row = q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?;
    let delivered = match row.topic_id {
        Some(t) => deliver_now(state, t, vec![row]).await.is_ok(),
        None => false,
    };
    if !delivered {
        q::dismiss(&state.pool, item.id, By::Person, now_ms()).await?;
        tracing::warn!(item_id = item.id, "script dismissal could not be delivered to the agent");
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn close_by_agent(state: &AppState, topic_id: i64, item_id: i64, text: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, item_id).await?.filter(|r| r.topic_id == Some(topic_id));
    let Some(item) = item else {
        return Err(ServiceError::BadRequest("no such item in this topic".into()));
    };
    let question = item.kind == "question";
    let script = item.kind == "script";
    if script && item.run_state.as_deref() == Some("running") {
        return Err(ServiceError::Conflict("the script is running".into()));
    }
    if script && item.run_state.is_some() {
        return Err(ServiceError::BadRequest("a script that ran is closed by the user, not the agent".into()));
    }
    if item.kind != "later" && item.kind != "check" && !script && !(question && item.thread_id.is_some()) {
        return Err(ServiceError::BadRequest(format!("a {} item is closed by the user, not the agent", item.kind)));
    }
    if item.laposte_mid.is_some() {
        return Err(ServiceError::Forbidden(format!("item {item_id} is a La Poste message; only the user handles it")));
    }
    if let Some(file) = &item.source_file {
        if crate::services::items::source_line_open(file, item.source_text.as_deref()) {
            return Err(ServiceError::Forbidden(format!("item {item_id} is a TODO line imported from {file}, still open there; tick or remove the line in that file (the next import closes nothing by itself), or tell the user it looks done")));
        }
    }
    if item.state != "open" {
        if question {
            return view(state, item).await;
        }
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    if let (true, Some(pending_id)) = (question, item.pending_id) {
        pending::withdraw(state, pending_id, text).await?;
    }
    let verb = if question || script { "withdrawn" } else { "done" };
    q::close(&state.pool, item_id, &format!("{verb} by the agent: {text}"), false, By::Agent, now_ms()).await?;
    publish(state, q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?).await
}
