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
}
