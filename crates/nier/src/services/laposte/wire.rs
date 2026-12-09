use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize)]
pub struct HelloResult {
    pub proto: u32,
    pub version: String,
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

#[derive(Clone, Debug, Deserialize)]
pub struct Candidate {
    pub conv: String,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct HaikuProposal {
    pub conv: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct QueueItem {
    pub mid: String,
    pub short: String,
    pub from: Sender,
    #[serde(rename = "type")]
    pub kind: String,
    pub created_at: i64,
    pub useful_until: i64,
    pub body: String,
    pub summary: Option<String>,
    pub attachments: Vec<Attachment>,
    pub candidates: Vec<Candidate>,
    pub haiku: Option<HaikuProposal>,
    #[serde(default)]
    pub transfert: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Queue {
    pub items: Vec<QueueItem>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Shown {
    pub header: String,
    pub track: Track,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Track {
    pub stage: String,
    #[serde(rename = "final")]
    pub final_: Option<String>,
    #[serde(default)]
    pub events: Vec<TrackEvent>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TrackEvent {
    pub code: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registered {
    pub conv_token: String,
    pub conv: String,
    pub delivery: String,
    pub mode_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Deliver {
    pub conv: String,
    pub mid: String,
    pub short: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Delivered {
    pub expired: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Req {
    pub req: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Recipient {
    pub display: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Sent {
    pub mid: String,
    pub short: String,
    pub to: Recipient,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Person {
    pub address: String,
    pub name: String,
    pub machines: Vec<String>,
    pub you: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Directory {
    pub people: Vec<Person>,
}
