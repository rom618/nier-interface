import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { RoadChapter, RoadNode } from "../api/types";
import { pickNow } from "../logic/roadmap";
import { chooseChapter, selectNode } from "../store/actions";
import { useStore } from "../store/store";
import { useMobile } from "./Primitives";
import { RoadChapterMap, RoadDetail } from "./RoadmapParts";

const MARGIN = 2;

const planned = (c: RoadChapter) => c.nodes.length > 0 || c.loose.length > 0;

const nodesOf = (chapters: RoadChapter[]) => chapters.flatMap((c) => [...c.nodes, ...c.loose]);

function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => setWidth(el.clientWidth - MARGIN);
    read();
    const seen = new ResizeObserver(read);
    seen.observe(el);
    return () => seen.disconnect();
  }, []);
  return [ref, width] as const;
}

function reveal(body: HTMLElement | null, id: string | null, center: boolean) {
  if (!body || id === null) return;
  const node = body.querySelector<HTMLElement>(`[data-node="${CSS.escape(id)}"]`);
  node?.scrollIntoView({ block: center ? "center" : "nearest", inline: center ? "center" : "nearest" });
}

function Caps({ chapters, current }: { chapters: RoadChapter[]; current: number | "all" }) {
  return (
    <div className="roadcaps" role="group" aria-label="Chapters">
      <button type="button" aria-pressed={current === "all"} data-chapter="all" onClick={() => chooseChapter("all")}>
        <b>All topics</b>
        <span>
          {chapters.filter(planned).length} {chapters.filter(planned).length === 1 ? "chapter" : "chapters"}
        </span>
      </button>
      {chapters.map((c) => (
        <button type="button" key={c.topic_id} aria-pressed={current === c.topic_id} data-chapter={c.topic_id} onClick={() => chooseChapter(c.topic_id)}>
          <b>{c.name}</b>
          <span>{c.total > 0 ? `${c.done} of ${c.total} done` : "Nothing yet"}</span>
        </button>
      ))}
    </div>
  );
}

export function Roadmap() {
  const data = useStore((s) => s.roadmap);
  const error = useStore((s) => s.roadError);
  const wanted = useStore((s) => s.roadTopic);
  const picked = useStore((s) => s.roadSel);
  const topics = useStore((s) => s.topics);
  const vertical = useMobile();
  const [body, width] = useWidth();
  const centred = useRef<number | "all" | null>(null);

  const every = data?.chapters ?? [];
  const chapters = every.filter((c) => planned(c) || c.topic_id === wanted);
  const current = chapters.some((c) => c.topic_id === wanted) ? (wanted as number) : "all";
  const shown = chapters.filter((c) => (current === "all" ? planned(c) : c.topic_id === current));
  const all = nodesOf(every);
  const now = shown.length ? pickNow(shown[0]) : null;
  const sel = picked !== null && all.some((n) => n.id === picked) ? picked : now;
  const node = nodesOf(shown).find((n) => n.id === sel) ?? all.find((n) => n.id === sel);
  const topicName = (id: number) => every.find((c) => c.topic_id === id)?.name ?? topics.find((t) => t.id === id)?.name ?? "another topic";

  const pick = (n: RoadNode) => {
    if (!nodesOf(shown).some((x) => x.id === n.id)) chooseChapter(n.topic_id);
    selectNode(n.id);
    requestAnimationFrame(() => reveal(body.current, n.id, false));
  };

  useEffect(() => {
    if (!width || !data || centred.current === current) return;
    centred.current = current;
    if (current === "all") body.current?.scrollTo(0, 0);
    else reveal(body.current, now, true);
  }, [width, data, current, now, body]);

  return (
    <section className="view road" id="v-roadmap" aria-label="Road map">
      <h2>Road map</h2>
      {data && chapters.length > 0 && <Caps chapters={chapters} current={current} />}
      <div className="roadbody" ref={body}>
        {!data && <p className="roadempty">{error ? `Road map not loaded: ${error}` : "Loading the road map..."}</p>}
        {data && !shown.length && <p className="roadempty">Nothing is planned yet: the tasks of your topics show here with their order.</p>}
        {width > 0 && shown.map((c) => <RoadChapterMap key={c.topic_id} chapter={c} width={width} vertical={vertical} sel={sel} topicName={topicName} onPick={pick} />)}
      </div>
      {node && (
        <div className="roaddet" aria-live="polite">
          <RoadDetail node={node} all={all} topicName={topicName} onPick={pick} />
        </div>
      )}
    </section>
  );
}
