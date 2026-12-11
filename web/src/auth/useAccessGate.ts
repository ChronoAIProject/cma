import { useCallback, useContext, useSyncExternalStore } from 'react';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { useAuth } from './context';
import { evaluateAccessGate, type AccessObservation, type AccessRequirement } from './accessGate';
import { accountAccess } from './accessPolicy';
import type { Capability } from './types';

export function useAccessGate(
  requirement: Omit<AccessRequirement, 'account' | 'viewerId' | 'epoch'> & {
    readonly capability?: Capability;
  } = {},
) {
  const { state, outage } = useAuth();
  const epoch = useContext(QueryAuthorityEpoch);
  const { capability, ...otherAuthorities } = requirement;
  const account = accountAccess(state, capability, outage !== undefined);
  const { service, resource, lifecycle } = otherAuthorities;
  const deadline = Math.min(
    proofDeadline(account),
    proofDeadline(service?.observation),
    proofDeadline(resource?.observation),
    proofDeadline(lifecycle?.observation),
  );
  const getSnapshot = useCallback(() => Date.now() >= deadline, [deadline]);
  const subscribe = useCallback(
    (expired: () => void) => {
      if (!Number.isFinite(deadline)) return () => {};
      const timer = setTimeout(expired, Math.max(0, deadline - Date.now()));
      return () => clearTimeout(timer);
    },
    [deadline],
  );
  const expired = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  return evaluateAccessGate(
    {
      account,
      ...otherAuthorities,
      viewerId: state.status === 'authenticated' ? state.user.id : undefined,
      epoch,
    },
    expired ? deadline : 0,
  );
}

function proofDeadline(observation?: AccessObservation): number {
  if (observation?.kind === 'failed') return observation.retained?.validUntil ?? Infinity;
  if (observation?.kind === 'granted' || observation?.kind === 'retired')
    return observation.validUntil ?? Infinity;
  return Infinity;
}
