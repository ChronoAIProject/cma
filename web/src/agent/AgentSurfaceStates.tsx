import { AsyncStatus } from '../ui/AsyncStatus';
import { PendingRequestPanel } from './PendingRequestPanel';
import { AgentDetailFailure } from './AgentDetailFailure';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { Presence } from '../ui/Presence';
import { IconCloseOutline16 } from '../ui/icons';
import { StateDot } from '../ui/StateDot';
import { focusTarget } from '../ui/focus';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { isConnectionReport, type ConnectionReport } from '../connections/client';
import type { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentController } from './controller';
import type { AgentResourceState } from './controllerTypes';
import styles from './AgentSurfaceStates.module.css';
import './AgentSurfaceStates.css';

export function AgentConnectionSetup({
  agentId,
  owner,
  explicit,
  gate,
  onReady,
  onCancel,
}: {
  readonly agentId: string;
  readonly owner?: string;
  readonly explicit: boolean;
  readonly gate: ReturnType<typeof useConnectionGate>;
  readonly onReady: (report: ConnectionReport) => void;
  readonly onCancel: () => void;
}) {
  const target = { type: 'agent', id: agentId } as const;
  if (!explicit && gate.pending) return null;
  if (!explicit)
    return (
      <ConnectionWizard
        target={target}
        presentation="dialog"
        expectedOwner={owner}
        onReady={onReady}
        onCancel={onCancel}
      />
    );
  return (
    <Button
      size="sm"
      variant="outline"
      disabled={gate.pending}
      onClick={() =>
        gate.run(
          target,
          (report) => {
            if (isConnectionReport(report) && report.ready && report.owner === owner)
              onReady(report);
          },
          false,
          owner,
        )
      }
    >
      Connect accounts
    </Button>
  );
}

function retainRetryFocus(button: HTMLButtonElement | null) {
  if (button === null) return;
  return () => {
    if (button.ownerDocument.activeElement !== button) return;
    const surface = button.closest('[data-active-conversation]');
    focusTarget(
      surface?.querySelector<HTMLElement>('.agent-composer textarea:not(:disabled)') ??
        surface?.querySelector<HTMLElement>('h1[tabindex]'),
      { preventScroll: true },
    );
  };
}

export function AgentHistoryFeedback({
  message,
  loading,
  empty,
  onRetry,
}: {
  readonly message?: string;
  readonly loading: boolean;
  readonly empty: boolean;
  readonly onRetry?: () => void;
}) {
  return (
    <div
      className={styles.historyFeedback}
      data-history-feedback=""
      data-empty={empty && message ? '' : undefined}
    >
      {message === undefined ? null : (
        <div className={styles.historyStatus}>
          <StateDot state={loading ? 'ongoing' : 'warning'} size={empty ? 14 : 10} />
          <AsyncStatus as="span" live="polite">
            {message}
          </AsyncStatus>
          {onRetry ? (
            <Button
              ref={retainRetryFocus}
              variant="outline"
              size="responsive"
              placement={styles.historyRetry}
              onClick={onRetry}
            >
              Try again
            </Button>
          ) : null}
        </div>
      )}
    </div>
  );
}

export function AgentSurfaceIssue({
  issue,
  historyIncomplete,
  unconfirmed = false,
  onRetry,
  retryScheduled = false,
  restoreFocus = false,
  onDismiss,
}: {
  readonly issue?: string;
  readonly historyIncomplete: boolean;
  readonly unconfirmed?: boolean;
  readonly onRetry?: () => void;
  readonly retryScheduled?: boolean;
  readonly restoreFocus?: boolean;
  readonly onDismiss: () => void;
}) {
  if (unconfirmed && issue === 'The Agent operation did not complete.') return null;
  if (historyIncomplete && issue !== undefined)
    return (
      <p className="agent-surface__history-notice">
        <AsyncStatus as="span" kind="refresh" message={issue} />
      </p>
    );
  return (
    <Presence>
      {issue === undefined ? null : (
        <Alert
          tone="error"
          tabIndex={restoreFocus ? -1 : undefined}
          ref={restoreFocus ? focusWhenUnclaimed : undefined}
          actions={
            <>
              {onRetry ? (
                <Button
                  size="sm"
                  aria-disabled={retryScheduled || undefined}
                  onClick={retryScheduled ? undefined : onRetry}
                >
                  Retry connections
                </Button>
              ) : null}
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label="Dismiss error"
                onClick={onDismiss}
              />
            </>
          }
        >
          {retryScheduled ? 'Connection check scheduled after the cooldown.' : issue}
        </Alert>
      )}
    </Presence>
  );
}

export function AgentCommandNotices({
  controller,
  unavailable,
  starting,
  stopRetry,
}: {
  readonly controller: React.ComponentProps<typeof PendingRequestPanel>['controller'] &
    Pick<AgentController, 'initialSendPending' | 'controlNotice' | 'checkingStopReceipt'>;
  readonly unavailable: boolean;
  readonly starting: boolean;
  readonly stopRetry?: AgentController['stopRetry'];
}) {
  const pendingMessage = controller.initialSendPending ? undefined : controller.pendingMessage;
  // Replay may retire a turn before its Stop receipt reaches the browser.
  // The active request still owns recovery even without a displayed target.
  const showPendingControl =
    controller.pendingControl &&
    !controller.checkingStopReceipt &&
    controller.pending !== 'interrupt' &&
    controller.pending !== 'send' &&
    (stopRetry === undefined || stopRetry.phase === 'needs-recovery');
  return (
    <>
      {pendingMessage === undefined && !showPendingControl ? null : (
        <PendingRequestPanel
          key={pendingMessage}
          controller={{ ...controller, pendingMessage }}
          unavailable={unavailable}
          starting={starting}
          stopRecovery={pendingMessage === undefined && stopRetry?.phase === 'needs-recovery'}
        />
      )}
      {controller.controlNotice === undefined ? null : (
        <Alert tone="info">{controller.controlNotice}</Alert>
      )}
    </>
  );
}

export { AgentOpening } from './AgentOpening';

/** Keep service details out of the failed bootstrap view. */
export function AgentUnavailable({
  state,
  onRetry,
  onBack,
}: {
  readonly state: Extract<AgentResourceState, { status: 'error' }>;
  readonly onRetry: () => void;
  readonly onBack: () => void;
}) {
  return (
    <AgentDetailFailure
      onRetry={onRetry}
      onBack={onBack}
      retryAt={state.retryAt}
      message={
        state.retryAt === undefined || state.workspaceUnavailable ? state.message : undefined
      }
    />
  );
}
