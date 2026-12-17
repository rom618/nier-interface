import { describe, expect, it } from "vitest";
import { flipsUp } from "./menuFlip";

describe("menu placement", () => {
  const clip = { top: 100, bottom: 600 };
  it("opens downward when the menu fits below", () => {
    expect(flipsUp({ top: 200, bottom: 224 }, clip, 160)).toBe(false);
  });
  it("opens upward when it does not fit below and there is more room above", () => {
    expect(flipsUp({ top: 520, bottom: 544 }, clip, 160)).toBe(true);
  });
  it("stays downward when there is even less room above", () => {
    expect(flipsUp({ top: 110, bottom: 134 }, { top: 100, bottom: 250 }, 160)).toBe(false);
  });
});
