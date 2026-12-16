import { useUnsavedFormNavigation } from '../../ui/forms/useUnsavedFormNavigation';

const pendingSave = {
  title: 'Leave before confirming the save?',
  description: 'The original save request is still unconfirmed.',
  leaveLabel: 'Leave anyway',
};

export function useFileDraftNavigation(dirty: boolean, pending: boolean) {
  return useUnsavedFormNavigation(dirty || pending, pending ? pendingSave : undefined);
}
