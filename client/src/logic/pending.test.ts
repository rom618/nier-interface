import { describe, expect, it } from "vitest";
import type { Topic } from "../api/types";
import { dropPending, keepPending, pendingThread, pendingTopic, rekey, settleThread, settleTopic, withPendingThread } from "./pending";

const real = (id: number, name: string, threads: Topic["threads"] = []): Topic => ({ ...pendingTopic(id, id + 1000, name, "claude-code", 0), pending: undefined, threads });
const t = (id: number, title: string, pending = false) => ({ ...pendingThread(id, 1, title, "pi", 0), pending: pending || undefined });

describe("pending creation", () => {
  it("builds a placeholder topic with one placeholder thread on the chosen engine", () => {
    const p = pendingTopic(-1, -2, "  idea ", "agy", 5);
    expect(p).toMatchObject({ id: -1, name: "idea", default_engine: "agy", pending: true, kind: "task" });
    expect(p.threads).toHaveLength(1);
    expect(p.threads[0]).toMatchObject({ id: -2, topic_id: -1, title: "idea", engine: "agy", pending: true });
  });

  it("adds a placeholder thread first in its topic", () => {
    const out = withPendingThread([real(1, "a", [t(5, "old")])], 1, t(-3, "new", true));
    expect(out[0].threads.map((x) => x.id)).toEqual([-3, 5]);
  });

  it("keeps placeholders over a fresh list, in their topic or as a topic", () => {
    const old = [{ ...real(1, "a", [t(-3, "new", true), t(5, "old")]) }, pendingTopic(-1, -2, "idea", "pi", 0)];
    const fresh = [real(1, "a", [t(5, "old")]), real(2, "b")];
    const out = keepPending(fresh, old);
    expect(out.map((x) => x.id)).toEqual([1, 2, -1]);
    expect(out[0].threads.map((x) => x.id)).toEqual([-3, 5]);
  });

  it("keeps nothing when nothing was pending", () => {
    const fresh = [real(1, "a")];
    expect(keepPending(fresh, [real(1, "a")])).toEqual(fresh);
  });

  it("swaps a placeholder topic for the created one without duplicating it", () => {
    const made = real(7, "idea", [t(70, "idea")]);
    const out = settleTopic([real(1, "a"), pendingTopic(-1, -2, "idea", "pi", 0), made], -1, made);
    expect(out.map((x) => x.id)).toEqual([1, 7]);
  });

  it("swaps a placeholder thread for the created one and keeps other placeholders", () => {
    const made = real(1, "a", [t(9, "new"), t(5, "old")]);
    const out = settleThread([real(1, "a", [t(-4, "other", true), t(-3, "new", true), t(5, "old")])], -3, made);
    expect(out[0].threads.map((x) => x.id)).toEqual([-4, 9, 5]);
  });

  it("drops a failed placeholder topic or thread", () => {
    expect(dropPending([real(1, "a"), pendingTopic(-1, -2, "x", "pi", 0)], -1, -2).map((x) => x.id)).toEqual([1]);
    expect(dropPending([real(1, "a", [t(-3, "n", true), t(5, "o")])], null, -3)[0].threads.map((x) => x.id)).toEqual([5]);
  });

  it("moves a keyed record from the local id to the real one", () => {
    expect(rekey({ [-2]: "x", 3: "y" }, -2, 9)).toEqual({ 9: "x", 3: "y" });
    const same = { 3: "y" };
    expect(rekey(same, -2, 9)).toBe(same);
  });
});
