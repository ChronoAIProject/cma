import type { V2AgentStreamFrame } from '@cma/client';
import type { ConversationState } from '../model';

type TerminalProjection = {
  id: string;
  sequence: number;
  turn: string;
  signal: AbortSignal;
};

const projections = new WeakMap<ConversationState, readonly TerminalProjection[]>();
const prefix = 'cma-terminal:';
const maxMarks = 128;
const scheduledMarks = new Map<string, number>();

function terminalTimingEnabled() {
  // An operator can opt in on the running build for this document only.
  return window.__CMA_TERMINAL_OBSERVATION__ === true;
}

function terminal(frame: V2AgentStreamFrame) {
  if (frame.type !== 'cma.agent.event') return undefined;
  const kind = frame.data.kind;
  if (
    kind?.type !== 'turn_completed' &&
    kind?.type !== 'turn_cancelled' &&
    kind?.type !== 'turn_failed'
  )
    return undefined;
  return {
    id: frame.data.agent_id,
    sequence: frame.data.sequence,
    turn: String(kind.turn_sequence),
  };
}

function mark(name: string, position: { id: string; sequence: number }, generation?: number) {
  if (!terminalTimingEnabled()) return;
  const fullName = prefix + name;
  const scheduled = scheduledMarks.get(fullName) ?? 0;
  if (!globalThis.crypto?.subtle || scheduled >= maxMarks) return;
  scheduledMarks.set(fullName, scheduled + 1);
  const startTime = performance.now();
  const domain = new TextEncoder().encode('cma-terminal-durable-v1');
  const id = new TextEncoder().encode(position.id);
  const message = new Uint8Array(domain.length + 16 + id.length);
  message.set(domain);
  const view = new DataView(message.buffer);
  view.setBigUint64(domain.length, BigInt(id.length));
  message.set(id, domain.length + 8);
  view.setBigUint64(domain.length + 8 + id.length, BigInt(position.sequence));
  void crypto.subtle.digest('SHA-256', message).then(
    (data) => {
      if (!terminalTimingEnabled()) return;
      const durableCursor = Array.from(new Uint8Array(data), (byte) =>
        byte.toString(16).padStart(2, '0'),
      ).join('');
      performance.mark(fullName, { startTime, detail: { durableCursor, generation } });
    },
    () => undefined, // An unavailable diagnostic digest cannot interrupt replay.
  );
}

export function terminalFrameTiming(frame: V2AgentStreamFrame, generation: number) {
  if (!terminalTimingEnabled()) return undefined;
  const position = terminal(frame);
  if (!position || frame.type !== 'cma.agent.event') return undefined;
  mark('terminal_frame_received', position, generation);
  const cursor = frame.data.cursor;
  return (confirmed: string) => {
    if (confirmed === cursor) mark('terminal_cursor_confirmed', position, generation);
  };
}

export function noteTerminalProjection(
  previous: ConversationState,
  next: ConversationState,
  frame: V2AgentStreamFrame,
  signal: AbortSignal,
) {
  if (terminalTimingEnabled() && next.cursor > previous.cursor) {
    const position = terminal(frame);
    if (position && position.sequence === next.cursor && next.turnOutcomes?.[position.turn])
      projections.set(next, [{ ...position, signal }]);
  }
}

export function retainTerminalProjections(previous: ConversationState, next: ConversationState) {
  if (previous === next) return;
  const pending = projections.get(previous);
  if (!pending) return;
  projections.delete(previous);
  if (!terminalTimingEnabled() || previous.agentIncarnation !== next.agentIncarnation) return;
  // React may commit several consecutive replay frames in a single render.
  const retained = pending.filter(
    ({ turn, sequence }) =>
      next.cursor >= sequence && next.turnOutcomes?.[turn] === previous.turnOutcomes?.[turn],
  );
  if (retained.length > 0)
    projections.set(next, [...retained, ...(projections.get(next) ?? [])].slice(-maxMarks));
}

export function noteTerminalUiCommit(conversation: ConversationState) {
  const pending = projections.get(conversation);
  if (!pending) return;
  projections.delete(conversation);
  for (const position of pending) {
    if (!position.signal.aborted) mark('terminal_applied', position);
  }
}

export function noteReplayWait(
  generation: number,
  reason: 'eof' | 'error' | 'aborted',
  remainingMs: number,
  retryAfter?: number,
) {
  if (!terminalTimingEnabled()) return;
  const name = prefix + 'replay_wait';
  if (performance.getEntriesByName(name).length < maxMarks) {
    const startTime = performance.now();
    performance.mark(name, {
      startTime,
      detail: { generation, reason, deadlineMs: startTime + remainingMs, remainingMs, retryAfter },
    });
  }
}
