import { describe, expect, it } from 'vitest';
import { evaluateAccessGate, type AccessObservation } from './accessGate';

const scope = { viewerId: 'viewer', epoch: 7, service: 'agent-manager', resource: 'agent/fixture' };
const account = { kind: 'granted' } as const;
const grant = { kind: 'granted', scope, validUntil: 200 } as const;

function evaluate(observation: AccessObservation, now = 100) {
  return evaluateAccessGate({ account, resource: { scope, observation } }, now);
}

describe('access gate', () => {
  it.each([
    [{ kind: 'pending' }, 'checking'],
    [grant, 'allowed'],
    [{ kind: 'refused', status: 401 }, 'sign_in_required'],
    [{ kind: 'refused', status: 403 }, 'forbidden'],
    [{ kind: 'wrong_scope' }, 'wrong_scope'],
    [{ kind: 'refused', status: 404 }, 'unavailable'],
    [{ kind: 'failed', retryAt: 250 }, 'error'],
  ] as const)('projects %j as %s', (observation, state) => {
    expect(evaluate(observation)).toMatchObject({
      state,
      canRead: state === 'allowed',
      canAct: state === 'allowed',
    });
  });

  it('withdraws expired and previous-viewer or previous-epoch proof', () => {
    expect(evaluate(grant, 200)).toMatchObject({ state: 'checking', canRead: false });
    for (const oldScope of [
      { ...scope, viewerId: 'previous' },
      { ...scope, epoch: 6 },
    ]) {
      expect(evaluate({ ...grant, scope: oldScope })).toMatchObject({
        state: 'checking',
        canRead: false,
        canAct: false,
      });
    }
  });

  it('retains current proof across refresh and fences commands during a failed refresh', () => {
    expect(evaluate({ ...grant, refreshing: true })).toMatchObject({
      state: 'allowed',
      refreshing: true,
      validUntil: 200,
      canAct: true,
    });
    const failed = { kind: 'failed', retained: grant, retryAt: 250 } as const;
    expect(evaluate(failed)).toMatchObject({
      state: 'error',
      validUntil: 200,
      canRead: true,
      canAct: false,
      retryAt: 250,
    });
    expect(evaluate(failed, 200)).toMatchObject({ state: 'error', canRead: false });
  });

  it('requires account, service and resource proof before exposing retained history', () => {
    const retirement = { ...grant, kind: 'retired' } as const;
    expect(evaluate(retirement)).toMatchObject({
      state: 'unavailable',
      reason: 'retired',
      canRead: true,
      canAct: false,
    });
    for (const requirement of [
      { account: { kind: 'refused', status: 401 } as const },
      { account, service: { scope, observation: { kind: 'pending' } as const } },
    ]) {
      expect(
        evaluateAccessGate({ ...requirement, lifecycle: { scope, observation: retirement } }, 100),
      ).toMatchObject({ canRead: false, canAct: false });
    }
  });
});
