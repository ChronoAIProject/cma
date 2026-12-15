import { AsyncStatus } from '../ui/AsyncStatus';
import { PendingRequestPanel } from './PendingRequestPanel';
import { AgentDetailFailure } from './AgentDetailFailure';
import { SkeletonRows } from '../ui/Skeleton';
import { Button } from '../ui/Button';
import { PageHeader } from '../ui/PageHeader';
import { Alert } from '../ui/Alert';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { Presence, presenceAttributes, usePresence } from '../ui/Presence';
import { IconCloseOutline16 } from '../ui/icons';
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

export function AgentHistoryRetry({ issue }: { readonly issue?: string }) {
  const { present, exiting } = usePresence(issue !== undefined);
  return (
    <div className={styles.historyFeedback}>
      {present ? (
        <p className="agent-surface__history-notice" {...presenceAttributes(exiting)}>
          {issue !== undefined ? <AsyncStatus as="span" kind="refresh" message={issue} /> : null}
        </p>
      ) : null}
    </div>
  );
}

export function AgentSurfaceIssue({
  issue,
  historyIncomplete,
  historyLoading = false,
  unconfirmed = false,
  onRetry,
  retryScheduled = false,
  restoreFocus = false,
  onDismiss,
}: {
  readonly issue?: string;
  readonly historyIncomplete: boolean;
  readonly historyLoading?: boolean;
  readonly unconfirmed?: boolean;
  readonly onRetry?: () => void;
  readonly retryScheduled?: boolean;
  readonly restoreFocus?: boolean;
  readonly onDismiss: () => void;
}) {
  if (unconfirmed && issue === 'The Agent operation did not complete.') return null;
  if (historyIncomplete && issue !== undefined)
    return (
      <p
        className={
          historyLoading ? `sr-only ${styles.historyLoading}` : 'agent-surface__history-notice'
        }
      >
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

/** The Agent surface before its Agent has loaded. */
export function AgentOpening() {
  return (
    <section className="agent-surface agent-surface--loading" aria-busy="true">
      <PageHeader placement="agent-header" title="Agent" />
      <div className="agent-loading">
        <SkeletonRows rows={4} label="Opening your agent" />
      </div>
    </section>
  );
}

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
