import { useState } from 'react';
import { deletionTarget, type DeletionObservation, type DeletionRequest } from './deletion';
import { routePath } from './routing/routes';
import { ProvisioningProgress } from './sandbox/ProvisioningProgress';
import { LiveActivity } from './sandbox/LiveActivity';
import { activityEntries } from './sandbox/activity';
import { AsyncStatus } from './ui/AsyncStatus';
import { Button, PressButton } from './ui/Button';
import { IconCheckOutline16, IconCopyOutline16, IconWarningOutline16 } from './ui/icons';
import './DeletionPresentation.css';
import styles from './DeletionStatusPanel.module.css';
import {
  blockedBeforeDelete,
  deleteMayHaveBeenSent,
  stoppedProofMissing,
} from './agent/stopDeletion';

export function deletionStatusTitle(
  target: string,
  complete: boolean,
  observation?: DeletionObservation,
) {
  if (complete) return `${target} deleted`;
  if (observation?.retirementFailed) return `${target} deletion stopped`;
  return `Deleting ${target}`;
}

export function DeletionReference({ request }: { readonly request: DeletionRequest }) {
  const [copy, setCopy] = useState<'copied' | 'failed'>();
  return (
    <div className="deletion-reference">
      <Button
        variant="outline"
        size="sm"
        icon={<IconCopyOutline16 />}
        onClick={() => {
          void Promise.resolve()
            .then(() => navigator.clipboard.writeText(request.key))
            .then(
              () => setCopy('copied'),
              () => setCopy('failed'),
            );
        }}
      >
        Copy support reference
      </Button>
      {copy === undefined ? null : (
        <p role="status">
          {copy === 'copied'
            ? 'Support reference copied.'
            : 'Couldn’t copy the support reference. Try again.'}
        </p>
      )}
    </div>
  );
}

export function DeletionStatusActions({
  request,
  complete,
  sending,
  enabled,
  canRefresh,
  readyToDelete = false,
  onClose,
  onRetry,
  onAbandon,
  onRefresh,
}: {
  readonly request: DeletionRequest;
  readonly complete: boolean;
  readonly sending: boolean;
  readonly enabled: boolean;
  readonly canRefresh: boolean;
  readonly readyToDelete?: boolean;
  readonly onClose: () => void;
  readonly onRetry: () => void;
  readonly onAbandon: () => void;
  readonly onRefresh: () => void;
}) {
  const refused = request.retryAfterAt !== undefined;
  const retryPlacement = refused ? styles.retryActionPlacement : undefined;
  return (
    <>
      <Button variant="outline" placement={retryPlacement} disabled={sending} onClick={onClose}>
        {complete ? 'Done' : 'Close'}
      </Button>
      {!request.accepted && !complete ? (
        <PressButton
          variant="primary"
          placement={retryPlacement}
          isDisabled={sending || blockedBeforeDelete(request) || !enabled}
          onPress={onRetry}
        >
          {refused
            ? request.stop
              ? 'Retry stop and delete'
              : 'Retry delete'
            : readyToDelete
              ? 'Delete Agent'
              : request.stop?.phase === 'requested' && !deleteMayHaveBeenSent(request)
                ? 'Retry stop request'
                : 'Check request'}
        </PressButton>
      ) : null}
      {request.stop?.phase === 'blocked' && !request.accepted && !complete ? (
        <Button variant="danger" onClick={onAbandon}>
          End this request
        </Button>
      ) : null}
      {canRefresh && !complete ? (
        <Button variant="outline" onClick={onRefresh}>
          Refresh status
        </Button>
      ) : null}
    </>
  );
}

