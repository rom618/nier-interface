import type { SubAgent } from "../api/types";
import { fmtS } from "./format";

export function elapsedOf(a: SubAgent, now: number): number {
  return ((a.ended ?? now) - a.started) / 1000;
}

export function activeOf(a: SubAgent, now: number): number {
  const open = a.state === "running" && a.active_until != null ? Math.max(0, now - a.active_until) : 0;
  return (a.active_ms + open) / 1000;
}

export function agentTimeTitle(a: SubAgent, now: number): string {
  const turns = `${a.turns} turn${a.turns === 1 ? "" : "s"}`;
  return [
    `Started ${fmtS((now - a.started) / 1000)} ago`,
    `Active ${fmtS(activeOf(a, now))} over ${turns}, elapsed ${fmtS(elapsedOf(a, now))}`,
    ...(a.last_active ? [`Last activity ${fmtS((now - a.last_active) / 1000)} ago`] : []),
    ...(a.effort ? [`Effort ${a.effort}`] : []),
    ...(a.prompt ? [a.prompt.split("\n")[0].slice(0, 160)] : []),
  ].join("\n");
}

export interface AgentNode {
  a: SubAgent;
  children: AgentNode[];
}

export function runs(node: AgentNode): boolean {
  return node.a.state === "running" || node.children.some(runs);
}

export function buildTree(agents: SubAgent[]): AgentNode[] {
  const nodes = new Map(agents.map((a) => [a.id, { a, children: [] as AgentNode[] }]));
  const roots: AgentNode[] = [];
  for (const node of nodes.values()) {
    const parent = node.a.parent ? nodes.get(node.a.parent) : undefined;
    (parent ? parent.children : roots).push(node);
  }
  for (const node of nodes.values()) node.children.sort((x, y) => Number(runs(y)) - Number(runs(x)));
  return roots;
}

export function findNode(nodes: AgentNode[], id: string): AgentNode | undefined {
  for (const node of nodes) {
    const found = node.a.id === id ? node : findNode(node.children, id);
    if (found) return found;
  }
  return undefined;
}
