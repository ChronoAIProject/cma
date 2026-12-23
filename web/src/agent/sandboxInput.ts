import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError, TimeoutError, raceWithAbortSignal } from '@cma/client';
import { useReadLease } from '../data/authorizedObservation';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import {
  currentSandboxReadVersion,
  sandboxLifecycleRead,
  sandboxLifecycleSample,
} from '../data/resourceAccess';
import { lifecycleReadRetryMs } from '../data/readPolicy';
import {
  useScheduledRead,
  type ReadDescriptor,
  type ReadObservation,
  type ReadResult,
} from '../data/readScheduler';
import { usePageFocused } from '../data/pageFocus';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail, SandboxDetail } from '../api/types';
import {
  sandboxCheckpointCaptureHeld,
  sandboxLifecycleLabel,
  sandboxUnavailableNotice,
} from '../sandbox/lifecycle';
import { bootstrapInputAllowed, revivalInputAllowed } from './bootstrap';
import { createPausedSendObservation, type PausedSendDispatch } from './pausedSendObservation';

const timeoutMs = 10_000;
export const sandboxCheckingNotice = 'Checking Sandbox status.';
type StaleReason = 'revalidating' | 'unavailable';
interface SandboxReadValue {
  readonly sandbox: SandboxDetail;
  readonly bootstrapAllowed: boolean;
  readonly revivalAllowed: boolean;
}

export interface SandboxInputAvailability {
  readonly allowed: boolean;
  readonly notice?: string;
  readonly onPausedDispatch?: PausedSendDispatch;
}

export type SandboxResourceAvailability =
  | { readonly state: 'live'; readonly runtimeVersion: string }
  | { readonly state: 'checking' | 'paused' | 'inactive' | 'unavailable'; readonly notice: string };

interface SandboxAvailability {
  readonly inputAvailability: SandboxInputAvailability;
  readonly resourceAvailability: SandboxResourceAvailability;
  readonly requireInputProof: boolean;
  readonly verifyInput: (signal: AbortSignal) => Promise<SandboxInputAvailability>;
  readonly observeTerminal: ReturnType<typeof createPausedSendObservation>['observeTerminal'];
  readonly refreshParent: () => void;
  readonly progressObservation?: {
    readonly sandbox: SandboxDetail;
    readonly stale: boolean;
    readonly observedAt?: string;
  };
}

type LifecycleScope = {
  readonly client: CmaWebClient;
  readonly agentId: string;
  readonly sandboxId: string;
  readonly owner?: string;
  readonly bootstrap?: AgentDetail['bootstrap'];
  readonly queueWhileReviving: boolean;
};

async function readLifecycle(scope: LifecycleScope, lifetime: AbortSignal) {
  const { client, agentId, sandboxId, owner, bootstrap, queueWhileReviving } = scope;
  const timeout = new AbortController();
  const timer = setTimeout(() => timeout.abort(new TimeoutError(timeoutMs)), timeoutMs);
  const signal = AbortSignal.any([lifetime, timeout.signal]);
  try {
    const [sandbox, agent] = await raceWithAbortSignal(signal, async () => {
      const parent = client.readSandbox(sandboxId, { signal });
      return Promise.all([
        parent,
        bootstrap
          ? client.readAgent(agentId, { signal })
          : parent.then((value) => {
              signal.throwIfAborted();
              return queueWhileReviving &&
                owner !== undefined &&
                value.owner === owner &&
                value.status === 'reviving' &&
                value.lifecycle?.operation?.opKind === 'revive_sandbox' &&
                value.lifecycle.operation.phase === 'executing'
                ? client.readAgent(agentId, { signal })
                : undefined;
            }),
      ]);
    });
    if (sandbox.id !== sandboxId)
      throw new ApiError(409, 'Sandbox identity did not match the Agent.');
    if (
      agent &&
      (agent.id !== agentId ||
        agent.sandbox.id !== sandboxId ||
        (bootstrap && agent.workspace.id !== bootstrap.workspaceId))
    )
      throw new ApiError(409, 'Agent identity did not match its parent Sandbox.');
    return {
      sandbox,
      bootstrapAllowed:
        !!agent &&
        !!bootstrap &&
        bootstrap.sandboxId === sandboxId &&
        bootstrapInputAllowed(agent, sandbox, owner, bootstrap.operationId),
      revivalAllowed: queueWhileReviving && !!agent && revivalInputAllowed(agent, sandbox, owner),
    };
  } catch (error) {
    if (!lifetime.aborted && timeout.signal.aborted) throw timeout.signal.reason;
    throw error;
  } finally {
    clearTimeout(timer);
    if (!signal.aborted) timeout.abort();
  }
}

