import type { CommandView } from "../api/types";

function subsequence(q: string, name: string): boolean {
  let i = 0;
  for (const c of name) if (c === q[i]) i++;
  return i === q.length;
}

export function menuFor(query: string, commands: CommandView[]): CommandView[] {
  const q = query.toLowerCase();
  const byName = (a: CommandView, b: CommandView) => a.name.localeCompare(b.name);
  const prefix = commands.filter((c) => c.name.toLowerCase().startsWith(q)).sort(byName);
  if (!q) return prefix;
  const fuzzy = commands.filter((c) => !c.name.toLowerCase().startsWith(q) && subsequence(q, c.name.toLowerCase())).sort(byName);
  return [...prefix, ...fuzzy];
}

export const CLIENT_COMMANDS = ["agents", "help", "rewind", "resume", "tasks", "context", "permissions", "model", "effort", "btw", "roadmap"];
export const SERVER_COMMANDS = ["compact", "clear", "status", "cost"];

export type SlashRoute = "client" | "server" | "message";

export function routeFor(name: string, commands: CommandView[]): SlashRoute {
  const known = commands.find((c) => c.name === name);
  if (CLIENT_COMMANDS.includes(name) || (known && known.kind === "nier" && known.client)) return "client";
  if (SERVER_COMMANDS.includes(name) || (known && known.kind === "nier")) return "server";
  return "message";
}
