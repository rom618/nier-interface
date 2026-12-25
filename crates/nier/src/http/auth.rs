use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::internal::TOKEN_HEADER;
use crate::services::auth::{self, SESSION_COOKIE};
use crate::services::bugs::{self, BugKind};
use crate::services::previews;
use crate::services::peer::{Peer, ProcPeer, Verdict};
use axum::Json;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use std::sync::Arc;

/// What holds the workers' terminals.
const TERMINALS: &str = if cfg!(windows) { "terminal host" } else { "tmux server" };

pub const CLIENT_HEADER: &str = "x-nier-client";
pub const GATE_HEADER: &str = "x-nier-gate";

#[derive(Deserialize)]
pub struct CodeQuery {
    pub code: String,
}

#[utoipa::path(get, path = "/auth/ciel", params(("code" = String, Query)), responses((status = 303, description = "sets the session cookie, redirects to /"), (status = 401, description = "bad code"), (status = 403, description = "user not allowed")))]
pub async fn ciel(State(state): State<AppState>, Query(q): Query<CodeQuery>, jar: CookieJar) -> ServiceResult<(CookieJar, Redirect)> {
    let token = auth::sign_in(&state, &q.code).await?;
    let cookie = Cookie::build((SESSION_COOKIE, token)).http_only(true).same_site(SameSite::Strict).path("/").max_age(time::Duration::days(30)).build();
    Ok((jar.add(cookie), Redirect::to("/")))
}

async fn refuse_agent(state: &AppState, peer: Option<Peer>, what: String) -> Option<Response> {
    let verdict = match peer {
        Some(peer) => peer.verdict(Arc::new(ProcPeer)).await,
        None => Verdict::Unknown("no connection info".into()),
    };
    match verdict {
        Verdict::NotAgent | Verdict::Remote => None,
        Verdict::Agent { pid, pane_comm } => {
            bugs::report(state, BugKind::ClientTokenFromAgent, None, &format!("pid {pid} ({pane_comm}) under Nier's {TERMINALS} reached {what}")).await;
            Some(ServiceError::Forbidden(format!("Nier's own key was sent by an agent's process (pid {pid}, {pane_comm} in Nier's agent sessions); agents use their own key: NIER_AGENT_KEY with the nier skill, or Nier's MCP tools; if a route is missing, ask the person")).into_response())
        }
        Verdict::Unknown(reason) => {
            bugs::report(state, BugKind::ClientTokenFromAgent, None, &format!("could not tell which process sent the key to {what}: {reason}")).await;
            Some(ServiceError::Forbidden(format!("Nier could not tell which process sent its key ({reason}); refused")).into_response())
        }
    }
}

pub async fn require_person(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    if req.headers().contains_key(TOKEN_HEADER) {
        bugs::report(&state, BugKind::AnswerFromWorker, None, &format!("a worker token reached {}", req.uri().path())).await;
        return ServiceError::Forbidden("workers cannot use this API".into()).into_response();
    }
    let client = req.headers().get(CLIENT_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
    let gate = req.headers().get(GATE_HEADER).and_then(|v| v.to_str().ok()).map(str::to_string);
    let jar = CookieJar::from_headers(req.headers());
    let cookie = jar.get(SESSION_COOKIE).map(|c| c.value().to_string());
    match auth::person_from_headers(&state, client.as_deref(), gate.as_deref(), cookie.as_deref()).await {
        Ok(Some(person)) => {
            if (person.session == "client" || person.session == auth::GATE_SESSION)
                && let Some(refused) = refuse_agent(&state, req.extensions().get::<ConnectInfo<Peer>>().map(|c| c.0.clone()), format!("{} {}", req.method(), req.uri().path())).await
            {
                return refused;
            }
            if person.read_only && !matches!(*req.method(), Method::GET | Method::HEAD) && !previews::is_mint_path(req.uri().path()) {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": "read-only", "hint": "this view is read-only"}))).into_response();
            }
            req.extensions_mut().insert(person);
            next.run(req).await
        }
        Ok(None) => ServiceError::Unauthorized.into_response(),
        Err(e) => e.into_response(),
    }
}
