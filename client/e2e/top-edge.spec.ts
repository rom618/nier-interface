import { expect, test } from "@playwright/test";

test("a solid strip gives iOS the color behind the status bar", async ({ page }) => {
  await page.goto("/");
  const found = await page.evaluate(() => {
    const strip = document.querySelector(".top-edge");
    if (!strip) return null;
    const style = getComputedStyle(strip);
    const probe = document.createElement("i");
    probe.style.color = "var(--bg)";
    document.body.append(probe);
    const wanted = getComputedStyle(probe).color;
    probe.remove();
    const box = strip.getBoundingClientRect();
    return {
      first: document.body.firstElementChild === strip,
      position: style.position,
      top: box.top,
      wide: box.width >= innerWidth,
      high: box.height > 10,
      solid: style.backgroundColor === wanted,
      clip: style.backgroundClip,
      clicks: style.pointerEvents,
      bar: document.querySelector('meta[name="apple-mobile-web-app-status-bar-style"]')?.getAttribute("content") ?? "default",
    };
  });
  expect(found).toEqual({ first: true, position: "fixed", top: 0, wide: true, high: true, solid: true, clip: "text", clicks: "none", bar: "default" });
});
