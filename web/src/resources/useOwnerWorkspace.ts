import { useEffect, useRef } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import type { SandboxDetail, WorkspaceDetail } from '../api/types';
import { sandboxLifecycleRead, sandboxLifecycleSample } from '../data/resourceAccess';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { readOnce, useReadRuntime, useScheduledRead } from '../data/readScheduler';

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

const wrongWorkspace = 'We couldn’t verify this workspace. Open it again from Environments.';

export function useOwnerWorkspace(client: CmaWebClient, workspaceId: string, revision: number) {
  const runtime = useReadRuntime();
  const { subject, epoch, enabled } = useResourceAuthority();
  const { observation, refresh } = useScheduledRead({
    identity: [
      subject ?? null,
      epoch,
      'manager',
      'workspace',
      workspaceId,
      'hierarchy',
      resourceScopeId(detailReadSource(client)),
    ],
    resourceClass: 'lifecycle',
    activity: 'idle',
    enabled,
    read: async (signal, _publish, _previous, recheck) => {
      const workspace = await client.readWorkspace(workspaceId, { signal });
      signal.throwIfAborted();
      if (workspace.id !== workspaceId) {
        console.warn('[workspace] Workspace response did not match the requested Workspace.');
        throw new ApiError(409, wrongWorkspace);
      }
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
  });
  const seenRevision = useRef(revision);
  useEffect(() => {
    if (seenRevision.current === revision) return;
    seenRevision.current = revision;
    refresh('mutation');
  }, [revision, refresh]);

  const sample =
    observation.kind === 'ready'
      ? observation.result
      : observation.kind === 'error' && observation.httpStatus !== 410
        ? observation.retained
        : undefined;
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
    revalidating: observation.kind !== 'ready' || observation.refreshing,
    retry: () => refresh('user'),
  };
}
