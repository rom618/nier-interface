import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(join(__dirname, "..", "tokens.css"), "utf8");

function tokens(from: string): Record<string, string> {
  const start = css.indexOf(from);
  const block = css.slice(start, css.indexOf("  color-scheme:", start));
  return Object.fromEntries([...block.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-f]{6})/gi)].map((m) => [m[1], m[2]]));
}

function light(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [light(a), light(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const TEXT: [string, string][] = [
  ["text", "surface"], ["text-muted", "surface"], ["text-muted", "bg"], ["text", "lit-soft"], ["lit-text", "lit-soft"], ["lit-text", "surface"],
  ["accent-text", "accent"], ["text", "attn-soft"], ["attn-text", "attn-soft"],
];
const SHAPES: [string, string][] = [["road-line", "surface"], ["lit", "surface"], ["attn", "surface"]];

describe("road map colours", () => {
  for (const [name, from] of [["light", ":root{"], ["dark", "@media (prefers-color-scheme: dark)"], ["chosen dark", ':root[data-theme="dark"]']]) {
    it(`UC-roadmap-4: ${name} theme passes WCAG AA`, () => {
      const t = tokens(from);
      const weak = [...TEXT.map((p) => [...p, 4.5] as const), ...SHAPES.map((p) => [...p, 3] as const)]
        .filter(([a, b, need]) => !(contrast(t[a], t[b]) >= need))
        .map(([a, b]) => `${a} on ${b}: ${contrast(t[a], t[b]).toFixed(2)}`);
      expect(weak).toEqual([]);
    });
  }
});
