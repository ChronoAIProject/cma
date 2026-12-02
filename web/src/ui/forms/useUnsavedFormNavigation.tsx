import { useLayoutEffect, useRef, useState } from 'react';
import {
  registerNavigationGuard,
  type NavigationConfirmation,
} from '../../routing/navigationGuard';
import { useDraftReloadWarning } from '../../routing/useDraftReloadWarning';
import { Button } from '../Button';
import { Modal } from '../Modal';

export function useUnsavedFormNavigation(dirty: boolean) {
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  const active = useRef<(() => void) | undefined>(undefined);
  useDraftReloadWarning(dirty);

  useLayoutEffect(() => {
    if (!dirty) return;
    const source = new URL(window.location.href);
    const unregister = registerNavigationGuard({
      leaves: ({ url }) => {
        const destination = new URL(url, source);
        return (
          destination.origin !== source.origin ||
          destination.pathname !== source.pathname ||
          destination.search !== source.search
        );
      },
      showConfirmation: setConfirmation,
    });
    active.current = unregister;
    return () => {
      if (active.current !== unregister) return;
      active.current = undefined;
      unregister();
    };
  }, [dirty]);

  return {
    // Confirmed submission can navigate in the same event, before the form rerenders.
    release: () => {
      const unregister = active.current;
      active.current = undefined;
      unregister?.();
    },
    navigationPrompt: (
      <Modal
        open={dirty && confirmation !== undefined}
        title="Leave without saving?"
        description="Your changes have not been submitted."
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
    ),
  };
}
