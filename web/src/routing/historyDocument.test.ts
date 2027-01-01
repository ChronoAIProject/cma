import { afterEach, expect, it, vi } from 'vitest';
import { prepareHistoryDocument } from './historyDocument';
import { saveHistoryHandoff } from '../state/historyHandoff';
import { clearPersistedOnSignOut } from '../state/persisted';
import { discardTaskPrefill, taskPrefillSignInTarget } from './taskPrefill';

afterEach(() => {
  discardTaskPrefill();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('scrubs a prefill before mounting while preserving the indexed history entry', () => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', 'true');
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  const state = { retained: true };
  history.replaceState(state, '', '/agent-manager?prefill=Read%20this');
  const length = history.length;
  const write = vi.spyOn(Storage.prototype, 'setItem');

  expect(prepareHistoryDocument()).toBe(true);
  expect(location.href).toBe(location.origin + '/agent-manager');
  expect(history.state).toEqual(state);
  expect(history.length).toBe(length);
  expect(taskPrefillSignInTarget()).toBe('/agent-manager?prefill=Read%20this');
  expect(write).not.toHaveBeenCalled();

  window.dispatchEvent(new PopStateEvent('popstate'));
  expect(taskPrefillSignInTarget()).toBeUndefined();
});

it('keeps prefill off by default', () => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', '');
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  history.replaceState({}, '', '/agent-manager?prefill=Read%20this');
  expect(prepareHistoryDocument()).toBe(true);
  expect(location.search).toBe('?prefill=Read%20this');
  expect(taskPrefillSignInTarget()).toBeUndefined();
});

it.each([
  ['/agent-manager?prefill=one&prefill=two', ''],
  ['/agent-manager?%70refill=alias', ''],
  ['/agent-manager?prefill=bad%FF&other=kept', '?other=kept'],
])('scrubs rejected prefill on Home only from %s', (target, retained) => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', 'true');
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  history.replaceState({}, '', target);
  expect(prepareHistoryDocument()).toBe(true);
  expect(location.search).toBe(retained);
  expect(taskPrefillSignInTarget()).toBeUndefined();
});

it('passes prefill through a verified legacy handoff without saving it in the snapshot', () => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', 'true');
  vi.stubGlobal('navigation', undefined);
  history.replaceState({ retained: true }, '', '/agent-manager?prefill=Read+this');
  const write = vi.spyOn(Storage.prototype, 'setItem');
  const replace = vi.fn<(url: string) => void>();
  expect(prepareHistoryDocument(replace)).toBe(false);
  expect(location.search).toBe('');
  expect(taskPrefillSignInTarget()).toBeUndefined();
  expect(write).toHaveBeenCalledOnce();
  expect(write.mock.calls[0]?.[1]).toContain(location.origin + '/agent-manager');
  expect(write.mock.calls[0]?.[1]).not.toContain('prefill');
  const replacement = replace.mock.calls[0]?.[0];
  expect(replacement).toContain('?prefill=Read%20this&cmaHistoryDocument=');
  history.replaceState(null, '', replacement);

  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(location.search).toBe('');
  expect(history.state).toMatchObject({
    retained: true,
    cmaNavigation: { documentBoundary: true },
  });
  expect(taskPrefillSignInTarget()).toBe('/agent-manager?prefill=Read%20this');
  expect(sessionStorage.length).toBe(0);
});

it('discards prefill carried by an unknown handoff', () => {
  vi.stubEnv('VITE_TASK_HOME_PREFILL_ENABLED', 'true');
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  history.replaceState({}, '', '/agent-manager?prefill=discard&cmaHistoryDocument=unknown');
  expect(prepareHistoryDocument()).toBe(true);
  expect(location.search).toBe('');
  expect(taskPrefillSignInTarget()).toBeUndefined();
});

it('hands off the exact URL and existing state before mounting in a browser without an index', () => {
  vi.stubGlobal('navigation', undefined);
  const state = { legacy: 'retained', usageBackground: '/artifacts', nested: { page: 2 } };
  history.replaceState(state, '', '/usage?label=two%20words&label=again#retained');
  const url = location.href;
  const length = history.length;
  const replace = vi.fn();
  expect(prepareHistoryDocument(replace)).toBe(false);
  expect(replace).toHaveBeenCalledOnce();
  expect(history.state).toEqual(state);
  expect(location.href).toBe(url);
  expect(history.length).toBe(length);
  const destination = replace.mock.calls[0]![0] as string;
  expect(new URL(destination).searchParams.get('cmaHistoryDocument')).toBeTruthy();

  // Cross-document replacement loses history.state; bootstrap must restore the handoff.
  history.replaceState(null, '', destination);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(location.href).toBe(url);
  expect(history.state).toEqual({
    ...state,
    cmaNavigation: { session: expect.any(String), index: 0, documentBoundary: true },
  });
  expect(sessionStorage.length).toBe(0);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(replace).toHaveBeenCalledOnce();
});

