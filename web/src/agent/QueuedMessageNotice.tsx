import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import type { QueuedMessageControl } from './transport/queuedStatus';

export function QueuedMessageNotice({
  control,
  readOnly,
}: {
  readonly control?: QueuedMessageControl;
  readonly readOnly: boolean;
}) {
  if (control === undefined) return null;
  return (
    <>
      {control.error === undefined ? null : (
        <div className="agent-action-error" role="alert">
          {control.error}
        </div>
      )}
      {control.notice === undefined ? null : (
        <div className="agent-action-error">
          <AsyncStatus
            as="span"
            kind="refresh"
            message={
              control.message === undefined
                ? control.notice
                : `${control.notice} ${control.message.length > 160 ? `${control.message.slice(0, 160)}…` : control.message}`
            }
          />
          {readOnly ? null : control.needsRecovery ? (
            <Button size="sm" disabled={control.busy} onClick={() => void control.recover()}>
              Recover cancellation
            </Button>
          ) : control.message === undefined ? null : (
            <Button size="sm" disabled={!control.canCancel} onClick={() => void control.cancel()}>
              Cancel queued message
            </Button>
          )}
        </div>
      )}
    </>
  );
}
