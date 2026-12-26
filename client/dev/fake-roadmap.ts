import type { Roadmap, RoadKind, RoadNode, RoadState } from "../src/api/types";

export function seedRoadmap(now: number, firstEvent: number): Roadmap {
  const day = new Date(now);
  const gateAt = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 2, 9, 0).getTime();
  const node = (topic: number, thread: number | null, id: string, text: string, state: RoadState, after: string[] = [], more: Partial<RoadNode> = {}): RoadNode => {
    const kind: RoadKind = id.startsWith("q:") ? "question" : id.startsWith("opt:") ? "option" : id.startsWith("gate:") ? "gate" : "task";
    const num = Number(id.split(":")[1]);
    return { id, item_id: kind === "option" || kind === "gate" ? null : num, kind, text, state, sub: null, at: null, after, topic_id: topic, thread_id: thread, event_id: null, ...more };
  };
  const rabbit = (id: string, text: string, state: RoadState, after: string[] = [], more: Partial<RoadNode> = {}) => node(1, 1, id, text, state, after, more);
  const nier = (id: string, text: string, state: RoadState, after: string[] = [], more: Partial<RoadNode> = {}) => node(5, 6, id, text, state, after, more);
  const jetson = (id: string, text: string, state: RoadState, after: string[] = [], more: Partial<RoadNode> = {}) => node(4, 5, id, text, state, after, more);
  return {
    chapters: [
      {
        topic_id: 1,
        name: "rabbit",
        done: 3,
        total: 8,
        nodes: [
          rabbit("task:201", "Read the backup log", "done", [], { event_id: firstEvent }),
          rabbit("task:202", "Find why the timer fires at 02:00", "done", ["task:201"]),
          rabbit("q:203", "Which time should the backup run?", "done", ["task:202"], { sub: "You decided" }),
          rabbit("opt:203:1", "04:30, after updates", "done", ["q:203"], { sub: "Your choice" }),
          rabbit("opt:203:2", "02:00 as before or 06:00", "skip", ["q:203"]),
          rabbit("task:204", "Move the timer to 04:30", "run", ["opt:203:1"]),
          rabbit("q:12", "When should the backup run?", "you", ["task:204"], { item_id: 12 }),
          rabbit("task:205", "Restart the timer on rabbit", "lock", ["q:12"]),
          rabbit("gate:206", "", "gate", ["task:205"], { at: gateAt, thread_id: null }),
          rabbit("task:206", "Check two nights of backups", "lock", ["gate:206"]),
          rabbit("task:207", "Delete the old backup.service.bak", "lock", ["task:205"]),
          rabbit("task:208", "Write the backup page", "lock", ["task:206", "task:207"]),
        ],
        loose: [rabbit("task:209", "Prune the old snapshots", "ready")],
      },
      {
        topic_id: 5,
        name: "nier",
        done: 1,
        total: 3,
        nodes: [
          nier("task:301", "Draw the road map view", "done"),
          nier("task:302", "Fix image pasting", "run", ["task:301"]),
          nier("task:303", "Release the client", "ready", ["task:301"]),
        ],
        loose: [],
      },
      {
        topic_id: 4,
        name: "jetson",
        done: 0,
        total: 2,
        nodes: [
          jetson("task:401", "Mount the NVMe disk", "you"),
          jetson("task:402", "Move the data to the disk", "lock", ["task:401", "task:206"]),
          rabbit("task:206", "Check two nights of backups", "lock", []),
        ],
        loose: [],
      },
    ],
  };
}
