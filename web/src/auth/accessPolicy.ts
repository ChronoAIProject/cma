import { evaluateAccessGate, type AccessObservation } from './accessGate';
import type { AuthState, Capability, User } from './types';
import type { TreePermissions } from '../shell/Tree';
import type { AuthorizedRead } from '../data/authorizedTypes';

export function readAccessObservation(
  state: AuthorizedRead<unknown>,
  refreshing = false,
): AccessObservation {
  switch (state.status) {
    case 'loading':
      return { kind: 'pending' };
    case 'error':
      return state.httpStatus !== undefined && [401, 403, 404, 410].includes(state.httpStatus)
        ? { kind: 'refused', status: state.httpStatus }
        : { kind: 'failed', retryAt: state.retryAt };
    case 'ready':
      if (state.refreshError !== undefined)
        return {
          kind: 'failed',
          retryAt: state.retryAt,
          retained: { validUntil: state.retainedUntil },
        };
      return { kind: 'granted', canAct: state.stale !== true, refreshing };
  }
}

export function observedAccess(state: AuthorizedRead<unknown>, refreshing = false) {
  return evaluateAccessGate({ account: readAccessObservation(state, refreshing) }, Date.now());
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
  return evaluateAccessGate({
    account: accountAccess({ status: 'authenticated', user }, capability),
  }).canAct;
}

const creationGuidance = {
  checking: 'Checking your access.',
  allowed: undefined,
  sign_in_required: 'Sign in again to create an Agent.',
  forbidden: 'You don’t have access to this view.',
  wrong_scope: 'Switch to Personal to create an Agent.',
  unavailable: 'Agent creation is unavailable in this view.',
  error: 'CMA could not verify your access.',
} satisfies Record<ReturnType<typeof evaluateAccessGate>['state'], string | undefined>;

export function managerAccess(
  user: User,
  {
    epoch,
    navigationScope,
    scopeAccess,
    accessUncertain,
  }: {
    readonly epoch: number;
    readonly navigationScope: string;
    readonly scopeAccess: AccessObservation;
    readonly accessUncertain: boolean;
  },
  creationAvailable: boolean,
) {
  const account = { status: 'authenticated', user } as const;
  const useSandbox = accountAccess(account, 'use_own_sandboxes', accessUncertain);
  const canUse = evaluateAccessGate({ account: useSandbox }).canAct;
  const canStartNewAgent = !user.visitor && useSandbox.kind === 'granted' && creationAvailable;
  const scope = { viewerId: user.id, epoch, service: 'agent-manager', resource: 'creation' };
  let observation = scopeAccess;
  if (scopeAccess.kind === 'granted') {
    if (accessUncertain || scopeAccess.canAct === false) observation = { kind: 'pending' };
    else if (navigationScope !== '') observation = { kind: 'wrong_scope' };
    else observation = { ...scopeAccess, scope };
  }
  const gate = evaluateAccessGate({ account: useSandbox, resource: { scope, observation } });
  const canCreate = canStartNewAgent && canUse;
  const canCreateInScope = canStartNewAgent && gate.canAct;
  const permissions: TreePermissions = {
    createAgent: canCreate,
    createWorkspace: canCreate,
    pauseSandbox: canUse,
    removeWorkspace: canUse,
    stopAgent: canUse,
    deleteAgent: canUse,
    exportHistory: canUse,
    deleteSandbox: evaluateAccessGate({
      account: accountAccess(account, 'delete_own_sandbox', accessUncertain),
    }).canAct,
  };
  return {
    canStartNewAgent,
    canCreateInScope,
    newAgentUnavailable: creationGuidance[gate.state],
    newAgentRefusal:
      gate.state === 'forbidden' || gate.state === 'unavailable'
        ? creationGuidance.unavailable
        : undefined,
    checkingCreationAccess: gate.state === 'checking',
    permissions,
  };
}
