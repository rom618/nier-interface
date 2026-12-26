import { describe, expect, it } from "vitest";
import type { RoadChapter, RoadNode, RoadState } from "../api/types";
import { gateText, layoutRoad, nodeName, pickNow, unlocks, type RoadLayout } from "./roadmap";

const n = (id: string, after: string[] = [], state: RoadState = "lock", more: Partial<RoadNode> = {}): RoadNode => ({
  id, item_id: null, kind: "task", text: id, state, sub: null, at: null, after, topic_id: 1, thread_id: 1, event_id: null, ...more,
});

const chain = (length: number, prefix = "c") => Array.from({ length }, (_, i) => n(`${prefix}${i}`, i ? [`${prefix}${i - 1}`] : []));

const DESK = { vertical: false, width: 1200 };
const PHONE = { vertical: true, width: 393 };

function faults(l: RoadLayout): string[] {
  const out: string[] = [];
  l.boxes.forEach((a, i) =>
    l.boxes.slice(i + 1).forEach((b) => {
      if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) out.push(`${a.node.id} over ${b.node.id}`);
    }),
  );
  for (const e of l.edges) {
    for (let i = 1; i < e.points.length; i++) {
      const [ax, ay] = e.points[i - 1];
      const [bx, by] = e.points[i];
      if (ax !== bx && ay !== by) out.push(`${e.from}>${e.to} slanted`);
      for (const b of l.boxes) {
        if (b.node.id === e.from || b.node.id === e.to) continue;
        if (Math.min(ax, bx) < b.x + b.w && Math.max(ax, bx) > b.x && Math.min(ay, by) < b.y + b.h && Math.max(ay, by) > b.y) out.push(`${e.from}>${e.to} through ${b.node.id}`);
      }
    }
  }
  for (const b of l.boxes) if (b.x < 0 || b.y < 0 || b.x + b.w > l.width || b.y + b.h > l.height) out.push(`${b.node.id} outside`);
  return out;
}

const box = (l: RoadLayout, id: string) => l.boxes.find((b) => b.node.id === id)!;

