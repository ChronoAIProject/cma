import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useTreeCollapse } from './navigation';

afterEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
});

it('restores legacy collapse preferences for each viewer and writes the original format', () => {
  localStorage.setItem('cma:tree:viewer-one:collapsed', JSON.stringify(['workspace:one', 1]));
  const hook = renderHook(({ viewer }) => useTreeCollapse(viewer), {
    initialProps: { viewer: 'viewer-one' },
  });
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  hook.rerender({ viewer: 'viewer-two' });
  expect(hook.result.current.collapsed).toEqual(new Set());
  act(() => hook.result.current.toggle('workspace:two'));
  hook.rerender({ viewer: 'viewer-one' });
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(localStorage.getItem('cma:tree:viewer-one:collapsed')).toBe('[]');
  expect(localStorage.getItem('cma:tree:viewer-two:collapsed')).toBe('["workspace:two"]');
});

it('keeps the in-memory collapse choice if persistence fails', () => {
  const key = 'cma:tree:viewer-one:collapsed';
  window.localStorage.setItem(key, '["workspace:saved"]');
  const write = vi.spyOn(window.localStorage, 'setItem').mockImplementation(() => {
    throw new Error('Storage quota exceeded');
  });
  const hook = renderHook(() => useTreeCollapse('viewer-one'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(write).toHaveBeenCalledWith(key, '["workspace:saved","workspace:one"]');
  expect(window.localStorage.getItem(key)).toBe('["workspace:saved"]');
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved', 'workspace:one']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(write).toHaveBeenCalledTimes(2);
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved']));
});
