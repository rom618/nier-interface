use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Todo,
    Run,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct TaskLine {
    pub id: String,
    pub text: String,
    pub state: TaskState,
    pub progress: Option<u8>,
    pub note: Option<String>,
}
