use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::item::SimilarTopic;
use crate::AppState;

/// Haiku's suggested destination for a new message: a topic and maybe one of its threads, or a new topic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Advice {
    pub topic_id: Option<i64>,
    pub topic: Option<String>,
    pub thread_id: Option<i64>,
    pub thread: Option<String>,
    pub new_topic: Option<String>,
    pub reason: String,
    /// La Poste could not resume the old conversation: this is the topic that took its place, not Haiku's guess.
    #[serde(default)]
    pub resume: bool,
}

/// What a La Poste item holds (stored as its body): a new message to sort in Chat (`triage`), or one La Poste delivered to a topic (`topic`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LaposteView {
    pub mid: String,
    pub short: String,
    pub stage: String,
    pub from: Option<Sender>,
    pub header: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub body: String,
    pub summary: Option<String>,
    pub attachments: Vec<Attachment>,
    pub transfer: bool,
    pub useful_until: Option<i64>,
    pub suggested: Option<SimilarTopic>,
    #[serde(default)]
    pub advice: Option<Advice>,
    pub replies: Vec<String>,
    #[serde(default, skip_serializing)]
    pub full: Option<String>,
    #[serde(default)]
    pub expired: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Sender {
    pub person: String,
    pub device: String,
    pub machine: String,
    pub harness: Option<String>,
    pub conv_title: Option<String>,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    #[serde(flatten)]
    view: LaposteView,
    full: Option<String>,
}

pub fn parse_view(body: &str) -> Option<LaposteView> {
    let s: Stored = serde_json::from_str(body).ok()?;
    Some(LaposteView { full: s.full, ..s.view })
}

pub fn stored(v: &LaposteView) -> String {
    serde_json::to_string(&Stored { view: LaposteView { full: None, ..v.clone() }, full: v.full.clone() }).unwrap_or_default()
}

/// A topic was created, archived or unarchived: its La Poste address follows at once (the sweep catches any other change within a minute).
pub fn topics_changed(state: &AppState) {
    if state.config.laposte.is_some() {
        state.laposte.wake.notify_one();
    }
}
