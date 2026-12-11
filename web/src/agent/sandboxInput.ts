import { ApiError, TimeoutError, raceWithAbortSignal } from '@cma/client';
import { useEffect, useMemo, useState } from 'react';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { sandboxLifecycleRead, sandboxLifecycleSample } from '../data/resourceAccess';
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

const timeoutMs = 10_000;
const monotonicNow = () => performance.now();
type StaleReason = 'revalidating' | 'unavailable';
interface SandboxReadValue {
  readonly sandbox: SandboxDetail;
  readonly bootstrapAllowed: boolean;
  readonly revivalAllowed: boolean;
}

export interface SandboxInputAvailability {
  readonly allowed: boolean;
  readonly notice?: string;
}

export type SandboxResourceAvailability =
  | { readonly state: 'live'; readonly runtimeVersion: string }
  | { readonly state: 'checking' | 'paused' | 'inactive' | 'unavailable'; readonly notice: string };

interface SandboxAvailability {
  readonly inputAvailability: SandboxInputAvailability;
  readonly resourceAvailability: SandboxResourceAvailability;
  readonly verifyInput: (signal: AbortSignal) => Promise<SandboxInputAvailability>;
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
): SandboxAvailability {
  const authority = useResourceAuthority();
  const focused = usePageFocused();
  const operationId = queueWhileStarting ? bootstrap?.operationId : undefined;
  const workspaceId = queueWhileStarting ? bootstrap?.workspaceId : undefined;
  const bootstrapSandboxId = queueWhileStarting ? bootstrap?.sandboxId : undefined;
  const scope = useMemo<LifecycleScope | undefined>(
    () =>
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
        : undefined,
    [
      agentId,
      sandboxId,
      client,
      owner,
      queueWhileReviving,
      operationId,
      workspaceId,
      bootstrapSandboxId,
    ],
  );
  const enabled = scope !== undefined && authority.enabled && !authority.session?.aborted;

  const parent = useScheduledRead({
    ...sandboxLifecycleRead({
      client,
      sandboxId: sandboxId ?? '',
      viewer: authority.subject ?? owner ?? null,
      epoch: authority.epoch,
      enabled: enabled && scope?.bootstrap === undefined,
    }),
    activity: queueWhileStarting ? 'pending' : 'idle',
  });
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
  const parentObservation = useMemo(
    () => inputObservation(parent.observation),
    [parent.observation],
  );
  const observation = needsScopedProof ? proof.observation : parentObservation;
  const sample =
    observation.kind === 'ready'
      ? observation.result
      : observation.kind === 'error'
        ? observation.retained
        : undefined;
  const value = sample?.value;
  const [expired, setExpired] = useState<ReadResult<SandboxReadValue>>();
  useEffect(() => {
    if (!sample || sample.expiresAt === undefined) return;
    const remaining = (sample.expiresAt ?? Infinity) - performance.now();
    const timer = setTimeout(() => setExpired(sample), Math.max(0, remaining));
    return () => clearTimeout(timer);
  }, [sample, focused]);
  const overdue =
    sample !== undefined &&
    (expired === sample || (sample.expiresAt ?? Infinity) <= monotonicNow());
  const stale = overdue || observation.kind === 'error';
  const staleReason =
    overdue && focused && observation.kind === 'ready' ? 'revalidating' : 'unavailable';

  return {
    inputAvailability: inputAvailabilityFor(value, stale, staleReason, queueWhileStarting),
    resourceAvailability: resourceAvailabilityFor(value, stale, staleReason),
    verifyInput: async (signal) => {
      // The display observation can be a minute old. Admission always needs fresh proof.
      const value = needsScopedProof
        ? (await proof.readFresh(signal)).value
        : inputValue((await parent.readFresh(signal)).value);
      return inputAvailabilityFor(value, false, undefined, queueWhileStarting);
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

function inputObservation(
  observation: ReadObservation<SandboxDetail>,
): ReadObservation<SandboxReadValue> {
  if (observation.kind === 'ready') {
    const { result } = observation;
    return { ...observation, result: { ...result, value: inputValue(result.value) } };
  }
  if (observation.kind === 'error') {
    const { retained } = observation;
    return {
      ...observation,
      retained: retained && { ...retained, value: inputValue(retained.value) },
    };
  }
  return observation;
}

function resourceAvailabilityFor(
  value: SandboxReadValue | undefined,
  stale: boolean,
  staleReason: StaleReason | undefined,
): SandboxResourceAvailability {
  if (staleReason === 'revalidating')
    return { state: 'checking', notice: 'Checking Sandbox resources.' };
  if (stale || (value && value.sandbox.lifecycle === undefined))
    return {
      state: 'unavailable',
      notice: 'Sandbox status is unavailable. Live resources are held.',
    };
  if (!value) return { state: 'checking', notice: 'Checking Sandbox resources.' };
  if (value.sandbox.lifecycle?.operation !== undefined)
    return {
      state: 'inactive',
      notice:
        sandboxUnavailableNotice(value.sandbox) ??
        'Sandbox state is changing. Live resources are held.',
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
  stale: boolean,
  staleReason: StaleReason | undefined,
  queueWhileStarting: boolean,
): SandboxInputAvailability {
  if (stale)
    return {
      allowed: false,
      notice:
        staleReason === 'revalidating'
          ? 'Checking Sandbox status.'
          : 'Sandbox status is unavailable. Reconnecting.',
    };
  if (!value) return { allowed: false, notice: 'Checking Sandbox status.' };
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
