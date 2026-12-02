import { useEffect } from "react";
import type { Item } from "../api/types";
import { loadPreview } from "../store/actions";
import { useStore } from "../store/store";

export function ProposalPreview({ item }: { item: Item }) {
  const text = useStore((s) => s.previews[item.id]);
  useEffect(() => loadPreview(item.id), [item.id]);
  if (!text) return null;
  return (
    <div className="prev" data-preview={item.id}>
      <b>Accept will:</b> {text}
    </div>
  );
}
