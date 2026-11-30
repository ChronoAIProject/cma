const COVERAGE_NOTICE_LABELS: Readonly<Record<string, string>> = {
  measurement_coverage_incomplete: 'Measurement coverage is incomplete.',
  allocation_history_incomplete: 'Allocation history is incomplete.',
  source_unavailable: 'Measurement source is unavailable.',
  no_finalized_samples: 'No finalized measurement samples are available for this period.',
};

const FALLBACK_COVERAGE_NOTICE = 'Coverage details are incomplete for part of this report.';

const SOURCE_HEALTH_LABELS: Readonly<Record<string, string>> = {
  ok: 'Healthy',
  complete: 'Complete',
  partial: 'Partial',
  pending: 'Pending',
  stale: 'Stale',
  unavailable: 'Unavailable',
  source_unavailable: 'Unavailable',
};

const FALLBACK_SOURCE_HEALTH = 'Unavailable';

export function formatCoverageNotice(code: string): string {
  const normalized = code.trim().toLowerCase();
  return Object.hasOwn(COVERAGE_NOTICE_LABELS, normalized)
    ? COVERAGE_NOTICE_LABELS[normalized]!
    : FALLBACK_COVERAGE_NOTICE;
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
  const normalized = status.trim().toLowerCase();
  return Object.hasOwn(SOURCE_HEALTH_LABELS, normalized)
    ? SOURCE_HEALTH_LABELS[normalized]!
    : FALLBACK_SOURCE_HEALTH;
}
