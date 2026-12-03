import { describe, expect, it } from "vitest";
import { externalHref } from "./links";

describe("external links", () => {
  it("accepts only web and mail links", () => {
    expect(externalHref("https://example.org/x")).toBe("https://example.org/x");
    expect(externalHref("mailto:a@b.c")).toBe("mailto:a@b.c");
    expect(externalHref("javascript:alert(1)")).toBeNull();
    expect(externalHref("#top")).toBeNull();
    expect(externalHref(null)).toBeNull();
  });
});
