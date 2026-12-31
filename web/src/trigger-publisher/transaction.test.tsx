import { act, renderHook, waitFor } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { useState, type ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import type { CommandOptions } from '../api/client';
import { AuthContextProvider, useAuth } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, User } from '../auth/types';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../data/queryIdentity';
import { usePublisherCommand } from './transaction';

function authorityFixture() {
  let update: (value: { epoch: number; ready: boolean }) => void = () => {};
  function Wrapper({ children }: { children: ReactNode }) {
    const [authority, setAuthority] = useState({ epoch: 0, ready: true });
    update = setAuthority;
    return (
      <QueryAuthorityEpoch value={authority.epoch}>
        <QueryIdentityReady value={authority.ready}>{children}</QueryIdentityReady>
      </QueryAuthorityEpoch>
    );
  }
  return {
    Wrapper,
    update: (epoch: number, ready: boolean) => act(() => update({ epoch, ready })),
  };
}

it('pins the original operation and key through uncertainty and ignores duplicate submits', async () => {
  const { Wrapper, update } = authorityFixture();
  const success = vi.fn();
  const failure = vi.fn();
  const operation = vi
    .fn<(options: CommandOptions) => Promise<string>>()
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce('confirmed');
  const other = vi.fn(async () => 'different');
  const hook = renderHook(() => usePublisherCommand(success, failure), { wrapper: Wrapper });
  await act(async () => {
    const pending = hook.result.current.submit(operation);
    await hook.result.current.submit(other);
    await pending;
  });
  expect(operation).toHaveBeenCalledTimes(1);
  expect(other).not.toHaveBeenCalled();
  expect(hook.result.current.locked).toBe(true);
  expect(failure).toHaveBeenCalledWith(expect.objectContaining({ uncertain: true }));
  update(1, true);
  update(2, true);
  await act(async () => {
    hook.result.current.clearFailure();
    await hook.result.current.submit(other);
  });
  expect(other).not.toHaveBeenCalled();
  expect(hook.result.current.failure?.uncertain).toBe(true);
  await act(async () => hook.result.current.retry());
  await waitFor(() => expect(success).toHaveBeenCalledExactlyOnceWith('confirmed'));
  expect(operation.mock.calls[1]?.[0].idempotencyKey).toBe(
    operation.mock.calls[0]?.[0].idempotencyKey,
  );
  expect(hook.result.current.locked).toBe(false);
  await act(async () => hook.result.current.submit(other));
  expect(other.mock.calls).toHaveLength(1);
});

it('releases the intent after definitive validation failure and rotates its key', async () => {
  const operation = vi
    .fn<(options: CommandOptions) => Promise<string>>()
    .mockRejectedValueOnce(new ApiError(422, 'Rejected'))
    .mockResolvedValueOnce('corrected');
  const success = vi.fn();
  const hook = renderHook(() => usePublisherCommand(success));
  await act(async () => hook.result.current.submit(operation));
  expect(hook.result.current.failure?.uncertain).toBe(false);
  expect(hook.result.current.locked).toBe(false);
  await act(async () => hook.result.current.submit(operation));
  expect(success).toHaveBeenCalledExactlyOnceWith('corrected');
  expect(operation.mock.calls[1]?.[0].idempotencyKey).not.toBe(
    operation.mock.calls[0]?.[0].idempotencyKey,
  );
});

