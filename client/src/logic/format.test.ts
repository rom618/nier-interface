import { describe, expect, it } from "vitest";
import { agentTokensTitle, tok } from "./format";

describe("agentTokensTitle", () => {
  it("names the context at the last request first, then the totals", () => {
    const t = agentTokensTitle({ tokens: 152000, input_tokens: 12, output_tokens: 2400, cache_read_tokens: 1200000, cache_write_tokens: 30000 });
    expect(t.split("\n")).toEqual([
      "Context at last request: 152.0k",
      "Output total: 2.4k",
      "Cache read total: 1.2M",
      "Cache write total: 30.0k",
      "New input total: 12",
    ]);
  });
});

describe("tok", () => {
  it("uses k from 1000, M from 1 000 000 and G from 1 000 000 000 with one decimal", () => {
    expect([tok(999), tok(1000), tok(152400), tok(999949), tok(999950), tok(1000000), tok(12500000), tok(999949999), tok(999950000), tok(2340000000)]).toEqual(["999", "1.0k", "152.4k", "999.9k", "1.0M", "1.0M", "12.5M", "999.9M", "1.0G", "2.3G"]);
  });
});
