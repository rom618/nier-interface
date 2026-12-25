import { describe, expect, it } from "vitest";
import { splitText, topicPath } from "./markdown";

const areas = {
  folder: "C:\\Users\\Ana Zoé\\.local\\share\\nier\\topics\\12",
  scratch: "C:\\Users\\Ana Zoé\\.cache\\nier\\topics\\12",
  home: "C:\\Users\\Ana Zoé",
};
const files = (text: string) => splitText(text, areas).flatMap((s) => (s.kind === "file" ? [[s.text, s.path]] : []));

describe("Windows topic paths", () => {
  it.each([
    "C:\\Users\\Ana Zoé\\.local\\share\\nier\\topics\\12\\out\\a.md",
    "C:/Users/Ana Zoé/.local/share/nier/topics/12/out/a.md",
    "c:\\users\\ana zoé\\.local\\share\\nier\\topics\\12\\out\\a.md",
    "/c/Users/Ana Zoé/.local/share/nier/topics/12/out/a.md",
    "~\\.local\\share\\nier\\topics\\12\\out\\a.md",
    "~/.local/share/nier/topics/12/out/a.md",
    "out\\a.md",
    "out/a.md",
  ])("%s", (spelled) => {
    expect(topicPath(spelled, areas)).toBe("out/a.md");
    expect(files(`see ${spelled}.`)).toEqual([[spelled, "out/a.md"]]);
  });

  it("maps the scratch out folder", () => {
    expect(topicPath("C:\\Users\\Ana Zoé\\.cache\\nier\\topics\\12\\out\\a.pdf", areas)).toBe("scratch-out/a.pdf");
    expect(topicPath("/c/Users/Ana Zoé/.cache/nier/topics/12/work/b/c.html", areas)).toBe("work/b/c.html");
  });

  it.each([
    "C:\\Users\\Ana Zoé\\.local\\share\\nier\\topics\\123\\out\\a.md",
    "D:\\elsewhere\\out\\a.md",
    "D:/elsewhere/out/a.md",
    "/etc/out/a.md",
    "~\\other\\out\\a.md",
    "C:\\Users\\Ana Zoé\\.local\\share\\nier\\topics\\12\\out\\..\\..\\a.md",
    ".\\out\\a.md",
  ])("leaves %s as text", (spelled) => {
    expect(topicPath(spelled, areas)).toBeNull();
    expect(files(`see ${spelled} now`)).toEqual([]);
  });
});
