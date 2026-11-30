use crate::AppState;
use crate::db::workers::WorkerRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{self, Append};
use crate::services::pending;
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};

pub struct Verb {
    pub name: &'static str,
    pub blocking: bool,
}

pub const REGISTRY: &[Verb] = &[
    Verb { name: "propose-topic", blocking: false },
    Verb { name: "propose-split", blocking: false },
    Verb { name: "propose-thread", blocking: false },
    Verb { name: "propose-merge", blocking: false },
    Verb { name: "propose-kind", blocking: false },
    Verb { name: "done", blocking: false },
    Verb { name: "paused", blocking: false },
    Verb { name: "question", blocking: true },
    Verb { name: "approve", blocking: true },
    Verb { name: "run-script", blocking: true },
    Verb { name: "check-this", blocking: false },
    Verb { name: "todo-for-you", blocking: false },
    Verb { name: "review", blocking: false },
    Verb { name: "status", blocking: false },
    Verb { name: "blocked", blocking: true },
    Verb { name: "delivered", blocking: false },
    Verb { name: "decided", blocking: false },
    Verb { name: "costly", blocking: false },
    Verb { name: "problem", blocking: false },
];

pub fn lookup(verb: &str) -> Option<&'static Verb> {
    REGISTRY.iter().find(|v| v.name == verb)
}

pub async fn press(state: &AppState, worker: &WorkerRow, verb: &str, text: &str, data: Option<Value>) -> ServiceResult<Value> {
    let Some(known) = lookup(verb) else {
        bugs::report(state, BugKind::ButtonUnknown, Some(verb), &format!("worker {} pressed unknown button {verb}", worker.id)).await;
        return Err(ServiceError::BadRequest(format!("unknown verb {verb}")));
    };
    let choices = pending::normalize_choices(data.as_ref());
    let allow_other = data.as_ref().and_then(|d| d.get("allow_other")).and_then(Value::as_bool).unwrap_or(true);
    let body = json!({"verb": verb, "text": text, "data": data, "blocking": known.blocking, "choices": choices, "allow_other": allow_other});
    conversation::append(state, Append { thread_id: worker.thread_id, kind: "button", role: "assistant", body: body.clone(), internal: false, source_uuid: None, ts: None }).await?;
    state.bus.send(StreamMsg::Button { thread_id: worker.thread_id, verb: verb.to_string(), text: text.to_string() });
    if verb == "question" {
        let id = pending::open(state, worker.thread_id, Some(worker.id), "question", &body).await?;
        return Ok(json!({"shown": true, "pending_id": id}));
    }
    Ok(json!({"shown": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_knows_stage_one_and_two_verbs() {
        for v in ["status", "done", "question", "blocked", "propose-topic", "problem"] {
            assert!(lookup(v).is_some(), "{v}");
        }
        assert!(lookup("nonsense").is_none());
        assert!(lookup("question").unwrap().blocking);
        assert!(!lookup("status").unwrap().blocking);
    }

    #[test]
    fn registry_names_are_unique() {
        let mut names: Vec<_> = REGISTRY.iter().map(|v| v.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), REGISTRY.len());
    }
}
