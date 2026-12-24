import { useContext, useEffectEvent, useLayoutEffect, useState } from 'react';
import { registerNavigationGuard, type NavigationConfirmation } from '../routing/navigationGuard';
import { readSearch } from '../routing/routes';
import { ServiceBodyVisibility } from '../routing/serviceBodyVisibility';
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
  const visible = useContext(ServiceBodyVisibility);
  const shouldWarn = visible && protectedChanges;
  const [confirmation, setConfirmation] = useState<NavigationConfirmation>();
  const discardDraft = useEffectEvent(discard);
  useDraftReloadWarning(shouldWarn);
  useLayoutEffect(() => {
    if (!shouldWarn) return;
    const from = new URL(window.location.href);
    const fromSearch = readSearch('operations', from);
    return registerNavigationGuard({
      leaves: ({ url }) => {
        const next = new URL(url, from);
        const nextSearch = readSearch('operations', next);
        return (
          next.origin !== from.origin ||
          next.pathname !== from.pathname ||
          nextSearch.tab !== fromSearch.tab ||
          (settingsSection(nextSearch) === 'warm-pools' &&
            settingsSection(fromSearch) !== 'warm-pools')
        );
      },
      showConfirmation: setConfirmation,
      beforeLeave: () => discardDraft(),
    });
  }, [shouldWarn]);

  return (
    <Modal
      open={shouldWarn && confirmation !== undefined}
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
