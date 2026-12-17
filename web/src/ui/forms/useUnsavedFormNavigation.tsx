import { useContext, useLayoutEffect, useRef, useState } from 'react';
import {
  registerNavigationGuard,
  type NavigationConfirmation,
} from '../../routing/navigationGuard';
import { ServiceBodyVisibility } from '../../routing/serviceBodyVisibility';
import { registerDraftReloadWarning } from '../../routing/useDraftReloadWarning';
import { Button } from '../Button';
import { Modal } from '../Modal';

interface NavigationPromptCopy {
  readonly title: string;
  readonly description: string;
  readonly leaveLabel: string;
}

const unsavedPrompt: NavigationPromptCopy = {
  title: 'Leave without saving?',
  description: 'Your changes have not been submitted.',
  leaveLabel: 'Leave without saving',
};

export function useUnsavedFormNavigation(
  unsaved: boolean,
  prompt: NavigationPromptCopy = unsavedPrompt,
) {
  const visible = useContext(ServiceBodyVisibility);
  const shouldWarn = visible && unsaved;
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  const active = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    if (!shouldWarn) return;
    const source = new URL(window.location.href);
    const stopReloadWarning = registerDraftReloadWarning();
    const release = () => {
      if (active.current !== release) return;
      active.current = undefined;
      stopReloadWarning();
      unregister();
    };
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
      release,
    });
    active.current = release;
    return release;
  }, [shouldWarn]);

  return {
    // Confirmed submission can navigate in the same event, before the form rerenders.
    release: () => active.current?.(),
    navigationPrompt: (
      <Modal
        open={shouldWarn && confirmation !== undefined}
        title={prompt.title}
        description={prompt.description}
        onClose={() => confirmation?.stay()}
        footer={
          <>
            <Button variant="outline" type="button" onClick={() => confirmation?.stay()}>
              Stay
            </Button>
            <Button type="button" variant="primary" onClick={() => confirmation?.leave()}>
              {prompt.leaveLabel}
            </Button>
          </>
        }
      />
    ),
  };
}
