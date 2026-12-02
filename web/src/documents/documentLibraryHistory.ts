import type { DocumentScope } from './documentRegistryMessages';

interface LibraryFilters {
  readonly scope: DocumentScope;
  readonly query: string;
}

export const documentSearchMaxLength = 160;
const defaults: LibraryFilters = { scope: 'all', query: '' };

export function readLibraryFilters(viewer: string): LibraryFilters {
  if (window.location.pathname !== '/artifacts') return defaults;
  const saved: unknown = window.history.state?.artifactLibrary;
  if (!saved || typeof saved !== 'object') return defaults;
  if (
    'viewer' in saved &&
    saved.viewer === viewer &&
    'scope' in saved &&
    (saved.scope === 'all' || saved.scope === 'owned' || saved.scope === 'shared') &&
    'query' in saved &&
    typeof saved.query === 'string' &&
    saved.query.length <= documentSearchMaxLength
  ) {
    return { scope: saved.scope, query: saved.query };
  }
  return defaults;
}

export function rememberLibraryFilters(viewer: string, filters: LibraryFilters): void {
  if (window.location.pathname !== '/artifacts') return;
  const state = { ...window.history.state };
  if (filters.scope === defaults.scope && filters.query === defaults.query) {
    if (!('artifactLibrary' in state)) return;
    delete state.artifactLibrary;
  } else {
    state.artifactLibrary = { viewer, ...filters };
  }
  window.history.replaceState(state, '');
}
