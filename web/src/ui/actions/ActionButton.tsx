import { useId, type ReactElement } from 'react';
import { Button } from '../Button';
import type { ActionButtonProps } from './types';

export function ActionButton({
  action,
  operation = 'execute',
  'aria-describedby': describedBy,
  ...props
}: ActionButtonProps): ReactElement {
  const pendingId = useId();
  const execute = operation === 'execute';
  const enabled = execute ? action.canRun : action.canReconcile;
  const reason = execute && !action.availability.allowed ? action.availability.reasonId : undefined;
  const description = [describedBy, action.busy ? pendingId : reason].filter(Boolean).join(' ');
  return (
    <>
      <Button
        {...props}
        type="button"
        aria-disabled={!enabled || undefined}
        aria-busy={action.busy || undefined}
        aria-describedby={description || undefined}
        onClick={() => void (execute ? action.run() : action.reconcile())}
      />
      {action.busy && (
        <span id={pendingId} hidden>
          {action.pendingLabel}
        </span>
      )}
    </>
  );
}
