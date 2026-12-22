use crate::AppState;
use crate::util::text::clip_chars;
use crate::db::items::{self as iq, NewItem};
pub use crate::db::items::Owner;
use crate::db::topics::{self as tq, TopicRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::item_change;
use crate::services::items;
use crate::services::topic_files::{self, FileEntry, RawFile};
use crate::services::topics::{self, InfoPatch, TopicKind, TopicView};
use serde::Serialize;
use utoipa::ToSchema;

pub const MAX_LIST: usize = 500;
pub const DEFAULT_LIST: usize = 100;
pub const ITEM_TEXT_MAX: usize = 2000;
pub const AGENT_ITEM_KINDS: &[&str] = &["later", "check"];
const ITEM_STATES: &[&str] = &["open", "selected", "closed", "dismissed"];
const ITEM_KINDS: &[&str] = &["question", "permission", "script", "check", "decision", "later", "proposal"];
const CANDIDATES_MAX: usize = 10;
const NOTES_CLIP_CHARS: usize = 1500;
const AGENT_DIRS: [&str; 2] = [topic_files::IN, topic_files::OUT];

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentThread {
    pub id: i64,
    pub title: String,
    pub state: String,
    pub archived: bool,
    pub last_activity: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentTopic {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub state: String,
    pub updated: i64,
    pub open_items: i64,
    pub blocking_items: i64,
    pub needs_you: bool,
    pub started: bool,
    pub last_activity: Option<i64>,
    pub goal: Option<String>,
    pub doc_page: Option<String>,
    pub default_engine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub threads: Vec<AgentThread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<crate::db::topics::MovedTo>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentItem {
    pub id: i64,
    pub kind: String,
    pub short: String,
    pub text: String,
    pub topic_id: Option<i64>,
    pub state: String,
    pub blocking: bool,
    pub created: i64,
    pub closed_line: Option<String>,
    pub owner: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ItemOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<AgentItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl ItemOut {
    fn applied(changed: bool, item: AgentItem) -> Self {
        ItemOut { id: None, dry_run: false, changed, item: Some(item), plan: Vec::new(), hint: None }
    }

    fn dry(item: Option<AgentItem>, plan: Option<String>, nothing: String) -> Self {
        let hint = if plan.is_some() { "nothing changed yet; send dry_run false to apply".to_string() } else { nothing };
        ItemOut { id: None, dry_run: true, changed: false, item, plan: plan.into_iter().collect(), hint: Some(hint) }
    }

    fn already(dry_run: bool, item: AgentItem, nothing: String) -> Self {
        if dry_run { Self::dry(Some(item), None, nothing) } else { Self::applied(false, item) }
    }
}

pub fn clamp_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_LIST).clamp(1, MAX_LIST)
}

fn candidate(t: &TopicRow) -> String {
    format!("{} {} ({}, {})", t.id, t.name, t.kind, t.state)
}

pub fn pick_topic(all: &[TopicRow], reference: &str) -> ServiceResult<TopicRow> {
    let r = reference.trim();
    if r.is_empty() {
        return Err(ServiceError::BadRequest("a topic id or name is required".into()));
    }
    if let Ok(id) = r.parse::<i64>()
        && let Some(t) = all.iter().find(|t| t.id == id)
    {
        return Ok(t.clone());
    }
    if let Some(t) = all.iter().find(|t| t.name == r) {
        return Ok(t.clone());
    }
    let lower = r.to_lowercase();
    let folded: Vec<&TopicRow> = all.iter().filter(|t| t.name.to_lowercase() == lower).collect();
    if folded.len() == 1 {
        return Ok(folded[0].clone());
    }
    let pool: Vec<&TopicRow> = if folded.len() > 1 { folded } else { all.iter().filter(|t| t.name.to_lowercase().contains(&lower)).collect() };
    match pool.len() {
        0 => Err(ServiceError::NotFound),
        _ => Err(ServiceError::Ambiguous(format!("no exact topic {r}; candidates found"), pool.iter().take(CANDIDATES_MAX).map(|t| candidate(t)).collect())),
    }
}

pub async fn resolve_topic(state: &AppState, reference: &str) -> ServiceResult<TopicRow> {
    let all = tq::list_topics(&state.pool).await?;
    let lower = reference.trim().to_lowercase();
    if lower == "general"
        && !all.iter().any(|t| t.name.to_lowercase() == lower)
        && let Some(general) = tq::general_topic(&state.pool).await?
    {
        return Ok(general);
    }
    if lower == "general" && !all.iter().any(|t| t.name.to_lowercase() == lower) {
        let mut chats = all.iter().filter(|t| t.kind == "chat");
        if let (Some(chat), None) = (chats.next(), chats.next()) {
            return Ok(chat.clone());
        }
    }
    pick_topic(&all, reference)
}

fn agent_topic(v: TopicView, with_detail: bool) -> AgentTopic {
    let t = v.topic;
    AgentTopic {
        id: t.id,
        name: t.name,
        kind: t.kind,
        state: t.state,
        updated: t.updated,
        open_items: v.open_items,
        blocking_items: v.blocking_items,
        needs_you: v.needs_you,
        started: v.started,
        last_activity: v.last_activity,
        goal: t.goal,
        doc_page: t.doc_page,
        default_engine: t.default_engine,
        notes: if with_detail { t.notes.map(|n| clip_chars(&n, NOTES_CLIP_CHARS)) } else { None },
        threads: v.threads.into_iter().map(|th| AgentThread { id: th.thread.id, title: th.thread.title, state: th.thread.state, archived: th.thread.archived, last_activity: th.last_activity }).collect(),
        last_line: if with_detail { v.last_line.map(|l| l.chars().take(300).collect()) } else { None },
        moved_to: v.moved_to,
    }
}

pub async fn topic_list(state: &AppState, q: Option<&str>, state_filter: Option<&str>, needs_you: Option<bool>, limit: Option<usize>) -> ServiceResult<Vec<AgentTopic>> {
    let needle = q.map(str::to_lowercase).filter(|s| !s.is_empty());
    let mut out = Vec::new();
    for t in tq::list_topics(&state.pool).await? {
        if state_filter.is_some_and(|s| s != t.state) || needle.as_ref().is_some_and(|n| !t.name.to_lowercase().contains(n)) {
            continue;
        }
        let v = agent_topic(topics::view(state, t).await?, false);
        if needs_you.is_some_and(|n| n != v.needs_you) {
            continue;
        }
        out.push(v);
        if out.len() >= clamp_limit(limit) {
            break;
        }
    }
    Ok(out)
}

pub async fn topic_get(state: &AppState, reference: &str) -> ServiceResult<AgentTopic> {
    let t = resolve_topic(state, reference).await?;
    Ok(agent_topic(topics::view(state, t).await?, true))
}

pub async fn topic_info(state: &AppState, reference: &str, patch: InfoPatch, dry_run: bool) -> ServiceResult<TopicOut> {
    let t = resolve_topic(state, reference).await?;
    let before = (t.goal.clone(), t.notes.clone(), t.doc_page.clone());
    if dry_run {
        let after = topics::checked_info(state, &t, patch)?;
        let topic = agent_topic(topics::view(state, t.clone()).await?, true);
        let (plan, hint) = if after == before {
            (Vec::new(), format!("nothing to do: info of {} is already as asked", t.name))
        } else {
            let fields: Vec<&str> = [("goal", before.0 != after.0), ("notes", before.1 != after.1), ("doc_page", before.2 != after.2)]
                .iter()
                .filter(|f| f.1)
                .map(|f| f.0)
                .collect();
            (vec![format!("set {} of {}", fields.join(", "), t.name)], "nothing changed yet; send dry_run false to apply".to_string())
        };
        return Ok(TopicOut { dry_run: true, changed: false, topic: Some(topic), plan, hint: Some(hint) });
    }
    let v = topics::set_info(state, t.id, patch).await?;
    let changed = before != (v.topic.goal.clone(), v.topic.notes.clone(), v.topic.doc_page.clone());
    Ok(TopicOut::applied(changed, agent_topic(v, true)))
}

pub async fn folder_list(state: &AppState, reference: &str, dir: &str) -> ServiceResult<Vec<FileEntry>> {
    if !AGENT_DIRS.contains(&dir) {
        return Err(ServiceError::BadRequest(format!("dir must be one of {}", AGENT_DIRS.join(", "))));
    }
    let t = resolve_topic(state, reference).await?;
    topic_files::list(state, t.id, dir).await
}

pub async fn folder_raw(state: &AppState, reference: &str, path: &str) -> ServiceResult<RawFile> {
    let first = path.split('/').next().unwrap_or("");
    if !AGENT_DIRS.contains(&first) {
        return Err(ServiceError::BadRequest(format!("path must start with {}", AGENT_DIRS.join("/ or ") + "/")));
    }
    let t = resolve_topic(state, reference).await?;
    topic_files::read_raw(state, t.id, path).await
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TopicOut {
    pub dry_run: bool,
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<AgentTopic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl TopicOut {
    fn applied(changed: bool, topic: AgentTopic) -> Self {
        TopicOut { dry_run: false, changed, topic: Some(topic), plan: Vec::new(), hint: None }
    }
}

pub async fn topic_create(state: &AppState, name: &str, kind: &str, initial_state: Option<&str>, goal: Option<&str>, engine: Option<&str>, dry_run: bool) -> ServiceResult<TopicOut> {
    let name = topics::valid_name(name)?;
    if let Some(e) = engine.filter(|e| !crate::services::topic_ops::is_engine(e)) {
        return Err(ServiceError::BadRequest(format!("unknown engine {e}")));
    }
    let kind = match kind {
        "area" => TopicKind::Area,
        "task" => TopicKind::Task,
        _ => return Err(ServiceError::BadRequest("kind must be area or task".into())),
    };
    if initial_state.is_some_and(|s| !matches!(s, "active" | "paused")) {
        return Err(ServiceError::BadRequest("state must be active or paused".into()));
    }
    if let Some(existing) = tq::get_topic_by_name(&state.pool, &name).await? {
        let topic = topic_get(state, &existing.id.to_string()).await?;
        if dry_run {
            let hint = Some(format!("nothing to do: topic {} exists (id {})", topic.name, topic.id));
            return Ok(TopicOut { dry_run: true, changed: false, topic: Some(topic), plan: Vec::new(), hint });
        }
        return Ok(TopicOut::applied(false, topic));
    }
    let goal = goal.map(str::trim).filter(|g| !g.is_empty());
    if goal.is_some_and(|g| g.chars().count() > topics::GOAL_MAX_CHARS || g.contains('\n')) {
        return Err(ServiceError::BadRequest(format!("goal must be one line of at most {} characters", topics::GOAL_MAX_CHARS)));
    }
    if dry_run {
        let mut extras = Vec::new();
        extras.extend(initial_state.filter(|s| *s != "active").map(str::to_string));
        extras.extend(goal.map(|g| format!("goal: {g}")));
        extras.extend(engine.map(|e| format!("engine: {e}")));
        let tail = if extras.is_empty() { String::new() } else { format!(" ({})", extras.join(", ")) };
        let plan = vec![format!("create {} topic {name}{tail}", if kind == TopicKind::Area { "area" } else { "task" })];
        return Ok(TopicOut { dry_run: true, changed: false, topic: None, plan, hint: Some("nothing changed yet; send dry_run false to apply".into()) });
    }
    let view = topics::create_with_engine(state, &name, kind, None, engine).await?;
    if let Some(s) = initial_state.filter(|s| *s != "active") {
        tq::set_topic_state(&state.pool, view.topic.id, s, now_ms()).await?;
    }
    if let Some(g) = goal {
        topics::set_info(state, view.topic.id, InfoPatch { goal: Some(g.into()), ..Default::default() }).await?;
    }
    if initial_state.is_some_and(|s| s != "active") || goal.is_some() {
        state.bus.send(crate::services::stream::StreamMsg::Topics);
    }
    Ok(TopicOut::applied(true, topic_get(state, &view.topic.id.to_string()).await?))
}

pub async fn thread_events(state: &AppState, thread_id: i64, after: Option<i64>, limit: Option<usize>) -> ServiceResult<Vec<crate::services::conversation::EventView>> {
    tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let after_seq = match after {
        None | Some(0) => 0,
        Some(id) => crate::db::events::seq_in_thread(&state.pool, thread_id, id).await?.ok_or_else(|| ServiceError::BadRequest("after is not an event of that thread".into()))?,
    };
    let rows = crate::db::events::visible_after_seq(&state.pool, thread_id, after_seq, clamp_limit(limit) as i64).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub fn item_view(r: iq::ItemRow) -> AgentItem {
    AgentItem { id: r.id, kind: r.kind, short: r.short, text: r.text, topic_id: r.topic_id, state: r.state, blocking: r.blocking, created: r.created, closed_line: r.closed_line, owner: r.owner }
}

pub async fn item_list(state: &AppState, topic: Option<&str>, state_filter: Option<&str>, kind: Option<&str>, limit: Option<usize>) -> ServiceResult<Vec<AgentItem>> {
    if state_filter.is_some_and(|s| !ITEM_STATES.contains(&s)) {
        return Err(ServiceError::BadRequest(format!("state must be one of {}", ITEM_STATES.join(", "))));
    }
    if kind.is_some_and(|k| !ITEM_KINDS.contains(&k)) {
        return Err(ServiceError::BadRequest(format!("kind must be one of {}", ITEM_KINDS.join(", "))));
    }
    let topic_id = match topic {
        Some(t) => Some(resolve_topic(state, t).await?.id),
        None => None,
    };
    let rows = iq::list(&state.pool, topic_id, None, true).await?;
    Ok(rows
        .into_iter()
        .filter(|r| match state_filter {
            Some(s) => r.state == s,
            None => matches!(r.state.as_str(), "open" | "selected"),
        })
        .filter(|r| kind.is_none_or(|k| r.kind == k) && r.laposte_mid.is_none())
        .take(clamp_limit(limit))
        .map(item_view)
        .collect())
}

pub async fn item_create(state: &AppState, topic: &str, kind: &str, text: &str, owner: iq::Owner, thread_id: Option<i64>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    if !AGENT_ITEM_KINDS.contains(&kind) {
        return Err(ServiceError::BadRequest("kind must be later or check".into()));
    }
    let text = text.trim();
    if text.is_empty() || text.chars().count() > ITEM_TEXT_MAX {
        return Err(ServiceError::BadRequest(format!("text must be 1 to {ITEM_TEXT_MAX} characters")));
    }
    let topic = resolve_topic(state, topic).await?;
    let n = NewItem { kind: kind.into(), short: items::short_of(text), text: text.into(), topic_id: Some(topic.id), thread_id, allow_other: true, choices_json: Some(r#"[{"id":"done","label":"Done"}]"#.into()), owner, ..Default::default() };
    if let Some(existing) = items::find_open_same(state, &n, kind).await? {
        let nothing = format!("nothing to do: item {} is already open with this text", existing.id);
        return Ok(ItemOut::already(dry_run, item_view(existing), nothing));
    }
    if dry_run {
        let plan = format!("add a {kind} item for the {} to {}: {}", n.owner.as_str(), topic.name, n.short);
        return Ok(ItemOut::dry(None, Some(plan), String::new()));
    }
    let view = items::create(state, n).await?;
    let row = iq::get(&state.pool, view.id).await?.ok_or(ServiceError::NotFound)?;
    let summary = format!("created {} item {}: {}", row.kind, row.id, row.short);
    let applied = item_change::record(state, "item_add", None, &row, &summary, actor).await?;
    let mut out = ItemOut::applied(true, item_view(row));
    out.id = Some(applied);
    out.hint = Some(format!("undo with POST /api/agent/undo/{applied} (dry_run false to apply)"));
    Ok(out)
}

async fn own_item(state: &AppState, id: i64) -> ServiceResult<iq::ItemRow> {
    own_item_if(state, id, false).await
}

async fn own_item_if(state: &AppState, id: i64, closing: bool) -> ServiceResult<iq::ItemRow> {
    let row = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.laposte_mid.is_some() {
        return Err(ServiceError::Forbidden("a La Poste message is the person's to handle".into()));
    }
    if let Some(file) = &row.source_file {
        let gone = closing && !crate::services::items::source_line_open(file, row.source_text.as_deref());
        if !gone {
            return Err(ServiceError::Forbidden(format!("item {id} is a TODO line imported from {file}; only the user changes it, and agents close it once the line is ticked or gone from that file")));
        }
    }
    Ok(row)
}

fn item_raced() -> ServiceError {
    ServiceError::Conflict("the item changed since you read it".into())
}

async fn recorded(state: &AppState, action: &str, before: &iq::ItemRow, after: iq::ItemRow, summary: &str, actor: &str) -> ServiceResult<ItemOut> {
    let applied = item_change::record(state, action, Some(before), &after, summary, actor).await?;
    let mut out = ItemOut::applied(true, item_view(after));
    out.id = Some(applied);
    out.hint = Some(format!("undo with POST /api/agent/undo/{applied} (dry_run false to apply)"));
    Ok(out)
}

pub async fn item_close(state: &AppState, id: i64, note: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item_if(state, id, true).await?;
    if !matches!(row.state.as_str(), "open" | "selected") {
        let nothing = format!("nothing to do: item {id} is already closed");
        return Ok(ItemOut::already(dry_run, item_view(row), nothing));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(ITEM_TEXT_MAX).collect::<String>());
    let line = format!("closed by the agent: {}", note.unwrap_or_else(|| row.short.clone()));
    if dry_run {
        return Ok(ItemOut::dry(Some(item_view(row.clone())), Some(format!("close item {id}: {}", row.short)), String::new()));
    }
    if !iq::close_from(&state.pool, id, &row.state, &line, iq::By::Agent, now_ms()).await? {
        return Err(item_raced());
    }
    let after = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, after.clone()).await?;
    let summary = format!("closed item {id}: {}", after.short);
    recorded(state, "item_close", &row, after, &summary, actor).await
}

pub async fn item_reopen(state: &AppState, id: i64, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item(state, id).await?;
    if matches!(row.state.as_str(), "open" | "selected") {
        let nothing = format!("nothing to do: item {id} is already open");
        return Ok(ItemOut::already(dry_run, item_view(row), nothing));
    }
    if dry_run {
        return Ok(ItemOut::dry(Some(item_view(row.clone())), Some(format!("reopen item {id}: {}", row.short)), String::new()));
    }
    if !iq::reopen(&state.pool, id, now_ms()).await? {
        return Err(ServiceError::Conflict("an open item with the same source exists".into()));
    }
    let after = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, after.clone()).await?;
    let summary = format!("reopened item {id}: {}", after.short);
    recorded(state, "item_reopen", &row, after, &summary, actor).await
}

pub async fn item_update(state: &AppState, id: i64, text: Option<&str>, topic: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    if text.is_none() && topic.is_none() {
        return Err(ServiceError::BadRequest("give text, topic or both".into()));
    }
    let row = own_item(state, id).await?;
    if !matches!(row.state.as_str(), "open" | "selected") {
        return Err(ServiceError::Conflict("only an open item can be updated".into()));
    }
    let new_text = match text.map(str::trim) {
        Some(t) if t.is_empty() || t.chars().count() > ITEM_TEXT_MAX => {
            return Err(ServiceError::BadRequest(format!("text must be 1 to {ITEM_TEXT_MAX} characters")));
        }
        Some(t) => t.to_string(),
        None => row.text.clone(),
    };
    let new_topic = match topic {
        Some(t) => Some(resolve_topic(state, t).await?.id),
        None => row.topic_id,
    };
    let Some(new_topic) = new_topic else {
        return Err(ServiceError::BadRequest("the item has no topic: give topic".into()));
    };
    if new_text == row.text && Some(new_topic) == row.topic_id {
        let nothing = format!("nothing to do: item {id} is already as asked");
        return Ok(ItemOut::already(dry_run, item_view(row), nothing));
    }
    if dry_run {
        return Ok(ItemOut::dry(Some(item_view(row.clone())), Some(format!("update item {id}: {}", row.short)), String::new()));
    }
    let short = if new_text == row.text { row.short.clone() } else { items::short_of(&new_text) };
    if !iq::set_text_topic(&state.pool, id, &row.state, &new_text, &short, new_topic, now_ms()).await? {
        return Err(item_raced());
    }
    let before = row;
    let row = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, row.clone()).await?;
    let summary = format!("updated item {id}: {}", row.short);
    recorded(state, "item_update", &before, row, &summary, actor).await
}

pub async fn item_owner(state: &AppState, id: i64, owner: iq::Owner, actor: &str, dry_run: bool) -> ServiceResult<ItemOut> {
    let row = own_item(state, id).await?;
    if !AGENT_ITEM_KINDS.contains(&row.kind.as_str()) {
        return Err(ServiceError::BadRequest("only later and check items change owner".into()));
    }
    if !matches!(row.state.as_str(), "open" | "selected") {
        return Err(ServiceError::Conflict("only an open item changes owner".into()));
    }
    let Some(topic_id) = row.topic_id else {
        return Err(ServiceError::BadRequest("the item has no topic: give it one with update".into()));
    };
    let who = if owner == iq::Owner::Agent { "the agent" } else { "the person" };
    if row.owner == owner.as_str() {
        let nothing = format!("nothing to do: item {id} is already for {who}");
        return Ok(ItemOut::already(dry_run, item_view(row), nothing));
    }
    if dry_run {
        let topic = tq::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
        let effect = if owner == iq::Owner::Agent { format!("it leaves rom's Later list for the tasks of {}", topic.name) } else { format!("it leaves the tasks of {} for rom's Later list", topic.name) };
        return Ok(ItemOut::dry(Some(item_view(row)), Some(format!("give item {id} to {who}: {effect}")), String::new()));
    }
    if !iq::set_owner(&state.pool, id, &row.state, owner.as_str(), now_ms()).await? {
        return Err(item_raced());
    }
    let after = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, after.clone()).await?;
    let summary = format!("gave item {id} to {who}: {}", after.short);
    recorded(state, "item_owner", &row, after, &summary, actor).await
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ThreadEngineOut {
    pub dry_run: bool,
    pub changed: bool,
    pub thread_id: i64,
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// now, after_turn or next_start; null on a dry run
    pub applies: Option<String>,
    pub auto: bool,
    pub plan: Vec<String>,
}

pub async fn thread_engine(state: &AppState, caller_thread: Option<i64>, thread_id: i64, engine: &str, model: Option<String>, effort: Option<String>, dry_run: bool) -> ServiceResult<ThreadEngineOut> {
    use crate::services::topic_ops;
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) changes a thread's engine, and only in its own topic".into()));
    };
    let target = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    if target.topic_id != caller.topic_id {
        return Err(ServiceError::Forbidden(format!("thread {thread_id} is not in your topic; only threads of your own topic")));
    }
    if target.id == caller.id {
        return Err(ServiceError::BadRequest("that is your own thread: changing its engine would replace you in the middle of your turn; use another thread of your topic".into()));
    }
    if !topic_ops::is_engine(engine) {
        return Err(ServiceError::BadRequest(format!("engine must be one of {}", topic_ops::engine_ids().join(", "))));
    }
    if !target.title.ends_with(SCRATCH_SUFFIX) && !state.engine.has(engine, "permission_modes") && !crate::engine::profile_of(engine).is_some_and(|p| (p.guarded)(&state.config)) {
        return Err(ServiceError::Forbidden(format!("switching a thread to {} runs it without command checks; only the person does that", topic_ops::engine_label(engine))));
    }
    if target.state == "done" {
        return Err(ServiceError::Conflict("thread is done".into()));
    }
    topic_ops::check_model_effort(state, engine, &model.clone().map(Some), &effort.clone().map(Some)).await?;
    let mut plan = Vec::new();
    if target.engine != engine {
        plan.push(format!("engine {} \u{2192} {}", topic_ops::engine_label(&target.engine), topic_ops::engine_label(engine)));
    }
    if let Some(m) = model.as_ref().filter(|m| target.model.as_ref() != Some(m)) {
        plan.push(format!("model {} \u{2192} {m}", target.model.as_deref().unwrap_or("default")));
    }
    if let Some(e) = effort.as_ref().filter(|e| target.effort.as_ref() != Some(e)) {
        plan.push(format!("effort {} \u{2192} {e}", target.effort.as_deref().unwrap_or("default")));
    }
    let auto = !state.engine.has(engine, "permission_modes");
    if dry_run {
        return Ok(ThreadEngineOut { dry_run: true, changed: false, thread_id, engine: engine.to_string(), model: model.or(target.model), effort: effort.or(target.effort), applies: None, auto, plan });
    }
    let switched = topic_ops::set_engine(state, thread_id, engine).await?;
    let mut applies = switched.applies;
    if model.is_some() || effort.is_some() {
        let set = topic_ops::set_model_effort(state, thread_id, model.map(Some), effort.map(Some)).await?;
        if set.applies != "next_start" {
            applies = set.applies;
        }
    }
    let now = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(ThreadEngineOut { dry_run: false, changed: !plan.is_empty(), thread_id, engine: now.engine, model: now.model, effort: now.effort, applies: Some(applies), auto: switched.auto, plan })
}

pub async fn thread_worker(state: &AppState, caller_thread: Option<i64>, thread_id: i64) -> ServiceResult<serde_json::Value> {
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) reads a thread's worker, and only in its own topic".into()));
    };
    let target = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    if target.topic_id != caller.topic_id {
        return Err(ServiceError::Forbidden(format!("thread {thread_id} is not in your topic; only threads of your own topic")));
    }
    match state.workers.get(thread_id) {
        Some(running) => serde_json::to_value(crate::services::workers::live::snapshot_of(state, &running).await?).map_err(|e| ServiceError::Internal(e.to_string())),
        None => Ok(serde_json::json!({"state": "cold"})),
    }
}

