import type { RoadChapter, RoadNode, RoadState } from "../api/types";

export interface RoadBox {
  node: RoadNode;
  x: number;
  y: number;
  w: number;
  h: number;
}

export type RoadLineKind = "lit" | "plain" | "off";

export interface RoadEdge {
  from: string;
  to: string;
  kind: RoadLineKind;
  points: [number, number][];
}

export interface RoadLayout {
  boxes: RoadBox[];
  edges: RoadEdge[];
  width: number;
  height: number;
}

export interface RoadOptions {
  vertical: boolean;
  width: number;
}

const WIDE = { w: 150, h: 66, minGap: 24, maxGap: 50, crossGap: 30, pad: 18, between: 30 };
const PHONE = { minW: 116, maxW: 150, h: 76, gap: 36, crossGap: 10, pad: 16, between: 36 };

const STATE_LABEL: Record<RoadState, string> = {
  done: "Done",
  run: "Running now",
  you: "Waits for you",
  ready: "Not started",
  lock: "Locked",
  skip: "Not chosen",
  gate: "Date",
};

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export const stateLabel = (state: RoadState) => STATE_LABEL[state];

export function gateText(at: number): { day: string; time: string } {
  const d = new Date(at);
  const two = (n: number) => String(n).padStart(2, "0");
  return { day: `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}`, time: `${two(d.getHours())}:${two(d.getMinutes())}` };
}

export const nodeTitle = (n: RoadNode) => (n.state === "gate" && n.at !== null ? gateText(n.at).day : n.text);

export function nodeSub(n: RoadNode, topic: string | null): string {
  const own = n.state === "gate" && n.at !== null ? gateText(n.at).time : n.sub || stateLabel(n.state);
  return topic ? `${own} \u00b7 ${topic}` : own;
}

export function nodeName(n: RoadNode, topic: string | null): string {
  const shown = nodeSub(n, topic);
  const label = stateLabel(n.state);
  return `${nodeTitle(n)}, ${shown.startsWith(label) ? shown : `${label}, ${shown}`}`;
}

export function pickNow(chapter: RoadChapter): string | null {
  const own = chapter.nodes.filter((n) => n.topic_id === chapter.topic_id);
  for (const state of ["you", "run", "ready", "gate"] as const) {
    const hit = own.find((n) => n.state === state);
    if (hit) return hit.id;
  }
  return (own[own.length - 1] ?? chapter.loose[0])?.id ?? null;
}

export function unlocks(all: RoadNode[], id: string): RoadNode[] {
  const seen = new Set<string>();
  return all.filter((n) => n.state !== "skip" && n.after.includes(id) && !seen.has(n.id) && !!seen.add(n.id));
}

const isLit = (n: RoadNode) => n.state === "done" || n.state === "run" || n.state === "you";

function acyclicPreds(nodes: RoadNode[]): number[][] {
  const at = new Map(nodes.map((n, i) => [n.id, i]));
  const preds = nodes.map((n, i) => [...new Set(n.after.map((a) => at.get(a)))].filter((p): p is number => p !== undefined && p !== i));
  const state = new Array<number>(nodes.length).fill(0);
  for (let root = 0; root < nodes.length; root++) {
    if (state[root]) continue;
    const stack = [{ v: root, next: 0 }];
    state[root] = 1;
    while (stack.length) {
      const top = stack[stack.length - 1];
      const list = preds[top.v];
      if (top.next >= list.length) {
        state[top.v] = 2;
        stack.pop();
        continue;
      }
      const p = list[top.next];
      if (state[p] === 1) {
        list.splice(top.next, 1);
        continue;
      }
      top.next++;
      if (state[p] === 0) {
        state[p] = 1;
        stack.push({ v: p, next: 0 });
      }
    }
  }
  return preds;
}

interface Graph {
  preds: number[][];
  succs: number[][];
  order: number[];
  col: number[];
  height: number[];
}

