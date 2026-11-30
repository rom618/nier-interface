use crate::AppState;
use crate::error::ServiceResult;
use crate::services::dev;
use crate::services::items::ItemView;
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct RootTestIn {
    pub topic: String,
}

#[utoipa::path(post, path = "/api/dev/root-test", request_body = RootTestIn, responses((status = 200, body = ItemView), (status = 404)))]
pub async fn root_test(State(state): State<AppState>, Json(body): Json<RootTestIn>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(dev::root_test(&state, &body.topic).await?))
}
