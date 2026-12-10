import { deletionTarget, type DeletionRequest } from './deletion';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { IconCloseOutline16 } from './ui/icons';
import './DeletionNotice.css';

export function DeletionNotice({
  requests,
  isStopped = () => false,
  disabled,
  onViewStatus,
  onDismiss,
}: {
  readonly requests: readonly DeletionRequest[];
  readonly isStopped?: (request: DeletionRequest) => boolean;
  readonly disabled: boolean;
  readonly onViewStatus: () => void;
  readonly onDismiss: () => void;
}) {
  if (requests.length === 0) return null;
  const pending = requests.filter((request) => !isStopped(request));
  const unconfirmed = pending.filter((request) => !request.accepted).length;
  const kind = pending[0]?.action.kind;
  const resource = pending.every((request) => request.action.kind === kind)
    ? kind === 'delete_sandbox'
      ? 'environment'
      : kind === 'delete_agent'
        ? 'Agent'
        : 'Workspace'
    : 'resource';
  const count = pending.length;
  const stopped = requests.length - count;
  const summary = !count
    ? ''
    : unconfirmed === 0
      ? `Deleting ${count} ${resource}${count === 1 ? '' : 's'}`
      : `${count} deletion request${count === 1 ? '' : 's'} · ${unconfirmed} unconfirmed`;
  return (
    <section className="deletion-summary deletion-summary--aggregate" aria-label="Deletion request">
      <p role="status">
        {[summary, stopped ? `${stopped} needs attention` : ''].filter(Boolean).join(' · ')}
      </p>
      <div className="deletion-summary__actions">
        <Button size="sm" disabled={disabled} onClick={onViewStatus}>
          View status
        </Button>
        <Button
          size="sm"
          aria-label="Dismiss deletion notice"
          icon={<IconCloseOutline16 size={14} />}
          onClick={onDismiss}
        />
      </div>
    </section>
  );
}

export function DeletionProgress({
  requests,
  isStopped = () => false,
  getReturnFocus,
  onClose,
  onViewStatus,
}: {
  readonly requests: readonly DeletionRequest[];
  readonly isStopped?: (request: DeletionRequest) => boolean;
  readonly getReturnFocus?: () => HTMLElement | null;
  readonly onClose: () => void;
  readonly onViewStatus: (request: DeletionRequest) => void;
}) {
  return (
    <Modal
      open
      title="Deletion progress"
      getReturnFocus={getReturnFocus}
      recoverFocusOnContentChange
      onClose={onClose}
    >
      <ul className="deletion-summary__requests">
        {requests.map((request, index) => {
          const action = request.action;
          const id =
            action.kind === 'delete_sandbox'
              ? action.sandboxId
              : action.kind === 'delete_agent'
                ? action.agentId
                : action.workspaceId;
          return (
            <li key={request.key}>
              <p>
                {deletionTarget(action)}{' '}
                {isStopped(request)
                  ? 'deletion stopped.'
                  : !request.accepted
                    ? 'delete request is not confirmed.'
                    : action.kind === 'delete_sandbox'
                      ? 'delete request accepted. Open the receipt to check the current cleanup status.'
                      : 'delete request accepted. Cleanup continues in the background.'}
              </p>
              <code>{id}</code>
              <Button size="sm" onClick={() => onViewStatus(request)}>
                View {deletionTarget(action)} deletion status ({index + 1})
              </Button>
            </li>
          );
        })}
      </ul>
    </Modal>
  );
}
