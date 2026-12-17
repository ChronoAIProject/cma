import { fireEvent, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterAll, beforeAll, expect, it, vi } from 'vitest';
import { renderWithQueryClient as render } from '../../test/query';
import { UsageReceiptPanel } from './UsageReceiptPanel';
import { metricsClient } from './testFixtures';

beforeAll(() => vi.stubEnv('TZ', 'America/New_York'));
afterAll(() => vi.unstubAllEnvs());

it.each([
  ['2026-11-01T06:30:00.000Z', 300],
  ['2026-11-01T06:30:59.999Z', 300],
  ['2026-11-01T05:30:00.000Z', 240],
  ['2026-11-01T05:30:59.999Z', 240],
] as const)(
  'retains the exact instant %s on unchanged fall-back lookups (#5880)',
  async (instant, offset) => {
    const user = userEvent.setup();
    const atMs = Date.parse(instant);
    expect(new Date(atMs).getTimezoneOffset()).toBe(offset);
    expect(new Date(atMs).getHours()).toBe(1);
    const receipt = vi.fn().mockResolvedValue({ schema_version: 1, receipt: null });
    const api = { ...metricsClient(), receipt };
    render(<UsageReceiptPanel api={api} sandbox="sbx-1" atMs={atMs} active />);
    await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
    await screen.findByText(/No measured receipt/);
    expect(receipt).toHaveBeenLastCalledWith('sbx-1', expect.objectContaining({ atMs }));
    for (let attempt = 2; attempt <= 3; attempt++) {
      await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
      expect(receipt).toHaveBeenCalledTimes(attempt);
      expect(receipt).toHaveBeenLastCalledWith('sbx-1', expect.objectContaining({ atMs }));
    }
  },
);

it('looks up an explicitly edited time after opening in the second fall-back hour', async () => {
  const user = userEvent.setup();
  const receipt = vi.fn().mockResolvedValue({ schema_version: 1, receipt: null });
  const api = { ...metricsClient(), receipt };
  render(
    <UsageReceiptPanel
      api={api}
      sandbox="sbx-1"
      atMs={Date.parse('2026-11-01T06:30:00Z')}
      active
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
  await screen.findByText(/No measured receipt/);
  fireEvent.change(screen.getByLabelText('Time within period (local time)'), {
    target: { value: '2026-11-01T02:15:00' },
  });
  expect(receipt).toHaveBeenCalledOnce();
  await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
  expect(receipt).toHaveBeenLastCalledWith(
    'sbx-1',
    expect.objectContaining({ atMs: Date.parse('2026-11-01T07:15:00Z') }),
  );
});
