import { screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import type { UsageMetricRow } from '@cma/client';
import { Sandboxes } from './Sandboxes';
import { operatorClient } from './testFixtures';
import { metricRow, reportFixture } from '../usage/metrics/testFixtures';

// The page keeps its tab and filters in the address.
beforeEach(() => window.history.replaceState(null, '', '/operations'));

function buildInventoryRows(): readonly UsageMetricRow[] {
  return [
    {
      ...metricRow,
      sandbox_id: 'sbx_00000000000000001111aaaa',
      name: 'Research Sandbox',
      agent_count: 1,
      allocated_period: {
        ...metricRow.allocated_period,
        complete: false,
        unknown_seconds: '3600',
      },
    },
    {
      ...metricRow,
      sandbox_id: 'sbx_00000000000000002222bbbb',
      name: 'Research Sandbox',
      agent_count: 1,
      allocated_period: {
        ...metricRow.allocated_period,
        complete: false,
        unknown_seconds: '7200',
      },
    },
    {
      ...metricRow,
      sandbox_id: 'sbx_00000000000000003333cccc',
      name: 'Build Sandbox',
      agent_count: 1,
      allocated_period: {
        ...metricRow.allocated_period,
        complete: false,
        unknown_seconds: '0',
      },
    },
    {
      ...metricRow,
      sandbox_id: 'sbx_00000000000000004444dddd',
      name: '',
      agent_count: 2,
      allocated_period: {
        ...metricRow.allocated_period,
        complete: true,
        unknown_seconds: '0',
      },
    },
  ];
}

function assertUniqueInventoryControlNames(table: HTMLElement) {
  const buttons = within(table).getAllByRole('button');
  const buttonNames = buttons.map((button) =>
    (button.getAttribute('aria-label') ?? button.textContent ?? '').trim(),
  );
  expect(new Set(buttonNames).size).toBe(buttonNames.length);

  const summaries = [...table.querySelectorAll('summary')];
  const summaryNames = summaries.map((summary) =>
    (summary.getAttribute('aria-label') ?? summary.textContent ?? '').trim(),
  );
  expect(new Set(summaryNames).size).toBe(summaryNames.length);

  for (const summary of summaries) {
    const visible = (summary.textContent ?? '').trim();
    const label = summary.getAttribute('aria-label');
    expect(label).toBeTruthy();
    // WCAG 2.5.3 Label in Name: accessible name starts with the concise visible label.
    expect(label!.startsWith(visible)).toBe(true);
  }
}

describe('Operations Sandboxes row control accessible names (#4922)', () => {
  it('exposes unique Label-in-Name accessible names for repeated Copy, Details, Runtime details, and Retire controls', async () => {
    const client = operatorClient();
    const rows = buildInventoryRows();
    client.adminUsageMetrics.sandboxes.mockResolvedValue({
      report_id: 'report-one',
      as_of: 1,
      items: rows,
      next: null,
      total_count: rows.length,
    });
    const user = userEvent.setup();
    render(<Sandboxes client={client} canControl />);

    const table = await screen.findByRole('table', { name: 'Sandbox inventory' });
    await within(table).findByRole('button', { name: 'Details for Build Sandbox' });
    expect(within(table).queryByRole('button', { name: /Retire/ })).toBeNull();

    const expectedIdentities = [
      'Research Sandbox (1111aaaa)',
      'Research Sandbox (2222bbbb)',
      'Build Sandbox',
      'Unnamed Sandbox (4444dddd)',
    ];

    for (const identity of expectedIdentities) {
      const expand = within(table).getByRole('button', { name: 'Details for ' + identity });
      expect(expand).toHaveAttribute('aria-expanded', 'false');
      await user.click(expand);
      expect(
        within(table).getByRole('button', { name: 'Details for ' + identity }),
      ).toHaveAttribute('aria-expanded', 'true');
      const card = within(
        await screen.findByRole('dialog', { name: 'Sandbox details for ' + identity }),
      );
      for (const label of ['Sandbox ID', 'Owner ID', 'runtime image']) {
        expect(
          card.getByRole('button', { name: 'Copy ' + label + ' for ' + identity }),
        ).toBeInTheDocument();
      }
      expect(card.getByRole('button', { name: 'Retire ' + identity })).toHaveTextContent('Retire');
      expect(
        card.getByRole('button', { name: 'Runtime details for ' + identity }),
      ).toHaveTextContent('Runtime details');
      expect(card.queryByText(/Coverage verified|Missing intervals/)).not.toBeInTheDocument();
      await user.keyboard('{Escape}');
      expect(expand).toHaveAttribute('aria-expanded', 'false');
    }

    for (const [index, identity] of expectedIdentities.entries()) {
      const row = within(table).getByRole('button', { name: identity }).closest('tr')!;
      expect(within(row).getAllByRole('cell')[3]).toHaveTextContent(
        index === 3 ? '2 Agents' : '1 Agent',
      );
    }

    assertUniqueInventoryControlNames(table);
    await user.click(
      within(table).getByRole('button', { name: 'Details for Research Sandbox (2222bbbb)' }),
    );

    // Activating Retire for the second colliding Sandbox opens confirmation for its exact ID.
    await user.click(screen.getByRole('button', { name: 'Retire Research Sandbox (2222bbbb)' }));
    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveTextContent('sbx_00000000000000002222bbbb');
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
  });

  it('preserves unique row-control names across sorting, pagination, and report refresh', async () => {
    const client = operatorClient();
    const pageOne = buildInventoryRows();
    const pageTwo: readonly UsageMetricRow[] = [
      {
        ...metricRow,
        sandbox_id: 'sbx_00000000000000005555eeee',
        name: 'Shared Batch',
        agent_count: 1,
      },
      {
        ...metricRow,
        sandbox_id: 'sbx_00000000000000006666ffff',
        name: 'Shared Batch',
        agent_count: 1,
      },
    ];
    let reportCount = 0;
    client.adminUsageMetrics.create.mockImplementation(async () => {
      reportCount += 1;
      return reportFixture(true, `report-${String(reportCount)}`);
    });
    client.adminUsageMetrics.sandboxes.mockImplementation(async (reportId, options) => {
      if (options?.cursor === `${reportId}:page-2`) {
        return { report_id: reportId, as_of: 1, items: pageTwo, next: null, total_count: 6 };
      }
      const items = options?.order === 'asc' ? [...pageOne].reverse() : pageOne;
      return { report_id: reportId, as_of: 1, items, next: `${reportId}:page-2`, total_count: 6 };
    });

    const user = userEvent.setup();
    render(<Sandboxes client={client} canControl />);
    const table = await screen.findByRole('table', { name: 'Sandbox inventory' });
    await user.click(
      await within(table).findByRole('button', { name: 'Details for Research Sandbox (1111aaaa)' }),
    );
    await screen.findByRole('button', { name: 'Retire Research Sandbox (1111aaaa)' });
    assertUniqueInventoryControlNames(table);

    // Sort by Sandbox name ascending -> order reverses, identities remain deterministic & unique.
    await user.click(screen.getByRole('button', { name: 'Sort by Sandbox ascending' }));
    await waitFor(() =>
      expect(client.adminUsageMetrics.sandboxes).toHaveBeenLastCalledWith(
        'report-1',
        expect.objectContaining({ sort: 'name', order: 'asc' }),
      ),
    );
    await user.click(
      await within(table).findByRole('button', { name: 'Details for Research Sandbox (2222bbbb)' }),
    );
    await screen.findByRole('button', { name: 'Retire Research Sandbox (2222bbbb)' });
    assertUniqueInventoryControlNames(table);

    // Pagination -> page 2 has its own colliding names disambiguated uniquely.
    await user.click(screen.getByRole('button', { name: 'Next usage page' }));
    await user.click(
      await within(table).findByRole('button', { name: 'Details for Shared Batch (5555eeee)' }),
    );
    await screen.findByRole('button', { name: 'Retire Shared Batch (5555eeee)' });
    await user.click(
      within(table).getByRole('button', { name: 'Details for Shared Batch (6666ffff)' }),
    );
    await screen.findByRole('button', { name: 'Retire Shared Batch (6666ffff)' });
    expect(
      screen.queryByRole('button', { name: 'Retire Shared Batch (5555eeee)' }),
    ).not.toBeInTheDocument();
    assertUniqueInventoryControlNames(table);

    // Report refresh -> freshly loaded report preserves unique row-control names.
    await user.click(screen.getByRole('button', { name: 'Refresh usage' }));
    await waitFor(() => expect(reportCount).toBe(2));
    await waitFor(() =>
      expect(client.adminUsageMetrics.sandboxes).toHaveBeenLastCalledWith(
        'report-2',
        expect.objectContaining({ cursor: 'report-2:page-2', sort: 'name', order: 'asc' }),
      ),
    );
    const refreshedTable = await screen.findByRole('table', {
      name: 'Sandbox inventory',
    });
    await user.click(
      await within(refreshedTable).findByRole('button', {
        name: 'Details for Shared Batch (5555eeee)',
      }),
    );
    await screen.findByRole('button', {
      name: 'Retire Shared Batch (5555eeee)',
    });
    expect(screen.getByText(/50 per page · page 2$/)).toBeVisible();
    assertUniqueInventoryControlNames(refreshedTable);
  });
});
