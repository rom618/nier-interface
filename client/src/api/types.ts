import type * as G from "./schema.gen";

export type Ms = number;
type With<T, N> = Omit<T, keyof N> & N;

export type HealthOut = G.HealthOut;
export type BootHealthOut = G.BootHealthOut;
export type BootStep = G.BootStep;
export type HealthPhase = G.HealthPhase;
export type UpdatePhase = G.Phase;
export type UpdateState = G.UpdateState;
export interface UpdateStatus { enabled: boolean; current: string; latest?: string | null; available: boolean; state?: UpdateState | null; claude_version?: string | null; checked_with: string; claude_newer: boolean; }

export type TopicKind = G.TopicKind;
export type TopicState = "active" | "paused" | "done" | "archived";
export type ThreadState = "idle" | "working" | "needs-you" | "your-turn" | "paused" | "done";
export type ThreadBase = "active" | "paused" | "done";
export type PermMode = "default" | "accept edits" | "plan" | "auto";
export type WorkerState = "starting" | "warm" | "working" | "stopping" | "cold" | "dead";

export type ThreadRow = With<G.ThreadRow, { archived?: boolean }> & Partial<Pick<G.ThreadView, "last_activity" | "model_effective" | "effort_effective">>;
export type MovedTo = G.MovedTo;
export type TopicView = With<G.TopicView, { private?: boolean; default_engine?: string; threads: ThreadRow[]; open_items?: number; blocking_items?: number; needs_you?: boolean; started?: boolean }>;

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
  bg?: number;
}

export interface Topic {
  id: number;
  name: string;
  kind: TopicKind;
  state: TopicState;
  folder: string;
  scratch?: string;
  home?: string;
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

export type RawEvent = G.EventView;
export type WorkerMeta = With<G.WorkerMeta, { source: "status" | "estimate" }>;
export type ModelOut = With<G.ModelOut, { applies: "now" | "after_turn" | "next_start" }>;
export type WorkerSnapshot = With<G.WorkerSnapshot, { state: WorkerState; meta?: WorkerMeta | null; hold?: boolean }>;
export type NewTopicIn = G.CreateTopic;

export type EventKind = "user_text" | "assistant_text" | "tool_call" | "tool_result" | "shell_output" | "chip" | "system" | "flow" | "results" | "marker";
export type AppSender = G.AppSender;
export type Delivery = "sending" | "queued" | "delivered" | "failed";

export interface UserTextBody { text: string; shell?: boolean; queued?: boolean; sent_text?: string; delivery?: Delivery; error?: string; }
export interface AssistantTextBody { text: string; }
export interface ToolCallBody { call_id: string; name: string; arg: string; agent?: boolean; }
export interface ToolResultBody { call_id: string; res: string; out: string; ok: boolean; }
export interface ShellOutputBody { stdout: string; stderr: string; cwd: string | null; }
export interface ChipBody { text: string; link?: string; }
export interface SystemBody { text: string; }
export interface MarkerBody { kind: string; text: string; session_id?: string | null; context_tokens?: number | null; engine?: string | null; }
export interface ResultsItem { id: number; line: string; script_failed?: boolean; sudo?: boolean; }
export interface ResultsBody { text: string; items: ResultsItem[]; }
export interface FlowBody { item_id: number; line: string; state: "sent" | "pending"; fail?: boolean; log?: string[]; }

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
  } & (K extends "user_text" ? { from_app?: AppSender } : unknown);
}[EventKind];

export type ModelChoice = G.ModelChoice;
export type EngineView = G.EngineView;
export type RewindOut = G.RewindOut;
export type CommandView = With<G.CommandView, { kind: "nier" | "skill" }>;
export type CommandOut = G.CommandOut;
export type SendMessageIn = G.MessageIn;
export type SendMessageOut = With<G.MessageOut, { event_id?: number; held_id?: number }>;
export type Held = G.HeldRow;
export type ItemKind = string;
export type ItemOwner = G.Owner;
export type Choice = G.Choice;
export type ItemRun = G.RunView;
export type ItemClosed = G.ClosedView;
export type ItemResult = G.ItemResult;
export type ChangeOut = G.ChangeOut;
export type SplitRangeIn = G.SplitRange;
export type SplitPartIn = G.SplitPart;
export type SplitOut = G.SplitOut;
export type ChatOut = G.ChatOut;

export interface ItemPreview { summary: string; }

export type Item = With<
  G.ItemView,
  {
    owner?: ItemOwner;
    tool?: ToolInput | null;
    laposte?: LaposteView | null;
    state?: string;
    choices?: Choice[];
    allow_other?: boolean;
    sudo?: boolean;
    topic_closed?: boolean;
    questions?: AskQuestion[] | null;
    form?: FormPart;
  }
>;

export type ClosedItem = With<G.ClosedItem, { state: "closed" | "dismissed"; by: "person" | "agent" | "nier" | null; owner: ItemOwner }>;

