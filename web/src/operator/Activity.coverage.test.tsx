import { act, screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { ApiError, type ActivityCoverage, type ActivitySummary } from '@cma/client';
import { expect, it } from 'vitest';
import { Activity } from './Activity';
import { activityRow, operatorClient } from './testFixtures';

const coverage: ActivityCoverage = {
  status: 'unknown',
  scope: 'request_audit',
  retention_days: 30,
  policy_retained_from: '2026-01-02T03:04:05Z',
  effective_retention_verified: false,
  gaps: ['legacy_unknown', 'retention_boundary'],
};

it('distinguishes configured retention from effective retention and handles older servers', async () => {
  const client = operatorClient();
  client.admin.listActivitySummary
    .mockResolvedValueOnce({ items: [], next: null, coverage })
    .mockResolvedValueOnce({ items: [], next: null });
  const user = userEvent.setup();
  render(<Activity client={client} />);
  const note = await screen.findByRole('complementary', {
    name: 'Activity coverage and retention',
  });
  expect(within(note).getByText(/configured retention is 30 days/i)).toBeVisible();
  expect(within(note).getByText('Effective storage retention is unverified.')).toBeVisible();
  expect(within(note).getByText(/some records may have expired/i)).toBeVisible();
  expect(note.querySelector('time')).toHaveAttribute('datetime', coverage.policy_retained_from);

  await user.click(screen.getByRole('button', { name: 'Refresh records' }));
  expect(await screen.findByText('Request audit coverage is unverified.')).toBeVisible();
  expect(screen.queryByText(/some records may have expired/i)).not.toBeInTheDocument();
  expect(screen.queryByText(/configured retention/i)).not.toBeInTheDocument();
});

it('clears coverage and moves focus from a removed row control to refresh on refusal', async () => {
  const client = operatorClient();
  let refuse!: (error: ApiError) => void;
  const pending = new Promise<{ items: ActivitySummary[]; next: null }>((_, reject) => {
    refuse = reject;
  });
  const row = { ...activityRow('fixture'), recorded_at: '2026-01-02T03:04:05Z' };
  client.admin.listActivitySummary
    .mockResolvedValueOnce({ items: [row], next: null, coverage })
    .mockReturnValueOnce(pending);
  const user = userEvent.setup();
  render(<Activity client={client} />);
  const detail = await screen.findByText('Event time (SGT)', { selector: 'summary' });
  const refresh = screen.getByRole('button', { name: 'Refresh records' });
  await user.click(refresh);
  expect(refresh).toHaveFocus();
  expect(refresh).toHaveAttribute('aria-disabled', 'true');
  detail.focus();
  expect(detail).toHaveFocus();

  await act(async () => refuse(new ApiError(403, 'Denied', 'forbidden')));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(
    screen.queryByRole('complementary', { name: 'Activity coverage and retention' }),
  ).toBeNull();
  expect(detail).not.toBeInTheDocument();
  expect(refresh).toHaveFocus();
});
