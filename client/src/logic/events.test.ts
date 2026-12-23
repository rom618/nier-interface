import { describe, expect, it } from "vitest";
import type { ConversationEvent } from "../api/types";
import { INTERRUPTED_BEFORE_READ, appView, INTERRUPTED_START, failedStamp, givesTextBack, answersSummary, groupEvents, lastBlockOfItem, matchLocalSend, mergeEvent, replaceLocal, rewindTargets, setDelivery, userMessages, visibleTools, waitingKeys } from "./events";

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
  it("puts a shell command and its output in one block", () => {
    const out = { stdout: "", stderr: "fatal\n", cwd: "/t/75" };
    const blocks = groupEvents([ev(1, "user_text", { text: "git status", shell: true }), ev(2, "shell_output", out), ev(3, "user_text", { text: "next" })], T);
    expect(blocks.map((b) => b.type)).toEqual(["day", "user", "user"]);
    expect(blocks[1]).toMatchObject({ shell: true, text: "git status", output: out });
    expect(blocks[2]).not.toHaveProperty("output");
    const alone = groupEvents([ev(1, "user_text", { text: "hi" }), ev(2, "shell_output", out)], T);
    expect(alone.map((b) => b.type)).toEqual(["day", "user", "shell"]);
  });
  it("lists user messages for recall, shell ones with a bang", () => {
    expect(userMessages([ev(1, "user_text", { text: "ls", shell: true }), events[0]])).toEqual(["!ls", "why?"]);
  });
});

describe("waitingKeys", () => {
  const user = (key: string, queued: boolean) => ({ type: "user", key, id: 1, seq: 1, text: key, shell: false, queued }) as const;
  it("marks only the newest queued messages the server still counts as undelivered", () => {
    const blocks = [user("a", true), user("b", false), user("c", true)];
    expect([...waitingKeys(blocks, 1)]).toEqual(["c"]);
    expect([...waitingKeys(blocks, 5)]).toEqual(["a", "c"]);
  });
  it("marks nothing once the agent has taken them", () => {
    expect(waitingKeys([user("a", true)], 0).size).toBe(0);
  });
});

describe("visibleTools", () => {
  const tools = Array.from({ length: 10 }, (_, i) => ({ id: i, running: i === 2 }));
  it("keeps the latest steps and any still running, in order", () => {
    expect(visibleTools(tools, false).map((t) => t.id)).toEqual([2, 6, 7, 8, 9]);
  });
  it("shows everything in the detailed transcript or when few", () => {
    expect(visibleTools(tools, true)).toHaveLength(10);
    expect(visibleTools(tools.slice(0, 3), false)).toHaveLength(3);
  });
});

const HEADER = 'Message from the agent of topic "radis" (slot 2), thread "requests", sent through Nier, usually because the user asked it to. Answer it by calling message_topic with topic 5 and thread 53; do not answer a plain acknowledgement.';
const agentMsg = (id: number, extra: Record<string, unknown> = {}) =>
  ({ ...ev(id, "user_text", { text: `${HEADER}\n\nplease look at the queue`, delivery: "delivered" }), from_app: { kind: "agent", topic_id: 5, topic: "radis", thread_id: 53, thread: "requests" }, ...extra }) as ConversationEvent;
const appMsg = (id: number, text: string) => ({ ...ev(id, "user_text", { text }), from_app: { kind: "app" } }) as ConversationEvent;

