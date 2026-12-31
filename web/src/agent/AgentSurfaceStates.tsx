import { AsyncStatus } from '../ui/AsyncStatus';
import { PendingRequestPanel } from './PendingRequestPanel';
import { StopRecoveryPanel } from './StopRecoveryPanel';
import { AgentDetailFailure } from './AgentDetailFailure';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { Presence, presenceAttributes, usePresence } from '../ui/Presence';
import { IconCloseOutline16 } from '../ui/icons';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { isConnectionReport, type ConnectionReport } from '../connections/client';
import type { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentController } from './controller';
import type { AgentResourceState } from './controllerTypes';
import { readyStop, type StopState } from './live';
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
  stop = readyStop,
}: {
  readonly controller: React.ComponentProps<typeof PendingRequestPanel>['controller'] &
    Pick<AgentController, 'initialSendPending' | 'controlNotice' | 'continueStop'>;
  readonly unavailable: boolean;
  readonly starting: boolean;
  /** What this view shows, which is not the live state while access is checked again. */
  readonly stop?: StopState;
}) {
  const pendingMessage = controller.initialSendPending ? undefined : controller.pendingMessage;
  const stopExplained =
    stop.phase === 'sending' ||
    stop.phase === 'checking' ||
    stop.phase === 'retrying' ||
    (stop.phase === 'needs_recovery' && !stop.withMessage);
  const showPendingControl =
    controller.pendingControl && controller.pending !== 'send' && !stopExplained;
  return (
    <>
      {pendingMessage === undefined && !showPendingControl ? null : (
        <PendingRequestPanel
          key={pendingMessage}
          controller={{ ...controller, pendingMessage }}
          unavailable={unavailable}
          starting={starting}
        />
      )}
      {pendingMessage === undefined ? (
        <StopRecoveryPanel
          stop={stop}
          disabled={unavailable || controller.pending !== undefined}
          onContinue={controller.continueStop}
        />
      ) : null}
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
