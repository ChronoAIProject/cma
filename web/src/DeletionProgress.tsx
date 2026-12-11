import { deletionTarget, type DeletionRequest } from './deletion';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { isFocusAvailable } from './ui/plate';
import styles from './DeletionProgress.module.css';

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
      <ul className={styles.requests}>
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

export function deletionReturnFocus(opener: Element | null = document.activeElement) {
  const source = opener instanceof HTMLElement ? new WeakRef(opener) : undefined;
  return () => {
    const original = source?.deref();
    if (
      original &&
      original !== document.body &&
      original !== document.documentElement &&
      isFocusAvailable(original)
    )
      return original;
    const fallback = Array.from(
      document.querySelectorAll<HTMLElement>(
        '[data-deletion-recovery], [data-toast-action="agent-manager:deletions"]',
      ),
    ).find(isFocusAvailable);
    return fallback ?? document.querySelector<HTMLElement>('main[tabindex="-1"]');
  };
}
