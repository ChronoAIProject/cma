import { useCallback, type RefObject } from 'react';
import type { SandboxDetail } from '../api/types';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { sandboxPauseWaitExceeded, sandboxUnavailableNotice } from './lifecycle';
import { SandboxRecoveryNotice, sandboxRecoveryFailed } from './SandboxRecoveryNotice';
import { environmentDate, environmentFailureGuidance } from './environmentDisplay';

/**
 * Keep actionable Sandbox notices available across the detail tabs.
 */
export function SandboxAlerts({
  sandbox,
  pollError,
  stale,
  onViewProgress,
  approval,
  heading,
}: {
  readonly sandbox: SandboxDetail;
  readonly pollError: boolean;
  readonly stale: boolean;
  readonly heading: RefObject<HTMLHeadingElement | null>;
  readonly approval?: {
    readonly canSubmit: boolean;
    readonly pending: boolean;
    readonly error: boolean;
    readonly run: () => void;
  };
  /** Opens the Overview progress disclosure. */
  readonly onViewProgress?: () => void;
}) {
  const restoreHeadingFocus = useCallback(
    (button: HTMLButtonElement | null) => {
      if (button === null) return;
      return () => {
        // Refresh can remove the action while the user is on it.
        if (document.activeElement !== button) return;
        queueMicrotask(() => {
          if (document.activeElement === document.body)
            heading.current?.focus({ preventScroll: true });
        });
      };
    },
    [heading],
  );
  const expiry = sandbox.credentialRenewalExpiresAt;
  const expiryDate = expiry === undefined ? undefined : environmentDate(expiry);
  const failed = sandbox.status === 'failed';
  const pauseTimeout = sandboxPauseWaitExceeded(sandbox);
  // A failure gets its own error alert, so the generic state line would only repeat it.
  const notice = failed ? undefined : sandboxUnavailableNotice(sandbox);
  return (
    <div className="alert-stack" data-sandbox-alerts="">
      <Presence>
        {pollError ? (
          <Alert tone="warning">Progress could not be refreshed. Reconnecting.</Alert>
        ) : null}
      </Presence>
      <SandboxRecoveryNotice sandbox={sandbox} stale={stale} />
      <Presence>
        {sandbox.credentialRenewalRequiresApproval === true ? (
          <Alert
            tone="warning"
            title={
              expiryDate === undefined
                ? 'This Sandbox’s tools need approval'
                : `This Sandbox will lose its tools on ${expiryDate}`
            }
            actions={
              approval?.canSubmit === true ? (
                <Button
                  variant="outline"
                  ref={restoreHeadingFocus}
                  size="sm"
                  aria-disabled={stale || approval.pending}
                  onClick={() => {
                    if (!stale && !approval.pending) approval.run();
                  }}
                >
                  Approve again
                </Button>
              ) : null
            }
          >
            CMA can no longer renew them for you. Approve the same tools again to keep them.
            {approval?.pending === true ? <p>Tool approval is being applied.</p> : null}
            {approval?.canSubmit !== true && approval?.pending !== true ? (
              <p>This approval needs the Agent associated with the previous approval.</p>
            ) : null}
            {approval?.error === true ? (
              <p>The approval could not be confirmed. Try again.</p>
            ) : null}
          </Alert>
        ) : null}
      </Presence>
      <Presence>
        {failed && !sandboxRecoveryFailed(sandbox) ? (
          <Alert tone="error" title="Your sandbox needs attention.">
            {environmentFailureGuidance(sandbox.failure?.class)}
          </Alert>
        ) : null}
      </Presence>
      {notice === undefined ? null : (
        <Alert
          tone={pauseTimeout === undefined ? 'info' : 'warning'}
          title={pauseTimeout === undefined ? undefined : 'Pause reached its wait limit'}
          actions={
            onViewProgress === undefined ? null : (
              <Button
                variant="outline"
                ref={restoreHeadingFocus}
                size="sm"
                onClick={onViewProgress}
              >
                View progress
              </Button>
            )
          }
        >
          {pauseTimeout === undefined
            ? notice
            : pauseTimeout.continuing
              ? 'The pause is still running in the background.'
              : 'The pause is no longer running.'}
        </Alert>
      )}
    </div>
  );
}
