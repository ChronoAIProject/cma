import {
  createRequestCancellation,
  ApiError,
  RequestAborted,
  serverDelay,
  TransportError,
  waitForDelay,
} from '@cma/client';
import { createRetryDeadlines } from '../data/retryDeadlines';
import { AgentFileError } from './agentFiles';

export interface ReadRetryMetadata {
  readonly shape: 'problem' | 'legacy-empty' | 'invalid';
  readonly retryable?: boolean;
  readonly retryAfterMs?: number;
  readonly requestId?: string;
  /** Monotonic deadline captured when response headers arrived. */
  readonly retryAt?: number;
}

// Beyond 64 waiting keys, a client's refusals delay all of its keys together.
const floors = createRetryDeadlines({ now: () => performance.now(), limit: 64 });
const received = new WeakMap<object, number>();
const observing = new WeakMap<AbortSignal, (at: number) => void>();

/** Publish header timing before decoding can yield to a replacement read. */
export function observeRetryAfter(
  delay: number | undefined,
  signal?: AbortSignal,
): number | undefined {
  if (delay === undefined) return undefined;
  const at = performance.now() + delay;
  if (signal) observing.get(signal)?.(at);
  return at;
}

function remember(client: object, resourceKey: string, at: number) {
  if (!Number.isFinite(at) || at <= performance.now()) return;
  floors.extend(client, resourceKey, { retryAt: at });
}

function metadata(error: ApiError | AgentFileError): ReadRetryMetadata | undefined {
  return (error as typeof error & { readonly problem?: ReadRetryMetadata }).problem;
}

function deadline(error: unknown): number {
  if (typeof error !== 'object' || error === null) return 0;
  if (received.has(error)) return received.get(error)!;
  if (!(error instanceof ApiError || error instanceof AgentFileError)) return 0;
  const problem = metadata(error);
  const delay = serverDelay(error);
  const at = problem ? (problem.retryAt ?? 0) : delay === undefined ? 0 : performance.now() + delay;
  received.set(error, at);
  return at;
}

/** Timing only, shared across live callers. Each run dispatches at most one read. */
export function readGate(client: object, resourceKey: string) {
  return {
    async run<T>(signal: AbortSignal, read: (signal: AbortSignal) => Promise<T>): Promise<T> {
      for (;;) {
        signal.throwIfAborted();
        const floor = Math.max(
          floors.get(client, resourceKey)?.retryAt ?? 0,
          floors.overflow(client)?.retryAt ?? 0,
        );
        const remaining = floor - performance.now();
        if (remaining <= 0) break;
        await waitForDelay(remaining, signal);
      }
      signal.throwIfAborted();
      const request = createRequestCancellation();
      const abort = () => request.abort(signal.reason);
      signal.addEventListener('abort', abort, { once: true });
      const record = (at: number) => remember(client, resourceKey, at);
      observing.set(request.signal, record);
      try {
        const value = await read(request.signal);
        signal.throwIfAborted();
        return value;
      } catch (error) {
        record(deadline(error));
        throw error;
      } finally {
        signal.removeEventListener('abort', abort);
        observing.delete(request.signal);
      }
    },
  };
}

export function retryLifecycleRead(error: unknown, signal: AbortSignal): boolean {
  if (signal.aborted || error instanceof RequestAborted) return false;
  if (error instanceof ApiError) {
    if (metadata(error)?.shape === 'invalid') return false;
    const retryable = error.extensions.retryable;
    if (retryable !== undefined && typeof retryable !== 'boolean') return false;
    if (retryable === false) return false;
    return error.isRetryable || error.status === 408;
  }
  return error instanceof TransportError;
}
