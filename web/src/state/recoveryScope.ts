import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { browserStorage, tabStorage } from './persisted';

/** The tab's last verified identity and sign-out generation survive a document replacement. */
export function tabRecoveryScope() {
  return {
    owner: tabStorage().getItem('cma:task-viewer'),
    signOutNotice: browserStorage().getItem(SIGN_OUT_NOTICE_KEY),
  };
}

export function matchesTabRecoveryScope(value: unknown): boolean {
  if (!value || typeof value !== 'object') return false;
  const current = tabRecoveryScope();
  return (
    'owner' in value &&
    value.owner === current.owner &&
    'signOutNotice' in value &&
    value.signOutNotice === current.signOutNotice
  );
}
