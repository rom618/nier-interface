import { describe, expect, it } from "vitest";
import { askDraft, commitAge, normalizePath, parseDocPage, resolveLink } from "./reader";

describe("resolveLink", () => {
  it("resolves a sibling page", () => {
    expect(resolveLink("topics/a/index.md", "other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
    expect(resolveLink("topics/a/index.md", "./other.md")).toEqual({ kind: "page", path: "topics/a/other.md" });
  });
  it("resolves parent folders", () => {
    expect(resolveLink("topics/a/index.md", "../b.md")).toEqual({ kind: "page", path: "topics/b.md" });
    expect(resolveLink("topics/a/index.md", "../../machines/kuro.md")).toEqual({ kind: "page", path: "machines/kuro.md" });
  });
  it("resolves from a page at the repo root", () => {
    expect(resolveLink("AGENTS.md", "guidelines/coding.md")).toEqual({ kind: "page", path: "guidelines/coding.md" });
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
    expect(parseDocPage("9s/topics/nier-interface/index.md")).toEqual({ repo: "9s", path: "topics/nier-interface/index.md" });
    expect(parseDocPage("overseer/topics/ci.md")).toEqual({ repo: "overseer", path: "topics/ci.md" });
  });
  it("refuses unknown repos and odd paths", () => {
    expect(parseDocPage("work/topics/a.md")).toBeNull();
    expect(parseDocPage("9s/topics/../a.md")).toBeNull();
    expect(parseDocPage("9s/topics/a.txt")).toBeNull();
    expect(parseDocPage("topics")).toBeNull();
  });
});

describe("askDraft and commitAge", () => {
  it("names the file", () => {
    expect(askDraft("nier", "guidelines/coding.md")).toBe("Please change `nier/guidelines/coding.md`: ");
  });
  it("words an age", () => {
    const now = 10_000_000_000;
    expect(commitAge(now - 30_000, now)).toBe("1 min ago");
    expect(commitAge(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(commitAge(now - 3 * 3600_000, now)).toBe("3 h ago");
    expect(commitAge(now - 72 * 3600_000, now)).toBe("3 d ago");
  });
});
