import { api, archive, expect, newTopic, openByName, shot, test } from "./live";

const EMPTY = Array.from({ length: 20 }, () => null);

async function clearSlots() {
  const view = (await api("GET", "/api/slots")).json;
  for (let i = 0; i < view.pinned.length; i++) {
    if (view.pinned[i]) await api("POST", `/api/slots/${i + 1}/pin`, { pinned: false });
  }
  await api("PUT", "/api/slots", { slots: EMPTY });
}

async function setup(prefix: string) {
  await clearSlots();
  const a = await newTopic(`${prefix}a`);
  const b = await newTopic(`${prefix}b`);
  const slots = [...EMPTY] as (number | null)[];
  slots[7] = a.topicId;
  slots[8] = b.topicId;
  await api("PUT", "/api/slots", { slots });
  return { a, b };
}

async function slotsNow(): Promise<(number | null)[]> {
  return (await api("GET", "/api/slots")).json.slots;
}

async function cleanup(...ids: number[]) {
  await clearSlots();
  for (const id of ids) await archive(id);
}

test("UC-slots-1: Ctrl+digit places the open topic in that slot and pins it", async ({ page }) => {
  const { a, b } = await setup("sl1");
  try {
    await openByName(page, a.name);
    await page.locator("#msgbox").click();
    await page.keyboard.press("Control+Digit3");
    await expect.poll(async () => (await slotsNow())[2]).toBe(a.topicId);
    await expect(page.locator('.slot[data-i="2"]')).toHaveAttribute("data-topic", a.name);
    await expect.poll(async () => (await api("GET", "/api/slots")).json.pinned[2]).toBe(true);
    expect((await slotsNow())[8]).toBe(b.topicId);
    await shot(page, "UC-slots-1");
  } finally {
    await cleanup(a.topicId, b.topicId);
  }
});

test("UC-slots-1b: Ctrl+Shift+digit places the open topic in slot 13", async ({ page }) => {
  const { a, b } = await setup("sl2");
  try {
    await openByName(page, a.name);
    await page.locator("#msgbox").click();
    await page.keyboard.press("Control+Shift+Digit3");
    await expect.poll(async () => (await slotsNow())[12]).toBe(a.topicId);
    await shot(page, "UC-slots-1b");
  } finally {
    await cleanup(a.topicId, b.topicId);
  }
});

test("UC-slots-5: a plain digit typed in the box types the digit and switches nothing", async ({ page }) => {
  const { a, b } = await setup("sl3");
  try {
    await openByName(page, a.name);
    await page.locator("#msgbox").click();
    await page.keyboard.press("Digit9");
    await expect(page.locator("#msgbox")).toHaveValue("9");
    await expect(page.locator("#crumb .area").first()).toHaveText(a.name);
    expect((await slotsNow())[8]).toBe(b.topicId);
  } finally {
    await cleanup(a.topicId, b.topicId);
  }
});

test("UC-slots-4: Alt+digit switches to that slot while typing in the box", async ({ page }) => {
  const { a, b } = await setup("sl4");
  try {
    await openByName(page, a.name);
    await page.locator("#msgbox").click();
    await page.keyboard.type("draft");
    await page.keyboard.press("Alt+Digit9");
    await expect(page.locator("#crumb .area").first()).toHaveText(b.name);
    await page.keyboard.press("Alt+Digit8");
    await expect(page.locator("#crumb .area").first()).toHaveText(a.name);
    await shot(page, "UC-slots-4");
  } finally {
    await cleanup(a.topicId, b.topicId);
  }
});
