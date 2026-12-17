import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { browserStorage, tabStorage } from './persisted';

/** The tab's last verified identity and sign-out generation survive a document replacement. */
export function tabRecoveryScope() {
  try {
    return {
      owner: tabStorage().getItem('cma:task-viewer'),
      signOutNotice: browserStorage().getItem(SIGN_OUT_NOTICE_KEY),
    };
  } catch {
    console.warn('Could not verify the tab recovery scope.');
    return undefined;
  }
}

export function matchesTabRecoveryScope(value: unknown): boolean {
  if (!value || typeof value !== 'object') return false;
  const current = tabRecoveryScope();
  if (!current) return false;
  return (
    'owner' in value &&
    value.owner === current.owner &&
    'signOutNotice' in value &&
    value.signOutNotice === current.signOutNotice
  );
}
