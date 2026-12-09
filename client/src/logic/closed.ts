import type { ClosedItem, Item } from "../api/types";

export const forPerson = (i: Item) => i.owner !== "agent";

export const agentTodos = (items: Item[], topic: number | null) => items.filter((i) => i.owner === "agent" && !i.closed && i.topic_id === topic);

export const CLOSED_DAYS = 30;

const BY: Record<NonNullable<ClosedItem["by"]>, string> = { person: "you", agent: "the agent", nier: "Nier" };

export function closerLabel(by: ClosedItem["by"]): string {
  return by ? BY[by] : "unknown";
}

export function closedMatches(item: ClosedItem, query: string, topicName = ""): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const hay = `${item.short} ${item.text} ${item.line} ${closerLabel(item.by)} ${topicName}`.toLowerCase();
  return words.every((w) => hay.includes(w));
}
