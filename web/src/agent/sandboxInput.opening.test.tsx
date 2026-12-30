import { ApiError } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { SandboxDetail } from '../api/types';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import { useSessionReadSignal } from '../auth/identity';
import type { AuthProvider } from '../auth/types';
import { QueryIdentityProvider, ReadRuntimeProvider } from '../data/QueryIdentityProvider';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { createReadRuntime, registerReadAuthority } from '../data/readRuntime';
import { readOnce } from '../data/readScheduler';
import { sandboxLifecycleRead } from '../data/resourceAccess';
import { deferred } from '../data/testing/deferred.test-support';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { useSandboxInput } from './sandboxInput';

afterEach(() => vi.useRealTimers());

function setup() {
  vi.useFakeTimers();
  const runtime = createReadRuntime();
  const sandbox = { ...sandboxFixture(), owner: 'owner-a' };
  const first = deferred<SandboxDetail>();
  const readSandbox = vi.fn<ReturnType<typeof agentClient>['readSandbox']>();
  readSandbox
    .mockReturnValueOnce(first.promise)
    .mockRejectedValue(new ApiError(503, 'Unavailable'));
  const client = agentClient({ readSandbox });
  const navigationRead = (viewer: string, epoch: number) =>
    readOnce(
      runtime,
      sandboxLifecycleRead({ client, sandboxId: sandbox.id, viewer, epoch, enabled: true }),
    );
  const advance = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
  return { runtime, sandbox, first, readSandbox, client, navigationRead, advance };
}

it('keeps the first healthy Sandbox read shared with navigation during direct opening', async () => {
  const { runtime, sandbox, first, readSandbox, client, navigationRead, advance } = setup();
  const auth: AuthProvider = {
    current: async () => ({
      status: 'authenticated',
      user: { id: sandbox.owner, handle: 'Test owner', capabilities: [], visitor: false },
    }),
    signIn: async () => {},
    signOut: async () => {},
  };
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <ReadRuntimeProvider runtime={runtime}>
        <AuthContextProvider tabCleanup={tabCleanup} provider={auth}>
          <QueryIdentityProvider epoch={0}>{children}</QueryIdentityProvider>
        </AuthContextProvider>
      </ReadRuntimeProvider>
    );
  }
  const view = renderHook(
    ({ selected, reported }: { selected?: boolean; reported?: 'active' }) => ({
      session: useSessionReadSignal(),
      input: useSandboxInput(
        client,
        selected ? 'agt_1' : undefined,
        sandbox.id,
        false,
        undefined,
        sandbox.owner,
        false,
        reported,
      ),
    }),
    {
      initialProps: {},
      wrapper: Wrapper,
    },
  );
  try {
    await advance();
    expect(view.result.current.session).toBeInstanceOf(AbortSignal);
    const opening = navigationRead(sandbox.owner, 0);
    await advance();
    expect(readSandbox).toHaveBeenCalledOnce();
    view.rerender({ selected: true });
    await act(async () => {
      first.resolve(sandbox);
      expect((await opening).readSession).toBe(view.result.current.session);
    });
    view.rerender({ selected: true, reported: 'active' });
    await advance();
    expect(readSandbox).toHaveBeenCalledOnce();
    expect(view.result.current.input.resourceAvailability.state).toBe('live');
    await advance(60_000);
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(view.result.current.input.inputAvailability.allowed).toBe(true);
    expect(view.result.current.input.requireInputProof).toBe(true);
    expect(view.result.current.input.resourceAvailability.state).toBe('live');
  } finally {
    view.unmount();
    runtime.queryClient.clear();
  }
});

it('ignores a pre-switch Sandbox read even when its late result names the new owner', async () => {
  const { runtime, sandbox, first, readSandbox, client, navigationRead, advance } = setup();
  const priorAccount = new AbortController();
  const releasePrior = registerReadAuthority(runtime, {
    viewer: sandbox.owner,
    epoch: 0,
    signal: priorAccount.signal,
    canRead: () => true,
  });
  const opening = navigationRead(sandbox.owner, 0);
  const outcome = opening.then(
    () => 'published',
    () => 'cancelled',
  );
  await advance();
  expect(readSandbox).toHaveBeenCalledOnce();
  const nextOwner = 'owner-b';
  priorAccount.abort();
  releasePrior();
  const releaseCurrent = registerReadAuthority(runtime, {
    viewer: nextOwner,
    epoch: 1,
    canRead: () => true,
  });
  const view = renderHook(
    () =>
      useSandboxInput(client, 'agt_1', sandbox.id, false, undefined, nextOwner, false, 'active'),
    {
      wrapper: ({ children }: { children: ReactNode }) => (
        <ReadRuntimeProvider runtime={runtime}>
          <QueryAuthorityEpoch value={1}>{children}</QueryAuthorityEpoch>
        </ReadRuntimeProvider>
      ),
    },
  );
  try {
    await act(async () => first.resolve({ ...sandbox, owner: nextOwner }));
    await expect(outcome).resolves.toBe('cancelled');
    await advance();
    expect(readSandbox).toHaveBeenCalledTimes(2);
    expect(readSandbox.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    expect(view.result.current.progressObservation).toBeUndefined();
    expect(view.result.current.inputAvailability.allowed).toBe(false);
    expect(view.result.current.requireInputProof).toBe(false);
  } finally {
    view.unmount();
    releaseCurrent();
    runtime.queryClient.clear();
  }
});
