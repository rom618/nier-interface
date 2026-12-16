use crate::AppState;
use crate::db::{topics as topics_q, transcripts as transcripts_q, workers as workers_q};
use crate::engine::claude_code::subagents::{self as sa, Step};
use crate::error::{ServiceError, ServiceResult};
use crate::services::stream::StreamMsg;
use crate::services::workers::BgShell;
use serde::Serialize;
use std::path::PathBuf;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct SubAgentView {
    pub id: String,
    pub thread_id: i64,
    #[serde(rename = "type")]
    pub agent_type: String,
    pub kind: String,
    pub desc: String,
    pub prompt: String,
    pub model: String,
    pub state: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub background: bool,
    pub now: String,
}

fn view(thread_id: i64, s: sa::SubAgentInfo) -> SubAgentView {
    SubAgentView { id: format!("{thread_id}-{}", s.agent_id), thread_id, agent_type: s.kind, kind: "agent".into(), desc: s.desc, prompt: s.prompt, model: s.model, state: s.state, started: s.started, ended: s.ended, tokens: s.tokens, input_tokens: s.input_tokens, output_tokens: s.output_tokens, cache_read_tokens: s.cache_read_tokens, cache_write_tokens: s.cache_write_tokens, background: s.background, now: s.now }
}

fn orphaned(mut v: SubAgentView, session_gone: bool) -> SubAgentView {
    if session_gone && v.state == "running" {
        v.state = "failed".into();
    }
    v
}

async fn thread_cwd(state: &AppState, thread_id: i64) -> ServiceResult<(PathBuf, bool)> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    Ok((PathBuf::from(topic.folder), state.engine.has(&thread.engine, "background")))
}

async fn known_dir(state: &AppState, session: &str) -> Option<PathBuf> {
    let row = transcripts_q::find(&state.pool, crate::engine::EngineKind::ClaudeCode.id(), session, "").await.ok().flatten()?;
    if row.path.is_empty() {
        return None;
    }
    Some(sa::dir_of_transcript(&PathBuf::from(row.path))).filter(|d| d.is_dir())
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<SubAgentView>> {
    let (cwd, background) = thread_cwd(state, thread_id).await?;
    let mut out = Vec::new();
    let sessions = if background { workers_q::sessions_for_thread(&state.pool, thread_id).await? } else { Vec::new() };
    let live = state.workers.get(thread_id).and_then(|r| r.status.lock().unwrap().session_id.clone());
    for session in sessions {
        let found = match known_dir(state, &session).await {
            Some(dir) => sa::list_in(&dir),
            None => sa::list(&state.config.claude_projects_dir, &cwd, &session),
        };
        let gone = live.as_deref() != Some(session.as_str());
        out.extend(found.into_iter().map(|s| orphaned(view(thread_id, s), gone)));
    }
    if let Some(running) = state.workers.get(thread_id) {
        let shells = running.status.lock().unwrap().bg_shells.clone();
        out.extend(shells.into_iter().map(|b| shell_view(thread_id, b)));
    }
    out.sort_by_key(|a| a.started);
    Ok(out)
}

fn shell_view(thread_id: i64, b: BgShell) -> SubAgentView {
    SubAgentView {
        id: format!("{thread_id}-sh-{}", b.id),
        thread_id,
        agent_type: "shell".into(),
        kind: "shell".into(),
        desc: b.command,
        prompt: String::new(),
        model: String::new(),
        state: if b.ended.is_some() { "done" } else { "running" }.into(),
        started: b.started,
        ended: b.ended,
        tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        background: true,
        now: String::new(),
    }
}

pub async fn publish(state: &AppState, thread_id: i64) {
    if let Ok(agents) = list(state, thread_id).await {
        state.bus.send(StreamMsg::Subagents { thread_id, agents });
    }
}

pub async fn transcript(state: &AppState, id: &str) -> ServiceResult<Vec<Step>> {
    let (thread, agent) = id.split_once('-').ok_or(ServiceError::NotFound)?;
    let thread_id: i64 = thread.parse().map_err(|_| ServiceError::NotFound)?;
    let (cwd, background) = thread_cwd(state, thread_id).await?;
    if !background {
        return Err(ServiceError::NotFound);
    }
    for session in workers_q::sessions_for_thread(&state.pool, thread_id).await? {
        let steps = match known_dir(state, &session).await {
            Some(dir) => sa::transcript_in(&dir, agent),
            None => sa::transcript(&state.config.claude_projects_dir, &cwd, &session, agent),
        };
        if let Some(steps) = steps {
            return Ok(steps);
        }
    }
    Err(ServiceError::NotFound)
}

pub fn spawn_watcher(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last: std::collections::HashMap<i64, Vec<SubAgentView>> = std::collections::HashMap::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            for running in state.workers.all() {
                let Ok(agents) = list(&state, running.thread_id).await else { continue };
                if last.get(&running.thread_id) != Some(&agents) {
                    last.insert(running.thread_id, agents.clone());
                    state.bus.send(StreamMsg::Subagents { thread_id: running.thread_id, agents });
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(state: &str) -> SubAgentView {
        SubAgentView { id: "1-a".into(), thread_id: 1, agent_type: "general-purpose".into(), kind: "agent".into(), desc: "Fix A".into(), prompt: String::new(), model: "sonnet".into(), state: state.into(), started: 0, ended: None, tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: true, now: String::new() }
    }

    #[test]
    fn a_running_agent_of_a_session_that_is_no_longer_live_is_failed() {
        assert_eq!(orphaned(agent("running"), true).state, "failed");
        assert_eq!(orphaned(agent("running"), false).state, "running");
        assert_eq!(orphaned(agent("done"), true).state, "done");
    }
}
