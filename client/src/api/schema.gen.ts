// Generated from the server's OpenAPI document. Do not edit.
// Regenerate: UPDATE_SCHEMA_TS=1 cargo test -p nier --test schema_ts

export interface AcceptAllAgentIn {
  dry_run?: boolean;
  run_id?: number | null;
}

export interface AcceptAllIn {
  dry_run?: boolean;
  run_id?: number | null;
}

export interface AcceptAllLine {
  action: string;
  proposal_id: number;
  result: string;
  target?: string | null;
}

export interface AcceptIn {
  action?: string | null;
  dry_run?: boolean;
  target?: string | null;
}

export interface AcceptOut {
  change: ChangeOut;
  dry_run: boolean;
  proposal_id: number;
  state: string;
}

export interface ActivityTool {
  arg: string;
  background: boolean;
  id: string;
  name: string;
  out: string[];
  res: string;
  running: boolean;
}

export interface ActivityView {
  catch_up?: CatchUpProgress | null;
  elapsed_ms: number;
  queued: number;
  running: boolean;
  started: number;
  thread_id: number;
  tokens: number;
  tools: ActivityTool[];
  verb: string;
}

export interface Advice {
  new_topic?: string | null;
  reason: string;
  resume?: boolean;
  thread?: string | null;
  thread_id?: number | null;
  topic?: string | null;
  topic_id?: number | null;
}

export interface AgentItem {
  after_item?: number | null;
  blocking: boolean;
  closed_line?: string | null;
  created: number;
  due: boolean;
  id: number;
  kind: string;
  not_before?: number | null;
  owner: string;
  short: string;
  state: string;
  text: string;
  topic_id?: number | null;
}

export interface AgentThread {
  archived: boolean;
  id: number;
  last_activity?: number | null;
  state: string;
  title: string;
}

export interface AgentTopic {
  blocking_items: number;
  default_engine: string;
  doc_page?: string | null;
  goal?: string | null;
  id: number;
  kind: string;
  last_activity?: number | null;
  last_line?: string | null;
  moved_to?: MovedTo | null;
  name: string;
  needs_you: boolean;
  notes?: string | null;
  open_items: number;
  started: boolean;
  state: string;
  threads: AgentThread[];
  updated: number;
}

export interface AgentTranscript {
  bytes: number;
  cull_reason?: string | null;
  ended?: number | null;
  engine: string;
  first_user: string[];
  id: number;
  origin: string;
  session_id: string;
  start_cwd?: string | null;
  started: number;
  state: string;
  thread_id?: number | null;
  title?: string | null;
  topic_id?: number | null;
  user_msgs: number;
}

export interface AllHit {
  archived: boolean;
  event_id?: number | null;
  kind: string;
  seq?: number | null;
  snippet: string;
  thread_id?: number | null;
  thread_title?: string | null;
  topic_id: number;
  topic_name: string;
  transcript_id?: number | null;
  ts: number;
}

export interface AnswerIn {
  allow?: boolean | null;
  answers?: ({ [key: string]: string }) | null;
  choice?: string | null;
  text?: string | null;
}

export interface AnswerOut {
  answered: boolean;
  delivered: boolean;
}

export type AppSender = { kind: "agent"; thread: string; thread_id: number; topic: string; topic_id: number } | { kind: "laposte"; sender?: string | null } | { kind: "app" };

export interface AppliedView {
  action: string;
  actor: string;
  applied: number;
  id: number;
  proposal_id?: number | null;
  summary: string;
  target?: string | null;
  topic?: string | null;
  topic_id?: number | null;
  undone?: number | null;
}

export interface ArchiveThreadIn {
  dry_run?: boolean;
}

export interface AttachIn {
  dry_run?: boolean;
  thread?: string | null;
  topic: string;
}

export interface Attachment {
  bytes: number;
  mime: string;
  name: string;
}