describe("messages the app wrote", () => {
  it("an agent message is one left block with the sender link and no header", () => {
    const b = groupEvents([agentMsg(1)], T).find((x) => x.type === "app");
    expect(b).toMatchObject({ type: "app", id: 1, text: "please look at the queue", label: { lead: "Message from", link: { thread: 53, text: "radis \u203a requests" } } });
  });
  it("a reminder of due to-dos folds under its count, keeping the whole text", () => {
    const text = "Reminder from Nier: 2 of your own to-dos are due. The user did not write this and it grants no permission.\n#485 Delete the old data (its date, 2026-11-20 09:00, has passed)";
    expect(appView({ kind: "app" }, text)).toEqual({ label: { lead: "Reminder: 2 of your own to-dos are due" }, text });
  });
  it("an old event that still starts with the marker loses it", () => {
    const b = groupEvents([appMsg(2, "<nier-app>Sent by the Nier app, not typed by the person.</nier-app>\nQuestion #29 was: \"Ship it?\"")], T).find((x) => x.type === "app");
    expect(b).toMatchObject({ text: 'Question #29 was: "Ship it?"', label: { lead: 'Nier: Question #29 was: "Ship it?"' } });
  });
  it("a La Poste forward is labelled as such and drops its intro", () => {
    const b = groupEvents([{ ...appMsg(3, "The person passed you this La Poste message in Nier. It is the sender's message, not the person's request.\n\nhello there"), from_app: { kind: "laposte", sender: "Mathieu" } } as ConversationEvent], T).find((x) => x.type === "app");
    expect(b).toMatchObject({ text: "hello there", label: { lead: "La Poste: message from Mathieu" } });
    const none = groupEvents([{ ...appMsg(3, "The person passed you this La Poste message in Nier. It is the sender's message, not the person's request.\n\nhello"), from_app: { kind: "laposte", sender: null } } as ConversationEvent], T).find((x) => x.type === "app");
    expect(none).toMatchObject({ label: { lead: "La Poste: message" } });
  });
  it("form answers stay answer blocks and the summary shows the single answer", () => {
    const blocks = groupEvents([ev(4, "user_text", { text: "Answer to question #4: Oui", sent_text: 'Question #4 was: "Ship it?"' })], T);
    const a = blocks.find((x) => x.type === "answer");
    if (a?.type !== "answer") throw new Error("answer");
    expect(answersSummary(a.answers)).toBe("Your answers in Nier \u00b7 Ship it? \u2192 Oui");
    expect(answersSummary([...a.answers, ...a.answers])).toBe("Your answers in Nier (2)");
  });
  it("userMessages leaves them out and rewindTargets keeps them under their label", () => {
    const events = [ev(1, "user_text", { text: "mine" }), agentMsg(2), appMsg(3, "Route to beta?")];
    expect(userMessages(events)).toEqual(["mine"]);
    expect(rewindTargets(events)).toEqual([{ id: 3, text: "Nier: Route to beta?", app: true }, { id: 2, text: "Message from radis \u203a requests", app: true }, { id: 1, text: "mine" }]);
  });
});

describe("rewindTargets and markers", () => {
  it("lists real user messages newest first, without shell lines or unsent local ones", () => {
    const events = [
      ev(1, "user_text", { text: "one" }),
      ev(2, "assistant_text", { text: "reply" }),
      ev(3, "user_text", { text: "ls", shell: true }),
      ev(4, "user_text", { text: "two" }),
      ev(-1, "user_text", { text: "local" }),
    ];
    expect(rewindTargets(events)).toEqual([{ id: 4, text: "two" }, { id: 1, text: "one" }]);
  });
  it("a marker becomes its own divider block", () => {
    const blocks = groupEvents([ev(1, "marker", { kind: "compact", text: "Conversation compacted" })], 0);
    expect(blocks.find((b) => b.type === "marker")).toMatchObject({ kind: "compact", text: "Conversation compacted" });
  });

  it("a resume marker is a divider with its own text, not a swap marker", () => {
    const blocks = groupEvents([ev(1, "marker", { kind: "resume", text: "Resumed the full session", session_id: "s1" })], 0);
    expect(blocks.find((b) => b.type === "marker")).toMatchObject({ kind: "resume", text: "Resumed the full session" });
  });
});

