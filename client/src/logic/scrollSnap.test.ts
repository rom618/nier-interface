import { describe, expect, it } from "vitest";
import { snapAfterWheel } from "./scrollSnap";

class FakeScroller extends EventTarget {
  writes: number[] = [];
  private top: number;
  constructor(top: number) {
    super();
    this.top = top;
  }
  get scrollTop() {
    return this.top;
  }
  set scrollTop(v: number) {
    this.writes.push(v);
    this.top = v;
  }
}

describe("snapAfterWheel", () => {
  it("re-commits the scroll position once a wheel scroll ends", () => {
    const el = new FakeScroller(131);
    snapAfterWheel(el);
    el.dispatchEvent(new Event("wheel"));
    el.dispatchEvent(new Event("scrollend"));
    expect(el.writes).toEqual([130, 131]);
    expect(el.scrollTop).toBe(131);
  });

  it("does not snap again on the scrollend its own nudge causes", () => {
    const el = new FakeScroller(131);
    snapAfterWheel(el);
    el.dispatchEvent(new Event("wheel"));
    el.dispatchEvent(new Event("scrollend"));
    el.dispatchEvent(new Event("scrollend"));
    expect(el.writes).toEqual([130, 131]);
  });

  it("leaves programmatic scrolls alone", () => {
    const el = new FakeScroller(400);
    snapAfterWheel(el);
    el.dispatchEvent(new Event("scrollend"));
    expect(el.writes).toEqual([]);
  });

  it("nudges downward at the top", () => {
    const el = new FakeScroller(0);
    snapAfterWheel(el);
    el.dispatchEvent(new Event("wheel"));
    el.dispatchEvent(new Event("scrollend"));
    expect(el.writes).toEqual([1, 0]);
  });

  it("stops listening after cleanup", () => {
    const el = new FakeScroller(131);
    snapAfterWheel(el)();
    el.dispatchEvent(new Event("wheel"));
    el.dispatchEvent(new Event("scrollend"));
    expect(el.writes).toEqual([]);
  });
});
