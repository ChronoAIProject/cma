export interface AccessScope {
  readonly viewerId: string;
  readonly epoch: number;
  readonly service: string;
  readonly resource: string;
}

interface AccessProof {
  readonly scope?: AccessScope;
  readonly validUntil?: number;
}

export type AccessObservation =
  | ({
      readonly kind: 'granted';
      readonly refreshing?: boolean;
      readonly canAct?: boolean;
    } & AccessProof)
  | ({ readonly kind: 'retired' } & AccessProof)
  | { readonly kind: 'pending' | 'wrong_scope' | 'unsupported' }
  | { readonly kind: 'refused'; readonly status: number }
  | { readonly kind: 'failed'; readonly retryAt?: number; readonly retained?: AccessProof };

interface ScopedObservation {
  readonly scope: AccessScope;
  readonly observation: AccessObservation;
}

export interface AccessRequirement {
  readonly account: AccessObservation;
  readonly viewerId?: string;
  readonly epoch?: number;
  readonly service?: ScopedObservation;
  readonly resource?: ScopedObservation;
  readonly lifecycle?: ScopedObservation;
}

type AccessState =
  | 'checking'
  | 'allowed'
  | 'sign_in_required'
  | 'forbidden'
  | 'wrong_scope'
  | 'unavailable'
  | 'error';

interface AccessGate {
  readonly state: AccessState;
  readonly reason?: 'unsupported' | 'missing' | 'retired';
  readonly canRead: boolean;
  readonly canAct: boolean;
  readonly refreshing: boolean;
  readonly validUntil?: number;
  readonly retryAt?: number;
}

function denied(state: AccessState, metadata: Partial<AccessGate> = {}): AccessGate {
  return { state, canRead: false, canAct: false, refreshing: false, ...metadata };
}

function current(proof: AccessProof, expected: AccessScope | undefined, now: number): boolean {
  if (proof.validUntil !== undefined && !(proof.validUntil > now)) return false;
  if (expected === undefined) return true;
  const scope = proof.scope;
  return (
    scope?.viewerId === expected.viewerId &&
    scope.epoch === expected.epoch &&
    scope.service === expected.service &&
    scope.resource === expected.resource
  );
}

function classify(
  observation: AccessObservation,
  scope: AccessScope | undefined,
  now: number,
): AccessGate {
  switch (observation.kind) {
    case 'pending':
      return denied('checking');
    case 'granted':
      if (!current(observation, scope, now)) return denied('checking');
      return {
        state: 'allowed',
        canRead: true,
        canAct: observation.canAct !== false,
        refreshing: observation.refreshing === true,
        validUntil: observation.validUntil,
      };
    case 'retired':
      return current(observation, scope, now)
        ? denied('unavailable', {
            reason: 'retired',
            canRead: true,
            validUntil: observation.validUntil,
          })
        : denied('checking');
    case 'wrong_scope':
      return denied('wrong_scope');
    case 'unsupported':
      return denied('unavailable', { reason: 'unsupported' });
    case 'refused':
      if (observation.status === 401) return denied('sign_in_required');
      if (observation.status === 403) return denied('forbidden');
      if ([404, 410].includes(observation.status))
        return denied('unavailable', { reason: 'missing' });
      return denied('error');
    case 'failed': {
      const retained = observation.retained;
      return denied('error', {
        retryAt: observation.retryAt,
        canRead: retained?.validUntil !== undefined && current(retained, scope, now),
        validUntil: retained?.validUntil,
      });
    }
  }
}

export function evaluateAccessGate(requirement: AccessRequirement, now = 0): AccessGate {
  let gate = classify(requirement.account, undefined, now);
  if (!gate.canRead) return gate;
  for (const proof of [requirement.service, requirement.resource, requirement.lifecycle]) {
    if (proof === undefined) continue;
    if (
      (requirement.viewerId !== undefined && proof.scope.viewerId !== requirement.viewerId) ||
      (requirement.epoch !== undefined && proof.scope.epoch !== requirement.epoch)
    )
      return denied('checking');
    const next = classify(proof.observation, proof.scope, now);
    if (!next.canRead) return next;
    const validUntil = Math.min(gate.validUntil ?? Infinity, next.validUntil ?? Infinity);
    const allowed = gate.state === 'allowed' ? next : gate;
    gate = {
      ...allowed,
      canAct: gate.canAct && next.canAct,
      refreshing: gate.refreshing || next.refreshing,
      validUntil: Number.isFinite(validUntil) ? validUntil : undefined,
    };
  }
  return gate;
}
