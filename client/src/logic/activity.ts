import type { Activity, ActivityTool, ConversationEvent, WorkerState } from "../api/types";

export function deriveActivity(
  thread: number,
  events: ConversationEvent[],
  worker: WorkerState | undefined,
  since: number | undefined,
): Activity | null {
  if (worker !== "working") return null;
  let lastUser = -1;
  events.forEach((e, i) => {
    if (e.kind === "user_text") lastUser = i;
  });
  const started = since ?? (lastUser >= 0 ? events[lastUser].ts : (events[events.length - 1]?.ts ?? Date.now()));
  const results = new Map<string, Extract<ConversationEvent, { kind: "tool_result" }>["body"]>();
  for (const e of events) if (e.kind === "tool_result") results.set(e.body.call_id, e.body);
  const tools: ActivityTool[] = [];
  for (const e of events.slice(lastUser + 1)) {
    if (e.kind !== "tool_call") continue;
    const r = results.get(e.body.call_id);
    tools.push({
      id: e.body.call_id,
      name: e.body.name,
      arg: e.body.arg,
      res: r?.res ?? "",
      out: r ? r.out.split("\n") : [],
      running: !r,
      background: false,
    });
  }
  return { thread_id: thread, verb: tools.some((t) => t.running) ? "Running" : "Working", started, tokens: 0, tools };
}
