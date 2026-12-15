import { describe, expect, it } from "vitest";
import type { Item, LaposteView } from "../api/types";
import { adviceLine, answer, cardActions, cardTitle, laposteItems, laterChoices, senderLabel, sizeLabel, statusLine, topicNameFor } from "./laposte";

const view = (over: Partial<LaposteView> = {}): LaposteView => ({
  mid: "m1",
  short: "LP-1",
  stage: "triage",
  from: { person: "Mathieu", device: "d", machine: "laptop", mine: false },
  body: "The invoice export fails for March",
  attachments: [],
  transfer: false,
  replies: [],
  expired: false,
  ...over,
});

const item = (id: number, topic: number, over: Partial<Item> = {}): Item => ({ id, kind: "later", text: "t", short: "s", topic_id: topic, thread_id: 1, blocking: false, created: id, laposte: view(), ...over });

describe("La Poste cards", () => {
  it("lists the open La Poste items of a topic, oldest first, and nothing else", () => {
    const list = [item(3, 9), item(1, 9), item(2, 9, { closed: { line: "sent", fail: false, blocking: false, log: [] } }), item(4, 8), item(5, 9, { laposte: null })];
    expect(laposteItems(list, 9).map((i) => i.id)).toEqual([1, 3]);
  });

  it("names the sender as a person, or the person's own conversation", () => {
    expect(senderLabel(view().from)).toBe("Mathieu (laptop)");
    expect(senderLabel({ person: "Rom", device: "d", machine: "work", mine: true })).toBe("you (work)");
    expect(senderLabel({ person: "Rom", device: "d", machine: "work", mine: true, conv_title: "vertige" })).toBe('you, from "vertige" (work)');
    expect(cardTitle(view({ stage: "topic", from: null, header: "message de Mathieu (laptop de Mathieu)" }))).toBe("message de Mathieu (laptop de Mathieu)");
  });

  it("says why Nier does not sort, and nothing while it does", () => {
    expect(statusLine(null)).toBeNull();
    expect(statusLine({ state: "live" })).toBeNull();
    expect(statusLine({ state: "off" })).toBeNull();
    expect(statusLine({ state: "incompatible", detail: "protocole 2" })).toContain("its own popup sorts new messages again");
    expect(statusLine({ state: "popup" })).toContain("popup is open");
    expect(statusLine({ state: "down" })).toContain("nothing is lost");
  });

  it("sizes and a default name for a new topic", () => {
    expect([sizeLabel(820), sizeLabel(220_400), sizeLabel(8_700_000)]).toEqual(["820 B", "220 KB", "8.7 MB"]);
    expect(topicNameFor(view())).toBe("the-invoice-export");
    expect(topicNameFor(view({ summary: "Échéance du contrat", body: "x" }))).toBe("échéance-contrat");
    expect(topicNameFor(view({ body: "?!" }))).toBe("la-poste");
  });

  it("answers carry only what the server reads", () => {
    expect(answer.send()).toEqual({ choice: "send" });
    expect(answer.send(7)).toEqual({ choice: "send", topic_id: 7 });
    expect(answer.newTopic(" printers ")).toEqual({ choice: "new", text: "printers" });
    expect(answer.later()).toEqual({ choice: "later" });
    expect(answer.later(5, "in 4 h")).toEqual({ choice: "later", until: 5, text: "in 4 h" });
    expect(answer.refuse(" no ")).toEqual({ choice: "refuse", text: "no" });
    expect(answer.reply(" yes ")).toEqual({ choice: "reply", text: "yes" });
    expect(answer.agent()).toEqual({ choice: "agent" });
  });

  it("Send there goes to Haiku's topic and thread, or creates its new topic", () => {
    const there = { topic_id: 3, topic: "vertige", thread_id: 31, thread: "radis", reason: "the radis request" };
    expect(adviceLine(there)).toBe("Suggestion: vertige › radis — the radis request");
    expect(answer.there(there)).toEqual({ choice: "send", topic_id: 3, thread_id: 31 });
    expect(adviceLine({ topic_id: 4, topic: "printers", reason: "printers" })).toBe("Suggestion: printers — printers");
    expect(answer.there({ topic_id: 4, topic: "printers", thread_id: null, reason: "printers" })).toEqual({ choice: "send", topic_id: 4 });
    const resume = { topic_id: 46, topic: "radis", thread_id: 47, thread: "cicd", reason: "old conversation cannot be resumed", resume: true };
    expect(adviceLine(resume)).toBe("Continue in radis › cicd — old conversation cannot be resumed");
    expect(answer.there(resume)).toEqual({ choice: "send", topic_id: 46, thread_id: 47 });
    expect(adviceLine({ new_topic: "lunch", reason: "nothing fits" })).toBe("Suggestion: new topic lunch — nothing fits");
    expect(answer.there({ new_topic: "lunch", reason: "nothing fits" })).toEqual({ choice: "new", text: "lunch" });
  });
});

describe("cardActions", () => {
  it("lets a message waiting for a choice be sent, put off or refused, but not dismissed", () => {
    expect(cardActions(view())).toEqual({ sort: true, later: true, refuse: true, dismiss: false });
  });

  it("lets a conversation transfer be put off, refused with a reason or dismissed, but not sorted", () => {
    expect(cardActions(view({ transfer: true }))).toEqual({ sort: false, later: true, refuse: true, dismiss: true });
  });

  it("lets a message already in a topic be dismissed, not refused or put off", () => {
    expect(cardActions(view({ stage: "topic" }))).toEqual({ sort: false, later: false, refuse: false, dismiss: true });
  });
});

describe("laterChoices", () => {
  it("offers 1 h, 4 h and tomorrow 9:00", () => {
    const now = new Date(2026, 11, 9, 15, 30);
    const [a, b, c] = laterChoices(now);
    const t = Math.floor(now.getTime() / 1000);
    expect([a.until - t, b.until - t]).toEqual([3600, 14400]);
    expect(new Date(c.until * 1000)).toEqual(new Date(2026, 11, 10, 9, 0));
    expect(c.label).toBe("tomorrow 9:00");
  });
});
