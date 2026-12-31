import { ApiError, raceWithAbortSignal, retryDelay, serverDelay } from '@cma/client';
import { hashKey, type QueryClient } from '@tanstack/react-query';
import {
  clearObservedRetryFloor,
  rememberRetryFloor,
  retryFloor,
  waitForRetryFloor,
} from '../authorizedRetry';
import { runQueryRead } from '../queryIdentity';
import type { ReadAccount } from './account';
import { now, type Moment } from './clock';
import { lift, noteFailure, recheckRows, type OpenRead, type OpenReadOf } from './refusals';
import { takeTurn } from './turns';

/** What the cache holds. */
export interface Answer<T> {
  readonly value: T;
  /** When it was asked for. Of two answers, the one that was asked for later is newer. */
  readonly at: Moment;
  readonly arrived: Moment;
}

/** A wait that the server states counts for all inputs about the same resource, such as pages. */
export const waitKey = ({ endpoint, resource }: Pick<OpenRead, 'endpoint' | 'resource'>) =>
  hashKey([endpoint, resource ?? null]);

/** The waits can change while the request stands in line, and it must not wait in its turn. */
async function untilAllowed(cache: QueryClient, read: OpenRead, signal: AbortSignal) {
  const { endpoint } = read;
  for (;;) {
    const shared = await waitForRetryFloor(cache, endpoint, signal);
    const own = await waitForRetryFloor(cache, waitKey(read), signal);
    const endTurn = await takeTurn(cache, endpoint, signal);
    const isWaiting = [endpoint, waitKey(read)].some(
      (key) => (retryFloor(cache, key)?.retryAt ?? 0) > Date.now(),
    );
    if (!isWaiting) return { shared, own, endTurn };
    endTurn();
  }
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
  const { endpoint } = read;
  const subject = waitKey(read);

  const attempt = async (signal: AbortSignal): Promise<Answer<T>> => {
    const { shared, own, endTurn } = await untilAllowed(cache, read, signal);
    const settle = () => {
      clearObservedRetryFloor(cache, endpoint, shared);
      clearObservedRetryFloor(cache, subject, own);
    };
    const at = now();
    try {
      const value = await raceWithAbortSignal(signal, () => send(signal));
      signal.throwIfAborted();
      settle();
      return { value, at, arrived: now() };
    } catch (error) {
      signal.throwIfAborted();
      const answer = error instanceof ApiError ? error : undefined;
      const limited = answer?.status === 429;
      if (answer && (limited || (answer.isRetryable && answer.retryAfterMs))) {
        // The wait also holds back polling and the user. Too many requests are too many
        // for the whole endpoint. Any other wait concerns only the resource.
        const failures = ((limited ? shared : own)?.failures ?? 0) + 1;
        rememberRetryFloor(cache, limited ? endpoint : subject, {
          retryAt: Date.now() + retryDelay(answer, failures, 'read'),
          failures,
          httpStatus: answer.status,
          ...(serverDelay(answer) !== undefined && { stated: answer }),
        });
      } else {
        settle();
      }
      throw error;
    } finally {
      endTurn();
    }
  };

  try {
    const answer = await runQueryRead(authority, querySignal, attempt);
    lift(account, read);
    recheckRows(account, answer.at, (isRefused) => read.rows?.(answer.value, isRefused));
    return answer;
  } catch (error) {
    if (authority.canRead() && !querySignal.aborted) noteFailure(account, read, error);
    throw error;
  }
}
