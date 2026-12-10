import { expect, test } from "@playwright/test";
import { type Page, expect as ex } from "@playwright/test";
import { isPhone, openTopic, sideView, start } from "./helpers";

const unfold = async (page: Page) => {
  await ex(page.locator(".rfold").first()).toBeVisible();
  const closed = page.locator('.rfold[aria-expanded="false"]');
  while ((await closed.count()) > 0) await closed.first().click();
};

const toList = async (page: Page) => {
  if (await page.locator("#readerList").isVisible()) await page.locator("#readerList").click();
};

test.describe("reader", () => {
  test("UC-reader-1: the logo opens the briques by category with tags, a brique opens its overview, Back returns", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await expect(page.locator("#v-reader")).toBeVisible();
    await expect(page.locator("#readerIntro")).toHaveText("Briques installed on this machine by the concierge");
    await expect(page.locator(".rsec")).toHaveCount(2);
    await expect(page.locator(".rsec").first()).toHaveAttribute("data-section", "agents");
    await expect(page.locator('.rsec[data-section="developpement"] .rfold')).toContainText("Development");
    await expect(page.locator('[data-section="agents"] .rrow')).toHaveCount(0);
    await expect(page.locator("#readerLog")).toHaveCount(0);
    await unfold(page);
    const row = page.locator('.rrow[data-path="adminsys/brique.yaml"]');
    await expect(row.locator(".rs")).toHaveText("La référence de l'infrastructure de l'équipe : serveurs, réseau et sauvegardes.");
    await expect(row.locator(".rtags .rstat")).toHaveText(["tech, adminsys", "All tools"]);
    await row.click();
    await expect(page.locator("#readerPath")).toHaveText("replicant/adminsys/brique.yaml");
    await expect(page.locator("#readerFront .rtitle")).toHaveText("Administration système");
    await expect(page.locator("#readerFront .rsum")).toContainText("La référence de l'infrastructure");
    await expect(page.locator("#readerDoc")).toContainText("Who it is for: tech, adminsys");
    await expect(page.locator('[data-section="developpement"] .rrow.kid')).toHaveText(["What it does", "Skill: ssh"]);
    await page.locator("#readerBack").click();
    await expect(page.locator("#v-reader")).toHaveCount(0);
    await expect(page.locator("#crumb")).toContainText("rabbit");
  });

  test("UC-reader-2: relative links open in place and links leaving the repo do not", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await unfold(page);
    await page.locator('.rrow[data-path="adminsys/brique.yaml"]').click();
    await page.locator('#readerDoc a.mdpage:has-text("What it does")').click();
    await expect(page.locator("#readerPath")).toHaveText("replicant/adminsys/README.md");
    await expect(page.locator('#readerDoc a:has-text("lien hors du dossier")')).toHaveCount(0);
    await page.locator('#readerDoc a.mdpage:has-text("ssh")').click();
    await expect(page.locator("#readerPath")).toHaveText("replicant/adminsys/skills/ssh/SKILL.md");
    await page.locator('#readerDoc a.mdpage:has-text("la brique")').click();
    await expect(page.locator("#readerPath")).toHaveText("replicant/adminsys/README.md");
  });

  test("UC-reader-3: the docs repos list topics with status and search the full text", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="infra"]').click();
    await expect(page.locator("#readerIntro")).toHaveCount(0);
    await unfold(page);
    const row = page.locator('.rrow[data-path="topics/nier-interface.md"]');
    await expect(row).toContainText("Nier, live on desk");
    await expect(row.locator(".rstat")).toHaveText("active");
    await page.locator("#readerSearch").fill("zanzibar");
    await expect(page.locator("#readerHits .rrow")).toHaveCount(1);
    await page.locator("#readerHits .rrow").click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/nier-interface/design.md");
    await page.locator('#readerDoc a.mdpage:has-text("the topic")').click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/nier-interface.md");
  });

  test("UC-reader-4: the docs button of a topic opens its doc page, Files stays a tab", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await expect(page.locator(isPhone(page) ? "#filesChip" : "#tabFiles")).toBeVisible();
    await page.locator("#docChip").click();
    await expect(page.locator("#readerPath")).toHaveText("infra/topics/nier-interface.md");
    await expect(page.locator("#readerDoc")).toContainText("Nier interface");
    await page.locator("#readerBack").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await sideView(page, "files");
    await expect(page.locator("#filesPanel")).toBeVisible();
  });

  test("UC-reader-5: Propose a change on a brique drafts a conciergerie request in Chat, Ask to change this names a docs file", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await unfold(page);
    await page.locator('.rrow[data-path="methode/brique.yaml"]').click();
    await toList(page);
    await page.locator('.rrow.kid[data-path="methode/instructions.md"]').click();
    await expect(page.locator("#askChange")).toHaveText("Propose a change");
    await page.locator("#askChange").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#msgbox")).toHaveValue(/Propose a change to the brique methode \(instructions\.md\) through the conciergerie:/);
    const sent = await (await page.request.get("/api/threads/9/events")).json();
    expect(JSON.stringify(sent)).not.toContain("instructions.md");
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="infra"]').click();
    await unfold(page);
    await page.locator('.rrow[data-path="topics/ci.md"]').click();
    await expect(page.locator("#askChange")).toHaveText("Ask to change this");
    await page.locator("#askChange").click();
    await expect(page.locator("#msgbox")).toHaveValue(/infra\/topics\/ci\.md/);
  });

  test("UC-reader-8: sections start folded, unfold on a click, stay open after a reload, and open by themselves around the page shown", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    const fold = page.locator('[data-section="developpement"] .rfold');
    await expect(fold).toHaveAttribute("aria-expanded", "false");
    await fold.click();
    await expect(page.locator('[data-section="developpement"] .rrow').first()).toBeVisible();
    await page.reload();
    await page.locator("#brand").click();
    await expect(page.locator('[data-section="developpement"] .rfold')).toHaveAttribute("aria-expanded", "true");
    await page.locator('[data-section="developpement"] .rfold').click();
    await expect(page.locator('[data-section="developpement"] .rrow')).toHaveCount(0);
    await page.locator('[data-section="agents"] .rfold').click();
    await page.locator('.rrow[data-path="methode/brique.yaml"]').click();
    await toList(page);
    await page.locator("#readerSearch").fill("ssh");
    await page.locator('#readerHits .rrow[data-path="adminsys/skills/ssh/SKILL.md"]').click();
    await toList(page);
    await page.locator("#readerSearch").fill("");
    await expect(page.locator('[data-section="developpement"] .rfold')).toHaveAttribute("aria-expanded", "true");
  });

  test("UC-reader-6: Refresh re-reads the briques and pulls a docs repo", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator("#readerRefresh").click();
    await expect(page.locator("#readerNote")).toHaveText("Reloaded");
    await page.locator('.seg [data-repo="infra"]').click();
    await page.locator("#readerRefresh").click();
    await expect(page.locator("#readerNote")).toHaveText("Already up to date");
  });

  test("UC-reader-7: a skill page shows its name and description as a header, search finds a brique by its description", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator("#readerSearch").fill("sauvegardes");
    await expect(page.locator("#readerHits .rrow")).toHaveCount(1);
    await expect(page.locator("#readerHits .rrow b")).toHaveText("Administration système");
    await page.locator("#readerSearch").fill("zanzibar");
    await page.locator('#readerHits .rrow[data-path="adminsys/skills/ssh/SKILL.md"]').click();
    await expect(page.locator("#readerFront .rstat")).toHaveText("ssh");
    await expect(page.locator("#readerFront .rsum")).toHaveText("Lancer des commandes par SSH sur une borne, en lecture seule par défaut.");
    await expect(page.locator("#readerFront .rtitle")).toHaveCount(0);
    await expect(page.locator("#readerDoc .md")).toContainText("SSH — commandes sur une borne");
    await expect(page.locator("#readerDoc")).not.toContainText("description:");
  });
});
