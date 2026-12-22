import { type Page, expect, test } from "@playwright/test";
import { post, start } from "./helpers";

async function chat(page: Page) {
  await page.locator("#chatBtn").click();
  await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
}

const events = async (page: Page, thread: number) => (await (await page.request.get(`/api/threads/${thread}/events`)).json()) as { kind: string; body: { text?: string; sent_text?: string } }[];

test.describe("La Poste", () => {
  test("UC-laposte-1: a new message is a Chat card; Send to the suggested topic hands it over labelled, only on the click", async ({ page }) => {
    await start(page);
    await chat(page);
    await post(page, "/dev/laposte-card", { from: "Mathieu", body: "the camera import fails", suggested: "camera", attachment: "log.txt" });
    const card = page.locator("#lpcards .lpcard");
    await expect(card).toHaveCount(1);
    await expect(card.locator(".lphead")).toContainText("Mathieu (laptop)");
    await expect(card.locator(".rcbody")).toHaveText("the camera import fails");
    await expect(card.locator(".lpatt")).toContainText("log.txt 2 KB");
    await expect(card.locator('[data-act="lp-send"]')).toHaveText("Send to camera");
    for (const act of ["lp-other", "lp-new", "lp-later", "lp-reply"]) await expect(card.locator(`[data-act="${act}"]`)).toBeVisible();
    expect((await events(page, 9)).filter((e) => e.body.text?.endsWith("the camera import fails"))).toHaveLength(0);
    await card.locator('[data-act="lp-send"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to camera");
    await expect(page.locator("#lpcards")).toHaveCount(0);
    const got = (await events(page, 9)).filter((e) => e.body.text?.endsWith("the camera import fails"));
    expect(got).toHaveLength(1);
    expect(got[0].body.sent_text).toMatch(/^<nier-app>/);
  });

  test("UC-laposte-7: a card to sort needs you now: amber Chat button, counted with what blocks you, a click opens the card", async ({ page, isMobile }) => {
    await start(page);
    await expect(page.locator("#chatBtn .dot")).toHaveCount(0);
    const before = isMobile ? 0 : Number(await page.locator("#todoB").textContent());
    const res = await post(page, "/dev/laposte-card", { from: "Paul", body: "can you look at R3 stock?" });
    const id = ((await res.json()) as { id: number }).id;
    await expect(page.locator("#chatBtn .dot")).toBeVisible();
    if (!isMobile) {
      await expect(page.locator("#todoB")).toHaveText(String(before + 1));
      await page.locator("#todoBtn").click();
      const row = page.locator(`#rb .ri.blk[data-id="${id}"]`);
      await expect(row).toBeVisible();
      await expect(row.locator(".chevb")).toHaveCount(0);
      await row.locator(".rtx").click();
      await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
      await expect(page.locator(`[data-laposte="${id}"]`)).toBeInViewport();
      await expect(page.locator("#prompt")).toHaveCount(0);
      await page.locator('.slot[data-topic="nier"]').click();
      await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    }
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator(`[data-laposte="${id}"]`)).toBeInViewport();
    await page.locator(`[data-laposte="${id}"] [data-act="lp-later"]`).click();
    await page.locator(`[data-laposte="${id}"] [data-act="lp-later-at"]`).first().click();
    await expect(page.locator("#chatBtn .dot")).toHaveCount(0);
  });

  test("UC-laposte-2: Other topic, New topic, Reply and Later", async ({ page }) => {
    await start(page);
    await chat(page);
    await post(page, "/dev/laposte-card", { from: "Yohan", body: "lunch?" });
    const card = page.locator("#lpcards .lpcard");
    await expect(card.locator('[data-act="lp-send"]')).toHaveCount(0);
    await expect(card.locator('[data-act="lp-other"]')).toHaveText("Send to a topic…");
    await card.locator('[data-act="lp-reply"]').click();
    await card.locator('textarea[aria-label="Reply"]').fill("yes, at noon");
    await card.locator('[data-act="lp-reply-send"]').click();
    await expect(card.locator(".lpreply")).toHaveText("You replied: yes, at noon");
    await expect(card).toHaveCount(1);
    await card.locator('[data-act="lp-later"]').click();
    await expect(card.locator('[data-act="lp-later-at"]')).toHaveText(["in 1 h", "in 4 h", "tomorrow 9:00"]);
    await card.locator('[data-act="lp-later-at"]').nth(1).click();
    await expect(page.locator("#toastT")).toHaveText("Back in 4 h");
    await expect(page.locator("#lpcards")).toHaveCount(0);

    await post(page, "/dev/laposte-card", { from: "Yohan", body: "printers on floor 2 are down" });
    await page.locator('#lpcards [data-act="lp-new"]').click();
    await expect(page.locator('#lpcards input[aria-label="New topic name"]')).toHaveValue("printers-floor-are");
    await page.locator('#lpcards input[aria-label="New topic name"]').fill("printers");
    await page.locator('#lpcards [data-act="lp-new-send"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to printers");

    await post(page, "/dev/laposte-card", { from: "Yohan", body: "rabbit question" });
    await page.locator('#lpcards [data-act="lp-other"]').click();
    await expect(page.locator("#swres")).toBeVisible();
    await expect(page.locator(".modal")).toContainText("Send this La Poste message to which topic?");
    await page.locator('.swopen[data-open="rabbit"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to rabbit");
  });

  test("UC-laposte-9: Refuse… asks for a reason on one line, Enter refuses with it, empty sends the default", async ({ page }) => {
    await start(page);
    await chat(page);
    await post(page, "/dev/laposte-card", { from: "Yohan", body: "buy a pony" });
    const card = page.locator("#lpcards .lpcard");
    await card.locator('[data-act="lp-refuse"]').click();
    const reason = card.locator('input[aria-label="Reason for refusing"]');
    await reason.fill("not my job");
    await reason.press("Enter");
    await expect(page.locator("#lpcards")).toHaveCount(0);
    await post(page, "/dev/laposte-card", { from: "Yohan", body: "another" });
    await card.locator('[data-act="lp-refuse"]').click();
    await card.locator('[data-act="lp-refuse-send"]').click();
    await expect(page.locator("#lpcards")).toHaveCount(0);
    const log = (await (await page.request.get("/dev/laposte-log")).json()) as { refused: { reason: string }[] };
    expect(log.refused.map((r) => r.reason)).toEqual(["not my job", "refused"]);
  });

  test("UC-laposte-8: Haiku's suggestion names the topic and thread; Send there and Enter on the card deliver into that thread", async ({ page }) => {
    await start(page);
    await chat(page);
    await post(page, "/dev/laposte-card", { from: "Mathieu", body: "deploy user lacks sudo", suggested: "camera", advice: { topic: "rabbit", thread: "sudoers entry for the deploy user", reason: "the deploy user's sudo rights" } });
    const card = page.locator("#lpcards .lpcard");
    await expect(card.locator(".lpadvice")).toHaveText("Suggestion: rabbit › sudoers entry for the deploy user — the deploy user's sudo rights");
    await expect(card.locator('[data-act="lp-there"]')).toHaveText("Send there");
    await expect(card.locator('[data-act="lp-send"]')).toHaveCount(0);
    await expect(card.locator('[data-act="lp-other"]')).toHaveText("Other topic…");
    for (const act of ["lp-new", "lp-later", "lp-reply"]) await expect(card.locator(`[data-act="${act}"]`)).toBeVisible();
    await card.locator('[data-act="lp-there"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to rabbit");
    expect((await events(page, 2)).filter((e) => e.body.text?.endsWith("deploy user lacks sudo"))).toHaveLength(1);
    expect((await events(page, 1)).filter((e) => e.body.text?.endsWith("deploy user lacks sudo"))).toHaveLength(0);

    await post(page, "/dev/laposte-card", { from: "Yohan", body: "printers on floor 2", advice: { new_topic: "printers", reason: "no topic is about printers" } });
    await expect(card.locator(".lpadvice")).toHaveText("Suggestion: new topic printers — no topic is about printers");
    await card.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("#toastT")).toHaveText("Sent to printers");
    await expect(page.locator("#lpcards")).toHaveCount(0);
  });

  test("UC-laposte-3: a reply delivered to a topic waits as a card there until Send to the agent", async ({ page }) => {
    await start(page);
    await post(page, "/dev/laposte-card", { stage: "topic", topic: "rabbit", from: "Mathieu", body: "backup is fine" });
    const card = page.locator("#lpcards .lpcard");
    await expect(card.locator(".lphead")).toContainText("message de Mathieu (laptop de Mathieu)");
    for (const act of ["lp-agent", "lp-reply", "lp-dismiss"]) await expect(card.locator(`[data-act="${act}"]`)).toBeVisible();
    await expect(card.locator('[data-act="lp-later"]')).toHaveCount(0);
    await card.locator('[data-act="lp-agent"]').click();
    await expect(page.locator("#lpcards")).toHaveCount(0);
    await expect(page.locator(".msg.fromapp").last()).toContainText("backup is fine");
    await expect(page.locator(".msg.fromapp").last().locator("summary")).toContainText("La Poste: message from Mathieu");
  });

  test("UC-laposte-4: Send La Poste message from a topic, and the Chat line when La Poste's popup sorts", async ({ page }) => {
    await start(page);
    await post(page, "/dev/laposte", { state: "live" });
    await page.reload();
    await expect(page.locator("#crumb")).toContainText("rabbit");
    await page.locator("#more").click();
    await page.locator("#laposteSend").click();
    await page.locator("#lpTo").fill("mathieu");
    await page.locator("#lpType").selectOption("info");
    await page.locator("#lpBody").fill("the backup ran");
    await page.locator("#lpSendBtn").click();
    await expect(page.locator("#toastT")).toHaveText("Sent to mathieu (LP-S1)");
    const log = (await (await page.request.post("/dev/laposte-log")).json()) as { sent: { to: string; type: string; body: string }[] };
    expect(log.sent).toEqual([expect.objectContaining({ to: "mathieu", type: "info", body: "the backup ran" })]);

    await post(page, "/dev/laposte", { state: "incompatible", detail: "protocole 2" });
    await page.reload();
    await chat(page);
    await expect(page.locator("#lpstatus")).toHaveText("La Poste changed its protocol: its own popup sorts new messages again.");
  });

  test("UC-laposte-4: no La Poste entry when it is off", async ({ page }) => {
    await start(page);
    await page.locator("#more").click();
    await expect(page.locator("#topicInfo")).toBeVisible();
    await expect(page.locator("#laposteSend")).toHaveCount(0);
  });
});
