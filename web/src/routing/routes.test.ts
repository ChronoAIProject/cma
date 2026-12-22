import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  clearHistoryHandoff,
  readHistoryHandoff,
  saveHistoryHandoff,
} from '../state/historyHandoff';
import {
  inventoryArrival,
  inventoryEntry,
  inventoryOwner,
  readCurrentInventoryVisit,
  readInventoryVisit,
  rememberInventoryVisit,
} from './inventoryVisit';
import { parseRoute, routePath, useAppRouter, type AppRoute } from './routes';

const scope = { owner: 'viewer-a', signOutNotice: null };
const selection = {
  status: 'ready',
  origin: 'manual',
  channel: 'active',
  cursors: ['agent-a', 'agent-b'],
} as const;
const snapshot = (path: string) => ({ version: 1, path, scope, ...selection });

afterEach(() => {
  sessionStorage.removeItem('cma:task-viewer');
  localStorage.removeItem('cma.auth.sign-out');
  vi.restoreAllMocks();
});

const ROUTES: readonly AppRoute[] = [
  { kind: 'home' },
  { kind: 'agent_manager' },
  { kind: 'event_gateway' },
  { kind: 'docs' },
  { kind: 'docs', view: 'event_gateway_protocol' },
  { kind: 'docs', view: 'start-a-task' },
  { kind: 'docs', view: 'environments-and-capacity' },
  { kind: 'docs', view: 'recover-and-continue' },
  { kind: 'docs', view: 'find-your-outputs' },
  { kind: 'bots' },
  { kind: 'bot_new' },
  { kind: 'bot', botId: 'bot_123' },
  { kind: 'sandbox', sandboxId: 'sbx_123' },
  { kind: 'workspace', workspaceId: 'wks_123' },
  { kind: 'agent', agentId: 'agt_123' },
  { kind: 'agent_share', shareId: 'shr_123' },
  { kind: 'inventory' },
  { kind: 'inventory', shared: true },
  { kind: 'inventory', organization: 'org_123' },
  { kind: 'profiles' },
  { kind: 'profile', profileKind: 'agent', profileId: 'agp_123' },
  { kind: 'profile', profileKind: 'workspace', profileId: 'wkp_123' },
  { kind: 'profile', profileKind: 'sandbox', profileId: 'sbp_123' },
  { kind: 'marketplace' },
  { kind: 'marketplace_profile', profileKind: 'agent', profileId: 'agp_123' },
  { kind: 'triggers' },
  { kind: 'trigger', triggerId: 'trg_123' },
  { kind: 'trigger_embed', triggerId: 'trg_123' },
  { kind: 'public_trigger', publicId: 'pub_123' },
  { kind: 'public_trigger', publicId: 'pub_123', placementId: 'plc_123' },
  { kind: 'launch', launchId: 'lch_123' },
  { kind: 'operations' },
  { kind: 'usage' },
  { kind: 'account_deletion' },
];

