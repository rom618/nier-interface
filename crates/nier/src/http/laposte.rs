use crate::AppState;
use crate::error::ServiceResult;
use crate::services::laposte::{self, SentView, StatusView, wire::Person};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct LaposteSendIn {
    pub to: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub body: String,
}

#[utoipa::path(get, path = "/api/laposte", responses((status = 200, body = StatusView, description = "off when NIER_LAPOSTE is not on; live while Nier sorts new La Poste messages (Chat cards, no popup)")))]
pub async fn status(State(state): State<AppState>) -> Json<StatusView> {
    Json(state.laposte.status())
}

#[utoipa::path(get, path = "/api/laposte/people", responses((status = 200, body = Vec<Person>, description = "La Poste's address book (directory)"), (status = 409, description = "La Poste is off or unreachable")))]
pub async fn people(State(state): State<AppState>) -> ServiceResult<Json<Vec<Person>>> {
    Ok(Json(laposte::people(&state).await?))
}

#[utoipa::path(post, path = "/api/topics/{id}/laposte", params(("id" = i64, Path)), request_body = LaposteSendIn, responses((status = 200, body = SentView, description = "sent from the topic's own La Poste address: answers come back to this topic"), (status = 400, description = "no recipient or text, a type other than question, info or action, or Chat"), (status = 404), (status = 409, description = "La Poste is off, unreachable or refused it")))]
pub async fn send(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<LaposteSendIn>) -> ServiceResult<Json<SentView>> {
    Ok(Json(laposte::send(&state, id, &body.to, &body.kind, &body.body).await?))
}
