import { type Page, chromium } from "@playwright/test";

const base = process.env.BASE ?? "http://127.0.0.1:7341";
const out = process.argv[2] ?? "/tmp/shots";
const only = process.argv[3];

const views = [
  { name: "desktop", w: 1440, h: 900, mobile: false },
  { name: "phone", w: 393, h: 852, mobile: true },
];
const themes = ["light", "dark"] as const;

type Scenario = { name: string; run: (p: Page, mobile: boolean) => Promise<void> };
const scenarios: Scenario[] = [
  { name: "chat", run: async () => undefined },
  { name: "stats", run: async (p) => void (await p.locator("#statsBtn").click()) },
  {
    name: "live",
    run: async (p, mobile) => {
      await p.request.post(`${base}/dev/start-turn`);
      await p.locator('.slot[data-topic="nier"]').click();
      await p.waitForTimeout(6500);
      if (mobile) await p.locator("#agChip").click();
    },
  },
  {
    name: "switcher",
    run: async (p) => {
      await p.locator("#swBtn").dispatchEvent("click");
    },
  },
  {
    name: "triage",
    run: async (p, mobile) => {
      if (mobile) {
        await p.locator("#needChip").click();
        await p.locator('[data-act="triage"]').click();
      } else await p.locator('[data-act="triage"]').click();
    },
  },
  {
    name: "help",
    run: async (p) => {
      await p.locator("#gear").click();
      await p.locator("#helpBtn").click();
    },
  },
  {
    name: "later",
    run: async (p) => {
      await p.locator('.slot[data-topic="camera"]').click();
      await p.locator('.slot[data-topic="rabbit"]').click();
      await p.locator("#laterChip").click();
      await p.locator('.laterpop .ri[data-id="3"] .rr').click();
    },
  },
];

const browser = await chromium.launch();
for (const v of views) {
  for (const theme of themes) {
    for (const s of scenarios) {
      if (only && s.name !== only) continue;
      await fetch(`${base}/dev/reset`, { method: "POST", body: "{}" });
      const ctx = await browser.newContext({ viewport: { width: v.w, height: v.h }, colorScheme: theme, isMobile: v.mobile, hasTouch: v.mobile, deviceScaleFactor: 1 });
      const page = await ctx.newPage();
      page.on("pageerror", (e) => process.stderr.write(`pageerror ${s.name}: ${e.message}\n`));
      await page.goto(base);
      await page.waitForSelector(".slot[data-topic]");
      await page.waitForTimeout(700);
      await s.run(page, v.mobile);
      await page.waitForTimeout(500);
      await page.screenshot({ path: `${out}/${v.name}-${theme}-${s.name}.png` });
      await ctx.close();
    }
  }
}
await browser.close();
