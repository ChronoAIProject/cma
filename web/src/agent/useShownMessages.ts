import { useMemo, useState } from 'react';
import type { SandboxRuntimeObservation } from '../sandbox/parkedRuntimeUpdate';
import {
  isSent,
  messageView,
  onScreen,
  sandboxStart,
  startsNext,
  type Input,
  type SandboxStart,
  type WaitingMessage,
} from './live';
import type { SentMessage } from './timeline';

/**
 * Where each message of the open Agent stands. A message that somebody has sent and about which
 * nobody has to decide stands in the conversation, as does the next one to run.
 */
export function useShownMessages({
  agentId,
  input,
  sandbox,
  reply,
}: {
  readonly agentId: string;
  /** From `useCurrentInput`. */
  readonly input: Input;
  /** The latest known one. */
  readonly sandbox: SandboxRuntimeObservation | undefined;
  readonly reply: 'none' | 'running' | 'stopping';
}): {
  readonly sent: readonly SentMessage[];
  readonly waiting: readonly WaitingMessage[];
  readonly sandbox: SandboxStart;
  /** Reports whether somebody changes the text of a message that waits. */
  readonly onEditing: (editing: boolean) => void;
} {
  const [editing, setEditing] = useState(false);
  const [known, setKnown] = useState<{
    readonly agentId: string;
    readonly start: SandboxStart;
  }>();
  const before = known?.agentId === agentId ? known.start : undefined;
  const start = sandbox ? sandboxStart(sandbox, before) : (before ?? 'running');
  if (known?.agentId !== agentId || start !== before) setKnown({ agentId, start });
  const next = startsNext({ reply, sandbox: start, editing });
  const { sent, waiting } = useMemo(() => {
    const { others, waiting } = onScreen(input, next);
    const sent = others.filter(isSent).flatMap((message): SentMessage[] => {
      const { status, showsText } = messageView(input, message);
      const { delivery, id, text } = message;
      if (!showsText) return [];
      const commandId = delivery.phase === 'accepted' ? delivery.commandId : undefined;
      return [{ id, text, status, sending: delivery.phase === 'sending', commandId }];
    });
    return { sent, waiting };
  }, [input, next]);
  return { sent, waiting, sandbox: start, onEditing: setEditing };
}
