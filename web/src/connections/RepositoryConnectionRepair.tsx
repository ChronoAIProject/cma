import { useEffect, useRef } from 'react';
import type {
  RepositoryAccessRefusal,
  RepositoryScopeRepair,
} from '../api-client/agents/lifecycle';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import type { ConnectionReport, ConnectionTarget } from './client';
import { GitHubConnectionCard } from './GithubConnectionCard';
import { githubManagementUrl } from './githubConnectionSchema';
import { useGithubConnectionReport } from './useGithubConnectionReport';

export function needsManualGitHubRepair(report: ConnectionReport): boolean {
  return report.services.some(
    (row) =>
      row.service === 'api-github' && row.connection_mode === 'manual' && row.state !== 'satisfied',
  );
}

interface Props {
  readonly target: ConnectionTarget;
  readonly owner: string;
  readonly repository_access?: RepositoryAccessRefusal;
  readonly repository_scope_repair?: RepositoryScopeRepair;
  readonly pending: boolean;
  readonly onRecheck: () => void;
}

const refusalText: Record<RepositoryAccessRefusal, string> = {
  verification_unavailable: 'GitHub repository access could not be verified',
  insufficient_scope: 'The selected GitHub connection needs additional permissions',
  missing_connection: 'A GitHub connection is needed for this repository',
  repository_unavailable:
    'The selected GitHub connection cannot access this repository for the requested operation',
  reference_unavailable: 'The selected GitHub connection cannot read this ref',
  runtime_unsupported: 'This runtime does not support verified GitHub repository access',
};

export function RepositoryConnectionRepair({
  target,
  owner,
  repository_access: reason,
  repository_scope_repair: repair,
  pending,
  onRecheck,
}: Props) {
  const exact = repair && githubManagementUrl(repair.manage_url, repair.connection_id);
  const inventory = useGithubConnectionReport(
    reason === 'runtime_unsupported' ? undefined : owner,
    target,
  );
  const { refresh } = inventory;
  const recheck = useRef(false);
  useEffect(() => {
    if (pending || !recheck.current) return;
    recheck.current = false;
    // A repeated refusal can keep the same target while permissions change.
    refresh();
  }, [pending, refresh]);

  return (
    <Alert tone="warning" title="Check GitHub access for this task">
      <div className="github-connection-card">
        <p>{refusalText[reason ?? 'verification_unavailable']}.</p>
        <p>Your original task, repository and ref are saved.</p>
        {reason === 'insufficient_scope' && repair ? (
          <>
            <p>
              {repair.operation === 'public_repository_write'
                ? 'This connection needs permission to make changes to public repositories'
                : 'This connection needs access to private repositories'}{' '}
              (<code>{repair.required_scope}</code>).
            </p>
            {repair.operation === 'private_repository_read' ? (
              <p>GitHub’s repo scope grants broader access than reading this repository.</p>
            ) : null}
            {exact ? (
              <a href={exact} target="_blank" rel="noopener noreferrer">
                Manage permissions in NyxID (opens in a new tab)
              </a>
            ) : null}
          </>
        ) : null}
        {reason !== 'runtime_unsupported' ? (
          <GitHubConnectionCard
            owner={owner}
            target={target}
            operation={repair?.operation}
            connectionReport={inventory}
            repositoryRecovery
          />
        ) : null}
        <Button
          size="sm"
          variant="outline"
          placement="github-connection-card__continue"
          disabled={pending}
          onClick={() => {
            recheck.current = true;
            onRecheck();
          }}
        >
          Recheck and continue original task
        </Button>
      </div>
    </Alert>
  );
}
