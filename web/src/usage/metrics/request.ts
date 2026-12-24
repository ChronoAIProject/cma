import { ApiError, retryDelay } from '@cma/client';
import { createRetryDeadlines } from '../../data/retryDeadlines';

const deadlines = createRetryDeadlines();
const reporting = 'reporting';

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
  const deadline = deadlines.get(scope, reporting);
  if (deadline && deadline.retryAt > Date.now()) throw new UsageBackoff(deadline.retryAt);
  try {
    return await load(signal);
  } catch (error) {
    if (!signal.aborted && error instanceof ApiError && error.status === 429) {
      const { retryAt } = deadlines.extend(scope, reporting, {
        retryAt: Date.now() + retryDelay(error, 1, 'usage'),
      });
      throw new UsageBackoff(retryAt, error.code === 'reporting_budget_exceeded');
    }
    throw error;
  }
}
