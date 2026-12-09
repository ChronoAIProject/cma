import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError, type EventWorkerProfiles } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { EventWorkersHome } from './Home';

it('retries the failed read and displays the empty worker list when it succeeds', async () => {
  const list = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(503, 'Worker profiles are temporarily unavailable.'))
    .mockResolvedValueOnce({ items: [], next_after: null });
  render(<EventWorkersHome client={{ list }} onNavigate={vi.fn()} canManage />);
  expect(await screen.findByRole('alert')).toHaveTextContent('temporarily unavailable');
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(await screen.findByText(/No Event Worker Profiles yet/)).toBeVisible();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(list).toHaveBeenCalledTimes(2);
});

it('cancels the list request when its view closes', async () => {
  const list = vi.fn<EventWorkerProfiles['list']>((options) => {
    const signal = options?.signal;
    if (!signal) throw new Error('Expected a cancellable worker profile read.');
    return new Promise<never>((_resolve, reject) => {
      signal.addEventListener('abort', () => reject(signal.reason), { once: true });
    });
  });
  const view = render(<EventWorkersHome client={{ list }} onNavigate={vi.fn()} canManage />);
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  const signal = list.mock.calls[0]![0]?.signal;
  view.unmount();
  expect(signal?.aborted).toBe(true);
});
