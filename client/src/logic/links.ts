export function externalHref(href: string | null): string | null {
  if (!href) return null;
  return /^(https?:\/\/|mailto:)/i.test(href) ? href : null;
}

export function installExternalLinks(open: (url: string) => Promise<unknown>): () => void {
  const on = (e: MouseEvent) => {
    if (e.defaultPrevented || e.button !== 0) return;
    const a = (e.target as Element | null)?.closest?.("a[href]");
    const url = externalHref(a?.getAttribute("href") ?? null);
    if (!url) return;
    e.preventDefault();
    void open(url).catch(() => undefined);
  };
  document.addEventListener("click", on);
  return () => document.removeEventListener("click", on);
}
