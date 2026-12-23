use crate::AppState;
use crate::db::{now_ms, topics as topics_q, transcripts as transcripts_q, workers as workers_q};
use crate::engine::{EngineError, EngineEvent, EngineEventKind, Resume, WorkerHandle, WorkerSpec};
use crate::error::{ServiceError, ServiceResult};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

const QUESTION_MAX: usize = 4000;
pub const SIDE_PREFIX: &str = "nier-btw-";

pub fn side_prompt(nonce: &str, question: &str) -> String {
    format!("[side question {nonce}] {question}")
}

fn nonce() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("os randomness");
    hex::encode(b)
}

fn same_text(a: &str, b: &str) -> bool {
    let flat = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n").replace('\t', crate::engine::TAB).trim().to_string();
    flat(a) == flat(b)
}

pub async fn read_answer(rx: &mut mpsc::Receiver<EngineEvent>, prompt: &str) -> ServiceResult<String> {
    let mut asked = false;
    let mut answer: Vec<String> = Vec::new();
    while let Some(event) = rx.recv().await {
        match event.kind {
            EngineEventKind::UserText { text } if same_text(&text, prompt) => {
                asked = true;
                answer.clear();
            }
            EngineEventKind::AssistantText { text, .. } if asked && !text.trim().is_empty() => answer.push(text),
            EngineEventKind::TurnEnd if asked && !answer.is_empty() => return Ok(answer.join("\n\n")),
            _ => {}
        }
    }
    Err(ServiceError::Internal("side question failed: the fork stopped before answering".into()))
}

pub async fn ask(state: &AppState, thread_id: i64, question: &str) -> ServiceResult<String> {
    let question = question.trim();
    if question.is_empty() {
        return Err(ServiceError::BadRequest("question is empty".into()));
    }
    if question.chars().count() > QUESTION_MAX {
        return Err(ServiceError::BadRequest(format!("question is longer than {QUESTION_MAX} characters")));
    }
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    if !state.engine.has(&thread.engine, "fork") {
        return Err(ServiceError::Conflict(format!("{} has no side questions", thread.engine)));
    }
    let running = state.workers.get(thread_id).and_then(|r| r.read(|s| s.session_id.clone()));
    let session = match running {
        Some(s) => s,
        None => workers_q::sessions_for_thread(&state.pool, thread_id).await?.into_iter().next().ok_or_else(|| ServiceError::Conflict("no session yet".into()))?,
    };
    let prompt = side_prompt(&nonce(), question);
    let name = format!("{SIDE_PREFIX}{thread_id}-{}", now_ms());
    let spec = WorkerSpec {
        settings_dir: state.config.workers_dir.join(&name),
        name,
        cwd: PathBuf::from(&topic.folder),
        model: crate::services::worker_spec::effective_model(state, &thread).unwrap_or_default(),
        effort: None,
        perm_mode: crate::services::worker_spec::worker_mode(state, &topic, &thread.engine).0.to_string(),
        env: Vec::new(),
        bootstrap: Some(prompt.clone()),
        extra_dirs: Vec::new(),
        allow_rules: Vec::new(),
        resume: Some(Resume { session, fork: true }),
        ephemeral: true,
    };
    one_turn(state, spec, &prompt, &topic, &thread.engine, thread_id, Duration::from_millis(state.config.side_timeout_ms)).await
}

/// One turn of `model` through a throwaway Claude Code worker homed in Chat (no resume, nothing kept), at most `wait`.
pub async fn throwaway(state: &AppState, name: String, model: &str, env: Vec<(String, String)>, prompt: &str, wait: Duration) -> ServiceResult<String> {
    let (chat, thread) = crate::services::topics::chat(state).await?;
    let spec = WorkerSpec {
        settings_dir: state.config.workers_dir.join(&name),
        name,
        cwd: PathBuf::from(&chat.folder),
        model: model.into(),
        effort: None,
        perm_mode: crate::services::worker_spec::worker_mode(state, &chat, crate::engine::EngineKind::DEFAULT.id()).0.to_string(),
        env,
        bootstrap: Some(prompt.to_string()),
        extra_dirs: Vec::new(),
        allow_rules: Vec::new(),
        resume: None,
        ephemeral: true,
    };
    one_turn(state, spec, prompt, &chat, crate::engine::EngineKind::DEFAULT.id(), thread, wait).await
}

