import type { Item } from "../api/types";
import { choicesOf } from "./promptForm";

export interface Pick {
  ans: string;
  label: string;
  note: string;
}

export type Picks = Record<number, Pick>;

export function rowChoices(item: Item): { label: string; ans: string }[] {
  if (item.kind === "question") return (item.choices ?? []).map((c) => ({ label: c, ans: c }));
  if (item.kind === "permission") return choicesOf(item).map((c) => ({ label: c.label, ans: c.ans ?? c.label }));
  if (item.kind === "proposal") {
    return [
      { label: "Move", ans: "Yes" },
      { label: "Keep here", ans: "No" },
    ];
  }
  if (item.kind === "check" || item.kind === "decision") {
    return [
      { label: "Yes", ans: "Yes" },
      { label: "No", ans: "No" },
    ];
  }
  if (item.kind === "later") return [{ label: "Done", ans: "Done" }];
  return [];
}

export const pickText = (p: Pick) => p.label + (p.note ? ` (${p.note})` : "");

export const chipText = (item: Item, p: Pick) => `${pickText(p)}: ${item.short || item.text}`;

export function queued(items: Item[], picks: Picks, topic: number): Item[] {
  return items.filter((t) => !t.closed && picks[t.id] && !t.blocking && t.topic_id === topic);
}

export function blockingPicks(items: Item[], picks: Picks, topic: number): Item[] {
  return items.filter((t) => !t.closed && picks[t.id] && t.blocking && t.topic_id === topic);
}

export function sortLater(list: Item[]): Item[] {
  return list.slice().sort((a, b) => Number(a.kind === "later") - Number(b.kind === "later") || a.created - b.created);
}

export interface OutboxSend {
  item: Item;
  pick: Pick;
}

export function planSendQueued(items: Item[], picks: Picks, topic: number): OutboxSend[] {
  return queued(items, picks, topic).map((item) => ({ item, pick: picks[item.id] }));
}

export function planSendBlocking(items: Item[], picks: Picks, topic: number): OutboxSend[] {
  return blockingPicks(items, picks, topic).map((item) => ({ item, pick: picks[item.id] }));
}

export function setPick(picks: Picks, id: number, pick: Pick): Picks {
  return { ...picks, [id]: pick };
}

export function clearPick(picks: Picks, id: number): Picks {
  const next = { ...picks };
  delete next[id];
  return next;
}

export function closedLine(item: Item, pick: Pick): string {
  const a = pick.ans.toLowerCase();
  const note = pick.note;
  if (item.kind === "proposal") return a === "yes" ? `moved: ${item.short}` : "kept here";
  if (item.kind === "question") return `answered: ${a}`;
  if (item.kind === "permission") return `${a}: ${item.short}`;
  if (item.kind === "check") return `checked: ${item.short} (${a})`;
  if (item.kind === "decision") return `decided: ${a}, ${item.short}${note ? ` (${note})` : ""}`;
  return `done: ${item.short}`;
}
