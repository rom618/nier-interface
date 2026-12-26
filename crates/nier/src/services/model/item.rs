use crate::services::model::task::TaskState;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Selected {
    pub choice: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SourceRef {
    pub file: String,
    pub line: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RunView {
    pub state: String,
    pub exit_code: Option<i64>,
    pub log_path: Option<String>,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClosedView {
    pub line: String,
    pub fail: bool,
    pub blocking: bool,
    pub log: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ItemResult {
    pub summary: String,
    pub name: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub created: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ItemView {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub short: String,
    pub topic_id: i64,
    pub thread_id: i64,
    pub blocking: bool,
    pub state: String,
    pub created: i64,
    pub choices: Vec<Choice>,
    pub allow_other: bool,
    pub cmd: Option<String>,
    pub name: Option<String>,
    pub what: Option<String>,
    pub sudo: bool,
    pub body: Option<String>,
    pub selected: Option<Selected>,
    pub source: Option<SourceRef>,
    pub run: Option<RunView>,
    pub run_note: Option<String>,
    pub closed: Option<ClosedView>,
    pub result: Option<ItemResult>,
    pub topic_closed: bool,
    pub questions: Option<serde_json::Value>,
    /// The assistant text Claude Code drew above an open question but has not yet written to its transcript; null for every other item.
    pub preface: Option<String>,
    pub tool: Option<ToolView>,
    /// A plain-words line for a permission (what the tool does); null when the tool has none.
    pub plain: Option<String>,
    /// The plan (markdown) of a plan approval; null for every other item.
    pub plan: Option<String>,
    pub similar: Option<SimilarTopic>,
    /// `soon` for a La Poste message La Poste delivered to a topic: the lanes migration puts it in Soon; null for every other item.
    pub lane: Option<String>,
    pub laposte: Option<super::laposte::LaposteView>,
    /// `person`: the person's to-do (Later, needs you); `agent`: a session's own to-do, shown with the topic's tasks.
    pub owner: String,
    /// `auto` for an item Nier made from a question or to-do left in a reply (the reply's event is `event_id`, the sentence is `body`), `task` for a task from a checklist; null otherwise.
    pub origin: Option<String>,
    pub event_id: Option<i64>,
    /// What an agent's own to-do waits for; null without a wait and for every other item.
    pub wait: Option<WaitView>,
    /// Ids of the items this one comes after.
    pub after: Vec<i64>,
    /// `todo` or `run` for a task (an agent's own to-do); null for other items. A closed item is done, whatever this says.
    pub task_state: Option<TaskState>,
    /// 0 to 5.
    pub progress: Option<u8>,
    pub task_note: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WaitView {
    pub not_before: Option<i64>,
    pub after_item: Option<i64>,
    pub due: bool,
    /// `due`, `from 2027-01-05 09:00`, `after #12` or both.
    pub text: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ToolView {
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SimilarTopic {
    pub topic_id: i64,
    pub name: String,
}

pub fn choice_label(choices: &[Choice], id: &str) -> String {
    choices.iter().find(|c| c.id == id).map(|c| c.label.clone()).unwrap_or_else(|| id.to_string())
}
