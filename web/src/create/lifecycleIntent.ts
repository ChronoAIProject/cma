import { fundingActionMessage, type FundingActionMessage } from '../data/fundingActionMessage';
import { useFundingDispatchGuard } from '../data/useFundingDispatchGuard';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { refreshSandboxCapacity } from '../sandbox/useSandboxCapacity';
import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ProtocolError, SandboxFundingError } from '@cma/client';
import {
  checkCreateAccount,
  CreateAccountError,
  type CreateAccountFailureKind,
} from '../auth/createAccount';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { readGate, retryLifecycleRead } from '../api/readRetry';
import { BusinessReadError } from '../api/rest/businessReadProblem';
import { AgentLifecycleCreateError } from '../api/client';
import { recordPreparationObservation } from '../preparation/preparationObservation';
import { discardSubmittedTaskDraft, renewSubmittedTaskDraft } from './taskDraft';
import { lifecycleFailure, type LifecycleFailure } from './lifecycleFailure';
import { taskDraftStorageKey } from './taskDraftStorage';
import { holdTaskCreateRecord, releaseTaskCreateRecord } from '../state/persisted';
import type {
  AgentLifecycleCreateInput,
  AgentLifecycleOperationView,
  CmaWebClient,
} from '../api/client';

export { lifecycleStorageKey, lifecycleScopeForAgent } from './lifecycleIntentStorage';
import {
  loadLifecycleIntent,
  hasPendingLifecycleIntent,
  retainLifecycleIntent,
  isCurrentLifecycleIntent,
  lifecycleIntentKey,
  type Intent,
  type AgentBinding,
} from './lifecycleIntentStorage';

