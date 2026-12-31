import { useEffect, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { useIdentityUncertain } from '../auth/identity';
import type { SandboxDetail, WorkspaceDetail } from '../api/types';
import { sandboxLifecycleRead, sandboxLifecycleSample } from '../data/resourceAccess';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { readOnce, useReadRuntime, useScheduledRead } from '../data/readScheduler';
import { useReadLease } from '../data/authorizedObservation';

type WorkspaceHierarchy = { readonly workspace: WorkspaceDetail; readonly sandbox: SandboxDetail };

export type OwnerWorkspaceState =
  | { readonly status: 'loading' }
  | { readonly status: 'error'; readonly message: string }
  | (WorkspaceHierarchy & {
      readonly status: 'ready';
      /** The last read failed; what is shown is the last confirmed observation. */
      readonly pollError: boolean;
    });

const wrongWorkspace = 'We couldn’t verify this workspace. Open it again from Environments.';

export function useOwnerWorkspace(client: CmaWebClient, workspaceId: string, revision: number) {
  const runtime = useReadRuntime();
  const { subject, epoch, enabled, session } = useResourceAuthority();
  const knownOwner = !useIdentityUncertain() && subject !== undefined;
  const source = resourceScopeId(detailReadSource(client));
  const { observation, refresh } = useScheduledRead<WorkspaceHierarchy>(
    {
      identity: [subject ?? null, epoch, 'manager', 'workspace', workspaceId, 'hierarchy', source],
      resourceClass: 'lifecycle',
      activity: 'idle',
      enabled,
      read: async (signal, _publish, _previous, recheck) => {
        const workspace = await client.readWorkspace(workspaceId, { signal });
        signal.throwIfAborted();
        if (workspace.id !== workspaceId) throw new ApiError(409, wrongWorkspace);
        const { value: sandbox } = await readOnce(
          runtime,
          sandboxLifecycleRead({
            client,
            sandboxId: workspace.sandboxId,
            viewer: subject ?? null,
            epoch,
            enabled,
          }),
          signal,
          recheck !== undefined,
        );
        return {
          value: { workspace, sandbox },
          ...sandboxLifecycleSample(sandbox, ['preparing', 'removing'].includes(workspace.status)),
        };
      },
    },
    runtime,
  );
  const seenRevision = useRef(revision);
  useEffect(() => {
    if (seenRevision.current === revision) return;
    seenRevision.current = revision;
    refresh('mutation');
  }, [revision, refresh]);

  const current =
    observation.kind === 'ready'
      ? observation.result
      : observation.kind === 'error' && observation.httpStatus !== 410
        ? observation.retained
        : undefined;
  const scope = JSON.stringify([subject, epoch, workspaceId, source]);
  const [held, hold] = useState<{
    scope: string;
    sample: NonNullable<typeof current>;
    session?: AbortSignal;
  }>();
  const mayRetain = knownOwner && observation.kind !== 'error';
  const retained =
    mayRetain &&
    held?.scope === scope &&
    held.session !== session &&
    (!current || current === held.sample)
      ? held.sample
      : undefined;
  if (held && (!mayRetain || held.scope !== scope)) hold(undefined);
  else if (mayRetain && enabled && current && !retained && current !== held?.sample)
    hold({ scope, sample: current, session });
  const deadline = retained?.observedAt === undefined ? 0 : retained.observedAt + 55_000;
  const mayShowRetained = useReadLease(deadline, retained?.expiresAt);
  const sample = retained ? (mayShowRetained ? retained : undefined) : current;
  const state: OwnerWorkspaceState = sample
    ? { status: 'ready', ...sample.value, pollError: observation.kind === 'error' }
    : observation.kind === 'error'
      ? {
          status: 'error',
          message:
            observation.message === wrongWorkspace ? wrongWorkspace : 'Workspace unavailable.',
        }
      : { status: 'loading' };
  return {
    state,
    revalidating: retained !== undefined || observation.kind !== 'ready' || observation.refreshing,
    retry: () => refresh('user'),
  };
}
