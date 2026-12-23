import { rawFetch } from "./client";
import type { BootHealthOut, StreamMessage } from "./types";

export interface RawSse {
  event: string;
  data: string;
}

export function parseSse(buffer: string): { messages: RawSse[]; rest: string } {
  const messages: RawSse[] = [];
  const parts = buffer.split(/\r?\n\r?\n/);
  const rest = parts.pop() ?? "";
  for (const part of parts) {
    let event = "message";
    const data: string[] = [];
    for (const line of part.split(/\r?\n/)) {
      if (line.startsWith(":") || line === "") continue;
      const i = line.indexOf(":");
      const field = i < 0 ? line : line.slice(0, i);
      const value = i < 0 ? "" : line.slice(i + 1).replace(/^ /, "");
      if (field === "event") event = value;
      else if (field === "data") data.push(value);
    }
    if (data.length) messages.push({ event, data: data.join("\n") });
  }
  return { messages, rest };
}

export function toStreamMessage(m: RawSse): StreamMessage | null {
  try {
    return { type: m.event, data: JSON.parse(m.data) } as StreamMessage;
  } catch {
    return null;
  }
}

export interface StreamHandle {
  close(): void;
}

export function openStream(
  onMessage: (m: StreamMessage) => void,
  onState: (live: boolean, boot?: BootHealthOut) => void,
): StreamHandle {
  let closed = false;
  let abort: AbortController | null = null;
  let delay = 500;
  let boot: BootHealthOut | undefined;

  const run = async () => {
    while (!closed) {
      abort = new AbortController();
      try {
        const res = await rawFetch("/api/stream", {
          headers: { Accept: "text/event-stream" },
          signal: abort.signal,
        });
        if (res.status === 503) {
          const out = JSON.parse(await res.text()) as BootHealthOut;
          if (out.phase === "migrating") boot = out;
        }
        if (!res.ok || !res.body) throw new Error(`stream ${res.status}`);
        boot = undefined;
        onState(true);
        delay = 500;
        const reader = res.body.getReader();
        const dec = new TextDecoder();
        let buf = "";
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          buf += dec.decode(value, { stream: true });
          const { messages, rest } = parseSse(buf);
          buf = rest;
          for (const raw of messages) {
            const m = toStreamMessage(raw);
            if (m) onMessage(m);
          }
        }
      } catch {
        if (closed) return;
      }
      onState(false, boot);
      await new Promise((r) => setTimeout(r, delay));
      delay = Math.min(delay * 2, 8000);
    }
  };
  void run();

  return {
    close() {
      closed = true;
      abort?.abort();
    },
  };
}
