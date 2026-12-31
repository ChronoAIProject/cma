import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { useOperationsTab } from './useOperationsTab';

afterEach(() => window.history.replaceState(null, '', '/'));
it('keeps audit-only navigation independent from legacy settings redirects', () => {
  window.history.replaceState(null, '', '/operations?tab=effective_config&item=test#setting-test');
  const entries = window.history.length;
  const { result } = renderHook(() => useOperationsTab(true));
  expect(result.current[0]).toBe('activity');
  expect(window.location.search + window.location.hash).toBe('?tab=activity');
  expect(window.history.length).toBe(entries);
});
it('normalizes the legacy Usage hint without discarding filters or adding history', () => {
  window.history.replaceState(null, '', '/operations?tab=usage&owner=owner-2&range=7d');
  const entries = window.history.length;
  const { result } = renderHook(() => useOperationsTab());
  expect(result.current[0]).toBe('sandboxes');
  expect(window.location.search).toBe('?owner=owner-2&range=7d');
  expect(window.history.length).toBe(entries);
  act(() => result.current[1]('activity'));
  expect(new URLSearchParams(window.location.search).get('tab')).toBe('activity');
  expect(new URLSearchParams(window.location.search).get('owner')).toBe('owner-2');
});
it('restores an Operations tab from browser navigation', () => {
  window.history.replaceState(null, '', '/operations?tab=warm_pools');
  const { result } = renderHook(() => useOperationsTab());
  expect(result.current[0]).toBe('settings');
  expect(result.current[2]).toBe('warm-pools');
  expect(window.location.search).toBe('?tab=settings&section=warm-pools');
  act(() => {
    window.history.replaceState(null, '', '/operations?tab=settings');
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(result.current[0]).toBe('settings');
  expect(result.current[2]).toBe('warm-pools');
});

it('reads the selected settings item and clears it when leaving Settings', () => {
  const path = '/operations?tab=settings&section=sandbox-limits&item=auto_pause';
  window.history.replaceState(null, '', path);
  const { result } = renderHook(() => useOperationsTab());
  expect(result.current[2]).toBe('sandbox-limits');
  expect(result.current[3]).toBe('auto_pause');
  act(() => result.current[1]('activity'));
  expect(window.location.search).toBe('?tab=activity');
  expect(result.current[3]).toBeUndefined();
});

it.each(['activity', 'sandboxes'] as const)(
  'clears settings anchors when selecting %s without adding history or losing route state',
  (tab) => {
    const state = { route: 'operations' };
    window.history.replaceState(
      state,
      '',
      '/operations?tab=settings&owner=owner-2#setting-cloud_metering',
    );
    const entries = window.history.length;
    const { result } = renderHook(() => useOperationsTab());
    act(() => result.current[1](tab));
    expect(result.current[0]).toBe(tab);
    expect(new URLSearchParams(window.location.search).get('tab')).toBe(
      tab === 'sandboxes' ? null : tab,
    );
    expect(new URLSearchParams(window.location.search).get('owner')).toBe('owner-2');
    expect(window.location.hash).toBe('');
    expect(window.history.state).toEqual(state);
    expect(window.history.length).toBe(entries);
  },
);

it('preserves an anchor while selecting Settings and preserves unrelated fragments', () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-platform_period');
  const { result } = renderHook(() => useOperationsTab());
  act(() => result.current[1]('settings'));
  expect(window.location.hash).toBe('#setting-platform_period');
  window.history.replaceState(null, '', '/operations?tab=settings#other-section');
  act(() => result.current[1]('activity'));
  expect(window.location.hash).toBe('#other-section');
});
