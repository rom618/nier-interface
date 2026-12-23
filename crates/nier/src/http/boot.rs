use crate::services::boot_status::{BootStatus, BootStep, HealthPhase};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use tower::ServiceExt;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct BootHealthOut {
    ok: bool,
    phase: HealthPhase,
    step: BootStep,
    since: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pending: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    io: Option<u64>,
    pid: u32,
    build: &'static str,
    api: u32,
    error: &'static str,
}

#[derive(Clone)]
pub struct Gate {
    boot: Arc<BootStatus>,
    full: Arc<OnceLock<Router>>,
}

impl Gate {
    pub fn new(boot: Arc<BootStatus>) -> Self {
        Self { boot, full: Arc::new(OnceLock::new()) }
    }

    pub fn open(&self, router: Router) {
        assert!(self.full.set(router).is_ok(), "the gate is opened once");
    }
}

pub fn gate(g: Gate) -> Router {
    Router::new().fallback(dispatch).with_state(g)
}

async fn dispatch(State(g): State<Gate>, req: Request) -> Response {
    match g.full.get() {
        Some(r) => r.clone().oneshot(req).await.into_response(),
        None => starting(&g.boot),
    }
}

fn starting(boot: &BootStatus) -> Response {
    let v = boot.view();
    let error = match v.step {
        BootStep::Backup | BootStep::Migrate => "the database is being updated",
        BootStep::Open | BootStep::Startup => "Nier is starting",
    };
    let out = BootHealthOut {
        ok: false,
        phase: HealthPhase::Migrating,
        step: v.step,
        since: v.since,
        done: v.done,
        total: v.total,
        pending: v.pending,
        io: v.io,
        pid: std::process::id(),
        build: crate::BUILD_ID,
        api: crate::API_VERSION,
        error,
    };
    (StatusCode::SERVICE_UNAVAILABLE, axum::Json(out)).into_response()
}
