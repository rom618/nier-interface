import { api, archive, expect, newTopic, shot, test, waitUntil } from "./live";

async function openChat(page: any) {
  await page.goto("/");
  await expect(page.locator("#chatBtn")).toBeVisible({ timeout: 15000 });
  await page.locator("#chatBtn").click();
  await expect(page.locator("#crumb .area").first()).toHaveText("Chat", { timeout: 15000 });
}

const routes = async (): Promise<any[]> => ((await api("GET", "/api/items")).json as any[]).filter((i) => i.kind === "route");

test.beforeEach(async () => {
  for (const r of await routes()) if (!r.closed) await api("POST", `/api/items/${r.id}/answer`, { choice: "dismiss" });
});

async function chatSay(page: any, text: string) {
  const box = page.locator("#msgbox");
  await box.click();
  await box.fill(text);
  await box.press("Enter");
}

async function makeTarget(): Promise<{ topicId: number; threadId: number; name: string }> {
  const all = (await api("GET", "/api/topics")).json as any[];
  for (const t of all) if (t.kind !== "chat" && t.state !== "archived" && /^(camille-live|manga-library)-/.test(t.name)) await archive(t.id);
  const t = await newTopic("manga-library");
  await api("PATCH", `/api/topics/${t.topicId}`, { goal: "My manga library: adding new volumes, fixing matches, renaming and removing duplicates" });
  return t;
}

const series = () => ["Berserk", "Vagabond", "Monster", "Vinland Saga", "Akira", "Gantz"][Date.now() % 6];
const work = () => `Please add the newest ${series()} volumes to my manga library.`;

test("UC-chat-1: a quick question in Chat is answered and no route card appears", async ({ page }) => {
  await openChat(page);
  const before = (await routes()).length;
  await chatSay(page, "What is 7 times 8? Answer with just the number.");
  await expect(page.locator(".msg.agent").filter({ hasText: "56" }).last()).toBeVisible({ timeout: 150000 });
  await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });
  await page.waitForTimeout(3000);
  await expect(page.locator(".routecard")).toHaveCount(0);
  expect((await routes()).length).toBe(before);
  await shot(page, "UC-chat-1");
});

test("UC-chat-2: topic work gets a Send to card, nothing reaches the topic before the click, one click delivers it and the topic's worker answers", async ({ page }) => {
  const t = await makeTarget();
  try {
    await openChat(page);
    const chat = (await api("GET", "/api/chat")).json;
    const known = new Set((await routes()).map((r) => r.id));
    await chatSay(page, work());
    await expect(page.locator(".routecard").filter({ hasText: t.name }).first()).toBeVisible({ timeout: 180000 });
    const card = page.locator(".routecard").filter({ hasText: t.name }).first();
    await expect(card.locator('[data-act="route-send"]')).toContainText(`Send to ${t.name}`);
    await expect(card.locator('[data-act="route-dismiss"]')).toBeVisible();
    await shot(page, "UC-chat-2-card");
    const fresh = (await routes()).filter((r) => !known.has(r.id) && !r.closed);
    expect(fresh.length).toBe(1);
    await page.waitForTimeout(3000);
    const ev = (await api("GET", `/api/threads/${t.threadId}/events?limit=50`)).json as any[];
    expect(ev.filter((e) => e.kind === "user_text")).toHaveLength(0);
    await card.locator('[data-act="route-send"]').click();
    await waitUntil(async () => {
      const e = (await api("GET", `/api/threads/${t.threadId}/events?limit=50`)).json as any[];
      return e.some((x) => x.kind === "user_text" && String(x.body?.text ?? "").includes("volumes"));
    }, 30000, "the message in the topic");
    await waitUntil(async () => {
      const e = (await api("GET", `/api/threads/${t.threadId}/events?limit=50`)).json as any[];
      return e.some((x) => x.kind === "assistant_text");
    }, 180000, "the topic worker's answer");
    const users = ((await api("GET", `/api/threads/${t.threadId}/events?limit=50`)).json as any[]).filter((e) => e.kind === "user_text");
    expect(users).toHaveLength(1);
    expect(chat.thread_id).not.toBe(t.threadId);
    await expect(page.locator(".routecard").filter({ hasText: t.name })).toHaveCount(0, { timeout: 10000 });
    await shot(page, "UC-chat-2");
  } finally {
    await archive(t.topicId);
  }
});

test("UC-chat-4: Not now on a route card sends nothing to the topic", async ({ page }) => {
  const t = await makeTarget();
  try {
    await openChat(page);
    await chatSay(page, work());
    const card = page.locator(".routecard").filter({ hasText: t.name }).first();
    await expect(card).toBeVisible({ timeout: 180000 });
    await card.locator('[data-act="route-dismiss"]').click();
    await expect(page.locator(".routecard").filter({ hasText: t.name })).toHaveCount(0, { timeout: 10000 });
    await page.waitForTimeout(5000);
    const ev = (await api("GET", `/api/threads/${t.threadId}/events?limit=50`)).json as any[];
    expect(ev.filter((e) => e.kind === "user_text" || e.kind === "assistant_text")).toHaveLength(0);
    await shot(page, "UC-chat-4");
  } finally {
    await archive(t.topicId);
  }
});
