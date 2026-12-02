import { useState } from 'react';
import { screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { Operations } from '../../operator/Operations';
import { operatorClient } from '../../operator/testFixtures';
import { UsageDialog } from '../UsageDialog';
import { metricRow, metricsClient, reportFixture } from './testFixtures';

vi.mock('./MetricChart', () => ({ MetricChart: () => <p>Measured chart</p> }));

afterEach(() => window.history.replaceState(null, '', '/'));

function twoSandboxRows() {
  return [
    metricRow,
    {
      ...metricRow,
      sandbox_id: 'sbx-2',
      name: 'Build Sandbox',
    },
  ];
}

function personalUsageFixture() {
  const api = metricsClient(false);
  const rows = twoSandboxRows();
  api.create.mockResolvedValue({
    ...reportFixture(false),
    scope: { principal: 'owner-1', admin: false },
  });
  api.sandboxes.mockResolvedValue({
    report_id: 'report-one',
    as_of: metricRow.last_activity_at,
    items: rows,
    next: null,
    total_count: rows.length,
  });
  api.sandbox.mockImplementation(
    async (_reportId, sandboxId) => rows.find((row) => row.sandbox_id === sandboxId) ?? metricRow,
  );
  return {
    api,
    client: {
      readMeasuredUsage: vi.fn().mockResolvedValue(false),
      usageMetrics: api,
      usage: { events: vi.fn().mockResolvedValue({ items: [], next: null }) },
      agents: { list: vi.fn(), read: vi.fn() },
    },
  };
}

function UsageHost({
  client,
}: {
  readonly client: ReturnType<typeof personalUsageFixture>['client'];
}) {
  const [open, setOpen] = useState(false);
  return (
    <div>
      <button type="button" onClick={() => setOpen(true)}>
        Open usage
      </button>
      <UsageDialog
        client={client}
        open={open}
        onClose={() => setOpen(false)}
        principal={{ principal: 'owner-1', cacheKey: 'owner-1/epoch-1' }}
      />
    </div>
  );
}

it('closes only Sandbox usage details on first Escape, preserves Usage state and scroll, then closes Usage on second Escape', async () => {
  window.history.replaceState(null, '', '/usage?range=7d&status=active&sort=name&order=asc');
  const actor = userEvent.setup();
  const { api, client } = personalUsageFixture();
  render(<UsageHost client={client} />);

  const opener = screen.getByRole('button', { name: 'Open usage' });
  await actor.click(opener);
  const dialog = await screen.findByRole('dialog', { name: 'Your usage' });
  const modalBody = dialog.querySelector<HTMLElement>('.modal__body')!;
  modalBody.scrollTop = 240;

  const firstTrigger = await within(dialog).findByRole('button', { name: 'Research Sandbox' });
  const secondTrigger = within(dialog).getByRole('button', { name: 'Build Sandbox' });
  const initialCreateCalls = api.create.mock.calls.length;

  await actor.click(firstTrigger);
  let details = await within(dialog).findByRole('region', { name: 'Sandbox usage details' });
  expect(within(details).getByRole('button', { name: 'Close usage details' })).toHaveFocus();

  // Switching directly to a second Sandbox row updates the return-focus trigger.
  await actor.click(secondTrigger);
  details = await within(dialog).findByRole('region', { name: 'Sandbox usage details' });
  await within(details).findByRole('heading', { name: 'Build Sandbox' });
  expect(within(details).getByRole('button', { name: 'Close usage details' })).toHaveFocus();

  // First Escape closes only the inner details section and returns focus to the exact trigger.
  await actor.keyboard('{Escape}');
  expect(
    within(dialog).queryByRole('region', { name: 'Sandbox usage details' }),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('dialog', { name: 'Your usage' })).toBeVisible();
  expect(secondTrigger).toHaveFocus();
  expect(modalBody.scrollTop).toBe(240);
  expect(window.location.search).toBe('?range=7d&status=active&sort=name&order=asc');
  expect(api.create).toHaveBeenCalledTimes(initialCreateCalls);

  // Closing via the explicit button also restores focus to the trigger without scrolling.
  await actor.click(firstTrigger);
  details = await within(dialog).findByRole('region', { name: 'Sandbox usage details' });
  await actor.click(within(details).getByRole('button', { name: 'Close usage details' }));
  expect(
    within(dialog).queryByRole('region', { name: 'Sandbox usage details' }),
  ).not.toBeInTheDocument();
  expect(firstTrigger).toHaveFocus();
  expect(modalBody.scrollTop).toBe(240);

  // Opening details and focusing the dialog shell still closes details before the outer dialog.
  await actor.click(firstTrigger);
  await within(dialog).findByRole('region', { name: 'Sandbox usage details' });
  dialog.focus();
  await actor.keyboard('{Escape}');
  expect(
    within(dialog).queryByRole('region', { name: 'Sandbox usage details' }),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('dialog', { name: 'Your usage' })).toBeVisible();
  expect(firstTrigger).toHaveFocus();

  // Second Escape closes Your usage and restores focus to the Usage opener.
  await actor.keyboard('{Escape}');
  await waitFor(() =>
    expect(screen.queryByRole('dialog', { name: 'Your usage' })).not.toBeInTheDocument(),
  );
  expect(opener).toHaveFocus();
});

it('keeps Escape layered across an open sort picker, Sandbox usage details, and Your usage dialog', async () => {
  const actor = userEvent.setup();
  const { client } = personalUsageFixture();
  render(<UsageHost client={client} />);

  const opener = screen.getByRole('button', { name: 'Open usage' });
  await actor.click(opener);
  const dialog = await screen.findByRole('dialog', { name: 'Your usage' });
  const rowTrigger = await within(dialog).findByRole('button', { name: 'Research Sandbox' });

  await actor.click(rowTrigger);
  await within(dialog).findByRole('region', { name: 'Sandbox usage details' });

  const sortPicker = within(dialog).getByRole('button', { name: 'Sort usage inventory' });
  await actor.click(sortPicker);
  expect(screen.getByRole('listbox', { name: 'Sort usage inventory' })).toBeVisible();

  // 1st Escape: closes only the sort picker.
  await actor.keyboard('{Escape}');
  await waitFor(() =>
    expect(screen.queryByRole('listbox', { name: 'Sort usage inventory' })).not.toBeInTheDocument(),
  );
  await waitFor(() => expect(sortPicker).toHaveFocus());
  expect(within(dialog).getByRole('region', { name: 'Sandbox usage details' })).toBeVisible();
  expect(screen.getByRole('dialog', { name: 'Your usage' })).toBeVisible();

  // 2nd Escape: closes only Sandbox usage details and returns focus to the row trigger.
  await actor.keyboard('{Escape}');
  expect(
    within(dialog).queryByRole('region', { name: 'Sandbox usage details' }),
  ).not.toBeInTheDocument();
  expect(rowTrigger).toHaveFocus();
  expect(screen.getByRole('dialog', { name: 'Your usage' })).toBeVisible();

  // 3rd Escape: closes Your usage and returns focus to the opener.
  await actor.keyboard('{Escape}');
  await waitFor(() =>
    expect(screen.queryByRole('dialog', { name: 'Your usage' })).not.toBeInTheDocument(),
  );
  expect(opener).toHaveFocus();
});

it('handles Escape and trigger focus restoration in Operations Usage without preempting a nested modal', async () => {
  const actor = userEvent.setup();
  const client = operatorClient();
  const rows = twoSandboxRows();
  client.adminUsageMetrics.sandboxes.mockResolvedValue({
    report_id: 'report-one',
    as_of: metricRow.last_activity_at,
    items: rows,
    next: null,
    total_count: rows.length,
  });
  client.adminUsageMetrics.sandbox.mockImplementation(
    async (_reportId, sandboxId) => rows.find((row) => row.sandbox_id === sandboxId) ?? metricRow,
  );
  render(<Operations client={client} capabilities={['read_all_sandboxes']} />);

  const rowTrigger = await screen.findByRole('button', { name: 'Build Sandbox' });
  await actor.click(rowTrigger);
  const detail = await screen.findByRole('region', { name: 'Sandbox usage details' });
  await within(detail).findByRole('heading', { name: 'Build Sandbox' });

  // Opening Runtime details modal from inside MetricDetail keeps modal Escape first.
  const runtimeTrigger = within(detail).getByRole('button', {
    name: 'Runtime details for Build Sandbox',
  });
  await actor.click(runtimeTrigger);
  expect(await screen.findByRole('dialog', { name: 'Sandbox details' })).toBeVisible();

  // 1st Escape: closes only the Runtime details modal; Sandbox usage details stays open.
  await actor.keyboard('{Escape}');
  await waitFor(() =>
    expect(screen.queryByRole('dialog', { name: 'Sandbox details' })).not.toBeInTheDocument(),
  );
  expect(runtimeTrigger).toHaveFocus();
  expect(screen.getByRole('region', { name: 'Sandbox usage details' })).toBeVisible();

  // 2nd Escape: closes Sandbox usage details and restores focus to the exact row trigger.
  await actor.keyboard('{Escape}');
  expect(screen.queryByRole('region', { name: 'Sandbox usage details' })).not.toBeInTheDocument();
  expect(rowTrigger).toHaveFocus();

  // Closing via Close usage details button also returns focus to the row trigger.
  await actor.click(rowTrigger);
  const reopened = await screen.findByRole('region', { name: 'Sandbox usage details' });
  await actor.click(within(reopened).getByRole('button', { name: 'Close usage details' }));
  expect(screen.queryByRole('region', { name: 'Sandbox usage details' })).not.toBeInTheDocument();
  expect(rowTrigger).toHaveFocus();
});
