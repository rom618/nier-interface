import { describe, expect, it } from "vitest";
import { ageStr, agentTokensTitle, fmt, fmtS, minutesLeft, tok } from "./format";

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

describe("durations", () => {
  const spans = [59, 60, 3599, 3600, 86340, 86400, 1300 * 60, 3 * 86400 + 2 * 3600 + 60];

  it("keeps each form under an hour, then shows hours and minutes, then days", () => {
    const long = ["1h 00m", "23h 59m", "1d 0h 00m", "21h 40m", "3d 2h 01m"];
    expect(spans.map(fmt)).toEqual(["0m 59s", "1m 00s", "59m 59s", ...long]);
    expect(spans.map(fmtS)).toEqual(["59s", "1m 0s", "59m 59s", ...long]);
    expect(spans.map((s) => ageStr(s / 60))).toEqual(["0m", "1m", "59m", ...long]);
  });

  it("applies the same rule to a time left", () => {
    expect([minutesLeft(59), minutesLeft(60), minutesLeft(1500)]).toEqual(["59 min left", "1h 00m left", "1d 1h 00m left"]);
  });
});
