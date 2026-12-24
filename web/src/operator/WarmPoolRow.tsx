import { useOperatorReadActions } from '../data/operator/reads';
import { Fragment, useId, useRef, useState } from 'react';
import type { WarmPoolView } from '@cma/client';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import { TableActions, TableCell, TableNote } from '../ui/Table';
import type { StatusTone } from '../vocabulary/status';
import type { OperatorClient } from '../api/operator';
import { operatorFailure, type OperatorFailure } from '../data/operator/failure';
import { FailureNotice } from './records';
import { ValidatedNumberInput } from './ValidatedNumberInput';
import { isDrainedHistoricalPool, WarmPoolDiagnostics } from './WarmPoolDiagnostics';
import { validPoolNumber } from './WarmPoolFields';
import { WarmPoolImage } from './WarmPoolImage';
import { WarmPoolDetails } from './WarmPoolDetails';
import styles from './WarmPools.module.css';
import { warmPoolIdentity, warmPoolImageContext, warmPoolSizeLabel } from './warmPoolLabels';
import { WarmPoolWatermarkModal } from './WarmPoolWatermarkModal';

const STATUS = {
  pending: { label: 'Pending', tone: 'active' },
  ready: { label: 'Ready', tone: 'neutral' },
  disabled: { label: 'Disabled', tone: 'muted' },
  unavailable: { label: 'Unavailable', tone: 'warning' },
} as const satisfies Record<
  WarmPoolView['status'],
  { readonly label: string; readonly tone: StatusTone }
>;

export function warmPoolColumns(previousRuntime: boolean) {
  return [
    { header: 'Size' },
    { header: 'Status' },
    { header: 'Desired', align: 'end' as const },
    { header: 'Ready', align: 'end' as const },
    { header: 'Provider target', align: 'end' as const },
    { header: 'Pending', align: 'end' as const },
    // A previous runtime is never prewarmed again, so it has no target to edit.
    ...(previousRuntime ? [] : [{ header: 'Target' }]),
  ];
}

function mergeReconcileView(previous: WarmPoolView, updated: WarmPoolView): WarmPoolView {
  if (
    !updated.observed &&
    previous.observed &&
    updated.revision === previous.revision &&
    updated.target_replicas === previous.target_replicas
  ) {
    return {
      ...previous,
      ...updated,
      observed: previous.observed,
      ready_replicas: previous.ready_replicas,
      provider_target_replicas:
        updated.provider_target_replicas ?? previous.provider_target_replicas,
      status: previous.status,
      retirement_status: updated.retirement_status ?? previous.retirement_status,
      error: updated.error ?? previous.error,
      current_runtime: updated.current_runtime ?? previous.current_runtime,
    };
  }
  return {
    ...updated,
    current_runtime: updated.current_runtime ?? previous.current_runtime,
  };
}

function watermarkGuidance(liveProviderTarget: number | undefined): string {
  if (liveProviderTarget === undefined) {
    return 'Live provider target is unknown. Read the current target before adopting a non-zero count, or enter 0 to drain.';
  }
  if (liveProviderTarget === 0) {
    return 'Watermark recovery requires entering 0 to match the live provider target.';
  }
  return `Watermark recovery requires the live provider target (${liveProviderTarget}) or 0.`;
}

/**
 * One warm pool as a table row, with its own note row beneath it.
 *
 * Every write names the revision it read. A conflict or an unconfirmed
 * outcome keeps the operator's draft and blocks further writes until the
 * current target has been read, so a change is never repeated blindly.
 */
