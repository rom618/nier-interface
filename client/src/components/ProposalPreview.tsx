import { useEffect } from "react";
import type { Item } from "../api/types";
import { rowChoices } from "../logic/outbox";
import { useInsteadNote } from "../logic/route";
import { loadPreview, pickItem } from "../store/actions";
import { useStore } from "../store/store";
import { LinkBtn } from "./Primitives";

export function ProposalPreview({ item }: { item: Item }) {
  const text = useStore((s) => s.previews[item.id]);
  useEffect(() => loadPreview(item.id), [item.id]);
  const refuse = rowChoices(item).findIndex((c) => c.ans === "refuse");
  const similar = item.similar;
  return (
    <>
      {text && (
        <div className="prev" data-preview={item.id}>
          <b>Accept will:</b> {text}
        </div>
      )}
      {similar && refuse >= 0 && (
        <div className="prev rcsim" data-similar={similar.name}>
          <span>
            Similar: <b>{similar.name}</b>, use it instead?
          </span>
          <LinkBtn data-act="use-similar" onClick={() => void pickItem(item, refuse, useInsteadNote(similar.name))}>
            Use {similar.name} instead
          </LinkBtn>
        </div>
      )}
    </>
  );
}
