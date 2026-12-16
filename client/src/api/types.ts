export type Ms = number;

export interface HealthOut {
  ok: boolean;
  workers: number;
  db: boolean;
  disk_full: boolean;
  disk_free: number;
  delivering: number;
  build: string;
  api: number;
}

export type UpdatePhase = "running" | "done" | "failed" | "rolled_back";

export interface UpdateState {
  state: UpdatePhase;
  build: string;
  step: string;
  error?: string | null;
  at: number;
}

export interface UpdateStatus {
  enabled: boolean;
  current: string;
  latest?: string | null;
  available: boolean;
  state?: UpdateState | null;
}

export type TopicKind = "area" | "task" | "general" | "chat";
export type TopicState = "active" | "paused" | "done" | "archived";
export type ThreadState = "idle" | "working" | "needs-you" | "your-turn" | "paused" | "done";

export type ThreadBase = "active" | "paused" | "done";

export interface ThreadRow {
  id: number;
  topic_id: number;
  parent_thread_id?: number | null;
  title: string;
  state: string;
  depth: number;
  created: Ms;
  archived?: boolean;
  last_activity?: Ms | null;
  engine: string;
  model?: string | null;
  effort?: string | null;
  model_effective?: string | null;
  effort_effective?: string | null;
}

export interface MovedTo {
  topic_id: number;
  thread_id: number;
}

export interface TopicView {
  id: number;
  name: string;
  kind: string;
  state: string;
  folder: string;
  perm_mode: string;
  moved_to?: MovedTo | null;
  created: Ms;
  last_line?: string | null;
  goal?: string | null;
  doc_page?: string | null;
  notes?: string | null;
  open_items?: number;
  blocking_items?: number;
  needs_you?: boolean;
  started?: boolean;
  last_activity?: Ms | null;
  updated: Ms;
  default_engine?: string;
  threads: ThreadRow[];
}

export interface Thread {
  id: number;
  topic_id: number;
  parent_thread_id: number | null;
  title: string;
  base: ThreadBase;
  state: ThreadState;
  last_line: string;
  depth: number;
  archived: boolean;
  last_activity: Ms;
  engine: string;
  model?: string | null;
  effort?: string | null;
  model_effective?: string | null;
  effort_effective?: string | null;
  pending?: boolean;
}

export interface Topic {
  id: number;
  name: string;
  kind: TopicKind;
  state: TopicState;
  folder: string;
  perm_mode: PermMode;
  goal: string;
  doc_page: string;
  notes: string;
  open_items: number;
  needs_you: boolean;
  started: boolean;
  last_activity: Ms;
  threads: Thread[];
  moved_to?: MovedTo | null;
  default_engine: string;
  pending?: boolean;
}

export interface RawEvent {
  id: number;
  thread_id: number;
  seq: number;
  ts: Ms;
  kind: string;
  role: string;
  body: unknown;
}

export type WorkerState = "starting" | "warm" | "working" | "stopping" | "cold" | "dead";

export interface WorkerMeta {
  model_id: string;
  model_name: string;
  effort: string;
  ctx_used: number;
  ctx_size: number;
  ctx_pct: number;
  cache_warm: boolean;
  cache_expires_at: Ms | null;
  cache_until?: Ms | null;
  warm_until?: Ms | null;
  source: "status" | "estimate";
}

export interface ModelOut {
  model: string | null;
  effort: string | null;
  applies: "now" | "after_turn" | "next_start";
}

export interface WorkerSnapshot {
  state: WorkerState;
  turn: boolean;
  meta?: WorkerMeta | null;
  hold?: boolean;
}

export type PermMode = "default" | "accept edits" | "plan" | "auto";

export interface NewTopicIn {
  name: string;
  kind: TopicKind;
  parent_topic?: number;
  engine?: string;
}

export type EventKind =
  | "user_text"
  | "assistant_text"
  | "tool_call"
  | "tool_result"
  | "shell_output"
  | "chip"
  | "system"
  | "flow"
  | "results"
  | "marker";

