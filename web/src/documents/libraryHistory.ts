import { routePath } from '../routing/routes';
import type { DocumentScope } from './documentRegistryMessages';

interface LibraryFilters {
  readonly scope: DocumentScope;
  readonly query: string;
}

const libraryPath = routePath({ kind: 'artifacts' });
const defaults: LibraryFilters = { scope: 'all', query: '' };

export function readLibraryFilters(viewer: string): LibraryFilters {
  const state: unknown = window.history.state?.artifactLibrary;
  if (
    window.location.pathname !== libraryPath ||
    !state ||
    typeof state !== 'object' ||
    !('viewer' in state) ||
    state.viewer !== viewer ||
    !('scope' in state) ||
    (state.scope !== 'all' && state.scope !== 'owned' && state.scope !== 'shared') ||
    !('query' in state) ||
    typeof state.query !== 'string' ||
    state.query.length > 160
  )
    return defaults;
  return { scope: state.scope, query: state.query };
}

export function rememberLibraryFilters(viewer: string, filters: LibraryFilters): void {
  if (window.location.pathname !== libraryPath) return;
  try {
    // Bind the search to this history entry without sharing it in the URL.
    window.history.replaceState(
      { ...window.history.state, artifactLibrary: { viewer, ...filters } },
      '',
    );
  } catch {
    console.warn('Artifact library filters could not be retained in history.');
  }
}
