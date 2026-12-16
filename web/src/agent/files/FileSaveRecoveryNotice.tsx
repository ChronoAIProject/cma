import { useContext } from 'react';
import { Button } from '../../ui/Button';
import { ComputerContext } from '../environment/context';
import type { FileSaveFailure } from '../../data/agentFiles/save';
import { useFileSaveRecovery } from '../environment/observation';
import styles from './FileSaveRecoveryNotice.module.css';

const message: Record<FileSaveFailure, string> = {
  conflict: 'Save failed. File changed.',
  unavailable: 'Save failed. Service unavailable.',
};

export function FileSaveRecoveryNotice({ enabled = true }: { readonly enabled?: boolean }) {
  const observation = useContext(ComputerContext);
  const recovery = useFileSaveRecovery(enabled ? observation : undefined);
  if (!recovery) return null;
  return (
    <div className={styles.slot}>
      <div className={`agent-composer__notice ${styles.notice}`}>
        <p role="alert" aria-atomic="true">
          {message[recovery.failure]}
        </p>
        <Button
          variant="outline"
          size="responsive"
          onClick={(event) => recovery.openDraft(event.currentTarget)}
        >
          Open draft
        </Button>
      </div>
    </div>
  );
}
