import type { Held } from "../api/types";

export function takeBackTarget(held: Held[], boxValue: string, caret: number): Held | null {
  if (boxValue !== "" || caret !== 0 || !held.length) return null;
  return held[held.length - 1];
}

export function withHeld(held: Held[], item: Held): Held[] {
  return held.some((h) => h.id === item.id) ? held : [...held, item];
}

export function withoutHeld(held: Held[], id: number): Held[] {
  return held.filter((h) => h.id !== id);
}