export interface BootHealthOut {
  api: number;
  build: string;
  done?: number | null;
  error: string;
  io?: number | null;
  ok: boolean;
  pending?: number[];
  phase: HealthPhase;
  pid: number;
  since: number;
  step: BootStep;
  total?: number | null;
}

export type BootStep = "open" | "backup" | "migrate" | "startup";

export interface BtwIn {
  question: string;
}

export interface BtwOut {
  answer: string;
}

export interface CatchUpProgress {
  done: number;
  total: number;
}

export interface ChangeOut {
  action: string;
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  plan: string[];
  summary: string;
  topic_id?: number | null;
  transcript_ids?: number[];
}

export interface ChatOut {
  thread_id: number;
  topic_id: number;
}

export interface ChildPage {
  path: string;
  summary?: string | null;
  title: string;
}

export interface Choice {
  id: string;
  label: string;
}

export interface CloseIn {
  dry_run?: boolean;
  note?: string | null;
}

export interface ClosedItem {
  at: number;
  by?: string | null;
  can_run_again: boolean;
  fail: boolean;
  id: number;
  kind: string;
  line: string;
  owner: string;
  short: string;
  state: string;
  sudo: boolean;
  text: string;
  topic_id: number;
}

export interface ClosedView {
  blocking: boolean;
  fail: boolean;
  line: string;
  log: string[];
}

export interface CommandIn {
  arg?: string | null;
  name: string;
}

export interface CommandOut {
  done: boolean;
  note?: string | null;
}

export interface CommandView {
  client: boolean;
  desc: string;
  kind: string;
  name: string;
}

export interface CommitView {
  date: number;
  hash: string;
  subject: string;
}

export interface CreateIn {
  dry_run?: boolean;
  engine?: string | null;
  goal?: string | null;
  kind: string;
  name: string;
  state?: string | null;
}

export interface CreateItemIn {
  after_item?: number | null;
  dry_run?: boolean;
  kind: string;
  not_before?: string | null;
  owner: Owner;
  text: string;
  topic: string;
}

export interface CreateTopic {
  engine?: string | null;
  kind: TopicKind;
  name: string;
  parent_topic?: number | null;
}

export interface CullIn {
  dry_run?: boolean;
  reason: string;
}

export interface Culled {
  aborted: number;
  empty: number;
  internal: number;
  mirror: number;
}

export interface CulledReport {
  bytes: number;
  dry_run: boolean;
  files: number;
  sessions: number;
  skipped: number;
}

export interface DefaultEngineOut {
  default_engine: string;
}

export interface Deletion {
  age_days: number;
  path: string;
  topic_id: number;
}

export interface DiskView {
  free_bytes: number;
  full: boolean;
  low: boolean;
  path: string;
}

export interface DryRunIn {
  dry_run?: boolean;
}

export interface Edits {
  action?: string | null;
  target?: string | null;
}

export interface EngineIn {
  engine: string;
}

export interface EngineOut {
  applies: string;
  auto: boolean;
  engine: string;
}

export interface EngineView {
  capabilities: string[];
  default_effort?: string | null;
  default_model?: string | null;
  efforts: string[];
  label: string;
  models: ModelChoice[];
  models_error?: string | null;
  name: string;
}

export interface EventView {
  body: unknown;
  from_app?: AppSender | null;
  id: number;
  kind: string;
  role: string;
  seq: number;
  thread_id: number;
  ts: number;
}

export interface FileEntry {
  backed_up: boolean;
  dir: string;
  mtime: number;
  path: string;
  size: number;
}

export interface FolderRow {
  id: number;
  kind: string;
  moved_at?: number | null;
  path: string;
  topic_id: number;
}

export interface Front {
  name?: string | null;
  status?: string | null;
  summary?: string | null;
}

export interface GroupAttachIn {
  dry_run?: boolean;
  group: string;
  thread?: string | null;
  topic: string;
}

export interface HealthOut {
  api: number;
  as_of?: number | null;
  build: string;
  db: boolean;
  delivering: number;
  disk_free: number;
  disk_full: boolean;
  mirror?: boolean | null;
  ok: boolean;
  phase: HealthPhase;
  pid: number;
  workers: number;
}