export function DeletionStatusPanel({
  request,
  needsVerification = false,
  observation,
  complete = observation?.complete === true,
  sending,
  checkingSignIn = false,
  readError,
  commandError,
}: {
  readonly request: DeletionRequest;
  readonly observation?: DeletionObservation;
  readonly needsVerification?: boolean;
  readonly complete?: boolean;
  readonly sending: boolean;
  readonly checkingSignIn?: boolean;
  readonly readError?: string;
  readonly commandError?: string;
}) {
  const target = deletionTarget(request.action);
  const unknownDelete = !request.accepted && deleteMayHaveBeenSent(request);
  const blocked = request.stop?.phase === 'blocked' && !request.accepted;
  const stopping =
    request.stop !== undefined &&
    !request.accepted &&
    !unknownDelete &&
    observation?.agent?.status !== 'stopped';
  const state = complete
    ? 'Deleted'
    : needsVerification
      ? 'Needs verification'
      : blocked
        ? 'Needs attention'
        : readError
          ? 'Status unavailable'
          : sending
            ? 'Submitting'
            : observation?.retirementFailed
              ? 'Cleanup stopped'
              : observation?.failure
                ? 'Cleanup needs attention'
                : observation?.retirementDelayed
                  ? 'Cleanup taking longer'
                  : observation?.inProgress
                    ? 'Deleting'
                    : request.accepted
                      ? 'Deletion requested'
                      : !unknownDelete && request.stop?.phase === 'accepted'
                        ? 'Stopping'
                        : 'Request unconfirmed';
  return (
    <section className="deletion-status" aria-label="Deletion status">
      <span
        className={
          sending || checkingSignIn
            ? `deletion-status__badge ${styles.pendingBadge}`
            : 'deletion-status__badge'
        }
        data-complete={complete}
      >
        {complete ? <IconCheckOutline16 /> : <IconWarningOutline16 />}
        {checkingSignIn ? (
          <AsyncStatus as="span" kind="refresh" message="Checking your sign-in..." />
        ) : (
          state
        )}
      </span>
      <p role="status">
        {complete
          ? `${target} deletion is confirmed.`
          : needsVerification
            ? 'Delete request accepted. Completion is unverified. The receipt is saved for a status check.'
            : unknownDelete
              ? 'Delete may already have started. Its result is unconfirmed; keep checking the original request.'
              : blocked
                ? stoppedProofMissing
                : stopping
                  ? 'Waiting for the Agent to stop. Deletion will follow only after stopping is confirmed.'
                  : sending
                    ? 'Submitting delete request.'
                    : observation?.retirementFailed
                      ? 'Automatic cleanup stopped after repeated failures. Contact support with this request reference.'
                      : request.accepted
                        ? 'Delete request accepted. Cleanup continues even if you close this page.'
                        : 'The delete request has not been confirmed. Check the same request before trying another action.'}
      </p>
      {!complete && !request.accepted ? (
        <p>
          {blocked && unknownDelete
            ? 'End this request stops automatic steps and keeps this deletion available for status checks and allowed retries.'
            : blocked
              ? 'End this request to stop further steps. Commands already sent may still finish. Deleting later requires a new confirmation.'
              : stopping
                ? 'Stop and delete keeps the original requests. Close preserves them; reopen to check or continue.'
                : 'Check request retries the original delete request with the same reference.'}
        </p>
      ) : null}
      {target === 'Agent' ? (
        <p>
          {complete
            ? 'Agent deleted. Its Sandbox environment is retained and still counts toward your environment limit.'
            : 'Only this Agent and its Worktree are being removed. Its Sandbox environment remains.'}{' '}
          {observation?.sandboxId ? (
            <a href={routePath({ kind: 'sandbox', sandboxId: observation.sandboxId })}>
              Review parent environment
            </a>
          ) : null}
        </p>
      ) : target === 'Sandbox' &&
        request.accepted &&
        !needsVerification &&
        !complete &&
        !observation?.retirementFailed ? (
        <p>Check Environments for your current Sandbox capacity while deletion finishes.</p>
      ) : null}
      {!complete && !needsVerification && !readError && observation?.retirementDelayed ? (
        <p>
          The Sandbox has exceeded its expected deletion time. Cleanup is still pending. Keep
          checking this request for confirmation.
        </p>
      ) : null}
      {complete ? (
        <p>Cleanup confirmed in this view.</p>
      ) : observation ? (
        <p>
          Last status read:{' '}
          <time dateTime={observation.observedAt}>
            {new Date(observation.observedAt).toLocaleString()}
          </time>
        </p>
      ) : null}
      {observation?.failure === undefined || complete ? null : (
        <p role="alert">Deletion hasn’t finished. Open Cleanup progress for the latest status.</p>
      )}
      {complete ||
      commandError === undefined ||
      (blocked && commandError === stoppedProofMissing) ? null : (
        <p role="alert">{commandError}</p>
      )}
      {readError === undefined || complete ? null : <p role="alert">{readError}</p>}
      <DeletionReference key={request.key} request={request} />
      {!needsVerification && (
        <details className="deletion-status__details">
          <summary>Cleanup progress</summary>
          {observation === undefined || complete ? null : (
            <ProvisioningProgress title="Deletion progress" steps={observation.steps} />
          )}
          <LiveActivity
            entries={activityEntries(
              observation?.agentEvents ?? observation?.events ?? [],
              request.action.kind === 'delete_agent' ? 'agent' : 'sandbox',
            ).map(({ agentId, ...entry }) =>
              agentId === undefined ? entry : { ...entry, message: `Agent: ${entry.message}` },
            )}
            syncedAt={observation?.observedAt}
            stale={!complete && readError !== undefined}
            loading={!complete && observation === undefined && readError === undefined}
          />
        </details>
      )}
    </section>
  );
}
