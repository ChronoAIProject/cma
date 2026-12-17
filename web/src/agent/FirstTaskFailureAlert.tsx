import { useState } from 'react';
import { browserStorage } from '../state/persisted';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { focusTarget } from '../ui/focus';
import { IconCloseOutline16 } from '../ui/icons';
import styles from './AgentSurfaceStates.module.css';

const dismissLabel = 'Dismiss first task failure';

export function FirstTaskFailureAlert({
  owner,
  agentId,
  attempt,
}: {
  readonly owner: string;
  readonly agentId: string;
  readonly attempt: string;
}) {
  const storageKey = `cma:first-task-failure:${JSON.stringify([owner, agentId])}`;
  const [dismissed, setDismissed] = useState(() => {
    try {
      return browserStorage().getItem(storageKey) === attempt;
    } catch {
      return false;
    }
  });
  if (dismissed) return null;
  return (
    <Alert
      placement={styles.firstTaskFailure}
      tone="error"
      title="First task failed"
      actions={
        <Button
          size="responsive"
          icon={<IconCloseOutline16 />}
          aria-label={dismissLabel}
          title={dismissLabel}
          onClick={(event) => {
            try {
              browserStorage().setItem(storageKey, attempt);
            } catch {
              // The current view can still dismiss the notice.
            }
            const surface = event.currentTarget.closest('[data-active-conversation]');
            focusTarget(
              surface?.querySelector<HTMLElement>('.agent-composer textarea:not(:disabled)') ??
                surface?.querySelector<HTMLElement>('h1[tabindex]'),
              { preventScroll: true },
            );
            setDismissed(true);
          }}
        />
      }
    >
      Check for partial results before retrying.
    </Alert>
  );
}
