import { describe, expect, it } from "vitest";
import { externalHref, opensInBackground } from "./links";

describe("background opening", () => {
  it("opens in the background only with Ctrl or Cmd held", () => {
    expect(opensInBackground({ ctrlKey: true })).toBe(true);
    expect(opensInBackground({ metaKey: true })).toBe(true);
    expect(opensInBackground({})).toBe(false);
    expect(opensInBackground({ ctrlKey: false, metaKey: false })).toBe(false);
  });
});

describe("external links", () => {
  it("accepts only web and mail links", () => {
    expect(externalHref("https://example.org/x")).toBe("https://example.org/x");
    expect(externalHref("mailto:a@b.c")).toBe("mailto:a@b.c");
    expect(externalHref("javascript:alert(1)")).toBeNull();
    expect(externalHref("#top")).toBeNull();
    expect(externalHref(null)).toBeNull();
  });
});