it('keeps a same-owner interrupted command available for explicit retry', async () => {
  const { Wrapper, update } = authorityFixture();
  const success = vi.fn();
  let resolve!: (value: string) => void;
  const operation = vi
    .fn<(options: CommandOptions) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    )
    .mockResolvedValueOnce('confirmed');
  const hook = renderHook(() => usePublisherCommand(success), { wrapper: Wrapper });
  let pending!: Promise<void>;
  act(() => {
    pending = hook.result.current.submit(operation);
  });
  await waitFor(() => expect(operation).toHaveBeenCalledTimes(1));
  update(0, false);
  expect(operation.mock.calls[0]?.[0].signal?.aborted).toBe(true);
  await act(async () => hook.result.current.retry());
  expect(operation).toHaveBeenCalledTimes(1);
  await act(async () => {
    resolve('late');
    await pending;
  });
  expect(success).not.toHaveBeenCalled();
  expect(hook.result.current.failure?.uncertain).toBe(true);
  update(0, true);
  await act(async () => hook.result.current.retry());
  await waitFor(() => expect(success).toHaveBeenCalledExactlyOnceWith('confirmed'));
  expect(operation.mock.calls[1]?.[0].idempotencyKey).toBe(
    operation.mock.calls[0]?.[0].idempotencyKey,
  );
});

it('ignores an old reply after retry starts under refreshed authority', async () => {
  const { Wrapper, update } = authorityFixture();
  const success = vi.fn();
  const failure = vi.fn();
  let resolve!: (value: string) => void;
  const operation = vi
    .fn<(options: CommandOptions) => Promise<string>>()
    .mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    )
    .mockResolvedValueOnce('current');
  const hook = renderHook(() => usePublisherCommand(success, failure), { wrapper: Wrapper });
  let pending!: Promise<void>;
  act(() => {
    pending = hook.result.current.submit(operation);
  });
  await waitFor(() => expect(operation).toHaveBeenCalledTimes(1));
  update(1, true);
  expect(operation.mock.calls[0]?.[0].signal?.aborted).toBe(true);
  expect(hook.result.current.locked).toBe(true);
  expect(hook.result.current.failure?.uncertain).toBe(true);
  await act(async () => hook.result.current.retry());
  await waitFor(() => expect(success).toHaveBeenCalledExactlyOnceWith('current'));
  await act(async () => {
    resolve('old');
    await pending;
  });
  expect(success).toHaveBeenCalledExactlyOnceWith('current');
  expect(failure).not.toHaveBeenCalled();
  expect(hook.result.current.locked).toBe(false);
  expect(operation.mock.calls[1]?.[0].idempotencyKey).toBe(
    operation.mock.calls[0]?.[0].idempotencyKey,
  );
});

it('drops another owner’s pending operation and ignores its late result', async () => {
  let user: User = {
    id: 'first',
    handle: 'first',
    visitor: false,
    capabilities: ['publish_triggers'],
  };
  const provider: AuthProvider = {
    current: async () => ({ status: 'authenticated', user }),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };
  const Wrapper = ({ children }: { children: ReactNode }) => (
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      {children}
    </AuthContextProvider>
  );
  const success = vi.fn();
  const operation = vi.fn<(options: CommandOptions) => Promise<string>>();
  let resolve!: (value: string) => void;
  operation.mockImplementationOnce(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  operation.mockResolvedValueOnce('current');
  const hook = renderHook(() => ({ command: usePublisherCommand(success), auth: useAuth() }), {
    wrapper: Wrapper,
  });
  await waitFor(() => expect(hook.result.current.command.locked).toBe(false));
  let pending!: Promise<void>;
  act(() => {
    pending = hook.result.current.command.submit(operation);
  });
  await waitFor(() => expect(operation).toHaveBeenCalledTimes(1));
  user = { ...user, id: 'second', handle: 'second' };
  await act(async () => hook.result.current.auth.retry());
  await waitFor(() => expect(hook.result.current.command.locked).toBe(false));
  expect(operation.mock.calls[0]?.[0].signal?.aborted).toBe(true);
  expect(hook.result.current.command.failure).toBeUndefined();
  await act(async () => hook.result.current.command.retry());
  expect(operation).toHaveBeenCalledTimes(1);
  await act(async () => {
    resolve('old');
    await pending;
  });
  await act(async () => hook.result.current.command.submit(operation));
  expect(operation.mock.calls[1]?.[0].idempotencyKey).not.toBe(
    operation.mock.calls[0]?.[0].idempotencyKey,
  );
  expect(success).toHaveBeenCalledExactlyOnceWith('current');
});
