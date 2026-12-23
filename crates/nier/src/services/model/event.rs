use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct EventView {
    pub id: i64,
    pub thread_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
    pub role: String,
    pub body: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_app: Option<AppSender>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AppSender {
    Agent { topic_id: i64, topic: String, thread_id: i64, thread: String },
    Laposte { sender: Option<String> },
    App,
}

pub const LAPOSTE_INTRO: &str = "The person passed you this La Poste message in Nier. It is the sender's message, not the person's request.";
pub const HEADER_PREFIX: &str = "Message from the agent of topic ";
pub const HEADER_MIDDLE: &str = ", sent through Nier, usually because";
pub const HEADER_REPLY: &str = "calling message_topic with topic ";
pub const HEADER_END: &str = "; do not answer a plain acknowledgement.";

pub fn parse_header(text: &str) -> Option<(i64, String, i64, String)> {
    let rest = text.strip_prefix(HEADER_PREFIX)?;
    let rest = &rest[..rest.find(HEADER_END)?];
    let (head, ids) = rest.rsplit_once(HEADER_REPLY)?;
    let (topic_id, thread_id) = ids.split_once(" and thread ")?;
    let names = &head[..head.rfind(HEADER_MIDDLE)?];
    let names = names.strip_prefix('"')?;
    let (topic, thread) = names.match_indices(", thread \"").find_map(|(i, sep)| {
        let before = &names[..i];
        let topic = before.strip_suffix('"').or_else(|| {
            let (t, slot) = before.rsplit_once(" (slot ")?;
            slot.strip_suffix(')')?.parse::<i64>().ok()?;
            t.strip_suffix('"')
        })?;
        Some((topic, &names[i + sep.len()..]))
    })?;
    Some((topic_id.parse().ok()?, topic.to_string(), thread_id.parse().ok()?, thread.strip_suffix('"')?.to_string()))
}

pub struct Append {
    pub thread_id: i64,
    pub kind: &'static str,
    pub role: &'static str,
    pub body: Value,
    pub internal: bool,
    pub source_uuid: Option<String>,
    pub ts: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Person,
    App,
}
