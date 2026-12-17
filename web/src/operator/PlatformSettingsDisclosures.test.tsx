import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { PlatformSettings } from './PlatformSettings';
import { testBudget } from '../test/spendTestFixtures';
import { operatorClient, settings, stored } from './testFixtures';

const EXPECTED_DETAILS_NAMES = [
  'Spend controls details',
  'Cloud metering details',
  'Default owner policy details',
  'Owner overrides details',
  'Request models details',
] as const;

function accessibleSummaryName(summary: HTMLElement): string {
  return (summary.getAttribute('aria-label') ?? summary.textContent ?? '').trim();
}

describe('platform settings disclosure accessible names', () => {
  it('gives every Details disclosure a unique section-scoped name while keeping visible text concise', async () => {
    const client = operatorClient();
    const { container } = render(<PlatformSettings client={client} />);
    await screen.findByRole('navigation', { name: 'Settings overview' });

    const summaries = Array.from(
      container.querySelectorAll<HTMLButtonElement>(
        '.operator-setting-card button[aria-haspopup="dialog"]',
      ),
    );
    const detailsSummaries = summaries.filter(
      (summary) => (summary.textContent ?? '').trim() === 'Details',
    );

    expect(detailsSummaries).toHaveLength(EXPECTED_DETAILS_NAMES.length);
    const names = detailsSummaries.map(accessibleSummaryName);
    expect(names).toEqual([...EXPECTED_DETAILS_NAMES]);
    expect(new Set(names).size).toBe(EXPECTED_DETAILS_NAMES.length);

    for (const summary of detailsSummaries) {
      const visible = (summary.textContent ?? '').trim();
      const accessible = accessibleSummaryName(summary);
      expect(visible).toBe('Details');
      expect(accessible.toLowerCase()).toContain(visible.toLowerCase());
    }
  });

  it('keeps Details and Configured values disclosures unique and accurate after configuring and saving settings', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const budget = {
      ...structuredClone(testBudget),
      owners: [
        { owner: 'fixture-owner', policy: { ...testBudget.default_policy!, turn_limit: 60 } },
      ],
      request_models: [{ model: 'fixture-model', input_overhead_tokens: 16 }],
    };
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      model_request_budget_writes_available: true,
      platform_spend_writes_available: true,
      settings: { ...settings, model_budget: budget },
    });
    client.admin.replaceSettings.mockImplementation(async (body) => ({
      revision: body.expected_revision + 1,
      settings: body.settings,
      model_budget_writes_available: true,
      model_request_budget_writes_available: true,
      platform_spend_writes_available: true,
    }));

    const { container } = render(<PlatformSettings client={client} />);
    await screen.findByRole('navigation', { name: 'Settings overview' });

    const spendCard = screen.getByRole('region', { name: 'Spend controls' });
    await user.click(within(spendCard).getByRole('button', { name: 'Edit Spend controls' }));
    await user.click(within(spendCard).getByLabelText('Enable spend controls'));
    await user.click(screen.getByRole('button', { name: 'Save settings' }));
    await screen.findByText('Settings saved at revision 5.');

    const summaries = Array.from(
      container.querySelectorAll<HTMLButtonElement>(
        '.operator-setting-card button[aria-haspopup="dialog"]',
      ),
    );
    const allNames = summaries.map(accessibleSummaryName);
    expect(new Set(allNames).size).toBe(allNames.length);

    const detailsNames = summaries
      .filter((summary) => (summary.textContent ?? '').trim() === 'Details')
      .map(accessibleSummaryName);
    expect(detailsNames).toEqual([...EXPECTED_DETAILS_NAMES]);

    const configuredNames = summaries
      .filter((summary) => (summary.textContent ?? '').trim() === 'Configured values')
      .map(accessibleSummaryName);
    expect(configuredNames).toEqual([
      'Owner overrides configured values',
      'Request models configured values',
    ]);

    for (const summary of summaries) {
      const visible = (summary.textContent ?? '').trim();
      const accessible = accessibleSummaryName(summary);
      expect(accessible.toLowerCase()).toContain(visible.toLowerCase());
    }
  });
});