pub const SCRATCH_SUFFIX: &str = " (scratch)";

#[derive(Debug, Serialize, ToSchema)]
pub struct ThreadCreateOut {
    pub dry_run: bool,
    pub changed: bool,
    pub thread_id: Option<i64>,
    pub topic_id: i64,
    pub name: String,
    pub engine: String,
    pub plan: Vec<String>,
}

pub async fn thread_create(state: &AppState, caller_thread: Option<i64>, name: &str, engine: Option<&str>, dry_run: bool) -> ServiceResult<ThreadCreateOut> {
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) adds a thread, and only to its own topic".into()));
    };
    let name = topics::valid_name(name)?;
    if !name.ends_with(SCRATCH_SUFFIX) {
        return Err(ServiceError::BadRequest(format!("the name must end with \"{SCRATCH_SUFFIX}\": agents only add scratch threads")));
    }
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = tq::get_topic(&state.pool, caller.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let engine = engine.unwrap_or(&topic.default_engine).to_string();
    if dry_run {
        if !crate::services::topic_ops::is_engine(&engine) {
            return Err(ServiceError::BadRequest(format!("unknown engine {engine}")));
        }
        if topic.kind != TopicKind::Area.as_str() {
            return Err(ServiceError::BadRequest("threads are added to area topics only".into()));
        }
        if tq::threads_of_topic(&state.pool, topic.id).await?.iter().any(|t| t.title == name) {
            return Err(ServiceError::Conflict("thread exists".into()));
        }
        return Ok(ThreadCreateOut { dry_run: true, changed: false, thread_id: None, topic_id: topic.id, plan: vec![format!("add the thread {name} to {} on {}", topic.name, crate::services::topic_ops::engine_label(&engine))], name, engine });
    }
    topics::create_with_engine(state, &name, TopicKind::Area, Some(topic.id), Some(&engine)).await?;
    let created = tq::threads_of_topic(&state.pool, topic.id).await?.into_iter().find(|t| t.title == name).ok_or(ServiceError::NotFound)?;
    Ok(ThreadCreateOut { dry_run: false, changed: true, thread_id: Some(created.id), topic_id: topic.id, plan: vec![format!("added the thread {name} to {}", topic.name)], name: created.title, engine: created.engine })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(id: i64, name: &str) -> TopicRow {
        TopicRow { id, name: name.into(), kind: "task".into(), state: "active".into(), folder: String::new(), perm_mode: "auto".into(), created: 0, updated: 0, goal: None, notes: None, doc_page: None, private: false, default_engine: "claude-code".into() }
    }

    #[test]
    fn exact_id_and_name_win() {
        let all = vec![topic(1, "dotfiles"), topic(2, "dotfiles-old"), topic(3, "7")];
        assert_eq!(pick_topic(&all, "2").unwrap().name, "dotfiles-old");
        assert_eq!(pick_topic(&all, "dotfiles").unwrap().id, 1);
        assert_eq!(pick_topic(&all, "7").unwrap().id, 3);
        assert_eq!(pick_topic(&all, "DOTFILES").unwrap().id, 1);
    }

    #[test]
    fn a_partial_name_is_ambiguous_never_guessed() {
        let all = vec![topic(1, "dotfiles"), topic(2, "dotfiles-old"), topic(3, "ciel")];
        match pick_topic(&all, "dot") {
            Err(ServiceError::Ambiguous(_, c)) => assert_eq!(c.len(), 2),
            other => panic!("{other:?}"),
        }
        match pick_topic(&all, "cie") {
            Err(ServiceError::Ambiguous(_, c)) => assert_eq!(c.len(), 1),
            other => panic!("{other:?}"),
        }
        assert!(matches!(pick_topic(&all, "zzz"), Err(ServiceError::NotFound)));
        assert!(matches!(pick_topic(&all, " "), Err(ServiceError::BadRequest(_))));
    }

    #[test]
    fn case_clash_is_ambiguous() {
        let all = vec![topic(1, "Foo"), topic(2, "foO")];
        assert!(matches!(pick_topic(&all, "foo"), Err(ServiceError::Ambiguous(..))));
    }

    #[test]
    fn limits_are_clamped() {
        assert_eq!(clamp_limit(None), DEFAULT_LIST);
        assert_eq!(clamp_limit(Some(0)), 1);
        assert_eq!(clamp_limit(Some(10_000)), MAX_LIST);
    }
}
