import { describe, expect, it } from "vitest";
import { emojiCount, emojiFor, replaceEmoji } from "./emoji";

describe("emoji", () => {
  it("UC-render-4: the table holds about 150 common shortcodes", () => {
    expect(emojiCount()).toBeGreaterThanOrEqual(150);
  });
  it("UC-render-4: :heart: and :tada: become emoji", () => {
    expect(emojiFor("heart")).toBe(String.fromCodePoint(0x2764, 0xfe0f));
    expect(replaceEmoji("ship it :tada: now")).toBe(`ship it ${String.fromCodePoint(0x1f389)} now`);
  });
  it("UC-render-4: unknown names and clock times stay as typed", () => {
    expect(replaceEmoji(":nope: at 10:30:45")).toBe(":nope: at 10:30:45");
  });
  it("UC-render-4: +1 works", () => {
    expect(replaceEmoji(":+1:")).toBe(String.fromCodePoint(0x1f44d));
  });
});
