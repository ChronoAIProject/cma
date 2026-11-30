import { useId, useLayoutEffect, useRef } from 'react';
import { Button } from '../ui/Button';
import type { ConnectionTarget } from './client';
import {
  connectionLabel,
  githubApprovalAvailability,
  hasSharedGitHubAccount,
} from './githubConnectionPresenter';
import { isGitHubConnectionId, type GitHubConnection } from './githubConnectionSchema';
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
}

export function GitHubConnectionCard(props: Props) {
  return <ConnectionCard key={JSON.stringify([props.owner, props.target])} {...props} />;
}

function ConnectionCard({
  owner,
  target,
  currentId,
  decision,
  selection,
  repositoryRecovery,
}: Props) {
  const heading = useId();
  const { report, refresh } = useGithubConnectionReport(owner, target);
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
  return (
    <section className="github-connection-card" aria-labelledby={heading}>
      <h3 id={heading}>GitHub connections</h3>
      {currentId !== undefined || decision ? (
        <p>
          {currentId && isGitHubConnectionId(currentId) ? (
            <>Current applied connection · {reference(currentId)}</>
          ) : (
            'The current GitHub connection could not be confirmed.'
          )}
        </p>
      ) : null}
      {decision ? (
        <p role="status">
          {decision.kind === 'applying'
            ? 'Approved, waiting to apply'
            : 'Waiting to confirm the access decision'}
          {' · '}
          {reference(decision.id)}
        </p>
      ) : null}
      {report.kind === 'loading' ? <p role="status">Checking GitHub connections…</p> : null}
      {report.kind === 'unavailable' ? (
        <p role="status">
          Connection details are unavailable. In NyxID, open External Services to manage the
          connection, then check again.
        </p>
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
              <ConnectionRows
                rows={rows}
                name={heading}
                currentId={currentId}
                selection={selection}
              />
            </fieldset>
          ) : (
            <ConnectionRows rows={rows} name={heading} currentId={currentId} />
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
}: {
  readonly rows: readonly GitHubConnection[];
  readonly name: string;
  readonly currentId?: string | null;
  readonly selection?: Selection;
}) {
  return (
    <ul className="github-connection-card__rows">
      {rows.map((row) => {
        const label = connectionLabel(row, rows);
        const availability = selection ? githubApprovalAvailability(row) : undefined;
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
              <p>Reported scopes: {scopeText(row.granted_scopes)}</p>
              {row.account ? (
                <p>Observed scopes: {scopeText(row.account.observed_scopes)}</p>
              ) : null}
              {availability === 'unverified' ? (
                <p>Live repository permissions could not be verified.</p>
              ) : null}
              {availability === 'insufficient' ? (
                <p>Approval requires repo in both reported and observed scopes.</p>
              ) : null}
            </div>
            <a
              href={row.manage_url}
              target="_blank"
              rel="noopener noreferrer"
              aria-label={`Manage permissions in NyxID (opens in a new tab) · ${label}`}
            >
              Manage permissions in NyxID (opens in a new tab)
            </a>
          </li>
        );
      })}
    </ul>
  );
}

function scopeText(scopes: readonly string[] | null) {
  return scopes === null ? 'Unavailable' : scopes.join(', ') || 'None';
}
