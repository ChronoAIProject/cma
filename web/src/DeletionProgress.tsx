import { deletionTarget, type DeletionRequest } from './deletion';
import { deletionDisplayName } from './deletionDisplayName';
import type { NavigationState } from './shell/navigation';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { isFocusAvailable } from './ui/plate';
import styles from './DeletionProgress.module.css';

export function DeletionProgress({
  requests,
  navigation,
  isStopped = () => false,
  getReturnFocus,
  onClose,
  onViewStatus,
}: {
  readonly requests: readonly DeletionRequest[];
  readonly navigation?: NavigationState;
  readonly isStopped?: (request: DeletionRequest) => boolean;
  readonly getReturnFocus?: () => HTMLElement | null;
  readonly onClose: () => void;
  readonly onViewStatus: (request: DeletionRequest) => void;
}) {
  const sandboxNames = new Map(
    navigation?.status === 'ready' && !navigation.refreshError
      ? navigation.items.map(({ sandbox }) => [sandbox.id, sandbox.name])
      : [],
  );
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
          const fallback = `${deletionTarget(action)} ${index + 1}`;
          const label =
            action.kind === 'delete_sandbox'
              ? deletionDisplayName(sandboxNames.get(action.sandboxId), action.sandboxId, fallback)
              : fallback;
          return (
            <li key={request.key}>
              <strong>{label}</strong>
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
              <Button size="sm" placement={styles.control} onClick={() => onViewStatus(request)}>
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
