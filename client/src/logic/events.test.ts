import { describe, expect, it } from "vitest";
import type { ConversationEvent } from "../api/types";
import { groupEvents, mergeEvent, userMessages } from "./events";

const T = 1_700_000_000_000;
const ev = <K extends ConversationEvent["kind"]>(id: number, kind: K, body: Extract<ConversationEvent, { kind: K }>["body"]) =>
  ({ id, thread_id: 1, seq: id, ts: T + id, kind, role: "assistant", body }) as ConversationEvent;

describe("conversation grouping", () => {
  const events = [
    ev(1, "user_text", { text: "why?" }),
    ev(2, "assistant_text", { text: "I read the journal." }),
    ev(3, "tool_call", { call_id: "a", name: "Bash", arg: "ls" }),
    ev(4, "tool_call", { call_id: "b", name: "Bash", arg: "pwd" }),
    ev(5, "tool_result", { call_id: "a", res: "1 line", out: "x", ok: true }),
    ev(6, "assistant_text", { text: "Because of the lock." }),
    ev(7, "chip", { text: "Decided: after updates" }),
  ];
  it("puts the day label first and merges agent text and tools into one message", () => {
    const blocks = groupEvents(events, T);
    expect(blocks.map((b) => b.type)).toEqual(["day", "user", "agent", "chip"]);
    const agent = blocks[2];
    if (agent.type !== "agent") throw new Error("agent");
    expect(agent.parts.map((p) => p.kind)).toEqual(["text", "tools", "text"]);
    const tools = agent.parts[1];
    if (tools.kind !== "tools") throw new Error("tools");
    expect(tools.tools).toHaveLength(2);
    expect(tools.tools[0].result?.res).toBe("1 line");
    expect(tools.tools[1].result).toBeNull();
  });
  it("merging an event twice keeps one copy, ordered by seq", () => {
    const a = mergeEvent([], events[1]);
    const b = mergeEvent(mergeEvent(a, events[0]), events[1]);
    expect(b.map((e) => e.seq)).toEqual([1, 2]);
  });
  it("lists user messages for recall, shell ones with a bang", () => {
    expect(userMessages([ev(1, "user_text", { text: "ls", shell: true }), events[0]])).toEqual(["!ls", "why?"]);
  });
});
