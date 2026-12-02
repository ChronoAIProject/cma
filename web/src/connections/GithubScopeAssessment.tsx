import { AsyncStatus } from '../ui/AsyncStatus';
import type { ConnectionTarget, GitHubScopeRequest } from './client';
import { useGithubConnectionReport } from './useGithubConnectionReport';

export const repositoryOperationLabel: Record<GitHubScopeRequest['github_operation'], string> = {
  public_repository_write: 'Make changes to public repositories',
  private_repository_read: 'Read a private repository',
};

const scopeLabels = {
  satisfied: 'Required GitHub scopes verified.',
  insufficient: 'This connection is missing a required GitHub scope.',
  unknown: 'GitHub scopes could not be verified.',
  unsupported: 'This connection does not support a GitHub scope check.',
};

const resourceLabels = {
  not_checked: 'Not checked',
  verified: 'Verified',
  unavailable: 'Unavailable',
  unknown: 'Could not be verified',
};

export function GitHubScopeAssessment({
  owner,
  target,
  scope,
}: {
  readonly owner: string;
  readonly target: ConnectionTarget;
  readonly scope: GitHubScopeRequest;
}) {
  const { report } = useGithubConnectionReport(owner, target, scope);
  if (report.kind === 'loading')
    return (
      <AsyncStatus as="p" live="polite">
        Checking GitHub permissions…
      </AsyncStatus>
    );
  const assessment =
    report.source === 'projection' && report.canPreview ? report.assessment : undefined;
  if (
    !assessment ||
    assessment.connection_id !== scope.github_connection_id ||
    assessment.operation !== scope.github_operation
  )
    return (
      <AsyncStatus as="p" live="polite">
        GitHub permissions could not be checked for this connection.
      </AsyncStatus>
    );
  return (
    <AsyncStatus as="div" live="polite">
      <p>{scopeLabels[assessment.scope_status]}</p>
      {assessment.accepted_scope_sets.length > 0 ? (
        <p>
          Accepted scopes ·{' '}
          {assessment.accepted_scope_sets.map((set) => set.join(' + ')).join(' or ')}
        </p>
      ) : null}
      <p>Repository access · {resourceLabels[assessment.repository_status]}</p>
      <p>Ref access · {resourceLabels[assessment.reference_status]}</p>
    </AsyncStatus>
  );
}
