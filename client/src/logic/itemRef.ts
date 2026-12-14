import type { Item } from "../api/types";

export type ItemRoute = "closed" | "agent" | "wait" | "later" | "rail";

export function routeItem(item: Item, currentTopic: number | null): ItemRoute {
  if (item.closed) return "closed";
  if (item.owner === "agent") return "agent";
  if (item.blocking || item.laposte || item.kind === "route") return "wait";
  return item.topic_id === currentTopic ? "later" : "rail";
}
