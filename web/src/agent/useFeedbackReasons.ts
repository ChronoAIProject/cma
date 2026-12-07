import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useCmaClient } from '../api/context';
import type { MessageVote } from '../api/client';
import { useConcurrentCommands } from '../data/command';
import { useQuerySession } from '../data/queryIdentity';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';
import type { FeedbackDetails } from '../api/feedbackTypes';
import { ApiError } from '@cma/client';
import {
  feedbackAuthority,
  reasonDraft,
  retainReasonDraft,
  type ReasonDraft,
} from './feedbackRecovery';

interface ReasonRow {
  readonly open: boolean;
  readonly draft: ReasonDraft;
  readonly details?: FeedbackDetails;
  readonly busy?: 'read' | 'save';
  readonly error?: string;
  readonly conflict?: boolean;
  readonly saved?: boolean;
}
export interface FeedbackReasonControls {
  readonly rows: Readonly<Record<string, ReasonRow>>;
  readonly denied: boolean;
  readonly open: (message: string, load?: boolean) => void;
  readonly close: (message: string) => void;
  readonly edit: (message: string, draft: ReasonDraft) => void;
  readonly save: (message: string) => void;
  readonly voteSaved: (message: string, vote: MessageVote) => void;
}
type Request = { readonly cancel: () => void; readonly signal?: AbortSignal };

const emptyDraft: ReasonDraft = { reasons: [], comment: '' };