function graphOf(nodes: RoadNode[]): Graph {
  const preds = acyclicPreds(nodes);
  const succs: number[][] = nodes.map(() => []);
  preds.forEach((list, i) => list.forEach((p) => succs[p].push(i)));
  const left = preds.map((p) => p.length);
  const order = left.flatMap((n, i) => (n ? [] : [i]));
  for (let k = 0; k < order.length; k++) for (const s of succs[order[k]]) if (--left[s] === 0) order.push(s);
  const col = new Array<number>(nodes.length).fill(0);
  for (const v of order) for (const p of preds[v]) col[v] = Math.max(col[v], col[p] + 1);
  const height = new Array<number>(nodes.length).fill(0);
  for (let k = order.length - 1; k >= 0; k--) for (const s of succs[order[k]]) height[order[k]] = Math.max(height[order[k]], height[s] + 1);
  return { preds, succs, order, col, height };
}

function components(g: Graph): number[][] {
  const seen = new Set<number>();
  const out: number[][] = [];
  for (let root = 0; root < g.preds.length; root++) {
    if (seen.has(root)) continue;
    const members = [root];
    seen.add(root);
    for (let k = 0; k < members.length; k++)
      for (const v of [...g.preds[members[k]], ...g.succs[members[k]]])
        if (!seen.has(v)) {
          seen.add(v);
          members.push(v);
        }
    out.push(members.sort((a, b) => a - b));
  }
  return out;
}

function mainSuccessor(nodes: RoadNode[], g: Graph, v: number): number | undefined {
  const rank = (s: number) => (nodes[s].state === "skip" ? -1 : g.height[s]);
  return g.succs[v].reduce<number | undefined>((best, s) => (best === undefined || rank(s) > rank(best) ? s : best), undefined);
}

function rowsOf(nodes: RoadNode[], g: Graph, members: number[]): Map<number, number> {
  const rows = new Map<number, number>();
  const taken = new Set<string>();
  const cols = Math.max(...members.map((v) => g.col[v])) + 1;
  for (let c = 0; c < cols; c++) {
    const here = members
      .filter((v) => g.col[v] === c)
      .map((v) => {
        const main = g.preds[v].filter((p) => mainSuccessor(nodes, g, p) === v).sort((a, b) => g.col[b] - g.col[a] || rows.get(a)! - rows.get(b)!);
        const near = main.length ? rows.get(main[0])! : g.preds[v].length ? Math.min(...g.preds[v].map((p) => rows.get(p)!)) : 0;
        return { v, want: near, straight: main.length > 0 };
      })
      .sort((a, b) => Number(b.straight) - Number(a.straight) || a.want - b.want || g.height[b.v] - g.height[a.v] || a.v - b.v);
    for (const { v, want } of here) {
      let r = want;
      while (taken.has(`${c},${r}`)) r++;
      taken.add(`${c},${r}`);
      rows.set(v, r);
    }
  }
  return rows;
}

interface Metrics {
  w: number;
  h: number;
  along: number;
  gap: number;
  across: number;
  crossGap: number;
  pad: number;
  between: number;
  singleGap: { x: number; y: number };
}

function metrics(opts: RoadOptions, cols: number, rows: number): Metrics {
  if (opts.vertical) {
    const fit = Math.floor((opts.width - 2 * PHONE.pad - (rows - 1) * PHONE.crossGap) / rows);
    const w = Math.max(PHONE.minW, Math.min(PHONE.maxW, fit));
    return { w, h: PHONE.h, along: PHONE.h, gap: PHONE.gap, across: w, crossGap: PHONE.crossGap, pad: PHONE.pad, between: PHONE.between, singleGap: { x: PHONE.crossGap, y: PHONE.crossGap } };
  }
  const spread = Math.floor((opts.width - 2 * WIDE.pad - WIDE.w) / Math.max(1, cols - 1)) - WIDE.w;
  const gap = Math.max(WIDE.minGap, Math.min(WIDE.maxGap, spread));
  return { w: WIDE.w, h: WIDE.h, along: WIDE.w, gap, across: WIDE.h, crossGap: WIDE.crossGap, pad: WIDE.pad, between: WIDE.between, singleGap: { x: WIDE.minGap, y: WIDE.crossGap } };
}

