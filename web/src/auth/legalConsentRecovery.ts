const storageKey = 'cma:legal-consent-recovery';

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
    return sessionStorage.getItem(storageKey) === versionPair(owner, advertised, accepted);
  } catch {
    console.warn('Could not read the tab’s terms recovery state.');
    return false;
  }
}

export function rememberRecoveredConsent(owner: string, advertised: string, accepted: string) {
  try {
    sessionStorage.setItem(storageKey, versionPair(owner, advertised, accepted));
  } catch {
    console.warn('Could not save the tab’s terms recovery state.');
  }
}
