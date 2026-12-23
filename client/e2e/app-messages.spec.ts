import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

const SOUNDS = "Can you check that the playlist rescan did not touch the Ciel alert sounds?";

test.describe("messages the app wrote", () => {
  test("UC-app-1: an agent message sits on the left behind a closed line that opens to the text, without the header", async ({ page }) => {
    await start(page);
    await openTopic(page, "music");
    const msg = page.locator(".msg.fromapp", { hasText: "Message from" });
    await expect(msg.locator("summary")).toContainText("Message from ciel \u203a alert noise after cold swaps");
    await expect(msg.locator("details")).not.toHaveAttribute("open", "");
    const box = await msg.boundingBox();
    const inner = await page.locator("#inner").boundingBox();
    expect(box!.x).toBeLessThan(inner!.x + 8);
    await msg.locator("summary").click({ position: { x: 6, y: 6 } });
    await expect(msg.locator(".appbody")).toHaveText(SOUNDS);
    await expect(msg).not.toContainText("sent through Nier");
  });

  test("UC-app-2: the sender link opens the thread it came from without toggling the fold", async ({ page }) => {
    await start(page);
    await openTopic(page, "music");
    const msg = page.locator(".msg.fromapp", { hasText: "Message from" });
    await msg.locator(".applink").click();
    await expect(page.locator("#crumb")).toContainText("ciel");
  });

  test("UC-app-3: other app messages and form answers are folded on the left too", async ({ page }) => {
    await start(page);
    await openTopic(page, "music");
    await expect(page.locator(".msg.fromapp", { hasText: "Nier: The person moved this thread here" }).locator("summary")).toBeVisible();
    const answers = page.locator("details.sent", { hasText: "Your answers in Nier" });
    await expect(answers.locator("summary")).toContainText("Your answers in Nier \u00b7 Rescan the whole library? \u2192 Oui");
    await expect(answers).not.toHaveAttribute("open", "");
    await answers.locator("summary").click();
    await expect(answers.locator(".chip.answer")).toContainText("Oui");
  });

  test.describe("desktop", () => {
    test.skip(({ isMobile }) => isMobile, "desktop surface");

    test("UC-app-4: the menu has no Send again, and the history search does not list the message", async ({ page }) => {
      await start(page);
      await openTopic(page, "music");
      const msg = page.locator(".msg.fromapp", { hasText: "Message from" });
      await msg.click({ position: { x: 10, y: 10 } });
      await msg.hover();
      await msg.getByRole("button", { name: "Message options" }).click();
      await expect(page.locator('[data-act="copy-msg"]')).toBeVisible();
      await expect(page.locator('[data-act="rewind-here"]')).toHaveText("Rewind to before this");
      await expect(page.locator('[data-act="reuse-msg"]')).toHaveCount(0);
      await page.keyboard.press("Escape");
      await page.keyboard.press("Control+r");
      await expect(page.locator("#hs")).toBeVisible();
      await page.locator("#hsq").fill("alert sounds");
      await expect(page.locator("#hsres .hsr")).toHaveCount(0);
    });

    test("UC-app-5: a search jump to an app message opens its fold", async ({ page }) => {
      await start(page);
      await openTopic(page, "ciel");
      await page.keyboard.press("Control+k");
      await page.locator("#swq").fill("alert sounds");
      await page.locator("#swAll .swhit").first().locator(".swopen").click();
      const jumped = page.locator(".msg.fromapp.jumped");
      await expect(jumped).toBeInViewport();
      await expect(jumped.locator("details")).toHaveAttribute("open", "");
      await expect(jumped.locator(".appbody")).toContainText("alert sounds");
    });

    test("UC-app-6: Ctrl+F finds text inside a closed app message and opens its fold", async ({ page }) => {
      await start(page);
      await openTopic(page, "music");
      await page.keyboard.press("Control+f");
      await page.locator("#findInput").fill("did not touch");
      await expect(page.locator("#findCount")).toHaveText("1 of 1");
      await expect(page.locator(".msg.fromapp", { hasText: "Message from" }).locator("details")).toHaveAttribute("open", "");
    });
  });
});