it('does not replace a document whose browser exposes its history index', () => {
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  history.replaceState({ legacy: true }, '', '/artifacts');
  const replace = vi.fn();
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(replace).not.toHaveBeenCalled();
  expect(sessionStorage.length).toBe(0);
  expect(history.state).toEqual({ legacy: true });
});

it('tags a new single-entry tab in place when the browser has no index', () => {
  vi.stubGlobal('navigation', undefined);
  vi.spyOn(History.prototype, 'length', 'get').mockReturnValue(1);
  history.replaceState(null, '', '/agents/agt_open?view=chat#message');
  const url = location.href;
  const replace = vi.fn();
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(replace).not.toHaveBeenCalled();
  expect(location.href).toBe(url);
  expect(history.state).toEqual({
    cmaNavigation: { session: expect.any(String), index: 0, documentBoundary: true },
  });
  expect(sessionStorage.length).toBe(0);
});

it('continues to replace a new-looking entry with other unindexed entries in the tab', () => {
  vi.stubGlobal('navigation', undefined);
  vi.spyOn(History.prototype, 'length', 'get').mockReturnValue(2);
  history.replaceState(null, '', '/agents/agt_open');
  const replace = vi.fn();
  expect(prepareHistoryDocument(replace)).toBe(false);
  expect(replace).toHaveBeenCalledOnce();
  expect(history.state).toBeNull();
});

it('preserves the replayed fields of a JSON array in legacy browser state', () => {
  vi.stubGlobal('navigation', undefined);
  history.replaceState(['retained'], '', '/artifacts');
  const replace = vi.fn();
  expect(prepareHistoryDocument(replace)).toBe(false);
  history.replaceState(null, '', replace.mock.calls[0]![0] as string);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(history.state).toMatchObject({ 0: 'retained', cmaNavigation: { documentBoundary: true } });
});

it.each([
  '{',
  JSON.stringify({ state: [], destination: 'https://example.invalid' }),
  JSON.stringify({ state: null, destination: 'invalid URL' }),
  JSON.stringify({ state: { ignored: true }, destination: 'https://example.invalid' }),
])('keeps a tab with a native history index usable after a rejected handoff', (raw) => {
  vi.stubGlobal('navigation', { currentEntry: { index: 2 } });
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const replace = vi.fn();
  const key = 'cma.history-document.rejected';
  sessionStorage.setItem(key, raw);
  const state = { current: true };
  history.replaceState(
    state,
    '',
    '/usage?filter=one&filter=two&cmaHistoryDocument=rejected#target',
  );
  const length = history.length;

  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(location.search).toBe('?filter=one&filter=two');
  expect(location.hash).toBe('#target');
  expect(history.state).toEqual(state);
  expect(history.length).toBe(length);
  expect(replace).not.toHaveBeenCalled();
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(warn).toHaveBeenCalledOnce();
  expect(warn).toHaveBeenCalledWith('CMA ignored an unavailable or invalid history handoff.');
  expect(sessionStorage.getItem(key)).toBe(raw);
});

it('rebuilds a legacy document boundary from current state while retaining the rejected value', () => {
  vi.stubGlobal('navigation', undefined);
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const replace = vi.fn();
  const key = 'cma.history-document.rejected';
  const rejected = JSON.stringify({
    state: { wrong: true },
    destination: location.origin + '/other',
  });
  sessionStorage.setItem(key, rejected);
  sessionStorage.setItem('cma.command-journal', 'keep');
  history.replaceState(
    { current: true },
    '',
    '/usage?filter=one&cmaHistoryDocument=rejected#target',
  );
  const length = history.length;

  expect(prepareHistoryDocument(replace)).toBe(false);
  const fresh = new URL(replace.mock.calls[0]![0] as string);
  expect(fresh.pathname).toBe('/usage');
  expect(fresh.searchParams.get('cmaHistoryDocument')).not.toBe('rejected');
  expect(fresh.searchParams.get('filter')).toBe('one');
  expect(fresh.hash).toBe('#target');
  history.replaceState(null, '', fresh.href);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(history.state).toMatchObject({ current: true, cmaNavigation: { documentBoundary: true } });
  expect(location.search).toBe('?filter=one');
  expect(location.hash).toBe('#target');
  expect(history.length).toBe(length);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(replace).toHaveBeenCalledOnce();
  expect(warn).toHaveBeenCalledOnce();
  expect(sessionStorage.length).toBe(2);
  expect(sessionStorage.getItem(key)).toBe(rejected);
  expect(sessionStorage.getItem('cma.command-journal')).toBe('keep');
});

