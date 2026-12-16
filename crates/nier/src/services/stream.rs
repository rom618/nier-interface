use crate::services::model::event::EventView;
use serde::Serialize;
use tokio::sync::broadcast;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamMsg {
    Event { thread_id: i64, event: EventView },
    Worker { thread_id: i64, state: String },
    Pending { pending_id: i64, thread_id: i64, kind: String, open: bool },
    Button { thread_id: i64, verb: String, text: String },
    Item(crate::services::model::item::ItemView),
    Subagents { thread_id: i64, agents: Vec<crate::services::model::subagent::SubAgentView> },
    Activity(crate::services::model::activity::ActivityView),
    Slots { slots: Vec<Option<i64>>, pinned: Vec<bool> },
    Delivery { thread_id: i64, event_id: i64, state: String, error: Option<String> },
    WorkerMeta { thread_id: i64, meta: crate::services::model::worker::WorkerMeta },
    Held { thread_id: i64, items: Vec<crate::db::held::HeldRow> },
    Tasks { thread_id: i64, tasks: Vec<crate::services::model::task::TaskLine> },
    Snapshot { as_of: i64 },
    Topics,
    Disk { full: bool, low: bool, free_bytes: u64, path: String },
    Hello { build: String, api: u32, disk: crate::services::model::disk::DiskView },
}

impl StreamMsg {
    pub fn name(&self) -> &'static str {
        match self {
            StreamMsg::Event { .. } => "event",
            StreamMsg::Worker { .. } => "worker",
            StreamMsg::Pending { .. } => "pending",
            StreamMsg::Button { .. } => "button",
            StreamMsg::Item(_) => "item",
            StreamMsg::Slots { .. } => "slots",
            StreamMsg::Activity(_) => "activity",
            StreamMsg::Subagents { .. } => "subagents",
            StreamMsg::Delivery { .. } => "delivery",
            StreamMsg::Tasks { .. } => "tasks",
            StreamMsg::Held { .. } => "held",
            StreamMsg::WorkerMeta { .. } => "worker_meta",
            StreamMsg::Snapshot { .. } => "snapshot",
            StreamMsg::Topics => "topics",
            StreamMsg::Disk { .. } => "disk",
            StreamMsg::Hello { .. } => "hello",
        }
    }
}

#[derive(Clone)]
pub struct Bus {
    tx: broadcast::Sender<StreamMsg>,
}

impl Default for Bus {
    fn default() -> Self {
        Self { tx: broadcast::channel(1024).0 }
    }
}

impl Bus {
    pub fn send(&self, msg: StreamMsg) {
        let _ = self.tx.send(msg);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StreamMsg> {
        self.tx.subscribe()
    }
}
