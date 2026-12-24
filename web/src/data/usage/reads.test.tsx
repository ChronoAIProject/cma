import { QueryClientProvider } from '@tanstack/react-query';
import { ApiError } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { createQueryClient } from '../queryClient';
import { usageSettingsChanged, useMeasuredUsage } from './reads';

it.each([new ApiError(403, 'Denied'), new ApiError(503, 'Unavailable')])(
  'retains measured charts while polling and withdraws them after %s',
  async (failure) => {
    vi.useFakeTimers();
    const client = createQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const pending: { resolve: (value: boolean) => void; reject: (error: Error) => void }[] = [];
    const read = vi.fn(
      () => new Promise<boolean>((resolve, reject) => pending.push({ resolve, reject })),
    );
    const view = renderHook(({ active }) => useMeasuredUsage(read, active), {
      wrapper,
      initialProps: { active: true },
    });
    const advance = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms));

    try {
      expect(view.result.current).toBe(false);
      pending[0]!.resolve(true);
      await advance(1);
      expect(view.result.current).toBe(true);

      await advance(60_000);
      expect(pending).toHaveLength(2);
      expect(view.result.current).toBe(true);
      pending[1]!.resolve(true);
      await advance(1);
      expect(view.result.current).toBe(true);

      await advance(60_000);
      expect(pending).toHaveLength(3);
      expect(view.result.current).toBe(true);
      pending[2]!.reject(failure);
      await advance(1);
      expect(view.result.current).toBe(false);

      await advance(60_000);
      pending[3]!.resolve(true);
      await advance(1);
      act(usageSettingsChanged);
      expect(view.result.current).toBe(false);
      pending[4]!.resolve(true);
      await advance(1);
      expect(view.result.current).toBe(true);

      view.rerender({ active: false });
      expect(view.result.current).toBe(false);
      view.rerender({ active: true });
      expect(view.result.current).toBe(false);
      expect(pending).toHaveLength(6);
      pending[5]!.resolve(true);
      await advance(1);
      expect(view.result.current).toBe(true);
    } finally {
      view.unmount();
      client.clear();
      vi.useRealTimers();
    }
  },
);
