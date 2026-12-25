import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { ApiError, createClient, TransportError } from '@cma/client';
import { createAgentTransport } from '../agent/transport/client';
import { agentTransportJournal } from '../agent/transport/journal';
import { followV2Agent } from '../agent/transport/replay';
import { bindAuthRuntime, createReadRuntime } from '../data/readRuntime';
import type { AuthProvider, AuthState } from './types';
import {
  authHttpRetry,
  authTransportRetry,
  currentTransportUser,
  readCurrentAccount,
} from './retryMetadata';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each([429, 502, 503, 504])(
  'retains only explicit temporary HTTP %s disposition and delay',
  (status) => {
    expect(authHttpRetry(status, { retryable: true }, 90_000)).toEqual({
      kind: 'http',
      status,
      retryAfterMs: 90_000,
    });
  },
);

it.each([200, 401, 403, 409, 422, 500])(
  'rejects contradictory retry permission on HTTP %s',
  (status) => {
    expect(authHttpRetry(status, { retryable: true }, 1000)).toBeUndefined();
  },
);

it.each([
  undefined,
  null,
  [],
  true,
  'true',
  {},
  { retryable: false },
  { retryable: 'true' },
  { code: 'identity_unavailable' },
])('does not infer retry permission from %j', (body) => {
  expect(authHttpRetry(503, body, 1000)).toBeUndefined();
});

it('distinguishes network loss and timeout from cancellation or arbitrary exceptions', () => {
  expect(authTransportRetry(new TypeError('network'))).toEqual({ kind: 'transport' });
  expect(authTransportRetry(new Error('timeout'), undefined, true)).toEqual({ kind: 'transport' });
  expect(authTransportRetry(new Error('identity unavailable'))).toBeUndefined();
  expect(authTransportRetry(new SyntaxError('malformed'))).toBeUndefined();
  const controller = new AbortController();
  controller.abort();
  expect(authTransportRetry(new TypeError('network'), controller.signal, true)).toBeUndefined();
});

it('adapts typed disposition without copying upstream payloads or inventing identity', async () => {
  vi.useFakeTimers();
  const current = vi.fn<AuthProvider['current']>();
  const read = currentTransportUser({ current });
  current.mockResolvedValueOnce({
    status: 'error',
    message: 'Temporary',
    retry: { kind: 'http', status: 503, retryAfterMs: 3000 },
  });
  await expect(read()).rejects.toMatchObject({
    name: 'ApiError',
    status: 503,
    retryAfterMs: 3000,
    extensions: {},
  });
  vi.advanceTimersByTime(3000);
  current.mockResolvedValueOnce({
    status: 'error',
    message: 'Temporary',
    retry: { kind: 'transport' },
  });
  await expect(read()).rejects.toBeInstanceOf(TransportError);
  vi.advanceTimersByTime(6000);
  current.mockResolvedValueOnce({
    status: 'error',
    message: 'Temporary',
    reason: 'identity_unavailable',
  });
  const untyped = await read().catch((error: unknown) => error);
  expect(untyped).not.toBeInstanceOf(ApiError);
  expect(untyped).not.toBeInstanceOf(TransportError);
  vi.advanceTimersByTime(12000);
  current.mockResolvedValueOnce({ status: 'anonymous' });
  await expect(read()).resolves.toBeUndefined();
  current.mockResolvedValueOnce({
    status: 'authenticated',
    user: { id: 'owner', handle: 'Owner', capabilities: [], visitor: false },
  });
  await expect(read()).resolves.toBe('owner');
});

