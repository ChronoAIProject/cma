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
            : sandbox.status !== 'retiring'
              ? 'Completion is unverified. Check the status of this request.'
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
  onViewStatus,
}: {
  readonly footer?: boolean;
  readonly sandboxes: readonly DeletingSandbox[];
  readonly onViewStatus: (id: string) => void;
}) {
  if (sandboxes.length === 0) return null;
  const checking = sandboxes.filter(
    (sandbox) =>
      sandbox.unknown ||
      sandbox.status !== 'retiring' ||
      sandboxRetirementFailed(sandbox) ||
      sandboxRetirementWaitExceeded(sandbox),
  ).length;
  const deleting = sandboxes.length - checking;
  return (
    <details className="deletion-progress" data-navigation-footer={footer || undefined}>
      <summary>
        {checking && deleting
          ? `${deleting} deleting · ${checking} to check`
          : checking
            ? checking === 1
              ? '1 deletion needs checking'
              : `${checking} deletions need checking`
            : deleting === 1
              ? 'Cleaning up 1 sandbox'
              : `Cleaning up ${deleting} sandboxes`}
      </summary>
      <ul className="deletion-progress__list" aria-label="Sandbox deletion progress">
        {sandboxes.map((sandbox) => (
          <DeletionProgressRow key={sandbox.id} sandbox={sandbox} onViewStatus={onViewStatus} />
        ))}
      </ul>
    </details>
  );
}
