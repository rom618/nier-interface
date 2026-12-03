use crate::AppState;
use crate::services::auth::Person;
use crate::services::me::{self, MeView};
use axum::extract::State;
use axum::{Extension, Json};

#[utoipa::path(get, path = "/api/me", responses((status = 200, body = MeView)))]
pub async fn get(State(state): State<AppState>, Extension(person): Extension<Person>) -> Json<MeView> {
    Json(me::view(&state.config, &person, state.snapshot.as_of()))
}
