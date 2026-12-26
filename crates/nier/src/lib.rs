pub mod cli;
pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod http;
pub mod internal;
pub mod platform;
pub mod services;
pub mod util;

pub const BUILD_ID: &str = env!("NIER_BUILD_ID");
pub const BUILD_TIME: i64 = digits(env!("NIER_BUILD_TIME"));

pub fn build_time() -> i64 {
    BUILD_TIME
}

const fn digits(s: &str) -> i64 {
    let b = s.as_bytes();
    let (mut i, mut n) = (0, 0i64);
    while i < b.len() {
        n = n * 10 + (b[i] - b'0') as i64;
        i += 1;
    }
    n
}
pub const API_VERSION: u32 = 1;

use axum::Router;
use axum::routing::{get, post};
use std::sync::Arc;
use utoipa::OpenApi;

#[derive(Clone)]
pub struct AppState {
    pub pool: db::Pool,
    pub config: Arc<config::Config>,
    pub bus: services::stream::Bus,
    pub engine: Arc<dyn engine::Engine>,
    pub sink: Arc<dyn services::bugs::BugSink>,
    pub workers: Arc<services::workers::Registry>,
    pub lanes: Arc<services::delivery::Lanes>,
    pub pending_waiters: Arc<services::pending::Waiters>,
    pub client_token: Arc<String>,
    pub pkexec: Arc<str>,
    pub signin: Arc<dyn services::auth::Signin>,
    pub usage: Arc<dyn services::usage::UsageSource>,
    pub accounts: Arc<services::stats::AccountCache>,
    pub snapshot: Arc<services::mirror_watch::Snapshot>,
    pub laposte: Arc<services::laposte::Hub>,
    pub models: Arc<services::models::Cache>,
    pub update: Arc<services::update::Cache>,
    pub disk: Arc<services::disk::Watch>,
    pub wake_failures: Arc<std::sync::Mutex<std::collections::HashMap<i64, i64>>>,
    pub due_shown: Arc<std::sync::Mutex<std::collections::HashSet<i64>>>,
    pub previews: Arc<services::previews::Previews>,
}

