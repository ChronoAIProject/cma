/** Addresses of earlier releases, and the page each of them opens now. */
const moved = new Map([
  // The documented compatibility entry redirects to /console. Accept both
  // when the Web app serves that destination.
  ['/console', '/event-gateway'],
  ['/event-gateway/legacy-console', '/event-gateway'],
  // Retired: the SDK reader it named no longer exists.
  ['/developer', '/docs'],
  ['/settings', '/usage'],
  ['/settings/general', '/usage'],
  ['/settings/usage', '/usage'],
]);

function decoded(pathname: string): string | undefined {
  try {
    const path = decodeURIComponent(pathname);
    // `/%63onsole` is not `/console`: the server serves only the address as written.
    return moved.get(path) === '/event-gateway' ? undefined : path;
  } catch {
    return undefined;
  }
}

/** The address of today for the path of an address as written. */
export function currentPath(pathname: string): string {
  return moved.get(pathname) ?? moved.get(decoded(pathname) ?? '') ?? pathname;
}