export function useFeedbackReasons(
  agent: string,
  viewer: string | undefined,
  enabled: boolean,
  accessReady: boolean,
): FeedbackReasonControls | undefined {
  const client = useCmaClient();
  const { ready: sessionReady, signal: sessionSignal, epoch } = useQuerySession();
  const readReady = accessReady && sessionReady;
  const read = useTransientRead();
  const write = useConcurrentCommands();
  const supported =
    enabled &&
    viewer !== undefined &&
    Boolean(client.readFeedbackDetails && client.setFeedbackReasons);
  const scope = useMemo(
    () => ({ agent, viewer, supported, client, epoch }),
    [agent, viewer, supported, client, epoch],
  );
  const active = useRef<object | undefined>(scope);
  const requests = useRef(new Map<string, Request>());
  const pendingReads = useRef(new Set<string>());
  const [state, setState] = useState<{
    scope: object;
    rows: Record<string, ReasonRow>;
    denied: boolean;
  }>({ scope, rows: {}, denied: false });
  useLayoutEffect(() => {
    active.current = scope;
    feedbackAuthority(viewer, enabled);
    const pending = requests.current;
    const reads = pendingReads.current;
    return () => {
      active.current = undefined;
      for (const request of pending.values()) request.cancel();
      pending.clear();
      reads.clear();
    };
  }, [scope, viewer, enabled]);

  const [controls, resumeReads] = useMemo(() => {
    if (!supported) return [];
    const current: Pick<FeedbackReasonControls, 'rows' | 'denied'> =
      state.scope === scope ? state : { rows: {}, denied: false };
    function update(message: string, change: (row: ReasonRow) => ReasonRow) {
      if (active.current !== scope) return;
      setState((previous) => {
        const base: typeof previous =
          previous.scope === scope ? previous : { scope, rows: {}, denied: false };
        return {
          ...base,
          rows: {
            ...base.rows,
            [message]: change(
              base.rows[message] ?? {
                open: false,
                draft: reasonDraft(agent, viewer!, message) ?? emptyDraft,
              },
            ),
          },
        };
      });
    }
    function cancel(message: string) {
      const request = requests.current.get(message);
      requests.current.delete(message);
      request?.cancel();
    }
    function valid(message: string, request: Request) {
      return (
        !request.signal?.aborted &&
        active.current === scope &&
        requests.current.get(message) === request
      );
    }
    function fail(message: string, request: Request, cause: unknown) {
      if (!valid(message, request)) return;
      if (cause instanceof ApiError && [401, 403, 404].includes(cause.status)) {
        feedbackAuthority(viewer, false);
        for (const messageId of requests.current.keys()) cancel(messageId);
        pendingReads.current.clear();
        setState({ scope, rows: {}, denied: true });
        return;
      }
      update(message, (row) => ({
        ...row,
        busy: undefined,
        error:
          cause instanceof ApiError && cause.status === 409
            ? 'Feedback changed. Reload feedback before saving this draft.'
            : row.busy === 'read'
              ? 'Reasons could not be loaded. Reload feedback.'
              : 'Reasons could not be confirmed. Retry the same reasons.',
        conflict: cause instanceof ApiError && cause.status === 409,
      }));
    }
    function open(message: string, load = true, reveal = true) {
      if (active.current !== scope || current.denied) return;
      if (!load) {
        update(message, (row) => ({ ...row, open: true }));
        return;
      }
      cancel(message);
      pendingReads.current.add(message);
      update(message, (row) => ({
        ...row,
        open: reveal || row.open,
        busy: 'read',
        error: undefined,
        saved: false,
      }));
    }
    function readDetails(message: string) {
      const operation = read(viewer, (signal) =>
        client.readFeedbackDetails!(agent, message, { signal }),
      );
      const request = { cancel: operation.cancel, signal: sessionSignal };
      requests.current.set(message, request);
      void operation.result
        .then((details) => {
          if (!valid(message, request)) return;
          if (details.viewer_id !== viewer)
            throw new ApiError(403, 'Feedback is unavailable for this account.');
          pendingReads.current.delete(message);
          const retained = reasonDraft(agent, viewer!, message);
          const confirmed =
            retained?.pending &&
            details.request_id === retained.pending.request_id &&
            details.version === retained.pending.expected_version + 1 &&
            details.comment === retained.pending.comment &&
            JSON.stringify(details.reasons) === JSON.stringify(retained.pending.reasons);
          let draft = retained ?? { reasons: details.reasons, comment: details.comment };
          if (confirmed) {
            retainReasonDraft(agent, viewer!, message, undefined);
            draft = { reasons: details.reasons, comment: details.comment };
          } else if (retained?.pending && details.version !== retained.pending.expected_version) {
            draft = { reasons: retained.reasons, comment: retained.comment };
            retainReasonDraft(agent, viewer!, message, draft);
          }
          update(message, (row) => ({
            ...row,
            draft,
            details,
            busy: undefined,
            conflict: false,
            saved: Boolean(confirmed),
            error: draft.pending
              ? 'Your previous reasons could not be confirmed. Retry the same reasons.'
              : undefined,
          }));
        })
        .catch((cause: unknown) => {
          if (!valid(message, request) || isTransientReadCancellation(cause, sessionSignal)) return;
          pendingReads.current.delete(message);
          fail(message, request, cause);
        })
        .finally(() => {
          if (requests.current.get(message) === request) requests.current.delete(message);
        });
    }
    const controls: FeedbackReasonControls = {
      ...current,
      open,
      close: (message) => update(message, (row) => ({ ...row, open: false })),
      edit: (message, draft) => {
        if (active.current !== scope || current.denied) return;
        retainReasonDraft(agent, viewer!, message, draft);
        update(message, (row) => ({ ...row, draft, saved: false }));
      },
      voteSaved: (message, vote) => {
        if (active.current !== scope) return;
        if (vote === 'down') {
          open(message, true, false);
          return;
        }
        cancel(message);
        pendingReads.current.delete(message);
        retainReasonDraft(agent, viewer!, message, undefined);
        update(message, () => ({ open: false, draft: emptyDraft }));
      },
      save: (message) => {
        const row = current.rows[message];
        if (
          active.current !== scope ||
          !readReady ||
          sessionSignal?.aborted ||
          current.denied ||
          !row?.details ||
          row.details.vote !== 'down' ||
          row.busy ||
          row.conflict ||
          Array.from(row.draft.comment).length > 500
        )
          return;
        const body = row.draft.pending ?? {
          expected_version: row.details.version,
          request_id: crypto.randomUUID(),
          reasons: row.draft.reasons,
          comment: row.draft.comment,
        };
        const draft = { ...row.draft, pending: body };
        retainReasonDraft(agent, viewer!, message, draft);
        cancel(message);
        const request = write((signal) =>
          client.setFeedbackReasons!(agent, message, body, { signal }),
        );
        requests.current.set(message, request);
        update(message, (previous) => ({
          ...previous,
          draft,
          busy: 'save',
          error: undefined,
          saved: false,
        }));
        void request.result
          .then((details) => {
            if (!valid(message, request)) return;
            if (details.viewer_id !== viewer)
              throw new ApiError(403, 'Feedback is unavailable for this account.');
            retainReasonDraft(agent, viewer!, message, undefined);
            update(message, (previous) => ({
              ...previous,
              details,
              draft: { reasons: details.reasons, comment: details.comment },
              busy: undefined,
              saved: true,
            }));
          })
          .catch((cause: unknown) => {
            if (request.signal.aborted && requests.current.get(message) === request) {
              // Confirm a canceled save through its retained request before offering a retry.
              open(message, true, false);
              return;
            }
            fail(message, request, cause);
          })
          .finally(() => {
            if (requests.current.get(message) === request) requests.current.delete(message);
          });
      },
    };
    return [
      controls,
      () => {
        if (!readReady || sessionSignal?.aborted || active.current !== scope || current.denied)
          return;
        for (const message of pendingReads.current) {
          const request = requests.current.get(message);
          if (!request || request.signal?.aborted) readDetails(message);
        }
      },
    ] as const;
  }, [agent, viewer, client, supported, state, scope, read, write, readReady, sessionSignal]);

  useEffect(() => resumeReads?.(), [resumeReads]);
  return controls;
}