it('never exposes authority or retries after an abort-resistant identity read finishes', async () => {
  const controller = new AbortController();
  let release!: (state: AuthState) => void;
  const current = vi.fn<AuthProvider['current']>(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  const read = currentTransportUser({ current });
  const pending = expect(read(controller.signal)).rejects.toMatchObject({ name: 'AbortError' });
  controller.abort();
  release({ status: 'error', message: 'Temporary', retry: { kind: 'transport' } });
  await pending;
  await expect(read(controller.signal)).rejects.toMatchObject({ name: 'AbortError' });
  expect(current).toHaveBeenCalledOnce();
});

const user = { id: 'owner', handle: 'Owner', capabilities: [], visitor: false };
const signedIn: AuthState = { status: 'authenticated', user };
const outage: AuthState = {
  status: 'error',
  reason: 'identity_unavailable',
  message: 'Temporary',
  retry: { kind: 'http', status: 503, retryAfterMs: 90_000 },
};
const networkFailure: AuthState = {
  status: 'error',
  reason: 'identity_unavailable',
  message: 'Temporary',
  retry: { kind: 'transport' },
};

async function retainedSession() {
  const current = vi.fn<AuthProvider['current']>().mockResolvedValue(signedIn);
  const provider: AuthProvider = { current, signIn: vi.fn(), signOut: vi.fn() };
  const runtime = createReadRuntime();
  bindAuthRuntime(provider, runtime);
  onTestFinished(() => runtime.queryClient.clear());
  const hiddenState = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  agentTransportJournal(sessionStorage, user.id, 'agt_1').select(true);
  const transport = createAgentTransport(createClient(), {
    storage: sessionStorage,
    currentUser: currentTransportUser(provider),
  });
  const session = await transport.open('agt_1');
  if (!session) throw new Error('Expected a retained Agent session');
  current.mockClear();
  return { current, provider, session, hiddenState, visibility };
}

it.each([
  { tab: 'foreground', hidden: false, focused: true },
  { tab: 'hidden', hidden: true, focused: true },
  { tab: 'unfocused', hidden: false, focused: false },
])('authorizes a retained Agent session in a $tab tab', async ({ hidden, focused }) => {
  const { current, session, hiddenState, visibility } = await retainedSession();
  hiddenState.mockReturnValue(hidden);
  visibility.mockReturnValue(focused ? 'visible' : 'hidden');
  await expect(Promise.all([session.authorize(), session.authorize()])).resolves.toEqual([
    undefined,
    undefined,
  ]);
  expect(current).toHaveBeenCalledOnce();
});

it('honors a 90-second Retry-After across ordinary authorization calls', async () => {
  vi.useFakeTimers();
  const { current, session } = await retainedSession();
  current.mockResolvedValueOnce(outage);
  const refusal = { status: 503, retryAfterMs: 90_000 };
  await expect(session.authorize()).rejects.toMatchObject(refusal);
  await vi.advanceTimersByTimeAsync(1000);
  await expect(session.authorize()).rejects.toMatchObject(refusal);
  expect(current).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(88_999);
  await expect(session.authorize()).rejects.toMatchObject(refusal);
  expect(current).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(1);
  await expect(session.authorize()).resolves.toBeUndefined();
  await expect(session.authorize()).resolves.toBeUndefined();
  expect(current).toHaveBeenCalledTimes(3);
});

it('honors the retry floor established by a scheduled account read', async () => {
  vi.useFakeTimers();
  const { current, provider, session } = await retainedSession();
  current.mockResolvedValue(outage);
  await expect(readCurrentAccount(provider)).resolves.toEqual(outage);
  await vi.advanceTimersByTimeAsync(1000);
  await expect(session.authorize()).rejects.toMatchObject({ status: 503, retryAfterMs: 90_000 });
  expect(current).toHaveBeenCalledOnce();
});

it('suppresses replay identity reads at 250 ms inside the 3000 ms account floor', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const { current, session } = await retainedSession();
  current.mockResolvedValue(networkFailure);
  const stop = new AbortController();
  const following = followV2Agent(session, '', stop.signal, vi.fn(), vi.fn());
  try {
    await vi.advanceTimersByTimeAsync(0);
    expect(current).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(250);
    expect(current).toHaveBeenCalledOnce();
  } finally {
    stop.abort();
    await following;
  }
});

it('shares backoff progression across read paths and resets it on recovery', async () => {
  vi.useFakeTimers();
  const { current, provider, session } = await retainedSession();
  current.mockResolvedValue(networkFailure);
  await expect(session.authorize()).rejects.toBeInstanceOf(TransportError);
  await vi.advanceTimersByTimeAsync(3000);
  await expect(readCurrentAccount(provider)).resolves.toEqual(networkFailure);
  await vi.advanceTimersByTimeAsync(5999);
  await expect(session.authorize()).rejects.toBeInstanceOf(TransportError);
  expect(current).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(1);
  current.mockResolvedValueOnce(signedIn);
  await expect(session.authorize()).resolves.toBeUndefined();
  await expect(session.authorize()).rejects.toBeInstanceOf(TransportError);
  expect(current).toHaveBeenCalledTimes(4);
  await vi.advanceTimersByTimeAsync(2999);
  await expect(session.authorize()).rejects.toBeInstanceOf(TransportError);
  expect(current).toHaveBeenCalledTimes(4);
  await vi.advanceTimersByTimeAsync(1);
  current.mockResolvedValue(signedIn);
  await expect(session.authorize()).resolves.toBeUndefined();
  expect(current).toHaveBeenCalledTimes(5);
});

