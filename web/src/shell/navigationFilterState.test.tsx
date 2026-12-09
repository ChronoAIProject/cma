import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useNavigationFilterState } from './navigationFilterState';
import { clearPersistedOnSignOut } from '../state/persisted';

const key = (viewer = 'viewer-one', scope = '', origin = location.origin, version = 1) =>
  `cma:navigation-filters:v${version}:${JSON.stringify([origin, viewer, scope])}`;
const defaults = { agent: 'all', sandbox: 'all' };
afterEach(() => vi.restoreAllMocks());

it('restores only the two enums within the same tab, viewer, origin and scope', () => {
  const first = renderHook(() => useNavigationFilterState('viewer-one', ''));
  act(() => first.result.current.select('sandbox', 'pausing'));
  act(() => first.result.current.select('agent', 'working'));
  expect(JSON.parse(sessionStorage.getItem(key())!)).toEqual({
    agent: 'working',
    sandbox: 'pausing',
  });
  first.unmount();
  const second = renderHook(({ viewer, scope }) => useNavigationFilterState(viewer, scope), {
    initialProps: { viewer: 'viewer-one', scope: '' },
  });
  expect(second.result.current.statuses).toEqual({ agent: 'working', sandbox: 'pausing' });
  second.rerender({ viewer: 'viewer-two', scope: '' });
  expect(second.result.current.statuses).toEqual(defaults);
  second.rerender({ viewer: 'viewer-one', scope: 'shared' });
  expect(second.result.current.statuses).toEqual(defaults);
  act(() => second.result.current.select('sandbox', 'provisioning'));
  second.rerender({ viewer: 'viewer-one', scope: 'organization:research' });
  expect(second.result.current.statuses).toEqual(defaults);
  second.rerender({ viewer: 'viewer-one', scope: 'shared' });
  expect(second.result.current.statuses.sandbox).toBe('provisioning');
  second.rerender({ viewer: 'viewer-one', scope: '' });
  expect(second.result.current.statuses).toEqual({ agent: 'working', sandbox: 'pausing' });
});

it.each([
  'broken json',
  'null',
  '[]',
  '{}',
  '{"agent":"working","sandbox":"removed"}',
  '{"agent":"working","sandbox":"installing"}',
  '{"agent":"working","sandbox":"credential_rotating"}',
  '{"agent":"installing","sandbox":"working"}',
  '{"agent":"working","sandbox":"installing","name":"private title"}',
])('falls back to All statuses for invalid stored preferences: %s', (raw) => {
  sessionStorage.setItem(key(), raw);
  const hook = renderHook(() => useNavigationFilterState('viewer-one', ''));
  expect(hook.result.current.statuses).toEqual(defaults);
  expect(hook.result.current.unavailable).toBe(false);
});

it('ignores old versions and preferences from another origin', () => {
  sessionStorage.setItem(
    key('viewer-one', '', location.origin, 0),
    JSON.stringify({ agent: 'working', sandbox: 'pausing' }),
  );
  sessionStorage.setItem(
    key('viewer-one', '', 'https://other.invalid'),
    JSON.stringify({ agent: 'working', sandbox: 'pausing' }),
  );
  const hook = renderHook(() => useNavigationFilterState('viewer-one', ''));
  expect(hook.result.current.statuses).toEqual(defaults);
});

it('restores runtime updates and revival as separate saved status values', () => {
  const hook = renderHook(() => useNavigationFilterState('viewer-one', ''));
  act(() => hook.result.current.select('sandbox', 'rotating'));
  hook.unmount();
  const restored = renderHook(() => useNavigationFilterState('viewer-one', ''));
  expect(restored.result.current.statuses.sandbox).toBe('rotating');
  act(() => restored.result.current.select('sandbox', 'reviving'));
  expect(JSON.parse(sessionStorage.getItem(key())!).sandbox).toBe('reviving');
});

it('clears both views and the Personal destination without changing another scope', () => {
  for (const scope of ['', 'shared', 'organization:research'])
    sessionStorage.setItem(
      key('viewer-one', scope),
      JSON.stringify({ agent: 'working', sandbox: 'pausing' }),
    );
  const hook = renderHook(() => useNavigationFilterState('viewer-one', 'shared'));
  act(() => hook.result.current.clear());
  expect(hook.result.current.statuses).toEqual(defaults);
  expect(sessionStorage.getItem(key())).toBeNull();
  expect(sessionStorage.getItem(key('viewer-one', 'shared'))).toBeNull();
  expect(sessionStorage.getItem(key('viewer-one', 'organization:research'))).not.toBeNull();
  hook.unmount();
  const restored = renderHook(() => useNavigationFilterState('viewer-one', 'shared'));
  expect(restored.result.current.statuses).toEqual(defaults);
});

it.each(['getItem', 'setItem', 'removeItem'] as const)(
  'keeps usable in-memory filters if storage %s throws',
  (method) => {
    vi.spyOn(Storage.prototype, method).mockImplementation(() => {
      throw new Error('Unavailable');
    });
    const hook = renderHook(({ scope }) => useNavigationFilterState('viewer-one', scope), {
      initialProps: { scope: '' },
    });
    if (method === 'getItem') expect(hook.result.current.unavailable).toBe(true);
    act(() => hook.result.current.select('sandbox', 'pausing'));
    expect(hook.result.current.statuses.sandbox).toBe('pausing');
    if (method === 'setItem') expect(hook.result.current.unavailable).toBe(true);
    act(() => hook.result.current.select('sandbox', 'invented'));
    expect(hook.result.current.statuses.sandbox).toBe('pausing');
    hook.rerender({ scope: 'shared' });
    expect(hook.result.current.statuses).toEqual(defaults);
    hook.rerender({ scope: '' });
    expect(hook.result.current.statuses.sandbox).toBe('pausing');
    act(() => hook.result.current.clear());
    expect(hook.result.current.statuses).toEqual(defaults);
    if (method === 'removeItem') expect(hook.result.current.unavailable).toBe(true);
  },
);

it('clears mounted and unopened navigation scopes after confirmed sign-out', () => {
  const hook = renderHook(() => useNavigationFilterState('viewer-one', ''));
  act(() => hook.result.current.select('agent', 'working'));
  const saved = sessionStorage.getItem(key())!;
  const otherScope = key('viewer-one', 'shared');
  const foreignOrigin = key('viewer-one', '', 'https://other.invalid');
  const otherVersion = key('viewer-one', '', location.origin, 2);
  const malformed = 'cma:navigation-filters:v1:extra';
  for (const name of [otherScope, foreignOrigin, otherVersion, malformed])
    sessionStorage.setItem(name, saved);
  const staleSelect = hook.result.current.select;

  act(() => clearPersistedOnSignOut());
  expect(hook.result.current.statuses).toEqual(defaults);
  act(() => staleSelect('agent', 'working'));
  expect(sessionStorage.getItem(key())).toBeNull();
  expect(sessionStorage.getItem(otherScope)).toBeNull();
  // Confirmed sign-out retires all application records, including keys that
  // the current navigation reader would never restore.
  for (const name of [foreignOrigin, otherVersion, malformed])
    expect(sessionStorage.getItem(name)).toBeNull();
});
