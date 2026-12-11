import { useRef, useState } from 'react';
import { useConnectionWizardRead } from '../data/connections/transientRead';
import { ConnectionWizardSequence } from './ConnectionWizardSequence';
import { useConnectionRetry } from './connectionRetry';
import type { WizardProps } from './ConnectionWizard.types';

export { RepositoryConnectionRepair } from './RepositoryConnectionRepair';
export type { WizardProps } from './ConnectionWizard.types';

export function ConnectionWizard(props: WizardProps & { readonly openWhileChecking?: boolean }) {
  const [retry, setRetry] = useState(0);
  const authority = useConnectionWizardRead(props.target.type === 'launch', props.expectedOwner);
  const retryFloor = useConnectionRetry(props, authority);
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
      retryFloor={retryFloor}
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
