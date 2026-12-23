import type { BootHealthOut } from "../api/types";

const MB = 1024 ** 2;

export function bootLine(b: BootHealthOut): { text: string; detail: string; why: string } {
  const why = "Nier copied the database and is applying the new version; this can take several minutes when the disk is busy.";
  switch (b.step) {
    case "backup":
      return { text: "Updating the database", detail: `copying ${Math.floor((b.done ?? 0) / MB)} / ${Math.floor((b.total ?? 0) / MB)} MB`, why };
    case "migrate":
      return { text: "Updating the database", detail: `applying ${(b.pending ?? []).join(", ")}`, why };
    case "open":
      return { text: "Nier is starting", detail: "opening the database", why };
    case "startup":
      return { text: "Nier is starting", detail: "startup tasks", why };
  }
}
