use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct EventView {
    pub id: i64,
    pub thread_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
    pub role: String,
    pub body: Value,
}
