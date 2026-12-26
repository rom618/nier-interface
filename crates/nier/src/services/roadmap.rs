//! The road map: per topic, the tasks, what they wait for and the choices made on the way.

use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::{item_links as lq, item_wake as wq, now_ms, topics as tq};
use crate::error::{ServiceError, ServiceResult};
use crate::services::item_wait::is_over;
use crate::services::roadmap_fork::{Fork, fork_of};
use crate::services::tasks::PROGRESS_STEPS;
use crate::util::text::clip_chars;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub use crate::services::model::roadmap::{Roadmap, RoadmapChapter, RoadmapKind, RoadmapNode, RoadmapState};

pub const RECENT_MS: i64 = 7 * 24 * 3600 * 1000;
const SUB_MAX: usize = 80;

/// What the builder reads: the items that can be on a map and the topics they belong to.
#[derive(Default)]
pub struct Source {
    pub items: BTreeMap<i64, ItemRow>,
    pub topics: HashMap<i64, Topic>,
    pub forks: HashMap<i64, Fork>,
    pub dates: HashMap<i64, String>,
    pub now: i64,
}

#[derive(Clone, Debug)]
pub struct Topic {
    pub name: String,
    pub private: bool,
}

fn is_open(row: &ItemRow) -> bool {
    !is_over(row)
}

fn is_script(row: &ItemRow) -> bool {
    row.kind == "script"
}

impl Source {
    fn dated(&self, row: &ItemRow) -> Option<i64> {
        row.not_before.filter(|at| *at > self.now && row.is_task() && is_open(row))
    }

    /// Whether `from` comes after `target`, directly or not.
    fn comes_after(&self, from: i64, target: i64) -> bool {
        let mut seen = BTreeSet::new();
        let mut next = vec![from];
        while let Some(id) = next.pop() {
            for before in self.items.get(&id).map(ItemRow::after).unwrap_or_default() {
                if before == target {
                    return true;
                }
                if seen.insert(before) {
                    next.push(before);
                }
            }
        }
        false
    }

    /// The task a question hangs on: the one running when it was asked, unless that one waits for it.
    fn during(&self, row: &ItemRow) -> Option<i64> {
        row.during_item.filter(|task| self.items.contains_key(task) && !self.comes_after(*task, row.id))
    }

    fn hidden_from(&self, topic_id: i64, row: &ItemRow) -> bool {
        row.topic_id != Some(topic_id) && row.topic_id.and_then(|t| self.topics.get(&t)).is_none_or(|t| t.private)
    }
}

struct Chapter<'a> {
    source: &'a Source,
    topic_id: i64,
    shown: BTreeSet<i64>,
}

