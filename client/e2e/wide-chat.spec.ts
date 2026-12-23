import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

test.describe("wide conversation", () => {
  test("UC-wide-chat-1: a click on either side of the conversation widens it to the full width, another narrows it, the side margins of the chat view go with it, and the choice survives a reload", async ({ page }, info) => {
    test.skip(info.project.name.includes("phone"), "the side edges are a desktop feature");
    await start(page);
    await openTopic(page, "rabbit");
    const box = page.locator("#thread #inner");
    await expect(box).toBeVisible();
    const convo = page.locator(".convo");
    const narrow = (await box.boundingBox())?.width ?? 0;
    const full = (await convo.boundingBox())!.width;
    expect(narrow).toBeLessThan(full * 0.8);
    const pad = () => page.locator("#v-chat").evaluate((el) => getComputedStyle(el).paddingLeft + " " + getComputedStyle(el).paddingRight);
    expect(await pad()).not.toBe("0px 0px");

    await page.locator(".chatedge.left").click();
    await expect.poll(async () => (await box.boundingBox())?.width ?? 0).toBeGreaterThan(full * 0.85);
    await expect(page.locator(".chatedge.right")).toHaveAttribute("aria-pressed", "true");
    expect(await pad()).toBe("0px 0px");

    await page.reload();
    await expect(page.locator("#thread #inner")).toBeVisible();
    await expect.poll(async () => (await page.locator("#thread #inner").boundingBox())?.width ?? 0).toBeGreaterThan(full * 0.85);

    await page.locator(".chatedge.right").click();
    await expect.poll(async () => (await page.locator("#thread #inner").boundingBox())?.width ?? 0).toBeLessThan(full * 0.8);
    await expect(page.locator(".chatedge.left")).toHaveAttribute("title", "Widen the conversation");
  });
});
