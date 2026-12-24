import { useEffect, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AppRoute } from '../routing/routes';
import { currentSandboxReadVersion, sandboxLifecycleRead } from '../data/resourceAccess';
import { readOnce, useReadRuntime, watchRead, type ReadObservation } from '../data/readScheduler';
import { publishToast, invalidateToasts } from '../state/toasts';
import { sandboxHasParkedRuntimeUpdate } from '../vocabulary/parkedRuntimeUpdate';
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
  const observing = enabled && !finished && request.phase === 'accepted';
  const runtime = useReadRuntime();
  const [receipt, setReceipt] = useState<{
    request: SandboxActionRequest;
    observation: ReadObservation<Awaited<ReturnType<CmaWebClient['readSandbox']>>>;
  }>();
  useEffect(() => {
    if (!observing) return;
    // The same lifecycle query can already hold data or a request from before acceptance.
    const acceptedAfter = currentSandboxReadVersion();
    const read = {
      ...sandboxLifecycleRead({
        client,
        sandboxId,
        viewer: scope.viewerId,
        epoch: scope.authEpoch,
        enabled: true,
      }),
      activity: 'pending' as const,
    };
    const lifetime = new AbortController();
    const observer = watchRead(runtime, read, (observation) => {
      if (observation.kind === 'ready' && (observation.result.readVersion ?? 0) <= acceptedAfter)
        return;
      setReceipt({ request, observation });
    });
    const refresh = () => {
      if (!lifetime.signal.aborted) observer.refresh('mutation');
    };
    void readOnce(runtime, read, lifetime.signal).then(
      (result) => {
        if ((result.readVersion ?? 0) <= acceptedAfter) refresh();
      },
      (error: unknown) => {
        if (error instanceof DOMException && error.name === 'AbortError') refresh();
      },
    );
    return () => {
      lifetime.abort();
      observer.dispose();
    };
  }, [client, observing, request, runtime, sandboxId, scope.authEpoch, scope.viewerId]);

  useEffect(() => {
    if (!observing || receipt?.request !== request) return;
    const { observation } = receipt;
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
    if (observation.kind !== 'ready' || observation.refreshing) return;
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
    observing,
    receipt,
    onNavigate,
    onSettled,
    request,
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
