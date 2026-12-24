import type { Cma } from '@cma/client';
import type { ReadMeasuredUsage } from '../../data/usage/reads';

/** Session exposure works for owners and admins without granting settings access. */
export function measuredUsageReader(auth: Cma['auth']): ReadMeasuredUsage {
  return async (options) => {
    const session = await auth.readSession(options);
    return session.authenticated && session.usage_reporting?.measured_visible === true;
  };
}