describe('application routes', () => {
  it.each(ROUTES)('round trips $kind', (route) => {
    expect(parseRoute(routePath(route))).toEqual(route);
  });

  it('encodes opaque identifiers without changing their value', () => {
    const route = { kind: 'agent', agentId: 'agent name?#' } as const;
    expect(routePath(route)).toBe('/agents/agent%20name%3F%23');
    expect(parseRoute(routePath(route))).toEqual(route);
  });

  it.each([
    'agents/agt_1',
    '/agents/',
    '/agents/a/b',
    '/agents/%',
    '/agents/%2F',
    '/agents/.',
    '/profiles/agent',
    '/profiles/agent/agp_1',
    '/profiles/unknown/id',
    '/triggers/manage/id/unknown',
    '/operations/extra',
    '/docs/unknown-topic',
    '/docs/start-a-task/extra',
    '/console-extra',
    '/console/unknown',
    '/event-gateway/legacy-console-extra',
    '/event-gateway/legacy-console/unknown',
  ])('rejects malformed or unknown path %s', (pathname) => {
    expect(parseRoute(pathname)).toEqual({ kind: 'not_found', pathname });
  });

  it('preserves an unknown path for rendering and browser history', () => {
    expect(routePath({ kind: 'not_found', pathname: '/unknown' })).toBe('/unknown');
  });

  it.each(['agent', 'workspace', 'sandbox'] as const)(
    'uses the explicit %s editor resource path',
    (profileKind) => {
      const route = { kind: 'profile' as const, profileKind, profileId: 'profile-one' };
      expect(routePath(route)).toBe(`/profiles/${profileKind}-profiles/profile-one`);
      expect(parseRoute(routePath(route))).toEqual(route);
    },
  );

  it('leaves direct Sandbox view query text on the ordinary Agent Manager route', () => {
    window.history.replaceState(null, '', '/agent-manager?view=sandboxes');
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual({ kind: 'agent_manager' });
  });

  it('tracks navigate, replace, and browser popstate from the current location', () => {
    window.history.replaceState(null, '', '/');
    const { result } = renderHook(() => useAppRouter());

    act(() => {
      result.current.navigate({ kind: 'agent', agentId: 'agt_1' });
    });
    expect(window.location.pathname).toBe('/agents/agt_1');
    expect(result.current.route).toEqual({ kind: 'agent', agentId: 'agt_1' });

    act(() => {
      window.history.replaceState(null, '', '/sandboxes/sbx_1');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });
    expect(result.current.route).toEqual({ kind: 'sandbox', sandboxId: 'sbx_1' });

    act(() => {
      result.current.navigate({ kind: 'operations' }, { replace: true });
    });
    expect(window.location.pathname).toBe('/operations');
    expect(result.current.route).toEqual({ kind: 'operations' });
  });

  it('reads a complete inventory visit from the committed Shared entry', () => {
    const path = '/shared/agents';
    sessionStorage.setItem('cma:task-viewer', scope.owner);
    window.history.replaceState({ inventoryVisit: snapshot(path) }, '', path);
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual({ kind: 'inventory', shared: true });
    expect(readCurrentInventoryVisit(path, inventoryArrival(result.current.route), scope)).toEqual(
      selection,
    );
  });

  it('edits only the verified inventory entry and preserves its URL and history metadata', () => {
    sessionStorage.setItem('cma:task-viewer', scope.owner);
    window.history.replaceState({ other: 'kept' }, '', '/agents?example=1#inventory');
    const { result, unmount } = renderHook(() => useAppRouter());
    const length = window.history.length;
    const position = window.history.state.cmaNavigation;
    const path = '/agents';
    const entry = inventoryEntry(path);
    expect(entry).toBeDefined();
    if (!entry) throw new Error('Missing browser entry marker.');
    const route = result.current.route;
    act(() => rememberInventoryVisit({ path, scope, entry, selection }));
    expect(result.current.route).toBe(route);
    expect(window.history.length).toBe(length);
    expect(window.location.search + window.location.hash).toBe('?example=1#inventory');
    expect(window.history.state).toMatchObject({
      other: 'kept',
      cmaNavigation: position,
      inventoryVisit: snapshot(path),
    });
    expect(readInventoryVisit(window.history.state.inventoryVisit, path, scope)).toEqual(selection);
    const cursors = Array.from({ length: 128 }, (_, index) =>
      String(index).padStart(3, '0').padEnd(256, 'a'),
    );
    const longSelection = { ...selection, cursors };
    expect(new TextEncoder().encode(JSON.stringify(longSelection)).length).toBeGreaterThan(
      32 * 1024,
    );
    act(() => rememberInventoryVisit({ path, scope, entry, selection: longSelection }));
    expect(readInventoryVisit(window.history.state.inventoryVisit, path, scope)).toEqual(
      longSelection,
    );
    act(() => result.current.navigate({ kind: 'inventory' }));
    expect(result.current.route).toEqual({ kind: 'inventory' });
    expect(window.history.state).not.toHaveProperty('inventoryStatus');
    expect(window.history.state).not.toHaveProperty('inventoryVisit');
    const fresh = window.history.state.cmaNavigation;
    act(() => rememberInventoryVisit({ path, scope, entry, selection }));
    expect(window.history.state).not.toHaveProperty('inventoryVisit');
    expect(window.history.state.cmaNavigation).toEqual(fresh);
    window.history.replaceState(
      { ...window.history.state, other: 'still kept', inventoryVisit: snapshot(path) },
      '',
    );
    const destination = { kind: 'inventory', inventoryVisit: snapshot(path) } as const;
    act(() => result.current.navigate(destination, { replace: true }));
    expect(result.current.route).toEqual({ kind: 'inventory' });
    expect(window.history.state).toMatchObject({
      other: 'still kept',
      cmaNavigation: fresh,
    });
    expect(window.history.state).not.toHaveProperty('inventoryStatus');
    expect(window.history.state).not.toHaveProperty('inventoryVisit');
    unmount();
  });

  it.each([
    { path: '/agents', status: 'paused', route: { kind: 'inventory' } },
    { path: '/agents', status: 'unsupported', route: { kind: 'inventory' } },
    { path: '/shared/agents', status: 'paused', route: { kind: 'inventory', shared: true } },
    {
      path: '/organizations/example/agents',
      status: 'paused',
      route: { kind: 'inventory', organization: 'example' },
    },
  ])('ignores ownerless inventory status at $path', ({ path, status, route }) => {
    window.history.replaceState({ inventoryStatus: status }, '', path);
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual(route);
  });

  it.each(['/agents', '/shared/agents', '/organizations/shared/agents'])(
    'round trips a verified visit on %s and rejects another viewer or generation',
    (path) => {
      sessionStorage.setItem('cma:task-viewer', scope.owner);
      expect(inventoryOwner(scope.owner)).toEqual(scope);
      expect(readInventoryVisit(snapshot(path), path, scope)).toEqual(selection);
      expect(
        readInventoryVisit(snapshot(path), '/organizations/other/agents', scope),
      ).toBeUndefined();
      expect(readInventoryVisit({ ...snapshot(path), version: 2 }, path, scope)).toBeUndefined();
      localStorage.setItem('cma.auth.sign-out', 'next-generation');
      expect(readInventoryVisit(snapshot(path), path, scope)).toBeUndefined();
      sessionStorage.setItem('cma:task-viewer', 'viewer-b');
      expect(inventoryOwner(scope.owner)).toBeUndefined();
      sessionStorage.removeItem('cma:task-viewer');
      expect(inventoryOwner(scope.owner)).toBeUndefined();
      expect(inventoryOwner(undefined)).toBeUndefined();
    },
  );

  it('validates opaque cursors using Rust Unicode whitespace and UTF-8 length', () => {
    sessionStorage.setItem('cma:task-viewer', scope.owner);
    const path = '/agents';
    const visit = snapshot(path);
    for (const cursors of [
      ['a', 'a'],
      ['b', 'a'],
      [''],
      [' x'],
      ['x\u0085'],
      ['\ud800'],
      ['é'.repeat(128) + 'a'],
      Array<string>(1),
      [null],
      'a',
    ])
      expect(readInventoryVisit({ ...visit, cursors }, path, scope)).toEqual({
        ...selection,
        cursors: [],
      });
    const cursors = ['a b', 'é'.repeat(128), '\ufeff'];
    expect(readInventoryVisit({ ...visit, cursors }, path, scope)).toEqual({
      ...selection,
      cursors,
    });
  });

  it('preserves a verified inventory snapshot through the existing document handoff', () => {
    sessionStorage.setItem('cma:task-viewer', scope.owner);
    const path = '/organizations/shared/agents';
    const state = { inventoryVisit: snapshot(path), unrelated: 'kept' };
    saveHistoryHandoff('inventory-fixture', { state, destination: path });
    try {
      const handoff = readHistoryHandoff('inventory-fixture');
      expect(handoff).toEqual({ state, destination: path });
      expect(readInventoryVisit(handoff?.state?.inventoryVisit, path, scope)).toEqual(selection);
      expect(
        readInventoryVisit(handoff?.state?.inventoryVisit, '/shared/agents', scope),
      ).toBeUndefined();
    } finally {
      clearHistoryHandoff('inventory-fixture');
    }
  });

  it('rewrites the retired Developer address to Docs without a history entry', () => {
    window.history.replaceState(null, '', '/agent-manager');
    window.history.pushState(null, '', '/developer');
    const entries = window.history.length;
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual({ kind: 'docs' });
    expect(window.location.pathname).toBe('/docs');
    expect(window.history.length).toBe(entries);
  });

  it.each(['/console', '/event-gateway/legacy-console'])(
    'opens the documented channel console entry %s in Event Gateway (#5863)',
    (path) => {
      expect(parseRoute(path)).toEqual({ kind: 'event_gateway' });
      window.history.replaceState({ example: 'retained' }, '', `${path}?example=1#channels`);
      const entries = window.history.length;
      const { result } = renderHook(() => useAppRouter());
      expect(result.current.route).toEqual({ kind: 'event_gateway' });
      expect(window.location.pathname).toBe('/event-gateway');
      expect(window.location.search + window.location.hash).toBe('?example=1#channels');
      expect(window.history.state).toMatchObject({ example: 'retained' });
      expect(window.history.length).toBe(entries);
    },
  );

  it('resolves a legacy console entry on browser history navigation (#5863)', () => {
    window.history.replaceState(null, '', '/agent-manager');
    const { result } = renderHook(() => useAppRouter());
    act(() => {
      window.history.replaceState(null, '', '/console');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });
    expect(result.current.route).toEqual({ kind: 'event_gateway' });
    expect(window.location.pathname).toBe('/event-gateway');
  });

  it('leaves an unknown address as written', () => {
    window.history.replaceState(null, '', '/developers');
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual({ kind: 'not_found', pathname: '/developers' });
    expect(window.location.pathname).toBe('/developers');
  });
});

