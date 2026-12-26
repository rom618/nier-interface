import type { RoadChapter, RoadNode } from "../api/types";
import { layoutRoad, nodeName, nodeSub, nodeTitle, stateLabel, unlocks, type RoadBox, type RoadEdge } from "../logic/roadmap";
import { dismissItem, openNode } from "../store/actions";
import { RoadStateIcon } from "./Icon";
import { Btn, LinkBtn } from "./Primitives";

const OPEN = ["ready", "run", "lock"];

export type TopicName = (id: number) => string;
export type Pick = (node: RoadNode) => void;

interface MapProps {
  chapter: RoadChapter;
  width: number;
  vertical: boolean;
  sel: string | null;
  topicName: TopicName;
  onPick: Pick;
}

const foreign = (node: RoadNode, topic: number, name: TopicName) => (node.topic_id === topic ? null : name(node.topic_id));

const pathOf = (e: RoadEdge) => e.points.map(([x, y], i) => `${i ? "L" : "M"}${x} ${y}`).join(" ");

function NodeButton({ box, node, topic, sel, onPick }: { box?: RoadBox; node: RoadNode; topic: string | null; sel: boolean; onPick: Pick }) {
  const style = box && { left: box.x, top: box.y, width: box.w, height: box.h };
  return (
    <button type="button" className={`rn ${node.state}${sel ? " sel" : ""}`} data-node={node.id} data-state={node.state} aria-label={nodeName(node, topic)} aria-pressed={sel} title={nodeTitle(node)} style={style} onClick={() => onPick(node)}>
      <span className="rnt">{nodeTitle(node)}</span>
      <small>
        <RoadStateIcon state={node.state} />
        <span>{nodeSub(node, topic)}</span>
      </small>
    </button>
  );
}

export function RoadChapterMap({ chapter, width, vertical, sel, topicName, onPick }: MapProps) {
  const map = layoutRoad(chapter.nodes, { vertical, width });
  const edges = [...map.edges].sort((a, b) => Number(a.kind === "lit") - Number(b.kind === "lit"));
  const empty = !chapter.nodes.length && !chapter.loose.length;
  return (
    <section className="roadch" data-chapter={chapter.topic_id} aria-label={chapter.name}>
      <div className="roadct">
        <h3>{chapter.name}</h3>
        {chapter.total > 0 && (
          <span>
            {chapter.done} of {chapter.total} done
          </span>
        )}
      </div>
      {empty && <p className="roadempty">Nothing is planned in this topic yet.</p>}
      {map.boxes.length > 0 && (
        <div className="roadpan">
          <div className="roadmap" style={{ width: map.width, height: map.height }}>
            <svg width={map.width} height={map.height} aria-hidden="true">
              {edges.map((e) => (
                <path key={`${e.from}>${e.to}`} className={e.kind} data-edge={`${e.from}>${e.to}`} d={pathOf(e)} />
              ))}
            </svg>
            {map.boxes.map((b) => (
              <NodeButton key={b.node.id} box={b} node={b.node} topic={foreign(b.node, chapter.topic_id, topicName)} sel={sel === b.node.id} onPick={onPick} />
            ))}
          </div>
        </div>
      )}
      {chapter.loose.length > 0 && (
        <details className="agdone roadloose">
          <summary>No order given ({chapter.loose.length})</summary>
          <div className="roadgrid">
            {chapter.loose.map((n) => (
              <NodeButton key={n.id} node={n} topic={foreign(n, chapter.topic_id, topicName)} sel={sel === n.id} onPick={onPick} />
            ))}
          </div>
        </details>
      )}
    </section>
  );
}

function Links({ label, nodes, onPick }: { label: string; nodes: RoadNode[]; onPick: Pick }) {
  return (
    <div className="roadrel" data-rel={label}>
      <div className="roadlbl">{label}</div>
      {nodes.length
        ? nodes.map((n) => (
            <LinkBtn key={n.id} title={nodeTitle(n)} onClick={() => onPick(n)}>
              {nodeTitle(n)}
            </LinkBtn>
          ))
        : "Nothing"}
    </div>
  );
}

export function RoadDetail({ node, all, topicName, onPick }: { node: RoadNode; all: RoadNode[]; topicName: TopicName; onPick: Pick }) {
  const before = node.after.map((id) => all.find((n) => n.id === id)).filter((n): n is RoadNode => !!n);
  return (
    <>
      <div className="roadhead">
        <b>{nodeTitle(node)}</b>
        <div className="roadlbl">{topicName(node.topic_id)}</div>
      </div>
      <div className="roadrel" data-rel="State">
        <div className="roadlbl">State</div>
        {node.state === "gate" ? `Opens at ${nodeSub(node, null)}` : stateLabel(node.state)}
        {node.state !== "gate" && node.sub && `, ${node.sub}`}
      </div>
      <Links label="Comes after" nodes={before} onPick={onPick} />
      <Links label="Unlocks" nodes={unlocks(all, node.id)} onPick={onPick} />
      {node.state !== "gate" && (
        <Btn variant="primary" className="roadgo" data-act="road-open" onClick={() => openNode(node.topic_id, node.thread_id ?? null, node.event_id ?? null)}>
          Open conversation
        </Btn>
      )}
      {node.kind === "task" && node.item_id != null && OPEN.includes(node.state) && (
        <LinkBtn data-act="road-dismiss" title="Drop this task" onClick={() => dismissItem(node.item_id!)}>
          Dismiss
        </LinkBtn>
      )}
    </>
  );
}
