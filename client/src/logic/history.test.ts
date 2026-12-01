import { describe, expect, it } from "vitest";
import type { ConversationEvent } from "../api/types";
import { entryTitle, lastId, mergePage, msgCount, pagePath, rangeLabel } from "./history";

const ev = (id: number): ConversationEvent => ({ id, thread_id: 0, seq: id, ts: 0, kind: "assistant_text", role: "assistant", body: { text: "" } });

describe("earlier sessions", () => {
  it("labels a date range once when it is a single day", () => {
    const d = new Date(2026, 10, 3, 9).getTime();
    expect(rangeLabel({ started: d, ended: d + 3600_000 })).toBe(rangeLabel({ started: d, ended: null }));
    expect(rangeLabel({ started: d, ended: d + 3 * 86400_000 })).toContain(" to ");
  });
  it("titles an untitled session by its id", () => {
    expect(entryTitle({ title: " fix the timer ", session_id: "abcdef123456" })).toBe("fix the timer");
    expect(entryTitle({ title: null, session_id: "abcdef123456" })).toBe("Session abcdef12");
  });
  it("counts messages", () => {
    expect(msgCount(1)).toBe("1 message");
    expect(msgCount(4)).toBe("4 messages");
  });
  it("pages after the last event id and drops repeats", () => {
    expect(lastId([])).toBeUndefined();
    expect(lastId([ev(2), ev(5)])).toBe(5);
    expect(mergePage([ev(1), ev(2)], [ev(2), ev(3)]).map((e) => e.id)).toEqual([1, 2, 3]);
    expect(pagePath(7, undefined)).toBe("/api/transcripts/7/events?limit=200");
    expect(pagePath(7, 9, 50)).toBe("/api/transcripts/7/events?limit=50&after=9");
  });
});
