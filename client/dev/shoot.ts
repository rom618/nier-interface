import { chromium } from "@playwright/test";

const [url, out, w, h, theme, script] = process.argv.slice(2);
const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: Number(w), height: Number(h) }, colorScheme: (theme as "light" | "dark") || "light", deviceScaleFactor: 1 });
const page = await ctx.newPage();
page.on("pageerror", (e) => process.stderr.write(`pageerror: ${e.message}\n`));
page.on("console", (m) => {
  if (m.type() === "error") process.stderr.write(`console: ${m.text()}\n`);
});
await page.goto(url);
await page.waitForSelector(".slot");
await page.waitForTimeout(600);
if (script) await page.evaluate(script);
await page.waitForTimeout(500);
await page.screenshot({ path: out });
await browser.close();