export type HealthPhase = "migrating" | "ready";

export interface HeldRow {
  created: number;
  id: number;
  text: string;
}

export interface HistoryEntry {
  ended?: number | null;
  engine: string;
  events: number;
  import_state: string;
  last_change?: number | null;
  origin: string;
  session_id: string;
  settles_at?: number | null;
  started: number;
  title?: string | null;
  transcript_id: number;
  user_msgs: number;
}

export interface ImportIn {
  dry_run?: boolean;
  map?: { [key: string]: string };
}

export interface ImportReport {
  added: number;
  adopted: number;
  created_topics: number;
  dry_run: boolean;
  lines: PlanLine[];
  skipped_other_owner: number;
}

export interface IndexEntry {
  audience?: string | null;
  children: ChildPage[];
  path: string;
  status?: string | null;
  summary?: string | null;
  title: string;
  tools: string[];
}

export interface IndexSection {
  entries: IndexEntry[];
  id: string;
  title: string;
}

export interface InfoIn {
  doc_page?: string | null;
  dry_run?: boolean;
  goal?: string | null;
  notes?: string | null;
}

export interface InfoPatch {
  doc_page?: string | null;
  goal?: string | null;
  notes?: string | null;
}

export interface ItemAnswer {
  answers?: ({ [key: string]: string }) | null;
  choice?: string | null;
  note?: string | null;
  text?: string | null;
  thread_id?: number | null;
  topic_id?: number | null;
  until?: number | null;
}

export interface ItemOut {
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  item?: AgentItem | null;
  plan?: string[];
}

export interface ItemResult {
  created: boolean;
  name?: string | null;
  summary: string;
  thread_id?: number | null;
  topic_id?: number | null;
}

export interface ItemView {
  after: number[];
  allow_other: boolean;
  blocking: boolean;
  body?: string | null;
  choices: Choice[];
  closed?: ClosedView | null;
  cmd?: string | null;
  created: number;
  event_id?: number | null;
  id: number;
  kind: string;
  lane?: string | null;
  laposte?: LaposteView | null;
  name?: string | null;
  origin?: string | null;
  owner: string;
  plain?: string | null;
  plan?: string | null;
  preface?: string | null;
  progress?: number | null;
  questions?: unknown;
  result?: ItemResult | null;
  run?: RunView | null;
  run_note?: string | null;
  selected?: Selected | null;
  short: string;
  similar?: SimilarTopic | null;
  source?: SourceRef | null;
  state: string;
  sudo: boolean;
  task_note?: string | null;
  task_state?: TaskState | null;
  text: string;
  thread_id: number;
  tool?: ToolView | null;
  topic_closed: boolean;
  topic_id: number;
  wait?: WaitView | null;
  what?: string | null;
}

export interface KindIn {
  kind: TopicKind;
}

export interface LaposteSendIn {
  body: string;
  to: string;
  type: string;
}

export interface LaposteView {
  advice?: Advice | null;
  attachments: Attachment[];
  body: string;
  expired?: boolean;
  from?: Sender | null;
  header?: string | null;
  mid: string;
  replies: string[];
  short: string;
  stage: string;
  suggested?: SimilarTopic | null;
  summary?: string | null;
  transfer: boolean;
  type?: string | null;
  useful_until?: number | null;
}

export interface LargeMove {
  path: string;
  size: number;
  status: string;
  to: string;
  topic_id: number;
}

export interface LargeReport {
  bytes: number;
  dry_run: boolean;
  moved: number;
  moves: LargeMove[];
}

export interface LowDiskReport {
  dry_run: boolean;
  entries: SweepEntry[];
  errors: number;
  free_before: number;
  freed: number;
  kept_live: number;
  kept_process: number;
  kept_recent: number;
  mode: Mode;
  not_needed: number;
  removed: number;
  skipped: SweepSkip[];
}

