import { defineVocabulary } from '../../vocabulary/catalog';

const coverageNotices = defineVocabulary(
  {
    measurement_coverage_incomplete: 'Measurement coverage is incomplete.',
    allocation_history_incomplete: 'Allocation history is incomplete.',
    source_unavailable: 'Measurement source is unavailable.',
    no_finalized_samples: 'No finalized measurement samples are available for this period.',
  },
  'Coverage details are incomplete for part of this report.',
);

const sourceHealth = defineVocabulary(
  {
    ok: 'Healthy',
    complete: 'Complete',
    partial: 'Partial',
    pending: 'Pending',
    stale: 'Stale',
    unavailable: 'Unavailable',
    source_unavailable: 'Unavailable',
  },
  'Unavailable',
);

export function formatCoverageNotice(code: string): string {
  return coverageNotices.fromWire(code.trim().toLowerCase());
}

export function formatCoverageNotices(warnings: readonly string[]): readonly string[] {
  const notices: string[] = [];
  const seen = new Set<string>();
  for (const warning of warnings) {
    const notice = formatCoverageNotice(warning);
    if (!seen.has(notice)) {
      seen.add(notice);
      notices.push(notice);
    }
  }
  return notices;
}

export function formatSourceHealth(status: string): string {
  return sourceHealth.fromWire(status.trim().toLowerCase());
}
