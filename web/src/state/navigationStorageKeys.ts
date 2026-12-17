const filtersPrefix = 'cma:navigation-filters:v1:';
export const usageReturnKey = 'cma:usage-sign-in-selection';

export function navigationFiltersKey(viewerId: string, scope: string) {
  return `${filtersPrefix}${JSON.stringify([location.origin, viewerId, scope])}`;
}

export function isNavigationFiltersKey(key: string) {
  if (!key.startsWith(filtersPrefix)) return false;
  try {
    const parts: unknown = JSON.parse(key.slice(filtersPrefix.length));
    if (!Array.isArray(parts) || parts.length !== 3 || parts[0] !== location.origin) return false;
    const [, viewer, scope] = parts as readonly unknown[];
    return (
      typeof viewer === 'string' &&
      typeof scope === 'string' &&
      key === navigationFiltersKey(viewer, scope)
    );
  } catch {
    // Leave malformed or unrelated storage records outside the cleanup scope.
    return false;
  }
}
