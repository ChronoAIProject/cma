import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { UsageMetricQuery } from '@cma/client';
import { UsageDialog } from '../UsageDialog';
import { Operations } from '../../operator/Operations';
import { operatorClient } from '../../operator/testFixtures';
import { localDateTimeInput, utcDateTimeValue } from './CustomRangeFields';
import { MetricFilters } from './MetricFilters';
import { OpsMetricFilters } from './OpsMetricFilters';
import { defaultSelection, type Selection } from './model';
import { metricsClient, reportFixture } from './testFixtures';

vi.mock('./MetricChart', () => ({ MetricChart: () => <p>Measured chart</p> }));

const rangeError =
  'From must be earlier than To. Choose a range of up to 30 days, ending no later than now.';

afterEach(() => {
  window.history.replaceState(null, '', '/');
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function chooseRange(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.click(screen.getByRole('button', { name: 'Usage time range' }));
  await user.click(screen.getByRole('menuitemradio', { name }));
}

function directSetValue(
  input: HTMLInputElement,
  value: string,
  eventTypes: readonly ('input' | 'change')[],
) {
  act(() => {
    // Assign directly on the element so React's value tracker sees the same value
    // and would suppress synthetic onChange unless input/native change handlers sync it.
    input.value = value;
    for (const type of eventTypes) input.dispatchEvent(new Event(type, { bubbles: true }));
  });
}

describe('Usage custom range sequential entry', () => {
  it('preserves From across blur and live refresh ticks in Personal UsageDialog before entering To and applying', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date('2026-11-30T00:00:00.000Z'));
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const usageMetrics = metricsClient(false);
    let resolveMeasured!: (enabled: boolean) => void;
    const readMeasuredUsage = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<boolean>((resolve) => {
            resolveMeasured = resolve;
          }),
      )
      .mockResolvedValue(false);
    const client = {
      readMeasuredUsage,
      usageMetrics,
      usage: { events: vi.fn() },
      agents: {
        read: vi.fn(),
        list: vi.fn().mockResolvedValue({ items: [], next: null }),
      },
    };
    window.history.replaceState(null, '', '/usage');
    render(
      <UsageDialog
        client={client}
        open
        principal={{ principal: 'owner-1', cacheKey: 'owner-1/custom-range' }}
        onClose={vi.fn()}
      />,
    );
    await screen.findByRole('button', { name: 'Research Sandbox' });

    await chooseRange(user, 'Custom (up to 30 days)');
    const from = screen.getByLabelText('Usage range from') as HTMLInputElement;
    const to = screen.getByLabelText('Usage range to') as HTMLInputElement;

    const fromLocal = '2026-11-29T01:00';
    const toLocal = '2026-11-29T02:00';
    fireEvent.change(from, { target: { value: fromLocal } });
    fireEvent.blur(from);
    expect(from).toHaveValue(fromLocal);
    expect(to).toHaveValue('');

    // Simulate background refreshes while the user pauses between From and To.
    await act(async () => {
      resolveMeasured(false);
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(readMeasuredUsage).toHaveBeenCalledTimes(2);
    expect(from).toHaveValue(fromLocal);

    // Enter To in a separate render cycle; From must stay intact.
    fireEvent.change(to, { target: { value: toLocal } });
    expect(from).toHaveValue(fromLocal);
    expect(to).toHaveValue(toLocal);

    await user.click(screen.getByRole('button', { name: 'Apply usage filters' }));
    await waitFor(() =>
      expect(usageMetrics.create).toHaveBeenLastCalledWith(
        expect.objectContaining({
          from: Math.floor(Date.parse(utcDateTimeValue(fromLocal)) / 1000),
          to: Math.floor(Date.parse(utcDateTimeValue(toLocal)) / 1000),
        }),
        expect.anything(),
      ),
    );
    expect(from).toHaveValue(fromLocal);
    expect(to).toHaveValue(toLocal);
    expect(new URLSearchParams(window.location.search).get('range')).toBe('custom');
  });

  it('preserves From across pending report polling in Operations Sandboxes & usage before entering To and applying', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date('2026-11-30T00:00:00.000Z'));
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const client = operatorClient();
    const expiresAt = String(Math.floor(Date.now() / 1000) + 3600);
    const baseReport = {
      ...reportFixture(true, 'report-ops-pending'),
      scope: { principal: 'operator-1', admin: true },
      expires_at: expiresAt,
    };
    const pending = {
      ...baseReport,
      status: 'pending' as const,
      summary: null,
      retry_after_seconds: '1',
    };
    const ready = baseReport;
    client.adminUsageMetrics.create
      .mockResolvedValueOnce(pending)
      .mockImplementation(async (query: UsageMetricQuery) => ({
        ...reportFixture(true, 'report-ops-custom'),
        scope: { principal: 'operator-1', admin: true },
        expires_at: expiresAt,
        query: { ...reportFixture(true).query, ...query },
      }));
    client.adminUsageMetrics.report.mockResolvedValue(ready);

    window.history.replaceState(null, '', '/operations?tab=sandboxes');
    render(
      <Operations
        client={client}
        capabilities={['read_all_sandboxes']}
        principal={{ principal: 'operator-1', cacheKey: 'operator-1/custom-range' }}
      />,
    );
    await screen.findByText('Preparing usage report…');

    await chooseRange(user, 'Custom (up to 30 days)');
    const from = screen.getByLabelText('Usage range from') as HTMLInputElement;
    const to = screen.getByLabelText('Usage range to') as HTMLInputElement;

    const fromLocal = '2026-11-29T10:00';
    const toLocal = '2026-11-29T11:00';
    fireEvent.change(from, { target: { value: fromLocal } });
    fireEvent.blur(from);
    expect(from).toHaveValue(fromLocal);

    // Let the pending report poll complete and re-render the dashboard.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_500);
    });
    await screen.findByRole('button', { name: 'Research Sandbox' });
    expect(from).toHaveValue(fromLocal);

    fireEvent.change(to, { target: { value: toLocal } });
    expect(from).toHaveValue(fromLocal);
    expect(to).toHaveValue(toLocal);

    await user.click(screen.getByRole('button', { name: 'Apply usage filters' }));
    await waitFor(() =>
      expect(client.adminUsageMetrics.create).toHaveBeenLastCalledWith(
        expect.objectContaining({
          from: Math.floor(Date.parse(utcDateTimeValue(fromLocal)) / 1000),
          to: Math.floor(Date.parse(utcDateTimeValue(toLocal)) / 1000),
        }),
        expect.anything(),
      ),
    );
    expect(from).toHaveValue(fromLocal);
    expect(to).toHaveValue(toLocal);
  });

  describe.each(['owner', 'operations'] as const)('%s custom range resilience', (surface) => {
    function setup(selection: Selection = defaultSelection) {
      const api = metricsClient(surface === 'operations');
      const onApply = vi.fn();
      const element = (value: Selection) =>
        surface === 'owner' ? (
          <MetricFilters api={api} selection={value} admin={false} active onApply={onApply} />
        ) : (
          <OpsMetricFilters api={api} selection={value} active onApply={onApply} />
        );
      return { ...render(element(selection)), onApply, element };
    }

    it.each([
      ['direct .value + input', ['input'] as const],
      ['direct .value + change', ['change'] as const],
      ['direct .value + input and change', ['input', 'change'] as const],
    ])('retains From set via %s when To is entered in a separate cycle', async (_, events) => {
      const user = userEvent.setup();
      const view = setup();
      await chooseRange(user, 'Custom (up to 30 days)');
      const from = screen.getByLabelText('Usage range from') as HTMLInputElement;
      const to = screen.getByLabelText('Usage range to') as HTMLInputElement;

      directSetValue(from, '2026-11-29T01:00', events);
      expect(from).toHaveValue('2026-11-29T01:00');

      // Re-render with an equal selection object before entering To.
      view.rerender(view.element({ ...defaultSelection }));
      expect(from).toHaveValue('2026-11-29T01:00');

      fireEvent.change(to, { target: { value: '2026-11-29T02:00' } });
      expect(from).toHaveValue('2026-11-29T01:00');
      expect(to).toHaveValue('2026-11-29T02:00');

      await user.click(screen.getByRole('button', { name: 'Apply usage filters' }));
      expect(view.onApply).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          range: 'custom',
          from: utcDateTimeValue('2026-11-29T01:00'),
          to: utcDateTimeValue('2026-11-29T02:00'),
        }),
      );
    });

    it('preserves sibling values across reversed/over-30-day rejection, From edits, partial clear, and preset round-trip', async () => {
      const user = userEvent.setup();
      const view = setup();
      await chooseRange(user, 'Custom (up to 30 days)');
      const from = screen.getByLabelText('Usage range from') as HTMLInputElement;
      const to = screen.getByLabelText('Usage range to') as HTMLInputElement;

      // Same-tick updates merge both endpoints without stale closure overwrite.
      act(() => {
        fireEvent.change(from, { target: { value: '2020-01-05T08:00' } });
        fireEvent.change(to, { target: { value: '2020-01-04T08:00' } });
      });
      expect(from).toHaveValue('2020-01-05T08:00');
      expect(to).toHaveValue('2020-01-04T08:00');

      // Reversed range is rejected without clearing either entered endpoint.
      await user.click(screen.getByRole('button', { name: 'Apply usage filters' }));
      expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
      expect(from).toHaveValue('2020-01-05T08:00');
      expect(to).toHaveValue('2020-01-04T08:00');
      expect(view.onApply).not.toHaveBeenCalled();

      // Over-30-day range is also rejected without clearing either endpoint.
      fireEvent.change(to, { target: { value: '2020-03-05T08:00' } });
      await user.click(screen.getByRole('button', { name: 'Apply usage filters' }));
      expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
      expect(from).toHaveValue('2020-01-05T08:00');
      expect(to).toHaveValue('2020-03-05T08:00');

      // Clearing From (simulating partial input) preserves To.
      fireEvent.change(from, { target: { value: '' } });
      expect(from).toHaveValue('');
      expect(to).toHaveValue('2020-03-05T08:00');

      // Editing From after To keeps To intact and allows switching preset -> Custom.
      fireEvent.change(from, { target: { value: '2020-03-04T08:00' } });
      expect(from).toHaveValue('2020-03-04T08:00');
      expect(to).toHaveValue('2020-03-05T08:00');
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();

      await chooseRange(user, 'Last 7 days');
      await chooseRange(user, 'Custom (up to 30 days)');
      expect(screen.getByLabelText('Usage range from')).toHaveValue('2020-03-04T08:00');
      expect(screen.getByLabelText('Usage range to')).toHaveValue('2020-03-05T08:00');
    });
  });

  it('round-trips local datetime strings cleanly across 4-digit and partial early years', () => {
    for (const input of ['2026-11-29T01:00', '2020-01-03T14:35', '0002-11-29T01:00']) {
      expect(localDateTimeInput(utcDateTimeValue(input))).toBe(input);
    }
    expect(utcDateTimeValue('')).toBe('');
    expect(utcDateTimeValue('2026-02-31T01:00')).toBe('');
    expect(localDateTimeInput('invalid')).toBe('');
  });
});
