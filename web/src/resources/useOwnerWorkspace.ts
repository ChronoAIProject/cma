import { rateLimitDelay } from '../agent/transport/readRetry';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { readableError } from '../vocabulary/errors';
import type { SandboxDetail, WorkspaceDetail } from '../api/types';
import { sandboxRefreshDelay } from '../sandbox/lifecycle';
import { createPagePollDelay, sandboxPollKey } from '../sandbox/pollDelay';
import { useQuerySession } from '../data/queryIdentity';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';

export type OwnerWorkspaceState =
  | { readonly status: 'loading' }
  | { readonly status: 'error'; readonly message: string }
  | {
      readonly status: 'ready';
      readonly workspace: WorkspaceDetail;
      readonly sandbox: SandboxDetail;
      /** The last read failed; what is shown is the last confirmed observation. */
      readonly pollError: boolean;
    };

/**
 * The owner's Workspace and its parent Sandbox, kept current.
 *
 * Both come from the public owner reads the Sandbox page uses, on the same
 * cadence: readiness backs off while an observation stays unchanged, up to
 * thirty seconds after ten minutes; settled reads stay at five seconds. Reads
 * never overlap and are deferred while the page is hidden. A transient failure keeps the last
 * observation and marks it stale; only a refusal or a missing resource
 * replaces it, because a failed read is never proof that something is gone.
 */
export function useOwnerWorkspace(client: CmaWebClient, workspaceId: string, revision: number) {
  const startRead = useTransientRead();
  const { subject, epoch, ready: sessionReady, signal: sessionSignal } = useQuerySession();
  const scope = useMemo(
    () => ({ client, workspaceId, subject, epoch }),
    [client, workspaceId, subject, epoch],
  );
  const authority = useRef({ startRead, ready: sessionReady, signal: sessionSignal });
  const resume = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    authority.current = { startRead, ready: sessionReady, signal: sessionSignal };
    if (sessionReady) resume.current?.();
  }, [startRead, sessionReady, sessionSignal]);
  const [retry, setRetry] = useState(0);
  const [stored, setStored] = useState<{
    readonly scope: typeof scope;
    readonly key: string;
    readonly session?: AbortSignal;
    readonly state: OwnerWorkspaceState;
  }>();
  const key = `${workspaceId}:${String(revision)}:${String(retry)}`;
  useLayoutEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let current: { cancel: () => void } | undefined;
    let retryAt = 0;
    let failures = 0;
    const delay = createPagePollDelay();
    const poll = () => {
      if (stopped || current || document.hidden) return;
      clearTimeout(timer);
      const readAuthority = authority.current;
      if (!readAuthority.ready || readAuthority.signal?.aborted) return;
      if (Date.now() < retryAt) {
        timer = setTimeout(poll, retryAt - Date.now());
        return;
      }
      const request = readAuthority.startRead(scope.subject, async (signal) => {
        const workspace = await scope.client.readWorkspace(scope.workspaceId, { signal });
        signal.throwIfAborted();
        if (workspace.id !== scope.workspaceId)
          throw new Error('Workspace projection referred to another resource.');
        const sandbox = await scope.client.readSandbox(workspace.sandboxId, { signal });
        signal.throwIfAborted();
        if (sandbox.id !== workspace.sandboxId)
          throw new Error('Sandbox projection referred to another resource.');
        return { workspace, sandbox };
      });
      current = request;
      void (async () => {
        let cancelled = false;
        try {
          const { workspace, sandbox } = await request.result;
          if (stopped) return;
          readAuthority.signal?.throwIfAborted();
          failures = 0;
          retryAt = 0;
          setStored({
            scope,
            key,
            session: readAuthority.signal,
            state: { status: 'ready', workspace, sandbox, pollError: false },
          });
          timer = setTimeout(
            poll,
            delay.next(
              JSON.stringify([sandboxPollKey(sandbox), workspace.status]),
              sandboxRefreshDelay(sandbox, ['preparing', 'removing'].includes(workspace.status)),
            ),
          );
        } catch (error) {
          if (stopped) return;
          if (isTransientReadCancellation(error, readAuthority.signal)) {
            cancelled = true;
            return;
          }
          const denied = error instanceof ApiError && [401, 403, 404, 410].includes(error.status);
          setStored((previous) => ({
            scope,
            key,
            session: readAuthority.signal,
            state:
              !denied && previous?.scope === scope && previous.state.status === 'ready'
                ? { ...previous.state, pollError: true }
                : {
                    status: 'error',
                    message: readableError(error, 'Workspace unavailable.'),
                  },
          }));
          retryAt = Date.now() + rateLimitDelay(error, 5000, ++failures);
          timer = setTimeout(poll, retryAt - Date.now());
        } finally {
          current = undefined;
          // Resuming may have raced the settlement of the cancelled request.
          if (cancelled && !stopped) {
            if (authority.current.signal !== readAuthority.signal) poll();
            else if (readAuthority.ready && !readAuthority.signal?.aborted)
              timer = setTimeout(poll, 5000);
          }
        }
      })();
    };
    const visible = () => {
      clearTimeout(timer);
      if (document.hidden) return;
      delay.reset();
      poll();
    };
    resume.current = poll;
    document.addEventListener('visibilitychange', visible);
    poll();
    return () => {
      stopped = true;
      resume.current = undefined;
      current?.cancel();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', visible);
    };
  }, [scope, key]);
  // A newer request keeps showing the last observation until it answers, but
  // that observation no longer grants actions: it is revalidating.
  const state: OwnerWorkspaceState =
    stored?.scope === scope && (stored.key === key || stored.state.status === 'ready')
      ? stored.state
      : { status: 'loading' };
  return {
    state,
    revalidating:
      !sessionReady ||
      stored?.scope !== scope ||
      stored.key !== key ||
      stored.session !== sessionSignal,
    retry: () => setRetry((value) => value + 1),
  };
}
