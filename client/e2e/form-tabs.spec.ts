import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const SHOTS = "test-results/shots";
const QS = [
  "La Poste U1 : les messages réels de Paul et David sont arrivés dans Nier. Je sors la MR du brouillon ?",
  "comprehension 2.0 : la MR !722 est verte. Je la fusionne et je publie en préprod ?",
  "Conteneur vtg-reporting-sla-jarvis618 : il recréera ~/keep et ~/issues en root. Je l'arrête ?",
  "Diffusion de Nier dans l'entreprise : je prépare la brique nier ?",
  "sous-agents 3.2 : un agent de test a lancé rm -rf /tmp/tmp.* . J'ajoute une consigne ?",
  "Sixième question sur la suite du déploiement du client ?",
  "Septième question sur la rétention des sessions ?",
  "Huitième question sur le nom du dépôt ?",
];
const questions = (n: number) => QS.slice(0, n).map((question) => ({ question, header: "Question", options: [{ label: "Oui" }, { label: "Non" }] }));

for (const n of [2, 5, 8]) {
  test(`form tabs with ${n} questions`, async ({ page }, info) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: questions(n) } });
    const prompt = page.locator("#prompt");
    await expect(prompt).toBeVisible();
    const nav = prompt.locator(".prnav2");
    await expect(nav).toBeVisible();
    const box = (await prompt.boundingBox())!;
    for (const b of await nav.locator("button").all()) {
      const r = (await b.boundingBox())!;
      expect(r.x + r.width).toBeLessThanOrEqual(box.x + box.width + 1);
      expect(await b.evaluate((e) => e.scrollWidth <= e.clientWidth + 1)).toBe(true);
    }
    if (n > 6) {
      await expect(prompt.locator(".pdrop")).toContainText(`1/${n}`);
      await prompt.locator(".pdsel").selectOption(String(n - 1));
      await expect(prompt.locator(".pdrop")).toContainText(`${n}/${n}`);
    } else {
      const tabs = prompt.locator(".ptabs .ptab");
      await expect(tabs).toHaveCount(n);
      const texts = await tabs.allTextContents();
      expect(new Set(texts).size).toBe(n);
      await expect(tabs.first()).toHaveAttribute("title", QS[0]);
      await page.keyboard.press("Tab");
      await expect(prompt.locator(".ptab.on")).toContainText("2");
    }
    await page.screenshot({ path: `${SHOTS}/${n}-${info.project.name}.png` });
  });
}

test("free text on the first question, then Enter: the next question's choices have the focus, not its text field", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: questions(2) } });
  const prompt = page.locator("#prompt");
  await expect(prompt).toBeVisible();
  await prompt.locator(".pfin").first().click();
  await page.keyboard.type("my own answer");
  await page.keyboard.press("Enter");
  await expect(prompt.locator(".ptab.on")).toContainText("2");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pfin") ?? false)).toBe(false);
});

test("a single-answer question shows round markers and says One answer; a multi-answer one shows boxes and says Several answers", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: [{ question: "Which one?", header: "One", options: [{ label: "A" }, { label: "B" }] }, { question: "Which ones?", header: "Many", multiSelect: true, options: [{ label: "C" }, { label: "D" }] }] } });
  const prompt = page.locator("#prompt");
  await expect(prompt.locator(".prhint")).toHaveText("One answer");
  await expect(prompt.locator(".opt .rb")).toHaveCount(2);
  await page.keyboard.press("Tab");
  await expect(prompt.locator(".prhint")).toHaveText("Several answers");
  await expect(prompt.locator(".opt .cb")).toHaveCount(2);
});
