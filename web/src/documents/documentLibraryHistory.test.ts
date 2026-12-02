import { afterEach, expect, it } from 'vitest';
import {
  documentSearchMaxLength,
  readLibraryFilters,
  rememberLibraryFilters,
} from './documentLibraryHistory';

const viewer = 'test-viewer';
const defaults = { scope: 'all', query: '' } as const;

afterEach(() => window.history.replaceState(null, '', '/'));

it('keeps the exact search and scope on the existing library entry', () => {
  const position = { session: 'test-session', index: 1 };
  const filters = { scope: 'shared', query: '  Notes & plans  ' } as const;
  const path = '/artifacts?view=library#top';
  window.history.replaceState({ cmaNavigation: position }, '', path);
  const length = window.history.length;

  rememberLibraryFilters(viewer, filters);

  expect(window.history.state.cmaNavigation).toEqual(position);
  expect(window.location.pathname + window.location.search + window.location.hash).toBe(path);
  expect(window.history.length).toBe(length);
  expect(readLibraryFilters(viewer)).toEqual(filters);
  expect(readLibraryFilters('another-viewer')).toEqual(defaults);
});

it('keeps an unfiltered entry free of library state and drops a previous filter when cleared', () => {
  const state = { other: 'retained' };
  window.history.replaceState(state, '', '/artifacts');
  rememberLibraryFilters(viewer, defaults);
  expect(window.history.state).toEqual(state);

  rememberLibraryFilters(viewer, { scope: 'owned', query: 'Notes' });
  rememberLibraryFilters(viewer, defaults);

  expect(window.history.state).toEqual(state);
  expect(readLibraryFilters(viewer)).toEqual(defaults);
});

it.each([
  null,
  { viewer, scope: 'unsupported', query: 'Notes' },
  { viewer, scope: 'owned', query: 12 },
  { viewer, scope: 'owned', query: 'x'.repeat(documentSearchMaxLength + 1) },
])('uses defaults for invalid saved filters', (artifactLibrary) => {
  window.history.replaceState({ artifactLibrary }, '', '/artifacts');
  expect(readLibraryFilters(viewer)).toEqual(defaults);
});

it('ignores saved filters outside the library and leaves that entry untouched', () => {
  const state = { artifactLibrary: { viewer, scope: 'owned', query: 'Notes' } };
  window.history.replaceState(state, '', '/docs');
  expect(readLibraryFilters(viewer)).toEqual(defaults);
  rememberLibraryFilters(viewer, { scope: 'shared', query: 'Ideas' });
  expect(window.history.state).toEqual(state);
});
