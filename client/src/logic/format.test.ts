import { describe, expect, it } from "vitest";
import { agentTokensTitle } from "./format";

describe("agentTokensTitle", () => {
  it("names the context at the last request first, then the totals", () => {
    const t = agentTokensTitle({ tokens: 152000, input_tokens: 12, output_tokens: 2400, cache_read_tokens: 1200000, cache_write_tokens: 30000 });
    expect(t.split("\n")).toEqual([
      "Context at last request: 152.0k",
      "Output total: 2.4k",
      "Cache read total: 1200.0k",
      "Cache write total: 30.0k",
      "New input total: 12",
    ]);
  });
});