export function useSandboxInput(
  client: CmaWebClient,
  agentId: string | undefined,
  sandboxId: string | undefined,
  queueWhileStarting = false,
  bootstrap?: AgentDetail['bootstrap'],
  owner?: string,
  queueWhileReviving = false,
  reportedSandboxStatus?: SandboxDetail['status'],
): SandboxAvailability {
  const authority = useResourceAuthority();
  const focused = usePageFocused();
  const operationId = queueWhileStarting ? bootstrap?.operationId : undefined;
  const workspaceId = queueWhileStarting ? bootstrap?.workspaceId : undefined;
  const bootstrapSandboxId = queueWhileStarting ? bootstrap?.sandboxId : undefined;
  const scope =
    agentId !== undefined && sandboxId !== undefined
      ? {
          client,
          agentId,
          sandboxId,
          owner,
          queueWhileReviving,
          bootstrap:
            operationId !== undefined &&
            workspaceId !== undefined &&
            bootstrapSandboxId !== undefined
              ? { operationId, workspaceId, sandboxId: bootstrapSandboxId }
              : undefined,
        }
      : undefined;
  const enabled = scope !== undefined && authority.enabled;
  const viewer = authority.subject ?? owner;
  const attempt = useMemo(
    () =>
      createPausedSendObservation({
        client,
        agentId,
        sandboxId,
        owner,
        epoch: authority.epoch,
        subject: authority.subject,
      }),
    [client, agentId, sandboxId, owner, authority.epoch, authority.subject],
  );
  useLayoutEffect(() => attempt.activate(), [attempt]);
  const reportedActive = reportedSandboxStatus === undefined || reportedSandboxStatus === 'active';
  const statusScope = useMemo(
    () => ({ scope: attempt.scope, session: authority.session, enabled, reportedActive }),
    [attempt.scope, authority.session, enabled, reportedActive],
  );
  const committedStatusScope = useRef<typeof statusScope>(undefined);
  useLayoutEffect(() => {
    committedStatusScope.current = statusScope;
    return () => {
      committedStatusScope.current = undefined;
    };
  }, [statusScope]);
  const [statusBaseline, setStatusBaseline] = useState<{
    scope: typeof statusScope;
    after: number;
    opening: 'pending' | 'closed' | { readonly readVersion: number };
  }>(() => ({ scope: statusScope, after: currentSandboxReadVersion(), opening: 'pending' }));
  if (statusBaseline.scope !== statusScope)
    setStatusBaseline({
      scope: statusScope,
      after: currentSandboxReadVersion(),
      opening:
        !statusBaseline.scope.enabled && statusBaseline.opening === 'pending'
          ? 'pending'
          : 'closed',
    });

  const parent = useScheduledRead({
    ...sandboxLifecycleRead({
      client,
      sandboxId: sandboxId ?? '',
      viewer: viewer ?? null,
      epoch: authority.epoch,
      enabled: enabled && scope?.bootstrap === undefined,
    }),
    activity: queueWhileStarting ? 'pending' : 'idle',
    pendingActivity: attempt.activity,
  });
  useLayoutEffect(() => {
    const observation = parent.observation;
    if (observation.kind === 'ready' && !observation.refreshing)
      attempt.observe(observation.result);
  }, [attempt, parent.observation]);
  const sandbox = parent.observation.kind === 'ready' ? parent.observation.result.value : undefined;
  const needsScopedProof =
    scope?.bootstrap !== undefined ||
    (scope?.queueWhileReviving === true && sandbox?.status === 'reviving');

  const descriptor: ReadDescriptor<SandboxReadValue> = {
    identity: [
      authority.subject ?? owner ?? null,
      authority.epoch,
      'manager',
      'sandbox',
      sandboxId ?? '',
      'lifecycle',
      resourceScopeId(client),
      agentId ?? '',
      operationId ?? null,
      workspaceId ?? null,
      bootstrapSandboxId ?? null,
      queueWhileReviving,
      owner ?? null,
    ],
    resourceClass: 'lifecycle',
    activity: 'idle',
    enabled: enabled && needsScopedProof,
    pendingActivity: attempt.activity,
    read: async (signal, _publish, previous) => {
      if (!scope) throw new DOMException('Read unavailable.', 'AbortError');
      const value = await readLifecycle(scope, signal);
      signal.throwIfAborted();
      const { sandbox } = value;
      if (previous && sandbox.revision < previous.value.sandbox.revision)
        throw new Error('Sandbox lifecycle revision moved backwards.');
      const sample = sandboxLifecycleSample(sandbox);
      return {
        value,
        ...sample,
        refreshAt:
          value.bootstrapAllowed && sample.activity === 'pending'
            ? Date.now() + 1500
            : sample.refreshAt,
      };
    },
  };
  const proof = useScheduledRead(descriptor);
  const observation = needsScopedProof ? proof.observation : parent.observation;
  const scoped = retainedSample(proof.observation);
  const ordinary = retainedSample(parent.observation);
  const sample = needsScopedProof ? scoped : ordinary;
  const value = needsScopedProof ? scoped?.value : ordinary && inputValue(ordinary.value);
  const readVersion = ordinary?.readVersion ?? 0;
  const sameReadSession = ordinary?.readSession === authority.session;
  if (
    statusBaseline.scope === statusScope &&
    statusBaseline.opening === 'pending' &&
    parent.observation.kind === 'ready' &&
    sameReadSession &&
    readVersion > 0
  ) {
    // Navigation can supply the first successful read while the task is still opening.
    setStatusBaseline({ ...statusBaseline, opening: { readVersion } });
  }
  const keepingActiveStatus =
    !needsScopedProof &&
    observation.kind === 'error' &&
    observation.firstFailureWithinLease === true &&
    statusBaseline.scope === statusScope &&
    (readVersion > statusBaseline.after ||
      (typeof statusBaseline.opening === 'object' &&
        readVersion === statusBaseline.opening.readVersion)) &&
    sameReadSession &&
    ordinary?.expectedRevision === undefined &&
    ordinary?.value.status === 'active' &&
    (owner === undefined || owner === viewer) &&
    (viewer === undefined || ordinary.value.owner === viewer) &&
    ordinary.activity === undefined &&
    ordinary.refreshAt === undefined &&
    reportedActive;
  const expiresAt = sample?.expiresAt;
  const overdue = !useReadLease(
    undefined,
    keepingActiveStatus && expiresAt !== undefined ? expiresAt + lifecycleReadRetryMs : expiresAt,
  );
  const stale = overdue || (observation.kind === 'error' && !keepingActiveStatus);
  const revalidating = overdue && focused && observation.kind === 'ready';
  const staleReason = revalidating ? 'revalidating' : stale ? 'unavailable' : undefined;
  const grace = keepingActiveStatus && !overdue && ordinary ? ordinary.value : undefined;

  return {
    inputAvailability: inputAvailabilityFor(value, staleReason, queueWhileStarting),
    resourceAvailability: resourceAvailabilityFor(value, staleReason),
    requireInputProof: grace !== undefined,
    observeTerminal: attempt.observeTerminal,
    refreshParent: () => parent.refresh('event'),
    verifyInput: async (signal) => {
      // The display observation can be a minute old. Admission always needs fresh proof.
      if (grace) {
        const after = currentSandboxReadVersion();
        const unavailable = inputAvailabilityFor(undefined, 'unavailable', queueWhileStarting);
        const check = ({ value, expectedRevision, readSession }: ReadResult<SandboxDetail>) => {
          signal.throwIfAborted();
          if (
            committedStatusScope.current !== statusScope ||
            readSession !== authority.session ||
            readSession?.aborted ||
            expectedRevision !== undefined ||
            value.status !== 'active' ||
            value.id !== grace.id ||
            value.owner !== grace.owner ||
            value.runtimeVersion !== grace.runtimeVersion
          )
            return unavailable;
          return inputAvailabilityFor(inputValue(value), undefined, queueWhileStarting);
        };
        const first = await parent.readFresh(signal);
        const availability = check(first);
        if (!availability.allowed || (first.readVersion ?? 0) > after) return availability;
        // readFresh can join the retry that was already in flight when Send was pressed.
        const next = await parent.readFresh(signal);
        return (next.readVersion ?? 0) > after ? check(next) : unavailable;
      }
      const value = needsScopedProof
        ? (await proof.readFresh(signal)).value
        : inputValue((await parent.readFresh(signal)).value);
      const result = inputAvailabilityFor(value, undefined, queueWhileStarting);
      return result.allowed && value.sandbox.status === 'paused'
        ? {
            ...result,
            onPausedDispatch: () => attempt.dispatch(() => parent.refresh('event')),
          }
        : result;
    },
    progressObservation: value && {
      sandbox: value.sandbox,
      stale,
      observedAt:
        sample?.observedAt === undefined ? undefined : new Date(sample.observedAt).toISOString(),
    },
  };
}

