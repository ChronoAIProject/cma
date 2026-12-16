import { Fragment, useId, useLayoutEffect, useMemo } from 'react';
import { useQuerySession } from '../data/queryIdentity';
import { invalidateToasts, publishToast, setToastScope } from '../state/toasts';
import { deletionDisplayName } from '../deletionDisplayName';
import { deletionTarget, type DeletionRequest } from '../deletion';
import styles from '../DeletionProgress.module.css';
import type { SandboxSummary } from '../api/types';
import {
  sandboxRetirementFailed,
  sandboxRetirementWaitExceeded,
  type SandboxRetirementObservation,
} from '../sandbox/lifecycle';
import { Button } from '../ui/Button';
import { IconWarningOutline16 } from '../ui/icons/IconWarningOutline16';
import { IconCopyOutline16 } from '../ui/icons/IconCopyOutline16';
import './DeletionProgressList.css';

type DeletingSandbox = Pick<SandboxSummary, 'id' | 'name'> &
  SandboxRetirementObservation & {
    readonly unknown?: boolean;
  };

function DeletionProgressRow({
  sandbox,
  onViewStatus,
  unavailable = false,
}: {
  readonly unavailable?: boolean;
  readonly sandbox: DeletingSandbox;
  readonly onViewStatus: (id: string) => void;
}) {
  const name = deletionDisplayName(sandbox.name, sandbox.id);
  const copyAction = useId();
  const { subject, epoch, ready, signal } = useQuerySession();
  const scope = useMemo(
    () => ({
      viewerId: subject ?? null,
      authEpoch: epoch,
      resource: `agent-manager:deletion-reference:${copyAction}`,
    }),
    [subject, epoch, copyAction],
  );
  useLayoutEffect(
    () => () => invalidateToasts(scope),
    [ready, scope, signal, sandbox.status, sandbox.unknown],
  );
  const copyReference = async () => {
    if (!ready || signal?.aborted) return;
    const attempt = { ...scope, stateRevision: crypto.randomUUID() };
    // Supersede pending feedback so a late result cannot replace the latest copy.
    setToastScope(attempt);
    let copied: boolean;
    try {
      await navigator.clipboard.writeText(sandbox.id);
      copied = true;
    } catch {
      // Browser diagnostics can contain the reference itself.
      copied = false;
    }
    if (signal?.aborted) return;
    publishToast({
      id: scope.resource,
      scope: attempt,
      tone: copied ? 'success' : 'error',
      message: copied
        ? 'Support reference copied.'
        : 'Copy unavailable. Try again or contact support.',
    });
  };
  const delayed = !sandbox.unknown && sandboxRetirementWaitExceeded(sandbox);
  const failed = !sandbox.unknown && sandboxRetirementFailed(sandbox);
  return (
    <li className="deletion-progress__row">
      <span className="deletion-progress__name" title={name}>
        {name}
      </span>
      <span className="deletion-progress__state">
        {unavailable ? null : <IconWarningOutline16 />}
        {unavailable
          ? 'Status unavailable'
          : sandbox.unknown
            ? 'Deletion not confirmed'
            : failed
              ? 'Cleanup stopped'
              : delayed
                ? 'Cleanup taking longer'
                : sandbox.status === 'retiring'
                  ? 'Deleting'
                  : 'Deletion requested'}
      </span>
      <p className="deletion-progress__note">
        {unavailable
          ? 'Deletion was accepted. Status checks stopped.'
          : failed
            ? 'Automatic cleanup stopped after repeated failures. Copy the support reference when contacting support.'
            : delayed
              ? 'The expected deletion time has passed. Check status for the latest cleanup progress.'
              : 'Check status for cleanup progress.'}
      </p>
      <div className="deletion-progress__actions">
        <Button
          variant="outline"
          size="sm"
          placement={styles.control}
          aria-label={`View status for ${name}`}
          onClick={() => onViewStatus(sandbox.id)}
        >
          View status
        </Button>
        <Button
          variant="ghost"
          size="sm"
          icon={<IconCopyOutline16 />}
          placement={`${styles.control} ${styles.iconControl}`}
          aria-label={`Copy support reference for ${name}`}
          title="Copy support reference"
          disabled={!ready}
          onClick={() => void copyReference()}
        />
      </div>
    </li>
  );
}

export function DeletionProgressList({
  footer = false,
  sandboxes,
  receipts = [],
  isStopped = () => false,
  onViewStatus,
  onViewReceipt,
}: {
  readonly footer?: boolean;
  readonly sandboxes: readonly DeletingSandbox[];
  readonly receipts?: readonly DeletionRequest[];
  readonly isStopped?: (request: DeletionRequest) => boolean;
  readonly onViewStatus: (id: string) => void;
  readonly onViewReceipt?: (request: DeletionRequest) => void;
}) {
  const remaining = new Set(receipts);
  const rows = sandboxes.map((sandbox) => {
    const receipt = receipts.find(
      ({ action }) => action.kind === 'delete_sandbox' && action.sandboxId === sandbox.id,
    );
    if (receipt) remaining.delete(receipt);
    const unavailable = !!receipt?.checkUnavailable;
    return {
      key: sandbox.id,
      needsCheck:
        unavailable ||
        (receipt !== undefined && isStopped(receipt)) ||
        sandbox.unknown === true ||
        sandboxRetirementFailed(sandbox) ||
        sandboxRetirementWaitExceeded(sandbox),
      row: (
        <DeletionProgressRow
          sandbox={sandbox}
          onViewStatus={receipt && onViewReceipt ? () => onViewReceipt(receipt) : onViewStatus}
          unavailable={unavailable}
        />
      ),
    };
  });
  for (const [index, receipt] of receipts.entries()) {
    if (!remaining.has(receipt)) continue;
    const name = `${deletionTarget(receipt.action)} ${index + 1}`;
    rows.push({
      key: receipt.key,
      needsCheck: !receipt.accepted || !!receipt.checkUnavailable || isStopped(receipt),
      row: (
        <li className="deletion-progress__row">
          <strong className="deletion-progress__name">{name}</strong>
          <p className="deletion-progress__note">
            {receipt.checkUnavailable
              ? 'Deletion was accepted. Status checks stopped.'
              : receipt.accepted
                ? 'Deletion requested'
                : 'Deletion not confirmed'}
          </p>
          <div className="deletion-progress__actions">
            <Button
              variant="outline"
              size="sm"
              placement={styles.control}
              aria-label={`View deletion status for ${name}`}
              onClick={() => onViewReceipt?.(receipt)}
            >
              View status
            </Button>
          </div>
        </li>
      ),
    });
  }
  if (rows.length === 0) return null;
  const needsChecking = rows.filter(({ needsCheck }) => needsCheck).length;
  return (
    <details className="deletion-progress" data-navigation-footer={footer || undefined}>
      <summary
        className={footer ? styles.control : undefined}
        data-deletion-recovery={footer || undefined}
      >
        {needsChecking
          ? needsChecking === 1
            ? '1 deletion needs checking'
            : `${needsChecking} deletions need checking`
          : remaining.size > 0
            ? 'Deletion progress'
            : sandboxes.length === 1
              ? 'Cleaning up 1 sandbox'
              : `Cleaning up ${sandboxes.length} sandboxes`}
      </summary>
      <ul
        className="deletion-progress__list"
        aria-label={remaining.size ? 'Deletion progress' : 'Sandbox deletion progress'}
      >
        {rows
          .sort((left, right) => Number(right.needsCheck) - Number(left.needsCheck))
          .map(({ key, row }) => (
            <Fragment key={key}>{row}</Fragment>
          ))}
      </ul>
    </details>
  );
}
