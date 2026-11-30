import './AllocationCoverageStatus.css';
import { Badge } from '../../ui/Badge';
import {
  allocationCoverage,
  type AllocationCoverageEvidence,
  type AllocationScope,
} from './allocationCoverage';

export function AllocationCoverageStatus({
  value,
  scope,
  context,
}: {
  readonly value: AllocationCoverageEvidence;
  readonly scope: AllocationScope;
  readonly context?: string;
}) {
  const history = allocationCoverage(value, scope);
  return (
    <div className="usage-allocation-coverage">
      <details>
        <summary aria-label={context ? `${history.label} for ${context}` : undefined}>
          <Badge tone={history.coverage === 'complete' ? 'neutral' : 'warning'} wrap>
            {history.label}
          </Badge>
        </summary>
        <p>{history.description}</p>
      </details>
      {history.coverage === 'missing' && (
        <span>
          {history.missingDurationLabel}: {history.missingDuration}
        </span>
      )}
      {history.projection && <span>{history.projection}</span>}
    </div>
  );
}

export function AllocationCoverageNote({
  value,
  scope,
  detail,
}: {
  readonly value: AllocationCoverageEvidence;
  readonly scope: string;
  readonly detail?: string;
}) {
  const history = allocationCoverage(value, 'sandboxes');
  return (
    <div className="usage-metric-coverage" role="note" aria-label={`${scope} coverage`}>
      <p>
        {scope}: {history.label}. {history.description}
      </p>
      {detail && <p>{detail}</p>}
      {history.projection && <p>{history.projection}</p>}
    </div>
  );
}
