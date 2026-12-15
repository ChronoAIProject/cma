import { useId, useLayoutEffect, useState, type Ref } from 'react';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail, SandboxRuntimeUpdate as RuntimeUpdate } from '../api/types';
import type { PendingReadActivity } from '../data/readScheduler';
import { StateDot } from '../ui/StateDot';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import { Presence } from '../ui/Presence';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import { useRuntimeUpdate, type RuntimeUpdateObservation } from './useRuntimeUpdate';
import { SandboxRuntimeFacts, runtimeLifecycleNotice } from './SandboxRuntimeFacts';
import './SandboxRecoveryNotice.css';

const statusCopy = {
  up_to_date: { title: 'Runtime up to date', detail: 'This Sandbox uses the latest runtime.' },
  available: {
    title: 'Runtime update available',
    detail: 'Start the update when you’re ready.',
  },
  queued: {
    title: 'Runtime update queued',
    detail:
      'Waiting for current Agent turns, work and approvals to finish. Your Agents can continue working.',
  },
  updating: {
    title: 'Updating your runtime',
    detail:
      'The Sandbox will be ready when the update finishes. Conversation history remains available.',
  },
  failed: {
    title: 'Runtime update needs attention',
    detail: 'The runtime update stopped at its current step.',
  },
} as const;

const legacyFailureMessage =
  'The runtime update paused safely. Your home and conversations are retained. Retry the update to continue.';

function failedUpdateMessage(update: RuntimeUpdate, canRetry: boolean): string {
  const detail = statusCopy.failed.detail;
  if (update.canUpdate && !canRetry) return `${detail} Retry is unavailable in this client.`;
  const reported = update.failure?.message;
  if (reported && reported !== legacyFailureMessage) return reported;
  return canRetry
    ? `${detail} Retry the runtime update to continue.`
    : `${detail} Contact the deployment operator for recovery help.`;
}

