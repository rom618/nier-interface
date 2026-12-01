import { describe, expect, it } from "vitest";
import { parseInline, parseMarkdown } from "./markdown";

describe("markdown notes", () => {
  it("parses headings, paragraphs, lists and fenced code", () => {
    const blocks = parseMarkdown("# Title\n\nfirst line\nsecond line\n\n- a\n- b\n\n```\nx = 1\n```\n");
    expect(blocks).toEqual([
      { type: "h", level: 1, text: "Title" },
      { type: "p", text: "first line second line" },
      { type: "ul", items: ["a", "b"] },
      { type: "code", text: "x = 1" },
    ]);
  });
  it("keeps raw html as text, never as markup", () => {
    expect(parseMarkdown("<script>x</script>")).toEqual([{ type: "p", text: "<script>x</script>" }]);
  });
  it("splits inline code and bold", () => {
    expect(parseInline("run `ls` and **go**")).toEqual([
      { t: "text", s: "run " },
      { t: "code", s: "ls" },
      { t: "text", s: " and " },
      { t: "b", s: "go" },
    ]);
  });
});
