import { AsyncStatus } from '../ui/AsyncStatus';
import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import type { ConnectionTarget, GitHubScopeRequest } from './client';
import { GitHubScopeAssessment, repositoryOperationLabel } from './GithubScopeAssessment';
import type { GitHubConnectionReport } from './githubConnectionProjection';
import {
  connectionLabel,
  currentGitHubBinding,
  githubApprovalAvailability,
  hasSharedGitHubAccount,
} from './githubConnectionPresenter';
import type { GitHubConnection } from './githubConnectionSchema';
import { useGithubConnectionReport } from './useGithubConnectionReport';
import './GithubConnectionCard.css';

type Selection = {
  readonly id?: string;
  readonly disabled: boolean;
  readonly onSelect: (id: string) => void;
  readonly onRefresh: () => void;
};

interface Props {
  readonly owner: string;
  readonly target: ConnectionTarget;
  readonly currentId?: string | null;
  readonly decision?: { readonly kind: 'confirming' | 'applying'; readonly id: string };
  readonly selection?: Selection;
  readonly repositoryRecovery?: boolean;
  readonly operation?: GitHubScopeRequest['github_operation'];
  readonly connectionReport?: ReturnType<typeof useGithubConnectionReport>;
}

export function GitHubConnectionCard(props: Props) {
  const key = JSON.stringify([props.owner, props.target, props.operation]);
  return props.connectionReport ? (
    <ConnectionCard key={key} {...props} data={props.connectionReport} />
  ) : (
    <ReadConnectionCard key={key} {...props} />
  );
}

function ReadConnectionCard(props: Props) {
  const data = useGithubConnectionReport(props.owner, props.target);
  return <ConnectionCard {...props} data={data} />;
}

function ConnectionCard({
  owner,
  target,
  currentId,
  decision,
  selection,
  repositoryRecovery,
  operation,
  data: { report, refresh },
}: Props & { readonly data: ReturnType<typeof useGithubConnectionReport> }) {
  const heading = useId();
  const [preview, setPreview] = useState<{
    scope: GitHubScopeRequest;
    report: GitHubConnectionReport;
    attempt: number;
  }>();
  const refreshButton = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const button = refreshButton.current;
    // Removing the rows during a refresh can clamp the dialog's scroll position.
    if (button?.matches(':focus')) {
      button.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    }
  }, [report]);
  const rows = report.kind === 'available' ? report.rows : [];
  const reference = (id: string) => {
    const row = rows.find((connection) => connection.id === id);
    return row ? connectionLabel(row, rows) : `Connection …${id.slice(-6)}`;
  };
  const binding = currentGitHubBinding(report, currentId);
  const applyingId =
    binding.pendingId ??
    (decision?.kind === 'applying' && decision.id !== binding.appliedId ? decision.id : undefined);
  const canPreview =
    operation && report.kind !== 'loading' && report.source === 'projection' && report.canPreview;
  const sharedRows = (
    <ConnectionRows
      rows={rows}
      name={heading}
      currentId={binding.appliedId}
      selection={selection}
      report={report}
      preview={
        canPreview
          ? {
              id: preview?.report === report ? preview.scope.github_connection_id : undefined,
              check: (id) =>
                setPreview((previous) => ({
                  scope: { github_operation: operation, github_connection_id: id },
                  report,
                  attempt: (previous?.attempt ?? 0) + 1,
                })),
              result:
                preview?.report === report ? (
                  <GitHubScopeAssessment
                    key={preview.attempt}
                    owner={owner}
                    target={target}
                    scope={preview.scope}
                  />
                ) : undefined,
            }
          : undefined
      }
    />
  );
  return (
    <section className="github-connection-card" aria-labelledby={heading}>
      <h3 id={heading}>GitHub connections</h3>
      {operation ? <p>Required access · {repositoryOperationLabel[operation]}</p> : null}
      {binding.appliedId ? (
        <p>Current applied connection · {reference(binding.appliedId)}</p>
      ) : binding.state === 'unselected' ? (
        <p>No specific GitHub connection is selected.</p>
      ) : currentId !== undefined || decision || binding.state === 'applying' ? (
        <p>The current GitHub connection could not be confirmed.</p>
      ) : null}
      {applyingId ? (
        <AsyncStatus as="p" live="polite">
          Approved, waiting to apply · {reference(applyingId)}
        </AsyncStatus>
      ) : null}
      {decision?.kind === 'confirming' &&
      decision.id !== applyingId &&
      decision.id !== binding.appliedId ? (
        <AsyncStatus as="p" live="polite">
          Waiting to confirm the access decision · {reference(decision.id)}
        </AsyncStatus>
      ) : null}
      {report.kind === 'loading' ? (
        <AsyncStatus as="p" live="polite">
          Checking GitHub connections…
        </AsyncStatus>
      ) : null}
      {report.kind === 'unavailable' ? (
        <AsyncStatus as="p" live="polite">
          Connection details are unavailable. In NyxID, open External Services to manage the
          connection, then check again.
        </AsyncStatus>
      ) : null}
      {report.kind === 'limit_exceeded' ? (
        <AsyncStatus as="p" live="polite">
          Too many GitHub connections to show here. Review them in NyxID.
        </AsyncStatus>
      ) : null}
      {report.kind === 'available' && rows.length === 0 ? (
        <p>No GitHub connections were found for this task.</p>
      ) : null}
      {rows.length > 0 ? (
        <>
          {repositoryRecovery ? (
            <p>Check access on an existing connection before continuing this task.</p>
          ) : null}
          {hasSharedGitHubAccount(rows) ? (
            <p>Some connections share a GitHub account and have separate permissions.</p>
          ) : null}
          {selection ? (
            <fieldset className="github-connection-card__choices">
              <legend>Choose a GitHub connection</legend>
              {sharedRows}
            </fieldset>
          ) : (
            sharedRows
          )}
        </>
      ) : null}
      {report.kind !== 'loading' && report.manageUrl ? (
        <p>
          <a href={report.manageUrl} target="_blank" rel="noopener noreferrer">
            Manage GitHub connections in NyxID (opens in a new tab)
          </a>
        </p>
      ) : null}
      <Button
        ref={refreshButton}
        size="sm"
        variant="outline"
        placement="github-connection-card__refresh"
        disabled={selection?.disabled}
        aria-disabled={report.kind === 'loading' || undefined}
        onClick={() => {
          if (report.kind === 'loading') return;
          selection?.onRefresh();
          setPreview(undefined);
          refresh();
        }}
      >
        Refresh GitHub connections
      </Button>
    </section>
  );
}

