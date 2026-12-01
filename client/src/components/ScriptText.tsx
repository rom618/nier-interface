import type { Item } from "../api/types";

export function ScriptText({ item }: { item: Item }) {
  if (item.body?.trim()) return <pre className="cmd">{item.body}</pre>;
  return <div className="fst">The script text is not available here{item.cmd ? `; the file is ${item.cmd}` : ""}.</div>;
}