/// Runs a throwaway worker for one answer to `prompt` (its bootstrap), then stops it and removes its settings; its session is Nier's own, tied to `thread_id`.
pub async fn one_turn(state: &AppState, spec: WorkerSpec, prompt: &str, topic: &topics_q::TopicRow, engine: &str, thread_id: i64, timeout: Duration) -> ServiceResult<String> {
    let (name, settings_dir) = (spec.name.clone(), spec.settings_dir.clone());
    state.workers.hold_side(&name);
    let answer = run(state, spec, prompt, topic, engine, thread_id, timeout).await;
    state.workers.release_side(&name);
    if let Err(e) = std::fs::remove_dir_all(&settings_dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, dir = %settings_dir.display(), "side question settings not removed");
    }
    answer
}

async fn run(state: &AppState, spec: WorkerSpec, prompt: &str, topic: &topics_q::TopicRow, engine: &str, thread_id: i64, timeout: Duration) -> ServiceResult<String> {
    let began = std::time::Instant::now();
    let handle = state.engine.start(spec).await.map_err(|e| match e {
        EngineError::NotReady(secs) => ServiceError::Timeout(format!("the side question's Claude Code did not start within {secs} s (start phase, {} ms)", began.elapsed().as_millis())),
        e => ServiceError::Internal(format!("side question failed: {e}")),
    })?;
    let asked = std::time::Instant::now();
    let answer = tokio::time::timeout(timeout, answer_of(state, &handle, prompt, topic, engine, thread_id)).await;
    if let Err(e) = state.engine.stop(&handle).await {
        tracing::warn!(error = %e, "side question worker not stopped");
    }
    answer.unwrap_or_else(|_| Err(ServiceError::Timeout(format!("the side question took longer than {} seconds (answer phase, started in {} ms, waited {} ms)", timeout.as_secs(), (asked - began).as_millis(), asked.elapsed().as_millis()))))
}

async fn answer_of(state: &AppState, handle: &WorkerHandle, prompt: &str, topic: &topics_q::TopicRow, engine: &str, thread_id: i64) -> ServiceResult<String> {
    if let Some(session) = state.engine.session_id(handle).await {
        transcripts_q::upsert_nier(&state.pool, engine, &session, topic.id, thread_id, &topic.folder, now_ms()).await?;
    }
    let mut rx = state.engine.events(handle).await.map_err(|e| ServiceError::Internal(format!("side question failed: {e}")))?;
    read_answer(&mut rx, prompt).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: EngineEventKind) -> EngineEvent {
        EngineEvent::new(None, kind)
    }

    fn said(text: &str) -> EngineEventKind {
        EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: None }
    }

    #[test]
    fn a_question_read_back_with_tabs_or_carriage_returns_is_the_same_question() {
        assert!(same_text("a\r\nb\tc \n", "a\nb    c"));
        assert!(!same_text("a\nb", "a\nc"));
    }

    #[tokio::test]
    async fn the_answer_is_what_follows_the_question_up_to_the_turn_end() {
        let (tx, mut rx) = mpsc::channel(32);
        let prompt = side_prompt("ab12", "cat?");
        for kind in [
            EngineEventKind::UserText { text: "my cat is Miso".into() },
            said("noted"),
            EngineEventKind::TurnEnd,
            EngineEventKind::UserText { text: prompt.clone() },
            said("Miso."),
            said("  "),
            EngineEventKind::TurnEnd,
            said("later"),
        ] {
            tx.send(ev(kind)).await.unwrap();
        }
        assert_eq!(read_answer(&mut rx, &prompt).await.unwrap(), "Miso.");
        drop(tx);
        let (tx, mut rx) = mpsc::channel(4);
        tx.send(ev(EngineEventKind::UserText { text: prompt.clone() })).await.unwrap();
        drop(tx);
        assert!(read_answer(&mut rx, &prompt).await.is_err());
    }
}
