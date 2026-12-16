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

pub struct Append {
    pub thread_id: i64,
    pub kind: &'static str,
    pub role: &'static str,
    pub body: Value,
    pub internal: bool,
    pub source_uuid: Option<String>,
    pub ts: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Person,
    App,
}
