import { describe, expect, it } from "vitest";
import { normalizeBase } from "./base";

describe("backend address", () => {
  it("adds the scheme and drops a trailing slash", () => {
    expect(normalizeBase("127.0.0.1:7341")).toBe("http://127.0.0.1:7341");
    expect(normalizeBase("http://127.0.0.1:7341/")).toBe("http://127.0.0.1:7341");
  });
  it("falls back to the default port", () => {
    expect(normalizeBase("")).toBe("http://127.0.0.1:7340");
    expect(normalizeBase(null)).toBe("http://127.0.0.1:7340");
    expect(normalizeBase("  ")).toBe("http://127.0.0.1:7340");
  });
});
