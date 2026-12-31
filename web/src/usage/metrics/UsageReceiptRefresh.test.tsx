import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { renderWithQueryClient as render } from '../../test/query';
import { MetricsDashboard } from './MetricsDashboard';
import { UsageReceiptPanel } from './UsageReceiptPanel';
import { localDateTimeInput } from './CustomRangeFields';
import { defaultSelection } from '../../data/usage/model';
import { metricsClient, reportFixture } from './testFixtures';

it.each(['unopened', 'open', 'collapsed', 'submitted'])(
  'uses the refreshed report period with an unedited receipt (%s, #5883)',
  async (state) => {
    const user = userEvent.setup();
    const receipt = vi.fn().mockResolvedValue({ schema_version: 1, receipt: null });
    const api = { ...metricsClient(), receipt };
    const firstEnd = Date.parse('2026-01-01T12:00:00Z') / 1000;
    const secondEnd = Date.parse('2026-01-01T14:00:00Z') / 1000;
    const report = (id: string, to: number) => ({
      ...reportFixture(false, id),
      effective_range: { from: firstEnd - 86400, to },
    });
    api.create.mockResolvedValue(report('report-first', firstEnd));
    render(
      <MetricsDashboard
        api={api}
        history={{ events: vi.fn() }}
        admin={false}
        selection={defaultSelection}
        onSelection={vi.fn()}
      />,
    );
    await user.click(await screen.findByRole('button', { name: 'Research Sandbox' }));
    const detail = screen.getByRole('region', { name: 'Sandbox usage details' });
    const toggle = await within(detail).findByRole('button', { name: 'Usage receipt' });
    if (state !== 'unopened') {
      await user.click(toggle);
      await within(detail).findByText(/No measured receipt/);
      if (state === 'collapsed') await user.click(toggle);
      if (state === 'submitted')
        await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
    }
    const readsBeforeRefresh = receipt.mock.calls.length;
    api.create.mockResolvedValue(report('report-second', secondEnd));
    await user.click(screen.getByRole('button', { name: 'Refresh usage' }));
    await waitFor(() =>
      expect(api.sandbox).toHaveBeenLastCalledWith('report-second', 'sbx-1', expect.anything()),
    );
    expect(screen.getByRole('region', { name: 'Sandbox usage details' })).toBe(detail);
    if (state === 'unopened' || state === 'collapsed') {
      expect(receipt).toHaveBeenCalledTimes(readsBeforeRefresh);
      await user.click(toggle);
    }
    const atMs = secondEnd * 1000 - 1;
    await waitFor(() =>
      expect(receipt).toHaveBeenLastCalledWith('sbx-1', expect.objectContaining({ atMs })),
    );
    expect(screen.getByLabelText('Time within period (local time)')).toHaveProperty(
      'valueAsNumber',
      Date.parse(`${localDateTimeInput(new Date(atMs).toISOString(), 'second')}Z`),
    );
    await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
    expect(receipt).toHaveBeenLastCalledWith('sbx-1', expect.objectContaining({ atMs }));
  },
);

it.each([false, true])(
  'preserves an edited receipt time across refresh (submitted=%s)',
  async (submitted) => {
    const user = userEvent.setup();
    const receipt = vi.fn().mockResolvedValue({ schema_version: 1, receipt: null });
    const api = { ...metricsClient(), receipt };
    const first = Date.parse('2026-01-01T12:00:00Z');
    const edited = Date.parse('2026-01-01T11:00:30Z');
    const view = (atMs: number) => (
      <UsageReceiptPanel api={api} sandbox="sbx-1" atMs={atMs} active />
    );
    const { rerender } = render(view(first));
    await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
    await screen.findByText(/No measured receipt/);
    const input = screen.getByLabelText('Time within period (local time)');
    const value = localDateTimeInput(new Date(edited).toISOString(), 'second');
    fireEvent.change(input, { target: { value } });
    if (submitted) await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
    const reads = receipt.mock.calls.length;
    rerender(view(first + 7200_000));
    expect(input).toHaveProperty('valueAsNumber', Date.parse(`${value}Z`));
    expect(receipt).toHaveBeenCalledTimes(reads);
    await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
    expect(receipt).toHaveBeenLastCalledWith('sbx-1', expect.objectContaining({ atMs: edited }));
  },
);