it.each([
  { result: 'success', state: signedIn },
  { result: 'shorter failure', state: networkFailure },
])('preserves a concurrent Retry-After after a late $result', async ({ state }) => {
  vi.useFakeTimers();
  const { current, provider, session } = await retainedSession();
  let finish!: (value: AuthState) => void;
  current
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce(outage);
  const scheduled = readCurrentAccount(provider);
  await vi.advanceTimersByTimeAsync(0);
  expect(current).toHaveBeenCalledOnce();
  const refusal = { status: 503, retryAfterMs: 90_000 };
  await expect(session.authorize()).rejects.toMatchObject(refusal);
  finish(state);
  await expect(scheduled).resolves.toEqual(state);
  await vi.advanceTimersByTimeAsync(6000);
  await expect(session.authorize()).rejects.toMatchObject(refusal);
  expect(current).toHaveBeenCalledTimes(2);
});

it.each([
  ['its own backoff', networkFailure, [3000, 6000, 12_000, 24_000, 30_000, 30_000]],
  [
    'a longer server delay',
    { ...outage, retry: { kind: 'http', status: 503, retryAfterMs: 10_000 } },
    [10_000, 10_000, 12_000, 24_000, 30_000, 30_000],
  ],
] satisfies [string, AuthState, number[]][])(
  'spaces account checks by %s without jitter',
  async (_name, failure, waits) => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(1);
    const current = vi.fn<AuthProvider['current']>().mockResolvedValue(failure);
    const read = currentTransportUser({ current });
    await expect(read()).rejects.toThrow('Temporary');
    for (const [index, wait] of waits.entries()) {
      await vi.advanceTimersByTimeAsync(wait - 1);
      await expect(read()).rejects.toThrow('Temporary');
      expect(current).toHaveBeenCalledTimes(index + 1);
      await vi.advanceTimersByTimeAsync(1);
      await expect(read()).rejects.toThrow('Temporary');
      expect(current).toHaveBeenCalledTimes(index + 2);
    }
  },
);

describe('an account check that a person waits for', () => {
  const user = { id: 'alice', handle: 'Alice', visitor: false, capabilities: [] } as const;
  const unavailable = (retryAfterMs?: number): AuthState => ({
    status: 'error',
    reason: 'identity_unavailable',
    message: 'Unavailable',
    retry: { kind: 'http', status: 503, retryAfterMs },
  });
  const failOnce = (state: AuthState) => {
    vi.useFakeTimers();
    const current = vi
      .fn<() => Promise<AuthState>>()
      .mockResolvedValueOnce(state)
      .mockResolvedValue({ status: 'authenticated', user });
    return { current, read: currentTransportUser({ current }) };
  };

  it('waits exactly as long as the server said and names the time that is left', async () => {
    const { current, read } = failOnce(unavailable(1000));
    await expect(read(undefined, { manual: true })).rejects.toMatchObject({ retryAfterMs: 1000 });
    vi.advanceTimersByTime(400);
    await expect(read(undefined, { manual: true })).rejects.toMatchObject({ retryAfterMs: 600 });
    expect(current).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(600);
    await expect(read()).rejects.toMatchObject({ status: 503 });
    expect(current).toHaveBeenCalledOnce();
    await expect(read(undefined, { manual: true })).resolves.toBe('alice');
    expect(current).toHaveBeenCalledTimes(2);
  });

  it('is not held back when the server named no time', async () => {
    const { current, read } = failOnce(unavailable());
    await expect(read(undefined, { manual: true })).rejects.toMatchObject({
      status: 503,
      retryAfterMs: undefined,
    });
    await expect(read(undefined, { manual: true })).resolves.toBe('alice');
    expect(current).toHaveBeenCalledTimes(2);
  });
});
