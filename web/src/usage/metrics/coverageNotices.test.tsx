import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import { describe, expect, it } from 'vitest';
import { formatCoverageNotice, formatCoverageNotices, formatSourceHealth } from './coverageNotices';
import { MetricSummary } from './MetricSummary';
import { reportFixture } from './fixtures.test-support';

describe('usage coverage notices formatting', () => {
  it('maps every known coverage reason code to stable administrator-facing copy', () => {
    expect(formatCoverageNotice('measurement_coverage_incomplete')).toBe(
      'Measurement coverage is incomplete.',
    );
    expect(formatCoverageNotice('allocation_history_incomplete')).toBe(
      'Allocation history is incomplete.',
    );
    expect(formatCoverageNotice('source_unavailable')).toBe('Measurement source is unavailable.');
    expect(formatCoverageNotice('no_finalized_samples')).toBe(
      'No finalized measurement samples are available for this period.',
    );
    expect(formatCoverageNotice('  MEASUREMENT_COVERAGE_INCOMPLETE  ')).toBe(
      'Measurement coverage is incomplete.',
    );
  });

  it('falls back to neutral copy for unknown codes and prototype keys without leaking raw tokens', () => {
    const fallback = 'Coverage details are incomplete for part of this report.';
    for (const unknown of [
      'unexpected_coverage_gap',
      'internal_backend_token',
      '',
      'constructor',
      'toString',
    ]) {
      const formatted = formatCoverageNotice(unknown);
      expect(formatted).toBe(fallback);
      if (unknown) expect(formatted).not.toContain(unknown);
    }
  });

  it('deduplicates repeated known and unknown notices while preserving order', () => {
    expect(
      formatCoverageNotices([
        'measurement_coverage_incomplete',
        'unknown_gap_a',
        'allocation_history_incomplete',
        'measurement_coverage_incomplete',
        'unknown_gap_b',
      ]),
    ).toEqual([
      'Measurement coverage is incomplete.',
      'Coverage details are incomplete for part of this report.',
      'Allocation history is incomplete.',
    ]);
  });

  it('maps source health codes cleanly without exposing raw snake_case tokens', () => {
    expect(formatSourceHealth('ok')).toBe('Healthy');
    expect(formatSourceHealth('complete')).toBe('Complete');
    expect(formatSourceHealth('partial')).toBe('Partial');
    expect(formatSourceHealth('pending')).toBe('Pending');
    expect(formatSourceHealth('stale')).toBe('Stale');
    expect(formatSourceHealth('unavailable')).toBe('Unavailable');
    expect(formatSourceHealth('source_unavailable')).toBe('Unavailable');
    expect(formatSourceHealth('unrecognized_health_token')).toBe('Unavailable');
    expect(formatSourceHealth('constructor')).toBe('Unavailable');
  });

  it('renders administrator-facing coverage notices and health status in MetricSummary', () => {
    const base = reportFixture(true);
    const { container } = render(
      <MetricSummary
        measured
        report={{
          ...base,
          source_health: 'source_unavailable',
          warnings: [
            'measurement_coverage_incomplete',
            'allocation_history_incomplete',
            'unmapped_warning_code',
          ],
          summary: {
            ...base.summary!,
            infrastructure: {
              ...base.summary!.infrastructure!,
              state: 'source_unavailable',
            },
          },
        }}
      />,
    );

    const list = screen.getByRole('list', { name: 'Usage report coverage notices' });
    expect(
      within(list)
        .getAllByRole('listitem')
        .map((item) => item.textContent),
    ).toEqual([
      'Measurement coverage is incomplete.',
      'Allocation history is incomplete.',
      'Coverage details are incomplete for part of this report.',
    ]);
    expect(screen.getByText(/Source health: Unavailable\./)).toBeVisible();
    expect(container.textContent).not.toMatch(/[a-z]+_[a-z]+/);
  });
});
