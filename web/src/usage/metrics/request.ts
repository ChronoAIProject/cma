import { ApiError, retryDelay } from '@cma/client';

const retryDeadlines = new WeakMap<object, number>();

/** A local refusal preserves the original deadline instead of extending Retry-After. */
export class UsageBackoff extends Error {
  constructor(
    readonly retryAt: number,
    readonly reportingBudget = false,
  ) {
    super('Usage reporting is busy');
  }
}

/** Share only cooldown metadata, never report data, across one client's mounted views. */
export async function usageRequest<T>(
  scope: object,
  signal: AbortSignal,
  load: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  signal.throwIfAborted();
  const retryAt = retryDeadlines.get(scope) ?? 0;
  if (retryAt > Date.now()) throw new UsageBackoff(retryAt);
  try {
    return await load(signal);
  } catch (error) {
    if (!signal.aborted && error instanceof ApiError && error.status === 429) {
      const deadline = Math.max(
        retryDeadlines.get(scope) ?? 0,
        Date.now() + retryDelay(error, 1, 'usage'),
      );
      retryDeadlines.set(scope, deadline);
      throw new UsageBackoff(deadline, error.code === 'reporting_budget_exceeded');
    }
    throw error;
  }
}