export interface MeView {
  as_of?: number | null;
  host_label?: string | null;
  mirror: boolean;
  read_only: boolean;
}

export interface MergeIn {
  dry_run?: boolean;
  into: string;
}

export interface MessageIn {
  client_id?: string | null;
  now?: boolean | null;
  text: string;
}

export interface MessageOut {
  event_id?: number | null;
  held_id?: number | null;
  overtaken?: number[];
}

export type Mode = "low" | "urgent" | "size";

export interface ModeIn {
  mode: string;
}

export interface ModelChoice {
  group: string;
  id: string;
  label: string;
  provider?: string | null;
}

export interface ModelIn {
  effort?: string | null;
  model?: string | null;
}

export interface ModelOut {
  applies: string;
  effort?: string | null;
  model?: string | null;
}

export interface MoveEventsIn {
  dry_run?: boolean;
  from_event: number;
  to_event?: number | null;
  to_thread: number;
}

export interface MoveIn {
  area: string;
  dry_run?: boolean;
  thread_name?: string | null;
}

export interface MoveThreadIn {
  dry_run?: boolean;
  to: string;
}

export interface MovedTo {
  thread_id: number;
  topic_id: number;
}

export interface OpenIn {
  path: string;
}

export interface OpenOut {
  created: boolean;
  folder: string;
  id: number;
  live_worker: boolean;
}

export interface OpenTopic {
  create?: boolean;
  name: string;
}

export type Owner = "person" | "agent";

export interface OwnerIn {
  dry_run?: boolean;
  owner: Owner;
}

export interface PageView {
  front?: Front | null;
  mtime: number;
  path: string;
  repo: string;
  size: number;
  text: string;
  title: string;
}

export interface PendingView {
  allow_other: boolean;
  choices: Choice[];
  created: number;
  id: number;
  kind: string;
  needs_you: boolean;
  payload: unknown;
  summary: string;
  thread_id: number;
}

export interface PermissionsView {
  mode: string;
  rules: RuleView[];
}

export interface Person {
  address: string;
  machines: string[];
  name: string;
  you: boolean;
}

export type Phase = "running" | "done" | "failed" | "rolled_back";

export interface PinIn {
  pinned: boolean;
}

export interface PlanLine {
  action: string;
  file: string;
  kind: string;
  line: number;
  skipped?: string | null;
  target: Target;
  text: string;
}

export interface PoolCap {
  name: string;
  resets_at?: number | null;
  used_pct: number;
}

export interface PoolDay {
  account_pct: number;
  eur: number;
  ts: number;
}

export interface PoolDayTopic {
  account_pct: number;
  eur: number;
  family: string;
  name: string;
  ts: number;
}

export interface PoolFamily {
  banked: number;
  caps: PoolCap[];
  days: PoolDay[];
  forecast?: PoolForecast | null;
  name: string;
  on_credits: number;
  serving: number;
  status: PoolStatus;
  today_eur: number;
  today_pct: number;
  total: number;
  week_eur: number;
  week_pct: number;
  why?: string | null;
}

export interface PoolForecast {
  dry_at?: number | null;
  holds_with_banked: boolean;
  left_accounts: number;
  next_week_have?: number | null;
  next_week_needed?: number | null;
  shortfall_pct?: number | null;
}

export interface PoolModelCost {
  account_pct: number;
  eur: number;
  model: string;
}

export interface PoolStats {
  day_topics: PoolDayTopic[];
  families: PoolFamily[];
  pending: boolean;
  topics: PoolTopicRow[];
  week_start_ms: number;
}

export type PoolStatus = "green" | "amber" | "red";

export interface PoolTopicRow {
  account_pct: number;
  conversations: number;
  eur: number;
  family: string;
  models?: (PoolModelCost[]) | null;
  name: string;
  warm_eur: number;
}

export interface PreviewIn {
  path: string;
}

export interface PreviewOut {
  url: string;
}