describe("road map layout", () => {
  it("UC-roadmap-4: nothing planned gives an empty drawing", () => {
    expect(layoutRoad([], DESK)).toEqual({ boxes: [], edges: [], width: 0, height: 0 });
  });

  it("UC-roadmap-4: a chain runs straight, left to right on the desktop and top to bottom on the phone", () => {
    const wide = layoutRoad(chain(4), DESK);
    expect(new Set(wide.boxes.map((b) => b.y)).size).toBe(1);
    expect(wide.boxes.map((b) => b.x)).toEqual([...wide.boxes.map((b) => b.x)].sort((a, b) => a - b));
    const tall = layoutRoad(chain(4), PHONE);
    expect(new Set(tall.boxes.map((b) => b.x)).size).toBe(1);
    expect(tall.boxes.map((b) => b.y)).toEqual([...tall.boxes.map((b) => b.y)].sort((a, b) => a - b));
    expect(faults(wide)).toEqual([]);
    expect(faults(tall)).toEqual([]);
  });

  it("UC-roadmap-4: one node, and sixty in one chain", () => {
    for (const opts of [DESK, PHONE]) {
      expect(layoutRoad([n("a")], opts).boxes).toHaveLength(1);
      const long = layoutRoad(chain(60), opts);
      expect(long.boxes).toHaveLength(60);
      expect(long.edges).toHaveLength(59);
      expect(faults(long)).toEqual([]);
    }
  });

  it("UC-roadmap-4: sixty tasks with no link between them wrap instead of making one column", () => {
    const l = layoutRoad(Array.from({ length: 60 }, (_, i) => n(`s${i}`, [], "done")), DESK);
    expect(new Set(l.boxes.map((b) => b.x)).size).toBeGreaterThan(4);
    expect(l.width).toBeLessThanOrEqual(DESK.width);
    expect(faults(l)).toEqual([]);
    const tall = layoutRoad(Array.from({ length: 9 }, (_, i) => n(`s${i}`)), PHONE);
    expect(new Set(tall.boxes.map((b) => b.x)).size).toBe(2);
    expect(tall.width).toBeLessThanOrEqual(PHONE.width);
  });

  it("UC-roadmap-4: the longest path keeps the first row, the other branches go beside it", () => {
    const l = layoutRoad([n("a"), n("side", ["a"]), n("b", ["a"]), n("c", ["b"]), n("d", ["c", "side"])], DESK);
    for (const id of ["b", "c", "d"]) expect(box(l, id).y).toBe(box(l, "a").y);
    expect(box(l, "side").y).toBeGreaterThan(box(l, "a").y);
    expect(faults(l)).toEqual([]);
  });

  it("UC-roadmap-4: separate chains do not share space", () => {
    for (const opts of [DESK, PHONE]) {
      const l = layoutRoad([...chain(3, "a"), ...chain(5, "b"), n("lone")], opts);
      const bottomA = Math.max(...["a0", "a1", "a2"].map((id) => box(l, id).y + box(l, id).h));
      expect(box(l, "b0").y).toBeGreaterThan(bottomA);
      expect(box(l, "lone").y).toBeGreaterThan(Math.max(...["b0", "b4"].map((id) => box(l, id).y)));
      expect(faults(l)).toEqual([]);
    }
  });

  it("UC-roadmap-4: a line that skips columns goes around the nodes in between", () => {
    const nodes = [...chain(6), n("late", ["c0", "c5"]), n("x", ["c0"]), n("y", ["x", "c1", "c4"])];
    for (const opts of [DESK, PHONE]) expect(faults(layoutRoad(nodes, opts))).toEqual([]);
  });

  it("UC-roadmap-4: forks, merges and many random links never overlap or cross a node", () => {
    let seed = 7;
    const random = (max: number) => (seed = (seed * 48271) % 2147483647) % max;
    for (let round = 0; round < 40; round++) {
      const count = 2 + random(28);
      const nodes = Array.from({ length: count }, (_, i) => n(`n${i}`, i ? Array.from({ length: random(3) }, () => `n${random(i)}`) : []));
      for (const opts of [DESK, PHONE]) expect(faults(layoutRoad(nodes, opts))).toEqual([]);
    }
  });

  it("UC-roadmap-4: a loop, a self link, an unknown id and a repeated node do not hang it", () => {
    const l = layoutRoad([n("a", ["c"]), n("b", ["a", "b", "nope"]), n("c", ["b"]), n("c", ["b"])], DESK);
    expect(l.boxes).toHaveLength(3);
    expect(l.edges).toHaveLength(2);
    expect(faults(l)).toEqual([]);
  });

  it("UC-roadmap-4: the path taken is lit, an option not chosen is dashed", () => {
    const l = layoutRoad([n("q", [], "done"), n("yes", ["q"], "done"), n("no", ["q"], "skip"), n("next", ["yes"], "lock")], DESK);
    const kinds = Object.fromEntries(l.edges.map((e) => [e.to, e.kind]));
    expect(kinds).toEqual({ yes: "lit", no: "off", next: "plain" });
  });
});

describe("road map words", () => {
  const chapter = (nodes: RoadNode[]): RoadChapter => ({ topic_id: 1, name: "rabbit", done: 0, total: nodes.length, nodes, loose: [] });

  it("UC-roadmap-2: a gate shows its date and time", () => {
    const at = new Date(2026, 11, 28, 9, 0).getTime();
    expect(gateText(at)).toEqual({ day: "Mon 28 Dec", time: "09:00" });
    expect(nodeName(n("gate:3", [], "gate", { at, text: "" }), null)).toBe("Mon 28 Dec, Date, 09:00");
  });

  it("UC-roadmap-4: the accessible name always says the state", () => {
    expect(nodeName(n("a", [], "ready"), null)).toBe("a, Not started");
    expect(nodeName(n("a", [], "done", { sub: "Your choice" }), null)).toBe("a, Done, Your choice");
    expect(nodeName(n("a", [], "run"), "ciel")).toBe("a, Running now \u00b7 ciel");
  });

  it("UC-roadmap-5: what waits for the user is picked first, then what runs", () => {
    expect(pickNow(chapter([n("a", [], "done"), n("b", [], "run"), n("c", [], "you")]))).toBe("c");
    expect(pickNow(chapter([n("a", [], "done"), n("b", [], "run")]))).toBe("b");
    expect(pickNow(chapter([n("a", [], "done"), n("b", [], "lock")]))).toBe("b");
    expect(pickNow(chapter([]))).toBeNull();
  });

  it("UC-roadmap-5: unlocks lists what comes after, without the options not chosen", () => {
    const all = [n("a"), n("b", ["a"]), n("c", ["a"], "skip"), n("b", ["a"])];
    expect(unlocks(all, "a").map((x) => x.id)).toEqual(["b"]);
  });
});
