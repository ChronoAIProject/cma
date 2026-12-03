import { useRef, useState } from 'react';
import { useConnectionWizardRead } from '../data/connections/transientRead';
import { ConnectionWizardSequence } from './ConnectionWizardSequence';
import type { ConnectionClient, ConnectionReport, ConnectionTarget } from './client';

export { RepositoryConnectionRepair } from './RepositoryConnectionRepair';

export interface WizardProps {
  readonly target: ConnectionTarget;
  readonly onReady: (report: ConnectionReport) => void;
  readonly onCancel?: () => void;
  readonly forceSubscription?: boolean;
  readonly expectedOwner?: string;
  readonly presentation?: 'inline' | 'dialog';
  readonly dialogTitle?: string;
  readonly description?: string;
  readonly repositoryRecovery?: boolean;
  readonly client?: ConnectionClient;
}

export function ConnectionWizard(props: WizardProps) {
  const [retry, setRetry] = useState(0);
  const authority = useConnectionWizardRead(props.target.type === 'launch', props.expectedOwner);
  // Rechecking this wizard cannot rearm the action that opened it.
  const recoverySelected = useRef(false);
  return (
    <ConnectionWizardSequence
      key={JSON.stringify([
        props.target,
        props.forceSubscription === true,
        props.expectedOwner,
        retry,
        authority.subject,
        authority.epoch,
      ])}
      {...props}
      expectedOwner={props.expectedOwner ?? authority.subject}
      read={authority.read}
      onRecoverySelected={() => {
        recoverySelected.current = true;
      }}
      onReady={(report) => {
        if (recoverySelected.current) props.onCancel?.();
        else props.onReady(report);
      }}
      onRetry={() => setRetry((value) => value + 1)}
    />
  );
}