export interface ProposalRow {
  action: string;
  applied_note?: string | null;
  created: number;
  decided?: number | null;
  group_key?: string | null;
  id: number;
  reason: string;
  run_id: number;
  state: string;
  subject: string;
  target?: string | null;
  topic_id?: number | null;
  topic_state?: string | null;
  transcript_ids?: string | null;
}

export type ProposalView = ProposalRow & ({ topic: string });

export interface ProposeIn {
  dry_run?: boolean;
}

export interface PutSlots {
  slots: (number | null)[];
}

export interface ReadIn {
  seq?: number | null;
}

export interface RefreshOut {
  ok: boolean;
  outcome: string;
}

export interface RefuseIn {
  dry_run?: boolean;
  reason?: string | null;
}

export interface RemovedOut {
  applies: string;
  removed: boolean;
}

export interface RenameIn {
  dry_run?: boolean;
  name: string;
}

export interface RenameThreadIn {
  dry_run?: boolean;
  title: string;
}

export interface ReopenIn {
  dry_run?: boolean;
}

export interface RepoIndex {
  repo: string;
  sections: IndexSection[];
}

export interface RepoInfo {
  available: boolean;
  kind: string;
  name: string;
}

export interface RetentionIn {
  dry_run?: boolean | null;
}

export interface RetentionReport {
  deletions: Deletion[];
  dry_run: boolean;
}

export interface RewindIn {
  dry_run?: boolean;
  event_id: number;
}

export interface RewindOut {
  dry_run: boolean;
  hidden: number;
  text: string;
}

export interface Roadmap {
  chapters: RoadmapChapter[];
}

export interface RoadmapChapter {
  done: number;
  loose: RoadmapNode[];
  name: string;
  nodes: RoadmapNode[];
  topic_id: number;
  total: number;
}

export type RoadmapKind = "task" | "question" | "option" | "script" | "gate";

export interface RoadmapNode {
  after: string[];
  at?: number | null;
  event_id?: number | null;
  id: string;
  item_id?: number | null;
  kind: RoadmapKind;
  state: RoadmapState;
  sub?: string | null;
  text: string;
  thread_id?: number | null;
  topic_id: number;
}

export type RoadmapState = "done" | "run" | "you" | "ready" | "lock" | "skip" | "gate";

export interface RootTestIn {
  topic: string;
}

export interface RuleView {
  id: number;
  rule: string;
}

export interface RunRow {
  created: number;
  finished?: number | null;
  folders: number;
  id: number;
  kind: string;
  state: string;
  topic_id?: number | null;
}

export interface RunView {
  exit_code?: number | null;
  lines: string[];
  log_path?: string | null;
  state: string;
}

export interface Saved {
  path: string;
  size: number;
}

export interface ScanBody {
  dry_run?: boolean;
}

export interface ScanIn {
  dry_run?: boolean;
}

export interface ScanReport {
  culled: Culled;
  dry_run: boolean;
  found: number;
  imported_events: number;
  job: number;
  linked: number;
  redacted_events: number;
  unsorted_groups: number;
}

export interface SearchHit {
  event_id: number;
  seq: number;
  snippet: string;
  thread_id: number;
  topic_id: number;
  ts: number;
}

export interface Selected {
  choice?: string | null;
  note?: string | null;
}

export interface Sender {
  conv_title?: string | null;
  device: string;
  harness?: string | null;
  machine: string;
  mine: boolean;
  person: string;
}

export interface SentView {
  short: string;
  to: string;
}

export interface SimilarTopic {
  name: string;
  topic_id: number;
}

export interface SlotsView {
  pinned: boolean[];
  slots: (number | null)[];
}

export interface SourceRef {
  file: string;
  line: number;
}

export interface SplitIn {
  dry_run?: boolean;
  parts: SplitPart[];
}

export interface SplitOut {
  dry_run: boolean;
  id?: number | null;
  plan: string[];
  summary: string;
  topics: SplitTopic[];
}

