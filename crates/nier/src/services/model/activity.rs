use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct ActivityTool {
    pub id: String,
    pub name: String,
    pub arg: String,
    pub res: String,
    pub out: Vec<String>,
    pub running: bool,
    pub background: bool,
}

/// Bytes of the transcript read since the worker was re-attached, out of the bytes it gained while Nier was away.
#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct CatchUpProgress {
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct ActivityView {
    pub thread_id: i64,
    pub running: bool,
    pub verb: String,
    pub started: i64,
    pub elapsed_ms: i64,
    pub tokens: i64,
    pub tools: Vec<ActivityTool>,
    pub queued: i64,
    pub catch_up: Option<CatchUpProgress>,
}
