use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WorkerMeta {
    pub model_id: String,
    pub model_name: String,
    pub effort: String,
    pub ctx_used: i64,
    pub ctx_size: i64,
    pub ctx_pct: f64,
    pub cache_warm: bool,
    pub cache_expires_at: Option<i64>,
    #[serde(default)]
    pub cache_until: Option<i64>,
    #[serde(default)]
    pub warm_until: Option<i64>,
    #[serde(default = "status_source")]
    pub source: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WorkerSnapshot {
    pub state: String,
    pub turn: bool,
    pub meta: WorkerMeta,
    pub hold: bool,
    pub bg: u32,
}

fn status_source() -> String {
    "status".into()
}
