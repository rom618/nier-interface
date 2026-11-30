import { describe, expect, it } from "vitest";
import type { ConversationEvent } from "../api/types";
import { deriveActivity } from "./activity";

const ev = (id: number, kind: string, body: unknown, ts = id * 1000) => ({ id, thread_id: 1, seq: id, ts, kind, role: "assistant", body }) as ConversationEvent;

describe("derived live activity", () => {
  const events = [
    ev(1, "user_text", { text: "go" }),
    ev(2, "tool_call", { call_id: "a", name: "Bash", arg: "ls" }),
    ev(3, "tool_result", { call_id: "a", res: "ok", out: "x\ny", ok: true }),
    ev(4, "tool_call", { call_id: "b", name: "Read", arg: "f" }),
  ];
  it("is null unless the worker is working", () => {
    expect(deriveActivity(1, events, "warm", undefined)).toBeNull();
  });
  it("lists tools of the current turn, the last one running", () => {
    const a = deriveActivity(1, events, "working", undefined)!;
    expect(a.started).toBe(1000);
    expect(a.tools.map((t) => [t.name, t.running])).toEqual([["Bash", false], ["Read", true]]);
    expect(a.verb).toBe("Running");
  });
  it("prefers the time the worker started working", () => {
    expect(deriveActivity(1, events, "working", 500)!.started).toBe(500);
  });
});
