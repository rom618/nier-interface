import { chromium } from "@playwright/test";

const [file, out, w, h, theme] = process.argv.slice(2);
const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: Number(w), height: Number(h) }, colorScheme: (theme as "light" | "dark") || "light" });
const page = await ctx.newPage();
await page.route("**/fonts.googleapis.com/**", (r) => r.abort());
await page.goto(`file://${file}`);
await page.waitForTimeout(1200);
await page.screenshot({ path: out });
await browser.close();
