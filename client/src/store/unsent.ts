import { unsent } from "../logic/unsent";
import { rt } from "./runtime";
import { setSending } from "./slices/items";

export function abandonSend(id: number) {
  const job = rt.inFlight.get(id);
  const retry = rt.retries.get(id);
  if (retry?.timer) clearTimeout(retry.timer);
  rt.retries.delete(id);
  rt.inFlight.delete(id);
  if (!job) return;
  rt.shown.delete(job.clientId);
  unsent.remove(job.thread, job.clientId);
  if (job.hidden?.length) setSending(job.hidden, false);
}
