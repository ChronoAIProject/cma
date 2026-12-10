import type { CmaWebClient } from '../api/client';
import type { SandboxEvent } from '../api/types';

export async function readSandboxEventPage(
  client: CmaWebClient,
  id: string,
  cursor: number,
  signal: AbortSignal,
) {
  const events = await client.readSandboxEvents(id, { cursor, signal });
  signal.throwIfAborted();
  let next = cursor;
  for (const event of events) {
    if (event.sandboxId !== id || !Number.isSafeInteger(event.seq) || event.seq <= next)
      throw new Error('Sandbox events did not advance.');
    next = event.seq;
  }
  return { events, next };
}

export function sandboxHistoryAccessDenied(status: number | undefined) {
  return status === 401 || status === 403 || status === 404;
}

export async function readSandboxHistory(
  client: CmaWebClient,
  id: string,
  signal: AbortSignal,
  previous: readonly SandboxEvent[] = [],
): Promise<readonly SandboxEvent[]> {
  const events = [...previous];
  let cursor = events.at(-1)?.seq ?? 0;
  for (;;) {
    signal.throwIfAborted();
    const page = await readSandboxEventPage(client, id, cursor, signal);
    if (page.events.length === 0) return events;
    events.push(...page.events);
    cursor = page.next;
  }
}
