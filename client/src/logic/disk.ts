import type { DiskView, HealthOut } from "../api/types";

export function bytesStr(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n;
  let i = -1;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 || Number.isInteger(v) ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function diskLine(d: DiskView | null): string | null {
  if (!d) return null;
  if (d.full) return `Disk full: ${bytesStr(d.free_bytes)} free on ${d.path} — agent replies can't be saved. Free space; Nier resumes by itself.`;
  if (d.low) return `Disk almost full: ${bytesStr(d.free_bytes)} free on ${d.path}`;
  return null;
}

export function diskTitle(d: DiskView): string {
  const free = `${d.free_bytes.toLocaleString("en-US")} bytes free on ${d.path}`;
  if (d.full) return `${free}. Below the minimum Nier needs, so new messages are refused and agent replies cannot be saved.`;
  return `${free}. Nier warns under 5 GB; below 256 MB it refuses messages.`;
}

export function serverLine(h: HealthOut): string {
  if (h.ok) return `running, ${h.workers} agent${h.workers === 1 ? "" : "s"} live`;
  if (h.disk_full) return `not healthy, disk full (${bytesStr(h.disk_free)} free)`;
  if (!h.db) return "not healthy, database not answering";
  return "not healthy";
}