export interface UserTextBody {
  text: string;
  shell?: boolean;
  queued?: boolean;
  sent_text?: string;
  delivery?: Delivery;
  error?: string;
}
export type Delivery = "sending" | "queued" | "delivered" | "failed";
export interface AssistantTextBody {
  text: string;
}
export interface ToolCallBody {
  call_id: string;
  name: string;
  arg: string;
  agent?: boolean;
}
export interface ToolResultBody {
  call_id: string;
  res: string;
  out: string;
  ok: boolean;
}
export interface ShellOutputBody {
  stdout: string;
  stderr: string;
  cwd: string | null;
}
export interface ChipBody {
  text: string;
  link?: string;
}
export interface SystemBody {
  text: string;
}
export interface MarkerBody {
  kind: string;
  text: string;
  session_id?: string | null;
  context_tokens?: number | null;
  engine?: string | null;
}

export interface ModelChoice {
  id: string;
  label: string;
  group: string;
  provider: string | null;
}

export interface EngineView {
  name: string;
  label: string;
  capabilities: string[];
  models: ModelChoice[];
  efforts: string[];
  default_model: string | null;
  default_effort: string | null;
  models_error: string | null;
}
export interface ResultsBody {
  text: string;
  items: { id: number; line: string }[];
}

export interface FlowBody {
  item_id: number;
  line: string;
  state: "sent" | "pending";
  fail?: boolean;
  log?: string[];
}

export interface EventBodies {
  user_text: UserTextBody;
  assistant_text: AssistantTextBody;
  tool_call: ToolCallBody;
  tool_result: ToolResultBody;
  shell_output: ShellOutputBody;
  chip: ChipBody;
  system: SystemBody;
  flow: FlowBody;
  results: ResultsBody;
  marker: MarkerBody;
}

export type ConversationEvent = {
  [K in EventKind]: {
    id: number;
    thread_id: number;
    seq: number;
    ts: Ms;
    kind: K;
    role: "user" | "assistant" | "system";
    body: EventBodies[K];
  };
}[EventKind];

export interface RewindOut {
  dry_run: boolean;
  hidden: number;
  text: string;
}

export interface CommandView {
  name: string;
  desc: string;
  kind: "nier" | "skill";
  client: boolean;
}
export interface CommandOut {
  done: boolean;
  note?: string | null;
}

export interface SendMessageIn {
  text: string;
  now?: boolean;
}
export interface SendMessageOut {
  event_id?: number;
  held_id?: number;
}
export interface Held {
  id: number;
  text: string;
  created: number;
}

export type ItemKind = string;

export interface Choice {
  id: string;
  label: string;
}

export interface ItemRun {
  state: string;
  exit_code?: number | null;
  log_path?: string | null;
  lines: string[];
}

export interface ItemClosed {
  line: string;
  fail: boolean;
  blocking: boolean;
  log: string[];
}

export interface ItemResult {
  summary: string;
  name?: string | null;
  topic_id?: number | null;
  thread_id?: number | null;
  created?: boolean;
}

export interface ChangeOut {
  id: number | null;
  dry_run: boolean;
  changed: boolean;
  action: string;
  topic_id: number | null;
  summary: string;
  plan: string[];
  hint?: string | null;
}

export interface SplitRangeIn {
  thread_id: number;
  from_event: number;
  to_event?: number;
}

export interface SplitPartIn {
  name: string;
  goal?: string;
  threads?: number[];
  range?: SplitRangeIn;
}

export interface SplitOut {
  id?: number | null;
  dry_run: boolean;
  summary: string;
  plan: string[];
  topics: { topic_id: number; name: string; thread_id: number }[];
}

export interface ChatOut {
  topic_id: number;
  thread_id: number;
}

export interface ItemPreview {
  summary: string;
}

