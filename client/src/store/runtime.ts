import type { StreamMessage } from "../api/types";

export const rt = {
  localId: -1,
  pendingSeq: -1,
  creations: new Map<number, Promise<number>>(),
  creating: 0,
  refreshWanted: false,
  topicsSeq: 0,
  engineOverrides: new Map<number, { engine: string; seq: number }>(),
  stream: null as { close(): void } | null,
  streamSeen: false,
  refreshing: null as Promise<void> | null,
  refreshBuf: null as StreamMessage[] | null,
  usageTimer: undefined as ReturnType<typeof setInterval> | undefined,
  meTimer: undefined as ReturnType<typeof setInterval> | undefined,
  laposteTimer: undefined as ReturnType<typeof setInterval> | undefined,
  liveStamps: {} as Record<string, number>,
  liveCounter: 0,
  waitLast: null as string | null,
  inFlight: new Map<number, { thread: number; text: string; shell: boolean; now: boolean; hidden?: number[] }>(),
  closedSlots: [] as { topic: number; index: number; pinned: boolean }[],
  beforeChat: null as number | null,
};
