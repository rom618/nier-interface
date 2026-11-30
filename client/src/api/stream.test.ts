import { describe, expect, it } from "vitest";
import { parseSse, toStreamMessage } from "./stream";

describe("sse parser", () => {
  it("parses complete messages and keeps the partial tail", () => {
    const { messages, rest } = parseSse('event: event\ndata: {"a":1}\n\n: ping\n\nevent: worker\ndata: {"b"');
    expect(messages).toEqual([{ event: "event", data: '{"a":1}' }]);
    expect(rest).toBe('event: worker\ndata: {"b"');
  });
  it("joins multi-line data and defaults the event name", () => {
    const { messages } = parseSse("data: 1\ndata: 2\n\n");
    expect(messages).toEqual([{ event: "message", data: "1\n2" }]);
  });
  it("turns a raw message into a typed stream message and drops bad json", () => {
    expect(toStreamMessage({ event: "worker", data: '{"thread_id":1,"state":"warm"}' })).toEqual({
      type: "worker",
      data: { thread_id: 1, state: "warm" },
    });
    expect(toStreamMessage({ event: "event", data: "{" })).toBeNull();
  });
});