export interface Item {
  id: number;
  kind: ItemKind;
  text: string;
  short: string;
  topic_id: number;
  thread_id: number;
  blocking: boolean;
  created: Ms;
  state?: string;
  choices?: Choice[];
  allow_other?: boolean;
  cmd?: string | null;
  name?: string | null;
  what?: string | null;
  sudo?: boolean;
  body?: string | null;
  selected?: { choice?: string | null; note?: string | null } | null;
  source?: { file: string; line: number } | null;
  topic_closed?: boolean;
  run?: ItemRun | null;
  closed?: ItemClosed | null;
  result?: ItemResult | null;
  questions?: AskQuestion[] | null;
  tool?: ToolInput | null;
  form?: FormPart;
  similar?: SimilarTopic | null;
  lane?: string | null;
  laposte?: LaposteView | null;
  owner?: ItemOwner;
}

export type ItemOwner = "person" | "agent";

export interface ClosedItem {
  id: number;
  kind: ItemKind;
  short: string;
  text: string;
  topic_id: number;
  state: "closed" | "dismissed";
  line: string;
  fail: boolean;
  by: "person" | "agent" | "nier" | null;
  owner: ItemOwner;
  at: Ms;
}

export interface LaposteSender {
  person: string;
  device: string;
  machine: string;
  harness?: string | null;
  conv_title?: string | null;
  mine: boolean;
}

export interface LaposteAttachment {
  name: string;
  mime: string;
  bytes: number;
}

export interface LaposteView {
  mid: string;
  short: string;
  stage: "triage" | "topic";
  from?: LaposteSender | null;
  header?: string | null;
  type?: string | null;
  body: string;
  summary?: string | null;
  attachments: LaposteAttachment[];
  transfer: boolean;
  useful_until?: number | null;
  suggested?: SimilarTopic | null;
  advice?: LaposteAdvice | null;
  replies: string[];
  expired: boolean;
}

/** Haiku's suggested destination for a new La Poste message: a topic (and maybe a thread of it), or a new topic. */
export interface LaposteAdvice {
  topic_id?: number | null;
  topic?: string | null;
  thread_id?: number | null;
  thread?: string | null;
  new_topic?: string | null;
  reason: string;
  /** La Poste could not resume the old conversation: the topic that took its place, not Haiku's guess. */
  resume?: boolean;
}

export type LaposteState = "off" | "connecting" | "live" | "popup" | "down" | "incompatible";

export interface LaposteStatus {
  state: LaposteState;
  detail?: string | null;
}

export interface LapostePerson {
  address: string;
  name: string;
  machines: string[];
  you: boolean;
}

export interface LaposteSent {
  short: string;
  to: string;
}

export type LaposteType = "question" | "info" | "action";

export interface SimilarTopic {
  topic_id: number;
  name: string;
}

export interface ToolInput {
  name: string;
  input: Record<string, unknown>;
}

export interface PermRule {
  id: number;
  rule: string;
}

export interface PermissionsView {
  mode: PermMode;
  rules: PermRule[];
}

export interface AskOption {
  label: string;
  description?: string;
  preview?: string;
}

export interface AskQuestion {
  question: string;
  header?: string;
  options: AskOption[];
  multiSelect?: boolean;
}

export interface FormPart {
  parent: number;
  index: number;
  count: number;
  question: string;
  header: string;
  multi: boolean;
  options: AskOption[];
}

export interface ItemAnswerIn {
  choice?: string;
  note?: string;
  answers?: Record<string, string>;
  topic_id?: number;
  thread_id?: number;
  text?: string;
  until?: number;
}

export interface SearchHit {
  event_id: number;
  thread_id: number;
  topic_id: number;
  seq: number;
  ts: Ms;
  snippet: string;
}

export interface AllHit {
  kind: "topic" | "session" | "message";
  topic_id: number;
  topic_name: string;
  thread_id: number | null;
  thread_title: string | null;
  event_id: number | null;
  seq: number | null;
  transcript_id: number | null;
  ts: Ms;
  snippet: string;
  archived: boolean;
}

