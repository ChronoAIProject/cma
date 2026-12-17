import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError, TransportError } from '@cma/client';
import { useCmaClient } from '../api/context';
import type { MessageVote } from '../api/client';
import { useConcurrentCommands } from '../data/command';
import { subscribeToPageFocus } from '../data/pageFocus';
import { useQuerySession } from '../data/queryIdentity';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';
import { pendingFeedback, retainFeedback } from './feedbackRecovery';
import type { ConversationState } from './model';
import { useFeedbackReasons, type FeedbackReasonControls } from './useFeedbackReasons';

function feedbackError(cause: unknown, fallback: string) {
  if (cause instanceof ApiError)
    return [401, 403].includes(cause.status)
      ? 'Message feedback is unavailable for this account.'
      : 'Message feedback could not be confirmed. Retry to check or save your vote.';
  return cause instanceof Error ? cause.message : fallback;
}

interface FeedbackRow {
  readonly vote: MessageVote;
  readonly pending?: boolean;
  readonly error?: string;
  readonly retryVote?: MessageVote;
  readonly saved?: boolean;
}
export interface MessageFeedbackControls {
  readonly reasons?: FeedbackReasonControls;
  readonly rows: Readonly<Record<string, FeedbackRow>>;
  readonly ready: boolean;
  readonly error?: string;
  readonly reload: () => void;
  readonly setVote: (messageId: string, vote: MessageVote) => void;
}

/** A conversation notification may carry a vote from another window. */
export function feedbackRevision({ messages, conversationOpenedSequence }: ConversationState) {
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index];
    if (message?.finalAnswer && message.sequence !== undefined)
      return Math.max(message.sequence, conversationOpenedSequence ?? 0);
  }
}

