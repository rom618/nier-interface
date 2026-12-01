const COPIED = ["fontFamily", "fontSize", "fontWeight", "lineHeight", "letterSpacing", "paddingTop", "paddingBottom", "paddingLeft", "paddingRight", "boxSizing", "wordBreak", "overflowWrap", "whiteSpace", "tabSize"] as const;

let probe: HTMLTextAreaElement | null = null;

function getProbe(): HTMLTextAreaElement {
  if (probe && probe.isConnected) return probe;
  probe = document.createElement("textarea");
  probe.setAttribute("aria-hidden", "true");
  probe.tabIndex = -1;
  probe.rows = 1;
  Object.assign(probe.style, { position: "fixed", left: "-9999px", top: "0", height: "0", minHeight: "0", visibility: "hidden", pointerEvents: "none", overflow: "hidden", border: "0" });
  document.body.appendChild(probe);
  return probe;
}

export function measureHeight(el: HTMLTextAreaElement, value: string): number {
  const p = getProbe();
  const cs = getComputedStyle(el);
  for (const k of COPIED) p.style[k] = cs[k];
  p.style.width = `${el.getBoundingClientRect().width}px`;
  p.value = value || " ";
  return p.scrollHeight;
}

export function fitHeight(el: HTMLTextAreaElement, value: string, max: number): void {
  const full = measureHeight(el, value);
  const min = parseFloat(getComputedStyle(el).minHeight) || 0;
  const next = Math.max(min, Math.min(full, max));
  if (el.style.height !== `${next}px`) el.style.height = `${next}px`;
  const overflow = full > max ? "auto" : "hidden";
  if (el.style.overflowY !== overflow) el.style.overflowY = overflow;
}
