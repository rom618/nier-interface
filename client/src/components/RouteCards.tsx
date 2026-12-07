import { useMemo, useState } from "react";
import type { Item } from "../api/types";
import { pickItem, sendRoute, startRoutePick } from "../store/actions";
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
  const [edit, setEdit] = useState<string | null>(null);
  const text = edit ?? undefined;
  const similar = item.similar;
  return (
    <div className="routecard" data-route={item.id}>
      <div className="rctext">{item.text}</div>
      {edit === null ? (
        item.body && <pre className="rcbody">{item.body}</pre>
      ) : (
        <textarea className="rcedit" aria-label="Message to send" value={edit} autoFocus onChange={(e) => setEdit(e.target.value)} />
      )}
      {similar && (
        <div className="rcsim" data-similar={similar.name}>
          <span>
            Similar: <b>{similar.name}</b>, send there?
          </span>
          <LinkBtn data-act="route-similar" disabled={picked} onClick={() => void sendRoute(item, similar.topic_id, text)}>
            Send to {similar.name}
          </LinkBtn>
        </div>
      )}
      <div className="rcacts">
        {send >= 0 && (
          <Btn variant="primary" data-act="route-send" disabled={picked || edit?.trim() === ""} onClick={() => void (edit === null ? pickItem(item, send, "") : sendRoute(item, undefined, edit))}>
            {choices[send].label}
          </Btn>
        )}
        <LinkBtn data-act="route-edit" disabled={picked} onClick={() => setEdit(edit === null ? (item.body ?? "") : null)}>
          {edit === null ? "Edit" : "Cancel edit"}
        </LinkBtn>
        <LinkBtn data-act="route-elsewhere" disabled={picked} onClick={() => startRoutePick(item, text)}>
          Send elsewhere
        </LinkBtn>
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
