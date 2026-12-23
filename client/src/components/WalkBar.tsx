import { useEffect } from "react";
import { findThread } from "../logic/threads";
import { waitingIn, walkNext } from "../logic/walk";
import { endWalk, walkBack, walkStep } from "../store/actions";
import { useStore } from "../store/store";
import { Btn } from "./Primitives";

export function WalkBar() {
  const walk = useStore((s) => s.walk);
  const items = useStore((s) => s.items);
  const topics = useStore((s) => s.topics);
  const current = useStore((s) => s.current);
  const left = !!walk && current !== walk.queue[walk.i].thread;

  useEffect(() => {
    if (left) endWalk();
  }, [left]);

  if (!walk || left) return null;
  const waits = !!waitingIn(items, walk.queue[walk.i]);
  const prev = walkNext(walk, items, -1);
  const next = walkNext(walk, items, 1);
  const nextName = next === null ? null : topics.find((t) => t.id === walk.queue[next].topic)?.name;
  const from = walk.from === null ? null : findThread(topics, walk.from)?.topic.name;

  return (
    <div className="walk" id="walk" role="group" aria-label="Waiting on you">
      <span className="walkc" role="status">
        {waits ? `Waiting on you: ${walk.i + 1} of ${walk.queue.length}` : "Answered"}
      </span>
      {prev !== null && (
        <Btn small data-act="walkprev" onClick={() => walkStep(-1)}>
          Previous
        </Btn>
      )}
      {next !== null && (
        <Btn small variant={waits ? "plain" : "primary"} data-act="walknext" onClick={() => walkStep(1)}>
          Next: {nextName}
        </Btn>
      )}
      <Btn small variant={!waits && next === null ? "primary" : "ghost"} data-act="walkback" onClick={walkBack}>
        {from ? `Back to ${from}` : "Done"}
      </Btn>
    </div>
  );
}
