import { describe, expect, it } from "vitest";
import { fitView, imagePaths, zoomAt } from "./images";

describe("imagePaths", () => {
  it("finds topic images in a message, with or without @ and the folder prefix", () => {
    const text = "look @in/pasted-20261203-121039.png and out/chart.jpg, also /home/x/topics/12/in/a.webp twice in/a.webp";
    expect(imagePaths(text, "/home/x/topics/12")).toEqual(["in/pasted-20261203-121039.png", "out/chart.jpg", "in/a.webp"]);
  });
  it("ignores non-images, paths outside the topic and parent jumps", () => {
    expect(imagePaths("in/notes.md /etc/x.png ../in/a.png src/logo.png", "/home/x/topics/12")).toEqual([]);
  });
});

describe("zoom", () => {
  it("keeps the point under the pointer still when zooming", () => {
    const v = zoomAt({ scale: 1, x: 0, y: 0 }, 2, 100, 50);
    expect(v).toEqual({ scale: 2, x: -100, y: -50 });
    expect((100 - v.x) / v.scale).toBe(100);
  });
  it("clamps the scale and fits large images without upscaling small ones", () => {
    expect(zoomAt({ scale: 10, x: 0, y: 0 }, 4, 0, 0).scale).toBe(12);
    expect(fitView(2000, 1000, 1000, 1000)).toEqual({ scale: 0.5, x: 0, y: 250 });
    expect(fitView(100, 100, 1000, 500).scale).toBe(1);
  });
});