it('does not navigate or mount if the existing history state cannot be retained', () => {
  vi.stubGlobal('navigation', undefined);
  history.replaceState({ legacy: true }, '', '/artifacts');
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Storage unavailable', 'SecurityError');
  });
  const replace = vi.fn();
  expect(() => prepareHistoryDocument(replace)).toThrow('Storage unavailable');
  expect(replace).not.toHaveBeenCalled();
  expect(history.state).toEqual({ legacy: true });
});

it('leaves a consumed destination intact when its handoff cannot be removed', () => {
  vi.stubGlobal('navigation', undefined);
  const destination = new URL('/artifacts', location.href).href;
  saveHistoryHandoff('fixture', { state: { legacy: true }, destination });
  history.replaceState(null, '', `${destination}?cmaHistoryDocument=fixture`);
  vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
    throw new DOMException('Storage unavailable', 'SecurityError');
  });
  const replace = vi.fn();
  expect(() => prepareHistoryDocument(replace)).toThrow('Storage unavailable');
  expect(location.href).toBe(destination);
  expect(history.state).toMatchObject({ legacy: true, cmaNavigation: { documentBoundary: true } });
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(replace).not.toHaveBeenCalled();
});

it('refuses to silently alter a non-JSON legacy state during the handoff', () => {
  vi.stubGlobal('navigation', undefined);
  const state = { recordedAt: new Date('2026-01-01T00:00:00Z') };
  history.replaceState(state, '', '/artifacts');
  const replace = vi.fn();
  expect(() => prepareHistoryDocument(replace)).toThrow('History state cannot be retained');
  expect(replace).not.toHaveBeenCalled();
  expect(history.state).toEqual(state);
  expect(sessionStorage.length).toBe(0);
});

it.each(['browser storage', 'pending cleanup'] as const)(
  'can bootstrap history when %s prevents verifying a recovery scope',
  (failure) => {
    vi.stubGlobal('navigation', undefined);
    history.replaceState(null, '', '/artifacts?cmaHistoryDocument=fixture');
    const replace = vi.fn();
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    if (failure === 'browser storage') {
      vi.spyOn(window.localStorage, 'getItem').mockImplementation(() => {
        throw new DOMException('Storage unavailable', 'SecurityError');
      });
    } else {
      sessionStorage.setItem('cma:fixture', 'fixture');
      sessionStorage.setItem('cma.auth.tab-cleanup', 'sign-out');
      vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
        throw new DOMException('Storage unavailable', 'SecurityError');
      });
    }
    try {
      expect(prepareHistoryDocument(replace)).toBe(true);
      expect(location.search).toBe('');
      expect(replace).not.toHaveBeenCalled();
      expect(warn).toHaveBeenCalled();
    } finally {
      vi.restoreAllMocks();
      clearPersistedOnSignOut();
    }
  },
);

it('establishes a legacy document boundary without storing an unverifiable snapshot', () => {
  vi.stubGlobal('navigation', undefined);
  vi.spyOn(History.prototype, 'length', 'get').mockReturnValue(2);
  history.replaceState(null, '', '/artifacts?filter=one');
  const original = location.href;
  const replace = vi.fn();
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  vi.spyOn(window.localStorage, 'getItem').mockImplementation(() => {
    throw new DOMException('Storage unavailable', 'SecurityError');
  });
  expect(prepareHistoryDocument(replace)).toBe(false);
  expect(sessionStorage.length).toBe(0);
  history.replaceState(null, '', replace.mock.calls[0]![0] as string);
  expect(prepareHistoryDocument(replace)).toBe(true);
  expect(location.href).toBe(original);
  expect(history.state).toMatchObject({ cmaNavigation: { documentBoundary: true } });
  expect(replace).toHaveBeenCalledOnce();
});
