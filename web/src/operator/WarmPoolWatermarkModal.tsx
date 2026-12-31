import { useId, useState } from 'react';
import type { WarmPoolView } from '@cma/client';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import type { OperatorFailure } from '../data/operator/failure';
import { FailureNotice } from './records';
import styles from './WarmPools.module.css';

/**
 * Single confirmation dialog for resolving `target_watermark_drift`.
 *
 * Aligns strictly with the backend target fence: operator watermark repair
 * accepts only the live provider capacity or zero. When live capacity is
 * unknown, never guess a non-zero count — only refresh or drain to zero.
 */
export function WarmPoolWatermarkModal({
  open,
  preferredTarget,
  pool,
  label,
  busy,
  needsReview,
  failure,
  onClose,
  onConfirm,
  onReread,
}: {
  readonly open: boolean;
  readonly preferredTarget?: number | undefined;
  readonly pool: WarmPoolView;
  readonly label: string;
  readonly busy: boolean;
  readonly needsReview: boolean;
  readonly failure?: OperatorFailure | undefined;
  readonly onClose: () => void;
  readonly onConfirm: (replicas: number) => void;
  readonly onReread: () => void;
}) {
  const radioName = useId();
  const [choice, setChoice] = useState<'live' | 'zero'>(preferredTarget === 0 ? 'zero' : 'live');
  const [lastKey, setLastKey] = useState<string>();
  const openKey = open ? `${pool.id}:${String(preferredTarget ?? 'default')}` : undefined;
  if (openKey !== undefined && openKey !== lastKey) {
    setLastKey(openKey);
    setChoice(preferredTarget === 0 ? 'zero' : 'live');
  } else if (openKey === undefined && lastKey !== undefined) {
    setLastKey(undefined);
  }

  const live =
    typeof pool.provider_target_replicas === 'number' ? pool.provider_target_replicas : undefined;
  const knownPositive = live !== undefined && live > 0;
  const selectedTarget = knownPositive && choice === 'live' ? live : 0;

  const confirm = (replicas: number) => {
    if (!open || busy || needsReview) return;
    onConfirm(replicas);
  };

  return (
    <Modal
      open={open}
      title="Reconcile warm pool watermark"
      onClose={onClose}
      recoverFocusOnContentChange
      footer={
        <div className="operator-actions">
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          {live === undefined || needsReview ? (
            <Button variant="outline" disabled={busy} onClick={onReread}>
              Read current target
            </Button>
          ) : null}
          {live === undefined ? (
            <Button variant="primary" disabled={busy || needsReview} onClick={() => confirm(0)}>
              Confirm drain to zero (0)
            </Button>
          ) : (
            <Button
              variant="primary"
              disabled={busy || needsReview}
              onClick={() => confirm(selectedTarget)}
            >
              {selectedTarget > 0
                ? `Adopt live provider count (${selectedTarget})`
                : 'Drain to zero (0)'}
            </Button>
          )}
        </div>
      }
    >
      {live === undefined ? (
        <>
          <p className={styles.confirmation}>
            Pool {pool.id} ({label}) has watermark drift: recorded desired target is{' '}
            {pool.target_replicas}, and the live provider target is currently unknown.
          </p>
          <p>
            Read the current target to observe the live provider count before adopting a non-zero
            target, or confirm draining spare capacity to 0. Claimed Sandboxes keep running.
          </p>
        </>
      ) : (
        <>
          <p className={styles.confirmation}>
            Pool {pool.id} ({label}) has watermark drift: recorded desired target is{' '}
            {pool.target_replicas}, while the live provider target is {live}.
          </p>
          <p>
            Watermark recovery only accepts the live provider count
            {live > 0 ? ` (${live}) or 0 to drain spare capacity` : ' (0)'}. Claimed Sandboxes keep
            running.
          </p>
          {knownPositive ? (
            <fieldset className={styles.choices}>
              <legend>Recovery target</legend>
              <label>
                <input
                  type="radio"
                  name={radioName}
                  value={live}
                  checked={choice === 'live'}
                  disabled={busy || needsReview}
                  onChange={() => setChoice('live')}
                />
                <span>Adopt live provider count ({live})</span>
              </label>
              <label>
                <input
                  type="radio"
                  name={radioName}
                  value={0}
                  checked={choice === 'zero'}
                  disabled={busy || needsReview}
                  onChange={() => setChoice('zero')}
                />
                <span>Drain to zero (0)</span>
              </label>
            </fieldset>
          ) : null}
        </>
      )}
      <FailureNotice failure={failure} />
      {needsReview ? <p>Read the current target before confirming this change.</p> : null}
    </Modal>
  );
}
