import { describe, expect, it } from "vitest";
import type { ProposalView } from "../api/types";
import { canAccept, canUndo, groupProposals, previewLines, sessionCount, sessionLabel, sessionProposals, undoneIds, whenLabel, writeFailed, writeUndoId } from "./sort";

const p = (id: number, action: string, extra: Partial<ProposalView> = {}): ProposalView => ({ id, run_id: 1, topic_id: id, topic: `t${id}`, action, reason: "", state: "pending", created: 0, ...extra });
const sess = (id: number, group: string, ids: string | null, action = "attach_session"): ProposalView =>
  p(id, action, { subject: "session_group", topic_id: null, topic: "", group_key: group, transcript_ids: ids });

describe("sort proposals", () => {
  it("groups by action in a fixed order and drops empty groups", () => {
    const g = groupProposals([p(1, "rename"), p(2, "area"), p(3, "area"), p(4, "archive")]);
    expect(g.map((x) => [x.action, x.items.length])).toEqual([["area", 2], ["archive", 1], ["rename", 1]]);
  });
  it("thread_of, merge_into, rename and session attach need a target", () => {
    expect(canAccept("thread_of", " ")).toBe(false);
    expect(canAccept("rename", "x")).toBe(true);
    expect(canAccept("archive", "")).toBe(true);
    expect(canAccept("attach_session", "")).toBe(false);
    expect(canAccept("cull", "")).toBe(true);
  });
  it("keeps session group proposals out of the topic groups", () => {
    const list = [p(1, "area"), sess(2, "~/b", null), sess(3, "~/a", "[3,4]", "cull")];
    expect(groupProposals(list).map((g) => g.action)).toEqual(["area"]);
    expect(sessionProposals(list).map((x) => x.id)).toEqual([3, 2]);
  });
  it("counts sessions from the transcript id list, null means the whole group", () => {
    expect(sessionCount(sess(1, "g", "[3,4,9]"))).toBe(3);
    expect(sessionCount(sess(1, "g", null))).toBeNull();
    expect(sessionCount(sess(1, "g", "oops"))).toBeNull();
    expect(sessionLabel(sess(1, "g", "[3]"))).toBe("1 session");
    expect(sessionLabel(sess(1, "g", null))).toBe("all sessions of the group");
  });
  it("tells a dry-run failure caused by a topic that is not there yet from a real one", () => {
    const lines = [
      { proposal_id: 1, action: "new_topic", target: "x", result: "would apply: new topic x" },
      { proposal_id: 2, action: "attach_session", target: "x", result: "failed: no topic x" },
      { proposal_id: 3, action: "cull", target: null, result: "failed: no session left" },
    ];
    const withNew = previewLines(lines);
    expect(withNew.ok.map((l) => l.proposal_id)).toEqual([1]);
    expect(withNew.later.map((l) => l.proposal_id)).toEqual([2]);
    expect(withNew.failed.map((l) => l.proposal_id)).toEqual([3]);
    expect(previewLines(lines.slice(1)).later).toHaveLength(0);
  });
  it("offers undo until a change is undone", () => {
    expect(canUndo({ undone: null })).toBe(true);
    expect(canUndo({ undone: 5 })).toBe(false);
  });
  it("hides undo for an agent write whose change is already undone", () => {
    const undone = undoneIds([{ id: 4, undone: 9 }, { id: 5, undone: null }]);
    expect(writeUndoId({ applied_id: 4 }, undone)).toBeNull();
    expect(writeUndoId({ applied_id: 5 }, undone)).toBe(5);
    expect(writeUndoId({ applied_id: null }, undone)).toBeNull();
  });
  it("flags agent writes the server refused", () => {
    expect(writeFailed({ status: 403 })).toBe(true);
    expect(writeFailed({ status: 200 })).toBe(false);
  });
  it("shows the time for today and the date otherwise", () => {
    const now = new Date(2026, 11, 1, 12).getTime();
    expect(whenLabel(now - 3600_000, now)).not.toContain("Dec");
    expect(whenLabel(now - 3 * 86400_000, now)).toContain("Nov");
  });
});
