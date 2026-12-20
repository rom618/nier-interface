export type Json = null | boolean | number | string | Json[] | { [k: string]: Json };

export interface Scrub {
  replacements: [string, string][];
  keys: Record<string, string>;
}

export function scrub(value: Json, rules: Scrub, key = ""): Json {
  if (typeof value === "string") {
    if (key in rules.keys) return rules.keys[key];
    return rules.replacements.reduce((s, [from, to]) => (from ? s.split(from).join(to) : s), value);
  }
  if (Array.isArray(value)) return value.map((v) => scrub(v, rules, key));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, scrub(v, rules, k)]));
  }
  return value;
}

const TEXT_KEYED = new Set(["answers"]);

export function shapeOf(value: Json, key = ""): Json {
  if (TEXT_KEYED.has(key) && value && typeof value === "object" && !Array.isArray(value)) {
    return { "<question>": shapeOf(Object.values(value)) };
  }
  if (Array.isArray(value)) {
    const shapes = value.map((v) => shapeOf(v));
    const unique = [...new Map(shapes.map((s) => [JSON.stringify(s), s])).values()];
    return unique.length ? [unique.length === 1 ? unique[0] : unique.sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)))] as Json : [];
  }
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.keys(value).sort().map((k) => [k, shapeOf((value as { [k: string]: Json })[k], k)]));
  }
  if (value === null) return "null";
  return typeof value;
}

export function shapeDiff(before: Json, after: Json, path = ""): string[] {
  if (JSON.stringify(before) === JSON.stringify(after)) return [];
  const here = path || "(root)";
  const isObj = (v: Json): v is { [k: string]: Json } => !!v && typeof v === "object" && !Array.isArray(v);
  if (isObj(before) && isObj(after)) {
    const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
    return keys.flatMap((k) => {
      const p = path ? `${path}.${k}` : k;
      if (!(k in before)) return [`${p}: added`];
      if (!(k in after)) return [`${p}: removed`];
      return shapeDiff(before[k], after[k], p);
    });
  }
  if (Array.isArray(before) && Array.isArray(after)) {
    const flat = (a: Json[]) => (a.length === 1 && Array.isArray(a[0]) ? (a[0] as Json[]) : a);
    const b = flat(before);
    const a = flat(after);
    if (b.length === 0 || a.length === 0) return b.length === a.length ? [] : [`${here}: list became ${a.length ? "non-empty" : "empty"}`];
    return shapeDiff(b[0], a[0], `${path}[]`);
  }
  return [`${here}: ${JSON.stringify(before)} -> ${JSON.stringify(after)}`];
}

export interface FormFixture {
  name: string;
  claude_version: string;
  hook_payload: Json;
  item: Json;
  answer: Json;
  decision: Json;
  accepted: Json;
}

export function fixtureShape(f: FormFixture): Json {
  return { hook_payload: shapeOf(f.hook_payload), item: shapeOf(f.item), answer: shapeOf(f.answer), decision: shapeOf(f.decision) };
}

export function changedForms(committed: FormFixture[], fresh: FormFixture[]): { name: string; changes: string[] }[] {
  const byName = new Map(fresh.map((f) => [f.name, f]));
  const out: { name: string; changes: string[] }[] = [];
  for (const old of committed) {
    const now = byName.get(old.name);
    if (!now) {
      out.push({ name: old.name, changes: ["not recorded again"] });
      continue;
    }
    const changes = shapeDiff(fixtureShape(old), fixtureShape(now));
    if (changes.length) out.push({ name: old.name, changes });
  }
  for (const f of fresh) if (!committed.some((c) => c.name === f.name)) out.push({ name: f.name, changes: ["new form, no committed fixture"] });
  return out;
}

export function versionNumber(claudeVersionOutput: string): string {
  return claudeVersionOutput.trim().split(/\s+/)[0] ?? "";
}

export function needsCheck(stamp: string, current: string): boolean {
  const s = versionNumber(stamp);
  const c = versionNumber(current);
  return c !== "" && s !== c;
}

export type KeyTable = { claude_version: string; contexts: Record<string, Record<string, { action: string }>> };

export function keyTableDiff(committed: KeyTable, fresh: KeyTable): string[] {
  const out: string[] = [];
  const contexts = [...new Set([...Object.keys(committed.contexts), ...Object.keys(fresh.contexts)])].sort();
  for (const context of contexts) {
    const before = committed.contexts[context] ?? {};
    const after = fresh.contexts[context] ?? {};
    for (const key of [...new Set([...Object.keys(before), ...Object.keys(after)])].sort()) {
      const was = before[key]?.action ?? "(absent)";
      const now = after[key]?.action ?? "(absent)";
      if (was !== now) out.push(`${context} ${JSON.stringify(key)}: ${was} -> ${now}`);
    }
  }
  return out;
}

export function shouldCheck(stamp: string, current: string, checked: string | null): boolean {
  if (!needsCheck(stamp, current)) return false;
  return checked === null || versionNumber(checked) !== versionNumber(current);
}

export function itemText(version: string, changedFormNames: string[], keyChanges: string[]): string {
  const parts = [`Claude Code ${versionNumber(version)} changed what the recorded forms hold.`];
  if (changedFormNames.length) parts.push(`Forms: ${changedFormNames.join(", ")}.`);
  if (keyChanges.length) parts.push(`${keyChanges.length} dialog key(s) differ.`);
  parts.push("Re-record with npm run forms:record and npm run forms:keys in client/, read the diff, then update Nier or the fixtures.");
  return parts.join(" ");
}
