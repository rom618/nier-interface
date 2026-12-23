import type { ResultsItem, AppSender, ConversationEvent, Delivery, ShellOutputBody, ToolCallBody, ToolResultBody } from "../api/types";

export const INTERRUPTED_START = "not sent: you interrupted while the agent was starting";
export const INTERRUPTED_BEFORE_READ = "not sent: interrupted before the agent read it";

export const givesTextBack = (error: string | null | undefined): boolean => error === INTERRUPTED_START || error === INTERRUPTED_BEFORE_READ;

export const UNSENT_RETRYING = "not sent yet, retrying";

export function failedStamp(error: string | null | undefined): string {
  return error?.startsWith("not delivered") || error?.startsWith("not sent") ? error : `not sent: ${error || "unknown error"}`;
}

export interface ToolLine {
  call: ToolCallBody;
  result: ToolResultBody | null;
}

export interface AnswerLine {
  id: number;
  question: string | null;
  answer: string;
}

const ANSWER_LINE = /^Answers? to question #(\d+): (.+)$/;
const QUESTION_MAX = 70;

export function answerLines(text: string, sent: string | undefined): AnswerLine[] | null {
  const lines = text.split("\n").filter((l) => l.trim());
  const found = lines.map((l) => ANSWER_LINE.exec(l));
  if (!lines.length || found.some((m) => !m)) return null;
  return found.map((m) => {
    const id = Number(m![1]);
    const q = new RegExp(`Question #${id} was(?: a form)?:\\s*\\n?(.*)`).exec(sent ?? "")?.[1]?.trim().replace(/^"|"\.?$/g, "");
    return { id, question: q ? (q.length > QUESTION_MAX ? `${q.slice(0, QUESTION_MAX - 1)}\u2026` : q) : null, answer: m![2] };
  });
}

export interface AppLabel {
  lead: string;
  link?: { thread: number; text: string };
}

const APP_MARKER = /^\s*<nier-app>[\s\S]*?<\/nier-app>\s*/;
const HEADER_START = "Message from the agent of topic ";
const FIRST_WORDS_MAX = 80;

export const appLabelText = (l: AppLabel): string => (l.link ? `${l.lead} ${l.link.text}` : l.lead);

export function appTooltip(from: AppSender): string {
  return from.kind === "agent" ? "Sent by the agent of that topic through Nier" : "Sent by the Nier app, not typed by the person";
}

const afterFirstParagraph = (text: string): string => {
  const i = text.indexOf("\n\n");
  return i < 0 ? "" : text.slice(i + 2).trim();
};

export function appView(from: AppSender, raw: string): { label: AppLabel; text: string } {
  const text = raw.replace(APP_MARKER, "").trim();
  if (from.kind === "agent" && text.startsWith(HEADER_START)) {
    return { label: { lead: "Message from", link: { thread: from.thread_id, text: `${from.topic} \u203a ${from.thread}` } }, text: afterFirstParagraph(text) };
  }
  if (from.kind === "laposte") return { label: { lead: from.sender ? `La Poste: message from ${from.sender}` : "La Poste: message" }, text: afterFirstParagraph(text) };
  const reminder = /^Reminder from Nier: ([^.\n]+)/.exec(text);
  if (reminder) return { label: { lead: `Reminder: ${reminder[1]}` }, text };
  const first = text.split("\n")[0].trim();
  return { label: { lead: `Nier: ${first.length > FIRST_WORDS_MAX ? `${first.slice(0, FIRST_WORDS_MAX - 1)}\u2026` : first}` }, text };
}

export function answersSummary(answers: AnswerLine[]): string {
  if (answers.length !== 1) return `Your answers in Nier (${answers.length})`;
  const [a] = answers;
  return `Your answers in Nier \u00b7 ${a.question ? `${a.question} \u2192 ` : ""}${a.answer}`;
}

export const resultsSummary = (n: number): string => `Your answers in Nier (${n})`;

export type AgentPart = { kind: "text"; text: string } | { kind: "tools"; tools: ToolLine[] };

