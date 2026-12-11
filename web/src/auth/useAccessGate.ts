import { useAuth } from './context';
import { evaluateAccessGate, type AccessRequirement } from './accessGate';
import { accountAccess } from './accessPolicy';
import type { Capability } from './types';

export function useAccessGate(
  requirement: Omit<AccessRequirement, 'account'> & { readonly capability?: Capability } = {},
) {
  const { state, outage } = useAuth();
  const { capability, ...otherAuthorities } = requirement;
  return evaluateAccessGate(
    { account: accountAccess(state, capability, outage !== undefined), ...otherAuthorities },
    Date.now(),
  );
}