export type LaposteSender = G.Sender;
export type LaposteAttachment = G.Attachment;
export type LaposteAdvice = G.Advice;
export type LaposteView = With<G.LaposteView, { stage: "triage" | "topic" }>;
export type LaposteState = "off" | "connecting" | "live" | "popup" | "down" | "incompatible";
export type LaposteStatus = With<G.StatusView, { state: LaposteState }>;
export type LapostePerson = G.Person;
export type LaposteSent = G.SentView;
export type LaposteType = "question" | "info" | "action";
export type SimilarTopic = G.SimilarTopic;
export type ToolInput = With<G.ToolView, { input: Record<string, unknown> }>;
export type PermRule = G.RuleView;
export type PermissionsView = With<G.PermissionsView, { mode: PermMode }>;

export interface AskOption { label: string; description?: string; preview?: string; }

export interface AskQuestion { question: string; header?: string; options: AskOption[]; multiSelect?: boolean; }

export interface FormPart { parent: number; index: number; count: number; question: string; header: string; multi: boolean; options: AskOption[]; }

export type ItemAnswerIn = G.ItemAnswer;
export type SearchHit = G.SearchHit;
export type AllHit = With<
  G.AllHit,
  {
    kind: "topic" | "session" | "message";
    thread_id: number | null;
    thread_title: string | null;
    event_id: number | null;
    seq: number | null;
    transcript_id: number | null;
  }
>;
export type DiskView = G.DiskView;
export type SlotsView = G.SlotsView;
export type ActivityTool = G.ActivityTool;
export type Activity = G.ActivityView;
export type SubAgent = With<G.SubAgentView, { state: "running" | "done" | "failed"; kind?: "agent" | "shell" }>;
export type ProposalView = With<G.ProposalView, { subject?: string }>;
export type SubAgentStep = G.Step;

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
  | { type: "delivery"; data: { thread_id: number; event_id: number; state: Delivery | "read"; error?: string | null } };

export type TaskLine = G.TaskLine;
export type UsageRow = G.UsageRow;
export type UsageAccount = G.UsageAccount;
export type PoolCap = G.PoolCap;
export type PoolForecast = With<G.PoolForecast, { dry_at: number | null; shortfall_pct: number | null; next_week_needed: number | null; next_week_have: number | null }>;
export type PoolDay = G.PoolDay;
export type PoolStatus = G.PoolStatus;
export type PoolFamily = With<G.PoolFamily, { forecast: PoolForecast | null; why: string | null }>;
export type PoolModelCost = G.PoolModelCost;
export type PoolTopicRow = G.PoolTopicRow;
export type PoolDayTopic = G.PoolDayTopic;
export type PoolStats = With<G.PoolStats, { families: PoolFamily[] }>;
export type UsageView = { model: "none" } | { model: "accounts"; accounts: UsageAccount[] } | { model: "pool"; families: PoolFamily[] };
export type StatsTopicRow = With<G.StatsTopicRow, { models: [number, number, number]; cache_write_points?: number }>;
export type StatsAccount = With<G.StatsAccount, { topics: StatsTopicRow[] }>;
export type StatsView = { model: "none" } | { model: "accounts"; accounts: StatsAccount[] } | { model: "pool"; pool: PoolStats };

export type FolderDir = "in" | "out" | "pending" | "work" | "scratch-out" | "outputs";
export type FileEntry = G.FileEntry;
export type Saved = G.Saved;
export type PreviewOut = G.PreviewOut;
export type InfoPatch = G.InfoPatch;
export type HistoryEntry = With<G.HistoryEntry, { import_state?: "done" | "settling" | "queued" | "merged" }>;
export type AppliedView = G.AppliedView;
export type UndoOut = G.UndoOut;
export type WriteRow = G.WriteRow;
export type RunRow = G.RunRow;
export type AcceptAllLine = G.AcceptAllLine;
export type ReaderFront = G.Front;
export type ReaderRepo = With<G.RepoInfo, { kind: "briques" | "docs" | "nier" }>;
export type ReaderChild = G.ChildPage;
export type ReaderEntry = G.IndexEntry;
export type ReaderSection = G.IndexSection;
export type ReaderIndex = G.RepoIndex;
export type ReaderPage = G.PageView;
export interface ReaderHit { path: string; title: string; snippet?: string | null; score: number; }
export type ReaderCommit = G.CommitView;
export type ReaderRefresh = G.RefreshOut;

export type RoadKind = "task" | "question" | "option" | "script" | "gate";
export type RoadState = "done" | "run" | "you" | "ready" | "lock" | "skip" | "gate";

export interface RoadNode {
  id: string;
  item_id: number | null;
  kind: RoadKind;
  text: string;
  state: RoadState;
  sub: string | null;
  at: Ms | null;
  after: string[];
  topic_id: number;
  thread_id: number | null;
  event_id: number | null;
}

export interface RoadChapter {
  topic_id: number;
  name: string;
  done: number;
  total: number;
  nodes: RoadNode[];
  loose: RoadNode[];
}

export interface Roadmap {
  chapters: RoadChapter[];
}
