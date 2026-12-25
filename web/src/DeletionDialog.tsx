import { usePresenceExiting } from './ui/Presence';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { CmaWebClient } from './api/client';
import { detailReadSource } from './api/detailReads';
import {
  deletionWasSettled,
  targetId,
  type DeletionSettlements,
} from './useDeletionNoticeReconciliation';
import {
  DeletionBlocked,
  stopDeletionBlock,
  blockedBeforeDelete,
  deleteMayHaveBeenSent,
} from './agent/stopDeletion';
import {
  AgentRequestCooldownNotice,
  agentRequestRetryAt,
  useAgentRequestCooldown,
} from './agent/agentRequestCooldown';
import { ApiError } from '@cma/client';
import {
  deletionTarget,
  observeDeletion,
  requestDeletion,
  type DeletionObservation,
  type DeletionRequest,
  type AgentDeletionPermissions,
} from './deletion';
import {
  forgetDeletion,
  persistDeletion,
  acceptedDeletion,
  acknowledgeRetainedDeletion,
  acknowledgeRetainedStop,
  sameDeletionRequest,
  sameDeletionStep,
  matchingDeletion,
} from './deletionRecovery';
import { Modal } from './ui/Modal';
import { DeletionConfirmation } from './DeletionConfirmation';
import {
  DeletionReference,
  DeletionStatusActions,
  DeletionStatusPanel,
  deletionStatusTitle,
} from './DeletionStatusPanel';
import { deletionCommandError, deletionDisplayName } from './deletionDisplayName';
import { useSessionReadSignal } from './auth/identity';
import { useDeletionObservation } from './useDeletionObservation';

