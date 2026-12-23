export interface Me {
  read_only: boolean;
  mirror: boolean;
  as_of: number | null;
  host_label: string | null;
}

export const NOT_READ_ONLY: Me = { read_only: false, mirror: false, as_of: null, host_label: null };

const READS_ONLY = /^\/api\/topics\/\d+\/folder\/preview$/;

export const blocksWrite = (readOnly: boolean, method: string, path = ""): boolean => readOnly && !["GET", "HEAD"].includes(method.toUpperCase()) && !READS_ONLY.test(path);

export function mirrorLine(asOf: number | null, host: string | null): string {
  const offline = `${host ?? "the main computer"} is offline`;
  if (asOf === null) return `Copy of an earlier state, ${offline}`;
  const t = new Date(asOf);
  const hh = String(t.getHours()).padStart(2, "0");
  const mm = String(t.getMinutes()).padStart(2, "0");
  return `Copy from ${hh}:${mm}, ${offline}`;
}

export function meChanged(before: Me, after: Me): boolean {
  return before.mirror !== after.mirror || before.as_of !== after.as_of;
}
