type Scroller = EventTarget & { scrollTop: number };

/** WebKitGTK can end a touchpad or wheel scroll at a fractional offset that blurs the text until the next scroll; a 1px round trip re-snaps it. */
export function snapAfterWheel(el: Scroller): () => void {
  let wheeled = false;
  const wheel = () => {
    wheeled = true;
  };
  const end = () => {
    if (!wheeled) return;
    wheeled = false;
    const top = el.scrollTop;
    el.scrollTop = top > 0 ? top - 1 : top + 1;
    el.scrollTop = top;
  };
  el.addEventListener("wheel", wheel, { passive: true });
  el.addEventListener("scrollend", end);
  return () => {
    el.removeEventListener("wheel", wheel);
    el.removeEventListener("scrollend", end);
  };
}
