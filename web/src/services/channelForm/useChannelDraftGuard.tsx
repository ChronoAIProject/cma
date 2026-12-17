import { useLayoutEffect, useState } from 'react';
import {
  registerNavigationGuard,
  type NavigationConfirmation,
} from '../../routing/navigationGuard';
import { useDraftReloadWarning } from '../../routing/useDraftReloadWarning';
import { Button } from '../../ui/Button';
import { Modal } from '../../ui/Modal';

export function useChannelDraftGuard(retained: boolean, pending: boolean, editing: boolean) {
  const [warning, setWarning] = useState({ editing, retained, departureAccepted: false });
  if (warning.editing !== editing || warning.retained !== retained) {
    setWarning({
      editing,
      retained,
      departureAccepted: !editing && retained && warning.departureAccepted,
    });
  }
  const protect = () =>
    setWarning((current) =>
      current.departureAccepted ? { ...current, departureAccepted: false } : current,
    );
  const protectedDraft = retained && !warning.departureAccepted;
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
      // The portal can remain mounted after departure. Reopening the
      // editor re-arms the warning without losing an unconfirmed request.
      beforeLeave: () => setWarning((current) => ({ ...current, departureAccepted: true })),
    });
  }, [protectedDraft]);
  const prompt = (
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
          <Button variant="outline" onClick={() => confirmation?.stay()}>
            Stay
          </Button>
          <Button variant="primary" onClick={() => confirmation?.leave()}>
            {pending ? 'Leave anyway' : 'Leave without saving'}
          </Button>
        </>
      }
    />
  );
  return { prompt, protect };
}
