import { useId, type ReactElement } from 'react';
import { Button } from '../Button';
import type { ActionButtonProps } from './types';

export function ActionButton({
  action,
  operation = 'execute',
  showPendingLabel = false,
  'aria-describedby': describedBy,
  children,
  ...props
}: ActionButtonProps): ReactElement {
  const pendingId = useId();
  const execute = operation === 'execute';
  const enabled = execute ? action.canRun : action.canReconcile;
  const visiblePending = action.busy && showPendingLabel;
  const describePending = action.busy && !visiblePending;
  const reason =
    !action.busy && execute && !action.availability.allowed
      ? action.availability.reasonId
      : undefined;
  const description = [describedBy, describePending ? pendingId : reason].filter(Boolean).join(' ');
  return (
    <>
      <Button
        {...props}
        type="button"
        aria-disabled={!enabled || undefined}
        aria-busy={action.busy || undefined}
        aria-describedby={description || undefined}
        data-visible-pending={visiblePending || undefined}
        onClick={() => void (execute ? action.run() : action.reconcile())}
      >
        {visiblePending ? action.pendingLabel : children}
      </Button>
      {describePending && (
        <span id={pendingId} hidden>
          {action.pendingLabel}
        </span>
      )}
    </>
  );
}
