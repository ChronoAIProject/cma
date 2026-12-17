import type { ActivityCoverage } from '@cma/client';
import { Timestamp } from './records';

export function ActivityCoverageNote({ coverage }: { readonly coverage?: ActivityCoverage }) {
  return (
    <aside aria-label="Activity coverage and retention">
      <p>
        {coverage?.status === 'partial'
          ? 'Request audit coverage is partial.'
          : 'Request audit coverage is unverified.'}
      </p>
      {coverage === undefined ? null : (
        <>
          <p>
            Configured retention is {coverage.retention_days} days. The policy window starts at{' '}
            <Timestamp value={coverage.policy_retained_from} /> (SGT).
          </p>
          <p>
            {coverage.effective_retention_verified
              ? 'The storage expiration policy has been verified. Expiration runs asynchronously.'
              : 'Effective storage retention is unverified.'}
          </p>
          {coverage.gaps.includes('retention_boundary') ? (
            <p>The selected dates reach before the policy window. Some records may have expired.</p>
          ) : null}
        </>
      )}
    </aside>
  );
}
