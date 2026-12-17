import { useCallback, useRef, useState } from 'react';
import { resourceScopeId } from '../data/resourceQuery';
import { useConnectionWizardRead } from '../data/connections/transientRead';
import { connectionCopy } from '../vocabulary/connect';
import { ConnectionWizardSequence } from './ConnectionWizardSequence';
import { useConnectionRetry } from './connectionRetry';
import type { WizardProps } from './ConnectionWizard.types';

export { RepositoryConnectionRepair } from './RepositoryConnectionRepair';
export type { WizardProps } from './ConnectionWizard.types';

export function ConnectionWizard({
  passive,
  ...props
}: WizardProps & { readonly openWhileChecking?: boolean; readonly passive?: boolean }) {
  const [retry, setRetry] = useState(0);
  const authority = useConnectionWizardRead();
  const retryFloor = useConnectionRetry(props, authority);
  const [admitted, setAdmitted] = useState<typeof retryFloor>();
  const admitDialog = useCallback(() => setAdmitted(retryFloor), [retryFloor]);
  // Rechecking this wizard cannot rearm the action that opened it.
  const recoverySelected = useRef(false);
  const [showRestartGuidance, setShowRestartGuidance] = useState(false);
  return (
    <ConnectionWizardSequence
      key={`${resourceScopeId(retryFloor)}:${retry}`}
      {...props}
      description={showRestartGuidance ? connectionCopy.retryAfterAuthorization : props.description}
      openWhileChecking={props.openWhileChecking || admitted === retryFloor}
      onDialogOpen={passive ? admitDialog : undefined}
      retryFloor={retryFloor}
      expectedOwner={props.expectedOwner ?? authority.subject}
      onRecoverySelected={() => {
        recoverySelected.current = true;
        setShowRestartGuidance(true);
      }}
      onReady={(report) => {
        if (recoverySelected.current) props.onCancel?.();
        else props.onReady(report);
      }}
      onRetry={() => setRetry((value) => value + 1)}
    />
  );
}
