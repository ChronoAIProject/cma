import { act, fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import type { AccountQuota, Cma } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { AccountLimits } from './AccountLimits';

const quota: AccountQuota = {
  sandbox_creation_services: ['service-a', 'service-b'],
  sandboxes: null,
  daily_model_budget: { status: 'inactive' },
  request_rates: {
    default_per_minute: 75,
    create_per_minute: 8,
    input_per_minute: 55,
    response_input_tier: false,
  },
};

it('keeps keyboard focus on Retry during a pending read and moves it back to the disclosure on success', async () => {
  let rejectRetry!: (error: Error) => void;
  const pending = new Promise<AccountQuota>((_, reject) => {
    rejectRetry = reject;
  });
  const read = vi
    .fn()
    .mockRejectedValueOnce(new Error('Unavailable'))
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce(quota);
  const user = userEvent.setup();
  render(<AccountLimits api={{ read }} active />);
  const toggle = screen.getByRole('button', { name: 'Account limits' });
  expect(read).not.toHaveBeenCalled();
  await user.tab();
  expect(toggle).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(await screen.findByText('Account limits are temporarily unavailable.')).toBeVisible();
  await user.tab();
  const retry = screen.getByRole('button', { name: 'Retry' });
  expect(retry).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(retry).toHaveFocus();
  expect(retry).toHaveAttribute('aria-disabled', 'true');
  const status = screen.getByRole('status');
  expect(status).toHaveTextContent('Retrying account limits…');
  await user.keyboard('{Enter} ');
  expect(read).toHaveBeenCalledTimes(2);

  await act(async () => rejectRetry(new Error('Still unavailable')));
  expect(retry).toHaveFocus();
  expect(retry).not.toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('status')).toHaveTextContent(
    'Account limits are temporarily unavailable.',
  );
  await user.keyboard('{Enter}');
  expect(await screen.findByText('No daily model budget is configured.')).toBeVisible();
  expect(toggle).toHaveFocus();
  expect(screen.getByRole('status')).toBe(status);
  expect(status).toHaveTextContent('Account limits updated.');
  expect(screen.getByText('Agent input: 55 per minute')).toBeVisible();
  expect(screen.getByText('Temporarily unavailable')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(3);
});

it('shows loading after reopening Usage until fresh account limits arrive', async () => {
  let resolveQuota!: (value: AccountQuota) => void;
  const pending = new Promise<AccountQuota>((resolve) => {
    resolveQuota = resolve;
  });
  const read = vi.fn().mockResolvedValueOnce(quota).mockReturnValueOnce(pending);
  const api = { read };
  const { rerender } = render(<AccountLimits api={api} active />);
  fireEvent.click(screen.getByRole('button', { name: 'Account limits' }));
  expect(await screen.findByText('Agent input: 55 per minute')).toBeVisible();
  rerender(<AccountLimits api={api} active={false} />);
  expect(read).toHaveBeenCalledTimes(1);
  rerender(<AccountLimits api={api} active />);
  expect(screen.getByRole('status')).toHaveTextContent('Loading account limits…');
  expect(screen.queryByText('Agent input: 55 per minute')).not.toBeInTheDocument();
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () =>
    resolveQuota({
      ...quota,
      request_rates: { ...quota.request_rates, input_per_minute: 65 },
    }),
  );
  expect(screen.getByText('Agent input: 65 per minute')).toBeVisible();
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
