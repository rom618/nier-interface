export interface Span {
  top: number;
  bottom: number;
}

export function flipsUp(anchor: Span, clip: Span, menuHeight: number, gap = 4): boolean {
  const below = clip.bottom - anchor.bottom - gap;
  const above = anchor.top - clip.top - gap;
  return below < menuHeight && above > below;
}

export function clipOf(el: HTMLElement): Span {
  let top = 0;
  let bottom = window.innerHeight;
  for (let p = el.parentElement; p; p = p.parentElement) {
    const o = getComputedStyle(p).overflowY;
    if (o === "auto" || o === "scroll" || o === "hidden") {
      const r = p.getBoundingClientRect();
      top = Math.max(top, r.top);
      bottom = Math.min(bottom, r.bottom);
    }
  }
  return { top, bottom };
}
