import type { ItemAnswerIn } from "../api/types";

export function routeAnswer(topicId?: number, text?: string): ItemAnswerIn {
  const out: ItemAnswerIn = { choice: "send" };
  if (topicId !== undefined) out.topic_id = topicId;
  if (text !== undefined) out.text = text;
  return out;
}

export function useInsteadNote(name: string): string {
  return `A similar topic exists: ${name}. Use it instead of making a new topic.`;
}
