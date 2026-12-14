use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    Timeout(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Ambiguous(String, Vec<String>),
    #[error("database error: {0}")]
    Db(crate::db::DbError),
    #[error("the disk is too slow right now: Nier could not save within 30 s; your message is kept, retry in a minute")]
    DiskSlow,
    #[error("{0}")]
    DiskFull(String),
    #[error("{0}")]
    Internal(String),
}

impl From<crate::db::DbError> for ServiceError {
    fn from(e: crate::db::DbError) -> Self {
        match e.as_database_error().and_then(|d| d.code()).as_deref() {
            Some("5") => ServiceError::DiskSlow,
            Some("13") => ServiceError::DiskFull("disk full: the database cannot grow; free space, Nier resumes by itself".into()),
            _ => ServiceError::Db(e),
        }
    }
}

pub type ServiceResult<T> = Result<T, ServiceError>;

impl ServiceError {
    pub fn status(&self) -> StatusCode {
        match self {
            ServiceError::NotFound => StatusCode::NOT_FOUND,
            ServiceError::Conflict(_) | ServiceError::Ambiguous(..) => StatusCode::CONFLICT,
            ServiceError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ServiceError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            ServiceError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            ServiceError::Unauthorized => StatusCode::UNAUTHORIZED,
            ServiceError::Forbidden(_) => StatusCode::FORBIDDEN,
            ServiceError::DiskSlow => StatusCode::SERVICE_UNAVAILABLE,
            ServiceError::DiskFull(_) => StatusCode::INSUFFICIENT_STORAGE,
            ServiceError::Db(_) | ServiceError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            ServiceError::NotFound => "check the id or name with the list route; never guess an id",
            ServiceError::Conflict(_) => "stop and read the error; the state changed or a name clashes, do not retry blindly",
            ServiceError::BadRequest(_) => "fix the input; GET /api/agent describes every route",
            ServiceError::Timeout(_) => "the engine took too long; ask again or shorten the question",
            ServiceError::Unauthorized => "send Authorization: Bearer <key>; the key is in ~/.config/nier/agent-key",
            ServiceError::TooLarge(_) => "the input is over the size limit; send less",
            ServiceError::Forbidden(_) => "refused on purpose: needs rom's consent (read-only key, or an item kind that is rom's); do not work around it",
            ServiceError::Ambiguous(..) => "repeat the call with the id of one candidate",
            ServiceError::DiskSlow => "disk stalled; retry later, not in a loop",
            ServiceError::DiskFull(_) => "the disk is full: free space, do not retry in a loop",
            ServiceError::Db(_) | ServiceError::Internal(_) => "server fault, reported; do not retry in a loop",
        }
    }

    fn candidates(&self) -> Option<&Vec<String>> {
        match self {
            ServiceError::Ambiguous(_, c) => Some(c),
            _ => None,
        }
    }
}

impl IntoResponse for ServiceError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = %self, "request failed");
        }
        let mut body = serde_json::json!({"error": self.to_string()});
        if let Some(c) = self.candidates() {
            body["candidates"] = serde_json::json!(c);
        }
        (status, Json(body)).into_response()
    }
}

#[derive(Debug)]
pub struct AgentError(pub ServiceError);

impl From<ServiceError> for AgentError {
    fn from(e: ServiceError) -> Self {
        AgentError(e)
    }
}

impl From<crate::db::DbError> for AgentError {
    fn from(e: crate::db::DbError) -> Self {
        AgentError(ServiceError::from(e))
    }
}

impl IntoResponse for AgentError {
    fn into_response(self) -> Response {
        let status = self.0.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!(error = %self.0, "agent request failed");
        }
        let error = if status == StatusCode::INTERNAL_SERVER_ERROR { "internal error".to_string() } else { self.0.to_string() };
        let mut body = serde_json::json!({"error": error, "hint": self.0.hint()});
        if let Some(c) = self.0.candidates() {
            body["candidates"] = serde_json::json!(c);
        }
        (status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_hints() {
        assert_eq!(ServiceError::Ambiguous("x".into(), vec![]).status(), StatusCode::CONFLICT);
        assert_eq!(ServiceError::Forbidden("x".into()).status(), StatusCode::FORBIDDEN);
        assert!(ServiceError::Forbidden("x".into()).hint().contains("consent"));
    }

    #[tokio::test]
    async fn agent_errors_carry_error_hint_and_candidates() {
        use http_body_util::BodyExt;
        let res = AgentError(ServiceError::Ambiguous("many".into(), vec!["1 a".into(), "2 b".into()])).into_response();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["error"], "many");
        assert!(v["hint"].as_str().unwrap().contains("candidate"));
        assert_eq!(v["candidates"][1], "2 b");
    }
}
