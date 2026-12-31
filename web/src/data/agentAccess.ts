import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { AccessibleAgent, EffectiveAccess } from '@cma/client';
import type { ResourceViewsClient } from '../resources/client';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import { resourceScopeId, useResourceQuery } from './resourceQuery';
import { useEffectiveResourceAccess } from './resourceAccess';
import { readLifecycleHandoff } from '../resources/lifecycleHandoff';
import { beginAgentPointRetry } from './agentPointRetry';
import { queryReadRuntime, readAuthority } from './readRuntime';
import { useQuerySession } from './queryIdentity';
import { takeAgentStartupRead } from './agentStartupReads';

export interface AgentAccessValue {
  readonly detail: AccessibleAgent;
  readonly access?: EffectiveAccess;
}

export function useAgentAccess(
  client: ResourceViewsClient | undefined,
  agentId: string | undefined,
  viewerId?: string,
  context?: object,
  authority?: ReturnType<typeof useEffectiveResourceAccess>,
  visible = true,
) {
  const [known, setKnown] = useState<
    readonly {
      readonly client: ResourceViewsClient;
      readonly agentId: string;
      readonly viewerId?: string;
      readonly context?: object;
      readonly lineage: {
        readonly agentId: string;
        readonly workspaceId: string;
        readonly sandboxId: string;
      };
    }[]
  >([]);
  const matchesView = (value: (typeof known)[number]) =>
    value.client === client && value.viewerId === viewerId && value.context === context;
  const personal = known.find((value) => matchesView(value) && value.agentId === agentId);
  const handoff = readLifecycleHandoff(client, viewerId, agentId);
  const lineage =
    personal?.lineage ??
    (handoff && {
      agentId: handoff.agentId,
      workspaceId: handoff.workspaceId,
      sandboxId: handoff.sandboxId,
    });
  const { signal: session, subject } = useQuerySession();
  const detail = useResourceQuery(client, {
    key: ['agent-detail', agentId ?? null, viewerId ?? null, resourceScopeId(context)],
    standaloneViewer: viewerId,
    resourceClass: authority === undefined ? 'authority' : 'detail',
    read:
      client && agentId !== undefined && visible
        ? async (signal): Promise<AuthorizedValue<AccessibleAgent>> => {
            const detail = await (takeAgentStartupRead(
              session,
              subject,
              signal,
              'agent',
              agentId,
            ) ?? client.agents.readAccessible(agentId, { signal }));
            signal.throwIfAborted();
            if (detail.id !== agentId) throw new Error('Agent access identity changed.');
            return { value: detail };
          }
        : undefined,
  });
  const shared = detail.state.status === 'ready' && detail.state.value.access === 'shared';
  const sharedAuthority = useEffectiveResourceAccess(
    client,
    'agent',
    agentId,
    visible && authority === undefined && shared,
    false,
    viewerId,
  );
  const proof = authority ?? (shared ? sharedAuthority : undefined);
  const reloadDetail = detail.reload;
  const reloadProof = proof?.reload;
  const reloadPoints = useCallback(() => {
    reloadDetail();
    reloadProof?.();
  }, [reloadDetail, reloadProof]);
  const proofValue = proof?.state.status === 'ready' ? proof.state.value : undefined;
  const refreshDetail = detail.refresh;
  const refreshProof = proof?.refresh;
  const refreshFromEvent = useCallback(() => {
    refreshDetail('event');
    refreshProof?.('event');
  }, [refreshDetail, refreshProof]);
  const recheck = detail.recheckContext;
  const retryScope = useMemo(
    () => ({ recheck, agentId, client, context, visible }),
    [recheck, agentId, client, context, visible],
  );
  const pending = useRef<NonNullable<ReturnType<typeof beginAgentPointRetry>>>(undefined);
  const [retryingScope, setRetryingScope] = useState<typeof retryScope>();
  useLayoutEffect(
    () => () => {
      pending.current?.cancel();
      pending.current = undefined;
    },
    [retryScope],
  );
  const retry = () => {
    if (
      !authority ||
      agentId === undefined ||
      !recheck.scope.current(['agent', agentId])?.withdrawn
    ) {
      reloadPoints();
      return;
    }
    if (
      !visible ||
      !recheck.enabled ||
      pending.current ||
      !detail.pointReader ||
      !authority.pointReader
    )
      return;
    const currentAuthority = readAuthority(queryReadRuntime(recheck.client), [
      recheck.viewer,
      recheck.epoch,
      'manager',
      'agent',
      agentId,
      'retry',
    ]);
    const result = beginAgentPointRetry(
      detail.pointReader,
      authority.pointReader,
      recheck.session,
      currentAuthority.canRead,
    );
    if (!result) return;
    pending.current = result;
    setRetryingScope(retryScope);
    void result.settled.then(() => {
      if (pending.current !== result) return;
      pending.current = undefined;
      setRetryingScope(undefined);
    });
  };
  const changedToShared =
    detail.state.status === 'ready' && !shared && proofValue?.shared_by !== undefined;
  useEffect(() => {
    if (changedToShared) refreshDetail('event');
  }, [changedToShared, proofValue?.policy_revision, refreshDetail]);
  const state = changedToShared
    ? { status: 'loading' as const }
    : projectAccess(detail.state, proof?.state);
  const observed = state.status === 'ready' ? state.value.detail : undefined;
  const observedWorkspaceId = observed?.access === undefined ? observed?.workspace.id : undefined;
  const observedSandboxId = observed?.access === undefined ? observed?.sandbox.id : undefined;
  if (
    client &&
    agentId &&
    observedWorkspaceId &&
    observedSandboxId &&
    (personal?.lineage.workspaceId !== observedWorkspaceId ||
      personal.lineage.sandboxId !== observedSandboxId)
  ) {
    const value = {
      client,
      agentId,
      viewerId,
      context,
      lineage: { agentId, workspaceId: observedWorkspaceId, sandboxId: observedSandboxId },
    };
    setKnown((current) =>
      [...current.filter((item) => matchesView(item) && item.agentId !== agentId), value].slice(-6),
    );
  } else if (personal !== undefined && ((state.status === 'error' && !state.transient) || shared)) {
    // A refusal retires the retained classification, including during later retries.
    setKnown(known.filter((item) => item !== personal));
  }
  const personalReady =
    lineage !== undefined &&
    (state.status !== 'error' || state.transient === true) &&
    !shared &&
    !changedToShared;
  return {
    state,
    reload: authority ? refreshFromEvent : reloadPoints,
    retry,
    retrying: retryingScope === retryScope || detail.retrying || (proof?.retrying ?? false),
    personalReady,
    personalLineage: personalReady ? lineage : undefined,
    personalReadOnly:
      personalReady && state.status !== 'ready' && (proof !== undefined || personal !== undefined),
  };
}

function projectAccess(
  detail: AuthorizedRead<AccessibleAgent>,
  authority: AuthorizedRead<EffectiveAccess> | undefined,
): AuthorizedRead<AgentAccessValue> {
  if (detail.status === 'error') return detail;
  if (authority?.status === 'error') return authority;
  if (detail.status !== 'ready' || authority?.status === 'loading') return { status: 'loading' };
  const access = authority?.value;
  if (access && !access.capabilities.includes('view_details'))
    return { status: 'error', message: 'Agent access is unavailable.', httpStatus: 403 };
  const personal = detail.value.access !== 'shared';
  const owner = access?.owner;
  if (personal && owner && (owner.kind !== 'person' || !owner.is_current_person))
    return {
      status: 'error',
      message: 'Agent access changed. Check access again.',
      httpStatus: 403,
    };
  return {
    status: 'ready',
    value: { detail: detail.value, access: !personal ? access : undefined },
  };
}