export function WarmPoolRow({
  client,
  pool,
  previousRuntime = false,
  currentDefault = false,
  replacementNote,
  runtimeVersion,
  disambiguator,
  onChanged,
}: {
  readonly client: OperatorClient;
  readonly pool: WarmPoolView;
  readonly previousRuntime?: boolean;
  readonly currentDefault?: boolean;
  readonly replacementNote?: string;
  readonly runtimeVersion?: string | undefined;
  readonly disambiguator?: string | undefined;
  readonly onChanged: (pool: WarmPoolView) => void;
}) {
  const watermarkHintId = useId();
  const reads = useOperatorReadActions(client);
  const [target, setTarget] = useState(String(pool.target_replicas));
  const [revision, setRevision] = useState(pool.revision);
  const [pendingAction, setPendingAction] = useState<'saving' | 'retrying' | 'reading'>();
  const [review, setReview] = useState(false);
  const [failure, setFailure] = useState<OperatorFailure>();
  const [statusMessage, setStatusMessage] = useState<string>();
  const [disableRequested, setDisableRequested] = useState(false);
  const [watermarkModal, setWatermarkModal] = useState<{ readonly preferred?: number }>();
  const disableConfirmation = useRef(false);
  const watermarkConfirmation = useRef(false);
  const submitting = useRef(false);

  const busy = pendingAction !== undefined;
  const saving = pendingAction === 'saving';
  const retrying = pendingAction === 'retrying';
  const watermarkDrift =
    !previousRuntime && pool.reconciliation_failure?.reason === 'target_watermark_drift';
  const watermarkOpen = watermarkDrift && watermarkModal !== undefined;
  const modalOpen = disableRequested || watermarkOpen;
  const needsReview = review || revision !== pool.revision;

  const cancelDisable = () => {
    disableConfirmation.current = false;
    setDisableRequested(false);
  };
  const openWatermarkModal = (preferred?: number) => {
    watermarkConfirmation.current = true;
    setWatermarkModal(preferred === undefined ? {} : { preferred });
  };
  const closeWatermarkModal = () => {
    watermarkConfirmation.current = false;
    setWatermarkModal(undefined);
  };

  async function save(replicas: number) {
    if (submitting.current || needsReview || (previousRuntime && replicas !== 0)) return;
    submitting.current = true;
    setPendingAction('saving');
    setFailure(undefined);
    setStatusMessage(undefined);
    try {
      const updated = await client.admin.resizeWarmPool(pool.id, {
        expected_revision: revision,
        target_replicas: replicas,
      });
      setTarget(String(updated.target_replicas));
      setRevision(updated.revision);
      setStatusMessage('Target saved.');
      onChanged(updated);
    } catch (error) {
      const problem = operatorFailure(error);
      setFailure(problem);
      setReview(problem.conflict || problem.uncertain);
    } finally {
      submitting.current = false;
      setPendingAction(undefined);
    }
  }

  async function retryNow() {
    if (submitting.current || needsReview) return;
    submitting.current = true;
    setPendingAction('retrying');
    setFailure(undefined);
    setStatusMessage(undefined);
    try {
      const updated = await client.admin.reconcileWarmPool(pool.id, {
        expected_revision: revision,
      });
      const merged = mergeReconcileView(pool, updated);
      setRevision(merged.revision);
      setStatusMessage('Retry queued.');
      onChanged(merged);
    } catch (error) {
      const problem = operatorFailure(error);
      setFailure(problem);
      setReview(problem.conflict || problem.uncertain);
    } finally {
      submitting.current = false;
      setPendingAction(undefined);
    }
  }

  async function reread() {
    if (submitting.current) return;
    submitting.current = true;
    setPendingAction('reading');
    try {
      const result = await reads.pools();
      const current = result.items.find((item) => item.id === pool.id);
      if (current === undefined) throw new Error('Pool missing');
      setTarget(String(current.target_replicas));
      setRevision(current.revision);
      setReview(false);
      setFailure(undefined);
      setStatusMessage(undefined);
      if (current.reconciliation_failure?.reason !== 'target_watermark_drift') {
        closeWatermarkModal();
      }
      onChanged(current);
    } catch (error) {
      setFailure(operatorFailure(error));
    } finally {
      submitting.current = false;
      setPendingAction(undefined);
    }
  }

  const ready = pool.observed ? pool.ready_replicas : null;
  const pending = ready === null ? null : Math.max(0, pool.target_replicas - ready);
  const label = warmPoolSizeLabel(pool);
  const poolLabel = warmPoolIdentity(pool, runtimeVersion, disambiguator);
  const imageContext = warmPoolImageContext(pool, disambiguator);
  const status = STATUS[pool.status];
  const retiringAtZero = previousRuntime && pool.target_replicas === 0;
  const drainedHistorical = retiringAtZero && isDrainedHistoricalPool(pool);
  const liveProviderTarget =
    typeof pool.provider_target_replicas === 'number' ? pool.provider_target_replicas : undefined;

  const validTarget = validPoolNumber(target);
  const enteredTarget = validTarget ? Number(target) : undefined;
  const watermarkTargetAllowed =
    enteredTarget !== undefined &&
    (enteredTarget === 0 ||
      (liveProviderTarget !== undefined && enteredTarget === liveProviderTarget));
  const watermarkTargetDisallowed = watermarkDrift && validTarget && !watermarkTargetAllowed;
  const canSubmitTarget = watermarkDrift
    ? watermarkTargetAllowed
    : validTarget && enteredTarget !== pool.target_replicas;
  const canRetryActive =
    !previousRuntime &&
    !watermarkDrift &&
    (pool.error !== null || pool.reconciliation_failure !== undefined);

  const note =
    !pool.observed ||
    pool.error !== null ||
    pool.reconciliation_failure !== undefined ||
    failure !== undefined ||
    needsReview ||
    statusMessage !== undefined;

  return (
    <Fragment>
      <tr aria-label={`Warm pool ${label}`}>
        <TableCell>
          <span className={styles.size}>{label}</span>
          {replacementNote && <p className="operator-notice">{replacementNote}</p>}
          {previousRuntime ? (
            <WarmPoolImage image={pool.image} version={runtimeVersion} context={imageContext} />
          ) : null}
          {currentDefault ? <span className={styles.tag}>Default pool for new Agents</span> : null}
          {pool.config_sha256 ? (
            <WarmPoolDetails label="Pool configuration" context={poolLabel}>
              <dl className={styles.diagnostics}>
                <dt>Pool ID</dt>
                <dd>
                  <code>{pool.id}</code>
                </dd>
                <dt>SHA-256</dt>
                <dd>
                  <code>{pool.config_sha256}</code>
                </dd>
              </dl>
            </WarmPoolDetails>
          ) : null}
          {pool.reconciliation_failure === undefined ? (
            <WarmPoolDiagnostics pool={pool} poolLabel={poolLabel} />
          ) : null}
        </TableCell>
        <TableCell>
          <Badge tone={status.tone}>{status.label}</Badge>
        </TableCell>
        <TableCell align="end">
          <span className={styles.fieldLabel} aria-hidden="true">
            Desired
          </span>
          {pool.target_replicas}
        </TableCell>
        <TableCell align="end">
          <span className={styles.fieldLabel} aria-hidden="true">
            Ready
          </span>
          {ready ?? 'Unknown'}
        </TableCell>
        <TableCell align="end">
          <span className={styles.fieldLabel} aria-hidden="true">
            Provider target
          </span>
          {pool.provider_target_replicas ?? 'Unknown'}
        </TableCell>
        <TableCell align="end">
          <span className={styles.fieldLabel} aria-hidden="true">
            Pending
          </span>
          {pending ?? 'Unknown'}
        </TableCell>
        {previousRuntime ? null : (
          <TableCell>
            <form
              className={styles.target}
              onSubmit={(event) => {
                event.preventDefault();
                if (!canSubmitTarget || enteredTarget === undefined) return;
                if (watermarkDrift) {
                  openWatermarkModal(enteredTarget);
                } else {
                  void save(enteredTarget);
                }
              }}
            >
              <ValidatedNumberInput
                placement={styles.inputPlacement}
                aria-label={`Ready Sandbox target for ${poolLabel}`}
                required
                min={0}
                max={1000}
                step={1}
                value={target}
                invalid={watermarkTargetDisallowed}
                describedBy={watermarkDrift ? watermarkHintId : undefined}
                disabled={busy || needsReview || modalOpen}
                onChange={(event) => {
                  setTarget(event.target.value);
                  setStatusMessage(undefined);
                }}
              />
              <Button
                type="submit"
                variant="outline"
                size="sm"
                aria-label={`Update target for ${poolLabel}`}
                disabled={busy || needsReview || modalOpen || !canSubmitTarget}
              >
                {saving ? 'Updating…' : 'Update target'}
              </Button>
            </form>
          </TableCell>
        )}
        <TableActions>
          {retiringAtZero ? (
            drainedHistorical ? (
              <span className={styles.actionStatus}>Drained</span>
            ) : (
              <div className={styles.rowActions}>
                <span className={styles.actionStatus}>
                  {pool.retirement_status === 'drained'
                    ? 'Drained'
                    : pool.status === 'disabled' && !pool.retirement_status
                      ? 'Disabled'
                      : 'Retiring'}
                </span>
                <Button
                  variant="outline"
                  size="sm"
                  aria-label={`Retry now for ${poolLabel}`}
                  disabled={busy || needsReview || modalOpen}
                  onClick={() => void retryNow()}
                >
                  {retrying ? 'Retrying…' : 'Retry now'}
                </Button>
              </div>
            )
          ) : (
            <Button
              variant="danger"
              size="sm"
              aria-label={`Disable pool for ${poolLabel}`}
              // Keep the opener enabled while its dialog is mounted so the
              // shared focus hook can return focus after Escape or Cancel.
              disabled={busy || needsReview || pool.target_replicas === 0}
              aria-disabled={modalOpen || undefined}
              onClick={() => {
                if (modalOpen) return;
                disableConfirmation.current = true;
                setDisableRequested(true);
              }}
            >
              Disable pool
            </Button>
          )}
        </TableActions>
      </tr>
      {note ? (
        <TableNote>
          <div className={styles.note}>
            {!pool.observed ? <p>Waiting for the controller to confirm current capacity.</p> : null}
            {pool.error ? (
              <p className="operator-failure" role="alert">
                {pool.error}
              </p>
            ) : null}
            {pool.reconciliation_failure !== undefined ? (
              <WarmPoolDiagnostics pool={pool} poolLabel={poolLabel} />
            ) : null}
            {watermarkDrift ? (
              <div className={styles.recovery}>
                <p id={watermarkHintId}>{watermarkGuidance(liveProviderTarget)}</p>
                <div className="operator-actions">
                  <Button
                    size="sm"
                    variant="primary"
                    aria-label={`Reconcile watermark for ${poolLabel}`}
                    disabled={busy || needsReview || modalOpen}
                    onClick={() => openWatermarkModal()}
                  >
                    Reconcile watermark
                  </Button>
                </div>
              </div>
            ) : null}
            {canRetryActive ? (
              <div className="operator-actions">
                <Button
                  variant="outline"
                  size="sm"
                  aria-label={`Retry now for ${poolLabel}`}
                  disabled={busy || needsReview || modalOpen}
                  onClick={() => void retryNow()}
                >
                  {retrying ? 'Retrying…' : 'Retry now'}
                </Button>
              </div>
            ) : null}
            <FailureNotice failure={failure} />
            {needsReview ? (
              <div className="operator-actions">
                <p role="status">
                  Your draft is retained. Read the current target before making another change.
                </p>
                <Button
                  variant="outline"
                  size="sm"
                  aria-label={`Read current target for ${poolLabel}`}
                  disabled={busy}
                  onClick={() => void reread()}
                >
                  Read current target
                </Button>
              </div>
            ) : null}
            {statusMessage ? <p role="status">{statusMessage}</p> : null}
          </div>
        </TableNote>
      ) : null}
      <Modal
        open={disableRequested}
        title="Disable warm pool"
        onClose={cancelDisable}
        footer={
          <div className="operator-actions">
            <Button variant="outline" onClick={cancelDisable}>
              Cancel
            </Button>
            <Button
              variant="danger"
              disabled={busy || needsReview || pool.target_replicas === 0}
              onClick={() => {
                // The closing dialog can retain its old handler during its exit animation.
                if (
                  !disableConfirmation.current ||
                  busy ||
                  needsReview ||
                  pool.target_replicas === 0
                )
                  return;
                cancelDisable();
                void save(0);
              }}
            >
              Confirm disable
            </Button>
          </div>
        }
      >
        <p className={styles.confirmation}>
          Disable pool {pool.id} ({label}), reducing its target from {pool.target_replicas} to 0?
          This removes spare capacity for new work. Claimed Sandboxes keep running.
        </p>
        {needsReview ? <p>Read the current target before confirming this change.</p> : null}
      </Modal>
      <WarmPoolWatermarkModal
        open={watermarkOpen}
        preferredTarget={watermarkModal?.preferred}
        pool={pool}
        label={label}
        busy={busy}
        needsReview={needsReview}
        failure={failure}
        onClose={closeWatermarkModal}
        onConfirm={(replicas) => {
          if (!watermarkConfirmation.current || busy || needsReview) return;
          closeWatermarkModal();
          void save(replicas);
        }}
        onReread={() => void reread()}
      />
    </Fragment>
  );
}
