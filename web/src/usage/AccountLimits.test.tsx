import { fireEvent, render, screen } from '@testing-library/react';
import type { AccountQuota, Cma } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { AccountLimits } from './AccountLimits';

const quota: AccountQuota = {
  sandboxes: null,
  daily_model_budget: { status: 'inactive' },
  request_rates: {
    default_per_minute: 75,
    create_per_minute: 8,
    input_per_minute: 55,
    response_input_tier: false,
  },
};

it('reads on demand and recovers when the quota temporarily fails to load', async () => {
  const read = vi.fn().mockRejectedValueOnce(new Error('Unavailable')).mockResolvedValueOnce(quota);
  render(<AccountLimits api={{ read }} active />);
  const toggle = screen.getByRole('button', { name: 'Account limits' });
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(toggle);
  expect(await screen.findByText('Account limits are temporarily unavailable.')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  expect(await screen.findByText('No daily model budget is configured.')).toBeVisible();
  expect(screen.getByText('Agent input: 55 per minute')).toBeVisible();
  expect(screen.getByText('Temporarily unavailable')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
});

it('aborts the owner lookup when the usage dialog closes', () => {
  const read = vi
    .fn<Cma['accountQuotas']['read']>()
    .mockImplementation(() => new Promise<AccountQuota>(() => {}));
  const api = { read };
  const { rerender } = render(<AccountLimits api={api} active />);
  fireEvent.click(screen.getByRole('button', { name: 'Account limits' }));
  const signal = read.mock.calls[0]![0]?.signal;
  expect(signal?.aborted).toBe(false);
  rerender(<AccountLimits api={api} active={false} />);
  expect(signal?.aborted).toBe(true);
});

it('shows the configured amount when the ledger has not initialized', async () => {
  const read = vi.fn().mockResolvedValue({
    ...quota,
    daily_model_budget: {
      status: 'active',
      limit_units: 1200,
      available_units: null,
      reset_at: '2026-01-02T00:00:00Z',
    },
  } satisfies AccountQuota);
  render(<AccountLimits api={{ read }} active />);
  fireEvent.click(screen.getByRole('button', { name: 'Account limits' }));
  expect(await screen.findByText('1,200 units per day. Availability pending.')).toBeVisible();
});
