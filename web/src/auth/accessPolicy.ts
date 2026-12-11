import { evaluateAccessGate, type AccessObservation } from './accessGate';
import type { AuthState, Capability, User } from './types';
import type { TreePermissions } from '../shell/Tree';
import type { AuthorizedRead } from '../data/authorizedTypes';

export function observedAccess(state: AuthorizedRead<unknown>, refreshing = false) {
  let observation: AccessObservation;
  switch (state.status) {
    case 'loading':
      observation = { kind: 'pending' };
      break;
    case 'error':
      observation =
        state.httpStatus === undefined
          ? { kind: 'failed', retryAt: state.retryAt }
          : { kind: 'refused', status: state.httpStatus };
      break;
    case 'ready':
      // The authorized query only publishes retained data within its proof deadline.
      observation = { kind: 'granted', canAct: state.stale !== true, refreshing };
      break;
  }
  return evaluateAccessGate({ account: observation }, Date.now());
}

export function accountAccess(
  account: AuthState,
  capability?: Capability,
  failedRefresh = false,
): AccessObservation {
  switch (account.status) {
    case 'checking':
      return { kind: 'pending' };
    case 'anonymous':
      return { kind: 'refused', status: 401 };
    case 'error':
      return { kind: 'failed' };
    case 'authenticated':
      if (capability !== undefined && !account.user.capabilities.includes(capability))
        return { kind: 'refused', status: 403 };
      return { kind: 'granted', canAct: !failedRefresh };
  }
}

export function accountCan(user: User, capability: Capability): boolean {
  return evaluateAccessGate(
    { account: accountAccess({ status: 'authenticated', user }, capability) },
    Date.now(),
  ).canAct;
}

export function managerAccess(
  user: User,
  {
    epoch,
    navigationScope,
    scopeReady,
    accessUncertain,
  }: {
    readonly epoch: number;
    readonly navigationScope: string;
    readonly scopeReady: boolean;
    readonly accessUncertain: boolean;
  },
  creationAvailable: boolean,
) {
  const now = Date.now();
  const account = { status: 'authenticated', user } as const;
  const useSandbox = accountAccess(account, 'use_own_sandboxes', accessUncertain);
  const canUse = evaluateAccessGate({ account: useSandbox }, now).canAct;
  const canStartNewAgent = !user.visitor && useSandbox.kind === 'granted' && creationAvailable;
  const scope = { viewerId: user.id, epoch, service: 'agent-manager', resource: 'creation' };
  const observation =
    !scopeReady || accessUncertain
      ? ({ kind: 'pending' } as const)
      : navigationScope !== ''
        ? ({ kind: 'wrong_scope' } as const)
        : ({ kind: 'granted', scope } as const);
  const gate = evaluateAccessGate({ account: useSandbox, resource: { scope, observation } }, now);
  const canCreate = canStartNewAgent && canUse;
  const canCreateInScope = canStartNewAgent && gate.canAct;
  const newAgentUnavailable =
    gate.state === 'wrong_scope'
      ? 'Switch to Personal to create an Agent.'
      : !canCreateInScope
        ? 'Checking your access.'
        : undefined;
  const permissions: TreePermissions = {
    createAgent: canCreate,
    createWorkspace: canCreate,
    pauseSandbox: canUse,
    removeWorkspace: canUse,
    stopAgent: canUse,
    deleteAgent: canUse,
    exportHistory: canUse,
    deleteSandbox: evaluateAccessGate(
      {
        account: accountAccess(account, 'delete_own_sandbox', accessUncertain),
      },
      now,
    ).canAct,
  };
  return {
    canStartNewAgent,
    canCreateInScope,
    newAgentUnavailable,
    checkingCreationAccess: gate.state === 'checking',
    permissions,
  };
}
