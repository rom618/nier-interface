import { useMemo } from "react";
import type { Item } from "../api/types";
import { pickItem } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, LinkBtn } from "./Primitives";

export function routeItems(items: Item[], topic: number | null): Item[] {
  return items.filter((i) => i.kind === "route" && !i.closed && i.topic_id === topic);
}

function Card({ item }: { item: Item }) {
  const choices = item.choices ?? [];
  const send = choices.findIndex((c) => c.id !== "dismiss");
  const dismiss = choices.findIndex((c) => c.id === "dismiss");
  const picked = useStore((s) => !!s.picks[item.id]);
  return (
    <div className="routecard" data-route={item.id}>
      <div className="rctext">{item.text}</div>
      {item.body && <pre className="rcbody">{item.body}</pre>}
      <div className="rcacts">
        {send >= 0 && (
          <Btn variant="primary" data-act="route-send" disabled={picked} onClick={() => void pickItem(item, send, "")}>
            {choices[send].label}
          </Btn>
        )}
        {dismiss >= 0 && (
          <LinkBtn data-act="route-dismiss" disabled={picked} onClick={() => void pickItem(item, dismiss, "")}>
            {choices[dismiss].label}
          </LinkBtn>
        )}
      </div>
    </div>
  );
}

export function RouteCards({ topic }: { topic: number | null }) {
  const items = useStore((s) => s.items);
  const list = useMemo(() => routeItems(items, topic), [items, topic]);
  if (!list.length) return null;
  return (
    <div className="routecards" id="routecards">
      {list.map((i) => (
        <Card key={i.id} item={i} />
      ))}
    </div>
  );
}
