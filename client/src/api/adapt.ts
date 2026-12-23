import type {
  ConversationEvent,
  PermMode,
  RawEvent,
  Thread,
  ThreadBase,
  ThreadRow,
  Topic,
  TopicKind,
  TopicState,
  TopicView,
} from "./types";
import { byActivity } from "../logic/threads";
import { outageText } from "../logic/disk";

const PERM_MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];

export function adaptThread(row: ThreadRow, lastLine = ""): Thread {
  const base: ThreadBase = row.state === "paused" ? "paused" : row.state === "done" ? "done" : "active";
  return {
    id: row.id,
    topic_id: row.topic_id,
    parent_thread_id: row.parent_thread_id ?? null,
    title: row.title,
    base,
    state: base === "active" ? "idle" : base,
    last_line: lastLine,
    depth: row.depth,
    archived: row.archived === true,
    last_activity: row.last_activity ?? row.created ?? 0,
    engine: row.engine,
    model: row.model ?? null,
    effort: row.effort ?? null,
    model_effective: row.model_effective ?? null,
    effort_effective: row.effort_effective ?? null,
  };
}

export function adaptTopic(v: TopicView): Topic {
  const kinds: TopicKind[] = ["area", "task", "general", "chat"];
  const states: TopicState[] = ["active", "paused", "done", "archived"];
  return {
    id: v.id,
    name: v.name,
    kind: kinds.includes(v.kind as TopicKind) ? (v.kind as TopicKind) : "task",
    state: states.includes(v.state as TopicState) ? (v.state as TopicState) : "active",
    folder: v.folder,
    scratch: v.scratch,
    home: v.home,
    perm_mode: PERM_MODES.includes(v.perm_mode as PermMode) ? (v.perm_mode as PermMode) : "auto",
    goal: v.goal ?? "",
    doc_page: v.doc_page ?? "",
    notes: v.notes ?? "",
    open_items: v.open_items ?? 0,
    needs_you: v.needs_you ?? false,
    started: v.started ?? true,
    last_activity: v.last_activity ?? v.updated ?? 0,
    threads: byActivity(v.threads.map((t) => adaptThread(t, v.last_line ?? ""))),
    moved_to: v.moved_to ?? null,
    default_engine: v.default_engine ?? "claude-code",
  };
}

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (v && typeof v === "object" ? (v as Obj) : {});
const str = (v: unknown): string => (typeof v === "string" ? v : v === undefined || v === null ? "" : JSON.stringify(v));

const MAIN_ARG_KEYS = ["CommandLine", "command", "cmd", "AbsolutePath", "TargetFile", "Path", "DirectoryPath", "SearchPath", "file_path", "path", "Url", "url", "Query", "query", "pattern"];

export function toolArg(name: string, input: unknown): string {
  const i = obj(input);
  if (name === "Bash") return str(i.command);
  if (name === "Read" || name === "Edit" || name === "Write" || name === "MultiEdit") return str(i.file_path);
  if (name === "Grep") return str(i.pattern);
  if (name === "Glob") return str(i.pattern);
  if (name === "Agent" || name === "Task") return str(i.description ?? i.prompt);
  const key = MAIN_ARG_KEYS.find((k) => typeof i[k] === "string" && i[k]);
  if (key) return str(i[key]);
  const flat = Object.values(i)
    .filter((x) => typeof x === "string")
    .join(" ");
  return flat || (Object.keys(i).length ? JSON.stringify(i) : "");
}

export function resultSummary(content: string): string {
  const lines = content.split("\n").filter((l) => l.length).length;
  if (!content) return "no output";
  if (lines <= 1) return content.length > 40 ? `${content.slice(0, 37)}...` : content;
  return `${lines} lines`;
}

const DELIVERIES = ["sending", "queued", "delivered", "failed"] as const;

function deliveryOf(b: Record<string, unknown>): { delivery?: (typeof DELIVERIES)[number]; error?: string } {
  const d = DELIVERIES.find((x) => x === b.delivery);
  if (!d) return {};
  return typeof b.error === "string" && b.error ? { delivery: d, error: b.error } : { delivery: d };
}

export function adaptEvent(raw: RawEvent): ConversationEvent | null {
  const b = obj(raw.body);
  const base = { id: raw.id, thread_id: raw.thread_id, seq: raw.seq, ts: raw.ts };
  const role = (raw.role === "user" || raw.role === "assistant" ? raw.role : "system") as ConversationEvent["role"];
  switch (raw.kind) {
    case "user_text": {
      const text = str(b.text);
      const bang = text.startsWith("!");
      return { ...base, kind: "user_text", role, ...(raw.from_app ? { from_app: raw.from_app } : {}), body: { text: bang ? text.slice(1) : text, shell: bang || b.shell === true, queued: b.queued === true, ...(typeof b.sent_text === "string" ? { sent_text: b.sent_text } : {}), ...deliveryOf(b) } };
    }
    case "shell_output":
      return { ...base, kind: "shell_output", role: "system", body: { stdout: str(b.stdout), stderr: str(b.stderr), cwd: typeof b.cwd === "string" ? b.cwd : null } };
    case "assistant_text":
      return { ...base, kind: "assistant_text", role, body: { text: str(b.text) } };
    case "tool_call":
      return {
        ...base,
        kind: "tool_call",
        role,
        body: { call_id: str(b.id ?? b.call_id), name: str(b.name), arg: b.arg !== undefined ? str(b.arg) : toolArg(str(b.name), b.input), agent: b.agent === true || b.name === "Agent" || b.name === "Task" },
      };
    case "tool_result": {
      const content = str(b.content ?? b.out);
      return {
        ...base,
        kind: "tool_result",
        role,
        body: { call_id: str(b.tool_use_id ?? b.call_id), res: b.res !== undefined ? str(b.res) : resultSummary(content), out: content, ok: b.is_error !== true && b.ok !== false },
      };
    }
    case "button":
      return { ...base, kind: "chip", role: "system", body: { text: str(b.text) } };
    case "notice": {
      const out = obj(b.disk_full);
      const text = typeof out.from === "number" && typeof out.to === "number" ? outageText(out.from, out.to) : str(b.text);
      return { ...base, kind: "system", role: "system", body: { text } };
    }
    case "marker": {
      const swap = b.kind === "swap" ? { session_id: typeof b.session_id === "string" ? b.session_id : null, context_tokens: typeof b.context_tokens === "number" ? b.context_tokens : null, engine: typeof b.engine === "string" ? b.engine : null } : {};
      return { ...base, kind: "marker", role: "system", body: { kind: str(b.kind), text: str(b.text), ...swap } };
    }
    case "results":
      return {
        ...base,
        kind: "results",
        role: "system",
        body: { text: str(b.text), items: Array.isArray(b.items) ? b.items.map((i) => ({ id: Number(obj(i).id), line: str(obj(i).line), ...(obj(i).script_failed === true ? { script_failed: true, sudo: obj(i).sudo === true } : {}) })) : [] },
      };
    default:
      return null;
  }
}