export function SandboxRuntimeUpdate({
  client,
  sandboxId,
  ownerId,
  epoch = 0,
  visible = false,
  observePending,
  observation,
  update,
  stale,
  busy,
  onAccepted,
  sandboxStatus,
  sandboxLifecycle,
  technicalDetails = 'inline',
  summaryRef,
}: {
  readonly sandboxStatus?: SandboxDetail['status'];
  readonly sandboxLifecycle?: SandboxDetail['lifecycle'];
  readonly technicalDetails?: 'inline' | 'disclosure';
  readonly summaryRef?: Ref<HTMLElement>;
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly ownerId: string;
  readonly epoch?: number;
  readonly visible?: boolean;
  readonly observePending?: (attempt: PendingReadActivity) => () => void;
  readonly observation: RuntimeUpdateObservation;
  readonly update: RuntimeUpdate;
  readonly stale: boolean;
  readonly busy: boolean;
  readonly onAccepted: (receipt: {
    readonly runtimeUpdate: RuntimeUpdate;
    readonly revision: number;
  }) => void;
}) {
  const reasonId = useId();
  const [confirmation, setConfirmation] = useState<{
    client: CmaWebClient;
    sandboxId: string;
    ownerId: string;
    epoch: number;
    target: string;
  }>();
  if (
    confirmation &&
    (confirmation.client !== client ||
      confirmation.sandboxId !== sandboxId ||
      confirmation.ownerId !== ownerId ||
      confirmation.epoch !== epoch)
  )
    setConfirmation(undefined);
  const command = useRuntimeUpdate(
    client,
    sandboxId,
    ownerId,
    observation,
    !stale && !busy,
    onAccepted,
    epoch,
  );
  const pending = command.pendingActivity;
  useLayoutEffect(() => {
    if (visible && pending && performance.now() < pending.expiresAt)
      return observePending?.(pending);
  }, [visible, observePending, pending]);
  const current = command.intent?.receipt?.runtimeUpdate ?? update;
  const unresolved =
    command.intent !== undefined && !command.intent.receipt && !command.intent.refused;
  const submitting = command.busy;
  const state = current.state;
  const parked =
    sandboxStatus !== undefined &&
    sandboxHasParkedRuntimeUpdate({
      status: sandboxStatus,
      lifecycle: sandboxLifecycle,
      runtimeUpdate: current,
    });
  const recoveryConflict = parked ? command.intent?.recoveryConflict : undefined;
  const requesting = submitting && !parked;
  const unconfirmed = unresolved && !parked;
  const unavailableUpdate = state === 'available' && !current.canUpdate;
  const copy = parked
    ? {
        title: 'Runtime update paused',
        detail: current.preservesHome
          ? 'The update stopped while reopening your conversation. Your home and conversation history are retained. New turns are paused.'
          : 'The update stopped while reopening your conversation. New turns are paused.',
      }
    : unavailableUpdate
      ? {
          title: 'Runtime update unavailable',
          detail: 'A newer managed runtime version is available.',
        }
      : statusCopy[state];
  const lifecycle = runtimeLifecycleNotice(sandboxStatus, current, stale);
  const blockedReason =
    sandboxStatus === 'failed' && unavailableUpdate
      ? 'Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure.'
      : current.blockedReason;
  const title =
    lifecycle?.title ??
    (requesting
      ? 'Requesting runtime update'
      : unconfirmed
        ? 'Runtime update unconfirmed'
        : copy.title);
  const complete = !unresolved && state === 'up_to_date' && current.completedAt !== undefined;
  const animate = requesting || state === 'updating';
  const message = recoveryConflict
    ? 'Recovery could not start. Contact your deployment operator if retry keeps failing.'
    : !submitting
      ? command.intent?.message
      : undefined;
  const target = unresolved ? command.intent?.target : current.targetVersion;
  const unavailable = client.updateSandboxRuntime === undefined || stale || busy || submitting;
  const retryTarget = current.retryTargetVersion;
  const retrying = state === 'failed' || retryTarget !== undefined;
  const canRetry =
    current.canUpdate &&
    !!retryTarget &&
    !unavailable &&
    !(command.intent?.targetChangedAt !== undefined && command.intent.target === retryTarget);
  const failure =
    state === 'failed' && !parked && !unresolved && !submitting && !stale && !busy
      ? failedUpdateMessage(current, current.canUpdate && !!retryTarget && !unavailable)
      : undefined;
  const stageDetail =
    lifecycle?.detail ??
    (failure
      ? undefined
      : requesting
        ? 'Saving your update request.'
        : unconfirmed
          ? 'The result of your update request has not been confirmed.'
          : copy.detail);
  const reasonInStage = blockedReason !== undefined && blockedReason === stageDetail;

  return (
    <section className="sandbox-page__band" aria-label="Runtime">
      <div className="sandbox-page__toolbar">
        <h2>Runtime</h2>
        {unresolved ? (
          <Button variant="outline" size="sm" disabled={unavailable} onClick={command.retry}>
            {submitting ? 'Requesting update…' : 'Retry update request'}
          </Button>
        ) : retrying ? (
          <Button
            variant="primary"
            size="sm"
            disabled={!canRetry}
            aria-describedby={blockedReason ? reasonId : undefined}
            onClick={() => {
              if (retryTarget)
                setConfirmation({ client, sandboxId, ownerId, epoch, target: retryTarget });
            }}
          >
            Retry runtime update
          </Button>
        ) : state !== 'up_to_date' ? (
          <Button
            variant={state === 'queued' || state === 'updating' ? 'outline' : 'primary'}
            size="sm"
            disabled={unavailable || !current.canUpdate}
            aria-describedby={blockedReason ? reasonId : undefined}
            onClick={() => command.start(current.latestVersion, parked)}
          >
            {state === 'queued'
              ? 'Update queued'
              : state === 'updating'
                ? 'Updating runtime…'
                : 'Update runtime'}
          </Button>
        ) : null}
      </div>
      <div className="sandbox-recovery" data-state={requesting ? 'requesting' : state}>
        <div className="sandbox-recovery__icon" aria-hidden="true">
          <StateDot
            size={10}
            state={
              lifecycle?.tone ??
              (unresolved && !submitting
                ? 'warning'
                : animate
                  ? 'ongoing'
                  : state === 'queued'
                    ? 'neutral'
                    : state === 'failed' || (sandboxStatus === 'failed' && unavailableUpdate)
                      ? 'error'
                      : state === 'up_to_date'
                        ? 'done'
                        : 'warning')
            }
          />
        </div>
        <div className="sandbox-recovery__content">
          <p className="sandbox-recovery__title" role="status">
            {complete && !submitting && !lifecycle ? 'Runtime updated' : title}
          </p>
          {stageDetail !== undefined ? (
            <p
              key={title}
              id={reasonInStage ? reasonId : undefined}
              className="sandbox-recovery__stage"
            >
              {stageDetail}
            </p>
          ) : null}
          {!parked &&
          current.preservesHome &&
          sandboxStatus !== 'retired' &&
          sandboxStatus !== 'retiring' ? (
            <p>Your existing home disk, files and conversations are preserved.</p>
          ) : null}
          <Presence>{failure ? <p role="alert">{failure}</p> : null}</Presence>
          {current.completedAt !== undefined ? (
            <p>
              Last updated{' '}
              <time dateTime={current.completedAt}>
                {new Date(current.completedAt).toLocaleString()}
              </time>
            </p>
          ) : null}
          {stale ? <p>Reconnecting to status updates. The last confirmed state is shown.</p> : null}
        </div>
      </div>
      <Presence>{message ? <p role="alert">{message}</p> : null}</Presence>
      {blockedReason && !reasonInStage ? <p id={reasonId}>{blockedReason}</p> : null}
      {technicalDetails === 'disclosure' ? (
        <details className="sandbox-runtime-details">
          <summary ref={summaryRef}>Technical details</summary>
          <SandboxRuntimeFacts
            sandboxId={sandboxId}
            update={current}
            target={target}
            recoveryRequestId={recoveryConflict?.requestId}
            copyable
          />
        </details>
      ) : (
        <SandboxRuntimeFacts
          update={current}
          target={target}
          recoveryRequestId={recoveryConflict?.requestId}
        />
      )}
      <Modal
        open={confirmation !== undefined}
        onClose={() => setConfirmation(undefined)}
        title="Confirm runtime retry"
        description={confirmation ? `Runtime image: ${confirmation.target}` : undefined}
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirmation(undefined)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={!canRetry || confirmation?.target !== retryTarget || unresolved}
              onClick={() => {
                if (!confirmation) return;
                setConfirmation(undefined);
                command.start(confirmation.target, parked);
              }}
            >
              Confirm retry
            </Button>
          </>
        }
      >
        {confirmation && confirmation.target !== retryTarget ? (
          <p role="alert">The available Runtime image changed. Reopen Retry to review it.</p>
        ) : undefined}
      </Modal>
    </section>
  );
}
