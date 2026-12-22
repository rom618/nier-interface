import type { Item, Topic } from "../api/types";
import { forPerson } from "./closed";
import { topicState } from "./threads";

export function isChatTopic(topic: Topic): boolean {
  return topic.kind === "chat";
}

export const CHAT_NOT_READY = "Chat is not available yet: Nier creates it when it starts";

export function chatMissing(list: Topic[], loaded: boolean): boolean {
  return loaded && !list.some(isChatTopic);
}

export function listedTopics(list: Topic[]): Topic[] {
  return list.filter((t) => !isChatTopic(t));
}

export function isRunTopic(topic: Topic): boolean {
  return /^sort-\d+$/.test(topic.name);
}

export function openCount(topic: Topic, items: Item[]): number {
  return items.filter((i) => i.topic_id === topic.id && !i.closed && forPerson(i)).length;
}

export function needsYou(topic: Topic, items: Item[]): boolean {
  return topicState(topic, items).needs;
}

export function sortTopics(list: Topic[], items: Item[]): Topic[] {
  return list.slice().sort((a, b) => {
    const na = needsYou(a, items);
    const nb = needsYou(b, items);
    if (na !== nb) return na ? -1 : 1;
    if (a.last_activity !== b.last_activity) return b.last_activity - a.last_activity;
    return a.name.localeCompare(b.name);
  });
}

export function filterNeeds(list: Topic[], items: Item[], on: boolean): Topic[] {
  return on ? list.filter((t) => needsYou(t, items)) : list;
}

export function topicLabel(topic: Topic): string | null {
  return topic.started ? null : "not started";
}

export function sourceLabel(file: string): string {
  const name = file.slice(file.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

export function scriptLabel(item: Pick<Item, "name" | "what" | "text">): { name: string; what: string } {
  return { name: item.name ?? "", what: item.what || item.text };
}

export function todoGroups(list: Item[]): { label: string; items: Item[] }[] {
  const checks = list.filter((i) => i.kind === "check");
  const later = list.filter((i) => i.kind !== "check");
  return [
    { label: "Later", items: later },
    { label: "Checks", items: checks },
  ].filter((g) => g.items.length);
}

export function kindTarget(item: Item): { name: string; kind: string } | null {
  if (item.kind !== "proposal" || !item.name || !item.body) return null;
  const body = JSON.parse(item.body) as { verb?: string; data?: { kind?: string } | null };
  return body.verb === "propose-kind" && body.data?.kind ? { name: item.name, kind: body.data.kind } : null;
}

export function newTopicSlot(topics: Topic[], query: string): "first" | "last" {
  const q = query.trim().toLowerCase();
  return q && !topics.some((t) => t.name.toLowerCase() === q) ? "first" : "last";
}

export const canAddThread = (topic: Topic) => topic.kind === "area" || topic.kind === "task";

export const needsArea = (topic: Topic) => topic.kind === "task";
