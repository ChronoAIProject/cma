import { ApiError, retryDelay, serverDelay } from '@cma/client';
import { clearObservedRetryFloor, rememberRetryFloor, waitForRetryFloor } from '../authorizedRetry';
import { runQueryRead } from '../queryIdentity';
import type { ReadAccount } from './account';
import { now, type Moment } from './clock';
import { isRefusal, lift, recheckRows, refuse, type OpenReadOf } from './refusals';

/** What the cache holds. */
export interface Answer<T> {
  readonly value: T;
  /** When it was asked for. The server can have changed at any time since then. */
  readonly at: Moment;
}

/**
 * One request of a read. It waits for as long as the server demanded, and it records
 * whether the server refuses the read.
 */
export async function requestAnswer<T>(
  account: ReadAccount,
  read: OpenReadOf<T>,
  send: (signal: AbortSignal) => Promise<T>,
  querySignal: AbortSignal,
): Promise<Answer<T>> {
  const { cache, authority } = account;
  const { queryHash, endpoint } = read;

  const attempt = async (signal: AbortSignal): Promise<Answer<T>> => {
    const shared = await waitForRetryFloor(cache, endpoint, signal);
    const own = await waitForRetryFloor(cache, queryHash, signal);
    const settle = () => {
      clearObservedRetryFloor(cache, endpoint, shared);
      clearObservedRetryFloor(cache, queryHash, own);
    };
    const at = now();
    try {
      const value = await send(signal);
      signal.throwIfAborted();
      settle();
      return { value, at };
    } catch (error) {
      signal.throwIfAborted();
      const answer = error instanceof ApiError ? error : undefined;
      const limited = answer?.status === 429;
      if (answer && (limited || (answer.isRetryable && answer.retryAfterMs))) {
        // The wait also holds back polling and the user. Too many requests are too many
        // for every input of the endpoint. Any other wait concerns only what was asked for.
        const failures = ((limited ? shared : own)?.failures ?? 0) + 1;
        rememberRetryFloor(cache, limited ? endpoint : queryHash, {
          retryAt: Date.now() + retryDelay(answer, failures, 'read'),
          failures,
          httpStatus: answer.status,
          ...(serverDelay(answer) !== undefined && { stated: answer }),
        });
      } else {
        settle();
      }
      throw error;
    }
  };

  try {
    const answer = await runQueryRead(authority, querySignal, attempt);
    lift(account, read);
    recheckRows(account, answer.at, (isRefused) => read.rows?.(answer.value, isRefused));
    return answer;
  } catch (error) {
    if (isRefusal(error) && authority.canRead()) refuse(account, read, error);
    throw error;
  }
}
