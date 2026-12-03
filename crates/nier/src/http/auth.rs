use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::internal::TOKEN_HEADER;
use crate::services::auth::{self, SESSION_COOKIE};
use crate::services::bugs::{self, BugKind};
use axum::Json;
use axum::extract::{Query, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;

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
            if person.read_only && !matches!(*req.method(), Method::GET | Method::HEAD) {
                return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": "read-only", "hint": "this view is read-only"}))).into_response();
            }
            req.extensions_mut().insert(person);
            next.run(req).await
        }
        Ok(None) => ServiceError::Unauthorized.into_response(),
        Err(e) => e.into_response(),
    }
}
