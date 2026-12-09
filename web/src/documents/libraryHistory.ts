import { useSyncExternalStore } from 'react';
import type { DocumentScope } from './documentRegistryMessages';

interface LibraryFilters {
  readonly scope: DocumentScope;
  readonly query: string;
}

const defaults: LibraryFilters = { scope: 'all', query: '' };
const filtersChanged = 'cma:artifact-filters';

function readLibraryFilters(viewer: string): LibraryFilters {
  const state: unknown = window.history.state?.artifactLibrary;
  if (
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
  return state as LibraryFilters;
}

function subscribe(notify: () => void) {
  window.addEventListener(filtersChanged, notify);
  window.addEventListener('popstate', notify);
  return () => {
    window.removeEventListener(filtersChanged, notify);
    window.removeEventListener('popstate', notify);
  };
}

export function useLibraryFilters(viewer: string) {
  return useSyncExternalStore(subscribe, () => readLibraryFilters(viewer));
}

export function replaceLibraryFilters(viewer: string, filters: LibraryFilters): void {
  try {
    // Bind the search to this history entry without sharing it in the URL.
    window.history.replaceState(
      { ...window.history.state, artifactLibrary: { viewer, ...filters } },
      '',
    );
    window.dispatchEvent(new Event(filtersChanged));
  } catch {
    console.warn('Artifact library filters could not be retained in history.');
  }
}