impl Chapter<'_> {
    fn own(&self, row: &ItemRow) -> bool {
        row.topic_id == Some(self.topic_id)
    }

    /// Adds what is linked to what is shown; an item of another topic is a leaf.
    fn spread(&mut self) {
        let mut next: Vec<i64> = self.shown.iter().copied().collect();
        let mut links: HashMap<i64, Vec<i64>> = HashMap::new();
        for row in self.source.items.values().filter(|r| self.own(r)) {
            for before in row.after().into_iter().chain(self.source.during(row)) {
                links.entry(before).or_default().push(row.id);
            }
        }
        while let Some(id) = next.pop() {
            let Some(row) = self.source.items.get(&id).filter(|r| self.own(r)) else { continue };
            let before = row.after().into_iter().chain(self.source.during(row));
            for other in before.chain(links.get(&id).cloned().unwrap_or_default()) {
                let visible = self.source.items.get(&other).is_some_and(|r| !self.source.hidden_from(self.topic_id, r));
                if visible && self.shown.insert(other) {
                    next.push(other);
                }
            }
        }
    }

    fn node_id(&self, row: &ItemRow) -> String {
        match () {
            () if row.is_task() => format!("task:{}", row.id),
            () if is_script(row) => format!("script:{}", row.id),
            () => format!("q:{}", row.id),
        }
    }

    /// The node what comes after `id` hangs on: the way taken of a fork, otherwise the item's own.
    fn anchor(&self, id: i64) -> Option<String> {
        let row = self.source.items.get(&id).filter(|_| self.shown.contains(&id))?;
        Some(match self.source.forks.get(&id) {
            Some(fork) => format!("opt:{id}:{}", fork.n),
            None => self.node_id(row),
        })
    }

    fn state_of(&self, row: &ItemRow) -> RoadmapState {
        if row.state == "dismissed" {
            return RoadmapState::Skip;
        }
        if is_over(row) {
            return RoadmapState::Done;
        }
        if !row.is_task() {
            return RoadmapState::You;
        }
        let waiting = row.after().iter().any(|id| self.source.items.get(id).is_some_and(is_open));
        match () {
            () if row.task_state.as_deref() == Some("run") => RoadmapState::Run,
            () if waiting || self.source.dated(row).is_some() => RoadmapState::Lock,
            () => RoadmapState::Ready,
        }
    }

    fn sub_of(&self, row: &ItemRow) -> Option<String> {
        if !self.own(row) {
            return row.topic_id.and_then(|t| self.source.topics.get(&t)).map(|t| t.name.clone());
        }
        if !row.is_task() {
            return None;
        }
        let running = row.task_state.as_deref() == Some("run") && is_open(row);
        match () {
            () if self.source.dated(row).is_some() => self.source.dates.get(&row.id).map(|d| format!("from {d}")),
            () if running && row.progress.is_some() => row.progress.map(|p| format!("{p}/{PROGRESS_STEPS}")),
            () => row.task_note.as_deref().map(|n| clip_chars(n, SUB_MAX)),
        }
    }

    fn node(&self, row: &ItemRow, after: Vec<String>) -> RoadmapNode {
        let kind = match () {
            () if row.is_task() => RoadmapKind::Task,
            () if is_script(row) => RoadmapKind::Script,
            () => RoadmapKind::Question,
        };
        RoadmapNode {
            id: self.node_id(row),
            item_id: Some(row.id),
            kind,
            text: row.short.clone(),
            state: self.state_of(row),
            sub: self.sub_of(row),
            at: self.source.dated(row),
            after,
            topic_id: row.topic_id.unwrap_or(self.topic_id),
            thread_id: row.thread_id,
            event_id: row.event_id,
        }
    }

    /// The nodes of one item: itself, preceded by its date gate, or followed by the ways of its fork.
    fn nodes_of(&self, row: &ItemRow) -> Vec<RoadmapNode> {
        let before = if self.own(row) { row.after().into_iter().chain(self.source.during(row)).collect() } else { Vec::new() };
        let after: Vec<String> = before.into_iter().filter_map(|id| self.anchor(id)).collect();
        let Some(at) = self.source.dated(row).filter(|_| self.own(row)) else {
            let node = self.node(row, after);
            let ways = self.source.forks.get(&row.id).map(|fork| ways(&node, fork));
            return std::iter::once(node).chain(ways.into_iter().flatten()).collect();
        };
        let mut gate = self.node(row, after);
        gate.id = format!("gate:{}", row.id);
        gate.kind = RoadmapKind::Gate;
        gate.state = RoadmapState::Gate;
        gate.text = self.source.dates.get(&row.id).cloned().unwrap_or_default();
        gate.sub = None;
        gate.at = Some(at);
        let task = self.node(row, vec![gate.id.clone()]);
        vec![gate, task]
    }
}

fn ways(question: &RoadmapNode, fork: &Fork) -> [RoadmapNode; 2] {
    let way = |tail: String, text: String, state: RoadmapState| RoadmapNode {
        id: format!("opt:{}:{tail}", question.item_id.unwrap_or_default()),
        kind: RoadmapKind::Option,
        text,
        state,
        sub: None,
        after: vec![question.id.clone()],
        ..question.clone()
    };
    [way(fork.n.to_string(), fork.chosen.clone(), RoadmapState::Done), way("others".into(), fork.others.join(", "), RoadmapState::Skip)]
}

