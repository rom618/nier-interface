import type {
  ConversationEvent,
  Item,
  PendingView,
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
  };
}

export function adaptTopic(v: TopicView): Topic {
  const kinds: TopicKind[] = ["area", "task", "general"];
  const states: TopicState[] = ["active", "paused", "done", "archived"];
  return {
    id: v.id,
    name: v.name,
    kind: kinds.includes(v.kind as TopicKind) ? (v.kind as TopicKind) : "task",
    state: states.includes(v.state as TopicState) ? (v.state as TopicState) : "active",
    folder: v.folder,
    engine: v.engine,
    perm_mode: PERM_MODES.includes(v.perm_mode as PermMode) ? (v.perm_mode as PermMode) : "auto",
    threads: v.threads.map((t) => adaptThread(t, v.last_line ?? "")),
  };
}

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (v && typeof v === "object" ? (v as Obj) : {});
const str = (v: unknown): string => (typeof v === "string" ? v : v === undefined || v === null ? "" : JSON.stringify(v));

export function toolArg(name: string, input: unknown): string {
  const i = obj(input);
  if (name === "Bash") return str(i.command);
  if (name === "Read" || name === "Edit" || name === "Write" || name === "MultiEdit") return str(i.file_path);
  if (name === "Grep") return str(i.pattern);
  if (name === "Glob") return str(i.pattern);
  if (name === "Agent" || name === "Task") return str(i.description ?? i.prompt);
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

export function adaptEvent(raw: RawEvent): ConversationEvent | null {
  const b = obj(raw.body);
  const base = { id: raw.id, thread_id: raw.thread_id, seq: raw.seq, ts: raw.ts };
  const role = (raw.role === "user" || raw.role === "assistant" ? raw.role : "system") as ConversationEvent["role"];
  switch (raw.kind) {
    case "user_text":
      return { ...base, kind: "user_text", role, body: { text: str(b.text), shell: b.shell === true, queued: b.queued === true } };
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
    case "chip":
      return { ...base, kind: "chip", role: "system", body: { text: str(b.text), link: b.link === undefined ? undefined : str(b.link) } };
    case "link":
      return { ...base, kind: "link", role: "system", body: { title: str(b.title), sub: str(b.sub) } };
    case "system":
      return { ...base, kind: "system", role: "system", body: { text: str(b.text) } };
    case "flow":
      return {
        ...base,
        kind: "flow",
        role: "system",
        body: { item_id: Number(b.item_id), line: str(b.line), state: b.state === "pending" ? "pending" : "sent", fail: b.fail === true, log: Array.isArray(b.log) ? b.log.map(str) : [] },
      };
    default:
      return null;
  }
}

export function adaptPending(p: PendingView, topicOf: (thread: number) => number | null): Item | null {
  const payload = obj(p.payload);
  const topic = topicOf(p.thread_id);
  if (topic === null) return null;
  const base = { id: p.id, thread_id: p.thread_id, topic_id: topic, blocking: true, created: p.created };
  if (p.kind === "permission") {
    const input = obj(payload.tool_input ?? payload.input);
    const tool = str(payload.tool_name ?? payload.tool ?? "this tool");
    const cmd = input.command !== undefined ? str(input.command) : toolArg(tool, input) || JSON.stringify(input);
    return { ...base, kind: "permission", text: str(input.description) || `Allow ${tool}?`, short: str(payload.short ?? cmd.split("\n")[0]).slice(0, 60), cmd };
  }
  if (p.kind === "question") {
    const data = obj(payload.data);
    const raw = (payload.choices ?? payload.options ?? data.choices ?? data.options ?? []) as unknown;
    const choices = Array.isArray(raw) ? raw.map((o) => (typeof o === "string" ? o : str(obj(o).label ?? o))) : [];
    const text = str(payload.text ?? payload.question);
    return { ...base, kind: "question", text, short: text.slice(0, 40), choices };
  }
  return null;
}