it('refuses direct Image Manager URLs after retirement', () => {
  expect(parseRoute('/image-manager')).toEqual({ kind: 'not_found', pathname: '/image-manager' });
  expect(parseRoute('/image-manager/images')).toEqual({
    kind: 'not_found',
    pathname: '/image-manager/images',
  });
});

it.each(['/settings', '/settings/general', '/settings/usage'])(
  'replaces legacy %s without changing theme or discarding the query',
  (path) => {
    localStorage.setItem('cma:appearance', 'light');
    window.history.replaceState(null, '', path + '?range=7d&sandbox=sbx-2');
    const entries = window.history.length;
    const { result } = renderHook(() => useAppRouter());
    expect(result.current.route).toEqual({ kind: 'usage' });
    expect(result.current.backgroundRoute).toEqual({ kind: 'agent_manager' });
    expect(result.current.usageAppearanceNotice).toBe(path !== '/settings/usage');
    expect(window.location.pathname).toBe('/usage');
    expect(window.location.search).toBe('?range=7d&sandbox=sbx-2');
    expect(window.history.length).toBe(entries);
    expect(localStorage.getItem('cma:appearance')).toBe('light');
  },
);
it('keeps the background route when opening and replaying Usage history', () => {
  window.history.replaceState(null, '', '/agents/agt_1?view=chat');
  const { result } = renderHook(() => useAppRouter());
  const background = result.current.route;
  act(() => result.current.navigate({ kind: 'usage' }));
  const saved = window.history.state;
  expect(result.current.backgroundRoute).toBe(background);
  expect(saved.usageBackground).toBe('/agents/agt_1?view=chat');
  act(() => {
    window.history.replaceState(null, '', '/agents/agt_1?view=chat');
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(result.current.route).toEqual(background);
  act(() => {
    window.history.replaceState(saved, '', '/usage');
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(result.current.backgroundRoute).toEqual(background);
});
it('closes a direct Usage link to the safe app shell by replacement', () => {
  window.history.replaceState(null, '', '/usage');
  const entries = window.history.length;
  const { result } = renderHook(() => useAppRouter());
  act(() => result.current.closeUsage?.());
  expect(result.current.route).toEqual({ kind: 'agent_manager' });
  expect(window.history.length).toBe(entries);
});
