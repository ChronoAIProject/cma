import { connectionClient, type ConnectionTarget } from '../../connections/client';

/** Verify readiness at the point of action so cached reports cannot authorize a command. */
export function readConnectionReadiness(target: ConnectionTarget, signal: AbortSignal) {
  return connectionClient.check(target, undefined, signal);
}
