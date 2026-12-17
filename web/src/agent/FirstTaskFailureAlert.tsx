import { useState, type Ref } from 'react';
import {
  firstTaskFailureDismissed,
  rememberFirstTaskFailureDismissal,
} from '../state/firstTaskFailureDismissal';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import styles from './AgentSurfaceStates.module.css';

const dismissLabel = 'Dismiss first task failure';

export function FirstTaskFailureAlert({
  owner,
  agentId,
  attempt,
  dismissRef,
}: {
  readonly owner: string;
  readonly agentId: string;
  readonly attempt: string;
  readonly dismissRef?: Ref<HTMLButtonElement>;
}) {
  const [dismissed, setDismissed] = useState(() =>
    firstTaskFailureDismissed(owner, agentId, attempt),
  );
  if (dismissed) return null;
  return (
    <Alert
      placement={styles.firstTaskFailure}
      tone="error"
      title="First task failed"
      actions={
        <Button
          ref={dismissRef}
          size="responsive"
          icon={<IconCloseOutline16 />}
          aria-label={dismissLabel}
          title={dismissLabel}
          onClick={() => {
            rememberFirstTaskFailureDismissal(owner, agentId, attempt);
            setDismissed(true);
          }}
        />
      }
    >
      Check for partial results before retrying.
    </Alert>
  );
}
