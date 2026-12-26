use crate::AppState;
use crate::error::ServiceResult;

pub use crate::services::model::roadmap::{Roadmap, RoadmapChapter, RoadmapKind, RoadmapNode, RoadmapState};

pub async fn read(_state: &AppState, _topic: Option<i64>) -> ServiceResult<Roadmap> {
    Ok(Roadmap::default())
}
