import { describe, expect, it } from "vitest";
import type { ConversationEvent, UserTextBody } from "../api/types";
import { lastAgentSeq, stateOf, tickOf } from "./delivery";

const T = 1_700_000_000_000;
const user = (id: number, body: UserTextBody) => ({ id, thread_id: 1, seq: id, ts: T + id, kind: "user_text", role: "user", body }) as ConversationEvent;
const agent = (id: number) => ({ id, thread_id: 1, seq: id, ts: T + id, kind: "assistant_text", role: "assistant", body: { text: "ok" } }) as ConversationEvent;

describe("message state", () => {
  it("walks sending, queued, sent, read, answered", () => {
    const text = "hi";
    expect(stateOf(user(1, { text, delivery: "sending" }), [])).toBe("sending");
    expect(stateOf(user(1, { text, delivery: "queued" }), [])).toBe("queued");
    expect(stateOf(user(1, { text, delivery: "delivered" }), [])).toBe("sent");
    const read = user(1, { text, delivery: "delivered", read: true });
    expect(stateOf(read, [read])).toBe("read");
    expect(stateOf(read, [read, agent(2)])).toBe("answered");
  });

  it("is failed for a failed message whatever else it carries", () => {
    expect(stateOf(user(1, { text: "x", delivery: "failed", error: "not delivered: the agent never read it", read: true }), [])).toBe("failed");
  });

  it("does not call a message answered by an agent text that came before it or before it was read", () => {
    const early = agent(1);
    const msg = user(2, { text: "x", delivery: "delivered" });
    expect(stateOf(msg, [early, msg])).toBe("sent");
    const read = user(2, { text: "x", delivery: "delivered", read: true });
    expect(stateOf(read, [early, read])).toBe("read");
  });

  it("shows nothing for a shell line, an old message or a non-message", () => {
    expect(stateOf(user(1, { text: "ls", shell: true, delivery: "delivered" }), [])).toBeNull();
    expect(stateOf(user(1, { text: "old" }), [])).toBeNull();
    expect(stateOf(agent(1), [])).toBeNull();
  });

  it("finds the last agent text", () => {
    expect(lastAgentSeq([user(1, { text: "a" }), agent(3), agent(7), user(8, { text: "b" })])).toBe(7);
    expect(tickOf({ text: "a", delivery: "delivered", read: true }, 8, 7)).toBe("read");
  });
});
