import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, ProtocolError, TransportError, type UsageMetricReport } from '@cma/client';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection } from '../../data/usage/model';
import { metricsClient, reportFixture } from './testFixtures';
import { formatUsageDateTime } from './UsageOverviewHeader';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('keeps focus on Refresh usage and announces loading and completion in a persistent polite live region (#4930)', async () => {
  const api = metricsClient(true);
  const firstReport = reportFixture(true, 'report-first');
  const nextAsOf = Number(firstReport.as_of) + 180;
  const secondReport: UsageMetricReport = {
    ...reportFixture(true, 'report-second'),
    as_of: nextAsOf,
  };
  api.create.mockResolvedValue(firstReport);

  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn().mockResolvedValue({ items: [], next: null }) }}
      admin
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );
  await screen.findByRole('button', { name: 'Research Sandbox' });

  const liveRegion = screen.getByRole('status');
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');
  expect(liveRegion).toHaveTextContent('');

  let finishRefresh!: (value: UsageMetricReport) => void;
  api.create.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
  );

  const refreshButton = screen.getByRole('button', { name: 'Refresh usage' });
  refreshButton.focus();
  expect(refreshButton).toHaveFocus();

  fireEvent.click(refreshButton);
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Refreshing usage…');
  expect(refreshButton).toHaveFocus();

  await waitFor(() => expect(finishRefresh).toBeTypeOf('function'));
  await act(async () => finishRefresh(secondReport));

  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    `Usage updated (As of ${formatUsageDateTime(nextAsOf)} SGT).`,
  );
  expect(refreshButton).toHaveFocus();
});

it('moves focus from unmounting Retry usage to Refresh usage on recovery and announces via persistent live region (#4930)', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const api = metricsClient(true);
  const recovered = reportFixture(true, 'report-recovered');
  let finishRetry!: (value: UsageMetricReport) => void;
  api.create
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishRetry = resolve;
        }),
    );

  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn().mockResolvedValue({ items: [], next: null }) }}
      admin
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );
  await act(async () => {});
  await act(async () => vi.advanceTimersByTimeAsync(7_000));
  await act(async () => vi.advanceTimersByTimeAsync(8_000));

  const alert = screen.getByRole('alert');
  expect(alert).toHaveTextContent('Usage reporting is unavailable');
  const retryButton = within(alert).getByRole('button', { name: 'Retry usage' });
  const liveRegion = screen.getByRole('status');
  expect(alert.contains(liveRegion)).toBe(false);
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');

  retryButton.focus();
  expect(retryButton).toHaveFocus();

  fireEvent.click(retryButton);
  expect(screen.queryByRole('button', { name: 'Retry usage' })).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(/Retrying usage…/);

  await act(async () => {});
  await act(async () => finishRetry(recovered));

  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    `Usage updated (As of ${formatUsageDateTime(recovered.as_of)} SGT).`,
  );
  const refreshButton = screen.getByRole('button', { name: 'Refresh usage' });
  expect(refreshButton).toBeEnabled();
  expect(refreshButton).toHaveFocus();
});

it('restores focus to Retry usage on immediate failure, falls back to Refresh usage during backoff, and respects user focus movement (#4930)', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const api = metricsClient(true);
  api.create.mockRejectedValue(new ProtocolError('Malformed response'));

  render(
    <>
      <MetricsDashboard
        api={api}
        history={{ events: vi.fn().mockResolvedValue({ items: [], next: null }) }}
        admin
        selection={defaultSelection}
        onSelection={vi.fn()}
      />
      <button type="button">Other control</button>
    </>,
  );
  await act(async () => {});

  const liveRegion = screen.getByRole('status');
  const firstRetry = screen.getByRole('button', { name: 'Retry usage' });
  firstRetry.focus();
  fireEvent.click(firstRetry);
  await act(async () => {});

  expect(liveRegion).toHaveTextContent('Usage retry failed.');
  const remountedRetry = screen.getByRole('button', { name: 'Retry usage' });
  expect(remountedRetry).toHaveFocus();

  // If retry exhausts backoff and remounts disabled "Waiting to retry", move focus to Refresh usage (never document.body).
  api.create.mockRejectedValue(new TransportError('Disconnected'));
  fireEvent.click(remountedRetry);
  await act(async () => vi.advanceTimersByTimeAsync(7_000));
  expect(screen.getByRole('button', { name: 'Waiting to retry' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Refresh usage' })).toHaveFocus();

  await act(async () => vi.advanceTimersByTimeAsync(8_000));
  const retryAfterBackoff = screen.getByRole('button', { name: 'Retry usage' });
  retryAfterBackoff.focus();
  // If the user moves focus while retry is in flight, settle must not steal focus.
  fireEvent.click(retryAfterBackoff);
  const otherButton = screen.getByRole('button', { name: 'Other control' });
  otherButton.focus();
  expect(otherButton).toHaveFocus();

  await act(async () => vi.advanceTimersByTimeAsync(7_000));
  expect(otherButton).toHaveFocus();
});
