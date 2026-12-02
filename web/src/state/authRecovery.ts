import { browserStorage, tabStorage } from './persisted';

const consentRecoveryKey = 'cma:legal-consent-recovery';
const silentAttemptKey = 'cma.auth.silent-attempt';

export function recordSilentSignInAttempt(onlyIfAbsent: boolean): boolean {
  try {
    if (onlyIfAbsent && tabStorage().getItem(silentAttemptKey) !== null) return false;
    tabStorage().setItem(silentAttemptKey, '1');
    return true;
  } catch {
    console.warn('Could not record the tab’s silent sign-in attempt.');
    return false;
  }
}

export function clearSilentSignInAttempt(): void {
  try {
    tabStorage().removeItem(silentAttemptKey);
  } catch {
    console.warn('Could not clear the tab’s silent sign-in attempt.');
  }
}

function versionPair(owner: string, advertised: string, accepted: string): string {
  return JSON.stringify([owner, advertised, accepted]);
}

// The tab remembers the rollout mismatch. The server still supplies the acceptance receipt.
export function matchesRecoveredConsent(
  owner: string | undefined,
  advertised: string,
  accepted: string,
): boolean {
  if (owner === undefined) return false;
  try {
    return tabStorage().getItem(consentRecoveryKey) === versionPair(owner, advertised, accepted);
  } catch {
    console.warn('Could not read the tab’s terms recovery state.');
    return false;
  }
}

export function rememberRecoveredConsent(owner: string, advertised: string, accepted: string) {
  try {
    tabStorage().setItem(consentRecoveryKey, versionPair(owner, advertised, accepted));
  } catch {
    console.warn('Could not save the tab’s terms recovery state.');
  }
}

export const SIGN_OUT_NOTICE_KEY = 'cma.auth.sign-out';
const CONFIRMED_SIGN_OUT_KEY = 'cma.auth.confirmed-sign-out';

/** A confirmed sign-out on the standalone page must clear this tab on return. */
export function consumeConfirmedSignOut(): boolean {
  try {
    if (tabStorage().getItem(CONFIRMED_SIGN_OUT_KEY) !== '1') return false;
    tabStorage().removeItem(CONFIRMED_SIGN_OUT_KEY);
    return true;
  } catch {
    return false;
  }
}

export function isSignOutNotice(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
  );
}

export function readSignOutNotice(): string | null {
  try {
    const notice = browserStorage().getItem(SIGN_OUT_NOTICE_KEY);
    return isSignOutNotice(notice) ? notice : null;
  } catch {
    return null;
  }
}

export function openSignOutChannel(): BroadcastChannel | undefined {
  try {
    return new BroadcastChannel(SIGN_OUT_NOTICE_KEY);
  } catch {
    return undefined;
  }
}

export function publishSignOutNotice(): void {
  const notice = crypto.randomUUID();
  try {
    browserStorage().setItem(SIGN_OUT_NOTICE_KEY, notice);
  } catch {
    // Live delivery is independent of persistent storage.
  }
  const channel = openSignOutChannel();
  channel?.postMessage(notice);
  channel?.close();
}
