import { PendingRequestPanel } from './PendingRequestPanel';
import { RetryNotice } from './RetryNotice';
import type { Ref } from 'react';
import { SkeletonRows } from '../ui/Skeleton';
import { Button } from '../ui/Button';
import { PageHeader } from '../ui/PageHeader';
import { Alert } from '../ui/Alert';
import { Presence } from '../ui/Presence';
import { IconCloseOutline16 } from '../ui/icons';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { isConnectionReport, type ConnectionReport } from '../connections/client';
import type { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentController } from './controller';
import type { AgentResourceState } from './controllerTypes';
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
  if (gate.pending) return null;
  const target = { type: 'agent', id: agentId } as const;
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

export function AgentSurfaceIssue({
  issue,
  historyIncomplete,
  unconfirmed = false,
  onRetry,
  retryScheduled = false,
  onDismiss,
}: {
  readonly issue?: string;
  readonly historyIncomplete: boolean;
  readonly unconfirmed?: boolean;
  readonly onRetry?: () => void;
  readonly retryScheduled?: boolean;
  readonly onDismiss: () => void;
}) {
  if (unconfirmed && issue === 'The Agent operation did not complete.') return null;
  return (
    <Presence>
      {issue === undefined ? null : historyIncomplete ? (
        <p className="agent-surface__history-notice" role="status">
          {issue}
        </p>
      ) : (
        <Alert
          tone="error"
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
  readonly controller: AgentController;
  readonly unavailable: boolean;
  readonly starting: boolean;
  readonly stopRetry?: AgentController['stopRetry'];
}) {
  const pendingMessage = controller.initialSendPending ? undefined : controller.pendingMessage;
  const showPendingControl =
    controller.pendingControl && (stopRetry === undefined || stopRetry.phase === 'needs-recovery');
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

/** The Agent surface before its Agent has loaded. The heading takes focus. */
export function AgentOpening({ headingRef }: { readonly headingRef: Ref<HTMLHeadingElement> }) {
  return (
    <section className="agent-surface agent-surface--loading" aria-busy="true">
      <PageHeader placement="agent-header" title="Agent" headingRef={headingRef} />
      <div className="agent-loading">
        <SkeletonRows rows={4} label="Opening your agent" />
      </div>
    </section>
  );
}

/** The Agent surface when its Agent could not be read, with one way to retry. */
export function AgentUnavailable({
  state,
  headingRef,
  onRetry,
}: {
  readonly state: Extract<AgentResourceState, { status: 'error' }>;
  readonly headingRef: Ref<HTMLHeadingElement>;
  readonly onRetry: () => void;
}) {
  const { message, retryAt, workspaceUnavailable } = state;
  return (
    <section className="agent-surface agent-surface--error" role="alert">
      <div>
        <p className="eyebrow">Agent</p>
        <h1 ref={headingRef} tabIndex={-1}>
          {retryAt ? 'Opening Agent' : 'Agent unavailable'}
        </h1>
        {retryAt === undefined || workspaceUnavailable ? <p>{message}</p> : null}
        {retryAt === undefined ? null : <RetryNotice at={retryAt} />}
        <Button variant="outline" onClick={onRetry} disabled={retryAt !== undefined}>
          Try again
        </Button>
      </div>
    </section>
  );
}
