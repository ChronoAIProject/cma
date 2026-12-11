import { useEffect, useEffectEvent, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AppRoute } from '../routing/routes';
import { sandboxLifecycleRead } from '../data/resourceAccess';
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
  const { scope } = request;
  const observing = enabled && !finished && request.phase === 'accepted';
  const { observation, readFresh } = useScheduledRead({
    ...sandboxLifecycleRead({
      client,
      sandboxId,
      viewer: scope.viewerId,
      epoch: scope.authEpoch,
      enabled: observing,
    }),
    activity: 'pending',
  });
  const [checkedReceipt, setCheckedReceipt] = useState<string>();
  const verify = useEffectEvent((signal: AbortSignal) => {
    const checked = () => {
      if (!signal.aborted) setCheckedReceipt(request.key);
    };
    // The shared observer delivers failures and their retry floor.
    void readFresh(signal).then(checked, checked);
  });
  useEffect(() => {
    if (!observing) return;
    const lifetime = new AbortController();
    void verify(lifetime.signal);
    return () => lifetime.abort();
  }, [observing, request.key]);

  useEffect(() => {
    if (!observing || checkedReceipt !== request.key) return;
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
          message: 'Sandbox progress could not be refreshed. Completion is unconfirmed.',
          action,
        });
      }
      return;
    }
    if (observation.kind !== 'ready') return;
    const sandbox = observation.result.value;
    if (
      sandbox.status === (resume ? 'active' : 'paused') &&
      sandbox.lifecycle?.operation === undefined
    ) {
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
          ? 'A runtime update needs attention. Open Sandbox details to retry it.'
          : 'Sandbox request needs attention.',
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
    observing,
    checkedReceipt,
    observation,
    onNavigate,
    onSettled,
    request.key,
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
