import { useLayoutEffect, useRef, useState } from 'react';
import { registerNavigationGuard, type NavigationConfirmation } from '../routing/navigationGuard';
import { useDraftReloadWarning } from '../routing/useDraftReloadWarning';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export function useProfileDraftNavigation(dirty: boolean, description: string) {
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  const unregister = useRef<() => void>(undefined);
  useDraftReloadWarning(dirty);

  useLayoutEffect(() => {
    if (!dirty) return;
    const source = new URL(location.href);
    const cleanup = registerNavigationGuard({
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
    unregister.current = cleanup;
    return () => {
      cleanup();
      unregister.current = undefined;
    };
  }, [dirty]);

  const prompt = (
    <Modal
      open={dirty && confirmation !== undefined}
      title="Leave without saving?"
      description={description}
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
  return { prompt, release: () => unregister.current?.() };
}

export function ProfileDraftNavigation({
  dirty,
  description,
}: {
  readonly dirty: boolean;
  readonly description: string;
}) {
  return useProfileDraftNavigation(dirty, description).prompt;
}
