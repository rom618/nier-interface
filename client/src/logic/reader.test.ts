import { describe, expect, it } from "vitest";
import type { ReaderRepo } from "../api/types";
import { askDraft, commitAge, hasHeading, normalizePath, parseDocPage, refreshNote, resolveLink, shortTag } from "./reader";

const repos: ReaderRepo[] = [
  { name: "replicant", available: true, kind: "briques" },
  { name: "notes", available: true, kind: "docs" },
];

describe("resolveLink", () => {
  it("resolves a sibling page", () => {
    expect(resolveLink("topics/a/index.md", "other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
    expect(resolveLink("topics/a/index.md", "./other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
  });
  it("resolves parent folders", () => {
    expect(resolveLink("topics/a/index.md", "../b.md")).toEqual({ kind: "page", path: "topics/b.md" });
    expect(resolveLink("topics/a/index.md", "../../machines/kiosk.md")).toEqual({ kind: "page", path: "machines/kiosk.md" });
  });
  it("resolves from a page at the repo root", () => {
    expect(resolveLink("README.md", "guides/coding.md")).toEqual({ kind: "page", path: "guides/coding.md" });
  });
  it("resolves from a brique overview to its pages", () => {
    expect(resolveLink("adminsys/brique.yaml", "skills/ssh/SKILL.md")).toEqual({ kind: "page", path: "adminsys/skills/ssh/SKILL.md" });
    expect(resolveLink("adminsys/brique.yaml", "../methode/instructions.md")).toEqual({ kind: "page", path: "methode/instructions.md" });
  });
  it("drops the fragment and the query", () => {
    expect(resolveLink("topics/a.md", "b.md#section")).toEqual({ kind: "page", path: "topics/b.md" });
    expect(resolveLink("topics/a.md", "b.md?x=1")).toEqual({ kind: "page", path: "topics/b.md" });
  });
  it("refuses a link leaving the repo", () => {
    expect(resolveLink("topics/a.md", "../../x.md")).toBeNull();
    expect(resolveLink("a.md", "../x.md")).toBeNull();
  });
  it("refuses absolute paths, other schemes, hidden parts and non-markdown", () => {
    expect(resolveLink("topics/a.md", "/etc/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "file:///x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "javascript:alert(1)")).toBeNull();
    expect(resolveLink("topics/a.md", ".git/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "b.txt")).toBeNull();
    expect(resolveLink("topics/a.md", "dir/")).toBeNull();
    expect(resolveLink("topics/a.md", "%2e%2e/%2e%2e/x.md")).toBeNull();
    expect(resolveLink("topics/a.md", "#top")).toBeNull();
    expect(resolveLink("topics/a.md", "")).toBeNull();
  });
  it("keeps web links as external", () => {
    expect(resolveLink("topics/a.md", "https://example.com/x.md")).toEqual({ kind: "external", href: "https://example.com/x.md" });
    expect(resolveLink("topics/a.md", "mailto:a@b.c")).toEqual({ kind: "external", href: "mailto:a@b.c" });
  });
});

describe("normalizePath", () => {
  it("collapses dots and refuses to climb out", () => {
    expect(normalizePath("a/./b//c/../d.md")).toBe("a/b/d.md");
    expect(normalizePath("../a.md")).toBeNull();
    expect(normalizePath("")).toBeNull();
  });
});

describe("parseDocPage", () => {
  it("splits the repo name from the path", () => {
    expect(parseDocPage("notes/topics/nier-interface/index.md", repos)).toEqual({ repo: "notes", path: "topics/nier-interface/index.md" });
    expect(parseDocPage("replicant/methode/instructions.md", repos)).toEqual({ repo: "replicant", path: "methode/instructions.md" });
  });
  it("refuses repos the reader does not have and odd paths", () => {
    expect(parseDocPage("infra/topics/a.md", repos)).toBeNull();
    expect(parseDocPage("notes/topics/a.md", [])).toBeNull();
    expect(parseDocPage("notes/topics/../a.md", repos)).toBeNull();
    expect(parseDocPage("notes/topics/a.txt", repos)).toBeNull();
    expect(parseDocPage("topics", repos)).toBeNull();
  });
});

describe("refreshNote", () => {
  it("says a briques repo was only re-read", () => {
    expect(refreshNote("briques", { ok: true, outcome: "briques are read from disk on every request; nothing to pull" })).toBe("Reloaded");
  });
  it("words the git outcome of a docs repo", () => {
    expect(refreshNote("docs", { ok: true, outcome: "Already up to date." })).toBe("Already up to date");
    expect(refreshNote("docs", { ok: true, outcome: "Fast-forward\n a.md | 2 +-" })).toBe("Updated");
    expect(refreshNote("docs", { ok: false, outcome: "fatal: not a git repository" })).toBe("Could not update: fatal: not a git repository");
  });
});

describe("shortTag and hasHeading", () => {
  it("keeps the first part of a long audience", () => {
    expect(shortTag("tous")).toBe("tous");
    expect(shortTag("tous ; un compte Codex dans le pool de ccflare")).toBe("tous");
    expect(shortTag("équipe technique et mainteneurs RADIS, toute personne qui a une demande")).toBe("équipe technique et mainteneurs RADIS,…");
  });
  it("finds a top heading anywhere but not a sub-heading", () => {
    expect(hasHeading("\n# SSH\ntext")).toBe(true);
    expect(hasHeading("## Rules\ntext")).toBe(false);
    expect(hasHeading("- Who it is for: tous\n")).toBe(false);
  });
});

describe("askDraft and commitAge", () => {
  it("names the file of a docs repo", () => {
    expect(askDraft("notes", "topics/ci.md", "docs")).toBe("Please change `notes/topics/ci.md`: ");
  });
  it("sends a brique change through the conciergerie", () => {
    expect(askDraft("replicant", "adminsys/skills/ssh/SKILL.md", "briques")).toBe("Propose a change to the brique adminsys (skills/ssh/SKILL.md) through the conciergerie: ");
    expect(askDraft("replicant", "methode/brique.yaml", "briques")).toBe("Propose a change to the brique methode (brique.yaml) through the conciergerie: ");
  });
  it("words an age", () => {
    const now = 10_000_000_000;
    expect(commitAge(now - 30_000, now)).toBe("1 min ago");
    expect(commitAge(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(commitAge(now - 3 * 3600_000, now)).toBe("3h 00m ago");
    expect(commitAge(now - 72 * 3600_000, now)).toBe("3d 0h 00m ago");
  });
});