/// One topic's chapter; a pure function of `source`.
pub fn chapter(source: &Source, topic_id: i64) -> RoadmapChapter {
    let mut c = Chapter { source, topic_id, shown: BTreeSet::new() };
    let mut linked: BTreeSet<i64> = BTreeSet::new();
    for row in source.items.values() {
        for before in row.after().into_iter().chain(source.during(row)) {
            linked.extend([row.id, before]);
        }
    }
    let mut loose = BTreeSet::new();
    for row in source.items.values().filter(|r| r.topic_id == Some(topic_id) && r.is_task()) {
        if is_open(row) {
            if linked.contains(&row.id) || source.dated(row).is_some() { c.shown.insert(row.id) } else { loose.insert(row.id) };
        } else if row.state == "closed" && row.updated >= source.now - RECENT_MS {
            c.shown.insert(row.id);
        }
    }
    c.spread();
    let nodes: Vec<RoadmapNode> = c.shown.iter().filter_map(|id| source.items.get(id)).flat_map(|row| c.nodes_of(row)).collect();
    let loose: Vec<RoadmapNode> = loose.iter().filter(|id| !c.shown.contains(id)).filter_map(|id| source.items.get(id)).map(|row| c.node(row, Vec::new())).collect();
    let tasks = || nodes.iter().chain(&loose).filter(|n| n.kind == RoadmapKind::Task && n.topic_id == topic_id && n.state != RoadmapState::Skip);
    let done = tasks().filter(|n| n.state == RoadmapState::Done).count() as u32;
    let total = tasks().count() as u32;
    let name = source.topics.get(&topic_id).map(|t| t.name.clone()).unwrap_or_default();
    RoadmapChapter { topic_id, name, done, total, nodes, loose }
}

async fn forks_of(state: &AppState, items: &BTreeMap<i64, ItemRow>) -> ServiceResult<HashMap<i64, Fork>> {
    let asked: Vec<&ItemRow> = items.values().filter(|r| r.state == "closed" && matches!(r.kind.as_str(), "question" | "decision")).collect();
    let mut out = HashMap::new();
    for row in asked {
        let pending = match row.pending_id {
            Some(id) => crate::db::pending::get(&state.pool, id).await?,
            None => None,
        };
        let json = |text: Option<&str>| text.and_then(|t| serde_json::from_str::<Value>(t).ok());
        let choices = json(row.choices_json.as_deref());
        let payload = json(pending.as_ref().map(|p| p.payload_json.as_str()));
        let answer = json(pending.as_ref().and_then(|p| p.answer_json.as_deref()));
        if let Some(fork) = fork_of(choices.as_ref(), row.choice.as_deref(), payload.as_ref(), answer.as_ref()) {
            out.insert(row.id, fork);
        }
    }
    Ok(out)
}

async fn load(state: &AppState, now: i64) -> ServiceResult<Source> {
    let items: BTreeMap<i64, ItemRow> = lq::on_maps(&state.pool, now - RECENT_MS).await?.into_iter().map(|r| (r.id, r)).collect();
    let mut topics = HashMap::new();
    for id in items.values().filter_map(|r| r.topic_id).collect::<BTreeSet<_>>() {
        if let Some(t) = tq::get_topic(&state.pool, id).await? {
            topics.insert(id, Topic { name: t.name, private: t.private });
        }
    }
    let mut dates = HashMap::new();
    for row in items.values() {
        if let Some(at) = row.not_before {
            dates.insert(row.id, wq::local_label(&state.pool, at).await?);
        }
    }
    let forks = forks_of(state, &items).await?;
    Ok(Source { items, topics, forks, dates, now })
}

pub async fn read(state: &AppState, topic: Option<i64>) -> ServiceResult<Roadmap> {
    let mut source = load(state, now_ms()).await?;
    let wanted: Vec<i64> = match topic {
        Some(id) => {
            let t = tq::get_topic(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
            source.topics.insert(id, Topic { name: t.name, private: t.private });
            vec![id]
        }
        None => tq::list_topics(&state.pool).await?.into_iter().filter(|t| t.state == "active" && !t.private).map(|t| t.id).collect(),
    };
    let chapters = wanted.into_iter().map(|id| chapter(&source, id)).filter(|c| topic.is_some() || !(c.nodes.is_empty() && c.loose.is_empty())).collect();
    Ok(Roadmap { chapters })
}
