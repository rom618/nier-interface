import { describe, expect, it } from "vitest";
import { barRows } from "../components/UsageMeter";

const row = (l: string) => ({ l, p: 10, r: "" });

describe("usage bars", () => {
  it("shows 5h and 7d in the strip and keeps month for the tooltip", () => {
    expect(barRows({ name: "a", rows: [row("5h"), row("7d"), row("month")] }).map((r) => r.l)).toEqual(["5h", "7d"]);
  });
  it("falls back to the first two rows when 5h is missing", () => {
    expect(barRows({ name: "a", rows: [row("week"), row("month")] }).map((r) => r.l)).toEqual(["week", "month"]);
  });
});