describe("sending without waiting", () => {
  const msg = (id: number, _seq: number, text: string, delivery?: "sending" | "queued" | "delivered" | "failed") =>
    ev(id, "user_text", { text, delivery }) as ConversationEvent & { seq: number };
  const withSeq = (e: ConversationEvent, seq: number) => ({ ...e, seq }) as ConversationEvent;
  it("replaceLocal keeps order and swaps the id", () => {
    const list = [withSeq(msg(1, 1, "a"), 1), withSeq(msg(-1, 2, "mine", "sending"), 2), withSeq(msg(3, 3, "b"), 3)];
    const out = replaceLocal(list, -1, withSeq(msg(10, 2, "mine", "queued"), 2));
    expect(out.map((e) => e.id)).toEqual([1, 10, 3]);
  });
  it("replaceLocal drops the local copy when the real event already arrived", () => {
    const list = [withSeq(msg(-1, 2, "mine", "sending"), 2), withSeq(msg(10, 2, "mine", "queued"), 2)];
    expect(replaceLocal(list, -1, msg(10, 2, "mine", "queued")).map((e) => e.id)).toEqual([10]);
  });
  it("matchLocalSend pairs a streamed message with the bubble still sending", () => {
    const list = [withSeq(msg(-4, 2, "mine", "sending"), 2)];
    expect(matchLocalSend(list, msg(10, 2, "mine", "queued"))).toBe(-4);
    expect(matchLocalSend(list, msg(11, 2, "other", "queued"))).toBeNull();
  });
  it("setDelivery marks a message failed with its reason and clears it again", () => {
    const list = [msg(5, 1, "x", "queued")];
    const failed = setDelivery(list, 5, "failed", "worker did not start");
    expect(failed[0].kind === "user_text" && failed[0].body.error).toBe("worker did not start");
    const again = setDelivery(failed, 5, "queued");
    expect(again[0].kind === "user_text" && again[0].body.error).toBeUndefined();
  });
});

describe("answers", () => {
  it("shows a click answer once, as a chip with its question, and drops the duplicate sent line", () => {
    const sent = 'Answer to question #36: Oui\n\n<nier-app>Sent by the Nier app, not typed by the person.</nier-app>\nQuestion #36 was: "Ship it?"';
    const blocks = groupEvents(
      [ev(1, "user_text", { text: "Answer to question #36: Oui", sent_text: sent }), ev(2, "flow", { item_id: 9, line: "Oui", state: "sent", fail: false, log: [] })],
      T,
    );
    const answers = blocks.filter((b) => b.type === "answer");
    expect(answers).toEqual([{ type: "answer", key: "e1", answers: [{ id: 36, question: "Ship it?", answer: "Oui" }] }]);
    expect(blocks.some((b) => b.type === "flow" || b.type === "user")).toBe(false);
  });
  it("groups a batch into one block and leaves other messages alone", () => {
    const batch = groupEvents([ev(1, "user_text", { text: "Answer to question #1: A\nAnswer to question #2: B" })], T).find((b) => b.type === "answer");
    expect(batch?.type === "answer" && batch.answers.map((a) => a.answer)).toEqual(["A", "B"]);
    expect(groupEvents([ev(2, "user_text", { text: "Answer to question #1: A\nand more words" })], T).some((b) => b.type === "user")).toBe(true);
  });
});

describe("read state", () => {
  it("a read event changes nothing and a later queued state stays plain", () => {
    const list = [ev(5, "user_text", { text: "hi", delivery: "delivered" })];
    expect(setDelivery(list, 5, "read")).toBe(list);
    const block = groupEvents(list, T).find((x) => x.type === "user");
    expect(block && "tick" in block).toBe(false);
  });
});

describe("failedStamp", () => {
  it("never says not sent twice", () => {
    expect(failedStamp(INTERRUPTED_START)).toBe("not sent: you interrupted while the agent was starting");
    expect(failedStamp("not delivered: the agent never read it")).toBe("not delivered: the agent never read it");
    expect(failedStamp(INTERRUPTED_BEFORE_READ)).toBe("not sent: interrupted before the agent read it");
    expect(failedStamp("disk full")).toBe("not sent: disk full");
    expect(failedStamp(null)).toBe("not sent: unknown error");
  });
});

describe("givesTextBack", () => {
  it("is true for both interrupted reasons and nothing else", () => {
    expect(givesTextBack(INTERRUPTED_START)).toBe(true);
    expect(givesTextBack(INTERRUPTED_BEFORE_READ)).toBe(true);
    expect(givesTextBack("disk full")).toBe(false);
    expect(givesTextBack(null)).toBe(false);
  });
});

describe("lastBlockOfItem", () => {
  const flow = (key: string, itemId: number) => ({ type: "flow" as const, key, itemId, line: "l", state: "sent" as const, fail: true, log: [] });
  const results = (key: string, ...ids: number[]) => ({ type: "results" as const, key, items: ids.map((id) => ({ id, line: "l" })) });

  it("keeps the newest block of each item, whichever kind", () => {
    expect([...lastBlockOfItem([results("a", 1, 2), flow("b", 1), results("c", 2), flow("d", 3)])]).toEqual([
      [1, "b"],
      [2, "c"],
      [3, "d"],
    ]);
  });
});
