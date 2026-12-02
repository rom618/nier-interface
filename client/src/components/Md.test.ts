import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { safeHref } from "../logic/markdown";
import { Md } from "./Md";

const html = (src: string) => renderToStaticMarkup(createElement(Md, { source: src }));

describe("Md", () => {
  it("renders headings, emphasis, inline code and line breaks", () => {
    const out = html("# Title\n\nsome **bold** and *soft* with `code`\nnext line");
    expect(out).toContain("<h2>Title</h2>");
    expect(out).toContain("<strong>bold</strong>");
    expect(out).toContain("<em>soft</em>");
    expect(out).toContain("<code>code</code>");
    expect(out).toContain("<br/>");
  });
  it("renders unordered, ordered and nested lists", () => {
    const out = html("- a\n  - inner\n- b\n\ntext between\n\n1. one\n2. two");
    expect(out).toContain("<ul><li>");
    expect(out).toContain("<ol");
    expect(out.match(/<ul>/g)?.length).toBe(2);
  });
  it("renders fenced code verbatim and tables", () => {
    expect(html("```\na < b\n```")).toContain("<pre>a &lt; b</pre>");
    const t = html("| a | b |\n|---|---|\n| 1 | 2 |");
    expect(t).toContain("<table>");
    expect(t).toContain("<th");
    expect(t).toContain(">2</td>");
  });
  it("never turns raw html into markup", () => {
    const out = html("<script>alert(1)</script> and <img src=x onerror=y>");
    expect(out).not.toContain("<script");
    expect(out).not.toContain("<img");
  });
  it("only links safe addresses", () => {
    expect(html("[x](javascript:alert(1))")).not.toContain("href");
    expect(html("[x](https://example.com)")).toContain('href="https://example.com"');
    expect(safeHref("data:text/html,x")).toBeNull();
    expect(safeHref("mailto:a@b.c")).toBe("mailto:a@b.c");
  });
});
