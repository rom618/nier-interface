export interface Me {
  read_only: boolean;
  mirror: boolean;
  as_of: number | null;
}

export const NOT_READ_ONLY: Me = { read_only: false, mirror: false, as_of: null };

export const blocksWrite = (readOnly: boolean, method: string): boolean => readOnly && !["GET", "HEAD"].includes(method.toUpperCase());

export function mirrorLine(asOf: number | null): string {
  if (asOf === null) return "Copy of an earlier state, mikaela is offline";
  const t = new Date(asOf);
  const hh = String(t.getHours()).padStart(2, "0");
  const mm = String(t.getMinutes()).padStart(2, "0");
  return `Copy from ${hh}:${mm}, mikaela is offline`;
}

export function meChanged(before: Me, after: Me): boolean {
  return before.mirror !== after.mirror || before.as_of !== after.as_of;
}
