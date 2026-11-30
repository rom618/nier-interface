use crate::AppState;
use crate::error::ServiceResult;
use crate::services::auth::Person;
use crate::services::pending::{self, AnswerIn, AnswerOut, PendingView};
use axum::extract::{Path, State};
use axum::{Extension, Json};

#[utoipa::path(get, path = "/api/pending", responses((status = 200, body = Vec<PendingView>), (status = 401)))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<Vec<PendingView>>> {
    Ok(Json(pending::list_open(&state).await?))
}

#[utoipa::path(post, path = "/api/pending/{id}/answer", params(("id" = i64, Path)), request_body = AnswerIn, responses((status = 200, body = AnswerOut), (status = 401, description = "no session"), (status = 403, description = "worker token"), (status = 404), (status = 409, description = "already answered")))]
pub async fn answer(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>, Json(body): Json<AnswerIn>) -> ServiceResult<Json<AnswerOut>> {
    Ok(Json(pending::answer(&state, id, body, &person.session).await?))
}
