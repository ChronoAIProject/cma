import { skipToken, useQuery, useQueryClient } from '@tanstack/react-query';
import { useId, useLayoutEffect, useMemo, useRef } from 'react';
import {
  raceWithAbortSignal,
  resolveConfig,
  TimeoutError,
  withOperationDeadline,
} from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail } from '../api/types';
import { conversationFromTranscript, type ConversationState } from '../agent/conversation';
import type { RetiredAgentIdentity, RetiredAgentPresentation } from '../agent/retiredPresentation';
import { errorMessage } from '../agent/controllerError';
import { rateLimitDelay } from '../agent/transport/readRetry';
import { authorityQueryKey } from './authorityQueryKey';
import { useQuerySession } from './queryIdentity';
import { useResourceQueryClient } from './resourceQuery';

type Result =
  | { readonly status: 'error'; readonly message: string; readonly retryAt: number }
  | { readonly status: 'ready'; readonly conversation: ConversationState };

export type RetainedAgentRead = (
  | { readonly status: 'unconfirmed' }
  | ((Result | { readonly status: 'loading' }) & {
      readonly detail: AgentDetail;
      readonly identity: RetiredAgentIdentity;
    })
) & { readonly retry: () => void };

const timeout = resolveConfig({ requestTimeoutMs: 120_000 });

export async function loadRetainedHistory(
  client: CmaWebClient,
  identity: RetiredAgentIdentity,
  signal: AbortSignal,
): Promise<ConversationState> {
  signal.throwIfAborted();
  const transcript = await raceWithAbortSignal(signal, () =>
    client.readAgentTranscript(identity.agentId, {
      signal,
      cache: 'no-store',
      maxPages: 256,
      maxBytes: 16 * 1024 * 1024,
    }),
  );
  signal.throwIfAborted();
  if (transcript.agentId !== identity.agentId)
    throw new Error('The retained conversation did not match this Agent.');
  const conversation = conversationFromTranscript(transcript);
  return {
    ...conversation,
    recovery: conversation.recovery.map((notice) =>
      notice.runId && conversation.turnOutcomes?.[notice.runId] === 'failed'
        ? {
            ...notice,
            detail:
              'This recorded Agent run failed. Its delivery or task effects may be incomplete.',
            nextStep: undefined,
          }
        : notice,
    ),
  };
}

function retainedError(error: unknown, message = errorMessage(error)): Result {
  return { status: 'error', message, retryAt: Date.now() + rateLimitDelay(error, 0) };
}

/** The retained transcript read has no runtime or command capability. */
export function useRetainedHistory(
  client: CmaWebClient,
  presentation: RetiredAgentPresentation | undefined,
): RetainedAgentRead {
  const queryClient = useQueryClient(useResourceQueryClient());
  const observer = useId();
  const { epoch, ready, signal: sessionSignal, subject } = useQuerySession();
  const { viewerId, authEpoch, agentId, worktreeId, workspaceId, sandboxId } =
    presentation?.identity ?? {};
  const enabled =
    presentation !== undefined &&
    ready &&
    (subject === undefined || (viewerId === subject && authEpoch === epoch));
  const queryKey = useMemo(
    () =>
      authorityQueryKey(
        enabled ? viewerId : undefined,
        epoch,
        sessionSignal,
        client,
        'retained-agent-history',
        observer,
        authEpoch,
        agentId,
        worktreeId,
        workspaceId,
        sandboxId,
      ),
    [
      observer,
      client,
      enabled,
      viewerId,
      epoch,
      sessionSignal,
      authEpoch,
      agentId,
      worktreeId,
      workspaceId,
      sandboxId,
    ],
  );
  const activeKey = useRef<typeof queryKey | undefined>(undefined);
  useLayoutEffect(() => {
    activeKey.current = queryKey;
    return () => {
      activeKey.current = undefined;
    };
  }, [queryKey]);

  const query = useQuery(
    {
      queryKey,
      enabled,
      gcTime: 0,
      retry: false,
      networkMode: 'always',
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      queryFn: enabled
        ? async ({ signal }): Promise<Result> => {
            if (
              !viewerId ||
              authEpoch === undefined ||
              !agentId ||
              !worktreeId ||
              !workspaceId ||
              !sandboxId
            )
              throw new Error('The retained conversation requires confirmed Agent identity.');
            const authority = sessionSignal ? AbortSignal.any([signal, sessionSignal]) : signal;
            try {
              return await withOperationDeadline(
                timeout,
                { signal: authority },
                async (requestSignal) => {
                  try {
                    const conversation = await loadRetainedHistory(
                      client,
                      { viewerId, authEpoch, agentId, worktreeId, workspaceId, sandboxId },
                      requestSignal,
                    );
                    return { status: 'ready', conversation };
                  } catch (error) {
                    requestSignal.throwIfAborted();
                    return retainedError(error);
                  }
                },
              );
            } catch (error) {
              if (error instanceof TimeoutError)
                return retainedError(error, 'The retained conversation read timed out.');
              throw error;
            }
          }
        : skipToken,
    },
    queryClient,
  );

  const retry = () => {
    if (!enabled || sessionSignal?.aborted || activeKey.current !== queryKey) return;
    const data = queryClient.getQueryData<Result>(queryKey);
    if (data?.status !== 'error' || Date.now() < data.retryAt) return;
    void query.refetch({ cancelRefetch: false });
  };
  if (!enabled) return { status: 'unconfirmed', retry };
  return {
    ...(query.isFetching
      ? { status: 'loading' as const }
      : (query.data ?? { status: 'loading' as const })),
    detail: presentation.detail,
    identity: presentation.identity,
    retry,
  };
}
