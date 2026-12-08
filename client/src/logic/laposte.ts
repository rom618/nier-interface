import type { Item, ItemAnswerIn, LaposteSender, LaposteStatus, LaposteView } from "../api/types";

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

export const answer = {
  send: (topicId?: number): ItemAnswerIn => (topicId === undefined ? { choice: "send" } : { choice: "send", topic_id: topicId }),
  newTopic: (name: string): ItemAnswerIn => ({ choice: "new", text: name.trim() }),
  later: (): ItemAnswerIn => ({ choice: "later" }),
  reply: (text: string): ItemAnswerIn => ({ choice: "reply", text: text.trim() }),
  agent: (): ItemAnswerIn => ({ choice: "agent" }),
};
