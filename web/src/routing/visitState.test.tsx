import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
  clearHistoryHandoff,
  readHistoryHandoff,
  saveHistoryHandoff,
} from '../state/historyHandoff';
import { inventoryOwner } from './inventoryVisit';
import { useAppRouter, useVisitState } from './useRouter';
import { readVisitState, writeVisitState, type VisitOwner } from './visitState';

const owner = { owner: 'viewer-a', signOutNotice: null };
const selection = {
  status: 'ready',
  origin: 'manual',
  channel: 'active',
  cursors: ['agent-a', 'agent-b'],
} as const;
const record = (path: string) => ({ version: 1, path, scope: owner, ...selection });
const read = (saved: unknown, path = '/agents', reader: VisitOwner = owner) =>
  readVisitState('inventory', { inventoryVisit: saved }, path, reader);

const mounted = (kind: 'inventory' | 'artifacts' = 'inventory') =>
  renderHook(
    ({ reader }) => {
      const router = useAppRouter();
      const [state, setState] = useVisitState(kind, reader);
      return { ...router, state, setState };
    },
    { initialProps: { reader: owner as VisitOwner } },
  );

beforeEach(() => sessionStorage.setItem('cma:task-viewer', owner.owner));
afterEach(() => {
  sessionStorage.removeItem('cma:task-viewer');
  localStorage.removeItem('cma.auth.sign-out');
  vi.restoreAllMocks();
});

it('reads the inventory visit of the entry the application opens on', () => {
  const path = '/shared/agents';
  window.history.replaceState({ inventoryVisit: record(path) }, '', path);
  const { result } = mounted();
  expect(result.current.route).toEqual({ kind: 'inventory', shared: true });
  expect(result.current.state).toEqual(selection);
});

it('changes only its own entry and leaves the address and the other fields alone', () => {
  window.history.replaceState({ other: 'kept' }, '', '/agents?example=1#inventory');
  const { result } = mounted();
  const { route, setState: late } = result.current;
  const entries = window.history.length;
  const { __TSR_index, visit } = window.history.state;
  expect([typeof __TSR_index, typeof visit]).toEqual(['number', 'string']);
  act(() => void result.current.setState(selection));
  expect(result.current.route).toBe(route);
  expect(window.history.length).toBe(entries);
  expect(window.location.search + window.location.hash).toBe('?example=1#inventory');
  expect(window.history.state).toMatchObject({
    other: 'kept',
    __TSR_index,
    visit,
    inventoryVisit: record('/agents'),
  });
  const cursors = Array.from({ length: 128 }, (_, index) =>
    String(index).padStart(3, '0').padEnd(256, 'a'),
  );
  act(() => void result.current.setState({ ...selection, cursors }));
  expect(result.current.state).toEqual({ ...selection, cursors });

  act(() => result.current.navigate({ kind: 'inventory' }));
  expect(result.current.state).toBeUndefined();
  const fresh: unknown = window.history.state;
  act(() => void late(selection));
  expect(window.history.state).toEqual(fresh);
});

it.each(['inventory', 'artifacts'] as const)(
  'does not hand the state of %s to the page that replaces it',
  (kind) => {
    const path = kind === 'inventory' ? '/agents' : '/artifacts';
    const saved = {
      inventoryStatus: 'paused',
      inventoryVisit: record(path),
      artifactLibrary: { viewer: owner.owner, scope: 'owned', query: 'plan' },
    };
    window.history.replaceState({ other: 'kept', ...saved }, '', path);
    const { result } = mounted(kind);
    expect(result.current.state).toBeDefined();
    act(() => result.current.navigate({ kind: 'docs' }, { replace: true }));
    expect(Object.keys(window.history.state).sort()).toEqual([
      '__TSR_index',
      '__TSR_key',
      // For the release before. It goes together with `forOldRelease` in `history.ts`.
      'cmaNavigation',
      'key',
      'other',
      'visit',
    ]);
  },
);

it.each(['/agents', '/shared/agents', '/organizations/shared/agents'])(
  'reads a verified visit on %s for its owner, its page and its sign-in only',
  (path) => {
    expect(inventoryOwner(owner.owner)).toEqual(owner);
    expect(read(record(path), path)).toEqual(selection);
    expect(read(record(path), '/organizations/other/agents')).toBeUndefined();
    expect(read(record(path), path, { ...owner, owner: 'viewer-b' })).toBeUndefined();
    localStorage.setItem('cma.auth.sign-out', 'next-generation');
    expect(read(record(path), path)).toBeUndefined();
    expect(writeVisitState('inventory', null, path, owner, selection)).toBeUndefined();
    sessionStorage.setItem('cma:task-viewer', 'viewer-b');
    expect(inventoryOwner(owner.owner)).toBeUndefined();
    sessionStorage.removeItem('cma:task-viewer');
    expect(inventoryOwner(owner.owner)).toBeUndefined();
    expect(inventoryOwner(undefined)).toBeUndefined();
  },
);

it.each([
  null,
  'agents',
  { ...record('/agents'), version: 2 },
  { ...record('/agents'), scope: null },
  { ...record('/agents'), scope: { owner: owner.owner } },
  { ...record('/agents'), status: 'unsupported' },
  { ...record('/agents'), status: undefined },
  { ...record('/agents'), origin: undefined },
  { ...record('/agents'), channel: 1 },
])('ignores the unreadable inventory visit %j', (saved) => {
  expect(read(saved)).toBeUndefined();
});

it('validates opaque cursors using Rust Unicode whitespace and UTF-8 length', () => {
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
    expect(read({ ...record('/agents'), cursors })).toEqual({ ...selection, cursors: [] });
  const cursors = ['a b', 'é'.repeat(128), '\ufeff'];
  expect(read({ ...record('/agents'), cursors })).toEqual({ ...selection, cursors });
});

it('keeps a verified inventory visit through the document handoff', () => {
  const path = '/organizations/shared/agents';
  const state = { inventoryVisit: record(path), unrelated: 'kept' };
  saveHistoryHandoff('inventory-fixture', { state, destination: path });
  try {
    const handoff = readHistoryHandoff('inventory-fixture');
    expect(handoff).toEqual({ state, destination: path });
    expect(readVisitState('inventory', handoff?.state, path, owner)).toEqual(selection);
    expect(readVisitState('inventory', handoff?.state, '/shared/agents', owner)).toBeUndefined();
  } finally {
    clearHistoryHandoff('inventory-fixture');
  }
});

it('gives the state of a visit to its account only, also after a change of account', () => {
  window.history.replaceState(null, '', '/artifacts');
  const { result, rerender } = mounted('artifacts');
  act(() => void result.current.setState({ scope: 'owned', query: 'plan' } as never));
  rerender({ reader: { owner: 'viewer-b' } });
  expect(result.current.state).toBeUndefined();
  rerender({ reader: owner });
  expect(result.current.state).toEqual({ scope: 'owned', query: 'plan' });
});
