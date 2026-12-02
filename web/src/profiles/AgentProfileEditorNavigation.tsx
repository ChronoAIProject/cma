import { useLayoutEffect, useState } from 'react';
import { registerNavigationGuard, type NavigationConfirmation } from '../routing/navigationGuard';
import { useDraftReloadWarning } from '../routing/useDraftReloadWarning';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export function AgentProfileEditorNavigation({ dirty }: { readonly dirty: boolean }) {
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  useDraftReloadWarning(dirty);

  useLayoutEffect(() => {
    if (!dirty) return;
    const source = new URL(location.href);
    return registerNavigationGuard({
      leaves: ({ url }) => {
        const next = new URL(url, source);
        return (
          source.origin !== next.origin ||
          source.pathname !== next.pathname ||
          source.search !== next.search
        );
      },
      showConfirmation: setConfirmation,
    });
  }, [dirty]);

  return (
    <Modal
      open={dirty && confirmation !== undefined}
      title="Leave without saving?"
      description="Your Agent Profile draft has unsaved changes."
      onClose={() => confirmation?.stay()}
      footer={
        <>
          <Button type="button" onClick={() => confirmation?.stay()}>
            Stay
          </Button>
          <Button type="button" variant="primary" onClick={() => confirmation?.leave()}>
            Leave without saving
          </Button>
        </>
      }
    />
  );
}
