import { describe, expect, it } from "vitest";
import { routeAnswer, useInsteadNote } from "./route";

describe("route card answers", () => {
  it("send carries the other topic and the edited text only when given", () => {
    expect(routeAnswer()).toEqual({ choice: "send" });
    expect(routeAnswer(7)).toEqual({ choice: "send", topic_id: 7 });
    expect(routeAnswer(undefined, "edited")).toEqual({ choice: "send", text: "edited" });
    expect(routeAnswer(7, "edited")).toEqual({ choice: "send", topic_id: 7, text: "edited" });
  });
  it("refusing a proposed topic for a similar one tells the agent which", () => {
    expect(useInsteadNote("roberta")).toBe("A similar topic exists: roberta. Use it instead of making a new topic.");
  });
});