export type StreamMessage =
  | { type: "event"; data: { thread_id: number; event: RawEvent } }
  | { type: "worker"; data: { thread_id: number; state: WorkerState } }
  | { type: "pending"; data: { pending_id: number; thread_id: number; kind: string; open: boolean } }
  | { type: "button"; data: { thread_id: number; verb: string; text: string } }
  | { type: "item"; data: Item }
  | { type: "subagents"; data: { thread_id: number; agents: SubAgent[] } }
  | { type: "activity"; data: Activity }
  | { type: "worker_meta"; data: { thread_id: number; meta: WorkerMeta } }
  | { type: "tasks"; data: { thread_id: number; tasks: TaskLine[] } }
  | { type: "snapshot"; data: { as_of: number } }
  | { type: "hello"; data: { build: string; api: number; disk: DiskView } }
  | { type: "disk"; data: DiskView }
  | { type: "lagged"; data: number }
  | { type: "slots"; data: SlotsView }
  | { type: "topics"; data: Record<string, never> }
  | { type: "held"; data: { thread_id: number; items: Held[] } }
  | { type: "delivery"; data: { thread_id: number; event_id: number; state: Delivery; error?: string | null } };

export interface DiskView {
  full: boolean;
  low: boolean;
  free_bytes: number;
  path: string;
}

export interface SlotsView {
  slots: (number | null)[];
  pinned: boolean[];
}

export interface ActivityTool {
  id: string;
  name: string;
  arg: string;
  res: string;
  out: string[];
  running: boolean;
  background: boolean;
}

export interface Activity {
  thread_id: number;
  running: boolean;
  verb: string;
  started: Ms;
  elapsed_ms: number;
  tokens: number;
  queued: number;
  tools: ActivityTool[];
}

export interface ProposalView {
  id: number;
  run_id: number;
  topic_id: number | null;
  topic: string;
  subject?: string;
  group_key?: string | null;
  transcript_ids?: string | null;
  topic_state?: string | null;
  action: string;
  target?: string | null;
  reason: string;
  state: string;
  applied_note?: string | null;
  created: Ms;
  decided?: Ms | null;
}

export interface SubAgent {
  id: string;
  thread_id: number;
  type: string;
  desc: string;
  prompt: string;
  model: string;
  state: "running" | "done" | "failed";
  started: Ms;
  ended: Ms | null;
  tokens: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  background: boolean;
  now: string;
  kind?: "agent" | "shell";
}

export interface SubAgentStep {
  m?: string;
  tool?: string;
  arg?: string;
  res?: string;
  out?: string;
  note?: string;
}

export interface UsageRow {
  l: string;
  p: number;
  r: string;
}
export interface UsageAccount {
  name: string;
  rows: UsageRow[];
}
export interface PoolCap {
  name: string;
  used_pct: number;
  resets_at: number | null;
}
export interface PoolForecast {
  left_accounts: number;
  dry_at: number | null;
  shortfall_pct: number | null;
  holds_with_banked: boolean;
  next_week_needed: number | null;
  next_week_have: number | null;
}
export interface PoolDay {
  ts: number;
  account_pct: number;
  eur: number;
}
export type PoolStatus = "green" | "amber" | "red";
export interface PoolFamily {
  name: string;
  today_pct: number;
  today_eur: number;
  week_pct: number;
  week_eur: number;
  days: PoolDay[];
  serving: number;
  total: number;
  on_credits: number;
  banked: number;
  caps: PoolCap[];
  forecast: PoolForecast | null;
  status: PoolStatus;
  why: string | null;
}
export interface PoolModelCost {
  model: string;
  account_pct: number;
  eur: number;
}
export interface PoolTopicRow {
  family: string;
  name: string;
  account_pct: number;
  eur: number;
  warm_eur: number;
  conversations: number;
  models: PoolModelCost[] | null;
}
export interface PoolDayTopic {
  family: string;
  ts: number;
  name: string;
  account_pct: number;
  eur: number;
}
export interface PoolStats {
  families: PoolFamily[];
  week_start_ms: number;
  pending: boolean;
  topics: PoolTopicRow[];
  day_topics: PoolDayTopic[];
}
export type UsageView = { model: "none" } | { model: "accounts"; accounts: UsageAccount[] } | { model: "pool"; families: PoolFamily[] };