function inputValue(sandbox: SandboxDetail): SandboxReadValue {
  return { sandbox, bootstrapAllowed: false, revivalAllowed: false };
}

function retainedSample<T>(observation: ReadObservation<T>): ReadResult<T> | undefined {
  if (observation.kind === 'ready') return observation.result;
  if (observation.kind === 'error') return observation.retained;
}

function resourceAvailabilityFor(
  value: SandboxReadValue | undefined,
  staleReason: StaleReason | undefined,
): SandboxResourceAvailability {
  if (staleReason === 'revalidating')
    return { state: 'checking', notice: 'Checking Sandbox resources.' };
  if (staleReason === 'unavailable' || (value && value.sandbox.lifecycle === undefined))
    return {
      state: 'unavailable',
      notice: 'We couldn’t check the Sandbox. Refresh before opening Computer.',
    };
  if (!value) return { state: 'checking', notice: 'Checking Sandbox resources.' };
  if (value.sandbox.lifecycle?.operation !== undefined)
    return {
      state: 'inactive',
      notice:
        sandboxUnavailableNotice(value.sandbox) ??
        'The Sandbox is updating. Wait for it to finish before opening Computer.',
    };
  if (value.sandbox.status === 'paused')
    return {
      state: 'paused',
      notice: 'Sandbox paused. Your work is preserved. Resume the Sandbox to use live Computer.',
    };
  if (value.sandbox.status !== 'active' || !value.sandbox.runtimeVersion?.trim())
    return {
      state: 'inactive',
      notice:
        sandboxUnavailableNotice(value.sandbox) ??
        'Live resources are unavailable while the Sandbox runtime is inactive.',
    };
  return { state: 'live', runtimeVersion: value.sandbox.runtimeVersion };
}