export function useLifecycleIntent(
  client: CmaWebClient,
  owner?: string,
  workspaceId?: string,
  sandboxId?: string,
  binding?: AgentBinding,
  enabled = true,
  authorizedReadStartedAt?: number,
) {
  const funding = useContext(SandboxFundingContext);
  const canSpend = useFundingDispatchGuard();
  const boundAgentId = binding?.agentId;
  const storageScope = { owner, workspaceId, sandboxId };
  const scope = JSON.stringify([owner ?? null, workspaceId ?? null, sandboxId ?? null, binding]);
  const generation = useMemo(() => ({ scope, client, enabled }), [scope, client, enabled]);
  const [loadedScope, setLoadedScope] = useState(scope);
  const [saved, setSaved] = useState(() => loadLifecycleIntent(storageScope, binding));
  const current = useRef(saved.intent);
  const active = useRef<AbortController | undefined>(undefined);
  const submitVersion = useRef(0);
  const observedWait = useRef<AgentLifecycleOperationView | undefined>(undefined);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<LifecycleFailure | FundingActionMessage>();
  const retryAt = failure?.kind === 'limit' ? failure.retryAt : undefined;
  const coolingDown = useRetryCooldown(retryAt);
  const [observation, setObservation] = useState<{
    generation: typeof generation;
    requestKey: string | undefined;
    value: AgentLifecycleOperationView;
    kind: 'verified' | 'body-timeout';
  }>();
  const currentObservation =
    observation?.generation.client === client &&
    observation.generation.scope === scope &&
    observation.requestKey === saved.intent?.key &&
    observation.value.id === saved.intent?.receipt?.id
      ? observation
      : undefined;
  const operation = currentObservation?.kind === 'verified' ? currentObservation.value : undefined;
  const [connection, setConnection] = useState<AgentLifecycleOperationView['connection']>();
  const statusRead = useRef<{ retry: () => void; recover: (startedAt: number) => void }>(undefined);
  const interruption = useRef<{
    client: CmaWebClient;
    scope: string;
    requestKey: string | undefined;
    operationId: string;
    refusedAt: number;
    automaticAttempted: boolean;
  }>(undefined);
  if (loadedScope !== scope) {
    // Another location is another retained request with its own slot. Read
    // that slot and drop every observation of the previous one; nothing from
    // one location may be shown as, or resubmitted for, another.
    setLoadedScope(scope);
    setSaved(loadLifecycleIntent(storageScope, binding));
    setPending(false);
    setFailure(undefined);
    setObservation(undefined);
    setConnection(undefined);
  }
  useLayoutEffect(() => {
    current.current = saved.intent;
  }, [saved.intent]);
  // An unsettled request belongs to the scope that sent it. Leaving that scope
  // abandons only its response; its key stays retained there for recovery.
  const live = useRef<typeof generation | undefined>(undefined);
  useLayoutEffect(() => {
    live.current = generation.enabled ? generation : undefined;
    return () => {
      if (live.current === generation) live.current = undefined;
      active.current?.abort();
      active.current = undefined;
      observedWait.current = undefined;
    };
  }, [generation]);
  const retain = (expected: Intent | undefined, intent?: Intent, beforeRemove?: () => void) => {
    if (live.current !== generation) return false;
    try {
      retainLifecycleIntent(storageScope, expected, intent, beforeRemove);
      current.current = intent;
      setSaved({ intent });
      return true;
    } catch {
      setSaved((previous) => ({
        ...previous,
        error:
          'The Agent request could not be saved. Copy your task and restore browser session storage before retrying.',
      }));
      return false;
    }
  };
  const receipt = saved.intent?.receipt;
  useEffect(() => {
    if (!enabled || !receipt || !client.readAgentLifecycle) return;
    const abort = new AbortController();
    const requestKey = current.current?.key;
    const currentRequest = () =>
      !abort.signal.aborted &&
      live.current === generation &&
      current.current?.key === requestKey &&
      current.current?.receipt?.id === receipt.id;
    const held = interruption.current;
    if (
      held?.client !== client ||
      held.scope !== scope ||
      held.requestKey !== requestKey ||
      held.operationId !== receipt.id
    )
      interruption.current = undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let inFlight = false;
    let phase: string | undefined;
    let phaseStartedAt = Date.now();
    let retryDelay = 500;
    const gate = readGate(client, JSON.stringify(['lifecycle', scope, receipt.id]));
    const poll = async () => {
      inFlight = true;
      const readStartedAt = Date.now();
      const version = submitVersion.current;
      try {
        const value = await gate.run(abort.signal, (signal) =>
          client.readAgentLifecycle!(receipt.id, { signal }),
        );
        if (!currentRequest()) return;
        if (
          value.id !== receipt.id ||
          (current.current?.agentId && value.agent_id !== current.current.agentId)
        )
          throw new ProtocolError('Agent setup identity could not be verified.');
        if (value.phase !== phase) {
          phase = value.phase;
          phaseStartedAt = Date.now();
        }
        interruption.current = undefined;
        recordPreparationObservation(value, client, owner);
        setObservation({ generation, requestKey, value, kind: 'verified' });
        observedWait.current =
          version === submitVersion.current &&
          !active.current &&
          value.status === 'waiting_for_connection'
            ? value
            : undefined;
        if (owner && value.status === 'failed' && value.failure?.code === 'sandbox_limit_reached')
          void refreshSandboxCapacity(client, owner);
        setFailure(undefined);
        retryDelay = 500;
        setConnection(value.status === 'waiting_for_connection' ? value.connection : undefined);
        if (value.status === 'queued' || value.status === 'running') {
          // A slow earlier phase must not add a full second to observing Agent readiness.
          // Count the read itself toward the cadence without overlapping requests.
          // Keep each new phase responsive, then back off if that phase stalls.
          const interval = Date.now() - phaseStartedAt < 10000 ? 250 : 1000;
          const elapsed = Math.max(0, Date.now() - readStartedAt);
          timer = setTimeout(() => void poll(), Math.max(0, interval - elapsed));
        }
      } catch (error: unknown) {
        if (!currentRequest()) return;
        observedWait.current = undefined;
        setFailure(
          lifecycleFailure(error, 'status', current.current?.body.initial_message !== undefined),
        );
        if (!retryLifecycleRead(error, abort.signal)) {
          const keepTimeline =
            error instanceof BusinessReadError &&
            error.status === 503 &&
            error.problem.bodyTimedOut;
          setObservation((previous) =>
            keepTimeline &&
            previous?.generation.client === client &&
            previous.generation.scope === scope &&
            previous.requestKey === requestKey &&
            previous.value.id === receipt.id
              ? { ...previous, generation, kind: 'body-timeout' }
              : undefined,
          );
          setConnection(undefined);
          if (
            boundAgentId !== undefined &&
            error instanceof BusinessReadError &&
            error.problem.shape === 'problem' &&
            error.status === 503 &&
            error.code === 'store_failed' &&
            error.problem.retryable === false
          ) {
            interruption.current = {
              client,
              scope,
              requestKey,
              operationId: receipt.id,
              refusedAt: performance.now(),
              automaticAttempted: interruption.current?.automaticAttempted ?? false,
            };
          } else interruption.current = undefined;
          return;
        }
        if (interruption.current) return;
        timer = setTimeout(() => void poll(), retryDelay);
        retryDelay = Math.min(retryDelay * 2, 5000);
      } finally {
        inFlight = false;
      }
    };
    const retry = () => {
      if (!currentRequest() || inFlight) return;
      observedWait.current = undefined;
      clearTimeout(timer);
      void poll();
    };
    statusRead.current = {
      retry,
      recover(startedAt) {
        // A separate authorized read can reopen observation once. A refusal
        // itself never schedules another lifecycle GET.
        const held = interruption.current;
        if (
          !held ||
          held.automaticAttempted ||
          startedAt <= held.refusedAt ||
          inFlight ||
          !currentRequest()
        )
          return;
        held.automaticAttempted = true;
        retry();
      },
    };
    if (!interruption.current) void poll();
    return () => {
      abort.abort();
      statusRead.current = undefined;
      clearTimeout(timer);
    };
  }, [client, receipt, owner, scope, enabled, generation, boundAgentId]);
  useEffect(() => {
    if (failure && authorizedReadStartedAt !== undefined)
      statusRead.current?.recover(authorizedReadStartedAt);
  }, [authorizedReadStartedAt, failure, enabled]);
  const submit = async (body?: AgentLifecycleCreateInput, draftRevision?: string) => {
    if (
      live.current !== generation ||
      active.current ||
      (retryAt !== undefined && retryAt > Date.now()) ||
      !client.createAgentLifecycle ||
      saved.error
    )
      return;
    if ((body || current.current?.admission === 'unadmitted') && !canSpend()) return;
    // A delayed connection action may only continue the request it was opened for.
    if (body ? current.current : saved.intent?.key !== current.current?.key) return;
    const previous = current.current;
    const intent =
      previous ??
      (body
        ? {
            key: draftRevision ?? crypto.randomUUID(),
            body,
            ...(draftRevision ? { draftRevision } : {}),
          }
        : undefined);
    if (!intent) return;
    const attempted: Intent =
      intent.admission === undefined ? intent : { ...intent, admission: undefined };
    if (!retain(previous, attempted)) return;
    const abort = new AbortController();
    active.current = abort;
    submitVersion.current += 1;
    observedWait.current = undefined;
    setPending(true);
    setFailure(undefined);
    const draftKey = taskDraftStorageKey(owner, workspaceId, sandboxId);
    const requestKey = lifecycleIntentKey(storageScope, attempted);
    try {
      const readCreateAccount = client.readCreateAccount;
      if (readCreateAccount) {
        let accountFailure: CreateAccountFailureKind | undefined;
        try {
          // Hold the owner-scoped records while the account read is in flight.
          holdTaskCreateRecord(draftKey);
          if (previous) holdTaskCreateRecord(requestKey);
          await checkCreateAccount(readCreateAccount, owner, abort.signal);
        } catch (error) {
          accountFailure = error instanceof CreateAccountError ? error.kind : 'account-unconfirmed';
        }
        if (abort.signal.aborted || live.current !== generation) return;
        const currentIntent =
          current.current === attempted && isCurrentLifecycleIntent(storageScope, attempted);
        const failureKind = currentIntent ? accountFailure : 'account-unconfirmed';
        if (failureKind) {
          if (currentIntent) retain(attempted, previous);
          setConnection(undefined);
          setFailure({ kind: failureKind });
          return;
        }
      }
      const result = await client.createAgentLifecycle(attempted.body, {
        idempotencyKey: attempted.key,
        signal: abort.signal,
      });
      if (!abort.signal.aborted) {
        if (intent.receipt && result.id !== intent.receipt.id)
          throw new Error('Agent setup identity changed. Your original request has been saved.');
        setObservation(undefined);
        if (retain(attempted, { ...attempted, receipt: result }) && readCreateAccount) {
          releaseTaskCreateRecord(draftKey);
          releaseTaskCreateRecord(requestKey);
        }
      }
    } catch (error: unknown) {
      if (abort.signal.aborted) return;
      if (error instanceof SandboxFundingError) {
        funding?.reportRefusal(error);
        setFailure({
          kind: 'sandbox-funding-refusal',
          status: error.status,
          action: 'start',
          scope: funding?.scope,
        });
        if (body && !intent.receipt) retain(attempted);
        else if (intent.admission === 'unadmitted') retain(attempted, intent);
      } else if (error instanceof AgentLifecycleCreateError && error.connection) {
        if (attempted.receipt || retain(attempted, { ...attempted, admission: 'unadmitted' }))
          setConnection(error.connection);
      } else {
        setFailure(lifecycleFailure(error, 'submit', intent.body.initial_message !== undefined));
        if (
          error instanceof AgentLifecycleCreateError &&
          ([400, 422].includes(error.status) ||
            (error.status === 429 && error.failure !== undefined)) &&
          !intent.receipt
        )
          retain(attempted);
        if (
          owner &&
          error instanceof AgentLifecycleCreateError &&
          error.status === 429 &&
          error.failure
        )
          void refreshSandboxCapacity(client, owner);
      }
    } finally {
      if (active.current === abort) active.current = undefined;
      if (!abort.signal.aborted) setPending(false);
    }
  };
  const waitingIntent =
    owner &&
    !pending &&
    !failure &&
    !saved.error &&
    saved.intent?.receipt?.id === operation?.id &&
    !saved.intent?.agentId &&
    !operation?.agent_id &&
    operation?.status === 'waiting_for_connection' &&
    operation.connection?.target.type === 'sandbox_profile'
      ? saved.intent
      : undefined;
  const visibleFailure: LifecycleFailure | undefined =
    failure?.kind === 'sandbox-funding-refusal'
      ? {
          kind: 'message',
          message:
            fundingActionMessage(failure, funding?.enabled ? funding.scope : undefined) ??
            'The task could not be started. Your draft is saved.',
        }
      : failure;
  return {
    intent: saved.intent,
    pending,
    failure:
      saved.error === undefined
        ? visibleFailure
        : { kind: 'message' as const, message: saved.error },
    operation,
    timelineOperation:
      operation ??
      (enabled && currentObservation?.generation === generation
        ? currentObservation.value
        : undefined),
    connection,
    setConnection: (value: AgentLifecycleOperationView['connection']) => {
      if (live.current === generation && saved.intent?.key === current.current?.key)
        setConnection(value);
    },
    submit,
    retryStatus: () => {
      statusRead.current?.retry();
    },
    canDiscardWaiting: waitingIntent !== undefined,
    discardWaiting: () => {
      if (
        !owner ||
        !waitingIntent ||
        current.current !== waitingIntent ||
        active.current ||
        observedWait.current !== operation ||
        !retain(waitingIntent, undefined, () =>
          discardSubmittedTaskDraft(
            owner,
            waitingIntent.body,
            waitingIntent.draftRevision,
            'discarded',
          ),
        )
      )
        return false;
      observedWait.current = undefined;
      setObservation(undefined);
      setConnection(undefined);
      return true;
    },
    clear: () => {
      const intent = saved.intent;
      if (!intent) return false;
      const renewDraft =
        owner && operation?.status === 'failed' && operation.id === intent.receipt?.id
          ? () => renewSubmittedTaskDraft(owner, intent.body, intent.draftRevision)
          : undefined;
      if (!retain(intent, undefined, renewDraft)) return false;
      if (
        owner &&
        !hasPendingLifecycleIntent(storageScope) &&
        operation?.status === 'succeeded' &&
        operation.id === intent.receipt?.id &&
        operation.agent_id &&
        (intent.agentId === undefined || intent.agentId === operation.agent_id)
      )
        discardSubmittedTaskDraft(owner, intent.body, intent.draftRevision);
      return true;
    },
    bindAgent: (agentId: string) => {
      const intent = saved.intent;
      if (
        !intent?.receipt ||
        operation?.id !== intent.receipt.id ||
        operation.agent_id !== agentId ||
        (intent.agentId !== undefined && intent.agentId !== agentId)
      )
        return false;
      return retain(intent, { ...intent, agentId });
    },
    abandon: () => {
      if (live.current !== generation) return;
      live.current = undefined;
      active.current?.abort();
    },
    blocked: saved.error !== undefined || coolingDown,
  };
}