export interface TaskLine {
  id: string;
  state: "done" | "run" | "todo";
  text: string;
  progress?: number | null;
  note?: string | null;
}

export interface StatsTopicRow {
  name: string;
  points: number;
  models: [number, number, number];
  warm_points: number;
}
export interface StatsAccount {
  key: string;
  label: string;
  days: number;
  counter: number;
  outside: number;
  outside_other: number;
  week_start_ms: number;
  week_reset_ms: number;
  month_used: number;
  bonus: number;
  unused: number;
  price_eur: number;
  month_label: string;
  month_end_ms: number;
  topics: StatsTopicRow[];
}
export type StatsView = { model: "none" } | { model: "accounts"; accounts: StatsAccount[] } | { model: "pool"; pool: PoolStats };

export type FolderDir = "in" | "out" | "pending" | "work" | "scratch-out" | "outputs";

export interface FileEntry {
  path: string;
  size: number;
  mtime: Ms;
  dir: string;
  backed_up: boolean;
}

export interface Saved {
  path: string;
  size: number;
}

export interface InfoPatch {
  goal?: string | null;
  notes?: string | null;
  doc_page?: string | null;
}

export interface HistoryEntry {
  transcript_id: number;
  engine: string;
  session_id: string;
  origin: string;
  started: Ms;
  ended?: Ms | null;
  title?: string | null;
  user_msgs: number;
  events: number;
  import_state?: "done" | "settling" | "queued" | "merged";
  last_change?: Ms | null;
  settles_at?: Ms | null;
}

export interface AppliedView {
  id: number;
  action: string;
  actor: string;
  applied: Ms;
  summary: string;
  proposal_id?: number | null;
  target?: string | null;
  topic?: string | null;
  topic_id?: number | null;
  undone?: Ms | null;
}

export interface UndoOut {
  applied_id: number;
  dry_run: boolean;
  undone: boolean;
  changes: string[];
  hint?: string | null;
}

export interface WriteRow {
  id: number;
  ts: Ms;
  key_name: string;
  route: string;
  status: number;
  summary: string;
  applied_id?: number | null;
}

export interface RunRow {
  id: number;
  state: string;
  folders: number;
  created: Ms;
  finished?: Ms | null;
  kind: string;
  topic_id?: number | null;
}

export interface AcceptAllLine {
  proposal_id: number;
  action: string;
  target?: string | null;
  result: string;
}

export interface ReaderFront {
  name?: string | null;
  summary?: string | null;
  status?: string | null;
}

export interface ReaderRepo {
  name: string;
  available: boolean;
  kind: "briques" | "docs" | "nier";
}

export interface ReaderChild {
  path: string;
  title: string;
  summary?: string | null;
}

export interface ReaderEntry {
  path: string;
  title: string;
  summary?: string | null;
  status?: string | null;
  audience?: string | null;
  tools?: string[];
  children: ReaderChild[];
}

export interface ReaderSection {
  id: string;
  title: string;
  entries: ReaderEntry[];
}

export interface ReaderIndex {
  repo: string;
  sections: ReaderSection[];
}

export interface ReaderPage {
  repo: string;
  path: string;
  title: string;
  front?: ReaderFront | null;
  text: string;
  size: number;
  mtime: Ms;
}

export interface ReaderHit {
  path: string;
  title: string;
  snippet?: string | null;
  score: number;
}

export interface ReaderCommit {
  hash: string;
  subject: string;
  date: Ms;
}

export interface ReaderRefresh {
  ok: boolean;
  outcome: string;
}
