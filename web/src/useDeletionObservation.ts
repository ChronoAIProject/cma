import { useEffect, useEffectEvent, type RefObject } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from './api/client';
import { detailReadSource } from './api/detailReads';
import { DeletionBlocked, stopDeletionBlock } from './agent/stopDeletion';
import { observeDeletion, type DeletionObservation, type DeletionRequest } from './deletion';
import { deletionCommandError } from './deletionDisplayName';
import { forgetDeletion } from './deletionRecovery';
import { transitionRefreshDelay } from './sandbox/lifecycle';
import { refreshSandboxCapacity } from './sandbox/useSandboxCapacity';
import { deletionWasSettled } from './useDeletionNoticeReconciliation';

export function useDeletionObservation({
  client,
  request,
  revision,
  viewerId,
  exiting,
  authority,
  identity,
  enabled,
  block,
  persist,
  scope,
  sessionSignal,
  completedRef,
  backgroundedRef,
  latestRequest,
  changed,
  requestChanged,
  setObservation,
  setObservationScope,
  setStarted,
  setReadError,
  onAuthorityLost,
}: {
  readonly client: CmaWebClient;
  readonly request: DeletionRequest;
  readonly revision: number;
  readonly viewerId: string;
  readonly exiting: boolean;
  readonly authority: Parameters<typeof observeDeletion>[6];
  readonly identity: { readonly client: CmaWebClient; readonly viewerId: string };
  readonly enabled: boolean;
  readonly block: (message: string) => void;
  readonly persist: (request: DeletionRequest) => DeletionRequest | undefined;
  readonly scope: object;
  readonly sessionSignal: AbortSignal | undefined;
  readonly completedRef: RefObject<boolean>;
  readonly backgroundedRef: RefObject<boolean>;
  readonly latestRequest: RefObject<DeletionRequest>;
  readonly changed: RefObject<() => void>;
  readonly requestChanged: RefObject<
    ((request: DeletionRequest | undefined, stopped?: boolean) => void) | undefined
  >;
  readonly setObservation: (value: DeletionObservation | undefined) => void;
  readonly setObservationScope: (value: object) => void;
  readonly setStarted: (value: boolean) => void;
  readonly setReadError: (value: string | undefined) => void;
  readonly onAuthorityLost: () => void;
}) {
  const closeAfterRefusal = useEffectEvent(onAuthorityLost);
  useEffect(() => {
    if (exiting || (sessionSignal && !enabled)) return;
    backgroundedRef.current = false;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let events: DeletionObservation['events'] = [];
    let agentEvents: DeletionObservation['agentEvents'] = [];
    let reading = false;
    let retirementFailed = false;
    let verificationPaused = false;
    const startedAt = Date.now();
    const authorized = enabled && client === identity.client && viewerId === identity.viewerId;
    const observeRetirement = authorized && request.action.kind === 'delete_sandbox';
    const settled = () => completedRef.current || deletionWasSettled(client, latestRequest.current);
    const poll = () => {
      if (
        reading ||
        retirementFailed ||
        verificationPaused ||
        controller.signal.aborted ||
        document.hidden ||
        settled() ||
        backgroundedRef.current
      )
        return;
      clearTimeout(timer);
      reading = true;
      void Promise.resolve()
        .then(() => {
          if (controller.signal.aborted || sessionSignal?.aborted || settled()) return;
          if (
            request.stop &&
            !request.accepted &&
            (!authorized || !authority?.permissions.stopAgent || !authority.permissions.deleteAgent)
          )
            throw new DeletionBlocked(
              'Your current access does not allow this Stop and delete request.',
            );
          return observeDeletion(
            sessionSignal ? detailReadSource(client) : client,
            request.action,
            controller.signal,
            request.accepted,
            events,
            agentEvents,
            authority && { ...authority, stopBeforeDelete: request.stop !== undefined },
          );
        })
        .then((next) => {
          if (
            controller.signal.aborted ||
            sessionSignal?.aborted ||
            !next ||
            (settled() && !next.complete)
          )
            return;
          const blocked = stopDeletionBlock(latestRequest.current, next);
          if (blocked) throw new DeletionBlocked(blocked);
          events = next.events;
          agentEvents = next.agentEvents;
          setObservation(next);
          setObservationScope(scope);
          retirementFailed = next.retirementFailed === true;
          verificationPaused = observeRetirement && request.accepted && !next.inProgress;
          setReadError(undefined);
          if ((next.inProgress || retirementFailed) && !request.accepted && !settled()) {
            persist({ ...request, accepted: true });
            setStarted(true);
            changed.current();
          }
          if (observeRetirement) requestChanged.current?.(latestRequest.current, retirementFailed);
          if (next.complete) {
            completedRef.current = true;
            if (request.action.kind === 'delete_sandbox')
              void refreshSandboxCapacity(client, viewerId);
            forgetDeletion(identity.viewerId, request.key);
            requestChanged.current?.(undefined);
            changed.current();
          } else if (!retirementFailed && !verificationPaused)
            timer = setTimeout(poll, request.accepted ? transitionRefreshDelay(startedAt) : 1500);
        })
        .catch((error: unknown) => {
          if (controller.signal.aborted || sessionSignal?.aborted || settled()) return;
          const inaccessible =
            error instanceof ApiError && [401, 403, 404, 410].includes(error.status);
          if (sessionSignal && inaccessible && !request.accepted) {
            closeAfterRefusal();
            return;
          }
          if (
            error instanceof DeletionBlocked ||
            (error instanceof ApiError && [400, 401, 403, 404, 409, 422].includes(error.status))
          )
            block(deletionCommandError(error));
          if (inaccessible) {
            verificationPaused = observeRetirement && request.accepted;
            events = [];
            agentEvents = [];
            setObservation(undefined);
            if (observeRetirement) requestChanged.current?.(latestRequest.current, false);
          }
          // A missing resource can mean access loss, not proven deletion.
          setReadError(
            error instanceof DeletionBlocked
              ? undefined
              : inaccessible
                ? 'Deletion could not be verified. This account cannot access the resource.'
                : 'Deletion status could not be refreshed. Reconnecting; completion is not yet confirmed.',
          );
          if (!verificationPaused) timer = setTimeout(poll, 5000);
        })
        .finally(() => {
          reading = false;
        });
    };
    document.addEventListener('visibilitychange', poll);
    poll();
    return () => {
      controller.abort();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', poll);
    };
  }, [
    client,
    request,
    revision,
    viewerId,
    exiting,
    authority,
    identity,
    enabled,
    block,
    persist,
    scope,
    sessionSignal,
    backgroundedRef,
    completedRef,
    latestRequest,
    changed,
    requestChanged,
    setObservation,
    setObservationScope,
    setStarted,
    setReadError,
  ]);
}
