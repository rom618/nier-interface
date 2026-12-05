import { describe, expect, it } from "vitest";
import type { ConversationEvent } from "../api/types";
import { entryTitle, importNotice, lastId, mergePage, msgCount, pagePath, rangeLabel } from "./history";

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

describe("import notice", () => {
  const now = 10_000_000;
  it("says a terminal session in progress is shown after 10 quiet minutes, with when it changed", () => {
    expect(importNotice({ import_state: "settling", last_change: now - 3 * 60000 }, now)).toBe("Running in a terminal, shown here once it has been quiet for 10 minutes. Last changed 3m ago.");
  });
  it("says a quiet but unread session waits for the next scan", () => {
    expect(importNotice({ import_state: "queued", last_change: now - 3 * 3600000 }, now)).toContain("next scan");
  });
  it("is empty for imported sessions and old servers", () => {
    expect(importNotice({ import_state: "done", last_change: null }, now)).toBeNull();
    expect(importNotice({ import_state: "merged", last_change: null }, now)).toBe("Its messages are shown under the session that continued it.");
    expect(importNotice({}, now)).toBeNull();
  });
});
