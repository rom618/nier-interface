use serde::Serialize;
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
    pub effort: String,
    pub parent: Option<String>,
    pub depth: i64,
    pub state: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub active_ms: i64,
    pub active_until: Option<i64>,
    pub last_active: i64,
    pub turns: i64,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub background: bool,
    pub now: String,
}