function routeChain(nodes: RoadNode[], g: Graph, rows: Map<number, number>, members: number[], m: Metrics): RoadEdge[] {
  const main = (c: number) => m.pad + c * (m.along + m.gap);
  const cross = (r: number) => r * (m.across + m.crossGap);
  const taken = new Set(members.map((v) => `${g.col[v]},${rows.get(v)}`));
  const free = (r: number, from: number, to: number) => {
    for (let c = from + 1; c < to; c++) if (taken.has(`${c},${r}`)) return false;
    return true;
  };
  const turning = new Map<number, number[]>();
  for (const v of members) {
    if (!g.succs[v].some((s) => rows.get(s) !== rows.get(v))) continue;
    turning.set(g.col[v], [...(turning.get(g.col[v]) ?? []), v].sort((a, b) => rows.get(a)! - rows.get(b)!));
  }
  return members.flatMap((v) =>
    g.preds[v].map((p) => {
      const [cp, cn, rp, rn] = [g.col[p], g.col[v], rows.get(p)!, rows.get(v)!];
      const list = turning.get(cp) ?? [];
      const share = list.includes(p) ? Math.max(0.2, Math.min(0.8, (list.indexOf(p) + 1) / (list.length + 1))) : 0.5;
      const early = main(cp) + m.along + m.gap * share;
      const late = main(cn) - m.gap / 2;
      const kp = cross(rp) + m.across / 2;
      const kn = cross(rn) + m.across / 2;
      const points: [number, number][] = [[main(cp) + m.along, kp]];
      if (rp !== rn || !free(rn, cp, cn)) {
        if (free(rn, cp, cn)) points.push([early, kp], [early, kn]);
        else if (rp !== rn && free(rp, cp, cn)) points.push([late, kp], [late, kn]);
        else {
          const lane = cross(Math.min(rp, rn)) + m.across + m.crossGap / 2;
          points.push([early, kp], [early, lane], [late, lane], [late, kn]);
        }
      }
      points.push([main(cn), kn]);
      const kind: RoadLineKind = isLit(nodes[p]) && isLit(nodes[v]) ? "lit" : nodes[v].state === "skip" ? "off" : "plain";
      return { from: nodes[p].id, to: nodes[v].id, kind, points };
    }),
  );
}

export function layoutRoad(input: RoadNode[], opts: RoadOptions): RoadLayout {
  const nodes = [...new Map(input.map((n) => [n.id, n])).values()];
  if (!nodes.length) return { boxes: [], edges: [], width: 0, height: 0 };
  const g = graphOf(nodes);
  const all = components(g);
  const chains = all.filter((c) => c.length > 1).map((members) => ({ members, rows: rowsOf(nodes, g, members) }));
  const singles = all.filter((c) => c.length === 1).map((c) => c[0]);
  const cols = Math.max(1, ...chains.map((c) => Math.max(...c.members.map((v) => g.col[v])) + 1));
  const rows = Math.max(singles.length > 1 ? 2 : 1, ...chains.map((c) => Math.max(...c.rows.values()) + 1));
  const m = metrics(opts, cols, rows);
  const boxes: RoadBox[] = [];
  const edges: RoadEdge[] = [];
  const turn = ([a, b]: [number, number], top: number): [number, number] => (opts.vertical ? [b + m.pad, a - m.pad + top] : [a, b + top]);
  let top = m.pad;
  for (const chain of chains) {
    const placed = chain.members.map((v) => {
      const [x, y] = turn([m.pad + g.col[v] * (m.along + m.gap), chain.rows.get(v)! * (m.across + m.crossGap)], top);
      return { node: nodes[v], x, y, w: m.w, h: m.h };
    });
    boxes.push(...placed);
    edges.push(...routeChain(nodes, g, chain.rows, chain.members, m).map((e) => ({ ...e, points: e.points.map((p) => turn(p, top)) })));
    top = Math.max(...placed.map((b) => b.y + b.h)) + m.between;
  }
  const perLine = Math.max(1, Math.floor((opts.width - 2 * m.pad + m.singleGap.x) / (m.w + m.singleGap.x)));
  singles.forEach((v, i) => {
    boxes.push({ node: nodes[v], x: m.pad + (i % perLine) * (m.w + m.singleGap.x), y: top + Math.floor(i / perLine) * (m.h + m.singleGap.y), w: m.w, h: m.h });
  });
  const width = Math.max(...boxes.map((b) => b.x + b.w)) + m.pad;
  const height = Math.max(...boxes.map((b) => b.y + b.h)) + m.pad;
  return { boxes, edges, width, height };
}
