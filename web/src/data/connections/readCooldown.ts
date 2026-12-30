import { ApiError, retryDelay } from '@cma/client';
import { createRetryDeadlines } from '../retryDeadlines';

interface ReadScope {
  readonly owner?: string;
  error?: ApiError;
}

const scopes = new WeakMap<object, ReadScope>();
const cooldowns = createRetryDeadlines({ now: () => performance.now() });
const readiness = 'readiness';
const counts = { attempted: 0, deferred: 0 };
export const connectionReadDiagnostics = () => ({ ...counts });

export function connectionReadWait(context: object, owner: string | undefined): number {
  const scope = scopes.get(context);
  const cooldown = scope?.owner === owner && scope && cooldowns.get(scope, readiness);
  return cooldown ? Math.max(0, Math.ceil(cooldown.retryAt - performance.now())) : 0;
}

/** A failed read's deadline survives remount/retry, without caching readiness or authority. */
export async function readWithConnectionCooldown<Value>(
  context: object | undefined,
  owner: string | undefined,
  signal: AbortSignal,
  read: () => Promise<Value>,
): Promise<Value> {
  signal.throwIfAborted();
  let scope = context === undefined ? undefined : scopes.get(context);
  if (!scope || scope.owner !== owner) {
    scope = { owner };
    if (context !== undefined) scopes.set(context, scope);
  }
  const passed = () => performance.now() >= (cooldowns.get(scope, readiness)?.retryAt ?? 0);
  if (scope.error && !passed()) {
    counts.deferred += 1;
    throw scope.error;
  }
  counts.attempted += 1;
  try {
    const result = await read();
    signal.throwIfAborted();
    // Success cannot erase a newer overlapping failure's server deadline.
    if (passed()) cooldowns.reset(scope);
    return result;
  } catch (error) {
    if (!signal.aborted && error instanceof ApiError && error.isRetryable) {
      const failures = (cooldowns.get(scope, readiness)?.failures ?? 0) + 1;
      const retryAt = performance.now() + retryDelay(error, failures, 'read');
      const cooldown = cooldowns.extend(scope, readiness, { retryAt, failures });
      if (cooldown.retryAt === retryAt) scope.error = error;
    }
    throw error;
  }
}
