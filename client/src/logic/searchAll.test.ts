import { describe, expect, it } from "vitest";
import type { AllHit, ConversationEvent, Topic } from "../api/types";
import { groupEvents } from "./events";
import { blockKeyOf, hitPlace, jumpOf, wantsConversationSearch } from "./searchAll";

const topic = (name: string) => ({ id: 1, name, threads: [] }) as unknown as Topic;
const hit = (over: Partial<AllHit>): AllHit => ({ kind: "message", topic_id: 1, topic_name: "ops", thread_id: 7, thread_title: "gitlab", event_id: 30, seq: 3, transcript_id: null, ts: 0, snippet: "", archived: false, ...over });
const ev = (id: number, kind: "user_text" | "assistant_text", text: string) => ({ id, thread_id: 7, seq: id, ts: 0, kind, role: kind === "user_text" ? "user" : "assistant", body: { text } }) as ConversationEvent;

describe("search in all conversations", () => {
  it("runs only when the text names no topic and has two characters", () => {
    const topics = [topic("nier"), topic("rabbit")];
    expect(wantsConversationSearch("rab", topics)).toBe(false);
    expect(wantsConversationSearch("comptes gitlab", topics)).toBe(true);
    expect(wantsConversationSearch("z", topics)).toBe(false);
  });

  it("jumps to the thread, the session or the topic of a hit", () => {
    expect(jumpOf(hit({}))).toEqual({ thread: 7, event: 30, transcript: null });
    expect(jumpOf(hit({ kind: "session", event_id: null, seq: null, transcript_id: 4 }))).toEqual({ thread: 7, event: null, transcript: 4 });
    expect(jumpOf(hit({ kind: "topic", thread_id: null, thread_title: null, event_id: null }))).toBeNull();
  });

  it("names topic and thread, once when they are the same", () => {
    expect(hitPlace(hit({}))).toBe("ops › gitlab");
    expect(hitPlace(hit({ thread_title: "ops" }))).toBe("ops");
    expect(hitPlace(hit({ thread_title: null }))).toBe("ops");
  });

  it("finds the block that shows an event, also a later part of an agent reply", () => {
    const blocks = groupEvents([ev(1, "user_text", "q"), ev(2, "assistant_text", "a"), ev(3, "assistant_text", "b")], 0);
    expect(blockKeyOf(blocks, 1)).toBe("e1");
    expect(blockKeyOf(blocks, 3)).toBe("e2");
    expect(blockKeyOf(blocks, 9)).toBeNull();
  });
});
