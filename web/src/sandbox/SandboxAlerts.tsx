import { useCallback, type RefObject } from 'react';
import type { SandboxDetail } from '../api/types';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { sandboxPauseWaitExceeded, sandboxUnavailableNotice } from './lifecycle';
import { SandboxRecoveryNotice, sandboxRecoveryFailed } from './SandboxRecoveryNotice';
import { environmentFailureGuidance } from './environmentDisplay';

/**
 * Keep actionable Sandbox notices available across the detail tabs.
 */
export function SandboxAlerts({
  sandbox,
  pollError,
  stale,
  onViewProgress,
  heading,
}: {
  readonly sandbox: SandboxDetail;
  readonly pollError: boolean;
  readonly stale: boolean;
  readonly heading: RefObject<HTMLHeadingElement | null>;
  /** Opens the Overview progress disclosure. */
  readonly onViewProgress?: () => void;
}) {
  const progressButton = useCallback(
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
          <Alert tone="warning" title="Review this Sandbox’s service access">
            Approve the services this Sandbox needs so its access can be renewed.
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
              <Button variant="outline" ref={progressButton} size="sm" onClick={onViewProgress}>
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
