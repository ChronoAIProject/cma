import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import { useCmaClient } from '../api/context';
import type { MessageVote } from '../api/client';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { pendingFeedback, retainFeedback } from './feedbackRecovery';
import { useFeedbackReasons, type FeedbackReasonControls } from './useFeedbackReasons';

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

/** Feedback is separate owner data; it never submits or steers a conversation. */
export function useMessageFeedback(
  agentId: string,
  viewerId: string | undefined,
  enabled: boolean,
  cursor?: number,
): MessageFeedbackControls | undefined {
  const client = useCmaClient();
  const readDetail = useAgentDetailRequest(agentId, viewerId);
  const supported =
    enabled &&
    viewerId !== undefined &&
    Boolean(client.readMessageFeedback && client.setMessageFeedback);
  const reasons = useFeedbackReasons(agentId, viewerId, supported);
  const scope = useMemo(
    () => ({ agentId, viewerId, supported, client }),
    [agentId, viewerId, supported, client],
  );
  const active = useRef<object | undefined>(scope);
  const lastConversation = useRef({ scope, cursor });
  const pending = useRef(new Map<string, AbortController>());
  const refresh = useRef<{
    reload: () => void;
    invalidate: () => void;
    blocked: boolean;
    waitingForWrites: boolean;
  } | null>(null);
  const [state, setState] = useState<{
    scope: object;
    ready: boolean;
    rows: Readonly<Record<string, FeedbackRow>>;
    error?: string;
  }>({ scope, ready: false, rows: {} });
  useLayoutEffect(() => {
    active.current = scope;
    const requests = pending.current;
    return () => {
      active.current = undefined;
      for (const request of requests.values()) request.abort();
      requests.clear();
    };
  }, [scope]);
  useLayoutEffect(() => {
    const previous = lastConversation.current;
    lastConversation.current = { scope, cursor };
    // Durable progress can invalidate the vote snapshot without replacing the
    // Agent or viewer that owns a pending write.
    if (previous.scope === scope && previous.cursor !== cursor) refresh.current?.invalidate();
  }, [scope, cursor]);
  useEffect(() => {
    if (!supported) return;
    let reading: AbortController | undefined;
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
        if (reading || active.current !== scope) return;
        read.blocked = true;
        setState((previous) =>
          previous.scope === scope ? { ...previous, ready: false, error: undefined } : previous,
        );
        // A refresh must observe any votes already being saved when it was requested.
        read.waitingForWrites = pending.current.size !== 0;
        if (read.waitingForWrites) return;
        const request = new AbortController();
        reading = request;
        void readDetail('message-feedback', request.signal, (active) =>
          client.readMessageFeedback!(agentId, { signal: active }),
        )
          .then((items) => {
            if (request.signal.aborted || active.current !== scope || refreshQueued) return;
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
            if (request.signal.aborted || active.current !== scope || refreshQueued) return;
            const retryable =
              cause instanceof ApiError ? cause.isRetryable : cause instanceof TypeError;
            setState((previous) => ({
              scope,
              ready: false,
              // A transient read error does not replace the last confirmed vote.
              rows:
                retryable && previous.scope === scope
                  ? Object.fromEntries(
                      Object.entries(previous.rows).map(([id, { vote }]) => [id, { vote }]),
                    )
                  : {},
              error:
                cause instanceof Error ? cause.message : 'Message feedback could not be loaded.',
            }));
          })
          .finally(() => {
            reading = undefined;
            if (request.signal.aborted || active.current !== scope) return;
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
    document.addEventListener('visibilitychange', foreground);
    window.addEventListener('blur', leaveForeground);
    window.addEventListener('focus', foreground);
    return () => {
      refresh.current = null;
      reading?.abort();
      document.removeEventListener('visibilitychange', foreground);
      window.removeEventListener('blur', leaveForeground);
      window.removeEventListener('focus', foreground);
    };
  }, [scope, supported, client, agentId, viewerId, readDetail]);

  return useMemo(() => {
    if (!supported) return undefined;
    const current: Pick<MessageFeedbackControls, 'ready' | 'rows' | 'error'> =
      state.scope === scope ? state : { ready: false, rows: {} };
    return {
      ...current,
      reasons,
      reload: () => {
        if (active.current !== scope) return;
        refresh.current?.reload();
      },
      setVote: (messageId, vote) => {
        if (
          active.current !== scope ||
          !current.ready ||
          refresh.current?.blocked ||
          pending.current.has(messageId)
        )
          return;
        const retained = current.rows[messageId];
        if (retained?.error && vote !== retained.retryVote) return;
        if (vote === 'down') reasons?.open(messageId, false);
        const request = new AbortController();
        retainFeedback(agentId, viewerId!, messageId, vote);
        pending.current.set(messageId, request);
        setState((previous) => ({
          ...previous,
          rows: {
            ...previous.rows,
            [messageId]: { vote: previous.rows[messageId]?.vote ?? null, pending: true },
          },
        }));
        void client.setMessageFeedback!(agentId, messageId, vote, { signal: request.signal })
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
                  error: cause instanceof Error ? cause.message : 'Your vote could not be saved.',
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
  }, [supported, state, scope, client, agentId, viewerId, reasons]);
}
