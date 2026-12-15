import type { Item, ItemAnswerIn, LaposteAdvice, LaposteSender, LaposteStatus, LaposteView } from "../api/types";

export function laposteItems(items: Item[], topic: number | null): Item[] {
  return items.filter((i) => !!i.laposte && !i.closed && i.topic_id === topic).sort((a, b) => a.created - b.created);
}

export function senderLabel(from?: LaposteSender | null): string {
  if (!from) return "";
  if (from.mine) return from.conv_title ? `you, from "${from.conv_title}" (${from.machine})` : `you (${from.machine})`;
  return `${from.person} (${from.machine})`;
}

export function cardTitle(view: LaposteView): string {
  return view.stage === "triage" ? senderLabel(view.from) : (view.header ?? view.short);
}

export function cardActions(view: LaposteView) {
  const triage = view.stage === "triage";
  return { sort: triage && !view.transfer, later: triage, refuse: triage, dismiss: !triage || view.transfer };
}

export function sizeLabel(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  if (bytes < 1_000_000) return `${Math.floor(bytes / 1000)} KB`;
  return `${(bytes / 1e6).toFixed(1)} MB`;
}

export function statusLine(s: LaposteStatus | null): string | null {
  switch (s?.state) {
    case "popup":
      return "La Poste's own popup is open: it sorts new messages until it closes.";
    case "down":
      return "La Poste is unreachable: new messages wait in La Poste, nothing is lost.";
    case "incompatible":
      return "La Poste changed its protocol: its own popup sorts new messages again.";
    default:
      return null;
  }
}

export function topicNameFor(view: LaposteView): string {
  const words = (view.summary || view.body)
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter((w) => w.length > 2)
    .slice(0, 3);
  return words.join("-") || "la-poste";
}

export function adviceLine(a: LaposteAdvice): string {
  const where = a.new_topic ? `new topic ${a.new_topic}` : a.thread ? `${a.topic} › ${a.thread}` : (a.topic ?? "");
  return `${a.resume ? "Continue in" : "Suggestion:"} ${where} — ${a.reason}`;
}

export const answer = {
  send: (topicId?: number): ItemAnswerIn => (topicId === undefined ? { choice: "send" } : { choice: "send", topic_id: topicId }),
  there: (a: LaposteAdvice): ItemAnswerIn => {
    if (a.new_topic) return { choice: "new", text: a.new_topic };
    const out: ItemAnswerIn = { choice: "send", topic_id: a.topic_id ?? undefined };
    if (a.thread_id) out.thread_id = a.thread_id;
    return out;
  },
  newTopic: (name: string): ItemAnswerIn => ({ choice: "new", text: name.trim() }),
  later: (until?: number, label?: string): ItemAnswerIn => (until === undefined ? { choice: "later" } : { choice: "later", until, text: label }),
  refuse: (reason: string): ItemAnswerIn => ({ choice: "refuse", text: reason.trim() }),
  reply: (text: string): ItemAnswerIn => ({ choice: "reply", text: text.trim() }),
  agent: (): ItemAnswerIn => ({ choice: "agent" }),
};

export type LaterChoice = { label: string; until: number };

export function laterChoices(now: Date): LaterChoice[] {
  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 9, 0, 0);
  return [
    { label: "in 1 h", until: Math.floor(now.getTime() / 1000) + 3600 },
    { label: "in 4 h", until: Math.floor(now.getTime() / 1000) + 4 * 3600 },
    { label: "tomorrow 9:00", until: Math.floor(tomorrow.getTime() / 1000) },
  ];
}