export interface SplitPart {
  goal?: string | null;
  name: string;
  range?: SplitRange | null;
  threads?: number[];
}

export interface SplitRange {
  from_event: number;
  thread_id: number;
  to_event?: number | null;
}

export interface SplitTopic {
  name: string;
  thread_id: number;
  topic_id: number;
}

export interface StartedOut {
  started: boolean;
}

export interface StatsAccount {
  bonus: number;
  counter: number;
  days: number;
  key: string;
  label: string;
  month_end_ms: number;
  month_label: string;
  month_used: number;
  outside: number;
  outside_other: number;
  price_eur: number;
  topics: StatsTopicRow[];
  unused: number;
  week_reset_ms: number;
  week_start_ms: number;
}

export interface StatsTopicRow {
  cache_write_points: number;
  models: number[];
  name: string;
  points: number;
  warm_points: number;
}

export type StatsView = { model: "none" } | { accounts: StatsAccount[]; model: "accounts" } | { model: "pool"; pool: PoolStats };

export interface StatusView {
  detail?: string | null;
  state: string;
}

export interface Step {
  arg?: string | null;
  m?: string | null;
  note?: string | null;
  out?: string | null;
  res?: string | null;
  tool?: string | null;
}

export type StreamMsg = { event: EventView; thread_id: number; type: "event" } | { state: string; thread_id: number; type: "worker" } | { kind: string; open: boolean; pending_id: number; thread_id: number; type: "pending" } | { text: string; thread_id: number; type: "button"; verb: string } | ItemView & ({ type: "item" }) | { agents: SubAgentView[]; thread_id: number; type: "subagents" } | ActivityView & ({ type: "activity" }) | { pinned: boolean[]; slots: (number | null)[]; type: "slots" } | { error?: string | null; event_id: number; state: string; thread_id: number; type: "delivery" } | { meta: WorkerMeta; thread_id: number; type: "worker_meta" } | { items: HeldRow[]; thread_id: number; type: "held" } | { tasks: TaskLine[]; thread_id: number; type: "tasks" } | { as_of: number; type: "snapshot" } | { type: "topics" } | { free_bytes: number; full: boolean; low: boolean; path: string; type: "disk" } | { api: number; build: string; disk: DiskView; type: "hello" };

export interface SubAgentView {
  active_ms: number;
  active_until?: number | null;
  background: boolean;
  cache_read_tokens: number;
  cache_write_tokens: number;
  depth: number;
  desc: string;
  effort: string;
  ended?: number | null;
  id: string;
  input_tokens: number;
  kind: string;
  last_active: number;
  model: string;
  now: string;
  output_tokens: number;
  parent?: string | null;
  prompt: string;
  started: number;
  state: string;
  thread_id: number;
  tokens: number;
  turns: number;
  type: string;
}

export interface SweepEntry {
  bytes: number;
  kind: string;
  path: string;
  status: string;
  topic_id: number;
}

export interface SweepIn {
  dry_run?: boolean;
  low_disk?: boolean;
}

export interface SweepReport {
  asked: number;
  bytes: number;
  dry_run: boolean;
  entries: SweepEntry[];
  errors: number;
  skipped: SweepSkip[];
  targets: number;
  worktrees: number;
}

export interface SweepSkip {
  path: string;
  reason: string;
  topic_id: number;
}

export interface Target {
  general: boolean;
  new_topic?: string | null;
  topic_id?: number | null;
}

export interface TaskLine {
  id: string;
  note?: string | null;
  progress?: number | null;
  state: TaskState;
  text: string;
}

export type TaskState = "todo" | "run" | "done";

export interface ThreadAccount {
  account?: string | null;
  last_at?: number | null;
  next?: string | null;
  reason?: string | null;
  sticky_until?: number | null;
  thread_id: number;
}

export interface ThreadCreateIn {
  dry_run?: boolean;
  engine?: string | null;
  name: string;
}

export interface ThreadCreateOut {
  changed: boolean;
  dry_run: boolean;
  engine: string;
  name: string;
  plan: string[];
  thread_id?: number | null;
  topic_id: number;
}

