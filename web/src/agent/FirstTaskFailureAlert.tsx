import { useState, type Ref } from 'react';
import {
  firstTaskFailureDismissed,
  rememberFirstTaskFailureDismissal,
} from '../state/firstTaskFailureDismissal';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import styles from './AgentSurfaceStates.module.css';

export function FirstTaskFailureAlert({
  owner,
  agentId,
  attempt,
  hasTurn,
  dismissRef,
  restoreDismissFocus,
}: {
  readonly owner: string;
  readonly agentId: string;
  readonly attempt: string;
  readonly hasTurn: boolean;
  readonly dismissRef?: Ref<HTMLButtonElement>;
  readonly restoreDismissFocus?: () => void;
}) {
  const [dismissed, setDismissed] = useState(() =>
    firstTaskFailureDismissed(owner, agentId, attempt),
  );
  if (dismissed) return null;
  const dismissLabel = hasTurn ? 'Dismiss first task failure' : 'Dismiss first message failure';
  return (
    <Alert
      placement={styles.firstTaskFailure}
      tone="error"
      title={hasTurn ? 'First task failed' : 'First message failed'}
      actions={
        <Button
          ref={dismissRef}
          size="responsive"
          icon={<IconCloseOutline16 />}
          aria-label={dismissLabel}
          title={dismissLabel}
          onClick={() => {
            rememberFirstTaskFailureDismissal(owner, agentId, attempt);
            restoreDismissFocus?.();
            setDismissed(true);
          }}
        />
      }
    >
      {hasTurn ? 'Check for partial results before retrying.' : null}
    </Alert>
  );
}
