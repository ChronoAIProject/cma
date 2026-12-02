import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import { describe, expect, it, vi } from 'vitest';
import { reportFixture } from '../usage/metrics/fixtures.test-support';
import { Sandboxes } from './Sandboxes';
import { operatorClient } from './testFixtures';

vi.mock('../usage/metrics/MetricChart', () => ({
  MetricChart: ({ series }: { series: { metric: string } }) => (
    <section aria-label={`${series.metric} chart`} />
  ),
}));

describe('operations usage coverage notices', () => {
  it('translates known and unknown backend coverage reason tokens into administrator-facing copy', async () => {
    const client = operatorClient();
    client.readMeasuredUsage.mockResolvedValue(true);
    const base = reportFixture(true);
    client.adminUsageMetrics.create.mockResolvedValue({
      ...base,
      report_complete: false,
      source_health: 'source_unavailable',
      warnings: [
        'measurement_coverage_incomplete',
        'allocation_history_incomplete',
        'source_unavailable',
        'no_finalized_samples',
        'future_unrecognized_reason_code',
      ],
      summary: {
        ...base.summary!,
        infrastructure: {
          ...base.summary!.infrastructure!,
          state: 'source_unavailable',
        },
      },
    });

    const { container } = render(<Sandboxes client={client} canControl={false} />);

    const notices = await screen.findByRole('list', { name: 'Usage report coverage notices' });
    const items = within(notices)
      .getAllByRole('listitem')
      .map((item) => item.textContent?.trim());

    expect(items).toEqual([
      'Measurement coverage is incomplete.',
      'Allocation history is incomplete.',
      'Measurement source is unavailable.',
      'No finalized measurement samples are available for this period.',
      'Coverage details are incomplete for part of this report.',
    ]);

    expect(screen.getByText(/Source health: Unavailable\./)).toBeVisible();
    const pageText = container.textContent ?? '';
    for (const rawToken of [
      'measurement_coverage_incomplete',
      'allocation_history_incomplete',
      'source_unavailable',
      'no_finalized_samples',
      'future_unrecognized_reason_code',
    ]) {
      expect(pageText).not.toContain(rawToken);
    }
  });
});
