use crate::AppState;
use crate::db::agent::{self as aq, AppliedRow};
use crate::db::now_ms;
use crate::db::sort::{self as sq, EventSnap, ThreadSnap};
use crate::db::topics::{self as tq, TopicRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::stream::StreamMsg;
use crate::services::{topic_files, topics, workers};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use utoipa::ToSchema;

pub const MOVE_FOLDER_DIRS: [&str; 3] = [topic_files::IN, topic_files::OUT, topic_files::PENDING];
pub const MOVE_SCRATCH_DIRS: [&str; 2] = [topic_files::WORK, topic_files::OUT];
pub const MAX_APPLIED_LIST: i64 = 500;

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Rename(String),
    Kind(String),
    Archive,
    Unarchive,
    ThreadOf { area: i64, thread_name: Option<String> },
    MergeInto(i64),
    MoveThread { thread_id: i64, to_topic: i64 },
    RenameThread { thread_id: i64, title: String },
    ArchiveThread { thread_id: i64, archived: bool },
}

impl Change {
    pub fn action(&self) -> &'static str {
        match self {
            Change::Rename(_) => "rename",
            Change::Kind(_) => "kind",
            Change::Archive => "archive",
            Change::Unarchive => "unarchive",
            Change::ThreadOf { .. } => "thread_of",
            Change::MergeInto(_) => "merge_into",
            Change::MoveThread { .. } => "move_thread",
            Change::RenameThread { .. } => "rename_thread",
            Change::ArchiveThread { archived: true, .. } => "archive_thread",
            Change::ArchiveThread { archived: false, .. } => "unarchive_thread",
        }
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ChangeOut {
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    pub action: String,
    pub topic_id: Option<i64>,
    pub summary: String,
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transcript_ids: Vec<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UndoOut {
    pub applied_id: i64,
    pub dry_run: bool,
    pub undone: bool,
    pub changes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AppliedView {
    pub id: i64,
    pub proposal_id: Option<i64>,
    pub action: String,
    pub topic_id: Option<i64>,
    pub topic: Option<String>,
    pub target: Option<String>,
    pub actor: String,
    pub applied: i64,
    pub undone: Option<i64>,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FileMove {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Before {
    topic_name: String,
    topic_kind: String,
    topic_state: String,
    threads: Vec<ThreadSnap>,
    items: Vec<i64>,
    events: Vec<EventSnap>,
    into_topic: Option<i64>,
    into_thread: Option<i64>,
    files: Vec<FileMove>,
    thread_title: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct After {
    summary: String,
    touched: Vec<i64>,
    name: Option<String>,
    kind: Option<String>,
}

pub(crate) fn busy(state: &AppState, thread_id: i64) -> bool {
    state.workers.get(thread_id).is_some_and(|r| {
        let s = r.status.lock().unwrap();
        s.working || !s.open_tools.is_empty() || s.stopping
    })
}

async fn ensure_idle(state: &AppState, topic_id: i64) -> ServiceResult<()> {
    let threads = tq::threads_of_topic(&state.pool, topic_id).await?;
    if threads.iter().any(|t| busy(state, t.id)) {
        return Err(ServiceError::Conflict("a worker of that topic is busy; try again when it is idle".into()));
    }
    Ok(())
}

pub async fn quiesce(state: &AppState, topic_id: i64) -> ServiceResult<Vec<i64>> {
    ensure_idle(state, topic_id).await?;
    let threads = tq::threads_of_topic(&state.pool, topic_id).await?;
    for t in &threads {
        workers::stop_thread(state, t.id).await.map_err(|e| workers::not_stopped("a worker of that topic", e))?;
    }
    Ok(threads.iter().map(|t| t.id).collect())
}

pub fn plan_file_moves(src: &topic_files::Areas, dst: &topic_files::Areas, source_id: i64) -> ServiceResult<Vec<FileMove>> {
    let mut out = Vec::new();
    if src.folder == dst.folder && src.scratch == dst.scratch {
        return Ok(out);
    }
    let groups: [(&Path, &Path, &[&str]); 2] = [(&src.folder, &dst.folder, &MOVE_FOLDER_DIRS), (&src.scratch, &dst.scratch, &MOVE_SCRATCH_DIRS)];
    for (sbase, dbase, dirs) in groups {
        for dir in dirs {
            let sdir = sbase.join(dir);
            if !std::fs::symlink_metadata(&sdir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&sdir) else { continue };
            let mut names: Vec<std::ffi::OsString> = rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
            names.sort();
            let target_dir = dbase.join(dir).join(format!("from-{source_id}"));
            for name in names {
                let to = target_dir.join(&name);
                if std::fs::symlink_metadata(&to).is_ok() {
                    return Err(ServiceError::Conflict(format!("{dir}/from-{source_id}/ already holds an entry with the same name in the target folder")));
                }
                out.push(FileMove { from: sdir.join(&name).to_string_lossy().into_owned(), to: to.to_string_lossy().into_owned() });
            }
        }
    }
    Ok(out)
}

fn file_plan_lines(src: &topic_files::Areas, moves: &[FileMove], source_id: i64) -> Vec<String> {
    let mut lines = Vec::new();
    for (base, dirs, label) in [(&src.folder, &MOVE_FOLDER_DIRS[..], ""), (&src.scratch, &MOVE_SCRATCH_DIRS[..], "scratch ")] {
        for dir in dirs {
            let sdir = base.join(dir);
            let n = moves.iter().filter(|m| Path::new(&m.from).parent().is_some_and(|p| p == sdir)).count();
            if n > 0 {
                lines.push(format!("move {n} entries of {label}{dir}/ into the target's {label}{dir}/from-{source_id}/"));
            }
        }
    }
    lines
}

fn do_moves(moves: &[FileMove]) -> ServiceResult<()> {
    let mut done: Vec<&FileMove> = Vec::new();
    for m in moves {
        let step = (|| -> std::io::Result<()> {
            if let Some(parent) = Path::new(&m.to).parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&m.from, &m.to)
        })();
        if let Err(e) = step {
            for d in done.iter().rev() {
                let _ = std::fs::rename(&d.to, &d.from);
            }
            return Err(ServiceError::Internal(format!("moving files failed: {e}")));
        }
        done.push(m);
    }
    Ok(())
}

pub fn trash_tmp(scratch: &Path, now: i64) -> ServiceResult<Vec<FileMove>> {
    let tmp = scratch.join(topic_files::TMP);
    if !std::fs::symlink_metadata(&tmp).is_ok_and(|m| m.is_dir()) {
        return Ok(Vec::new());
    }
    let rd = std::fs::read_dir(&tmp).map_err(|e| ServiceError::Internal(format!("reading tmp/ failed: {e}")))?;
    let mut names: Vec<std::ffi::OsString> = rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    names.sort();
    let dest = scratch.join(topic_files::TRASH).join(format!("tmp-{now}"));
    let moves: Vec<FileMove> = names.iter().map(|n| FileMove { from: tmp.join(n).to_string_lossy().into_owned(), to: dest.join(n).to_string_lossy().into_owned() }).collect();
    do_moves(&moves)?;
    Ok(moves)
}

pub fn revert_moves(moves: &[FileMove]) {
    for m in moves.iter().rev() {
        let _ = std::fs::rename(&m.to, &m.from);
    }
}

fn check_moves_back(moves: &[FileMove]) -> ServiceResult<Vec<&FileMove>> {
    let mut todo = Vec::new();
    for m in moves {
        let to_here = std::fs::symlink_metadata(&m.to).is_ok();
        let from_here = std::fs::symlink_metadata(&m.from).is_ok();
        match (to_here, from_here) {
            (true, false) => todo.push(m),
            (false, true) => {}
            (true, true) => return Err(ServiceError::Conflict("a moved entry exists in both places; resolve it by hand before undoing".into())),
            (false, false) => return Err(ServiceError::Conflict("a moved entry is missing; undo refused".into())),
        }
    }
    Ok(todo)
}

fn move_back(todo: &[&FileMove]) -> ServiceResult<()> {
    let mut parents = HashSet::new();
    for m in todo {
        if let Some(parent) = Path::new(&m.from).parent() {
            std::fs::create_dir_all(parent).map_err(|e| ServiceError::Internal(format!("moving files back failed: {e}")))?;
        }
        std::fs::rename(&m.to, &m.from).map_err(|e| ServiceError::Internal(format!("moving files back failed: {e}")))?;
        if let Some(p) = Path::new(&m.to).parent() {
            parents.insert(p.to_path_buf());
        }
    }
    for p in parents {
        let _ = std::fs::remove_dir(p);
    }
    Ok(())
}

fn out(topic: &TopicRow, change: &Change, dry_run: bool, id: Option<i64>, changed: bool, summary: String, plan: Vec<String>) -> ChangeOut {
    let hint = match (dry_run, id) {
        (true, _) if changed => Some("nothing changed yet; send dry_run false to apply".to_string()),
        (false, Some(id)) => Some(format!("undo with POST /api/agent/undo/{id} (dry_run false to apply)")),
        _ => None,
    };
    ChangeOut { id, dry_run, changed, action: change.action().into(), topic_id: Some(topic.id), summary, plan, hint, transcript_ids: Vec::new() }
}

#[allow(clippy::too_many_arguments)]
async fn record(state: &AppState, topic: &TopicRow, change: &Change, target: Option<&str>, before: &Before, after: &After, actor: &str, proposal_id: Option<i64>) -> ServiceResult<i64> {
    let before_json = serde_json::to_string(before).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = serde_json::to_string(after).map_err(|e| ServiceError::Internal(e.to_string()))?;
    Ok(aq::insert_applied(&state.pool, proposal_id, change.action(), Some(topic.id), target, &before_json, &after_json, actor, now_ms()).await?)
}

#[allow(clippy::too_many_arguments)]
pub async fn record_external<B: Serialize>(state: &AppState, topic_id: Option<i64>, action: &str, target: Option<&str>, before: &B, summary: &str, touched: Vec<i64>, actor: &str, proposal_id: Option<i64>) -> ServiceResult<i64> {
    let before_json = serde_json::to_string(before).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after = After { summary: summary.into(), touched, name: None, kind: None };
    let after_json = serde_json::to_string(&after).map_err(|e| ServiceError::Internal(e.to_string()))?;
    Ok(aq::insert_applied(&state.pool, proposal_id, action, topic_id, target, &before_json, &after_json, actor, now_ms()).await?)
}

fn base_before(topic: &TopicRow) -> Before {
    Before { topic_name: topic.name.clone(), topic_kind: topic.kind.clone(), topic_state: topic.state.clone(), ..Default::default() }
}

pub async fn apply(state: &AppState, topic_id: i64, change: Change, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let out = match change.clone() {
        Change::Rename(name) => rename(state, &topic, &change, &name, actor, proposal_id, dry_run).await,
        Change::Kind(kind) => set_kind(state, &topic, &change, &kind, actor, proposal_id, dry_run).await,
        Change::RenameThread { thread_id, title } => rename_thread(state, &topic, &change, thread_id, &title, actor, proposal_id, dry_run).await,
        Change::ArchiveThread { thread_id, archived } => archive_thread(state, &topic, &change, thread_id, archived, actor, proposal_id, dry_run).await,
        Change::Archive => archive(state, &topic, &change, true, actor, proposal_id, dry_run).await,
        Change::Unarchive => archive(state, &topic, &change, false, actor, proposal_id, dry_run).await,
        Change::ThreadOf { area, thread_name } => thread_of(state, &topic, &change, area, thread_name.as_deref(), actor, proposal_id, dry_run).await,
        Change::MergeInto(into) => merge_into(state, &topic, &change, into, actor, proposal_id, dry_run).await,
        Change::MoveThread { thread_id, to_topic } => move_thread(state, &topic, &change, thread_id, to_topic, actor, proposal_id, dry_run).await,
    }?;
    if !dry_run && out.changed {
        state.bus.send(StreamMsg::Topics);
    }
    Ok(out)
}

async fn rename(state: &AppState, topic: &TopicRow, change: &Change, name: &str, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let new = topics::valid_name(name)?;
    if new == topic.name {
        return Ok(out(topic, change, dry_run, None, false, format!("name is already {new}"), vec![]));
    }
    if tq::get_topic_by_name(&state.pool, &new).await?.is_some() {
        return Err(ServiceError::Conflict("a topic with that name exists".into()));
    }
    let summary = format!("renamed to {new}");
    let plan = vec![format!("rename {} to {new}", topic.name), "the folder keeps its path".into()];
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    tq::rename(&state.pool, topic.id, &new, now_ms()).await?;
    let after = After { summary: summary.clone(), touched: vec![topic.id], name: Some(new.clone()), kind: None };
    let id = record(state, topic, change, Some(&new), &base_before(topic), &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

async fn set_kind(state: &AppState, topic: &TopicRow, change: &Change, kind: &str, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    if !matches!(kind, "area" | "task") {
        return Err(ServiceError::BadRequest("kind must be area or task".into()));
    }
    if topic.kind == "general" {
        return Err(ServiceError::BadRequest("the general topic keeps its kind".into()));
    }
    if topic.kind == kind {
        return Ok(out(topic, change, dry_run, None, false, format!("kind is already {kind}"), vec![]));
    }
    let summary = format!("kind set to {kind}");
    let plan = vec![format!("change kind from {} to {kind}", topic.kind)];
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    tq::set_kind(&state.pool, topic.id, kind, now_ms()).await?;
    let after = After { summary: summary.clone(), touched: vec![topic.id], name: None, kind: Some(kind.into()) };
    let id = record(state, topic, change, Some(kind), &base_before(topic), &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

async fn archive(state: &AppState, topic: &TopicRow, change: &Change, archived: bool, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let is_archived = topic.state == "archived";
    if is_archived == archived {
        let word = if archived { "archived" } else { "not archived" };
        return Ok(out(topic, change, dry_run, None, false, format!("topic is already {word}"), vec![]));
    }
    let summary = if archived { "archived" } else { "unarchived" }.to_string();
    let plan = if archived { vec!["archive the topic, stop its workers, release its slot".to_string(), "move the entries of scratch tmp/ to scratch trash/".to_string()] } else { vec!["make the topic active again".to_string()] };
    if archived {
        ensure_idle(state, topic.id).await?;
    }
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    if archived {
        quiesce(state, topic.id).await?;
    }
    let trashed = topics::change_archived(state, topic.id, archived).await?;
    let before = Before { files: trashed, ..base_before(topic) };
    let after = After { summary: summary.clone(), touched: vec![topic.id], name: None, kind: None };
    let id = record(state, topic, change, None, &before, &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

#[allow(clippy::too_many_arguments)]
async fn thread_of(state: &AppState, topic: &TopicRow, change: &Change, area_id: i64, thread_name: Option<&str>, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let area = tq::get_topic(&state.pool, area_id).await?.ok_or(ServiceError::NotFound)?;
    if area.id == topic.id || area.kind != "area" {
        return Err(ServiceError::BadRequest("the target must be another topic of kind area; accept its area proposal first".into()));
    }
    let thread_name = thread_name.map(topics::valid_name).transpose()?;
    if let Some(name) = &thread_name
        && tq::threads_of_topic(&state.pool, area.id).await?.iter().any(|t| &t.title == name)
    {
        return Err(ServiceError::Conflict(format!("{} already has a thread {name}", area.name)));
    }
    ensure_idle(state, topic.id).await?;
    let threads = sq::thread_snaps(&state.pool, topic.id).await?;
    let root = threads.iter().filter(|t| t.depth == 0).map(|t| t.id).min();
    let renamed = match (&thread_name, root) {
        (Some(name), Some(root)) => Some((root, tq::get_thread(&state.pool, root).await?.ok_or(ServiceError::NotFound)?.title, name.clone())),
        _ => None,
    };
    let items = sq::item_ids_of_topic(&state.pool, topic.id).await?;
    let src_areas = topic_files::Areas::of(&state.config, topic.id, &topic.folder);
    let files = plan_file_moves(&src_areas, &topic_files::Areas::of(&state.config, area.id, &area.folder), topic.id)?;
    let summary = format!("threads moved under {}", area.name);
    let mut plan = vec![format!("move {} thread(s) and {} item(s) of {} under {}", threads.len(), items.len(), topic.name, area.name), "archive the source topic".to_string()];
    if let Some((_, old, new)) = &renamed {
        plan.push(format!("name the moved thread {new} instead of {old}"));
    }
    plan.extend(file_plan_lines(&src_areas, &files, topic.id));
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    quiesce(state, topic.id).await?;
    let mut before = Before { threads, items, files: files.clone(), into_topic: Some(area.id), thread_title: renamed.as_ref().map(|(_, old, _)| old.clone()), ..base_before(topic) };
    do_moves(&files)?;
    let db = async {
        sq::move_threads(&state.pool, topic.id, area.id).await?;
        if let Some((id, _, new)) = &renamed {
            tq::set_thread_title(&state.pool, *id, new).await?;
        }
        tq::set_moved_to(&state.pool, topic.id, root).await?;
        crate::services::slots::hand_over(state, topic.id, area.id).await?;
        topics::change_archived(state, topic.id, true).await
    }
    .await;
    match db {
        Ok(trashed) => before.files.extend(trashed),
        Err(e) => {
            revert_moves(&files);
            return Err(e);
        }
    }
    let after = After { summary: summary.clone(), touched: vec![topic.id, area.id], name: None, kind: None };
    let id = record(state, topic, change, Some(&area.name), &before, &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

#[allow(clippy::too_many_arguments)]
async fn rename_thread(state: &AppState, topic: &TopicRow, change: &Change, thread_id: i64, title: &str, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.filter(|t| t.topic_id == topic.id).ok_or(ServiceError::NotFound)?;
    let new = topics::valid_name(title)?;
    if new == thread.title {
        return Ok(out(topic, change, dry_run, None, false, format!("the thread is already named {new}"), vec![]));
    }
    if tq::threads_of_topic(&state.pool, topic.id).await?.iter().any(|t| t.id != thread.id && t.title == new) {
        return Err(ServiceError::Conflict(format!("{} already has a thread {new}", topic.name)));
    }
    let summary = format!("thread {} renamed to {new}", thread.title);
    let plan = vec![format!("rename the thread {} of {} to {new}", thread.title, topic.name)];
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    let snap = sq::thread_snaps(&state.pool, topic.id).await?.into_iter().filter(|t| t.id == thread.id).collect::<Vec<_>>();
    tq::set_thread_title(&state.pool, thread.id, &new).await?;
    let before = Before { threads: snap, thread_title: Some(thread.title.clone()), ..base_before(topic) };
    let after = After { summary: summary.clone(), touched: vec![topic.id], name: Some(new.clone()), kind: None };
    let id = record(state, topic, change, Some(&new), &before, &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

#[allow(clippy::too_many_arguments)]
async fn archive_thread(state: &AppState, topic: &TopicRow, change: &Change, thread_id: i64, archived: bool, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.filter(|t| t.topic_id == topic.id).ok_or(ServiceError::NotFound)?;
    if thread.archived == archived {
        let word = if archived { "archived" } else { "not archived" };
        return Ok(out(topic, change, dry_run, None, false, format!("the thread {} is already {word}", thread.title), vec![]));
    }
    if archived && busy(state, thread.id) {
        return Err(ServiceError::Conflict(format!("the thread {} has a running session; try again when it is idle", thread.title)));
    }
    let summary = format!("thread {} {}", thread.title, if archived { "archived" } else { "unarchived" });
    let plan = if archived {
        vec![format!("archive the thread {} of {}: hidden from the thread list, kept under archived threads", thread.title, topic.name), "stop its idle worker".to_string()]
    } else {
        vec![format!("bring the thread {} of {} back to the thread list", thread.title, topic.name)]
    };
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    if archived {
        workers::stop_thread(state, thread.id).await.map_err(|e| workers::not_stopped("the worker of that thread", e))?;
    }
    tq::set_thread_archived(&state.pool, thread.id, archived).await?;
    let snap = sq::thread_snaps(&state.pool, topic.id).await?.into_iter().filter(|t| t.id == thread.id).collect::<Vec<_>>();
    let before = Before { threads: snap, ..base_before(topic) };
    let after = After { summary: summary.clone(), touched: vec![topic.id], name: Some(thread.title.clone()), kind: None };
    let id = record(state, topic, change, Some(&thread.title), &before, &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

async fn merge_into(state: &AppState, topic: &TopicRow, change: &Change, into_id: i64, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let into = tq::get_topic(&state.pool, into_id).await?.ok_or(ServiceError::NotFound)?;
    if into.id == topic.id {
        return Err(ServiceError::BadRequest("a topic cannot merge into itself".into()));
    }
    ensure_idle(state, topic.id).await?;
    ensure_idle(state, into.id).await?;
    let from_threads = sq::thread_snaps(&state.pool, topic.id).await?;
    let into_thread = tq::threads_of_topic(&state.pool, into.id).await?.iter().map(|t| t.id).min().ok_or_else(|| ServiceError::BadRequest("the target topic has no thread".into()))?;
    let from_ids: Vec<i64> = from_threads.iter().map(|t| t.id).collect();
    let mut all_ids = from_ids.clone();
    all_ids.push(into_thread);
    let items = sq::item_ids_of_topic(&state.pool, topic.id).await?;
    let src_areas = topic_files::Areas::of(&state.config, topic.id, &topic.folder);
    let files = plan_file_moves(&src_areas, &topic_files::Areas::of(&state.config, into.id, &into.folder), topic.id)?;
    let summary = format!("conversation merged into {}", into.name);
    let events = sq::count_events(&state.pool, &all_ids).await?;
    let mut plan = vec![format!("merge {events} event(s) of {} and {} by time into thread {into_thread}", topic.name, into.name), format!("move {} item(s) to {}", items.len(), into.name), "archive the source topic".to_string(), "move the entries of its scratch tmp/ to scratch trash/".to_string()];
    plan.extend(file_plan_lines(&src_areas, &files, topic.id));
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    quiesce(state, topic.id).await?;
    quiesce(state, into.id).await?;
    let event_snaps = sq::event_snaps(&state.pool, &all_ids).await?;
    do_moves(&files)?;
    let mut moved = files.clone();
    match trash_tmp(&src_areas.scratch, now_ms()) {
        Ok(trashed) => moved.extend(trashed),
        Err(e) => {
            revert_moves(&files);
            return Err(e);
        }
    }
    let before = Before { threads: from_threads, items, events: event_snaps, into_topic: Some(into.id), into_thread: Some(into_thread), files: moved.clone(), ..base_before(topic) };
    let after = After { summary: summary.clone(), touched: vec![topic.id, into.id], name: None, kind: None };
    let written = async {
        let before_json = serde_json::to_string(&before).map_err(|e| ServiceError::Internal(e.to_string()))?;
        let after_json = serde_json::to_string(&after).map_err(|e| ServiceError::Internal(e.to_string()))?;
        let applied = aq::NewApplied { proposal_id, action: change.action(), topic_id: Some(topic.id), target: Some(into.name.as_str()), before_json: &before_json, after_json: &after_json, actor, now: now_ms() };
        let id = sq::merge_topic(&state.pool, &sq::MergeWrite { from_topic: topic.id, from_threads: &from_ids, into_thread, into_topic: into.id, applied }).await?;
        ServiceResult::Ok(id)
    }
    .await;
    let id = match written {
        Ok(id) => id,
        Err(e) => {
            revert_moves(&moved);
            return Err(e);
        }
    };
    crate::services::slots::changed(state).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

pub(crate) fn carry_handoff(from: &Path, to: &Path, thread_id: i64) {
    let (src, dst) = (crate::services::bootstrap::thread_handoff_dir(from, thread_id), crate::services::bootstrap::thread_handoff_dir(to, thread_id));
    if !src.is_dir() {
        return;
    }
    let moved = std::fs::create_dir_all(&dst).and_then(|_| {
        for entry in std::fs::read_dir(&src)? {
            let entry = entry?;
            std::fs::rename(entry.path(), dst.join(entry.file_name()))?;
        }
        std::fs::remove_dir(&src)
    });
    if let Err(e) = moved {
        tracing::warn!(error = %e, "handoffs of the thread were not moved to the new topic folder");
    }
}

#[allow(clippy::too_many_arguments)]
async fn move_thread(state: &AppState, topic: &TopicRow, change: &Change, thread_id: i64, to_id: i64, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.filter(|t| t.topic_id == topic.id).ok_or(ServiceError::NotFound)?;
    let to = tq::get_topic(&state.pool, to_id).await?.ok_or(ServiceError::NotFound)?;
    if to.id == topic.id {
        return Err(ServiceError::Conflict("the thread is already in that topic".into()));
    }
    if to.state == "archived" {
        return Err(ServiceError::Conflict("the target topic is archived".into()));
    }
    if tq::threads_of_topic(&state.pool, topic.id).await?.len() < 2 {
        return Err(ServiceError::Conflict("move the topic instead (merge)".into()));
    }
    if busy(state, thread.id) {
        return Err(ServiceError::Conflict("the thread is working; move it when it is idle".into()));
    }
    if crate::db::pending::count_open_for_thread(&state.pool, thread.id).await? > 0 {
        return Err(ServiceError::Conflict("the thread waits for an answer; answer it first".into()));
    }
    let summary = format!("moved {} from {} to {}", thread.title, topic.name, to.name);
    let items = sq::item_ids_of_thread(&state.pool, thread.id).await?;
    let plan = vec![format!("move {} from {} to {} with {} item(s)", thread.title, topic.name, to.name, items.len()), "the worker restarts in the new topic folder with a handoff".to_string()];
    if dry_run {
        return Ok(out(topic, change, true, None, true, summary, plan));
    }
    let snap = sq::thread_snaps(&state.pool, topic.id).await?.into_iter().filter(|t| t.id == thread.id).collect::<Vec<_>>();
    workers::stop_thread(state, thread.id).await.map_err(|e| workers::not_stopped("the worker of that thread", e))?;
    carry_handoff(Path::new(&topic.folder), Path::new(&to.folder), thread.id);
    tq::move_thread(&state.pool, thread.id, to.id).await?;
    let before = Before { threads: snap, items, into_topic: Some(to.id), ..base_before(topic) };
    let after = After { summary: summary.clone(), touched: vec![topic.id, to.id], name: None, kind: None };
    let id = record(state, topic, change, Some(&to.name), &before, &after, actor, proposal_id).await?;
    Ok(out(topic, change, false, Some(id), true, summary, plan))
}

async fn undo_move_thread(state: &AppState, topic: &TopicRow, before: &Before, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let (Some(to_id), Some(snap)) = (before.into_topic, before.threads.first()) else {
        return Err(ServiceError::Internal("move record has no thread".into()));
    };
    let thread = tq::get_thread(&state.pool, snap.id).await?.ok_or(ServiceError::NotFound)?;
    if thread.topic_id != to_id {
        return Err(ServiceError::Conflict("the thread was moved again since; undo refused".into()));
    }
    if busy(state, thread.id) {
        return Err(ServiceError::Conflict("the thread is working; try again when it is idle".into()));
    }
    changes.push(format!("move {} back to {}", thread.title, topic.name));
    if dry_run {
        return Ok(());
    }
    let to = tq::get_topic(&state.pool, to_id).await?.ok_or(ServiceError::NotFound)?;
    workers::retire_thread(state, thread.id).await;
    carry_handoff(Path::new(&to.folder), Path::new(&topic.folder), thread.id);
    tq::move_thread(&state.pool, thread.id, topic.id).await?;
    sq::restore_threads(&state.pool, &before.threads).await?;
    sq::restore_items(&state.pool, &before.items, topic.id).await?;
    Ok(())
}

fn parse<T: for<'de> Deserialize<'de>>(json: &str) -> ServiceResult<T> {
    serde_json::from_str(json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))
}

async fn ensure_nothing_stands_after(state: &AppState, row: &AppliedRow, touched: &[i64]) -> ServiceResult<()> {
    for later in aq::standing_after(&state.pool, row.id).await? {
        let theirs: After = parse(&later.after_json)?;
        if theirs.touched.iter().any(|t| touched.contains(t)) {
            return Err(ServiceError::Conflict(format!("change {} on the same topic stands; undo it first", later.id)));
        }
    }
    Ok(())
}

pub async fn undo(state: &AppState, applied_id: i64, dry_run: bool) -> ServiceResult<UndoOut> {
    let row = aq::get_applied(&state.pool, applied_id).await?.ok_or(ServiceError::NotFound)?;
    if row.undone.is_some() {
        return Err(ServiceError::Conflict("already undone".into()));
    }
    let after: After = parse(&row.after_json)?;
    ensure_nothing_stands_after(state, &row, &after.touched).await?;
    if matches!(row.action.as_str(), "attach_session" | "cull_session") {
        let mut changes = Vec::new();
        crate::services::transcript_change::undo(state, &row, dry_run, &mut changes).await?;
        if !dry_run {
            aq::mark_undone(&state.pool, applied_id, now_ms()).await?;
            state.bus.send(StreamMsg::Topics);
        }
        let hint = dry_run.then(|| "nothing changed yet; send dry_run false to undo".to_string());
        return Ok(UndoOut { applied_id, dry_run, undone: !dry_run, changes, hint });
    }
    if row.action == "split" {
        let mut changes = Vec::new();
        crate::services::split::undo(state, &row, dry_run, &mut changes).await?;
        if !dry_run {
            aq::mark_undone(&state.pool, applied_id, now_ms()).await?;
            state.bus.send(StreamMsg::Topics);
        }
        let hint = dry_run.then(|| "nothing changed yet; send dry_run false to undo".to_string());
        return Ok(UndoOut { applied_id, dry_run, undone: !dry_run, changes, hint });
    }
    if row.action.starts_with("item_") {
        let mut changes = Vec::new();
        crate::services::item_change::undo(state, &row, dry_run, &mut changes).await?;
        if !dry_run {
            if !aq::mark_undone(&state.pool, applied_id, now_ms()).await? {
                return Err(ServiceError::Conflict("already undone".into()));
            }
            state.bus.send(StreamMsg::Topics);
        }
        let hint = dry_run.then(|| "nothing changed yet; send dry_run false to undo".to_string());
        return Ok(UndoOut { applied_id, dry_run, undone: !dry_run, changes, hint });
    }
    if row.action == "trim_mirror" {
        return Err(ServiceError::Conflict("a mirror trim is not undone; the scan keeps mirrors out of the conversation".into()));
    }
    let before: Before = parse(&row.before_json)?;
    let topic_id = row.topic_id.ok_or_else(|| ServiceError::Internal("applied record has no topic".into()))?;
    let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let mut changes = Vec::new();
    match row.action.as_str() {
        "rename" => {
            if Some(&topic.name) != after.name.as_ref() {
                return Err(ServiceError::Conflict("the topic was renamed since; undo refused".into()));
            }
            if tq::get_topic_by_name(&state.pool, &before.topic_name).await?.is_some() {
                return Err(ServiceError::Conflict("another topic now has the old name".into()));
            }
            changes.push(format!("rename {} back to {}", topic.name, before.topic_name));
            if !dry_run {
                tq::rename(&state.pool, topic.id, &before.topic_name, now_ms()).await?;
            }
        }
        "kind" => {
            if Some(&topic.kind) != after.kind.as_ref() {
                return Err(ServiceError::Conflict("the kind was changed since; undo refused".into()));
            }
            changes.push(format!("set kind back to {}", before.topic_kind));
            if !dry_run {
                tq::set_kind(&state.pool, topic.id, &before.topic_kind, now_ms()).await?;
            }
        }
        "archive" => {
            if topic.state != "archived" {
                return Err(ServiceError::Conflict("the topic is no longer archived; undo refused".into()));
            }
            let todo = check_moves_back(&before.files)?;
            changes.push(format!("set the topic state back to {}", before.topic_state));
            if !todo.is_empty() {
                changes.push(format!("move {} tmp/ entries back from the trash", todo.len()));
            }
            if !dry_run {
                tq::set_topic_state(&state.pool, topic.id, &before.topic_state, now_ms()).await?;
                move_back(&todo)?;
            }
        }
        "unarchive" => {
            if topic.state == "archived" {
                return Err(ServiceError::Conflict("the topic is archived again; undo refused".into()));
            }
            ensure_idle(state, topic.id).await?;
            changes.push("archive the topic again".to_string());
            if !dry_run {
                quiesce(state, topic.id).await?;
                topics::set_topic_archived(state, topic.id, true).await?;
            }
        }
        "thread_of" => undo_thread_of(state, &topic, &before, dry_run, &mut changes).await?,
        "merge_into" => undo_merge(state, &topic, &before, dry_run, &mut changes).await?,
        "move_thread" => undo_move_thread(state, &topic, &before, dry_run, &mut changes).await?,
        "rename_thread" => {
            let (Some(snap), Some(old)) = (before.threads.first(), before.thread_title.as_ref()) else {
                return Err(ServiceError::Internal("thread rename record has no thread".into()));
            };
            let thread = tq::get_thread(&state.pool, snap.id).await?.ok_or(ServiceError::NotFound)?;
            if Some(&thread.title) != after.name.as_ref() {
                return Err(ServiceError::Conflict("the thread was renamed since; undo refused".into()));
            }
            changes.push(format!("rename the thread {} back to {old}", thread.title));
            if !dry_run {
                tq::set_thread_title(&state.pool, thread.id, old).await?;
            }
        }
        "archive_thread" | "unarchive_thread" => {
            let archived = row.action == "archive_thread";
            let Some(snap) = before.threads.first() else {
                return Err(ServiceError::Internal("thread archive record has no thread".into()));
            };
            let thread = tq::get_thread(&state.pool, snap.id).await?.ok_or(ServiceError::NotFound)?;
            if thread.archived != archived {
                return Err(ServiceError::Conflict(format!("the thread {} was {} since; undo refused", thread.title, if archived { "unarchived" } else { "archived again" })));
            }
            if !archived && busy(state, thread.id) {
                return Err(ServiceError::Conflict(format!("the thread {} has a running session; try again when it is idle", thread.title)));
            }
            changes.push(format!("{} the thread {}", if archived { "unarchive" } else { "archive" }, thread.title));
            if !dry_run {
                if !archived {
                    workers::retire_thread(state, thread.id).await;
                }
                tq::set_thread_archived(&state.pool, thread.id, !archived).await?;
            }
        }
        other => return Err(ServiceError::Internal(format!("unknown applied action {other}"))),
    }
    if !dry_run {
        aq::mark_undone(&state.pool, applied_id, now_ms()).await?;
        state.bus.send(StreamMsg::Topics);
    }
    let hint = dry_run.then(|| "nothing changed yet; send dry_run false to undo".to_string());
    Ok(UndoOut { applied_id, dry_run, undone: !dry_run, changes, hint })
}

async fn undo_thread_of(state: &AppState, topic: &TopicRow, before: &Before, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let todo = check_moves_back(&before.files)?;
    for t in &before.threads {
        if busy(state, t.id) {
            return Err(ServiceError::Conflict("a worker of a moved thread is busy; try again when it is idle".into()));
        }
    }
    changes.push(format!("move {} thread(s) and {} item(s) back to {}", before.threads.len(), before.items.len(), topic.name));
    changes.push(format!("set the topic state back to {}", before.topic_state));
    let root = before.threads.iter().filter(|t| t.depth == 0).map(|t| t.id).min();
    if let (Some(old), Some(_)) = (&before.thread_title, root) {
        changes.push(format!("name the moved thread {old} again"));
    }
    if !todo.is_empty() {
        changes.push(format!("move {} file entries back", todo.len()));
    }
    if dry_run {
        return Ok(());
    }
    for t in &before.threads {
        workers::retire_thread(state, t.id).await;
    }
    sq::restore_threads(&state.pool, &before.threads).await?;
    sq::restore_items(&state.pool, &before.items, topic.id).await?;
    if let (Some(old), Some(root)) = (&before.thread_title, root) {
        tq::set_thread_title(&state.pool, root, old).await?;
    }
    tq::set_moved_to(&state.pool, topic.id, None).await?;
    tq::set_topic_state(&state.pool, topic.id, &before.topic_state, now_ms()).await?;
    move_back(&todo)
}

async fn undo_merge(state: &AppState, topic: &TopicRow, before: &Before, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let (Some(into_topic), Some(into_thread)) = (before.into_topic, before.into_thread) else {
        return Err(ServiceError::Internal("merge record has no target".into()));
    };
    let known: HashSet<i64> = before.events.iter().map(|e| e.id).collect();
    if sq::event_snaps(&state.pool, &[into_thread]).await?.iter().any(|e| !known.contains(&e.id)) {
        return Err(ServiceError::Conflict("the target topic has new messages since the merge; undo refused".into()));
    }
    let todo = check_moves_back(&before.files)?;
    ensure_idle(state, into_topic).await?;
    for t in &before.threads {
        if busy(state, t.id) {
            return Err(ServiceError::Conflict("a worker of a merged thread is busy; try again when it is idle".into()));
        }
    }
    changes.push(format!("move {} event(s) back to their threads in original order", before.events.len()));
    changes.push(format!("move {} item(s) back to {}", before.items.len(), topic.name));
    changes.push(format!("set the topic state back to {}", before.topic_state));
    if !todo.is_empty() {
        changes.push(format!("move {} file entries back", todo.len()));
    }
    if dry_run {
        return Ok(());
    }
    quiesce(state, into_topic).await?;
    for t in &before.threads {
        workers::retire_thread(state, t.id).await;
    }
    let mut topic_of_thread: HashMap<i64, i64> = before.threads.iter().map(|t| (t.id, t.topic_id)).collect();
    topic_of_thread.insert(into_thread, into_topic);
    sq::restore_events(&state.pool, &before.events, &topic_of_thread).await?;
    sq::restore_threads(&state.pool, &before.threads).await?;
    sq::restore_items(&state.pool, &before.items, topic.id).await?;
    tq::set_moved_to(&state.pool, topic.id, None).await?;
    tq::set_topic_state(&state.pool, topic.id, &before.topic_state, now_ms()).await?;
    move_back(&todo)
}

pub async fn list_applied(state: &AppState, limit: Option<i64>) -> ServiceResult<Vec<AppliedView>> {
    let names: HashMap<i64, String> = tq::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
    let rows = aq::list_applied(&state.pool, limit.unwrap_or(100).clamp(1, MAX_APPLIED_LIST)).await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let summary = serde_json::from_str::<After>(&r.after_json).map(|a| a.summary).unwrap_or_default();
            AppliedView { topic: r.topic_id.and_then(|t| names.get(&t).cloned()), id: r.id, proposal_id: r.proposal_id, action: r.action, topic_id: r.topic_id, target: r.target, actor: r.actor, applied: r.applied, undone: r.undone, summary }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn actions_are_named() {
        assert_eq!(Change::Rename("x".into()).action(), "rename");
        assert_eq!(Change::MergeInto(1).action(), "merge_into");
        assert_eq!(Change::ThreadOf { area: 1, thread_name: None }.action(), "thread_of");
        assert_eq!(Change::RenameThread { thread_id: 1, title: "x".into() }.action(), "rename_thread");
        assert_eq!(Change::ArchiveThread { thread_id: 1, archived: true }.action(), "archive_thread");
        assert_eq!(Change::ArchiveThread { thread_id: 1, archived: false }.action(), "unarchive_thread");
    }

    fn areas(root: &Path, name: &str) -> topic_files::Areas {
        topic_files::Areas::new(root.join(name), root.join(format!("{name}-scratch")))
    }

    #[test]
    fn file_plan_covers_both_areas_and_leaves_handoffs_and_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (areas(dir.path(), "src"), areas(dir.path(), "dst"));
        write(&src.folder.join("in/a.txt"), "a");
        write(&src.folder.join("out/b.txt"), "b");
        write(&src.folder.join("out/c.txt"), "c");
        write(&src.folder.join("handoffs/h.md"), "h");
        write(&src.scratch.join("work/w/d.txt"), "d");
        write(&src.scratch.join("out/big.bin"), "e");
        write(&src.scratch.join("tmp/t.txt"), "t");
        std::fs::create_dir_all(src.folder.join("pending")).unwrap();
        let moves = plan_file_moves(&src, &dst, 7).unwrap();
        assert_eq!(moves.len(), 5);
        assert!(moves.iter().all(|m| m.to.contains("/from-7/")));
        assert!(!moves.iter().any(|m| m.from.contains("/handoffs/") || m.from.contains("/scratch/tmp/") || m.from.contains("src-scratch/tmp")));
        let lines = file_plan_lines(&src, &moves, 7);
        assert_eq!(lines.len(), 4);
        assert!(lines[1].contains("2 entries of out/"));
        assert!(lines.iter().any(|l| l.contains("1 entries of scratch work/")));
        assert!(lines.iter().any(|l| l.contains("1 entries of scratch out/")));
    }

    #[test]
    fn file_plan_refuses_a_name_clash_and_ignores_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (areas(dir.path(), "src"), areas(dir.path(), "dst"));
        write(&src.folder.join("in/a.txt"), "a");
        write(&dst.folder.join("in/from-3/a.txt"), "x");
        assert!(plan_file_moves(&src, &dst, 3).is_err());
        assert!(plan_file_moves(&src, &src, 3).unwrap().is_empty());
        write(&src.scratch.join("work/a.txt"), "a");
        write(&dst.scratch.join("work/from-4/a.txt"), "x");
        std::fs::remove_file(dst.folder.join("in/from-3/a.txt")).unwrap();
        assert!(plan_file_moves(&src, &dst, 4).is_err());
    }

    #[test]
    fn moves_and_moving_back_roundtrip_and_clean_up() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (areas(dir.path(), "src"), areas(dir.path(), "dst"));
        write(&src.folder.join("in/a.txt"), "a");
        write(&src.scratch.join("work/w/d.txt"), "d");
        let moves = plan_file_moves(&src, &dst, 5).unwrap();
        do_moves(&moves).unwrap();
        assert!(!src.folder.join("in/a.txt").exists());
        assert_eq!(std::fs::read_to_string(dst.folder.join("in/from-5/a.txt")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(dst.scratch.join("work/from-5/w/d.txt")).unwrap(), "d");
        let todo = check_moves_back(&moves).unwrap();
        assert_eq!(todo.len(), 2);
        move_back(&todo).unwrap();
        assert_eq!(std::fs::read_to_string(src.folder.join("in/a.txt")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(src.scratch.join("work/w/d.txt")).unwrap(), "d");
        assert!(!dst.folder.join("in/from-5").exists() && !dst.scratch.join("work/from-5").exists());
    }

    #[test]
    fn moving_back_refuses_missing_or_doubled_entries() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (areas(dir.path(), "src"), areas(dir.path(), "dst"));
        write(&src.folder.join("in/a.txt"), "a");
        let moves = plan_file_moves(&src, &dst, 5).unwrap();
        do_moves(&moves).unwrap();
        std::fs::remove_file(dst.folder.join("in/from-5/a.txt")).unwrap();
        assert!(check_moves_back(&moves).is_err());
        write(&dst.folder.join("in/from-5/a.txt"), "x");
        write(&src.folder.join("in/a.txt"), "y");
        assert!(check_moves_back(&moves).is_err());
    }

    #[test]
    fn a_failed_move_puts_back_what_was_moved() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("a/in/one.txt"), "1");
        let moves = vec![
            FileMove { from: dir.path().join("a/in/one.txt").to_string_lossy().into_owned(), to: dir.path().join("b/in/one.txt").to_string_lossy().into_owned() },
            FileMove { from: dir.path().join("a/in/missing.txt").to_string_lossy().into_owned(), to: dir.path().join("b/in/missing.txt").to_string_lossy().into_owned() },
        ];
        assert!(do_moves(&moves).is_err());
        assert!(dir.path().join("a/in/one.txt").exists());
        assert!(!dir.path().join("b/in/one.txt").exists());
    }
}
