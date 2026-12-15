import { useCallback, type RefObject } from 'react';
import type { SandboxDetail } from '../api/types';
import { AgentMascot } from '../brand/AgentMascot';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { sandboxPauseWaitExceeded, sandboxUnavailableNotice } from './lifecycle';
import { SandboxRecoveryNotice, sandboxRecoveryFailed } from './SandboxRecoveryNotice';
import { sandboxVisual } from './sandboxVisual';

/**
 * The status illustration and Sandbox notices stay visible across the detail tabs.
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
  const visual = sandboxVisual(sandbox, stale);
  // A failure gets its own error alert, so the generic state line would only repeat it.
  const notice = failed ? undefined : sandboxUnavailableNotice(sandbox);
  return (
    <div className="sandbox-page__status-notice" data-sandbox-alerts="">
      <AgentMascot visual={visual} size={48} decorative />
      <div className="alert-stack">
        <Presence>
          {pollError ? (
            <Alert tone="warning">Progress could not be refreshed. Reconnecting.</Alert>
          ) : null}
        </Presence>
        <SandboxRecoveryNotice sandbox={sandbox} stale={stale} />
        <Presence>
          {failed && !sandboxRecoveryFailed(sandbox) ? (
            <Alert tone="error" title="Your sandbox needs attention.">
              {sandbox.failure?.remediation ?? 'Review the environment details for the next step.'}
            </Alert>
          ) : null}
        </Presence>
        {visual.action === 'ready' && notice === undefined ? (
          <p className="sandbox-page__status-text">This Sandbox is ready for your Agents.</p>
        ) : null}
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
    </div>
  );
}
