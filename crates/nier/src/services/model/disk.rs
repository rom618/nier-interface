use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct DiskView {
    pub full: bool,
    pub low: bool,
    pub free_bytes: u64,
    pub path: String,
}
