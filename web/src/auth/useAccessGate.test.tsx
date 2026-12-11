import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import { AuthContextProvider } from './context';
import { createMockAuthProvider } from './mock';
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
        <AuthContextProvider provider={provider}>{children}</AuthContextProvider>
      ),
    },
  );
  expect(result.current.state).toBe('checking');
  await act(async () => {});
  expect(result.current).toMatchObject({ state: 'allowed', canAct: true, validUntil });
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current).toMatchObject({ state: 'checking', canAct: false, canRead: false });
});
