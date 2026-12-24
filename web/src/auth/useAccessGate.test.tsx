import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { AuthContextProvider } from './context';
import { tabCleanup } from '../tabCleanup';
import { createMockAuthProvider } from '../test/mock';
import { useAccessGate } from './useAccessGate';

afterEach(() => vi.useRealTimers());

it('withdraws an expired proof without another response or a user action', async () => {
  vi.useFakeTimers();
  const provider = createMockAuthProvider({ initiallyAuthenticated: true });
  const scope = {
    viewerId: 'mock-subject',
    epoch: 1,
    service: 'agent-manager',
    resource: 'fixture',
  };
  const validUntil = Date.now() + 1000;
  const { result } = renderHook(
    () =>
      useAccessGate({ resource: { scope, observation: { kind: 'granted', scope, validUntil } } }),
    {
      wrapper: ({ children }: { readonly children: ReactNode }) => (
        <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
          <QueryAuthorityEpoch value={scope.epoch}>{children}</QueryAuthorityEpoch>
        </AuthContextProvider>
      ),
    },
  );
  expect(result.current.state).toBe('checking');
  await act(async () => {});
  expect(result.current).toMatchObject({ state: 'allowed', canAct: true, validUntil });
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current).toMatchObject({ state: 'checking', canAct: false, canRead: false });
});

it('rejects a previous authority epoch even when its proof and requirement match each other', async () => {
  const provider = createMockAuthProvider({ initiallyAuthenticated: true });
  const scope = {
    viewerId: 'mock-subject',
    epoch: 1,
    service: 'agent-manager',
    resource: 'fixture',
  };
  const { result } = renderHook(
    () => useAccessGate({ resource: { scope, observation: { kind: 'granted', scope } } }),
    {
      wrapper: ({ children }: { readonly children: ReactNode }) => (
        <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
          <QueryAuthorityEpoch value={2}>{children}</QueryAuthorityEpoch>
        </AuthContextProvider>
      ),
    },
  );
  await act(async () => {});
  expect(result.current).toMatchObject({ state: 'checking', canRead: false, canAct: false });
});