/** Feedback is separate owner data; it never submits or steers a conversation. */
export function useMessageFeedback(
  agentId: string,
  viewerId: string | undefined,
  enabled: boolean,
  cursor?: number,
  accessReady = true,
): MessageFeedbackControls | undefined {
  const client = useCmaClient();
  const { ready: sessionReady, signal: sessionSignal, epoch } = useQuerySession();
  const readReady = sessionReady && accessReady;
  const startRead = useTransientRead();
  const startVote = useConcurrentCommands();
  const supported =
    enabled &&
    viewerId !== undefined &&
    Boolean(client.readMessageFeedback && client.setMessageFeedback);
  const reasons = useFeedbackReasons(agentId, viewerId, supported, accessReady);
  // Availability may pause while the same viewer's conversation is revalidated.
  const owner = useMemo(
    () => ({ agentId, viewerId, client, epoch }),
    [agentId, viewerId, client, epoch],
  );
  const scope = useMemo(() => ({ owner, supported }), [owner, supported]);
  const active = useRef<object | undefined>(scope);
  const lastConversation = useRef({ scope, cursor });
  const pending = useRef(new Map<string, { cancel: () => void }>());
  const refresh = useRef<{
    reload: () => void;
    invalidate: () => void;
    blocked: boolean;
    waitingForWrites: boolean;
  } | null>(null);
  const [state, setState] = useState<{
    scope: typeof scope;
    ready: boolean;
    rows: Readonly<Record<string, FeedbackRow>>;
    error?: string;
  }>({ scope, ready: false, rows: {} });
  useLayoutEffect(() => {
    active.current = supported ? scope : undefined;
    const requests = pending.current;
    return () => {
      active.current = undefined;
      for (const request of requests.values()) request.cancel();
      requests.clear();
    };
  }, [scope, supported]);
  useLayoutEffect(() => {
    const previous = lastConversation.current;
    lastConversation.current = { scope, cursor };
    // A new answer or an external vote invalidates the snapshot without replacing the
    // Agent or viewer that owns a pending write.
    if (previous.scope === scope && previous.cursor !== cursor) refresh.current?.invalidate();
  }, [scope, cursor]);
  useEffect(() => {
    if (!supported || !readReady) return;
    let reading: { cancel: () => void } | undefined;
    let closed = false;
    let leftForeground = document.visibilityState !== 'visible';
    let refreshQueued = false;
    const leaveForeground = () => {
      leftForeground = true;
    };
    const read = {
      blocked: false,
      waitingForWrites: false,
      invalidate: () => {
        if (reading) refreshQueued = true;
        else if (!read.waitingForWrites) read.reload();
      },
      reload: () => {
        if (reading || sessionSignal?.aborted || active.current !== scope) return;
        read.blocked = true;
        setState((previous) =>
          previous.scope === scope ? { ...previous, ready: false, error: undefined } : previous,
        );
        // A refresh must observe any votes already being saved when it was requested.
        read.waitingForWrites = pending.current.size !== 0;
        if (read.waitingForWrites) return;
        const request = startRead(viewerId, (signal) =>
          client.readMessageFeedback!(agentId, { signal }),
        );
        reading = request;
        void request.result
          .then((items) => {
            if (closed || sessionSignal?.aborted || active.current !== scope || refreshQueued)
              return;
            const rows: Record<string, FeedbackRow> = Object.fromEntries(
              items.map((item) => [item.message_id, { vote: item.vote }]),
            );
            for (const [messageId, requested] of Object.entries(
              pendingFeedback(agentId, viewerId!),
            )) {
              const vote = rows[messageId]?.vote ?? null;
              if (vote === requested) retainFeedback(agentId, viewerId!, messageId, undefined);
              else
                rows[messageId] = {
                  vote,
                  retryVote: requested,
                  error:
                    'Your previous vote could not be confirmed. Retry it before changing your choice.',
                };
            }
            setState((previous) => {
              const next = { ...rows };
              if (previous.scope === scope) {
                for (const [messageId, row] of Object.entries(previous.rows)) {
                  if (
                    row.saved &&
                    !next[messageId]?.error &&
                    row.vote === (next[messageId]?.vote ?? null)
                  )
                    next[messageId] = row;
                }
              }
              return { scope, ready: true, rows: next };
            });
          })
          .catch((cause: unknown) => {
            if (
              closed ||
              active.current !== scope ||
              refreshQueued ||
              isTransientReadCancellation(cause, sessionSignal)
            )
              return;
            const retryable =
              cause instanceof ApiError
                ? cause.isRetryable
                : cause instanceof TypeError || cause instanceof TransportError;
            setState((previous) => ({
              scope,
              ready: false,
              // A transient read error does not replace the last confirmed vote.
              rows:
                retryable && previous.scope.owner === owner
                  ? Object.fromEntries(
                      Object.entries(previous.rows).map(([id, { vote }]) => [id, { vote }]),
                    )
                  : {},
              error: feedbackError(cause, 'Message feedback could not be loaded.'),
            }));
          })
          .finally(() => {
            reading = undefined;
            if (closed || active.current !== scope) return;
            if (refreshQueued) {
              refreshQueued = false;
              read.reload();
            } else {
              read.blocked = false;
            }
          });
      },
    };
    const foreground = () => {
      if (document.visibilityState !== 'visible') {
        leaveForeground();
        return;
      }
      // A new return can invalidate an in-flight snapshot. The visibility
      // and focus notifications for that same return share one refresh.
      if (leftForeground) read.invalidate();
      else read.reload();
      leftForeground = false;
    };
    refresh.current = read;
    read.reload();
    const unsubscribe = subscribeToPageFocus(foreground);
    window.addEventListener('blur', leaveForeground);
    window.addEventListener('focus', foreground);
    return () => {
      refresh.current = null;
      closed = true;
      reading?.cancel();
      unsubscribe();
      window.removeEventListener('blur', leaveForeground);
      window.removeEventListener('focus', foreground);
    };
  }, [scope, owner, supported, client, agentId, viewerId, startRead, readReady, sessionSignal]);

  return useMemo(() => {
    if (!supported) return undefined;
    const current: Pick<MessageFeedbackControls, 'ready' | 'rows' | 'error'> =
      state.scope === scope ? state : { ready: false, rows: {} };
    return {
      ...current,
      ready: current.ready && readReady,
      reasons,
      reload: () => {
        if (active.current !== scope) return;
        refresh.current?.reload();
      },
      setVote: (messageId, vote) => {
        if (
          active.current !== scope ||
          !readReady ||
          sessionSignal?.aborted ||
          !current.ready ||
          refresh.current?.blocked ||
          pending.current.has(messageId)
        )
          return;
        const retained = current.rows[messageId];
        if (retained?.error && vote !== retained.retryVote) return;
        if (vote === 'down') reasons?.open(messageId, false);
        retainFeedback(agentId, viewerId!, messageId, vote);
        const request = startVote((signal) =>
          client.setMessageFeedback!(agentId, messageId, vote, { signal }),
        );
        pending.current.set(messageId, request);
        setState((previous) => ({
          ...previous,
          rows: {
            ...previous.rows,
            [messageId]: { vote: previous.rows[messageId]?.vote ?? null, pending: true },
          },
        }));
        void request.result
          .then((result) => {
            if (request.signal.aborted || active.current !== scope) return;
            retainFeedback(agentId, viewerId!, messageId, undefined);
            reasons?.voteSaved(messageId, result.vote);
            setState((previous) => ({
              ...previous,
              rows: { ...previous.rows, [messageId]: { vote: result.vote, saved: true } },
            }));
          })
          .catch((cause: unknown) => {
            if (request.signal.aborted || active.current !== scope) return;
            setState((previous) => ({
              ...previous,
              rows: {
                ...previous.rows,
                [messageId]: {
                  vote: previous.rows[messageId]?.vote ?? null,
                  error: feedbackError(cause, 'Your vote could not be saved.'),
                  retryVote: vote,
                },
              },
            }));
          })
          .finally(() => {
            if (pending.current.get(messageId) !== request) return;
            pending.current.delete(messageId);
            if (refresh.current?.waitingForWrites && pending.current.size === 0)
              refresh.current.reload();
          });
      },
    };
  }, [
    supported,
    state,
    scope,
    client,
    agentId,
    viewerId,
    reasons,
    startVote,
    readReady,
    sessionSignal,
  ]);
}
