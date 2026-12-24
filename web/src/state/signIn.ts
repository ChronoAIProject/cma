import { readSignOutNotice } from './authRecovery';
import { browserStorage } from './persisted';

const KEY = 'cma.auth.sign-in';
/** Replaces the saved value while the browser refuses storage. It ends with the page. */
let unsaved: string | undefined;

/**
 * Tells two sign-ins of this browser apart. The server keeps the keys of sent messages per
 * sign-in and does not say which one is current. The value is random, so it says nothing about
 * the person. All tabs share it, and a sign-out in any of them changes it, also in a tab that
 * runs an older version. A sign-in in another browser stays unnoticed.
 */
export function currentSignIn(): string {
  return `${savedMarker()}/${readSignOutNotice() ?? ''}`;
}

function savedMarker(): string {
  if (unsaved) return unsaved;
  try {
    const saved = browserStorage().getItem(KEY);
    if (saved) return saved;
    const marker = crypto.randomUUID();
    browserStorage().setItem(KEY, marker);
    return marker;
  } catch {
    return (unsaved = crypto.randomUUID());
  }
}

/** The sign-in has ended, or another one begins. What was sent before belongs to the old one. */
export function endSignIn(): void {
  try {
    browserStorage().removeItem(KEY);
    unsaved = undefined;
  } catch {
    unsaved = crypto.randomUUID();
  }
}
