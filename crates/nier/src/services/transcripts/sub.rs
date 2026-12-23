use super::{Analysis, Env, Found, Outcome, new_row, outcome_of_row};
use crate::AppState;
use crate::db::transcripts::{self as q, TranscriptRow};
use crate::error::ServiceResult;

fn sub_unchanged(r: &TranscriptRow, f: &Found, o: &Outcome, origin: &str, parent: Option<i64>, reopened: bool) -> bool {
    r.bytes == f.size
        && !reopened
        && r.state == o.state
        && r.cull_reason == o.cull
        && r.topic_id == o.topic_id
        && r.thread_id == o.thread_id
        && r.origin == origin
        && r.parent_id == parent.or(r.parent_id)
        && f.start_cwd.as_ref().is_none_or(|c| r.start_cwd.as_ref() == Some(c))
}

pub(super) async fn process_sub(state: &AppState, env: &Env, f: &Found, parent: Option<&Outcome>) -> ServiceResult<Option<Outcome>> {
    let existing = q::find(&state.pool, f.engine, &f.session_id, &f.agent_id).await?;
    let parent_row = match parent {
        Some(p) => p.clone(),
        None => match q::find(&state.pool, f.engine, &f.session_id, "").await? {
            Some(r) => outcome_of_row(&r),
            None => Outcome { state: "unsorted".into(), cull: None, topic_id: None, thread_id: None, row_id: None, cwd: f.start_cwd.clone(), sub_of_nier: false },
        },
    };
    let nier_parent = match parent_row.row_id {
        Some(id) => q::get(&state.pool, id).await?.is_some_and(|r| r.origin == "nier"),
        None => false,
    };
    let origin = if nier_parent || existing.as_ref().is_some_and(|r| r.origin == "nier") { "nier" } else { "terminal" };
    let reopened = existing.as_ref().is_some_and(|r| r.state == "private");
    let mut o = if parent_row.state == "unsorted" && parent_row.cwd.is_none() {
        Outcome { cwd: f.start_cwd.clone(), ..parent_row.clone() }
    } else {
        parent_row.clone()
    };
    o.row_id = existing.as_ref().map(|r| r.id);
    o.sub_of_nier = origin == "nier";
    if let Some(r) = &existing
        && sub_unchanged(r, f, &o, origin, parent_row.row_id, reopened)
    {
        if env.apply {
            env.defer_seen(r.id, &f.path.to_string_lossy(), f);
        }
        return Ok(Some(o));
    }
    if env.apply {
        let a = Analysis::default();
        let mut f2 = f.clone();
        f2.start_cwd = f.start_cwd.clone().or_else(|| existing.as_ref().and_then(|r| r.start_cwd.clone()));
        let mut row_new = new_row(&f2, &a, &o, origin, parent_row.row_id, env.now);
        if let Some(r) = &existing {
            row_new.user_msgs = r.user_msgs;
            row_new.first_user = None;
            row_new.title = r.title.clone();
        }
        let row = q::upsert(&state.pool, &row_new).await?;
        q::set_state(&state.pool, row.id, &o.state, o.cull.as_deref(), o.topic_id, o.thread_id).await?;
        if reopened {
            q::advance_offset(&state.pool, row.id, 0).await?;
        }
        o.row_id = Some(row.id);
    }
    Ok(Some(o))
}
