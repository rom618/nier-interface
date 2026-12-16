use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::item::SimilarTopic;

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