function inputAvailabilityFor(
  value: SandboxReadValue | undefined,
  staleReason: StaleReason | undefined,
  queueWhileStarting: boolean,
): SandboxInputAvailability {
  if (staleReason === 'unavailable')
    return { allowed: false, notice: 'Sandbox status is unavailable. Reconnecting.' };
  if (!value || staleReason === 'revalidating')
    return { allowed: false, notice: sandboxCheckingNotice };
  const { sandbox } = value;
  if (sandbox.lifecycle === undefined)
    return { allowed: false, notice: 'Message availability is not reported.' };
  if (sandbox.status === 'failed' || sandbox.status === 'retired')
    return { allowed: false, notice: 'This Sandbox is unavailable. Messages cannot be sent.' };
  if (sandboxCheckpointCaptureHeld(sandbox))
    return {
      allowed: false,
      notice: 'Progress is being saved. Messages will be available when saving finishes.',
    };
  if (queueWhileStarting && value.bootstrapAllowed) return { allowed: true };
  if (value.revivalAllowed) return { allowed: true };
  if (
    sandbox.lifecycle.operation !== undefined ||
    (sandbox.status !== 'active' && (queueWhileStarting || sandbox.status !== 'paused'))
  )
    return {
      allowed: false,
      notice: `${sandboxLifecycleLabel(sandbox)}. Messages cannot be sent while the Sandbox is changing state.`,
    };
  const eligibility =
    sandbox.status === 'paused' ? sandbox.lifecycle.revive : sandbox.lifecycle.pause;
  if (!eligibility.allowed) {
    if (eligibility.reason === 'work_in_progress' && !queueWhileStarting)
      return {
        allowed: false,
        notice: 'Sandbox work is in progress. Messages will be available when it finishes.',
      };
    if (sandbox.status === 'paused')
      return {
        allowed: false,
        notice: 'This Sandbox cannot resume yet. Messages are unavailable.',
      };
  }
  return { allowed: true };
}

export function accessCheckedInputAvailability(
  value: SandboxInputAvailability,
  suspended: boolean,
): SandboxInputAvailability {
  return suspended
    ? {
        allowed: false,
        notice:
          'Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.',
      }
    : value;
}