function ConnectionRows({
  rows,
  name,
  currentId,
  selection,
  report,
  preview,
}: {
  readonly rows: readonly GitHubConnection[];
  readonly name: string;
  readonly currentId?: string | null;
  readonly selection?: Selection;
  readonly report: GitHubConnectionReport;
  readonly preview?: {
    readonly id?: string;
    readonly check: (id: string) => void;
    readonly result?: ReactNode;
  };
}) {
  return (
    <ul className="github-connection-card__rows">
      {rows.map((row) => {
        const label = connectionLabel(row, rows);
        const availability = selection ? githubApprovalAvailability(row, report) : undefined;
        const description = `${name}-${row.id}`;
        return (
          <li key={row.id}>
            {selection ? (
              <label className="github-connection-card__choice">
                <input
                  type="radio"
                  name={name}
                  checked={selection.id === row.id}
                  disabled={selection.disabled || availability !== 'eligible'}
                  aria-describedby={description}
                  onChange={() => selection.onSelect(row.id)}
                />
                <span>{label}</span>
              </label>
            ) : (
              <strong>{label}</strong>
            )}
            <div id={description}>
              {currentId === row.id ? <p>Current applied connection</p> : null}
              {selection?.id === row.id ? <p>Selected for approval</p> : null}
              <p>
                {row.account
                  ? `GitHub account @${row.account.login}`
                  : 'GitHub account identity unavailable'}
              </p>
              {row.state && row.state !== 'active' ? <p>{connectionStateText[row.state]}</p> : null}
              <p>Reported scopes: {scopeText(row.granted_scopes)}</p>
              {row.observedScopes !== undefined ? (
                <p>Observed scopes: {scopeText(row.observedScopes)}</p>
              ) : null}
              {availability === 'unverified' ? (
                <p>Live repository permissions could not be verified.</p>
              ) : null}
              {availability === 'unsupported' ? (
                <p>Exact connection approval is unavailable.</p>
              ) : null}
              {availability === 'insufficient' ? (
                <p>Approval requires repo in both reported and observed scopes.</p>
              ) : null}
            </div>
            {row.manage_url ? (
              <a
                href={row.manage_url}
                target="_blank"
                rel="noopener noreferrer"
                aria-label={`Manage permissions in NyxID (opens in a new tab) · ${label}`}
              >
                Manage permissions in NyxID (opens in a new tab)
              </a>
            ) : null}
            {preview && row.state === 'active' ? (
              <Button
                variant="outline"
                size="sm"
                placement="github-connection-card__check"
                aria-label={`Check permissions · ${label}`}
                onClick={() => preview.check(row.id)}
              >
                Check permissions
              </Button>
            ) : null}
            {preview?.id === row.id ? preview.result : null}
          </li>
        );
      })}
    </ul>
  );
}

const connectionStateText = {
  inactive: 'Inactive in NyxID',
  revoked: 'GitHub authorization was revoked',
  unknown: 'Connection status could not be verified',
};

function scopeText(scopes: readonly string[] | null) {
  return scopes === null ? 'Unavailable' : scopes.join(', ') || 'None';
}
