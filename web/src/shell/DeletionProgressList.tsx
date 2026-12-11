import { useId, useLayoutEffect, useMemo } from 'react';
import { useQuerySession } from '../data/queryIdentity';
import { invalidateToasts, publishToast, setToastScope } from '../state/toasts';
import { deletionDisplayName } from '../deletionDisplayName';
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
}: {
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
      stateRevision: JSON.stringify([sandbox.status, sandbox.unknown]),
    }),
    [subject, epoch, copyAction, sandbox.status, sandbox.unknown],
  );
  useLayoutEffect(() => {
    if (!ready) return;
    setToastScope(scope);
    return () => invalidateToasts(scope);
  }, [ready, scope]);
  const copyReference = () => {
    if (!ready || signal?.aborted) return;
    void Promise.resolve()
      .then(() => {
        signal?.throwIfAborted();
        return navigator.clipboard.writeText(sandbox.id);
      })
      .then(
        () =>
          publishToast({
            id: scope.resource,
            scope,
            tone: 'success',
            message: 'Support reference copied.',
          }),
        () =>
          publishToast({
            id: scope.resource,
            scope,
            tone: 'error',
            message: 'Copy unavailable. Try again or contact support.',
          }),
      );
  };
  const delayed = !sandbox.unknown && sandboxRetirementWaitExceeded(sandbox);
  const failed = !sandbox.unknown && sandboxRetirementFailed(sandbox);
  return (
    <li className="deletion-progress__row">
      <span className="deletion-progress__name" title={name}>
        {name}
      </span>
      <span className="deletion-progress__state">
        <IconWarningOutline16 />
        {sandbox.unknown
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
        {failed
          ? 'Automatic cleanup stopped after repeated failures. Copy the support reference when contacting support.'
          : delayed
            ? 'The expected deletion time has passed. Check status for the latest cleanup progress.'
            : 'Check status for cleanup progress.'}
      </p>
      <div className="deletion-progress__actions">
        <Button
          size="sm"
          placement={styles.control}
          aria-label={`View status for ${name}`}
          onClick={() => onViewStatus(sandbox.id)}
        >
          View status
        </Button>
        <Button
          size="sm"
          icon={<IconCopyOutline16 />}
          placement={`${styles.control} ${styles.iconControl}`}
          aria-label={`Copy support reference for ${name}`}
          title="Copy support reference"
          disabled={!ready}
          onClick={copyReference}
        />
      </div>
    </li>
  );
}

export function DeletionProgressList({
  footer = false,
  sandboxes,
  onViewStatus,
}: {
  readonly footer?: boolean;
  readonly sandboxes: readonly DeletingSandbox[];
  readonly onViewStatus: (id: string) => void;
}) {
  if (sandboxes.length === 0) return null;
  return (
    <details className="deletion-progress" data-navigation-footer={footer || undefined}>
      <summary>
        {sandboxes.some(
          (sandbox) =>
            sandbox.unknown ||
            sandboxRetirementFailed(sandbox) ||
            sandboxRetirementWaitExceeded(sandbox),
        )
          ? sandboxes.length === 1
            ? '1 deletion needs checking'
            : `${sandboxes.length} deletions need checking`
          : sandboxes.length === 1
            ? 'Cleaning up 1 sandbox'
            : `Cleaning up ${sandboxes.length} sandboxes`}
      </summary>
      <ul className="deletion-progress__list" aria-label="Sandbox deletion progress">
        {sandboxes.map((sandbox) => (
          <DeletionProgressRow key={sandbox.id} sandbox={sandbox} onViewStatus={onViewStatus} />
        ))}
      </ul>
    </details>
  );
}
