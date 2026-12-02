import { useLayoutEffect, useState } from 'react';
import {
  registerNavigationGuard,
  type NavigationConfirmation,
} from '../../routing/navigationGuard';
import { useDraftReloadWarning } from '../../routing/useDraftReloadWarning';
import { Button } from '../../ui/Button';
import { Modal } from '../../ui/Modal';

export function useChannelDraftGuard(active: boolean, dirty: boolean, pending: boolean) {
  const protectedDraft = active && (dirty || pending);
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  useDraftReloadWarning(protectedDraft);
  useLayoutEffect(() => {
    if (!protectedDraft) return;
    const current = new URL(window.location.href);
    return registerNavigationGuard({
      leaves: (target) => {
        const next = new URL(target.url, current);
        return (
          next.origin !== current.origin ||
          next.pathname !== current.pathname ||
          next.search !== current.search
        );
      },
      showConfirmation: setConfirmation,
    });
  }, [protectedDraft]);
  return (
    <Modal
      open={protectedDraft && confirmation !== undefined}
      title={pending ? 'Leave before confirming the save?' : 'Leave without saving?'}
      description={
        pending
          ? 'The original save request is still unconfirmed.'
          : 'Your changes have not been submitted.'
      }
      onClose={() => confirmation?.stay()}
      footer={
        <>
          <Button onClick={() => confirmation?.stay()}>Stay</Button>
          <Button variant="primary" onClick={() => confirmation?.leave()}>
            {pending ? 'Leave anyway' : 'Leave without saving'}
          </Button>
        </>
      }
    />
  );
}