export type Block =
  | { type: "day"; label: string; key: string }
  | {
      type: "user";
      key: string;
      id: number;
      seq: number;
      text: string;
      shell: boolean;
      queued: boolean;
      delivery?: Delivery;
      error?: string;
      output?: ShellOutputBody;
    }
  | { type: "answer"; key: string; answers: AnswerLine[] }
  | { type: "app"; key: string; id: number; seq: number; from: AppSender; label: AppLabel; text: string; delivery?: Delivery; error?: string }
  | { type: "shell"; key: string; output: ShellOutputBody }
  | { type: "agent"; key: string; ids: number[]; parts: AgentPart[] }
  | { type: "chip"; key: string; text: string; link?: string }
  | { type: "results"; key: string; items: ResultsItem[] }
  | { type: "system"; key: string; text: string }
  | { type: "marker"; key: string; kind: string; text: string; ts: number; sessionId: string | null; tokens: number | null; engine: string | null }
  | { type: "flow"; key: string; itemId: number; line: string; state: "sent" | "pending"; fail: boolean; log: string[] };

export function dayLabel(ts: number, now: number): string {
  const d = new Date(ts);
  const n = new Date(now);
  if (d.toDateString() === n.toDateString()) return "Today";
  const y = new Date(now - 86400000);
  if (d.toDateString() === y.toDateString()) return "Yesterday";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export function mergeEvent(list: ConversationEvent[], ev: ConversationEvent): ConversationEvent[] {
  const i = list.findIndex((e) => e.id === ev.id);
  if (i >= 0) {
    const next = list.slice();
    next[i] = ev;
    return next;
  }
  const next = list.concat(ev);
  next.sort((a, b) => a.seq - b.seq);
  return next;
}

export function mergeLoaded(fetched: ConversationEvent[], current: ConversationEvent[]): ConversationEvent[] {
  const next = fetched.slice().sort((a, b) => a.seq - b.seq);
  const last = next.length ? next[next.length - 1].seq : -Infinity;
  const have = new Set(next.map((e) => e.id));
  const extra = current.filter((e) => !have.has(e.id) && (e.id < 0 || e.seq > last));
  return extra.length ? next.concat(extra).sort((a, b) => a.seq - b.seq) : next;
}

export function replaceLocal(list: ConversationEvent[], localId: number, ev: ConversationEvent): ConversationEvent[] {
  const li = list.findIndex((e) => e.id === localId);
  const known = list.some((e) => e.id === ev.id);
  if (li < 0) return known ? list : mergeEvent(list, ev);
  if (known) return list.filter((e) => e.id !== localId);
  const next = list.slice();
  next[li] = ev;
  next.sort((a, b) => a.seq - b.seq);
  return next;
}

export function matchLocalSend(list: ConversationEvent[], ev: ConversationEvent): number | null {
  if (ev.kind !== "user_text" || ev.id <= 0) return null;
  const hit = list.find(
    (e) =>
      e.id < 0 &&
      e.kind === "user_text" &&
      e.body.delivery === "sending" &&
      e.body.text === ev.body.text &&
      !!e.body.shell === !!ev.body.shell,
  );
  return hit ? hit.id : null;
}

export function setDelivery(list: ConversationEvent[], id: number, delivery: Delivery | "read", error?: string | null): ConversationEvent[] {
  const i = list.findIndex((e) => e.id === id);
  const cur = list[i];
  if (!cur || cur.kind !== "user_text" || delivery === "read") return list;
  const next = list.slice();
  const body = { ...cur.body, delivery, queued: delivery === "failed" ? false : cur.body.queued };
  if (error) body.error = error;
  else delete body.error;
  next[i] = { ...cur, body };
  return next;
}

function userBlock(e: Extract<ConversationEvent, { kind: "user_text" }>): Block {
  const { body } = e;
  return { type: "user", key: `e${e.id}`, id: e.id, seq: e.seq, text: body.text, shell: !!body.shell, queued: !!body.queued, delivery: body.delivery, error: body.error };
}

function userEntry(e: Extract<ConversationEvent, { kind: "user_text" }>): Block {
  if (e.from_app) {
    const { label, text } = appView(e.from_app, e.body.text);
    return { type: "app", key: `e${e.id}`, id: e.id, seq: e.seq, from: e.from_app, label, text, delivery: e.body.delivery, error: e.body.error };
  }
  const answers = e.body.shell || e.body.delivery === "failed" ? null : answerLines(e.body.text, e.body.sent_text);
  return answers ? { type: "answer", key: `e${e.id}`, answers } : userBlock(e);
}

export function groupEvents(events: ConversationEvent[], now: number): Block[] {
  const out: Block[] = [];
  const results = new Map<string, ToolResultBody>();
  for (const e of events) if (e.kind === "tool_result") results.set(e.body.call_id, e.body);
  let lastDay = "";
  let agent: Extract<Block, { type: "agent" }> | null = null;
  let tools: ToolLine[] | null = null;

  const closeAgent = () => {
    agent = null;
    tools = null;
  };

  for (const e of events) {
    const day = new Date(e.ts).toDateString();
    if (day !== lastDay && e.kind !== "tool_result") {
      lastDay = day;
      closeAgent();
      out.push({ type: "day", label: dayLabel(e.ts, now), key: `d${day}` });
    }
    switch (e.kind) {
      case "user_text": {
        closeAgent();
        out.push(userEntry(e));
        break;
      }
      case "assistant_text":
        if (!agent) {
          agent = { type: "agent", key: `e${e.id}`, ids: [], parts: [] };
          out.push(agent);
        }
        agent.ids.push(e.id);
        agent.parts.push({ kind: "text", text: e.body.text });
        tools = null;
        break;
      case "tool_call": {
        if (!agent) {
          agent = { type: "agent", key: `e${e.id}`, ids: [], parts: [] };
          out.push(agent);
        }
        agent.ids.push(e.id);
        if (!tools) {
          tools = [];
          agent.parts.push({ kind: "tools", tools });
        }
        tools.push({ call: e.body, result: results.get(e.body.call_id) ?? null });
        break;
      }
      case "tool_result":
        break;
      case "shell_output": {
        closeAgent();
        const cmd = out.findLast((b) => b.type === "user");
        if (cmd?.type === "user" && cmd.shell && !cmd.output) cmd.output = e.body;
        else out.push({ type: "shell", key: `e${e.id}`, output: e.body });
        break;
      }
      case "chip":
        closeAgent();
        out.push({ type: "chip", key: `e${e.id}`, text: e.body.text, link: e.body.link });
        break;
      case "results":
        closeAgent();
        out.push({ type: "results", key: `e${e.id}`, items: e.body.items });
        break;
      case "system":
        closeAgent();
        out.push({ type: "system", key: `e${e.id}`, text: e.body.text });
        break;
      case "marker":
        closeAgent();
        out.push({ type: "marker", key: `e${e.id}`, kind: e.body.kind, text: e.body.text, ts: e.ts, sessionId: e.body.session_id ?? null, tokens: e.body.context_tokens ?? null, engine: e.body.engine ?? null });
        break;
      case "flow":
        closeAgent();
        out.push({
          type: "flow",
          key: `e${e.id}`,
          itemId: e.body.item_id,
          line: e.body.line,
          state: e.body.state,
          fail: !!e.body.fail,
          log: e.body.log ?? [],
        });
        break;
    }
  }
  const answered = new Set(out.flatMap((b) => (b.type === "answer" ? b.answers.map((a) => a.answer) : [])));
  return out.filter((b) => !(b.type === "flow" && !b.fail && answered.has(b.line)));
}

/** The block that speaks last of each item: only that one offers to run its failed script again. */
export function lastBlockOfItem(blocks: Block[]): Map<number, string> {
  const last = new Map<number, string>();
  for (const b of blocks) {
    if (b.type === "flow") last.set(b.itemId, b.key);
    if (b.type === "results") for (const i of b.items) last.set(i.id, b.key);
  }
  return last;
}

export function userMessages(events: ConversationEvent[]): string[] {
  return events.flatMap((e) => (e.kind === "user_text" && !e.from_app ? [(e.body.shell ? "!" : "") + e.body.text] : []));
}

export interface RewindTarget {
  id: number;
  text: string;
  app?: true;
}

export function rewindTargets(events: ConversationEvent[]): RewindTarget[] {
  return events
    .flatMap((e) => {
      if (e.kind !== "user_text" || e.id <= 0 || e.body.shell) return [];
      return [e.from_app ? { id: e.id, text: appLabelText(appView(e.from_app, e.body.text).label), app: true as const } : { id: e.id, text: e.body.text }];
    })
    .reverse();
}

export function waitingKeys(blocks: Block[], waiting: number): Set<string> {
  if (waiting <= 0) return new Set();
  const keys = blocks.filter((b) => b.type === "user" && b.queued).map((b) => b.key);
  return new Set(keys.slice(-waiting));
}

export const ACTIVITY_TOOLS_SHOWN = 4;

export function visibleTools<T extends { running: boolean }>(tools: T[], all: boolean): T[] {
  if (all || tools.length <= ACTIVITY_TOOLS_SHOWN) return tools;
  const tail = tools.slice(-ACTIVITY_TOOLS_SHOWN);
  const running = tools.slice(0, -ACTIVITY_TOOLS_SHOWN).filter((t) => t.running);
  return [...running, ...tail];
}
