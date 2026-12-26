use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RoadmapKind {
    Task,
    Question,
    Option,
    Script,
    Gate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RoadmapState {
    Done,
    Run,
    You,
    Ready,
    Lock,
    Skip,
    Gate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct RoadmapNode {
    pub id: String,
    pub item_id: std::option::Option<i64>,
    pub kind: RoadmapKind,
    pub text: String,
    pub state: RoadmapState,
    pub sub: std::option::Option<String>,
    /// The date (ms) of a gate and of the task behind it.
    pub at: std::option::Option<i64>,
    /// Ids of the nodes this one comes after.
    pub after: Vec<String>,
    pub topic_id: i64,
    pub thread_id: std::option::Option<i64>,
    pub event_id: std::option::Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct RoadmapChapter {
    pub topic_id: i64,
    pub name: String,
    pub done: u32,
    pub total: u32,
    pub nodes: Vec<RoadmapNode>,
    /// Open tasks with no link and no date.
    pub loose: Vec<RoadmapNode>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Roadmap {
    pub chapters: Vec<RoadmapChapter>,
}
