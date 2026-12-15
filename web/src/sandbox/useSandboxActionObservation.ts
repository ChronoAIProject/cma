import { useEffect, useCallback, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AppRoute } from '../routing/routes';
import { useScheduledRead } from '../data/readScheduler';
import { publishToast, invalidateToasts } from '../state/toasts';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import type { SandboxActionRequest } from './sandboxActionRequest';

export function useSandboxActionObservation(
  client: CmaWebClient,
  request: SandboxActionRequest,
  enabled: boolean,
  onSettled: (complete: boolean) => void,
  onNavigate?: (route: AppRoute) => void,
) {
  const [finished, setFinished] = useState(false);
  const resume = request.action.kind === 'revive_sandbox';
  const sandboxId = request.action.sandboxId;
  const { scope, acceptedRevision } = request;
  const read = useCallback(
    async (signal: AbortSignal) => {
      const value = await client.readSandbox(sandboxId, { signal });
      if (value.id !== sandboxId) throw new Error('Sandbox observation does not match');
      return { value };
    },
    [client, sandboxId],
  );
  const { observation } = useScheduledRead({
    identity: [
      scope.viewerId,
      scope.authEpoch,
      'agent-manager',
      'sandbox',
      sandboxId,
      'lifecycle',
      request.key,
    ],
    resourceClass: 'lifecycle',
    activity: 'pending',
    enabled: enabled && !finished && request.phase === 'accepted',
    read,
  });

  useEffect(() => {
    if (!enabled || finished || request.phase !== 'accepted') return;
    const settle = (complete: boolean) => {
      setFinished(true);
      onSettled(complete);
    };
    const action = onNavigate
      ? { label: 'View Sandbox progress', run: () => onNavigate({ kind: 'sandbox', sandboxId }) }
      : undefined;
    if (observation.kind === 'error') {
      if ([401, 403, 404].includes(observation.httpStatus ?? 0)) {
        invalidateToasts({
          viewerId: scope.viewerId,
          authEpoch: scope.authEpoch,
          resource: scope.resource,
        });
        settle(false);
      } else {
        publishToast({
          id: scope.resource,
          scope,
          tone: 'warning',
          message: resume
            ? 'We couldn’t confirm whether the Sandbox resumed. Check Sandbox status again.'
            : 'We couldn’t confirm whether the Sandbox paused. Check Sandbox status again.',
          action,
        });
      }
      return;
    }
    if (observation.kind !== 'ready') return;
    const sandbox = observation.result.value;
    if (acceptedRevision !== undefined && sandbox.revision < acceptedRevision) return;
    const { lifecycle } = sandbox;
    const settled = lifecycle?.operation === undefined && !lifecycle?.result?.continuing;
    if (sandbox.status === (resume ? 'active' : 'paused') && settled) {
      publishToast({
        id: scope.resource,
        scope,
        tone: 'success',
        message: resume ? 'Sandbox resumed.' : 'Sandbox paused.',
      });
      settle(true);
    } else if (
      sandboxHasParkedRuntimeUpdate(sandbox) ||
      ['failed', 'retiring', 'retired'].includes(sandbox.status)
    ) {
      publishToast({
        id: scope.resource,
        scope,
        tone: 'error',
        message: sandboxHasParkedRuntimeUpdate(sandbox)
          ? 'The Sandbox update needs attention. Open Sandbox details to try the update again.'
          : resume
            ? 'The Sandbox couldn’t finish resuming. Open Sandbox details to check what happened.'
            : 'The Sandbox couldn’t finish pausing. Open Sandbox details to check what happened.',
        action,
      });
      settle(false);
    } else if (
      settled &&
      lifecycle !== undefined &&
      acceptedRevision !== undefined &&
      sandbox.revision > acceptedRevision &&
      sandbox.status === (resume ? 'paused' : 'active')
    ) {
      // A rollback can leave no result or operation on the restored Sandbox.
      publishToast({
        id: scope.resource,
        scope,
        tone: 'error',
        message: resume
          ? 'Sandbox is still paused. Try resuming again.'
          : 'Sandbox is still running. Try pausing again.',
        action,
      });
      settle(false);
    } else {
      publishToast({
        id: scope.resource,
        scope,
        tone: 'info',
        message: resume ? 'Resume request accepted.' : 'Pause request accepted.',
      });
    }
  }, [
    acceptedRevision,
    enabled,
    finished,
    observation,
    onNavigate,
    onSettled,
    request.phase,
    resume,
    sandboxId,
    scope,
  ]);
}

export function SandboxActionObservation(props: {
  readonly client: CmaWebClient;
  readonly request: SandboxActionRequest;
  readonly enabled: boolean;
  readonly onSettled: (complete: boolean) => void;
  readonly onNavigate?: (route: AppRoute) => void;
}) {
  useSandboxActionObservation(
    props.client,
    props.request,
    props.enabled,
    props.onSettled,
    props.onNavigate,
  );
  return null;
}
