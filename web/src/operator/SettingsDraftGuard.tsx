import { useEffectEvent, useLayoutEffect, useState } from 'react';
import { registerNavigationGuard, type NavigationConfirmation } from '../routing/navigationGuard';
import { useDraftReloadWarning } from '../routing/useDraftReloadWarning';
import { settingsSection } from './settingsSections';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export function SettingsDraftGuard({
  protectedChanges,
  unconfirmed,
  discard,
}: {
  readonly protectedChanges: boolean;
  readonly unconfirmed: boolean;
  readonly discard: () => void;
}) {
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  const discardDraft = useEffectEvent(discard);
  useDraftReloadWarning(protectedChanges);
  useLayoutEffect(() => {
    if (!protectedChanges) return;
    const from = new URL(window.location.href);
    return registerNavigationGuard({
      leaves: ({ url }) => {
        const next = new URL(url, from);
        return (
          next.origin !== from.origin ||
          next.pathname !== from.pathname ||
          next.searchParams.get('tab') !== from.searchParams.get('tab') ||
          (settingsSection(next) === 'warm-pools' && settingsSection(from) !== 'warm-pools')
        );
      },
      showConfirmation: setConfirmation,
      beforeLeave: () => discardDraft(),
    });
  }, [protectedChanges]);

  return (
    <Modal
      open={protectedChanges && confirmation !== undefined}
      title="Leave without saving?"
      description={
        unconfirmed
          ? 'Your settings save has not been confirmed. An accepted save may still finish.'
          : 'Your Platform Settings draft has unsaved changes.'
      }
      onClose={() => confirmation?.stay()}
      footer={
        <>
          <Button variant="outline" type="button" onClick={() => confirmation?.stay()}>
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