export function DeletionDialog({
  client,
  viewerId,
  initial,
  restored,
  onChanged,
  onAccepted,
  onAbandoned,
  onRequestChanged,
  backgroundOnAcceptance = false,
  agentPermissions,
  enabled = true,
  checkingSignIn = false,
  settlements,
  getReturnFocus,
  onClose,
}: {
  readonly client: CmaWebClient;
  readonly viewerId: string;
  readonly initial: DeletionRequest;
  readonly restored: boolean;
  readonly onChanged: () => void;
  readonly onAccepted?: (request: DeletionRequest) => void;
  readonly onAbandoned?: (request: DeletionRequest) => void;
  readonly onRequestChanged?: (request: DeletionRequest | undefined, stopped?: boolean) => void;
  readonly backgroundOnAcceptance?: boolean;
  readonly agentPermissions?: AgentDeletionPermissions;
  readonly enabled?: boolean;
  readonly checkingSignIn?: boolean;
  readonly settlements?: DeletionSettlements;
  readonly getReturnFocus?: () => HTMLElement | null;
  /** `accepted` is true once a response or a status check proved the delete. */
  readonly onClose: (accepted?: boolean) => void;
}) {
  const exiting = usePresenceExiting();
  const sessionSignal = useSessionReadSignal();
  const [request, setRequest] = useState(initial);
  const [started, setStarted] = useState(restored);
  const [sendingScope, setSendingScope] = useState<object>();
  const [writing, setWriting] = useState(false);
  const latestRequest = useRef(initial);
  const [identity] = useState({ client, viewerId });
  const [observation, setObservation] = useState<DeletionObservation>();
  const [observationScope, setObservationScope] = useState<object>();
  const [readError, setReadError] = useState<string>();
  const [commandError, setCommandError] = useState<string>();
  const cooldown = useAgentRequestCooldown(request.retryAfterAt);
  const [revision, setRevision] = useState(0);
  const inFlight = useRef(false);
  const writeInFlight = useRef(false);
  const backgroundedRef = useRef(false);
  const changed = useRef(onChanged);
  const requestChanged = useRef(onRequestChanged);
  const completedRef = useRef(false);
  const autoDelete = useRef(false);
  const blockedRevision = useRef(0);
  const stopAllowed = agentPermissions?.stopAgent;
  const deleteAllowed = agentPermissions?.deleteAgent;
  const authority = useMemo(
    () =>
      stopAllowed === undefined || deleteAllowed === undefined
        ? undefined
        : {
            viewerId,
            permissions: { stopAgent: stopAllowed, deleteAgent: deleteAllowed },
          },
    [viewerId, stopAllowed, deleteAllowed],
  );
  const scope = useMemo(
    () => ({ client, viewerId, key: initial.key, enabled, exiting, authority, sessionSignal }),
    [client, viewerId, initial.key, enabled, exiting, authority, sessionSignal],
  );
  const complete =
    observation?.complete === true ||
    (enabled &&
      settlements?.client === identity.client &&
      client === identity.client &&
      settlements.viewerId === identity.viewerId &&
      viewerId === identity.viewerId &&
      settlements.requests.some((item) => sameDeletionRequest(item, request)));
  const sending = (sendingScope === scope || writing) && !complete;
  const activeScope = useRef<{ token: typeof scope; controller: AbortController } | undefined>(
    undefined,
  );
  useLayoutEffect(() => {
    const lifetime = { token: scope, controller: new AbortController() };
    activeScope.current = lifetime;
    autoDelete.current = false;
    inFlight.current = false;
    return () => {
      lifetime.controller.abort();
      activeScope.current = undefined;
    };
  }, [scope]);
  useEffect(() => {
    changed.current = onChanged;
    requestChanged.current = onRequestChanged;
  }, [onChanged, onRequestChanged]);
  const target = deletionTarget(request.action);
  const persist = useCallback(
    (value: DeletionRequest | undefined, store = true) => {
      if (value === undefined) {
        if (store) forgetDeletion(identity.viewerId, request.key);
      } else {
        if (store)
          value = persistDeletion(
            identity.viewerId,
            latestRequest.current.accepted ? latestRequest.current : value,
          );
        latestRequest.current = value;
        setRequest(value);
      }
      requestChanged.current?.(value);
      return value;
    },
    [identity.viewerId, request.key],
  );
  const block = useCallback(
    (message: string, store = true) => {
      const value = latestRequest.current;
      if (!value.stop) return;
      blockedRevision.current += 1;
      autoDelete.current = false;
      if (value.stop && value.stop.phase !== 'blocked' && !value.accepted)
        persist({ ...value, stop: { ...value.stop, phase: 'blocked' } }, store);
      setCommandError(message);
    },
    [persist],
  );
  useDeletionObservation({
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
    onAuthorityLost: onClose,
  });
  const submit = useCallback(
    async (source: 'user' | 'observation' = 'user') => {
      const lifetime = activeScope.current;
      const beforeRead = blockedRevision.current;
      const blocked = () =>
        completedRef.current ||
        deletionWasSettled(client, latestRequest.current) ||
        blockedBeforeDelete(latestRequest.current) ||
        blockedRevision.current !== beforeRead;
      const current = () =>
        lifetime !== undefined &&
        activeScope.current === lifetime &&
        lifetime.token === scope &&
        !lifetime.controller.signal.aborted &&
        !scope.sessionSignal?.aborted &&
        enabled &&
        !exiting;
      if (!current() || blocked() || inFlight.current || writeInFlight.current || request.accepted)
        return;
      if ((latestRequest.current.retryAfterAt ?? 0) > Date.now()) return;
      if (scope.sessionSignal && observationScope !== scope) return;
      if (
        !started &&
        (observation === undefined || readError !== undefined || observation.blocked !== undefined)
      )
        return;
      if (
        request.stop &&
        (!authority?.permissions.stopAgent || !authority.permissions.deleteAgent)
      ) {
        block('Your current access does not allow this Stop and delete request.');
        return;
      }
      if (!request.stop && observation?.stopsAgent && (started || !authority)) {
        setCommandError('This delete request cannot continue until the Agent is stopped.');
        return;
      }
      inFlight.current = true;
      setSendingScope(scope);
      if (source === 'user') setCommandError(undefined);
      let submitted: DeletionRequest =
        request.stop || !observation?.stopsAgent
          ? request
          : {
              ...request,
              deleteSent: false,
              stop: {
                key: crypto.randomUUID(),
                phase: 'requested',
                sandboxId: observation.sandboxId!,
                workspaceId: observation.agent!.workspaceId,
                worktreeId: observation.agent!.worktreeId,
              },
            };
      let sent = false;
      let storedAtDispatch = false;
      const prepareWrite = (next: DeletionRequest) => {
        const retained = matchingDeletion(identity.viewerId, next);
        if (
          retained &&
          (retained.accepted ||
            blockedBeforeDelete(retained) ||
            (sameDeletionStep(retained, next) && (retained.retryAfterAt ?? 0) > Date.now()) ||
            (next.stop?.phase === 'requested' &&
              !deleteMayHaveBeenSent(next) &&
              (retained.stop?.phase !== 'requested' || deleteMayHaveBeenSent(retained))))
        ) {
          latestRequest.current = retained;
          setRequest(retained);
          autoDelete.current = false;
          return false;
        }
        const uncertain =
          next.action.kind === 'delete_agent' &&
          ((retained && sameDeletionStep(retained, next) && retained.uncertainWrite) ||
            (started &&
              sameDeletionStep(request, next) &&
              (request.uncertainWrite || request.retryAfterAt === undefined)));
        submitted = {
          ...next,
          stop: retained?.stop?.phase === 'accepted' ? retained.stop : next.stop,
          retryAfterAt: undefined,
          uncertainWrite: uncertain ? true : undefined,
        };
        if (persist(submitted)?.accepted) return false;
        if (submitted.action.kind === 'delete_agent')
          storedAtDispatch = matchingDeletion(identity.viewerId, submitted) !== undefined;
        sent = writeInFlight.current = true;
        setWriting(true);
        setStarted(true);
        return true;
      };
      try {
        if (submitted.action.kind === 'delete_agent' && (authority || submitted.stop)) {
          if (!authority || identity.client !== client || identity.viewerId !== viewerId)
            throw new DeletionBlocked('Current Agent access must be checked before continuing.');
          const fresh = await observeDeletion(
            detailReadSource(client),
            submitted.action,
            lifetime!.controller.signal,
            false,
            [],
            [],
            { ...authority, stopBeforeDelete: submitted.stop !== undefined },
          );
          if (!current() || blocked()) return;
          setObservation(fresh);
          const refusal = stopDeletionBlock(submitted, fresh) ?? fresh.blocked;
          if (refusal) throw new DeletionBlocked(refusal);
          if (!submitted.stop && fresh.stopsAgent)
            throw new Error(
              'The Agent is running again. Close this request and review Stop and delete.',
            );
          if (submitted.stop && fresh.agent?.status !== 'stopped') {
            if (deleteMayHaveBeenSent(submitted))
              throw new DeletionBlocked(
                'The delete result is unconfirmed. Check the original request after stopping is confirmed.',
              );
            autoDelete.current = true;
            if (source === 'user' && submitted.stop.phase === 'requested') {
              const { action, stop } = submitted;
              if (!prepareWrite(submitted)) return;
              await client.stopAgent(action.agentId, { idempotencyKey: stop.key });
              if (!current() || blocked()) {
                const receipt = acknowledgeRetainedStop(identity.viewerId, submitted);
                const active = activeScope.current?.token;
                if (
                  receipt &&
                  active?.viewerId === identity.viewerId &&
                  active.client === identity.client &&
                  active.key === submitted.key &&
                  !active.exiting
                ) {
                  persist(receipt);
                }
                return;
              }
              const stoppedRequest = {
                ...submitted,
                uncertainWrite: undefined,
                stop: { ...stop, phase: 'accepted' as const },
              };
              persist(stoppedRequest);
            }
            setRevision((value) => value + 1);
            return;
          }
        }
        if (!current() || blocked()) return;
        autoDelete.current = false;
        if (!prepareWrite(submitted.stop ? { ...submitted, deleteSent: true } : submitted)) return;
        await requestDeletion(client, submitted);
        if (current() && (completedRef.current || deletionWasSettled(client, submitted))) {
          onAccepted?.(acceptedDeletion(submitted));
          return;
        }
        if (!current() || blocked()) {
          const accepted = acknowledgeRetainedDeletion(identity.viewerId, submitted);
          const active = activeScope.current?.token;
          if (
            accepted &&
            active?.viewerId === identity.viewerId &&
            active.client === identity.client &&
            active.key === submitted.key &&
            !active.exiting
          ) {
            persist(accepted);
            if (active.enabled) changed.current();
            onAccepted?.(accepted);
          }
          return;
        }
        const accepted = acceptedDeletion(submitted);
        persist(accepted);
        backgroundedRef.current = backgroundOnAcceptance;
        changed.current();
        onAccepted?.(accepted);
      } catch (error: unknown) {
        const retryAfterAt =
          sent && submitted.action.kind === 'delete_agent' ? agentRequestRetryAt(error) : undefined;
        const definiteRefusal =
          error instanceof ApiError && [400, 401, 403, 404, 422].includes(error.status);
        const blocksCombined =
          submitted.stop !== undefined &&
          (error instanceof DeletionBlocked ||
            definiteRefusal ||
            (error instanceof ApiError && error.status === 409));
        const agentWrite = sent && submitted.action.kind === 'delete_agent';
        const retained = agentWrite ? matchingDeletion(identity.viewerId, submitted) : undefined;
        const store = !agentWrite || retained !== undefined;
        if (agentWrite) {
          autoDelete.current = false;
          // A removed receipt is complete. If storage failed at dispatch, report in memory.
          if (!retained && storedAtDispatch) return;
          if (retained && !sameDeletionStep(retained, submitted)) return;
          if (!definiteRefusal && !blocksCombined) {
            const result: DeletionRequest = {
              ...submitted,
              retryAfterAt: retryAfterAt === undefined ? retained?.retryAfterAt : retryAfterAt,
              uncertainWrite: retryAfterAt === undefined ? true : submitted.uncertainWrite,
            };
            if (current() && !blocked()) persist(result, store);
            else if (retained) persistDeletion(identity.viewerId, result);
          }
        }
        if (!current() || blocked()) return;
        autoDelete.current = false;
        if (retryAfterAt !== undefined) return;
        setCommandError(
          !sent &&
            request.retryAfterAt !== undefined &&
            error instanceof ApiError &&
            error.status === 503
            ? "Couldn't verify Agent status."
            : deletionCommandError(error),
        );
        if (blocksCombined) block(deletionCommandError(error), store);
        if (!submitted.stop && definiteRefusal) {
          persist(undefined, store);
          setStarted(false);
        }
      } finally {
        if (sent) {
          writeInFlight.current = false;
          setWriting(false);
        }
        if (current()) {
          inFlight.current = false;
          setSendingScope(undefined);
        }
      }
    },
    [
      scope,
      identity,
      viewerId,
      block,
      enabled,
      exiting,
      request,
      started,
      observation,
      observationScope,
      readError,
      authority,
      persist,
      client,
      backgroundOnAcceptance,
      onAccepted,
    ],
  );
  useEffect(() => {
    if (
      autoDelete.current &&
      request.stop &&
      request.stop.phase !== 'blocked' &&
      !request.accepted &&
      !sending &&
      observation?.agent?.status === 'stopped' &&
      !observation.blocked &&
      readError === undefined
    )
      void submit('observation');
  }, [request, sending, observation, readError, submit]);
  const invalidate = () => {
    activeScope.current?.controller.abort();
    activeScope.current = undefined;
    autoDelete.current = false;
  };
  const close = () => {
    const accepted = complete || latestRequest.current.accepted;
    invalidate();
    if (!started || completedRef.current) persist(undefined);
    onClose(accepted);
  };
  const abandon = () => {
    const value = latestRequest.current;
    if (value.stop?.phase !== 'blocked' || value.accepted) return;
    invalidate();
    if (!deleteMayHaveBeenSent(value)) {
      persist(undefined);
      onAbandoned?.(value);
    }
    onClose();
  };
  if (!started && !complete)
    return (
      <DeletionConfirmation
        client={client}
        viewerId={viewerId}
        action={request.action}
        observation={observation}
        enabled={enabled && !sending && (!sessionSignal || observationScope === scope)}
        checkingSignIn={checkingSignIn}
        getReturnFocus={getReturnFocus}
        readError={readError}
        commandError={commandError}
        onCancel={close}
        onConfirm={() => void submit()}
      />
    );
  const needsVerification =
    request.action.kind === 'delete_sandbox' &&
    request.accepted &&
    !complete &&
    !observation?.retirementFailed &&
    (!observation?.inProgress || readError !== undefined);
  const refusedStep = request.stop && request.deleteSent === false ? 'Stop' : 'Delete';
  return (
    <Modal
      open
      title={
        cooldown && !complete
          ? `${refusedStep} request ${request.uncertainWrite ? 'unconfirmed' : 'refused'}`
          : needsVerification
            ? 'Sandbox deletion status'
            : deletionStatusTitle(target, complete, observation)
      }
      description={deletionDisplayName(observation?.name, targetId(request.action), target)}
      dismissible={!sending}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
      onClose={close}
      footer={
        <DeletionStatusActions
          request={request}
          complete={complete}
          sending={sending}
          enabled={enabled && !cooldown?.waiting && (!sessionSignal || observationScope === scope)}
          readyToDelete={
            sessionSignal !== undefined &&
            observationScope === scope &&
            request.stop !== undefined &&
            request.deleteSent === false &&
            observation?.agent?.status === 'stopped' &&
            !observation.blocked &&
            readError === undefined
          }
          canRefresh={
            enabled &&
            (readError !== undefined ||
              observation?.retirementFailed === true ||
              (needsVerification && !!observation))
          }
          onClose={close}
          onRetry={() => void submit()}
          onAbandon={abandon}
          onRefresh={() => setRevision((value) => value + 1)}
        />
      }
    >
      {cooldown && !complete ? (
        <>
          {commandError ? (
            <p role="alert">{commandError}</p>
          ) : (
            <AgentRequestCooldownNotice {...cooldown} />
          )}
          <DeletionReference request={request} />
        </>
      ) : (
        <DeletionStatusPanel
          request={request}
          needsVerification={needsVerification}
          observation={observation}
          complete={complete}
          sending={sending}
          checkingSignIn={checkingSignIn}
          commandError={commandError}
          readError={readError}
        />
      )}
    </Modal>
  );
}
