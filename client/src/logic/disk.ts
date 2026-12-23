import type { BootHealthOut, DiskView, HealthOut } from "../api/types";
import { bootLine } from "./boot";
import { clock } from "./meta";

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

const FULL_BELOW = 256 * 1024 ** 2;

export function diskLine(d: DiskView | null): string | null {
  if (!d) return null;
  if (d.full && d.free_bytes >= FULL_BELOW) return "Disk full: space is back, resuming…";
  if (d.full) return `Disk full: ${bytesStr(d.free_bytes)} free on ${d.path} — agent replies can't be saved. Free space; Nier resumes by itself.`;
  if (d.low) return `Disk almost full: ${bytesStr(d.free_bytes)} free on ${d.path}`;
  return null;
}

export function diskTitle(d: DiskView): string {
  const free = `${d.free_bytes.toLocaleString("en-US")} bytes free on ${d.path}`;
  if (d.full) return `${free}. Below the minimum Nier needs, so new messages are refused and agent replies cannot be saved.`;
  return `${free}. Nier warns under 5 GB; below 256 MB it refuses messages.`;
}

export function serverLine(h: HealthOut | BootHealthOut): string {
  if ("step" in h) {
    const b = bootLine(h);
    return `${b.text}, ${b.detail}`;
  }
  if (h.ok) return `running, ${h.workers} agent${h.workers === 1 ? "" : "s"} live`;
  if (h.disk_full) return `not healthy, disk full (${bytesStr(h.disk_free)} free)`;
  if (!h.db) return "not healthy, database not answering";
  return "not healthy";
}

export function outageText(from: number, to: number): string {
  const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const at = (ms: number) => (day(from) === day(to) ? clock(ms) : `${day(ms)} ${clock(ms)}`);
  return `Disk was full from ${at(from)} to ${at(to)}: what the agent did meanwhile was not saved here; ask it to sum up.`;
}