impl AppState {
    pub fn new(pool: db::Pool, config: Arc<config::Config>, engine: Arc<dyn engine::Engine>, sink: Arc<dyn services::bugs::BugSink>) -> Self {
        let signin: Arc<dyn services::auth::Signin> = Arc::new(services::auth::CielSignin::new(config.ciel_url.as_deref()));
        Self {
            client_token: Arc::new(services::auth::random_token()),
            pkexec: Arc::from("pkexec"),
            usage: services::usage::from_config(&config.usage),
            accounts: Arc::new(services::stats::AccountCache::default()),
            snapshot: Arc::new(services::mirror_watch::Snapshot::default()),
            laposte: Arc::new(services::laposte::Hub::default()),
            models: Arc::new(services::models::Cache::default()),
            update: Arc::new(services::update::Cache::default()),
            disk: Arc::new(services::disk::Watch::new(Arc::new(services::disk::StatvfsProbe))),
            wake_failures: Arc::default(),
            due_shown: Arc::default(),
            previews: Arc::new(services::previews::Previews::default()),
            signin, pool, config, bus: services::stream::Bus::default(), engine, sink, workers: Arc::new(services::workers::Registry::default()), lanes: Arc::new(services::delivery::Lanes::default()), pending_waiters: Arc::new(services::pending::Waiters::default()),
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(http::health::get, http::me::get, http::update::get, http::update::start, http::chat::get, http::reader::repos, http::reader::index, http::reader::page, http::reader::search, http::reader::log, http::reader::refresh, http::topics::list, http::topics::create, http::topics::open, http::topics::pause, http::topics::done, http::topics::resume, http::conversation::events, http::conversation::search, http::conversation::search_all, http::stream::get, http::conversation::post_message, http::conversation::retry_message, http::conversation::withdraw_message, http::held::list, http::held::take_back, http::held::send, http::conversation::read, http::conversation::interrupt, http::conversation::background, http::conversation::rewind, http::conversation::resume_full, http::conversation::btw, http::conversation::commands, http::conversation::command, http::pending::list, http::pending::answer, http::auth::ciel, http::workers::snapshot, http::topics::archive, http::topics::unarchive, http::topics::set_kind, http::items::list, http::items::closed, http::items::answer, http::items::preview, http::items::undo, http::items::dismiss, http::items::outbox, http::items::send, http::items::import, http::items::run, http::slots::get, http::slots::put, http::slots::pin, http::subagents::list, http::subagents::transcript, http::topic_ops::mode, http::topic_ops::engine, http::topic_ops::topic_engine, http::topic_ops::engines, http::laposte::status, http::laposte::people, http::laposte::send, http::topic_ops::split, http::topic_ops::model, http::topic_ops::move_thread, http::topic_ops::rename_thread, http::topic_ops::archive_thread, http::topic_ops::unarchive_thread, http::topic_ops::files, http::perm_rules::get, http::perm_rules::remove, http::stats::usage, http::stats::thread_accounts, http::stats::stats, http::stats::warmups, http::sort::propose, http::sort::propose_sessions, http::sort::accept_all, http::sort::runs, http::sort::list, http::sort::accept, http::sort::refuse, http::sort::weekly, http::activity::get, http::tasks::list, http::roadmap::get, http::history::history, http::history::events, http::history::scan, http::dev::root_test, http::topic_files::list, http::topic_files::raw, http::topic_files::preview, http::topic_files::preview_page, http::topic_files::upload, http::topic_files::open, http::topic_files::patch, http::upkeep::retention, http::upkeep::large, http::upkeep::culled, http::sort::applied, http::sort::undo, http::agent::writes::web_list, http::agent::spec::get, http::agent::topics::list, http::agent::topics::get, http::agent::topics::create, http::agent::topics::rename, http::agent::topics::archive, http::agent::topics::merge, http::agent::topics::move_under, http::agent::items::list, http::agent::items::create, http::agent::items::close, http::agent::items::reopen, http::agent::items::update, http::agent::items::owner, http::agent::sort::runs, http::agent::sort::proposals, http::agent::sort::propose, http::agent::sort::propose_sessions, http::agent::sort::accept_all, http::agent::sort::accept, http::agent::sort::refuse, http::agent::sort::applied, http::agent::sort::undo, http::agent::writes::list, http::agent::topics::info, http::agent::topics::folder, http::agent::topics::folder_raw, http::agent::topics::thread_events, http::agent::topics::search_all, http::agent::topics::move_thread, http::agent::topics::move_events, http::agent::topics::rename_thread, http::agent::topics::archive_thread, http::agent::topics::unarchive_thread, http::agent::topics::thread_create, http::agent::topics::thread_engine, http::agent::topics::thread_worker, http::agent::usage::usage, http::agent::usage::stats, http::agent::transcripts::list, http::agent::transcripts::scan, http::agent::transcripts::attach, http::agent::transcripts::cull, http::agent::transcripts::groups_attach, http::agent::scratch::sweep, http::agent::todo::import),
    components(schemas(http::health::HealthOut, http::boot::BootHealthOut, services::boot_status::BootStep, services::boot_status::HealthPhase, services::update::StatusView, services::update::UpdateState, services::update::Phase, http::update::StartedOut, services::me::MeView, http::chat::ChatOut, services::reader::Front, services::reader::RepoInfo, services::reader::ChildPage, services::reader::IndexEntry, services::reader::IndexSection, services::reader::RepoIndex, services::reader::PageView, services::reader::SearchHit, services::reader::CommitView, services::reader::RefreshOut, http::topics::CreateTopic, http::topics::OpenTopic, http::topics::KindIn, services::topics::OpenOut, services::topics::TopicView, services::topics::TopicKind, db::topics::TopicRow, db::topics::ThreadRow, db::events::SearchHit, db::search_all::AllHit, services::conversation::EventView, services::stream::StreamMsg, http::conversation::MessageIn, http::conversation::MessageOut, http::conversation::RewindIn, http::conversation::CommandIn, http::conversation::BtwIn, http::conversation::BtwOut, services::commands::CommandView, services::commands::CommandOut, services::conversation::RewindOut, services::pending::PendingView, services::pending::AnswerIn, services::pending::AnswerOut, services::topics::ThreadView, services::live::WorkerSnapshot, db::held::HeldRow, services::live::WorkerMeta, services::items::ItemView, services::items::ClosedItem, services::items::ItemAnswer, services::items::Selected, services::items::SourceRef, services::items::RunView, services::items::ClosedView, services::pending::Choice, services::slots::SlotsView, http::slots::PutSlots, http::slots::PinIn, services::subagents::SubAgentView, engine::claude_code::subagents::Step, http::topic_ops::ModeIn, http::topic_ops::ModelIn, http::topic_ops::MoveThreadIn, http::topic_ops::ArchiveThreadIn, services::items::ItemResult, services::topic_ops::ModelOut, services::topic_ops::EngineView, services::models::ModelChoice, services::topic_ops::EngineOut, services::routing::SimilarTopic, services::laposte::LaposteView, services::laposte::advice::Advice, services::laposte::StatusView, services::laposte::SentView, services::laposte::wire::Sender, services::laposte::wire::Attachment, services::laposte::wire::Person, http::laposte::LaposteSendIn, http::topic_ops::SplitIn, services::split::SplitPart, services::split::SplitRange, services::split::SplitOut, services::split::SplitTopic, services::perm_rules::PermissionsView, services::perm_rules::RuleView, services::perm_rules::RemovedOut, services::items::ToolView, services::items::WaitView, http::topic_ops::EngineIn, services::usage::UsageView, services::usage::StatsView, services::stats::UsageAccount, services::stats::UsageRow, services::stats::ThreadAccount, services::stats::StatsAccount, services::stats::StatsTopicRow, db::warmups::WarmupRow, db::sort::RunRow, db::sort::ProposalRow, services::sort::ProposalView, services::sort::Edits, services::sort::WeeklyReport, http::dev::RootTestIn, services::activity::ActivityView, services::activity::ActivityTool, services::tasks::TaskLine, services::tasks::TaskState, services::roadmap::Roadmap, services::roadmap::RoadmapChapter, services::roadmap::RoadmapNode, services::roadmap::RoadmapKind, services::roadmap::RoadmapState, services::transcripts::HistoryEntry, services::transcripts::ScanIn, services::transcripts::ScanReport, services::transcripts::Culled, services::topic_files::FileEntry, services::topic_files::Saved, services::topics::InfoPatch, http::topic_files::OpenIn, http::topic_files::PreviewIn, http::topic_files::PreviewOut, db::topics::FolderRow, services::retention::Deletion, services::retention::RetentionReport, services::large_files::LargeMove, services::large_files::LargeReport, services::culled_cleanup::CulledReport, http::upkeep::RetentionIn, http::items::TodoImportIn, services::todo_import::ImportReport, services::todo_import::PlanLine, services::todo_import::Target, services::topic_change::ChangeOut, services::topic_change::UndoOut, services::topic_change::AppliedView, services::sort::AcceptOut, services::sort::AcceptAllLine, http::sort::AcceptAllIn, http::agent::sort::AcceptAllAgentIn, db::agent::WriteRow, services::agent::AgentTopic, services::agent::AgentThread, services::agent::AgentItem, services::agent::ItemOut, services::agent::TopicOut, http::sort::UndoBody, http::agent::topics::CreateIn, http::agent::topics::RenameIn, http::agent::topics::DryRunIn, http::agent::topics::MergeIn, http::agent::topics::MoveIn, http::agent::items::CreateItemIn, http::agent::items::CloseIn, http::agent::items::ReopenIn, http::agent::items::UpdateItemIn, http::agent::items::OwnerIn, http::agent::sort::ProposeIn, http::agent::sort::AcceptIn, http::agent::sort::RefuseIn, http::agent::sort::UndoIn, http::agent::topics::InfoIn, http::agent::topics::MoveThreadIn, http::agent::topics::MoveEventsIn, http::agent::transcripts::ScanBody, http::agent::transcripts::AttachIn, http::agent::transcripts::CullIn, http::agent::transcripts::GroupAttachIn, services::transcript_change::AgentTranscript, services::transcript_change::TranscriptChangeOut, http::agent::scratch::SweepIn, services::scratch_sweep::SweepReport, services::scratch_sweep::SweepEntry, services::scratch_sweep::SweepSkip, services::low_disk::LowDiskReport, services::low_disk::Mode, http::agent::todo::ImportIn))
)]
pub struct ApiDoc;

pub fn api_yaml() -> String {
    ApiDoc::openapi().to_yaml().expect("api.yaml")
}

pub fn router(state: AppState) -> Router {
    let agent = if state.config.mirror { Router::new() } else { http::agent::router(state.clone()) };
    Router::new()
        .route("/api/health", get(http::health::get))
        .route("/auth/ciel", get(http::auth::ciel))
        .merge(preview_routes(&state))
        .merge(person_routes(&state))
        .merge(agent)
        .fallback(http::web::fallback)
        .with_state(state)
}

pub fn extra_router(state: AppState) -> Router {
    Router::new().route("/api/health", get(http::health::get)).merge(preview_routes(&state)).merge(person_routes(&state)).fallback(http::web::fallback).with_state(state)
}

fn task_routes() -> Router<AppState> {
    let tasks = Router::new().route("/api/threads/{id}/tasks", get(http::tasks::list));
    tasks.route("/api/roadmap", get(http::roadmap::get))
}

fn preview_routes(state: &AppState) -> Router<AppState> {
    let mint = Router::new().route("/api/topics/{id}/folder/preview", post(http::topic_files::preview)).layer(axum::middleware::from_fn_with_state(state.clone(), http::auth::require_person));
    Router::new().route("/preview/{token}", get(http::topic_files::preview_page)).merge(mint)
}

fn topic_state_routes() -> Router<AppState> {
    Router::new()
        .route("/api/topics/{id}/archive", post(http::topics::archive))
        .route("/api/topics/{id}/unarchive", post(http::topics::unarchive))
        .route("/api/topics/{id}/kind", post(http::topics::set_kind))
}

fn person_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/api/topics", get(http::topics::list).post(http::topics::create))
        .route("/api/topics/open", post(http::topics::open))
        .route("/api/me", get(http::me::get))
        .route("/api/update", get(http::update::get).post(http::update::start))
        .route("/api/chat", get(http::chat::get))
        .route("/api/reader/repos", get(http::reader::repos))
        .route("/api/reader/{repo}/index", get(http::reader::index))
        .route("/api/reader/{repo}/page", get(http::reader::page))
        .route("/api/reader/{repo}/search", get(http::reader::search))
        .route("/api/reader/{repo}/log", get(http::reader::log))
        .route("/api/reader/{repo}/refresh", post(http::reader::refresh))
        .route("/api/threads/{id}/pause", post(http::topics::pause))
        .route("/api/threads/{id}/done", post(http::topics::done))
        .route("/api/threads/{id}/resume", post(http::topics::resume))
        .route("/api/threads/{id}/events", get(http::conversation::events))
        .route("/api/threads/{id}/messages", post(http::conversation::post_message))
        .route("/api/threads/{id}/messages/{event_id}/retry", post(http::conversation::retry_message))
        .route("/api/threads/{id}/messages/{event_id}", axum::routing::delete(http::conversation::withdraw_message))
        .route("/api/threads/{id}/held", get(http::held::list))
        .route("/api/threads/{id}/held/send", post(http::held::send))
        .route("/api/threads/{id}/held/{held_id}", axum::routing::delete(http::held::take_back))
        .route("/api/threads/{id}/read", post(http::conversation::read))
        .route("/api/threads/{id}/interrupt", post(http::conversation::interrupt))
        .route("/api/threads/{id}/background", post(http::conversation::background))
        .route("/api/threads/{id}/rewind", post(http::conversation::rewind))
        .route("/api/threads/{id}/btw", post(http::conversation::btw))
        .route("/api/threads/{id}/resume-full", post(http::conversation::resume_full))
        .route("/api/threads/{id}/commands", get(http::conversation::commands))
        .route("/api/threads/{id}/command", post(http::conversation::command))
        .route("/api/workers", get(http::workers::snapshot))
        .merge(topic_state_routes())
        .route("/api/items", get(http::items::list))
        .route("/api/items/closed", get(http::items::closed))
        .route("/api/items/{id}/answer", post(http::items::answer))
        .route("/api/items/{id}/preview", get(http::items::preview))
        .route("/api/items/{id}/run", post(http::items::run))
        .route("/api/items/{id}/undo", post(http::items::undo))
        .route("/api/items/{id}/dismiss", post(http::items::dismiss))
        .route("/api/topics/{id}/outbox", get(http::items::outbox))
        .route("/api/topics/{id}/items/send", post(http::items::send))
        .route("/api/todo/import", post(http::items::import))
        .route("/api/slots", get(http::slots::get).put(http::slots::put))
        .route("/api/threads/{id}/subagents", get(http::subagents::list))
        .route("/api/subagents/{id}/transcript", get(http::subagents::transcript))
        .route("/api/threads/{id}/mode", post(http::topic_ops::mode))
        .route("/api/threads/{id}/engine", post(http::topic_ops::engine))
        .route("/api/topics/{id}/engine", post(http::topic_ops::topic_engine))
        .route("/api/engines", get(http::topic_ops::engines))
        .route("/api/laposte", get(http::laposte::status))
        .route("/api/laposte/people", get(http::laposte::people))
        .route("/api/topics/{id}/laposte", post(http::laposte::send))
        .route("/api/threads/{id}/model", post(http::topic_ops::model))
        .route("/api/threads/{id}/move", post(http::topic_ops::move_thread))
        .route("/api/threads/{id}/rename", post(http::topic_ops::rename_thread))
        .route("/api/threads/{id}/archive", post(http::topic_ops::archive_thread))
        .route("/api/threads/{id}/unarchive", post(http::topic_ops::unarchive_thread))
        .route("/api/topics/{id}/split", post(http::topic_ops::split))
        .route("/api/topics/{id}/files", get(http::topic_ops::files))
        .route("/api/topics/{id}/permissions", get(http::perm_rules::get))
        .route("/api/topics/{id}/permissions/{rule_id}", axum::routing::delete(http::perm_rules::remove))
        .route("/api/topics/{id}", axum::routing::patch(http::topic_files::patch))
        .route("/api/topics/{id}/folder", get(http::topic_files::list))
        .route("/api/topics/{id}/folder/raw", get(http::topic_files::raw))
        .route("/api/topics/{id}/folder/open", post(http::topic_files::open))
        .route("/api/topics/{id}/folder/in/{name}", axum::routing::put(http::topic_files::upload).layer(axum::extract::DefaultBodyLimit::max(state.config.upload_max_bytes as usize)))
        .route("/api/upkeep/retention", post(http::upkeep::retention))
        .route("/api/upkeep/large", post(http::upkeep::large))
        .route("/api/upkeep/culled", post(http::upkeep::culled))
        .route("/api/usage", get(http::stats::usage))
        .route("/api/accounts/threads", get(http::stats::thread_accounts))
        .route("/api/stats", get(http::stats::stats))
        .route("/api/threads/{id}/warmups", get(http::stats::warmups))
        .route("/api/sort/propose", post(http::sort::propose))
        .route("/api/sort/sessions/propose", post(http::sort::propose_sessions))
        .route("/api/sort/accept-all", post(http::sort::accept_all))
        .route("/api/sort/weekly", post(http::sort::weekly))
        .route("/api/dev/root-test", post(http::dev::root_test))
        .route("/api/sort/runs", get(http::sort::runs))
        .route("/api/sort/proposals", get(http::sort::list))
        .route("/api/sort/proposals/{id}/accept", post(http::sort::accept))
        .route("/api/sort/proposals/{id}/refuse", post(http::sort::refuse))
        .route("/api/sort/applied", get(http::sort::applied))
        .route("/api/sort/applied/{id}/undo", post(http::sort::undo))
        .route("/api/agent-writes", get(http::agent::writes::web_list))
        .route("/api/threads/{id}/activity", get(http::activity::get))
        .merge(task_routes())
        .route("/api/threads/{id}/history", get(http::history::history))
        .route("/api/transcripts/{id}/events", get(http::history::events))
        .route("/api/transcripts/scan", post(http::history::scan))
        .route("/api/slots/{n}/pin", post(http::slots::pin))
        .route("/api/pending", get(http::pending::list))
        .route("/api/pending/{id}/answer", post(http::pending::answer))
        .route("/api/search", get(http::conversation::search))
        .route("/api/search/all", get(http::conversation::search_all))
        .route("/api/stream", get(http::stream::get))
        .layer(axum::middleware::from_fn_with_state(state.clone(), http::auth::require_person))
}
