import { describe, expect, it } from "vitest";
import type { CommandView } from "../api/types";
import { menuFor, routeFor } from "./commands";

const list: CommandView[] = [
  { name: "compact", desc: "", kind: "nier", client: false },
  { name: "context", desc: "", kind: "nier", client: true },
  { name: "clear", desc: "", kind: "nier", client: false },
  { name: "ciel", desc: "", kind: "skill", client: false },
  { name: "calendar", desc: "", kind: "skill", client: false },
];

describe("menuFor", () => {
  it("lists every command for a bare slash", () => {
    expect(menuFor("", list).map((c) => c.name)).toEqual(["calendar", "ciel", "clear", "compact", "context"]);
  });
  it("puts prefix matches before fuzzy matches", () => {
    expect(menuFor("c", list)).toHaveLength(5);
    expect(menuFor("cl", list).map((c) => c.name)).toEqual(["clear", "calendar", "ciel"]);
    expect(menuFor("cmp", list).map((c) => c.name)).toEqual(["compact"]);
  });
  it("skills show up like any other entry", () => {
    expect(menuFor("ci", list).map((c) => c.name)[0]).toBe("ciel");
  });
  it("never invents entries the server did not list", () => {
    expect(menuFor("memory", list)).toEqual([]);
  });
});

describe("routeFor", () => {
  it("sends client entries to the client, server natives to the command route, skills as text", () => {
    expect(routeFor("context", list)).toBe("client");
    expect(routeFor("help", [])).toBe("client");
    expect(routeFor("compact", list)).toBe("server");
    expect(routeFor("ciel", list)).toBe("message");
    expect(routeFor("whatever", list)).toBe("message");
  });
});
