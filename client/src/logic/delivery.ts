import type { ConversationEvent, UserTextBody } from "../api/types";

export type MessageState = "sending" | "queued" | "sent" | "read" | "answered" | "failed";

export function lastAgentSeq(events: ConversationEvent[]): number {
  let last = 0;
  for (const e of events) if (e.kind === "assistant_text" && e.seq > last) last = e.seq;
  return last;
}

export function tickOf(body: UserTextBody, seq: number, agentSeq: number): MessageState | null {
  if (body.shell || !body.delivery) return null;
  if (body.delivery !== "delivered") return body.delivery;
  if (!body.read) return "sent";
  return agentSeq > seq ? "answered" : "read";
}

export function stateOf(event: ConversationEvent, events: ConversationEvent[]): MessageState | null {
  if (event.kind !== "user_text") return null;
  return tickOf(event.body, event.seq, lastAgentSeq(events));
}

export const TICK_LABEL: Record<"sent" | "read" | "answered", string> = { sent: "Sent", read: "Read by the agent", answered: "Answered" };