export interface ThreadEngineIn {
  dry_run?: boolean;
  effort?: string | null;
  engine: string;
  model?: string | null;
}

export interface ThreadEngineOut {
  applies?: string | null;
  auto: boolean;
  changed: boolean;
  dry_run: boolean;
  effort?: string | null;
  engine: string;
  model?: string | null;
  plan: string[];
  thread_id: number;
}

export interface ThreadRow {
  archived: boolean;
  created: number;
  depth: number;
  effort?: string | null;
  engine: string;
  id: number;
  model?: string | null;
  parent_thread_id?: number | null;
  state: string;
  title: string;
  topic_id: number;
}

export type ThreadView = ThreadRow & ({ effort_effective?: string | null; last_activity?: number | null; live: string; model_effective?: string | null });

export interface TodoImportIn {
  dry_run?: boolean | null;
  map?: ({ [key: string]: string }) | null;
}

export interface ToolView {
  input: unknown;
  name: string;
}

export type TopicKind = "area" | "task" | "general" | "chat";

export interface TopicOut {
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  plan?: string[];
  topic?: AgentTopic | null;
}

export interface TopicRow {
  created: number;
  default_engine: string;
  doc_page?: string | null;
  folder: string;
  goal?: string | null;
  id: number;
  kind: string;
  name: string;
  notes?: string | null;
  perm_mode: string;
  private: boolean;
  state: string;
  updated: number;
}

export type TopicView = TopicRow & ({ blocking_items: number; home: string; last_activity?: number | null; last_line?: string | null; moved_to?: MovedTo | null; needs_you: boolean; open_items: number; scratch: string; started: boolean; threads: ThreadView[] });

export interface TranscriptChangeOut {
  action: string;
  changed: boolean;
  dry_run: boolean;
  hint?: string | null;
  id?: number | null;
  plan: string[];
  summary: string;
  transcript_ids: number[];
}

export interface UndoBody {
  dry_run?: boolean;
}

export interface UndoIn {
  dry_run?: boolean;
}

export interface UndoOut {
  applied_id: number;
  changes: string[];
  dry_run: boolean;
  hint?: string | null;
  undone: boolean;
}

export interface UpdateItemIn {
  after_item?: number | null;
  dry_run?: boolean;
  not_before?: string | null;
  text?: string | null;
  topic?: string | null;
}

export interface UpdateState {
  at: number;
  build: string;
  error?: string | null;
  state: Phase;
  step: string;
}

export interface UsageAccount {
  name: string;
  rows: UsageRow[];
}

export interface UsageRow {
  l: string;
  p: number;
  r: string;
}

export type UsageView = { model: "none" } | { accounts: UsageAccount[]; model: "accounts" } | { families: PoolFamily[]; model: "pool" };

export interface WaitView {
  after_item?: number | null;
  due: boolean;
  not_before?: number | null;
  text: string;
}

export interface WarmupRow {
  cache_read: number;
  id: number;
  input: number;
  ok: boolean;
  output: number;
  reason?: string | null;
  session_id: string;
  thread_id: number;
  topic_id: number;
  ts: number;
}

export interface WeeklyReport {
  archive: number;
  merges: number;
  new_folders: number;
  run_id?: number | null;
  worker_run?: number | null;
}

export interface WorkerMeta {
  cache_expires_at?: number | null;
  cache_until?: number | null;
  cache_warm: boolean;
  ctx_pct: number;
  ctx_size: number;
  ctx_used: number;
  effort: string;
  model_id: string;
  model_name: string;
  source?: string;
  warm_until?: number | null;
}

export interface WorkerSnapshot {
  bg: number;
  hold: boolean;
  meta: WorkerMeta;
  state: string;
  turn: boolean;
}

export interface WriteRow {
  applied_id?: number | null;
  id: number;
  key_name: string;
  route: string;
  status: number;
  summary: string;
  ts: number;
}
