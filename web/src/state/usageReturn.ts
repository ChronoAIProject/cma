import { usageReturnKey } from './navigationStorageKeys';
import { ownedTabStorage, tabStorage } from './persisted';
const lifetime = 10 * 60 * 1000;

// This session record bridges sign-in. The Usage URL owns the live selection.
export function saveUsageReturn(principal: string, search: string): void {
  if (!search) {
    clearUsageReturn();
    return;
  }
  try {
    ownedTabStorage().setItem(
      usageReturnKey,
      JSON.stringify({
        principal,
        search,
        expiresAt: Date.now() + lifetime,
      }),
    );
  } catch {
    console.warn('Could not retain the Usage selection for sign-in.');
  }
}

export function readUsageReturn(principal: string): string {
  try {
    const saved: unknown = JSON.parse(ownedTabStorage().getItem(usageReturnKey) ?? 'null');
    if (
      saved &&
      typeof saved === 'object' &&
      'principal' in saved &&
      saved.principal === principal &&
      'expiresAt' in saved &&
      typeof saved.expiresAt === 'number' &&
      Number.isFinite(saved.expiresAt) &&
      saved.expiresAt > Date.now() &&
      'search' in saved &&
      typeof saved.search === 'string'
    )
      return saved.search;
  } catch {
    return '';
  }
  return '';
}

export function clearUsageReturn(): void {
  try {
    tabStorage().removeItem(usageReturnKey);
  } catch {
    console.warn('Could not clear the Usage sign-in selection.');
  }
}
